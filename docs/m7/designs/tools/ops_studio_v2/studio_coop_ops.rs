// OpsStudioCore v2 — Module 3: Studio Editor, Co-op Rollback, Rejoin/WAL & Live-Ops (O10–O14)
// Submodule of designs/tools/ops_studio_core_v2.rs (safe Rust only, std-only, zero external crates).
// Zero FMA, zero libm.

use crate::{
    Blake3Hasher, black_box_u64, blake3_256, blake3_domain_256, blake3_merge_256, det_isqrt_u64, measure_pair_us,
    mix_u64, reduction_pct, KernelReport, SplitMix64,
};
use std::mem::{align_of, size_of, size_of_val};
use std::sync::Arc;
use std::time::Instant;

// ============================================================================
// Compile-Time ABI Proofs (O10–O14 Locked POD Layouts)
// ============================================================================

/// O10: SapphireSalsa v2 incremental cook DAG node (64 B exact, cache-line aligned).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SalsaNode64 {
    pub sim_digest_lo: u64,
    pub pres_digest_lo: u64,
    pub key_hash_lo: u64,
    pub texel_digest_lo: u64,
    pub verified_rev: u32,
    pub sim_changed_rev: u32,
    pub pres_changed_rev: u32,
    pub dep_start: u32,
    pub dep_len: u16,
    pub kind: u8,
    pub flags: u8,
    pub pad: [u8; 12],
}
const _: () = assert!(size_of::<SalsaNode64>() == 64);

/// O10: Unified 2-level 16-ary BLAKE3 Cell Merkle internal storage (273 * 32 B = 8,736 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct CellMerkle16Internal {
    pub blocks: [[u8; 32]; 256],
    pub supers: [[u8; 32]; 16],
    pub root: [u8; 32],
}
const _: () = assert!(size_of::<CellMerkle16Internal>() == 8736);

/// O10: SPBP v2.1 Seg 0 + SLSA v1.0 provenance check descriptor (64 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpbpSeg0Check64 {
    pub tool_digest_lo: u64,
    pub tool_digest_hi: u64,
    pub source_date_epoch: u64,
    pub pack_header_bytes: u32,
    pub boot_toc_bytes: u32,
    pub boot_leaves_bytes: u32,
    pub align64_pad_bytes: u32,
    pub dict1_bytes: u32,
    pub dict2_bytes: u32,
    pub dict3_bytes: u32,
    pub fsst_dict_bytes: u32,
    pub entry_count: u32,
    pub codec_policy_flags: u32,
}
const _: () = assert!(size_of::<SpbpSeg0Check64>() == 64);

/// O11: UndoArenaV2 32-ary persistent structural-sharing trie node (128 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UndoTrieNode128 {
    pub slots: [u32; 32],
}
const _: () = assert!(size_of::<UndoTrieNode128>() == 128);

/// O11: Coalesced 120 Hz gizmo/property FieldPatchOp (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldPatchOp16 {
    pub actor: u32,
    pub field: u16,
    pub gesture: u16,
    pub old_v: u32,
    pub new_v: u32,
}
const _: () = assert!(size_of::<FieldPatchOp16>() == 16);

/// O11: Packed 16 B Morton-sorted OFPA actor AABB record (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfpaActorBox16 {
    pub morton: u32,
    pub actor_id: u32,
    pub min_x: i16,
    pub min_z: i16,
    pub max_x: i16,
    pub max_z: i16,
}
const _: () = assert!(size_of::<OfpaActorBox16>() == 16);

/// O11: Morton 4-way OFPA R-Tree internal/leaf node (32 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfpaRTreeNode32 {
    pub min_x: i32,
    pub min_z: i32,
    pub max_x: i32,
    pub max_z: i32,
    pub children: [u32; 4],
}
const _: () = assert!(size_of::<OfpaRTreeNode32>() == 32);

/// O11: AssetEpochLedgerV2 slot covering 77 kinds / 76 pools (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EpochSlot16 {
    pub asset_id: u32,
    pub kind: u16,
    pub state_and_waiters: u16,
    pub generation: u32,
    pub size_bytes: u32,
}
const _: () = assert!(size_of::<EpochSlot16>() == 16);

/// O11: Sorted MeshHandle for PIE pose hot-reload filter (16 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct MeshHandle16 {
    pub index: u32,
    pub pad: u32,
    pub generation: u64,
}
const _: () = assert!(size_of::<MeshHandle16>() == 16);

/// O12: Wire v3.2 header (8 B exact, little-endian, zero padding holes).
/// flags_ver: bits 7-5 version = 3, 4 stride_g2, 3-2 k_minus_1, 1 keyframe, 0 has_ext
/// credit_u5_flags: bits 0-4 credit_u5 (mod 32), 5 urgent_revoke, 6-7 tag parity
#[repr(C, align(2))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WireV32Hdr8 {
    pub flags_ver: u8,
    pub credit_u5_flags: u8,
    pub group_lo: u16,
    pub ack_group_lo: u16,
    pub nack_mask: u16,
}
const _: () = assert!(size_of::<WireV32Hdr8>() == 8);

/// O12: L5-only Q16.16 EWMA+MAD jitter pacer (24 B exact, zero L4 state).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JitterPacer24 {
    pub ewma_q16: i32,
    pub mad_q16: i32,
    pub drift_q16: i32,
    pub dilation_q16: i32,
    pub last_arrival_us: u32,
    pub sample_count: u32,
}
const _: () = assert!(size_of::<JitterPacer24>() == 24);

/// O12: Awake-complete DeltaSnapshotV2 header (40 B exact): which actors and bodies the rows after it hold.
/// This model keeps one record per tick, the case of restore points 1 tick apart. None of its rules or sizes
/// depends on a 10,240 B slot. `tick` at offset 24 is the layout of this model, not the ring entry of D40.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeltaSnapshotV2Hdr40 {
    pub taint_mask: u64,
    pub awake_mask: [u64; 2],
    pub tick: u32,
    pub awake_body_count: u16,
    pub delta_bytes: u16,
    pub cache_parity: u32,
    pub _zero: u32,
}
const _: () = assert!(size_of::<DeltaSnapshotV2Hdr40>() == 40);
const _: () = assert!(std::mem::offset_of!(DeltaSnapshotV2Hdr40, tick) == 24);

/// O13: Merkle-chunked rejoin have-mask request (40 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RejoinHaveReq40 {
    pub manifest_root: [u8; 32],
    pub page_idx: u32,
    pub have_mask: u32,
}
const _: () = assert!(size_of::<RejoinHaveReq40>() == 40);

/// O13: Shared bounded streaming rejoin pacer (416 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct BoundedPacer416 {
    pub chunk_budget: u32,
    pub peer_count: u32,
    pub in_flight: [u32; 4],
    pub cursor: [u64; 4],
    pub window_buf: [u8; 360],
}
const _: () = assert!(size_of::<BoundedPacer416>() == 416);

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

/// A typed run occupies one header even across the physical wrap. Two lane bits, 14 bits
/// for len - 1 (1..=16,384), 16 for the start (up to byte 65,535 of the cue lane).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReceiptHdr4 {
    lane_len: u16,
    offset: u16,
}
const _: () = assert!(size_of::<ReceiptHdr4>() == 4);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickSpanMark16 {
    tick: u64,
    hdr_start: u16,
    hdr_count: u16,
    readers: u16,
    reserved: u16,
}
const _: () = assert!(size_of::<TickSpanMark16>() == 16);

const RECEIPT_HEADERS: usize = 480;
#[repr(C)]
#[derive(Clone, Debug, PartialEq, Eq)]
struct ReceiptTable {
    headers: [ReceiptHdr4; RECEIPT_HEADERS],
    spans: [TickSpanMark16; 8],
}
const _: () = assert!(size_of::<ReceiptTable>() == 2048);

/// O13: Record of the save journal (256 B exact, little-endian on disk). State 1 says that the pack is
/// durable. State 2 repeats its commit record for `prepared_continue.sav`, with that file's digest in
/// `pack_digest` and its length. `seal` is BLAKE3-256("SAPWAL01" || bytes 0..224).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalCommit256 {
    pub tx_id: u64,
    pub store_incarnation: u64,
    pub certified_floor: u64, // every transaction up to this one is in its slot
    pub new_generation: u64,
    pub target_slot: u8,
    pub state: u8, // 1 = DONE, 2 = PREPARED_CONTINUE
    pub version: u16,
    pub _zero0: u32,
    pub prev_pair_root: [u8; 32],
    pub new_pair_root: [u8; 32],
    pub pack_digest: [u8; 32],
    pub archive_ref: [u8; 32], // zero = none
    pub file_len: u64, // state 2, else 0
    pub _zero1: [u8; 48],
    pub seal: [u8; 32],
}
const _: () = assert!(size_of::<WalCommit256>() == 256);
const _: () = assert!(std::mem::offset_of!(WalCommit256, prev_pair_root) == 40);
const _: () = assert!(std::mem::offset_of!(WalCommit256, file_len) == 168);
const _: () = assert!(std::mem::offset_of!(WalCommit256, seal) == 224);

/// O14: A/B trial record (256 B exact, little-endian on disk), written durably before each launch.
/// `trusted_root_key` rotates only in `confirm`. `seal` is BLAKE3-256("SAPTRIAL" || bytes 0..224).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbTrialRecord256 {
    pub trusted_root_key: [u8; 32],
    pub pending_key: [u8; 32],
    pub candidate_digest: [u8; 32],
    pub last_playable_digest: [u8; 32], // zero = none
    pub incarnation: u64,
    pub build: u64,
    pub floor_version: u64,
    pub active_version: u64,
    pub trial_version: u64, // 0 = no trial
    pub trial_starts: u8,
    pub active_slot: u8,
    pub flags: u8, // bit 0 has_pending_key, bit 1 quarantined
    pub record_version: u8,
    pub _zero: [u8; 52],
    pub seal: [u8; 32],
}
const _: () = assert!(size_of::<AbTrialRecord256>() == 256);
const _: () = assert!(std::mem::offset_of!(AbTrialRecord256, incarnation) == 128);
const _: () = assert!(std::mem::offset_of!(AbTrialRecord256, trial_starts) == 168);
const _: () = assert!(std::mem::offset_of!(AbTrialRecord256, seal) == 224);

/// O14: Android 15+ 16 KiB page-floor zero-copy mmap descriptor (24 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AndroidMmapSlice24 {
    pub map_off: u64,
    pub map_len: u64,
    pub delta: u64,
}
const _: () = assert!(size_of::<AndroidMmapSlice24>() == 24);

/// O14: Cross-tier scaling governor state (32 B exact). The sim may read the T1 and T2 limits and the epoch
/// cut, never `l5_pres_tier` or `thermal_hyst`.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TierGovState32 {
    pub cap_bits: u64,
    pub t1_limit: u16,
    pub t2_limit: u16,
    pub active_t1: u16,
    pub active_t2: u16,
    pub l5_pres_tier: u8,
    pub thermal_hyst: u8,
    pub pad: u16,
    pub epoch_cut_id: u32,
    pub g8_sim_digest_lo: u64,
}
const _: () = assert!(size_of::<TierGovState32>() == 32);

/// O14: Naturally 8-byte aligned UgcHeader256 (<QQIIHHH2s32s32s32s64s64s, 256 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UgcHeader256 {
    pub capability_mask: u64,
    pub created_epoch_sec: u64,
    pub encoded_len: u32,
    pub decoded_len: u32,
    pub ugc_version: u16,
    pub ugc_kind: u16,
    pub age_rating_flags: u16,
    pub reserved_pad: [u8; 2],
    pub author_pubkey: [u8; 32],
    pub domain_pack_hash: [u8; 32],
    pub canonical_content_blake3: [u8; 32],
    pub reserved_zero: [u8; 64],
    pub ed25519_sig: [u8; 64],
}
const _: () = assert!(size_of::<UgcHeader256>() == 256);

/// Runtime + compile-time ABI layout verification for all O10–O14 POD types.
pub fn check_abi_layouts() {
    assert_eq!(size_of::<SalsaNode64>(), 64);
    assert_eq!(align_of::<SalsaNode64>(), 8);
    assert_eq!(size_of::<CellMerkle16Internal>(), 8736);
    assert_eq!(size_of::<SpbpSeg0Check64>(), 64);
    assert_eq!(size_of::<UndoTrieNode128>(), 128);
    assert_eq!(size_of::<FieldPatchOp16>(), 16);
    assert_eq!(size_of::<OfpaActorBox16>(), 16);
    assert_eq!(size_of::<OfpaRTreeNode32>(), 32);
    assert_eq!(size_of::<EpochSlot16>(), 16);
    assert_eq!(size_of::<MeshHandle16>(), 16);
    assert_eq!(size_of::<ActorState32>(), 32);
    assert_eq!(size_of::<WireV32Hdr8>(), 8);
    assert_eq!(align_of::<WireV32Hdr8>(), 2);
    assert_eq!(size_of::<JitterPacer24>(), 24);
    assert_eq!(size_of::<DeltaSnapshotV2Hdr40>(), 40);
    assert_eq!(size_of::<RejoinHaveReq40>(), 40);
    assert_eq!(size_of::<BoundedPacer416>(), 416);
    assert_eq!(size_of::<DirtyStripeTrackerV3Da>(), 4096);
    assert_eq!(align_of::<DirtyStripeTrackerV3Da>(), 64);
    assert_eq!(size_of::<ReceiptHdr4>(), 4);
    assert_eq!(size_of::<TickSpanMark16>(), 16);
    assert_eq!(size_of::<ReceiptTable>(), 2_048);
    assert_eq!(size_of::<WalCommit256>(), 256);
    assert_eq!(align_of::<WalCommit256>(), 8);
    assert_eq!(size_of::<AbTrialRecord256>(), 256);
    assert_eq!(size_of::<AndroidMmapSlice24>(), 24);
    assert_eq!(size_of::<TierGovState32>(), 32);
    assert_eq!(size_of::<UgcHeader256>(), 256);
    assert_eq!(align_of::<UgcHeader256>(), 8);
}

// ============================================================================
// Shared Pure-Integer Helpers (Zero FMA, Zero libm)
// ============================================================================

#[inline]
fn digest_lo_u64(d: &[u8; 32]) -> u64 {
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

#[inline]
fn morton2_part1by1(mut n: u32) -> u32 {
    n &= 0x0000_FFFF;
    n = (n | (n << 8)) & 0x00FF_00FF;
    n = (n | (n << 4)) & 0x0F0F_0F0F;
    n = (n | (n << 2)) & 0x3333_3333;
    (n | (n << 1)) & 0x5555_5555
}

#[inline]
fn morton2_encode(x: u16, y: u16) -> u32 {
    morton2_part1by1(u32::from(x)) | (morton2_part1by1(u32::from(y)) << 1)
}

// ============================================================================
// O10: studio_salsa_cook_merkle_v2 (D20 ED3b / ED6, D41 ST2)
// ============================================================================

const O10_TEX_COUNT: usize = 64;
const O10_MAT_COUNT: usize = 128;
const O10_CELL_DAG_COUNT: usize = 256;
const O10_PREFAB_COUNT: usize = 16;
const O10_DAG_NODES: usize = O10_TEX_COUNT + O10_MAT_COUNT + O10_CELL_DAG_COUNT + O10_PREFAB_COUNT;
const O10_SHARD_CELLS: usize = 4096;
const O10_TEX_PAYLOAD_BYTES: usize = 4096;

const SPBP_SEG0_MAX_BYTES: u32 = 65_536;
const SPBP_DICT3_MAX_BYTES: u32 = 12_288;

/// Verifies SPBP v2.1 Seg 0 budget (including 32 B alignment pad + 2,304 B FSST dict) & SLSA v1.0.
pub fn verify_spbp_seg0_and_slsa(cfg: &SpbpSeg0Check64) -> Result<u32, &'static str> {
    if cfg.tool_digest_lo == 0 && cfg.tool_digest_hi == 0 {
        return Err("unpinned SLSA tool digest");
    }
    if cfg.source_date_epoch == 0 {
        return Err("missing SOURCE_DATE_EPOCH");
    }
    if cfg.dict3_bytes > SPBP_DICT3_MAX_BYTES {
        return Err("dict_id=3 exceeds 12 KiB Seg 0 cap");
    }
    if cfg.align64_pad_bytes < 32 {
        return Err("missing 32 B 64B-align pad");
    }
    let total = cfg
        .pack_header_bytes
        .checked_add(cfg.boot_toc_bytes)
        .and_then(|v| v.checked_add(cfg.boot_leaves_bytes))
        .and_then(|v| v.checked_add(cfg.align64_pad_bytes))
        .and_then(|v| v.checked_add(cfg.dict1_bytes))
        .and_then(|v| v.checked_add(cfg.dict2_bytes))
        .and_then(|v| v.checked_add(cfg.dict3_bytes))
        .and_then(|v| v.checked_add(cfg.fsst_dict_bytes))
        .ok_or("Seg 0 arithmetic overflow")?;
    if total > SPBP_SEG0_MAX_BYTES {
        return Err("SPBP v2.1 Seg 0 exceeds 65,536 B");
    }
    Ok(total)
}

/// Verifies immutable TexelBuffer content digest over the ENTIRE payload (zero truncation!).
pub fn verify_texel_content_digest(payload: &[u8], claimed: &[u8; 32]) -> bool {
    compute_texel_digest(payload) == *claimed
}

fn compute_texel_digest(payload: &[u8]) -> [u8; 32] {
    blake3_domain_256(b"TEXEL", payload)
}

/// Position of one Merkle node. Depth 3 = cell leaf, 2 = 4x4 block, 1 = super-tile, 0 = root.
#[derive(Clone, Copy)]
struct CellTreeId {
    zone_id: u32,
    shard_x: i32,
    shard_z: i32,
}

impl CellTreeId {
    /// 24 B prefix: tag[4] | zone u32 | shard_x i32 | shard_z i32 | depth u8 | 0[3] | morton_idx u32 (LE).
    fn prefix(self, tag: &[u8; 4], depth: u8, idx: usize) -> [u8; 24] {
        let mut b = [0u8; 24];
        b[0..4].copy_from_slice(tag);
        b[4..8].copy_from_slice(&self.zone_id.to_le_bytes());
        b[8..12].copy_from_slice(&self.shard_x.to_le_bytes());
        b[12..16].copy_from_slice(&self.shard_z.to_le_bytes());
        b[16] = depth;
        b[20..24].copy_from_slice(&(idx as u32).to_le_bytes());
        b
    }

    fn leaf(self, idx: usize, cell: &[u8; 32]) -> [u8; 32] {
        let mut b = [0u8; 56];
        b[..24].copy_from_slice(&self.prefix(b"CM16", 3, idx));
        b[24..].copy_from_slice(cell);
        blake3_256(&b)
    }

    fn node(self, tag: &[u8; 4], depth: u8, idx: usize, children: &[[u8; 32]]) -> [u8; 32] {
        assert_eq!(children.len(), 16);
        let mut b = [0u8; 536];
        b[..24].copy_from_slice(&self.prefix(tag, depth, idx));
        for (d, c) in b[24..].chunks_exact_mut(32).zip(children) {
            d.copy_from_slice(c);
        }
        blake3_256(&b)
    }
}

/// 16-ary cell Merkle: 4,096 cached leaf digests (131,072 B) and 273 internal digests (8,736 B).
#[derive(Clone)]
pub struct CellMerkle16 {
    id: CellTreeId,
    pub leaves: Vec<[u8; 32]>,
    pub internal: CellMerkle16Internal,
    pub dirty_blocks: [u64; 4],
    pub dirty_supers: u16,
}

impl CellMerkle16 {
    pub fn new(zone_id: u32, shard_x: i32, shard_z: i32, cells: &[[u8; 32]]) -> Self {
        assert_eq!(cells.len(), O10_SHARD_CELLS);
        let id = CellTreeId { zone_id, shard_x, shard_z };
        let internal = CellMerkle16Internal { blocks: [[0; 32]; 256], supers: [[0; 32]; 16], root: [0; 32] };
        let leaves = cells.iter().enumerate().map(|(i, c)| id.leaf(i, c)).collect();
        let mut t = Self { id, leaves, internal, dirty_blocks: [u64::MAX; 4], dirty_supers: u16::MAX };
        t.flush_incremental();
        t
    }

    /// One leaf hash. The caller passes the cell's new canonical bytes.
    pub fn set_cell(&mut self, cell_idx: usize, cell: &[u8; 32]) {
        self.leaves[cell_idx] = self.id.leaf(cell_idx, cell);
        let blk = cell_idx >> 4;
        self.dirty_blocks[blk >> 6] |= 1u64 << (blk & 63);
        self.dirty_supers |= 1u16 << (blk >> 4);
    }

    /// Returns the root and the number of tree hashes: 3 for one cell, 273 for a full rebuild.
    pub fn flush_incremental(&mut self) -> ([u8; 32], u64) {
        let mut hashes = 0u64;
        for w in 0..4 {
            let mut bits = std::mem::take(&mut self.dirty_blocks[w]);
            while bits != 0 {
                let b = w << 6 | bits.trailing_zeros() as usize;
                bits &= bits - 1;
                self.internal.blocks[b] = self.id.node(b"BK16", 2, b, &self.leaves[b * 16..][..16]);
                hashes += 1;
            }
        }
        let mut bits = std::mem::take(&mut self.dirty_supers);
        if bits == 0 {
            return (self.internal.root, 0);
        }
        while bits != 0 {
            let p = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            self.internal.supers[p] = self.id.node(b"SP16", 1, p, &self.internal.blocks[p * 16..][..16]);
            hashes += 1;
        }
        self.internal.root = self.id.node(b"RT16", 0, 0, &self.internal.supers);
        (self.internal.root, hashes + 1)
    }
}

/// Fair baseline: an incremental 4-ary tree over the same leaves (5,461 nodes = 174,752 B, leaves included).
struct LegacyMerkle4 {
    id: CellTreeId,
    nodes: Vec<[u8; 32]>, // 4096 + 1024 + 256 + 64 + 16 + 4 + 1
}

impl LegacyMerkle4 {
    fn new(cells: &[[u8; 32]]) -> Self {
        let id = CellTreeId { zone_id: 7, shard_x: 0, shard_z: 0 };
        let mut nodes: Vec<_> = cells.iter().enumerate().map(|(i, c)| id.leaf(i, c)).collect();
        nodes.resize(5461, [0; 32]);
        let mut t = Self { id, nodes };
        for i in (0..O10_SHARD_CELLS).step_by(4) {
            t.walk(i, 1);
        }
        for (lvl, step) in [(2u32, 16usize), (3, 64), (4, 256), (5, 1024), (6, 4096)] {
            for i in (0..O10_SHARD_CELLS).step_by(step) {
                t.walk(i, lvl);
            }
        }
        t
    }

    /// Rehash the level-`lvl` ancestor of cell `i` from its four children.
    fn walk(&mut self, i: usize, lvl: u32) {
        let off = |l: u32| (0..l).map(|k| O10_SHARD_CELLS >> (2 * k)).sum::<usize>();
        let (n, c) = (i >> (2 * lvl), off(lvl - 1));
        let mut b = [0u8; 24 + 128];
        b[..24].copy_from_slice(&self.id.prefix(b"M4AR", 6 - lvl as u8, n));
        for k in 0..4 {
            b[24 + k * 32..][..32].copy_from_slice(&self.nodes[c + n * 4 + k]);
        }
        self.nodes[off(lvl) + n] = blake3_256(&b);
    }

    fn edit(&mut self, i: usize, cell: &[u8; 32]) -> ([u8; 32], u64) {
        self.nodes[i] = self.id.leaf(i, cell);
        for lvl in 1..=6 {
            self.walk(i, lvl);
        }
        (self.nodes[5460], 7)
    }
}

#[derive(Clone, Copy)]
enum O10Commit {
    PresOnly { mat_idx: usize, tint: u32 },
    SimCell { cell_dag_idx: usize, shard_cell: usize, geom: u32 },
    TexRewrap { tex_idx: usize, meta_tag: u32 },
}

fn cook_tex_node(meta_tag: u32, texel_digest_lo: u64) -> (u64, u64) {
    // Texture metadata is presentation-only; sim digest depends only on immutable texel_digest_lo.
    let sim = mix_u64(0x7E01_0001, texel_digest_lo);
    let pres = mix_u64(sim, u64::from(meta_tag));
    (sim, pres)
}

fn cook_mat_node(tint: u32, phys_friction: u32, tex_sim: u64, tex_pres: u64) -> (u64, u64) {
    let sim = mix_u64(tex_sim, u64::from(phys_friction));
    let pres = mix_u64(mix_u64(tex_pres, u64::from(tint)), sim);
    (sim, pres)
}

fn cook_cell_node(geom: u32, mat_sim: u64, mat_pres: u64) -> (u64, u64) {
    let sim = mix_u64(mat_sim, u64::from(geom));
    let pres = mix_u64(mat_pres, sim);
    (sim, pres)
}

fn cook_prefab_node(
    cells: &[SalsaNode64],
    start: usize,
    len: usize,
) -> (u64, u64) {
    let mut sim = 0x9F00_1234_u64;
    let mut pres = 0x9F00_5678_u64;
    for node in &cells[start..start + len] {
        sim = mix_u64(sim, node.sim_digest_lo);
        pres = mix_u64(pres, node.pres_digest_lo);
    }
    (sim, pres)
}

fn run_o10() -> KernelReport {
    let mut rng = SplitMix64::new(0x5A99_0010_0001_u64);

    // Prepare textures (64 * 4,096 B immutable TexelBuffers), materials (128), cells (256), prefabs (16)
    let mut tex_payloads = vec![[0u8; O10_TEX_PAYLOAD_BYTES]; O10_TEX_COUNT];
    let mut tex_digests = vec![[0u8; 32]; O10_TEX_COUNT];
    let mut tex_meta_init = [0u32; O10_TEX_COUNT];
    for i in 0..O10_TEX_COUNT {
        for b in &mut tex_payloads[i] {
            *b = (rng.next_u32() & 0xFF) as u8;
        }
        tex_digests[i] = compute_texel_digest(&tex_payloads[i]);
        tex_meta_init[i] = rng.next_u32();
    }
    let mut mat_tint_init = [0u32; O10_MAT_COUNT];
    let mut mat_phys_init = [0u32; O10_MAT_COUNT];
    for i in 0..O10_MAT_COUNT {
        mat_tint_init[i] = rng.next_u32();
        mat_phys_init[i] = rng.next_u32();
    }
    let mut cell_geom_init = [0u32; O10_CELL_DAG_COUNT];
    for g in &mut cell_geom_init {
        *g = rng.next_u32();
    }

    // 4,096 shard cell payloads
    let mut shard_payloads_init = vec![[0u8; 32]; O10_SHARD_CELLS];
    for p in &mut shard_payloads_init {
        let lo = rng.next_u64().to_le_bytes();
        let hi = rng.next_u64().to_le_bytes();
        p[0..8].copy_from_slice(&lo);
        p[8..16].copy_from_slice(&hi);
        p[16..24].copy_from_slice(&lo);
        p[24..32].copy_from_slice(&hi);
    }

    // Build 32 realistic incremental commits (20 pres-only, 10 single-cell sim, 2 tex rewrap)
    let mut commits = [O10Commit::PresOnly { mat_idx: 0, tint: 0 }; 32];
    for (i, slot) in commits.iter_mut().enumerate() {
        *slot = if i < 20 {
            O10Commit::PresOnly {
                mat_idx: (i * 5) % O10_MAT_COUNT,
                tint: 0xAA00_0000u32.wrapping_add(i as u32 * 17),
            }
        } else if i < 30 {
            let k = i - 20;
            O10Commit::SimCell {
                cell_dag_idx: (k * 19) % O10_CELL_DAG_COUNT,
                shard_cell: (k * 389) % O10_SHARD_CELLS,
                geom: 0xBB00_0000u32.wrapping_add(k as u32 * 31),
            }
        } else {
            let k = i - 30;
            O10Commit::TexRewrap {
                tex_idx: (k * 7) % O10_TEX_COUNT,
                meta_tag: 0xCC00_0000u32.wrapping_add(k as u32 * 43),
            }
        };
    }

    let valid_spbp = SpbpSeg0Check64 {
        tool_digest_lo: 0x1122_3344_5566_7788,
        tool_digest_hi: 0x99AA_BBCC_DDEE_FF01,
        source_date_epoch: 1_750_000_000,
        pack_header_bytes: 256,
        boot_toc_bytes: 16_384,
        boot_leaves_bytes: 4_064,
        align64_pad_bytes: 32,
        dict1_bytes: 16_384,
        dict2_bytes: 12_288,
        dict3_bytes: 12_288,
        fsst_dict_bytes: 0, // Retired global cross-locale FSST dict -> 61,696 B (3,840 B clean slack)
        entry_count: 127,
        codec_policy_flags: 0x07,
    };

    let mut base_nodes = vec![SalsaNode64::default(); O10_DAG_NODES];
    let base_merkle4_init = LegacyMerkle4::new(&shard_payloads_init);
    let mut base_merkle4 = LegacyMerkle4::new(&shard_payloads_init);
    let mut base_nodes_init = Vec::new();
    let mut base_shard = shard_payloads_init.clone();
    let mut base_tex_meta = tex_meta_init;
    let mut base_mat_tint = mat_tint_init;
    let mut base_cell_geom = cell_geom_init;

    let mut v2_nodes_init = vec![SalsaNode64::default(); O10_DAG_NODES];
    // Initialize v2 DAG once (cold cook)
    for t in 0..O10_TEX_COUNT {
        let td = digest_lo_u64(&tex_digests[t]);
        let (s, p) = cook_tex_node(tex_meta_init[t], td);
        v2_nodes_init[t] = SalsaNode64 {
            sim_digest_lo: s,
            pres_digest_lo: p,
            key_hash_lo: t as u64,
            texel_digest_lo: td,
            verified_rev: 1,
            sim_changed_rev: 1,
            pres_changed_rev: 1,
            dep_start: 0,
            dep_len: 0,
            kind: 3,
            flags: 1,
            pad: [0; 12],
        };
    }
    for m in 0..O10_MAT_COUNT {
        let dep = m % O10_TEX_COUNT;
        let (s, p) = cook_mat_node(
            mat_tint_init[m],
            mat_phys_init[m],
            v2_nodes_init[dep].sim_digest_lo,
            v2_nodes_init[dep].pres_digest_lo,
        );
        v2_nodes_init[O10_TEX_COUNT + m] = SalsaNode64 {
            sim_digest_lo: s,
            pres_digest_lo: p,
            key_hash_lo: (O10_TEX_COUNT + m) as u64,
            texel_digest_lo: 0,
            verified_rev: 1,
            sim_changed_rev: 1,
            pres_changed_rev: 1,
            dep_start: dep as u32,
            dep_len: 1,
            kind: 2,
            flags: 0,
            pad: [0; 12],
        };
    }
    let cell_base = O10_TEX_COUNT + O10_MAT_COUNT;
    for c in 0..O10_CELL_DAG_COUNT {
        let dep = O10_TEX_COUNT + (c % O10_MAT_COUNT);
        let (s, p) = cook_cell_node(
            cell_geom_init[c],
            v2_nodes_init[dep].sim_digest_lo,
            v2_nodes_init[dep].pres_digest_lo,
        );
        v2_nodes_init[cell_base + c] = SalsaNode64 {
            sim_digest_lo: s,
            pres_digest_lo: p,
            key_hash_lo: (cell_base + c) as u64,
            texel_digest_lo: 0,
            verified_rev: 1,
            sim_changed_rev: 1,
            pres_changed_rev: 1,
            dep_start: dep as u32,
            dep_len: 1,
            kind: 1,
            flags: 0,
            pad: [0; 12],
        };
    }
    let prefab_base = cell_base + O10_CELL_DAG_COUNT;
    for pf in 0..O10_PREFAB_COUNT {
        let start = cell_base + pf * 16;
        let (s, p) = cook_prefab_node(&v2_nodes_init, start, 16);
        v2_nodes_init[prefab_base + pf] = SalsaNode64 {
            sim_digest_lo: s,
            pres_digest_lo: p,
            key_hash_lo: (prefab_base + pf) as u64,
            texel_digest_lo: 0,
            verified_rev: 1,
            sim_changed_rev: 1,
            pres_changed_rev: 1,
            dep_start: start as u32,
            dep_len: 16,
            kind: 0,
            flags: 0,
            pad: [0; 12],
        };
    }

    let v2_merkle_init = CellMerkle16::new(7, 0, 0, &shard_payloads_init);
    let mut v2_nodes = v2_nodes_init.clone();
    let mut v2_merkle = v2_merkle_init.clone();
    base_nodes_init.extend_from_slice(&v2_nodes_init);
    let mut v2_shard = shard_payloads_init.clone();
    let mut v2_tex_meta = tex_meta_init;
    let mut v2_mat_tint = mat_tint_init;
    let mut v2_cell_geom = cell_geom_init;

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut v2_pres_sim_recooks = 0u64;

    let (base_us, v2_us, base_digest, v2_digest) = measure_pair_us(
        1,
        1,
        || {
            // Reset state in place (zero alloc)
            base_tex_meta = tex_meta_init;
            base_mat_tint = mat_tint_init;
            base_cell_geom = cell_geom_init;
            base_shard.copy_from_slice(&shard_payloads_init);
            base_merkle4.nodes.copy_from_slice(&base_merkle4_init.nodes);
            base_nodes.copy_from_slice(&base_nodes_init);

            let mut ops = 0u64;
            let mut acc = 0u64;

            for &cm in &commits {
                // M6 rule (sapphire_pipeline cache): a node whose input key is unchanged is not cooked again.
                let mut dirty = [false; O10_DAG_NODES];
                match cm {
                    O10Commit::PresOnly { mat_idx, tint } => {
                        base_mat_tint[mat_idx] = tint;
                        dirty[O10_TEX_COUNT + mat_idx] = true;
                    }
                    O10Commit::SimCell {
                        cell_dag_idx,
                        shard_cell,
                        geom,
                    } => {
                        base_cell_geom[cell_dag_idx] = geom;
                        let gb = geom.to_le_bytes();
                        base_shard[shard_cell][0..4].copy_from_slice(&gb);
                        dirty[cell_base + cell_dag_idx] = true;
                        ops += base_merkle4.edit(shard_cell, &base_shard[shard_cell]).1;
                    }
                    O10Commit::TexRewrap { tex_idx, meta_tag } => {
                        base_tex_meta[tex_idx] = meta_tag;
                        dirty[tex_idx] = true;
                    }
                }
                // Only the dirty cone is cooked again; the 4-ary tree above was updated on its own path
                for t in 0..O10_TEX_COUNT {
                    if !dirty[t] {
                        continue;
                    }
                    let td = digest_lo_u64(&compute_texel_digest(&tex_payloads[t]));
                    let (s, p) = cook_tex_node(base_tex_meta[t], td);
                    base_nodes[t].sim_digest_lo = s;
                    base_nodes[t].pres_digest_lo = p;
                    ops += 1;
                }
                for m in 0..O10_MAT_COUNT {
                    let dep = m % O10_TEX_COUNT;
                    dirty[O10_TEX_COUNT + m] |= dirty[dep];
                    if !dirty[O10_TEX_COUNT + m] {
                        continue;
                    }
                    let (s, p) = cook_mat_node(
                        base_mat_tint[m],
                        mat_phys_init[m],
                        base_nodes[dep].sim_digest_lo,
                        base_nodes[dep].pres_digest_lo,
                    );
                    base_nodes[O10_TEX_COUNT + m].sim_digest_lo = s;
                    base_nodes[O10_TEX_COUNT + m].pres_digest_lo = p;
                    ops += 1;
                }
                for c in 0..O10_CELL_DAG_COUNT {
                    let dep = O10_TEX_COUNT + (c % O10_MAT_COUNT);
                    dirty[cell_base + c] |= dirty[dep];
                    if !dirty[cell_base + c] {
                        continue;
                    }
                    let (s, p) = cook_cell_node(
                        base_cell_geom[c],
                        base_nodes[dep].sim_digest_lo,
                        base_nodes[dep].pres_digest_lo,
                    );
                    base_nodes[cell_base + c].sim_digest_lo = s;
                    base_nodes[cell_base + c].pres_digest_lo = p;
                    ops += 1;
                }
                for pf in 0..O10_PREFAB_COUNT {
                    let start = cell_base + pf * 16;
                    if !dirty[start..start + 16].iter().any(|&d| d) {
                        continue;
                    }
                    let (s, p) = cook_prefab_node(&base_nodes, start, 16);
                    base_nodes[prefab_base + pf].sim_digest_lo = s;
                    base_nodes[prefab_base + pf].pres_digest_lo = p;
                    ops += 1;
                }
                let mroot = base_merkle4.nodes[5460];
                let seg0 = verify_spbp_seg0_and_slsa(&valid_spbp).unwrap_or(0);
                acc = mix_u64(acc, digest_lo_u64(&mroot) ^ u64::from(seg0));
            }
            for pf in 0..O10_PREFAB_COUNT {
                acc = mix_u64(acc, base_nodes[prefab_base + pf].sim_digest_lo);
                acc = mix_u64(acc, base_nodes[prefab_base + pf].pres_digest_lo);
            }
            base_work = ops;
            acc
        },
        || {
            // Reset v2 state in place from cold snapshot (zero alloc)
            v2_nodes.copy_from_slice(&v2_nodes_init);
            v2_merkle.internal = v2_merkle_init.internal;
            v2_merkle.leaves.copy_from_slice(&v2_merkle_init.leaves);
            v2_shard.copy_from_slice(&shard_payloads_init);
            v2_tex_meta = tex_meta_init;
            v2_mat_tint = mat_tint_init;
            v2_cell_geom = cell_geom_init;

            let mut ops = 0u64;
            let mut pres_sim_recooks = 0u64;
            let mut rev = 1u32;
            let mut acc = 0u64;

            for &cm in &commits {
                rev += 1;
                match cm {
                    O10Commit::PresOnly { mat_idx, tint } => {
                        v2_mat_tint[mat_idx] = tint;
                        let m_node = O10_TEX_COUNT + mat_idx;
                        let dep = mat_idx % O10_TEX_COUNT;
                        let (ns, np) = cook_mat_node(
                            tint,
                            mat_phys_init[mat_idx],
                            v2_nodes[dep].sim_digest_lo,
                            v2_nodes[dep].pres_digest_lo,
                        );
                        let sim_changed = ns != v2_nodes[m_node].sim_digest_lo;
                        v2_nodes[m_node].sim_digest_lo = ns;
                        v2_nodes[m_node].pres_digest_lo = np;
                        v2_nodes[m_node].verified_rev = rev;
                        ops += 1;
                        if sim_changed {
                            v2_nodes[m_node].sim_changed_rev = rev;
                            pres_sim_recooks += 1;
                        }
                        v2_nodes[m_node].pres_changed_rev = rev;
                        // Early Cutoff: ONLY update dependent cells' pres digest; 0 sim recooks!
                        let mut c = mat_idx;
                        while c < O10_CELL_DAG_COUNT {
                            let c_node = cell_base + c;
                            let np_c = mix_u64(np, v2_nodes[c_node].sim_digest_lo);
                            v2_nodes[c_node].pres_digest_lo = np_c;
                            v2_nodes[c_node].pres_changed_rev = rev;
                            v2_nodes[c_node].verified_rev = rev;
                            ops += 1;
                            let pf = c >> 4;
                            let start = cell_base + pf * 16;
                            let mut p_acc = 0x9F00_5678_u64;
                            for n in &v2_nodes[start..start + 16] {
                                p_acc = mix_u64(p_acc, n.pres_digest_lo);
                            }
                            v2_nodes[prefab_base + pf].pres_digest_lo = p_acc;
                            v2_nodes[prefab_base + pf].pres_changed_rev = rev;
                            ops += 1;
                            c += O10_MAT_COUNT;
                        }
                    }
                    O10Commit::SimCell {
                        cell_dag_idx,
                        shard_cell,
                        geom,
                    } => {
                        v2_cell_geom[cell_dag_idx] = geom;
                        let c_node = cell_base + cell_dag_idx;
                        let dep = O10_TEX_COUNT + (cell_dag_idx % O10_MAT_COUNT);
                        let (ns, np) = cook_cell_node(
                            geom,
                            v2_nodes[dep].sim_digest_lo,
                            v2_nodes[dep].pres_digest_lo,
                        );
                        v2_nodes[c_node].sim_digest_lo = ns;
                        v2_nodes[c_node].pres_digest_lo = np;
                        v2_nodes[c_node].sim_changed_rev = rev;
                        v2_nodes[c_node].pres_changed_rev = rev;
                        v2_nodes[c_node].verified_rev = rev;
                        ops += 1;
                        let pf = cell_dag_idx >> 4;
                        let start = cell_base + pf * 16;
                        let (pfs, pfp) = cook_prefab_node(&v2_nodes, start, 16);
                        v2_nodes[prefab_base + pf].sim_digest_lo = pfs;
                        v2_nodes[prefab_base + pf].pres_digest_lo = pfp;
                        ops += 1;

                        let gb = geom.to_le_bytes();
                        v2_shard[shard_cell][0..4].copy_from_slice(&gb);
                        v2_merkle.set_cell(shard_cell, &v2_shard[shard_cell]);
                        ops += 1;
                        ops += 1;
                    }
                    O10Commit::TexRewrap { tex_idx, meta_tag } => {
                        v2_tex_meta[tex_idx] = meta_tag;
                        // Immutable TexelBuffer digest already verified at ingest -> 0 payload rehash!
                        let td = v2_nodes[tex_idx].texel_digest_lo;
                        let (ns, np) = cook_tex_node(meta_tag, td);
                        let sim_changed = ns != v2_nodes[tex_idx].sim_digest_lo;
                        v2_nodes[tex_idx].sim_digest_lo = ns;
                        v2_nodes[tex_idx].pres_digest_lo = np;
                        v2_nodes[tex_idx].verified_rev = rev;
                        ops += 1;
                        if sim_changed {
                            pres_sim_recooks += 1;
                        }
                        let mut m = tex_idx;
                        while m < O10_MAT_COUNT {
                            let m_node = O10_TEX_COUNT + m;
                            let (_, np_m) = cook_mat_node(
                                v2_mat_tint[m],
                                mat_phys_init[m],
                                ns,
                                np,
                            );
                            v2_nodes[m_node].pres_digest_lo = np_m;
                            ops += 1;
                            let mut c = m;
                            while c < O10_CELL_DAG_COUNT {
                                let c_node = cell_base + c;
                                v2_nodes[c_node].pres_digest_lo =
                                    mix_u64(np_m, v2_nodes[c_node].sim_digest_lo);
                                ops += 1;
                                let pf = c >> 4;
                                let start = cell_base + pf * 16;
                                let mut p_acc = 0x9F00_5678_u64;
                                for n in &v2_nodes[start..start + 16] {
                                    p_acc = mix_u64(p_acc, n.pres_digest_lo);
                                }
                                v2_nodes[prefab_base + pf].pres_digest_lo = p_acc;
                                ops += 1;
                                c += O10_MAT_COUNT;
                            }
                            m += O10_TEX_COUNT;
                        }
                    }
                }
                let (mroot, mhashes) = v2_merkle.flush_incremental();
                ops += mhashes;
                let seg0 = verify_spbp_seg0_and_slsa(&valid_spbp).unwrap_or(0);
                acc = mix_u64(acc, digest_lo_u64(&mroot) ^ u64::from(seg0));
            }
            for pf in 0..O10_PREFAB_COUNT {
                acc = mix_u64(acc, v2_nodes[prefab_base + pf].sim_digest_lo);
                acc = mix_u64(acc, v2_nodes[prefab_base + pf].pres_digest_lo);
            }
            v2_work = ops;
            v2_pres_sim_recooks = pres_sim_recooks;
            acc
        },
    );

    // Parity & security invariant checks:
    // 1) All 16 prefab sim+pres digests match the baseline's.
    let mut dag_parity = true;
    for pf in 0..O10_PREFAB_COUNT {
        if base_nodes[prefab_base + pf].sim_digest_lo != v2_nodes[prefab_base + pf].sim_digest_lo
            || base_nodes[prefab_base + pf].pres_digest_lo != v2_nodes[prefab_base + pf].pres_digest_lo
        {
            dag_parity = false;
        }
    }
    // 2) Incremental CellMerkle16 root equals cold rebuild bit-for-bit.
    let cold_merkle16 = CellMerkle16::new(7, 0, 0, &v2_shard);
    let merkle_parity = v2_merkle.internal.root == cold_merkle16.internal.root;
    // 3) Signed shard domain separation: (-1, 0) != (0, 0).
    let neg_shard_merkle16 = CellMerkle16::new(7, -1, 0, &v2_shard);
    let signed_domain_sep = neg_shard_merkle16.internal.root != cold_merkle16.internal.root;
    // 4) Negative controls: forged TexelBuffer digest, unpinned SLSA digest, dict3 over its cap, Seg 0 over
    //    its total by one byte.
    let mut forged = tex_digests[0];
    forged[0] ^= 0x01;
    let mut tail_tampered = tex_payloads[0];
    tail_tampered[O10_TEX_PAYLOAD_BYTES - 1] ^= 0x80;
    let forged_rejected = !verify_texel_content_digest(&tex_payloads[0], &forged)
        && !verify_texel_content_digest(&tail_tampered, &tex_digests[0])
        && verify_texel_content_digest(&tex_payloads[0], &tex_digests[0]);
    let mut bad_slsa = valid_spbp;
    bad_slsa.tool_digest_lo = 0;
    bad_slsa.tool_digest_hi = 0;
    let mut overflow_seg0 = valid_spbp;
    overflow_seg0.dict3_bytes = 16_384; // over its own 12,288 B cap, so the total is not reached
    let mut full_seg0 = valid_spbp;
    full_seg0.boot_toc_bytes = 16_384 + 3_841; // 65,537 B in all
    let security_ok = forged_rejected
        && verify_spbp_seg0_and_slsa(&bad_slsa).is_err()
        && verify_spbp_seg0_and_slsa(&overflow_seg0) == Err("dict_id=3 exceeds 12 KiB Seg 0 cap")
        && verify_spbp_seg0_and_slsa(&full_seg0) == Err("SPBP v2.1 Seg 0 exceeds 65,536 B")
        && verify_spbp_seg0_and_slsa(&valid_spbp) == Ok(61_696);

    let invariant_ok =
        dag_parity && merkle_parity && signed_domain_sep && security_ok && v2_pres_sim_recooks == 0;

    // Both sides hold the texel digests, the DAG nodes and the 4,096 leaf digests; the 4-ary tree has 1,365
    // inner nodes, the 16-ary one 273.
    // Texture bytes are the same input on both sides and are not billed on either.
    let base_bytes_of = |tree: usize| (tree + tex_digests.len() * 32 + O10_DAG_NODES * size_of::<SalsaNode64>()) as u64;
    let baseline_bytes = base_bytes_of(base_merkle4.nodes.len() * 32);
    let v2_bytes = base_bytes_of(v2_merkle.leaves.len() * 32 + size_of::<CellMerkle16Internal>() + size_of::<([u64; 4], u16)>());
    let digest = mix_u64(
        mix_u64(v2_digest, digest_lo_u64(&cold_merkle16.internal.root)),
        black_box_u64(base_digest) ^ black_box_u64(v2_digest),
    );

    KernelReport {
        id: "O10",
        name: "studio_salsa_cook_merkle_v2",
        subsystem: "D20/ED3b/ED6",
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
            "Salsa depth-4 EarlyCutoff (0 pres sim-recooks), one-cell edit 3 inner hashes (16-ary) against 6 (4-ary) but 27 BLAKE3 compressions against 18, Seg0=61696B<=65536B"
        ),
    }
}

// ============================================================================
// O11: studio_undo_ofpa_hotreload_v2 (D20 ED1 / ED2a / ED3a, D41 ST2)
// ============================================================================

const O11_ACTORS: usize = 1024; // 32 leaf chunks * 32 actors/chunk -> exact 2-level 32-ary trie!
const O11_CHUNKS: usize = 32;
const O11_DRAG_TICKS: usize = 360;
const O11_DISCRETE_EDITS: usize = 16;
const O11_AI_EDITS: usize = 16;
const O11_KINDS: usize = 77;
const O11_POOLS: usize = 76;
const O11_STATUS_ROWS: usize = 2048;
const O11_OMNI_ITEMS: usize = 100_000;
const O11_OMNI_BLOCKS: usize = (O11_OMNI_ITEMS + 63) / 64; // 1,563 blocks
const O11_OMNI_WORDS: usize = (O11_OMNI_BLOCKS + 63) / 64; // 25 u64 words per trigram bucket
const O11_OMNI_BUCKETS: usize = 2048;

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActorState32 {
    pos_x: i32,
    pos_y: i32,
    pos_z: i32,
    rot_yaw: i32,
    scale_q16: u32,
    mat_id: u32,
    flags: u32,
    rev: u32,
}
const _: () = assert!(size_of::<ActorState32>() == 32);

/// 32-ary structural-sharing persistent undo arena + gesture coalescing + AiTxBranch CoW.
/// It has no size limit: the 64 MiB hot ring with a compressed cold tail (D20:24) is a target of ED2 and is
/// specified, not built.
pub struct UndoArenaV2 {
    chunks: Vec<[ActorState32; 32]>,
    chunk_owner: Vec<u32>, // root_idx that exclusively owns each chunk slot (safe across undo+branch!)
    roots: Vec<UndoTrieNode128>,
    patches: Vec<FieldPatchOp16>,
    cursor: usize, // logical index, skipping the parent redo interval during a fork
    active_gesture: u16,
    marks: Vec<[u32; 2]>, // per root: chunks.len() and patches.len() after its last edit
    gesture_patch_start: usize, // first patch of the active root
    branch: Option<AiBranch>,
    owner: std::sync::Arc<()>,
    rev: u32,
}

/// The arena hides its redo interval in place. Only a handle from this arena and this
/// particular fork can close it, even if two identical scenes have equal revisions.
#[must_use]
pub struct AiSavepoint {
    owner: std::sync::Arc<()>,
    fork_rev: u32,
}

struct AiBranch {
    fork_rev: u32,
    cursor: usize,
    chunk_len: usize,
    root_len: usize,
    patch_len: usize,
}

impl UndoArenaV2 {
    pub fn new_with_capacity(base_actors: &[ActorState32]) -> Self {
        let mut chunks = Vec::with_capacity(64);
        let mut chunk_owner = Vec::with_capacity(64);
        let mut root = UndoTrieNode128::default();
        for c in 0..O11_CHUNKS {
            let mut arr = [ActorState32::default(); 32];
            arr.copy_from_slice(&base_actors[c * 32..(c + 1) * 32]);
            root.slots[c] = c as u32;
            chunks.push(arr);
            chunk_owner.push(0);
        }
        let mut roots = Vec::with_capacity(64);
        roots.push(root);
        let mut marks = Vec::with_capacity(64);
        marks.push([O11_CHUNKS as u32, 0]);
        Self {
            chunks,
            chunk_owner,
            roots,
            patches: Vec::with_capacity(64),
            cursor: 0,
            active_gesture: 0,
            marks,
            gesture_patch_start: 0,
            branch: None,
            owner: std::sync::Arc::new(()),
            rev: base_actors.iter().map(|a| a.rev).max().unwrap_or(0).max(1),
        }
    }

    // Reuse the fixture storage between independent benchmark runs.
    fn reset_in_place(&mut self, base_actors: &[ActorState32]) {
        self.rev = self.rev.checked_add(1).expect("fixture revision limit");
        self.chunks.truncate(O11_CHUNKS);
        self.chunk_owner.truncate(O11_CHUNKS);
        for c in 0..O11_CHUNKS {
            self.chunks[c].copy_from_slice(&base_actors[c * 32..(c + 1) * 32]);
            self.chunk_owner[c] = 0;
        }
        self.roots.truncate(1);
        for c in 0..O11_CHUNKS {
            self.roots[0].slots[c] = c as u32;
        }
        self.patches.clear();
        self.cursor = 0;
        self.active_gesture = 0;
        self.marks.clear();
        self.marks.push([O11_CHUNKS as u32, 0]);
        self.gesture_patch_start = 0;
        self.branch = None;
    }

    #[inline]
    fn read_actor(&self, root_idx: u32, actor: usize) -> ActorState32 {
        let slot = self.roots[root_idx as usize].slots[actor >> 5] as usize;
        self.chunks[slot][actor & 31]
    }

    /// Roots are appended in history order. A fork hides exactly one physical
    /// interval [parent cursor + 1, root_len), keeping the parent's redo roots
    /// in place. A private root at logical distance d starts at root_len+d-1.
    /// Fork and revert therefore copy no history, even at a very old revision.
    fn root_index(&self) -> usize {
        match &self.branch {
            Some(b) if self.cursor > b.cursor => b.root_len + (self.cursor - b.cursor - 1),
            _ => self.cursor,
        }
    }

    fn history_len(&self) -> usize {
        self.roots.len() - self.branch.as_ref().map_or(0, |b| b.root_len - (b.cursor + 1))
    }

    /// What the arena keeps, by capacity.
    fn resident_bytes(&self) -> usize {
        self.chunks.capacity() * size_of::<[ActorState32; 32]>()
            + self.chunk_owner.capacity() * 4
            + self.roots.capacity() * size_of::<UndoTrieNode128>()
            + self.patches.capacity() * size_of::<FieldPatchOp16>()
            + self.marks.capacity() * size_of::<[u32; 2]>()
            + size_of::<Self>() + 2 * size_of::<usize>() // owner strong/weak counters
    }

    /// Leave a revision available to close an open branch, even at exhaustion.
    fn can_change(&self) -> bool {
        self.rev.checked_add(if self.branch.is_some() { 2 } else { 1 }).is_some()
    }

    pub fn revision(&self) -> u32 { self.rev }

    /// Applies an edit, coalescing continuous 120 Hz drags sharing `gesture != 0` into 1 entry. Returns the
    /// 32 B records written or copied; a root of 128 B counts as four.
    pub fn apply_edit(&mut self, actor: usize, field: u16, gesture: u16, new_val: u32) -> Option<u64> {
        if !self.can_change() || actor >= O11_ACTORS || field > 2
            || [self.roots.len(), self.chunks.len(), self.patches.len()].iter().any(|&n| n >= u32::MAX as usize)
        {
            return None;
        }
        let mut copies = 1u64;
        let root_idx = self.root_index();
        let chunk_idx = actor >> 5;
        let lane = actor & 31;

        let can_coalesce = gesture != 0 && self.active_gesture == gesture && root_idx > 0;

        let target_root_idx = if can_coalesce {
            root_idx
        } else {
            if self.cursor + 1 < self.history_len() {
                // Discard even the branch's abandoned redo roots, but never
                // its parent's saved tail when editing at the fork.
                let [chunks, patches] = self.marks[root_idx];
                let (roots, chunks, patches) = match &self.branch {
                    Some(b) if self.cursor == b.cursor => (b.root_len, b.chunk_len, b.patch_len),
                    _ => (root_idx + 1, chunks as usize, patches as usize),
                };
                self.truncate(roots, chunks, patches);
            }
            self.gesture_patch_start = self.patches.len();
            let new_root = self.roots[root_idx];
            copies += (size_of::<UndoTrieNode128>() / size_of::<ActorState32>()) as u64;
            let nr = self.roots.len();
            self.roots.push(new_root);
            self.marks.push([0; 2]);
            self.cursor += 1;
            nr
        };

        // Copy-on-write ONLY if the chunk is not exclusively owned by `target_root_idx`!
        let cur_slot = self.roots[target_root_idx].slots[chunk_idx];
        let write_slot = if self.chunk_owner[cur_slot as usize] != target_root_idx as u32 {
            let cloned = self.chunks[cur_slot as usize];
            let ns = self.chunks.len() as u32;
            self.chunks.push(cloned);
            self.chunk_owner.push(target_root_idx as u32);
            self.roots[target_root_idx].slots[chunk_idx] = ns;
            copies += 32;
            ns as usize
        } else {
            cur_slot as usize
        };

        let a = &mut self.chunks[write_slot][lane];
        let old_val = match field {
            0 => {
                let o = a.pos_x as u32;
                a.pos_x = new_val as i32;
                o
            }
            1 => {
                let o = a.rot_yaw as u32;
                a.rot_yaw = new_val as i32;
                o
            }
            _ => {
                let o = a.mat_id;
                a.mat_id = new_val;
                o
            }
        };
        self.rev += 1;
        a.rev = self.rev;
        self.active_gesture = gesture;

        // Coalesce patch entry by (gesture, actor, field) ONLY within active coalesced root
        if can_coalesce {
            if let Some(existing) = self.patches[self.gesture_patch_start..]
                .iter_mut()
                .find(|p| p.actor == actor as u32 && p.field == field)
            {
                existing.new_v = new_val;
                self.marks[target_root_idx][0] = self.chunks.len() as u32;
                return Some(copies);
            }
        }
        self.patches.push(FieldPatchOp16 {
            actor: actor as u32,
            field,
            gesture,
            old_v: old_val,
            new_v: new_val,
        });
        self.marks[target_root_idx] = [self.chunks.len() as u32, self.patches.len() as u32];
        Some(copies)
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_change() || self.cursor == self.branch.as_ref().map_or(0, |b| b.cursor) {
            return false; // an AI branch cannot undo the edits that were there before it
        }
        self.cursor -= 1;
        self.active_gesture = 0; // never coalesce new post-undo edits into an earlier gesture!
        self.rev += 1; // monotonic forward revision on undo!
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_change() || self.cursor + 1 >= self.history_len() {
            return false;
        }
        self.cursor += 1;
        self.active_gesture = 0;
        self.rev += 1;
        true
    }

    fn truncate(&mut self, roots: usize, chunks: usize, patches: usize) {
        self.chunks.truncate(chunks);
        self.chunk_owner.truncate(chunks);
        self.roots.truncate(roots);
        self.marks.truncate(roots);
        self.patches.truncate(patches);
    }

    /// Hide the parent's redo tail immediately, including before the first
    /// branch edit. A fork is a gesture boundary and reserves its closing revision.
    pub fn fork_ai_branch(&mut self) -> Option<AiSavepoint> {
        if self.branch.is_some() { return None; }
        self.rev.checked_add(2)?;
        self.rev += 1;
        self.branch = Some(AiBranch {
            fork_rev: self.rev,
            cursor: self.cursor,
            chunk_len: self.chunks.len(),
            root_len: self.roots.len(),
            patch_len: self.patches.len(),
        });
        self.active_gesture = 0;
        Some(AiSavepoint { owner: self.owner.clone(), fork_rev: self.rev })
    }

    fn close(&mut self, sp: &AiSavepoint) -> Option<AiBranch> {
        if !std::sync::Arc::ptr_eq(&sp.owner, &self.owner) || sp.fork_rev != self.branch.as_ref()?.fork_rev {
            return None;
        }
        self.active_gesture = 0;
        self.rev += 1; // reserved at fork and by every intermediate edit, undo or redo
        self.branch.take()
    }

    fn restore_parent(&mut self, b: AiBranch) {
        self.cursor = b.cursor;
        self.truncate(b.root_len, b.chunk_len, b.patch_len);
    }

    pub fn revert_ai_branch(&mut self, sp: &AiSavepoint) -> bool {
        let Some(b) = self.close(sp) else { return false };
        self.restore_parent(b);
        true
    }

    /// Commit the reviewed tip as one undoable transaction. Roots of intermediate
    /// gestures, branch redo and the superseded parent future are all reclaimed.
    pub fn accept_ai_branch(&mut self, sp: &AiSavepoint, reviewed_rev: u32) -> bool {
        if reviewed_rev != self.rev { return false; }
        let tip_index = self.root_index(); // the parent gap closes with the branch
        let Some(b) = self.close(sp) else { return false };
        let base = b.cursor;
        let mut root = self.roots[base];
        let tip = self.roots[tip_index];
        let fields = |a: ActorState32| [a.pos_x as u32, a.rot_yaw as u32, a.mat_id];
        let mut moves = [(0u32, 0usize); O11_CHUNKS];
        let mut count = 0;
        for (i, &src) in tip.slots.iter().enumerate() {
            let old = root.slots[i];
            if old != src && self.chunks[old as usize].iter().zip(&self.chunks[src as usize])
                .any(|(&a, &z)| fields(a) != fields(z))
            {
                moves[count] = (src, i);
                count += 1;
            }
        }
        if count == 0 {
            self.restore_parent(b); // an unchanged preview cannot destroy redo
            return true;
        }
        // Source slots lie past the base. Moving in ascending order guarantees
        // dst <= src and never overwrites an unread slot. No second scene copy.
        moves[..count].sort_unstable();
        let [chunk_end, patch_end] = self.marks[base];
        self.patches.truncate(patch_end as usize);
        let next = (base + 1) as u32;
        for (offset, &(src, i)) in moves[..count].iter().enumerate() {
            let dst = chunk_end as usize + offset;
            debug_assert!(dst <= src as usize);
            let mut chunk = self.chunks[src as usize];
            for (lane, actor) in chunk.iter_mut().enumerate() {
                let prev = self.chunks[root.slots[i] as usize][lane];
                let old = fields(prev);
                let new = fields(*actor);
                actor.rev = if new == old { prev.rev } else { self.rev };
                for field in 0..3 {
                    if old[field] != new[field] {
                        self.patches.push(FieldPatchOp16 {
                            actor: (32 * i + lane) as u32, field: field as u16,
                            gesture: 0, old_v: old[field], new_v: new[field],
                        });
                    }
                }
            }
            self.chunks[dst] = chunk;
            self.chunk_owner[dst] = next;
            root.slots[i] = dst as u32;
        }
        self.truncate(base + 1, chunk_end as usize + count, self.patches.len());
        self.roots.push(root);
        self.marks.push([self.chunks.len() as u32, self.patches.len() as u32]);
        self.cursor = b.cursor + 1;
        true
    }

    pub fn digest_current(&self) -> u64 {
        let root_idx = self.root_index() as u32;
        let mut h = 0xA11A_0011_u64;
        for a in 0..O11_ACTORS {
            let st = self.read_actor(root_idx, a);
            h = mix_u64(h, (st.pos_x as u32 as u64) | ((st.rot_yaw as u32 as u64) << 32));
            h = mix_u64(h, u64::from(st.mat_id));
        }
        h
    }
}

/// Validates crash-recovery journal entry: strict monotonic `new_rev > old_rev` & safe relative path.
pub fn validate_recovery_journal_entry(path: &str, old_rev: u32, new_rev: u32) -> bool {
    if new_rev <= old_rev {
        return false;
    }
    if path.is_empty() || path.starts_with('/') || path.contains('\0') {
        return false;
    }
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
    }
    true
}

/// Morton 4-way OFPA R-Tree over 1,024 packed 16 B actors.
struct OfpaRTree {
    actors: Vec<OfpaActorBox16>,   // 1024 * 16 B sorted by Morton code
    l1: Vec<OfpaRTreeNode32>,      // 256 nodes (4 actors each)
    l2: Vec<OfpaRTreeNode32>,      // 64 nodes
    l3: Vec<OfpaRTreeNode32>,      // 16 nodes
    l4: Vec<OfpaRTreeNode32>,      // 4 nodes
    root: OfpaRTreeNode32,         // 1 root node
}

impl OfpaRTree {
    fn build(mut actors: Vec<OfpaActorBox16>) -> Self {
        actors.sort_unstable_by_key(|a| (a.morton, a.actor_id));
        let mut l1 = Vec::with_capacity(256);
        for i in 0..256 {
            let base = i * 4;
            let mut n = OfpaRTreeNode32 {
                min_x: i32::MAX,
                min_z: i32::MAX,
                max_x: i32::MIN,
                max_z: i32::MIN,
                children: [base as u32, (base + 1) as u32, (base + 2) as u32, (base + 3) as u32],
            };
            for c in 0..4 {
                let a = actors[base + c];
                n.min_x = n.min_x.min(i32::from(a.min_x));
                n.min_z = n.min_z.min(i32::from(a.min_z));
                n.max_x = n.max_x.max(i32::from(a.max_x));
                n.max_z = n.max_z.max(i32::from(a.max_z));
            }
            l1.push(n);
        }
        let fold = |src: &[OfpaRTreeNode32]| -> Vec<OfpaRTreeNode32> {
            let cnt = src.len() / 4;
            let mut out = Vec::with_capacity(cnt);
            for i in 0..cnt {
                let base = i * 4;
                let mut n = OfpaRTreeNode32 {
                    min_x: i32::MAX,
                    min_z: i32::MAX,
                    max_x: i32::MIN,
                    max_z: i32::MIN,
                    children: [base as u32, (base + 1) as u32, (base + 2) as u32, (base + 3) as u32],
                };
                for c in 0..4 {
                    let ch = src[base + c];
                    n.min_x = n.min_x.min(ch.min_x);
                    n.min_z = n.min_z.min(ch.min_z);
                    n.max_x = n.max_x.max(ch.max_x);
                    n.max_z = n.max_z.max(ch.max_z);
                }
                out.push(n);
            }
            out
        };
        let l2 = fold(&l1);
        let l3 = fold(&l2);
        let l4 = fold(&l3);
        let root = fold(&l4)[0];
        Self {
            actors,
            l1,
            l2,
            l3,
            l4,
            root,
        }
    }

    #[inline]
    fn overlaps(ax0: i32, az0: i32, ax1: i32, az1: i32, bx0: i32, bz0: i32, bx1: i32, bz1: i32) -> bool {
        ax0 <= bx1 && ax1 >= bx0 && az0 <= bz1 && az1 >= bz0
    }

    fn query(&self, qx0: i32, qz0: i32, qx1: i32, qz1: i32, out_ids: &mut Vec<u32>) -> u64 {
        out_ids.clear();
        let mut checks = 1u64;
        if !Self::overlaps(
            self.root.min_x,
            self.root.min_z,
            self.root.max_x,
            self.root.max_z,
            qx0,
            qz0,
            qx1,
            qz1,
        ) {
            return checks;
        }
        for &i4 in &self.root.children {
            let n4 = self.l4[i4 as usize];
            checks += 1;
            if !Self::overlaps(n4.min_x, n4.min_z, n4.max_x, n4.max_z, qx0, qz0, qx1, qz1) {
                continue;
            }
            for &i3 in &n4.children {
                let n3 = self.l3[i3 as usize];
                checks += 1;
                if !Self::overlaps(n3.min_x, n3.min_z, n3.max_x, n3.max_z, qx0, qz0, qx1, qz1) {
                    continue;
                }
                for &i2 in &n3.children {
                    let n2 = self.l2[i2 as usize];
                    checks += 1;
                    if !Self::overlaps(n2.min_x, n2.min_z, n2.max_x, n2.max_z, qx0, qz0, qx1, qz1) {
                        continue;
                    }
                    for &i1 in &n2.children {
                        let n1 = self.l1[i1 as usize];
                        checks += 1;
                        if !Self::overlaps(
                            n1.min_x, n1.min_z, n1.max_x, n1.max_z, qx0, qz0, qx1, qz1,
                        ) {
                            continue;
                        }
                        for &ia in &n1.children {
                            let a = self.actors[ia as usize];
                            checks += 1;
                            if Self::overlaps(
                                i32::from(a.min_x),
                                i32::from(a.min_z),
                                i32::from(a.max_x),
                                i32::from(a.max_z),
                                qx0,
                                qz0,
                                qx1,
                                qz1,
                            ) {
                                out_ids.push(a.actor_id);
                            }
                        }
                    }
                }
            }
        }
        checks
    }
}

/// The 64 sub-tiles (16 m each) of a 128 m nav tile that a changed box dirties. The box is in centimetres
/// from the tile corner; the halo is `walkable_radius + 3` nav cells of 12.5 cm, rounded up.
pub fn nav_halo_dirty_mask(min_x_cm: i32, min_z_cm: i32, max_x_cm: i32, max_z_cm: i32, walkable_radius: i32) -> u64 {
    const TILE_CM: i32 = 12_800;
    let halo = ((walkable_radius + 3) * 25 + 1) / 2;
    let (x0, z0, x1, z1) = (min_x_cm - halo, min_z_cm - halo, max_x_cm + halo, max_z_cm + halo);
    if x1 < 0 || z1 < 0 || x0 >= TILE_CM || z0 >= TILE_CM {
        return 0;
    }
    let sub_tile = |cm: i32| cm.clamp(0, TILE_CM - 1) / 1_600;
    let mut mask = 0u64;
    for tz in sub_tile(z0)..=sub_tile(z1) {
        for tx in sub_tile(x0)..=sub_tile(x1) {
            mask |= 1u64 << (tz * 8 + tx);
        }
    }
    mask
}

/// AssetEpochLedgerV2: 77 kinds in 76 pools, one read for every request of an asset, revival of an asset that
/// is still draining, and a server replacement that only raises the generation.
pub struct AssetEpochLedgerV2 {
    pub pool_bytes: [u64; O11_POOLS],
    pub pool_caps: [u64; O11_POOLS],
    pub incarnation_gen: u32,
    pub slots: Vec<EpochSlot16>,
    pub coalesced_reads: u32,
    pub revived_retiring: u32,
}

const SLOT_FREE: u16 = 0;
const SLOT_READING: u16 = 1;
const SLOT_READY: u16 = 2;
const SLOT_RETIRING: u16 = 3;
const SLOT_MAX_WAITERS: u16 = 0x3FFF;

impl AssetEpochLedgerV2 {
    pub fn new(capacity: usize) -> Self {
        Self {
            pool_bytes: [0u64; O11_POOLS],
            pool_caps: std::array::from_fn(|i| 32_768 + (i as u64) * 1024),
            incarnation_gen: 1,
            slots: vec![EpochSlot16::default(); capacity],
            coalesced_reads: 0,
            revived_retiring: 0,
        }
    }

    pub fn reset(&mut self) {
        self.pool_bytes = [0u64; O11_POOLS];
        self.incarnation_gen = 1;
        self.slots.fill(EpochSlot16::default());
        self.coalesced_reads = 0;
        self.revived_retiring = 0;
    }

    /// 77 active AssetKinds on 76 pools: TextureLevel (dense 25, wire 26) shares Texture (pool 1, wire 2)
    /// per D20:58. `None` for a number that is no kind.
    #[inline]
    pub fn kind_to_pool(kind: u16) -> Option<usize> {
        match kind as usize {
            25 => Some(1),
            k @ 0..=24 => Some(k),
            k @ 26..O11_KINDS => Some(k - 1),
            _ => None,
        }
    }

    /// An occupied slot of an older server is draining, whatever it did before the replacement.
    pub fn state(&self, slot_idx: usize) -> u16 {
        let s = &self.slots[slot_idx];
        match s.state_and_waiters & 0x3 {
            SLOT_FREE => SLOT_FREE,
            _ if s.generation != self.incarnation_gen => SLOT_RETIRING,
            state => state,
        }
    }

    /// Asks for an asset in a slot. Joins a read in flight, revives the same asset while it drains, or starts
    /// a read in a free slot within the pool's cap. A slot that holds another asset is refused.
    pub fn request_asset(
        &mut self,
        slot_idx: usize,
        asset_id: u32,
        kind: u16,
        size_bytes: u32,
    ) -> Result<u16, &'static str> {
        let pool = Self::kind_to_pool(kind).ok_or("invalid asset kind")?;
        let state = self.state(slot_idx);
        let s = &mut self.slots[slot_idx];
        if state != SLOT_FREE {
            if s.asset_id != asset_id || s.generation != self.incarnation_gen {
                return Err("slot still pinned: retire and drain first");
            }
            if s.kind != kind || s.size_bytes != size_bytes {
                return Err("asset identity mismatch");
            }
            if state == SLOT_RETIRING {
                s.state_and_waiters = SLOT_READY | (1 << 2);
                self.revived_retiring += 1;
                return Ok(SLOT_READY);
            }
            let waiters = s.state_and_waiters >> 2;
            if waiters == SLOT_MAX_WAITERS {
                return Err("waiter count full");
            }
            s.state_and_waiters = state | ((waiters + 1) << 2);
            self.coalesced_reads += u32::from(state == SLOT_READING);
            return Ok(state);
        }
        let used = self.pool_bytes[pool] + u64::from(size_bytes);
        if used > self.pool_caps[pool] {
            return Err("pool budget cap exceeded");
        }
        self.pool_bytes[pool] = used;
        *s = EpochSlot16 {
            asset_id,
            kind,
            state_and_waiters: SLOT_READING | (1 << 2),
            generation: self.incarnation_gen,
            size_bytes,
        };
        Ok(SLOT_READING)
    }

    /// The end of a read. `false`, and nothing changes, unless the slot still waits for this very read.
    pub fn complete_read(&mut self, slot_idx: usize, asset_id: u32, generation: u32) -> bool {
        let reading = self.state(slot_idx) == SLOT_READING;
        let s = &mut self.slots[slot_idx];
        if !reading || s.asset_id != asset_id || s.generation != generation {
            return false;
        }
        s.state_and_waiters += SLOT_READY - SLOT_READING;
        true
    }

    pub fn begin_retire(&mut self, slot_idx: usize) {
        if self.state(slot_idx) == SLOT_READY {
            self.slots[slot_idx].state_and_waiters = SLOT_RETIRING;
        }
    }

    /// The last user of a draining slot is gone: frees its bytes and the slot, also after a replacement.
    pub fn finish_retire(&mut self, slot_idx: usize, asset_id: u32, generation: u32) -> bool {
        let s = self.slots[slot_idx];
        if self.state(slot_idx) != SLOT_RETIRING || s.asset_id != asset_id || s.generation != generation {
            return false;
        }
        let pool = Self::kind_to_pool(s.kind).expect("request_asset checked the kind");
        self.pool_bytes[pool] -= u64::from(s.size_bytes);
        self.slots[slot_idx] = EpochSlot16::default();
        true
    }

    /// Server replacement without a sweep: every slot of the old generation now reads as draining (`state`).
    pub fn replace_server_o1(&mut self) -> Result<(), &'static str> {
        self.incarnation_gen = self.incarnation_gen.checked_add(1).ok_or("server generations used up")?;
        Ok(())
    }
}

/// One leaf of `ChunkedBTree64`: up to 64 rows sorted by key.
#[derive(Clone)]
struct StatusChunk64 {
    keys: [u32; 64],
    vals: [u32; 64],
    len: usize,
}

impl StatusChunk64 {
    fn from_rows(rows: &[(u32, u32)]) -> Self {
        let mut ch = Self { keys: [0; 64], vals: [0; 64], len: rows.len() };
        for (i, &(k, v)) in rows.iter().enumerate() {
            (ch.keys[i], ch.vals[i]) = (k, v);
        }
        ch
    }

    fn rows(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.keys.iter().copied().zip(self.vals.iter().copied()).take(self.len)
    }

    fn find(&self, key: u32) -> Result<usize, usize> {
        self.keys[..self.len].binary_search(&key)
    }

    /// Both return the rows moved.
    fn insert(&mut self, pos: usize, key: u32, val: u32) -> u64 {
        self.keys.copy_within(pos..self.len, pos + 1);
        self.vals.copy_within(pos..self.len, pos + 1);
        (self.keys[pos], self.vals[pos]) = (key, val);
        self.len += 1;
        (self.len - pos) as u64
    }

    fn remove(&mut self, pos: usize) -> u64 {
        self.keys.copy_within(pos + 1..self.len, pos);
        self.vals.copy_within(pos + 1..self.len, pos);
        self.len -= 1;
        (self.len - pos) as u64
    }
}

/// Comparisons of a binary search over `n` sorted rows.
fn search_steps(n: usize) -> u64 {
    u64::from(usize::BITS - n.leading_zeros())
}

/// ChunkedBTree64 for LiveLink `Batch::publish`: a directory of shared leaves of up to 64 rows. A publish
/// copies the directory and the leaves it changes; an older root keeps its own rows.
#[derive(Clone)]
struct ChunkedBTree64 {
    chunks: Vec<Arc<StatusChunk64>>,
}

impl ChunkedBTree64 {
    fn from_sorted(pairs: &[(u32, u32)]) -> Self {
        Self { chunks: pairs.chunks(48).map(|rows| Arc::new(StatusChunk64::from_rows(rows))).collect() }
    }

    /// The next root after `batch` (`None` removes a key), and its work: directory entries and rows copied or
    /// moved, and comparisons.
    fn publish(&self, batch: &[(u32, Option<u32>)]) -> (Self, u64) {
        let mut next = self.clone();
        let mut work = next.chunks.len() as u64;
        for &(key, val) in batch {
            work += match val {
                Some(val) => next.upsert(key, val),
                None => next.remove(key),
            };
        }
        (next, work)
    }

    fn chunk_of(&self, key: u32) -> usize {
        self.chunks.partition_point(|c| c.keys[0] <= key).saturating_sub(1)
    }

    /// A leaf to write to, copied first if another root shares it.
    fn own_chunk(&mut self, i: usize) -> (&mut StatusChunk64, u64) {
        let shared = Arc::strong_count(&self.chunks[i]) > 1;
        let ch = Arc::make_mut(&mut self.chunks[i]);
        let copied = if shared { ch.len as u64 } else { 0 };
        (ch, copied)
    }

    fn upsert(&mut self, key: u32, val: u32) -> u64 {
        if self.chunks.is_empty() {
            self.chunks.push(Arc::new(StatusChunk64::from_rows(&[(key, val)])));
            return 1;
        }
        let i = self.chunk_of(key);
        let dir_len = self.chunks.len();
        let (ch, copied) = self.own_chunk(i);
        let mut work = search_steps(dir_len) + search_steps(ch.len) + copied;
        match ch.find(key) {
            Ok(pos) => ch.vals[pos] = val,
            Err(pos) if ch.len < 64 => work += ch.insert(pos, key, val),
            Err(pos) => {
                // Split 64 -> 32 + 32
                let rows: Vec<_> = ch.rows().skip(32).collect();
                let mut right = StatusChunk64::from_rows(&rows);
                ch.len = 32;
                work += 32 + if pos <= 32 { ch.insert(pos, key, val) } else { right.insert(pos - 32, key, val) };
                self.chunks.insert(i + 1, Arc::new(right));
                work += (dir_len - i) as u64;
            }
        }
        work
    }

    fn remove(&mut self, key: u32) -> u64 {
        if self.chunks.is_empty() {
            return 0;
        }
        let i = self.chunk_of(key);
        let dir_len = self.chunks.len();
        let mut work = search_steps(dir_len) + search_steps(self.chunks[i].len);
        let Ok(pos) = self.chunks[i].find(key) else { return work };
        let (ch, copied) = self.own_chunk(i);
        work += copied + ch.remove(pos);
        if ch.len == 0 {
            self.chunks.remove(i);
        } else if ch.len < 32 && dir_len > 1 {
            // Under half full: join a neighbour, or share its rows when both do not fit in one leaf
            let a = i.min(dir_len - 2);
            let rows: Vec<_> = self.chunks[a].rows().chain(self.chunks[a + 1].rows()).collect();
            let half = if rows.len() <= 64 { rows.len() } else { rows.len() / 2 };
            let leaves = rows.chunks(half.max(rows.len() - half)).map(|r| Arc::new(StatusChunk64::from_rows(r)));
            work += rows.len() as u64;
            self.chunks.splice(a..a + 2, leaves);
        }
        work
    }

    fn rows(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.chunks.iter().flat_map(|c| c.rows())
    }

    /// Directory and leaves, without the leaves that `other` already holds.
    fn bytes_beside(&self, other: Option<&Self>) -> usize {
        let held = |c: &Arc<StatusChunk64>| other.is_some_and(|o| o.chunks.iter().any(|x| Arc::ptr_eq(x, c)));
        self.chunks.capacity() * size_of::<Arc<StatusChunk64>>()
            + self.chunks.iter().filter(|c| !held(c)).count() * size_of::<StatusChunk64>()
    }
}

/// Sorted MeshHandle16 pose-resend filter (guarantees sorted binary_search without u8 truncation).
pub fn filter_sorted_mesh_handles(keys: &mut [MeshHandle16], probe: MeshHandle16) -> bool {
    keys.sort_unstable();
    keys.binary_search(&probe).is_ok()
}

/// Trigram block-bitset index over 100,000 names. It finds the top 16 names that hold the query exactly,
/// ranked by match position, then name id, from the third letter. Ranking with a typo is ED2a work.
struct StudioOmniIndex {
    names: Vec<[u8; 16]>,                        // 100,000 * 16 B
    block_bits: Vec<[u64; O11_OMNI_WORDS]>,      // 2,048 buckets * 25 u64 = 409,600 B
    index_build_us: f64,                         // the bitsets alone, without making the names
}

#[inline]
fn trigram_bucket(a: u8, b: u8, c: u8) -> usize {
    let v = (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c);
    let h = v.wrapping_mul(0x9E37_79B1) >> 21;
    (h as usize) & (O11_OMNI_BUCKETS - 1)
}

#[inline]
fn find_subslice_16(hay: &[u8; 16], needle: &[u8]) -> Option<usize> {
    let n = needle.len();
    if n == 0 || n > 16 {
        return None;
    }
    let last = 16 - n;
    for i in 0..=last {
        if &hay[i..i + n] == needle {
            return Some(i);
        }
    }
    None
}

impl StudioOmniIndex {
    fn build() -> Self {
        const PREFIXES: [&[u8; 4]; 16] = [
            b"act_", b"mat_", b"tex_", b"qst_", b"nav_", b"sfx_", b"vfx_", b"prf_",
            b"hud_", b"loc_", b"cam_", b"rig_", b"anm_", b"col_", b"lgt_", b"zon_",
        ];
        const ROOTS: [&[u8; 4]; 16] = [
            b"keep", b"harb", b"gate", b"bell", b"ston", b"wood", b"iron", b"fire",
            b"wind", b"mist", b"dock", b"hall", b"wall", b"arch", b"rune", b"peak",
        ];
        const TAGS: [&[u8; 4]; 16] = [
            b"west", b"east", b"high", b"deep", b"gold", b"dark", b"moss", b"ashx",
            b"pine", b"salt", b"dusk", b"dawn", b"core", b"edge", b"vale", b"ford",
        ];

        let mut names = Vec::with_capacity(O11_OMNI_ITEMS);
        for i in 0..O11_OMNI_ITEMS {
            // Ordered by prefix & root so 64-item blocks have tight trigram locality!
            let p_idx = (i / 6250) & 15;
            let r_idx = ((i / 390) % 16) & 15;
            let t_idx = ((i / 24) % 16) & 15;
            let num = i % 10000;
            let mut name = [0u8; 16];
            name[0..4].copy_from_slice(PREFIXES[p_idx]);
            name[4..8].copy_from_slice(ROOTS[r_idx]);
            name[8..12].copy_from_slice(TAGS[t_idx]);
            name[12] = b'0' + ((num / 1000) % 10) as u8;
            name[13] = b'0' + ((num / 100) % 10) as u8;
            name[14] = b'0' + ((num / 10) % 10) as u8;
            name[15] = b'0' + (num % 10) as u8;
            names.push(name);
        }

        let start = Instant::now();
        let mut block_bits = vec![[0u64; O11_OMNI_WORDS]; O11_OMNI_BUCKETS];
        for (i, name) in names.iter().enumerate() {
            let blk = i >> 6;
            let w = blk >> 6;
            let bit = 1u64 << (blk & 63);
            for k in 0..=13 {
                let bkt = trigram_bucket(name[k], name[k + 1], name[k + 2]);
                block_bits[bkt][w] |= bit;
            }
        }
        Self { names, block_bits, index_build_us: start.elapsed().as_nanos() as f64 * 1e-3 }
    }

    /// Finds nothing below three letters: the editor lists the 16 most recent items there.
    fn search_top16(&self, query: &[u8], out: &mut [(u8, u32); 16]) -> (usize, u64) {
        if query.len() < 3 {
            return (0, 0);
        }
        let mut mask = [!0u64; O11_OMNI_WORDS];
        let tail_bits = O11_OMNI_BLOCKS & 63;
        if tail_bits != 0 {
            mask[O11_OMNI_WORDS - 1] = (1u64 << tail_bits) - 1;
        }
        let mut work = 0u64;
        for k in 0..=(query.len() - 3) {
            let bkt = trigram_bucket(query[k], query[k + 1], query[k + 2]);
            let bits = &self.block_bits[bkt];
            for w in 0..O11_OMNI_WORDS {
                mask[w] &= bits[w];
            }
            work += O11_OMNI_WORDS as u64;
        }
        let mut count = 0usize;
        for w in 0..O11_OMNI_WORDS {
            let mut m = mask[w];
            while m != 0 {
                let tz = m.trailing_zeros() as usize;
                m &= m - 1;
                let blk = (w << 6) | tz;
                let start = blk << 6;
                let end = (start + 64).min(O11_OMNI_ITEMS);
                for idx in start..end {
                    work += 1;
                    if let Some(pos) = find_subslice_16(&self.names[idx], query) {
                        let cand = (pos as u8, idx as u32);
                        if count < 16 {
                            out[count] = cand;
                            count += 1;
                            // Keep sorted insertion order (pos, idx)
                            let mut j = count - 1;
                            while j > 0 && out[j] < out[j - 1] {
                                out.swap(j, j - 1);
                                j -= 1;
                            }
                        } else if cand < out[15] {
                            out[15] = cand;
                            let mut j = 15;
                            while j > 0 && out[j] < out[j - 1] {
                                out.swap(j, j - 1);
                                j -= 1;
                            }
                        }
                    }
                }
            }
        }
        (count, work)
    }

    fn search_linear_top16(&self, query: &[u8], out: &mut [(u8, u32); 16]) -> (usize, u64) {
        if query.len() < 3 {
            return (0, 0);
        }
        let mut count = 0usize;
        for idx in 0..O11_OMNI_ITEMS {
            if let Some(pos) = find_subslice_16(&self.names[idx], query) {
                let cand = (pos as u8, idx as u32);
                if count < 16 {
                    out[count] = cand;
                    count += 1;
                    let mut j = count - 1;
                    while j > 0 && out[j] < out[j - 1] {
                        out.swap(j, j - 1);
                        j -= 1;
                    }
                } else if cand < out[15] {
                    out[15] = cand;
                    let mut j = 15;
                    while j > 0 && out[j] < out[j - 1] {
                        out.swap(j, j - 1);
                        j -= 1;
                    }
                }
            }
        }
        (count, O11_OMNI_ITEMS as u64)
    }
}

fn run_o11() -> KernelReport {
    let mut rng = SplitMix64::new(0x5A99_0011_0001_u64);

    // 1) Base 1,024-actor scene + OFPA boxes
    let mut base_scene = vec![ActorState32::default(); O11_ACTORS];
    let mut ofpa_boxes = Vec::with_capacity(O11_ACTORS);
    for i in 0..O11_ACTORS {
        let x = (rng.next_u32() % 120) as i32;
        let z = (rng.next_u32() % 120) as i32;
        base_scene[i] = ActorState32 {
            pos_x: x * 100,
            pos_y: 0,
            pos_z: z * 100,
            rot_yaw: (rng.next_u32() % 360) as i32,
            scale_q16: 65536,
            mat_id: (i as u32) & 63,
            flags: 1,
            rev: 1,
        };
        ofpa_boxes.push(OfpaActorBox16 {
            morton: morton2_encode(x as u16, z as u16),
            actor_id: i as u32,
            min_x: x as i16,
            min_z: z as i16,
            max_x: (x + 2) as i16,
            max_z: (z + 2) as i16,
        });
    }
    let ofpa_rtree = OfpaRTree::build(ofpa_boxes.clone());

    // 2) 32 OFPA AABB queries
    let mut queries = [(0i32, 0i32, 0i32, 0i32); 32];
    for q in &mut queries {
        let x0 = (rng.next_u32() % 112) as i32;
        let z0 = (rng.next_u32() % 112) as i32;
        *q = (x0, z0, x0 + 10, z0 + 10);
    }

    // 3) LiveLink initial 2,048 sorted rows + 32 sparse updates
    let mut status_init = Vec::with_capacity(O11_STATUS_ROWS);
    for i in 0..O11_STATUS_ROWS {
        status_init.push(((i as u32) * 4, (i as u32) ^ 0x5555));
    }
    let status_updates: [(u32, Option<u32>); 32] =
        std::array::from_fn(|i| (i as u32 * 250 + 1, Some(0x9000 + i as u32)));

    // 4) 100k-item Omnisearch index & 4 realistic queries
    let omni = StudioOmniIndex::build();
    let omni_queries: [&[u8]; 4] = [b"harbwest", b"qst_bell", b"mat_iron", b"sfx_wind"];

    // One snapshot for the start, the drag (M6 keeps one drag as one step), each discrete edit and the AI trial
    let mut base_snapshots: Vec<Vec<ActorState32>> =
        (0..(1 + 1 + O11_DISCRETE_EDITS + 1)).map(|_| base_scene.clone()).collect();
    let mut base_status_buf = Vec::with_capacity(O11_STATUS_ROWS + 64);
    let mut base_hit_buf = Vec::with_capacity(O11_ACTORS);
    let mut base_omni_out = [(0u8, 0u32); 16];

    let mut v2_undo = UndoArenaV2::new_with_capacity(&base_scene);
    let mut v2_hit_buf = Vec::with_capacity(O11_ACTORS);
    let mut v2_ledger = AssetEpochLedgerV2::new(256);
    let mut v2_omni_out = [(0u8, 0u32); 16];
    let v2_btree_init = ChunkedBTree64::from_sorted(&status_init);
    let mut v2_btree = v2_btree_init.clone();

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_final_scene_hash = 0u64;
    let mut v2_final_scene_hash = 0u64;
    let mut base_hits_digest = 0u64;
    let mut v2_hits_digest = 0u64;
    let mut base_omni_digest = 0u64;
    let mut v2_omni_digest = 0u64;
    let mut v2_ledger_ok = false;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        1,
        2,
        || {
            let mut work = 0u64;
            let mut acc = 0u64;
            // (a) One full-scene snapshot for each committed gesture, edited in place while the drag runs
            base_snapshots[0].copy_from_slice(&base_scene);
            let mut top = 0usize;
            let snapshot = |snapshots: &mut [Vec<ActorState32>], top: usize| {
                let (prev, next) = snapshots.split_at_mut(top);
                next[0].copy_from_slice(&prev[top - 1]);
                O11_ACTORS as u64
            };
            for gesture in 0..=O11_DISCRETE_EDITS {
                top += 1;
                work += snapshot(&mut base_snapshots, top);
                if gesture == 0 {
                    for tick in 0..O11_DRAG_TICKS {
                        base_snapshots[top][(tick % 4) * 7].pos_x = 1000 + tick as i32;
                    }
                } else {
                    let e = gesture - 1;
                    base_snapshots[top][(e * 37) % O11_ACTORS].mat_id = 500 + e as u32;
                }
            }
            // AI trial on a full copy, then dropped
            work += snapshot(&mut base_snapshots, top + 1);
            for k in 0..O11_AI_EDITS {
                base_snapshots[top + 1][k * 3].rot_yaw = 999;
            }
            work += (O11_DRAG_TICKS + O11_DISCRETE_EDITS + O11_AI_EDITS) as u64;
            // Hash scene at `top` (reverted AI branch)
            let mut sh = 0xA11A_0011_u64;
            for st in &base_snapshots[top] {
                sh = mix_u64(sh, (st.pos_x as u32 as u64) | ((st.rot_yaw as u32 as u64) << 32));
                sh = mix_u64(sh, u64::from(st.mat_id));
            }
            base_final_scene_hash = sh;
            acc = mix_u64(acc, sh);

            // (b) Naive O(N) linear OFPA AABB scan
            let mut hd = 0u64;
            for &(qx0, qz0, qx1, qz1) in &queries {
                base_hit_buf.clear();
                for a in &ofpa_boxes {
                    work += 1;
                    if OfpaRTree::overlaps(
                        i32::from(a.min_x),
                        i32::from(a.min_z),
                        i32::from(a.max_x),
                        i32::from(a.max_z),
                        qx0,
                        qz0,
                        qx1,
                        qz1,
                    ) {
                        base_hit_buf.push(a.actor_id);
                    }
                }
                base_hit_buf.sort_unstable();
                for &id in &base_hit_buf {
                    hd = mix_u64(hd, u64::from(id));
                }
            }
            base_hits_digest = hd;
            acc = mix_u64(acc, hd);

            // (c) A flat sorted LiveLink table, copied for the publish, and an O(L) lease sweep
            base_status_buf.clear();
            base_status_buf.extend_from_slice(&status_init);
            work += status_init.len() as u64;
            for &(k, v) in &status_updates {
                let v = v.expect("the fixture only adds rows");
                work += search_steps(base_status_buf.len());
                let pos = base_status_buf
                    .binary_search_by_key(&k, |p| p.0)
                    .unwrap_or_else(|p| p);
                base_status_buf.insert(pos, (k, v));
                work += (base_status_buf.len() - pos) as u64;
            }
            // O(L) lease sweep across 256 slots * 4 server replacements
            for _ in 0..4 {
                for slot in 0..256 {
                    work += 1;
                    acc = mix_u64(acc, slot as u64);
                }
            }

            // (d) Naive linear scan over 100,000 Studio items
            let mut od = 0u64;
            for q in &omni_queries {
                let (cnt, w) = omni.search_linear_top16(q, &mut base_omni_out);
                work += w;
                for &(pos, id) in &base_omni_out[..cnt] {
                    od = mix_u64(od, (u64::from(pos) << 32) | u64::from(id));
                }
            }
            base_omni_digest = od;
            base_work = work;
            mix_u64(acc, od)
        },
        || {
            let mut work = 0u64;
            let mut acc = 0u64;

            // (a) UndoArenaV2 32-ary structural-sharing + 120 Hz gesture coalescing + AiTxBranch
            v2_undo.reset_in_place(&base_scene);
            for tick in 0..O11_DRAG_TICKS {
                let actor = (tick % 4) * 7;
                work += v2_undo.apply_edit(actor, 0, 1, (1000 + tick as i32) as u32).unwrap();
            }
            for e in 0..O11_DISCRETE_EDITS {
                let actor = (e * 37) % O11_ACTORS;
                work += v2_undo.apply_edit(actor, 2, 0, 500 + e as u32).unwrap();
            }
            let sp = v2_undo.fork_ai_branch().expect("no branch is open");
            for k in 0..O11_AI_EDITS {
                work += v2_undo.apply_edit(k * 3, 1, 99, 999).unwrap();
            }
            assert!(v2_undo.revert_ai_branch(&sp));
            let sh = v2_undo.digest_current();
            v2_final_scene_hash = sh;
            acc = mix_u64(acc, sh);

            // (b) Morton 4-way OFPA R-Tree + nav-halo bitmask
            let mut hd = 0u64;
            for &(qx0, qz0, qx1, qz1) in &queries {
                work += ofpa_rtree.query(qx0, qz0, qx1, qz1, &mut v2_hit_buf);
                v2_hit_buf.sort_unstable();
                for &id in &v2_hit_buf {
                    hd = mix_u64(hd, u64::from(id));
                }
                let halo = nav_halo_dirty_mask(qx0 * 100, qz0 * 100, qx1 * 100, qz1 * 100, 2);
                acc = mix_u64(acc, halo);
            }
            v2_hits_digest = hd;
            acc = mix_u64(acc, hd);

            // (c) AssetEpochLedgerV2 (one read for two requests, revival, replacement without a sweep) + ChunkedBTree64
            v2_ledger.reset();
            let mut ledger_ok = v2_ledger.request_asset(0, 1001, 76, 4096) == Ok(SLOT_READING)
                && v2_ledger.request_asset(0, 1001, 76, 4096) == Ok(SLOT_READING)
                && v2_ledger.complete_read(0, 1001, 1);
            v2_ledger.begin_retire(0);
            ledger_ok &= v2_ledger.request_asset(0, 1001, 76, 4096) == Ok(SLOT_READY);
            for _ in 0..4 {
                ledger_ok &= v2_ledger.replace_server_o1().is_ok();
                work += 1;
            }
            v2_ledger_ok = ledger_ok && v2_ledger.finish_retire(0, 1001, 1) && v2_ledger.pool_bytes == [0; O11_POOLS];
            let (next, publish_work) = v2_btree_init.publish(&status_updates);
            v2_btree = next;
            work += publish_work;

            // (d) Inverted-trigram Omnisearch over 100,000 items
            let mut od = 0u64;
            for q in &omni_queries {
                let (cnt, w) = omni.search_top16(q, &mut v2_omni_out);
                work += w;
                for &(pos, id) in &v2_omni_out[..cnt] {
                    od = mix_u64(od, (u64::from(pos) << 32) | u64::from(id));
                }
            }
            v2_omni_digest = od;
            v2_work = work;
            mix_u64(acc, od)
        },
    );

    // Additional semantic & negative-control checks:
    // Undo -> Redo round-trip restores the scene digest; journal rejects decreasing rev & '..'
    let pre_undo = v2_undo.digest_current();
    let undo_ok = v2_undo.undo() && v2_undo.redo() && v2_undo.digest_current() == pre_undo;
    let journal_ok = validate_recovery_journal_entry("zones/keep/actor_01.ron", 4, 5)
        && !validate_recovery_journal_entry("zones/keep/actor_01.ron", 8, 3)
        && !validate_recovery_journal_entry("../escape.ron", 1, 2);
    let ledger_ok = v2_ledger_ok && v2_ledger.coalesced_reads == 1 && v2_ledger.revived_retiring == 1;
    // The whole table equals the flat one, and the root before the publish still has its own rows
    let btree_ok =
        v2_btree.rows().eq(base_status_buf.iter().copied()) && v2_btree_init.rows().eq(status_init.iter().copied());
    let mut mh = [
        MeshHandle16 { index: 9, pad: 0, generation: 2 },
        MeshHandle16 { index: 3, pad: 0, generation: 1 },
        MeshHandle16 { index: 12, pad: 0, generation: 4 },
    ];
    let pose_filter_ok = filter_sorted_mesh_handles(
        &mut mh,
        MeshHandle16 { index: 3, pad: 0, generation: 1 },
    );
    let coalesced_history_ok = v2_undo.history_len() == 1 + 1 + O11_DISCRETE_EDITS; // 360 drag ticks -> 1 entry

    let invariant_ok = base_final_scene_hash == v2_final_scene_hash
        && base_hits_digest == v2_hits_digest
        && base_omni_digest == v2_omni_digest
        && undo_ok
        && journal_ok
        && ledger_ok
        && btree_ok
        && pose_filter_ok
        && coalesced_history_ok;

    // Both sides hold the names and the status table of the reader before the publish. The undo stores are
    // also in the note, because the names hide them.
    let names_bytes = omni.names.capacity() * size_of::<[u8; 16]>();
    let index_bytes = omni.block_bits.capacity() * size_of::<[u64; O11_OMNI_WORDS]>();
    let base_undo_bytes = base_snapshots.iter().map(|s| s.capacity() * size_of::<ActorState32>()).sum::<usize>();
    let v2_undo_bytes = v2_undo.resident_bytes();
    let baseline_bytes = (base_undo_bytes
        + ofpa_boxes.capacity() * size_of::<OfpaActorBox16>()
        + (status_init.capacity() + base_status_buf.capacity()) * size_of::<(u32, u32)>()
        + names_bytes) as u64;
    let tree_nodes = ofpa_rtree.l1.capacity() + ofpa_rtree.l2.capacity() + ofpa_rtree.l3.capacity() + ofpa_rtree.l4.capacity() + 1;
    let v2_bytes = (v2_undo_bytes
        + ofpa_rtree.actors.capacity() * size_of::<OfpaActorBox16>()
        + tree_nodes * size_of::<OfpaRTreeNode32>()
        + size_of::<AssetEpochLedgerV2>()
        + v2_ledger.slots.capacity() * size_of::<EpochSlot16>()
        + v2_btree_init.bytes_beside(None)
        + v2_btree.bytes_beside(Some(&v2_btree_init))
        + index_bytes
        + names_bytes) as u64;

    let digest = mix_u64(
        mix_u64(v2_final_scene_hash, v2_hits_digest),
        mix_u64(v2_omni_digest, black_box_u64(base_ret) ^ black_box_u64(v2_ret)),
    );

    KernelReport {
        id: "O11",
        name: "studio_undo_ofpa_hotreload_v2",
        subsystem: "D20/ED1/ED3a",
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
            "UndoArenaV2 (360 drag ticks -> 1 step, fork/revert skip parent redo), undo store {base_undo_bytes}B -> {v2_undo_bytes}B, Morton 4-way OFPA, 77-kind Epoch, 100k Omni exact-substring top-16, index_build_us={:.0} index_bytes={index_bytes}",
            omni.index_build_us
        ),
    }
}

// ============================================================================
// O12: coop_wire_v32_rollback_v2 (D40 NW2)
// ============================================================================

const O12_TICKS: usize = 256;
const O12_JOLT_BODIES: usize = 128; // 12 awake at the start, the rest asleep
const O12_AWAKE_BODIES: usize = 12;
const O12_BOULDER: usize = 12; // asleep until player 0 shoves with 3 or more
const O12_TIER2_ACTORS: usize = 64;
const O12_CONTACT: i32 = 5;
const O12_PEERS: usize = 4;
const O12_RB_DEPTH: usize = 6; // every 16 ticks the first 6 run on a wrong input of player 0
const O12_SPEC_P0: i32 = 3;
const O12_REAL_P0: i32 = -4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rfc9443Proto {
    Stun,
    TurnChannelData,
    Quic,
    Unknown,
}

/// RFC 9443 first-byte demux of STUN, TURN and QUIC on one socket. 64..=79 is both TURN channel data and a
/// QUIC short header, so only the sender tells them apart: channel data comes from the TURN server.
/// QUIC must run with `grease_quic_bit(false)`, because a greased first byte can fall below 64.
#[inline]
pub fn demux_rfc9443(first_byte: u8, from_turn_server: bool) -> Rfc9443Proto {
    match first_byte {
        0..=3 => Rfc9443Proto::Stun,
        64..=79 if from_turn_server => Rfc9443Proto::TurnChannelData,
        64..=127 | 192..=255 => Rfc9443Proto::Quic,
        _ => Rfc9443Proto::Unknown,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputFrame {
    pub move_x: i8,
    pub move_z: i8,
    pub yaw_delta: i8,
    pub lean: i8, // -128 is illegal sentinel, must be rejected!
    pub buttons: u16,
    pub nib_lo: u8, // 0..15
    pub nib_hi: u8, // 0..15
}

impl InputFrame {
    pub fn is_valid(&self) -> bool {
        self.lean != i8::MIN && self.nib_lo < 16 && self.nib_hi < 16
    }

    /// The seven bytes both codecs compare and carry.
    fn row(&self) -> [u8; 7] {
        let [lo, hi] = self.buttons.to_le_bytes();
        let nibbles = self.nib_lo | self.nib_hi << 4;
        [self.move_x as u8, self.move_z as u8, self.yaw_delta as u8, self.lean as u8, lo, hi, nibbles]
    }

    fn from_row(r: [u8; 7]) -> Self {
        Self {
            move_x: r[0] as i8,
            move_z: r[1] as i8,
            yaw_delta: r[2] as i8,
            lean: r[3] as i8,
            buttons: u16::from_le_bytes([r[4], r[5]]),
            nib_lo: r[6] & 0x0F,
            nib_hi: r[6] >> 4,
        }
    }
}

const WIRE_V32_VERSION: u8 = 3;
/// `keyframe` and `has_ext`: they announce a base or bytes that the model does not have.
const WIRE_V32_NOT_MODELLED: u8 = 0x03;
/// Most groups in a packet.
const WIRE_V32_MAX_GROUPS: usize = 3;
const WIRE_V32_NO_CHANGE: &str = "a mask bit is set, but its byte or nibble did not change";
/// Header and three groups of four ticks of at most 9 B.
const WIRE_V32_MAX_BYTES: usize = 8 + WIRE_V32_MAX_GROUPS * 4 * 9;

impl WireV32Hdr8 {
    /// Ticks in a group.
    fn group_ticks(&self) -> usize {
        if self.flags_ver & (1 << 4) != 0 { 2 } else { 4 }
    }

    /// Groups in the packet, 1 to 4; 4 is not legal.
    fn groups(&self) -> usize {
        usize::from(self.flags_ver >> 2 & 3) + 1
    }

    /// What both codec sides refuse beside a wrong version, for a packet that shall hold `ticks` ticks.
    fn check(&self, ticks: usize) -> Result<(), &'static str> {
        if self.flags_ver & WIRE_V32_NOT_MODELLED != 0 {
            return Err("keyframes and extensions are not built: NW0");
        }
        if self.groups() > WIRE_V32_MAX_GROUPS {
            return Err("more than three groups");
        }
        if ticks != self.groups() * self.group_ticks() {
            return Err("tick count does not match stride_g2 and k_minus_1");
        }
        Ok(())
    }

    fn to_bytes(self) -> [u8; 8] {
        let ([g0, g1], [a0, a1]) = (self.group_lo.to_le_bytes(), self.ack_group_lo.to_le_bytes());
        let [n0, n1] = self.nack_mask.to_le_bytes();
        [self.flags_ver, self.credit_u5_flags, g0, g1, a0, a1, n0, n1]
    }

    fn from_bytes(b: &[u8; 8]) -> Self {
        Self {
            flags_ver: b[0],
            credit_u5_flags: b[1],
            group_lo: u16::from_le_bytes([b[2], b[3]]),
            ack_group_lo: u16::from_le_bytes([b[4], b[5]]),
            nack_mask: u16::from_le_bytes([b[6], b[7]]),
        }
    }
}

/// Writes one packet: the header, then one body for each tick of its groups, oldest first. The first body is
/// against `prev`, the row before the oldest group, and each later one against the tick before it. A body is
/// 0x00 when nothing changed; else a 9-bit mask (LE, bit 8 always set) and the changed bytes, both nibbles in
/// one.
///
/// This is the kernel's model of the packet. The body table of the wire (row masks, extensions, StageScript and
/// urgent rows) is NW0 work: specified, not built.
pub fn encode_wire_v32(
    hdr: WireV32Hdr8,
    prev: &InputFrame,
    ticks: &[InputFrame],
    out: &mut [u8; WIRE_V32_MAX_BYTES],
) -> Result<usize, &'static str> {
    hdr.check(ticks.len())?;
    out[..8].copy_from_slice(&hdr.to_bytes());
    let mut pos = 8usize;
    let mut prev = prev;
    for curr in ticks {
        if !curr.is_valid() {
            return Err("rejected illegal lean == -128 or nibble > 15");
        }
        let (was, now) = (prev.row(), curr.row());
        prev = curr;
        if was == now {
            out[pos] = 0x00;
            pos += 1;
            continue;
        }
        let mut mask = 0u8;
        for i in 0..6 {
            mask |= u8::from(was[i] != now[i]) << i;
        }
        mask |= u8::from(was[6] & 0x0F != now[6] & 0x0F) << 6 | u8::from(was[6] >> 4 != now[6] >> 4) << 7;
        out[pos..pos + 2].copy_from_slice(&[mask, 0x01]);
        pos += 2;
        for i in 0..7 {
            if was[i] != now[i] {
                out[pos] = now[i];
                pos += 1;
            }
        }
    }
    Ok(pos)
}

/// Fail-closed decoder of `encode_wire_v32`: refuses another version, a header that announces what is not
/// there, truncated or trailing bytes, reserved mask bits, a set mask bit without a change and illegal rows.
/// So every accepted packet is the one that the encoder writes. `ticks` must hold exactly the ticks of all
/// groups of the packet, and an error leaves it as it was.
pub fn decode_wire_v32(
    pkt: &[u8],
    prev: &InputFrame,
    ticks: &mut [InputFrame],
) -> Result<WireV32Hdr8, &'static str> {
    let Some((head, body)) = pkt.split_first_chunk::<8>().filter(|(_, body)| !body.is_empty()) else {
        return Err("truncated Wire v3.2 packet");
    };
    let hdr = WireV32Hdr8::from_bytes(head);
    if hdr.flags_ver >> 5 != WIRE_V32_VERSION {
        return Err("unsupported Wire version");
    }
    hdr.check(ticks.len())?;
    let mut body = body.iter().copied();
    let mut take = || body.next().ok_or("truncated Wire v3.2 body");
    let mut row = prev.row();
    let mut decoded = [InputFrame::default(); WIRE_V32_MAX_GROUPS * 4];
    let decoded = &mut decoded[..ticks.len()]; // `check` holds the count to the groups of the header
    for tick in decoded.iter_mut() {
        let mask = take()?;
        if mask != 0 {
            if take()? != 0x01 {
                return Err("invalid or reserved Wire v3.2 mask bits");
            }
            for (i, byte) in row.iter_mut().enumerate().take(6) {
                if mask >> i & 1 != 0 {
                    let new = take()?;
                    if std::mem::replace(byte, new) == new {
                        return Err(WIRE_V32_NO_CHANGE);
                    }
                }
            }
            if mask >> 6 != 0 {
                let nibbles = take()?;
                let diff = nibbles ^ row[6];
                for (bit, nibble) in [(0x40, 0x0F), (0x80, 0xF0)] {
                    match (mask & bit != 0, diff & nibble != 0) {
                        (false, true) => return Err("a nibble changed without its mask bit"),
                        (true, false) => return Err(WIRE_V32_NO_CHANGE),
                        _ => {}
                    }
                }
                row[6] = nibbles;
            }
        }
        *tick = InputFrame::from_row(row);
        if !tick.is_valid() {
            return Err("decoded illegal lean == -128");
        }
    }
    if body.next().is_some() {
        return Err("Wire v3.2 trailing payload bytes");
    }
    ticks.copy_from_slice(decoded);
    Ok(hdr)
}

/// Token-bucket admission for Wire v3.2: urgent revoke (`credit_u5_flags` bit 5 = 1) preempts a
/// saturated (`tokens == 0`) send bucket without delay.
#[inline]
pub fn try_send_with_token_bucket(tokens: &mut u32, hdr: WireV32Hdr8) -> bool {
    let urgent_revoke = (hdr.credit_u5_flags & (1 << 5)) != 0;
    if urgent_revoke {
        true
    } else if *tokens > 0 {
        *tokens -= 1;
        true
    } else {
        false
    }
}

/// Wire v3.2 reorder receiver: signed half-window group numbers (+-32,767), a u16 NACK bitmap and u5
/// (mod 32) credits. Group numbers start at 1; frontier 0 means none received.
pub struct WireV32ReorderRx {
    pub max_window: u32, // groups in flight: 12 at G = 2, 8 at G = 4
    pub ack_frontier: u32,
    pub recv_mask: u32, // bit i => ack_frontier + 1 + i received
    pub last_credit_u5: u8,
    pub total_retired: u32,
    pub violations: u32, // headers further ahead than the window allows
    recent_violations_ms: [Option<u64>; 2],
    pub resync: bool, // three violations in 10 s: ask for a keyframe
}

impl WireV32ReorderRx {
    pub fn new(group_ticks: usize) -> Self {
        Self {
            max_window: if group_ticks == 2 { 12 } else { 8 },
            ack_frontier: 0,
            recv_mask: 0,
            last_credit_u5: 0,
            total_retired: 0,
            violations: 0,
            recent_violations_ms: [None; 2],
            resync: false,
        }
    }

    /// Reconstructs the 32-bit group number from its low half with a signed half-window of +-32,767.
    pub fn reconstruct_group_id(&self, group_lo: u16) -> Option<u32> {
        let base_lo = (self.ack_frontier & 0xFFFF) as u16;
        let diff = group_lo.wrapping_sub(base_lo) as i16;
        if diff == i16::MIN {
            return None;
        }
        u32::try_from(i64::from(self.ack_frontier) + i64::from(diff)).ok()
    }

    /// Takes one header and returns the ACK frontier and the NACK bitmap to send back.
    pub fn on_receive(&mut self, group_lo: u16, credit_u5: u8, now_ms: u64) -> (u32, u16) {
        let ahead = self.reconstruct_group_id(group_lo).map_or(u32::MAX, |g| g.saturating_sub(self.ack_frontier));
        if ahead > self.max_window {
            // The sender had no credit for it: neither the group nor the credit counts
            let [older, last] = self.recent_violations_ms;
            self.resync |= older.is_some_and(|t| now_ms.saturating_sub(t) <= 10_000);
            self.recent_violations_ms = [last, Some(now_ms)];
            self.violations += 1;
            return (self.ack_frontier, self.nack_mask());
        }
        if ahead > 0 {
            self.recv_mask |= 1u32 << (ahead - 1);
            while (self.recv_mask & 1) != 0 {
                self.ack_frontier += 1;
                self.recv_mask >>= 1;
            }
        }
        // A larger step than the window is an older header that came late
        let c5 = credit_u5 & 0x1F;
        let retired = u32::from(c5.wrapping_sub(self.last_credit_u5) & 0x1F);
        if retired <= self.max_window {
            self.total_retired += retired;
            self.last_credit_u5 = c5;
        }
        (self.ack_frontier, self.nack_mask())
    }

    /// The groups missing below the highest one received.
    fn nack_mask(&self) -> u16 {
        if self.recv_mask == 0 {
            return 0;
        }
        let highest = 31 - self.recv_mask.leading_zeros();
        (!self.recv_mask & ((1u32 << highest) - 1)) as u16
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailAction {
    Wait,
    ResendOldest,
    KeyframeResync,
}

/// Sender timer for the loss that no NACK can report: nothing after the lost groups arrives. It resends the
/// oldest unacknowledged group after `max(2 * srtt, 2 * send interval)`, doubles the wait up to 1 s, and asks
/// for a keyframe when that last wait also ends without an ACK. On a slow link the first wait can be 1 s or
/// more: no later wait is shorter, and a keyframe always follows at least one resend.
#[derive(Clone, Copy, Debug)]
pub struct TailLossTimer {
    first_wait_ms: u64,
    wait_ms: u64,
    since_ms: u64,
    resent: bool,
}

impl TailLossTimer {
    const MAX_WAIT_MS: u64 = 1_000;

    pub fn new(srtt_ms: u64, send_interval_ms: u64, now_ms: u64) -> Self {
        let first_wait_ms = 2 * srtt_ms.max(send_interval_ms);
        Self { first_wait_ms, wait_ms: first_wait_ms, since_ms: now_ms, resent: false }
    }

    /// The oldest unacknowledged group changed.
    pub fn on_progress(&mut self, now_ms: u64) {
        (self.wait_ms, self.since_ms, self.resent) = (self.first_wait_ms, now_ms, false);
    }

    pub fn poll(&mut self, now_ms: u64) -> TailAction {
        if now_ms - self.since_ms < self.wait_ms {
            return TailAction::Wait;
        }
        if self.resent && self.wait_ms >= Self::MAX_WAIT_MS {
            self.on_progress(now_ms);
            return TailAction::KeyframeResync;
        }
        self.since_ms = now_ms;
        self.wait_ms = (2 * self.wait_ms).min(Self::MAX_WAIT_MS).max(self.first_wait_ms);
        self.resent = true;
        TailAction::ResendOldest
    }
}

/// A body woken in the speculative ticks, as it slept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WakeUndo12 {
    body: u32,
    pos: i32,
    vel: i32,
}

/// What a speculative window records beside its snapshots: contacts and woken bodies.
#[derive(Default)]
struct SpecLog {
    contacts: Vec<[u8; 2]>,
    woken: Vec<WakeUndo12>,
}

/// Pure-integer simulation world for O12: bodies that do not touch each other and actors that do.
/// The fixture sizes are not the product format (FINAL 2.10).
#[derive(Clone, Copy)]
struct CoopWorld {
    jolt_pos: [i32; O12_JOLT_BODIES],
    jolt_vel: [i32; O12_JOLT_BODIES],
    jolt_awake_mask: [u64; 2],
    t2_pos: [i32; O12_TIER2_ACTORS],
    t2_vel: [i32; O12_TIER2_ACTORS],
    cache_parity: u8,
}

/// Set bits of a mask, lowest first.
fn bits(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let i = mask.trailing_zeros() as usize;
        mask &= mask.wrapping_sub(1);
        (i < 64).then_some(i)
    })
}

/// Impulse of the two driven slots.
fn impulse(i: usize, input: [i32; 2]) -> i32 {
    input.get(i).copied().unwrap_or(0)
}

impl CoopWorld {
    fn new() -> Self {
        let mut t2_pos = std::array::from_fn(|i| i as i32 * 16);
        // Actors 0 and 1 are close, so that they touch when player 0 pushes right and miss when it does not
        (t2_pos[0], t2_pos[1]) = (10, 14);
        Self {
            jolt_pos: std::array::from_fn(|i| i as i32 * 100),
            jolt_vel: std::array::from_fn(|i| if i < O12_AWAKE_BODIES { 3 + i as i32 } else { 0 }),
            jolt_awake_mask: [(1u64 << O12_AWAKE_BODIES) - 1, 0],
            t2_pos,
            t2_vel: [1; O12_TIER2_ACTORS],
            cache_parity: 0,
        }
    }

    fn is_awake(&self, body: usize) -> bool {
        self.jolt_awake_mask[body >> 6] >> (body & 63) & 1 != 0
    }

    fn step_body(&mut self, i: usize, input: [i32; 2]) {
        self.jolt_vel[i] = self.jolt_vel[i].wrapping_add(impulse(i, input)).wrapping_sub(1);
        self.jolt_pos[i] = self.jolt_pos[i].wrapping_add(self.jolt_vel[i]);
    }

    /// One tick of the awake bodies. A shove of 3 or more wakes the boulder first.
    fn step_bodies(&mut self, input: [i32; 2], woken: Option<&mut Vec<WakeUndo12>>) -> u64 {
        if input[0] >= 3 && !self.is_awake(O12_BOULDER) {
            if let Some(woken) = woken {
                let (pos, vel) = (self.jolt_pos[O12_BOULDER], self.jolt_vel[O12_BOULDER]);
                woken.push(WakeUndo12 { body: O12_BOULDER as u32, pos, vel });
            }
            self.jolt_awake_mask[O12_BOULDER >> 6] |= 1 << (O12_BOULDER & 63);
        }
        let mut work = 0;
        for w in 0..2 {
            for b in bits(self.jolt_awake_mask[w]) {
                self.step_body(w << 6 | b, input);
                work += 1;
            }
        }
        self.cache_parity ^= 1;
        work
    }

    /// Where an actor stands after this tick's move, before any contact.
    fn moved(pos: i32, vel: i32, i: usize, input: [i32; 2]) -> (i32, i32) {
        let vel = vel.wrapping_add(impulse(i, input));
        (pos.wrapping_add(vel), vel)
    }

    /// One tick of all actors: move, find every pair within reach, then push the higher slot of each pair.
    fn step_actors(&mut self, input: [i32; 2], mut contacts: Option<&mut Vec<[u8; 2]>>) -> u64 {
        for i in 0..O12_TIER2_ACTORS {
            (self.t2_pos[i], self.t2_vel[i]) = Self::moved(self.t2_pos[i], self.t2_vel[i], i, input);
        }
        let at = self.t2_pos;
        let mut order: [u8; O12_TIER2_ACTORS] = std::array::from_fn(|i| i as u8);
        // Insertion sort: the order hardly changes from slot order
        let mut work = O12_TIER2_ACTORS as u64;
        for n in 1..O12_TIER2_ACTORS {
            let mut k = n;
            while k > 0 && at[order[k] as usize] < at[order[k - 1] as usize] {
                order.swap(k, k - 1);
                k -= 1;
                work += 1;
            }
            work += 1;
        }
        for n in 0..O12_TIER2_ACTORS {
            for &other in &order[n + 1..] {
                work += 1;
                let (a, b) = (order[n], other);
                if at[b as usize].wrapping_sub(at[a as usize]) > O12_CONTACT {
                    break;
                }
                let pair = [a.min(b), a.max(b)];
                self.push_back(pair[1] as usize);
                if let Some(contacts) = &mut contacts {
                    if !contacts.contains(&pair) {
                        contacts.push(pair);
                    }
                }
            }
        }
        work
    }

    fn push_back(&mut self, i: usize) {
        self.t2_vel[i] = self.t2_vel[i].wrapping_sub(2);
        self.t2_pos[i] = self.t2_pos[i].wrapping_sub(2);
    }

    /// One full tick; a speculative one also writes its log. Returns the bodies and actors moved, sort steps
    /// and pairs tested.
    fn step(&mut self, input: [i32; 2], log: Option<&mut SpecLog>) -> u64 {
        match log {
            Some(log) => self.step_bodies(input, Some(&mut log.woken)) + self.step_actors(input, Some(&mut log.contacts)),
            None => self.step_bodies(input, None) + self.step_actors(input, None),
        }
    }

    fn digest(&self) -> u64 {
        let mut h = 0xC009_0012_u64;
        for i in 0..O12_JOLT_BODIES {
            h = mix_u64(h, (self.jolt_pos[i] as u32 as u64) | ((self.jolt_vel[i] as u32 as u64) << 32));
        }
        for i in 0..O12_TIER2_ACTORS {
            h = mix_u64(h, (self.t2_pos[i] as u32 as u64) | ((self.t2_vel[i] as u32 as u64) << 32));
        }
        for m in self.jolt_awake_mask {
            h = mix_u64(h, m);
        }
        mix_u64(h, u64::from(self.cache_parity))
    }
}

/// Awake-complete DeltaSnapshotV2: every awake body and the actors of `taint_mask`, nothing for the rest.
/// `rows` holds 9 B each, bodies first: slot u8, position i32, velocity i32 (LE).
#[derive(Clone, Default)]
struct DeltaSnapshotV2 {
    hdr: DeltaSnapshotV2Hdr40,
    rows: Vec<u8>,
}

const SNAPSHOT_ROW_BYTES: usize = 9;
/// 64 actors and 128 bodies.
const SNAPSHOT_WORST_BYTES: usize =
    size_of::<DeltaSnapshotV2Hdr40>() + (O12_TIER2_ACTORS + O12_JOLT_BODIES) * SNAPSHOT_ROW_BYTES;

impl DeltaSnapshotV2 {
    fn capture(&mut self, tick: u32, w: &CoopWorld, taint_mask: u64) {
        self.rows.clear();
        let mut row = |slot: usize, pos: i32, vel: i32| {
            self.rows.push(slot as u8);
            self.rows.extend_from_slice(&pos.to_le_bytes());
            self.rows.extend_from_slice(&vel.to_le_bytes());
        };
        for word in 0..2 {
            for b in bits(w.jolt_awake_mask[word]) {
                let i = word << 6 | b;
                row(i, w.jolt_pos[i], w.jolt_vel[i]);
            }
        }
        for i in bits(taint_mask) {
            row(i, w.t2_pos[i], w.t2_vel[i]);
        }
        self.hdr = DeltaSnapshotV2Hdr40 {
            taint_mask,
            awake_mask: w.jolt_awake_mask,
            tick,
            awake_body_count: (w.jolt_awake_mask[0].count_ones() + w.jolt_awake_mask[1].count_ones()) as u16,
            delta_bytes: self.rows.len() as u16,
            cache_parity: u32::from(w.cache_parity),
            _zero: 0,
        };
    }

    fn bytes(&self) -> usize {
        size_of::<DeltaSnapshotV2Hdr40>() + self.rows.len()
    }

    fn rows(&self) -> impl Iterator<Item = (usize, i32, i32)> + '_ {
        self.rows.chunks_exact(SNAPSHOT_ROW_BYTES).map(|r| {
            let word = |at: usize| i32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]);
            (r[0] as usize, word(1), word(5))
        })
    }

    /// Puts back every body of the snapshot, and lets the bodies woken after it sleep again where they were.
    fn restore_bodies(&self, w: &mut CoopWorld, woken: &[WakeUndo12]) {
        for u in woken {
            (w.jolt_pos[u.body as usize], w.jolt_vel[u.body as usize]) = (u.pos, u.vel);
        }
        for (i, pos, vel) in self.rows().take(usize::from(self.hdr.awake_body_count)) {
            (w.jolt_pos[i], w.jolt_vel[i]) = (pos, vel);
        }
        w.jolt_awake_mask = self.hdr.awake_mask;
        w.cache_parity = self.hdr.cache_parity as u8;
    }

    fn actors(&self) -> impl Iterator<Item = (usize, i32, i32)> + '_ {
        self.rows().skip(usize::from(self.hdr.awake_body_count))
    }

    /// Puts back exactly the actors of `taint`; the snapshot must hold them.
    fn restore_actors(&self, w: &mut CoopWorld, taint: u64) {
        assert_eq!(taint & !self.hdr.taint_mask, 0, "an actor is not in the snapshot");
        for (i, pos, vel) in self.actors().filter(|&(i, ..)| taint >> i & 1 != 0) {
            (w.t2_pos[i], w.t2_vel[i]) = (pos, vel);
        }
    }
}

/// Replays the window from `first` on with the right inputs, stepping only the actors that `seed` (whose input
/// was wrong) can have reached. The set starts with the contacts of the speculative ticks. An actor outside it
/// moved as the snapshots say, so each replayed tick tests the tainted actors against all others; a new
/// contact makes the set larger and the actors start again. Returns the set and the work.
///
/// The snapshots after `first` give the path of the other actors, so they must hold all 64.
fn rollback(w: &mut CoopWorld, snaps: &[DeltaSnapshotV2], log: &SpecLog, seed: u64, first: usize, inputs: &[[i32; 2]]) -> (u64, u64) {
    let snaps = &snaps[first..];
    let inputs = &inputs[first..];
    let mut work = 0u64;
    snaps[0].restore_bodies(w, &log.woken);
    work += u64::from(snaps[0].hdr.awake_body_count) + log.woken.len() as u64;
    for &input in inputs {
        work += w.step_bodies(input, None);
    }

    let mut taint = seed;
    loop {
        let before = taint;
        for &[a, b] in &log.contacts {
            work += 1;
            let pair = 1u64 << a | 1u64 << b;
            if taint & pair != 0 {
                taint |= pair;
            }
        }
        if taint != before {
            continue;
        }
        snaps[0].restore_actors(w, taint);
        work += u64::from(taint.count_ones());
        for (snap, &input) in snaps.iter().zip(inputs) {
            for i in bits(taint) {
                (w.t2_pos[i], w.t2_vel[i]) = CoopWorld::moved(w.t2_pos[i], w.t2_vel[i], i, input);
                work += 1;
            }
            let mut at = [0i32; O12_TIER2_ACTORS];
            for (i, pos, vel) in snap.actors() {
                at[i] = if taint >> i & 1 != 0 { w.t2_pos[i] } else { CoopWorld::moved(pos, vel, i, input).0 };
                work += 1;
            }
            for i in bits(taint) {
                for (j, &other) in at.iter().enumerate() {
                    let both = taint >> j & 1 != 0;
                    if j == i || both && j < i {
                        continue;
                    }
                    work += 1;
                    if other.wrapping_sub(at[i]).unsigned_abs() <= O12_CONTACT as u32 {
                        taint |= 1 << j;
                        w.push_back(i.max(j));
                    }
                }
            }
            if taint != before {
                break;
            }
        }
        if taint == before {
            return (taint, work);
        }
    }
}

/// GF(256) multiply, polynomial 0x11D.
#[inline]
fn gf256_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    p
}

/// Byte rANS (32-bit state, 12-bit model) for the XOR deltas of the Wire v3 plan. The fixed model gives a zero
/// 3,841 of 4,096 slots and every other byte one, so neither side needs a table.
const RANS_LOW: u32 = 1 << 23;
const RANS_ZERO_FREQ: u32 = 4_096 - 255;

fn rans_encode(symbols: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let mut x = RANS_LOW;
    for &s in symbols.iter().rev() {
        let (freq, start) = if s == 0 { (RANS_ZERO_FREQ, 0) } else { (1, RANS_ZERO_FREQ - 1 + u32::from(s)) };
        while x >= ((RANS_LOW >> 12) << 8) * freq {
            out.push(x as u8);
            x >>= 8;
        }
        x = ((x / freq) << 12) + x % freq + start;
    }
    out.extend_from_slice(&x.to_le_bytes());
    out.reverse();
}

/// False, with `symbols` in no useful state, unless `bytes` is what `rans_encode` writes for the symbols. The
/// encoder leaves a state in `RANS_LOW..RANS_LOW << 8`; from any other start state a second byte string would
/// give the same symbols.
fn rans_decode(bytes: &[u8], symbols: &mut [u8]) -> bool {
    let mut input = bytes.iter().copied();
    let mut next = || input.next().map(u32::from);
    let mut x = 0u32;
    for _ in 0..4 {
        let Some(b) = next() else { return false };
        x = x << 8 | b;
    }
    if !(RANS_LOW..RANS_LOW << 8).contains(&x) {
        return false;
    }
    for s in symbols {
        let slot = x & 4_095;
        let zero = slot < RANS_ZERO_FREQ;
        *s = if zero { 0 } else { (slot + 1 - RANS_ZERO_FREQ) as u8 };
        x = if zero { RANS_ZERO_FREQ * (x >> 12) + slot } else { x >> 12 };
        while x < RANS_LOW {
            let Some(b) = next() else { return false };
            x = x << 8 | b;
        }
    }
    x == RANS_LOW && next().is_none()
}

/// The Wire v3 plan's link for one peer: groups of 4 ticks, rANS over the XOR deltas, and two Cauchy parity
/// rows over the last four groups in each packet.
#[derive(Default)]
struct WireV3Tx {
    payloads: [Vec<u8>; 4],
    parity: [Vec<u8>; 2],
}

const WIRE_V3_GROUP_TICKS: usize = 4;

impl WireV3Tx {
    /// Sends group `g`, decodes it again into `got`, and returns the packet's bytes and the work: a byte
    /// compared, coded, decoded or multiplied is 1.
    fn send(&mut self, g: usize, prev: &InputFrame, ticks: &[InputFrame], got: &mut [InputFrame]) -> (usize, u64) {
        let mut deltas = [0u8; 7 * WIRE_V3_GROUP_TICKS];
        let mut last = prev.row();
        for (d, tick) in deltas.chunks_exact_mut(7).zip(ticks) {
            let row = tick.row();
            for i in 0..7 {
                d[i] = row[i] ^ last[i];
            }
            last = row;
        }
        rans_encode(&deltas, &mut self.payloads[g % 4]);
        let mut work = 2 * deltas.len() as u64;
        for (r, parity) in self.parity.iter_mut().enumerate() {
            parity.clear();
            for (j, payload) in self.payloads.iter().enumerate() {
                parity.resize(parity.len().max(payload.len()), 0);
                for (p, &byte) in parity.iter_mut().zip(payload) {
                    *p ^= gf256_mul(byte, [[1, 1, 1, 1], [1, 2, 4, 8]][r][j]);
                }
                work += payload.len() as u64;
            }
        }
        let mut symbols = [0u8; 7 * WIRE_V3_GROUP_TICKS];
        let mut row = prev.row();
        if rans_decode(&self.payloads[g % 4], &mut symbols) {
            for (tick, d) in got.iter_mut().zip(symbols.chunks_exact(7)) {
                for i in 0..7 {
                    row[i] ^= d[i];
                }
                *tick = InputFrame::from_row(row);
            }
        }
        work += symbols.len() as u64;
        let bytes = size_of::<WireV32Hdr8>() + self.payloads[g % 4].len() + self.parity.iter().map(Vec::len).sum::<usize>();
        (bytes, work)
    }

    fn resident_bytes(&self) -> usize {
        self.payloads.iter().chain(&self.parity).map(Vec::capacity).sum()
    }
}

fn run_o12() -> KernelReport {
    let mut rng = SplitMix64::new(0x5A99_0012_0001_u64);

    // Deterministic input sequence (80% steady hold, 20% combat changes)
    let mut frames = [InputFrame::default(); O12_TICKS];
    let mut cur = InputFrame {
        move_x: 1,
        move_z: 0,
        yaw_delta: 0,
        lean: 0,
        buttons: 0x0001,
        nib_lo: 2,
        nib_hi: 1,
    };
    for (t, slot) in frames.iter_mut().enumerate() {
        if t % 5 == 0 {
            cur.move_x = ((rng.next_u32() % 5) as i8) - 2;
            cur.buttons ^= (rng.next_u32() & 0x0F) as u16;
            cur.nib_lo = (rng.next_u32() & 0x0F) as u8;
            cur.nib_hi = (rng.next_u32() & 0x0F) as u8;
        }
        *slot = cur;
    }

    // The right inputs of the two players. In the first 6 ticks of every 16 the client guesses 3 for player 0:
    // it then touches player 1 and wakes the boulder, and neither happens with the right input.
    let real: [[i32; 2]; O12_TICKS] = std::array::from_fn(|t| {
        let p0 = if t % 16 < O12_RB_DEPTH { O12_REAL_P0 } else { i32::from(frames[t].move_x) };
        [p0, i32::from(frames[t].move_z)]
    });
    let guess = |t: usize| if t % 16 < O12_RB_DEPTH { [O12_SPEC_P0, real[t][1]] } else { real[t] };
    let mut oracle_world = CoopWorld::new();
    for &input in &real {
        oracle_world.step(input, None);
    }
    let oracle_digest = oracle_world.digest();

    let mut base_wire_bytes = 0u64;
    let mut v2_wire_bytes = 0u64;
    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_final_digest = 0u64;
    let mut v2_final_digest = 0u64;
    let (mut base_wire_ok, mut v2_wire_ok) = (false, false);

    let mut pkt_buf = [0u8; WIRE_V32_MAX_BYTES];
    let mut base_links: [WireV3Tx; O12_PEERS] = std::array::from_fn(|_| WireV3Tx::default());
    // Both sides keep a snapshot for each tick, because any of them can be the first wrong one
    let mut base_snaps = [CoopWorld::new(); O12_RB_DEPTH];
    let mut v2_snaps: [DeltaSnapshotV2; O12_RB_DEPTH] = std::array::from_fn(|_| DeltaSnapshotV2::default());
    let mut v2_log = SpecLog::default();
    let (mut snap_bytes, mut snap_count, mut snap_most) = (0usize, 0usize, 0usize);
    let mut widest_taint = 0u32;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        1,
        4,
        || {
            let mut w = CoopWorld::new();
            let mut work = 0u64;
            let mut wire_bytes = 0u64;
            let mut acc = 0u64;
            let mut prev = [InputFrame::default(); O12_PEERS];
            base_wire_ok = true;
            for link in &mut base_links {
                link.payloads.iter_mut().for_each(Vec::clear);
            }

            for t in 0..O12_TICKS {
                if t % WIRE_V3_GROUP_TICKS == 0 {
                    let ticks = &frames[t..t + WIRE_V3_GROUP_TICKS];
                    for (link, prev) in base_links.iter_mut().zip(&mut prev) {
                        let mut got = [InputFrame::default(); WIRE_V3_GROUP_TICKS];
                        let (bytes, codec_work) = link.send(t / WIRE_V3_GROUP_TICKS, prev, ticks, &mut got);
                        base_wire_ok &= got == ticks;
                        *prev = got[WIRE_V3_GROUP_TICKS - 1];
                        wire_bytes += bytes as u64;
                        work += codec_work;
                    }
                }

                let phase = t % 16;
                if phase < O12_RB_DEPTH {
                    base_snaps[phase] = w;
                    work += (O12_JOLT_BODIES + O12_TIER2_ACTORS) as u64;
                }
                work += w.step(guess(t), None);
                // The late inputs come together: one full replay
                if phase == O12_RB_DEPTH - 1 {
                    w = base_snaps[0];
                    work += (O12_JOLT_BODIES + O12_TIER2_ACTORS) as u64;
                    for &input in &real[t + 1 - O12_RB_DEPTH..=t] {
                        work += w.step(input, None);
                    }
                }
                acc = mix_u64(acc, u64::from(prev[0].buttons));
            }
            base_wire_bytes = wire_bytes;
            base_work = work;
            base_final_digest = w.digest();
            mix_u64(acc, base_final_digest)
        },
        || {
            let mut w = CoopWorld::new();
            let mut work = 0u64;
            let mut wire_bytes = 0u64;
            let mut acc = 0u64;
            let mut prev = [InputFrame::default(); O12_PEERS];
            // The row before the oldest group of the next packet
            let mut bases = prev;
            let mut pacer = JitterPacer24::default();
            v2_wire_ok = true;
            (snap_bytes, snap_count) = (0, 0);

            for t in 0..O12_TICKS {
                if t % 2 == 0 {
                    let grp = (t / 2) as u16 + 1; // 0 means none received
                    // Every packet repeats the two groups before its own. So two lost packets cost no group, as
                    // with the two parity rows of the baseline.
                    let groups = usize::from(grp).min(WIRE_V32_MAX_GROUPS);
                    let ticks = &frames[t + 2 - 2 * groups..t + 2];
                    for (prev, base) in prev.iter_mut().zip(&mut bases) {
                        let hdr = WireV32Hdr8 {
                            flags_ver: (WIRE_V32_VERSION << 5) | (1 << 4) | (groups as u8 - 1) << 2,
                            credit_u5_flags: (grp as u8) & 0x1F,
                            group_lo: grp,
                            ack_group_lo: grp - 1,
                            nack_mask: 0,
                        };
                        let mut got = [InputFrame::default(); 2 * WIRE_V32_MAX_GROUPS];
                        let got = &mut got[..ticks.len()];
                        let sz = encode_wire_v32(hdr, base, ticks, &mut pkt_buf).unwrap_or(0);
                        v2_wire_ok &= decode_wire_v32(&pkt_buf[..sz], base, got) == Ok(hdr) && got == ticks;
                        *prev = got[got.len() - 1];
                        if groups == WIRE_V32_MAX_GROUPS {
                            *base = got[1];
                        }
                        wire_bytes += sz as u64;
                        // Rows compared, bytes written, bytes read
                        work += (ticks.len() * 7 + 2 * sz) as u64;
                    }
                }

                // Update L5-only jitter pacer (pure Q16.16 integer)
                let delta_q16 = ((t as i32) & 3) << 12;
                pacer.ewma_q16 += (delta_q16 - pacer.ewma_q16) >> 3;
                pacer.mad_q16 += ((delta_q16 - pacer.ewma_q16).abs() - pacer.mad_q16) >> 3;
                pacer.sample_count += 1;

                let phase = t % 16;
                if phase < O12_RB_DEPTH {
                    if phase == 0 {
                        v2_log.contacts.clear();
                        v2_log.woken.clear();
                    }
                    let snap = &mut v2_snaps[phase];
                    snap.capture(t as u32, &w, u64::MAX);
                    (snap_bytes, snap_count) = (snap_bytes + snap.bytes(), snap_count + 1);
                    snap_most = snap_most.max(snap.bytes());
                    work += (snap.rows.len() / SNAPSHOT_ROW_BYTES) as u64;
                    work += w.step(guess(t), Some(&mut v2_log));
                } else {
                    work += w.step(real[t], None);
                }

                // The late inputs come together: one replay of what player 0 can have reached
                if phase == O12_RB_DEPTH - 1 {
                    let window = &real[t + 1 - O12_RB_DEPTH..=t];
                    let (taint, replay_work) = rollback(&mut w, &v2_snaps, &v2_log, 0b1, 0, window);
                    widest_taint = widest_taint.max(taint.count_ones());
                    work += replay_work;
                }
                acc = mix_u64(acc, u64::from(prev[0].buttons) ^ (pacer.ewma_q16 as u32 as u64));
            }
            v2_wire_bytes = wire_bytes;
            v2_work = work;
            v2_final_digest = w.digest();
            mix_u64(acc, v2_final_digest)
        },
    );

    // Mandatory protocol negative controls:
    // 1) One lost group (11): the next one brings a NACK for it, the resend closes the gap
    let mut rx_k1 = WireV32ReorderRx::new(2);
    for g in 1..=10u16 {
        let _ = rx_k1.on_receive(g, g as u8, 0);
    }
    let k1_nack_ok = rx_k1.on_receive(12, 12, 0) == (10, 0b1);
    let k1_recover_ok = rx_k1.on_receive(11, 12, 0) == (12, 0);

    // 2) Three lost groups (21, 22, 23)
    let mut rx_k3 = WireV32ReorderRx::new(2);
    for g in 1..=20u16 {
        let _ = rx_k3.on_receive(g, (g & 0x1F) as u8, 0);
    }
    let k3_nack_ok = rx_k3.on_receive(24, 24, 0) == (20, 0b111);
    let _ = rx_k3.on_receive(22, 24, 0);
    let _ = rx_k3.on_receive(21, 24, 0);
    let k3_recover_ok = rx_k3.on_receive(23, 24, 0) == (24, 0);

    // 3) Two full windows of credit, which four bits could not count
    let mut rx_cred = WireV32ReorderRx::new(2);
    let _ = rx_cred.on_receive(1, 12, 0);
    let _ = rx_cred.on_receive(2, 24, 0);
    let credit_u5_ok = rx_cred.total_retired == 24;

    // 4) RFC 9443 demux + illegal lean==-128 rejection + urgent-revoke preemption + fail-closed decode
    let rfc_ok = demux_rfc9443(0, false) == Rfc9443Proto::Stun
        && demux_rfc9443(64, true) == Rfc9443Proto::TurnChannelData
        && demux_rfc9443(64, false) == Rfc9443Proto::Quic
        && demux_rfc9443(192, false) == Rfc9443Proto::Quic;
    let good = InputFrame::default();
    let g2_hdr = WireV32Hdr8 { flags_ver: (WIRE_V32_VERSION << 5) | (1 << 4), ..WireV32Hdr8::default() };
    let bad_frame = InputFrame { lean: i8::MIN, ..good };
    let lean_rejected = encode_wire_v32(g2_hdr, &good, &[good, bad_frame], &mut pkt_buf).is_err();
    let mut sat_tokens = 0u32;
    let urgent_hdr = WireV32Hdr8 { credit_u5_flags: 1 << 5, ..g2_hdr };
    let urgent_preempt_ok = !try_send_with_token_bucket(&mut sat_tokens, g2_hdr)
        && try_send_with_token_bucket(&mut sat_tokens, urgent_hdr);
    let trunc_pkt = [0x70u8, 0, 1, 0, 0, 0, 0, 0, 0xFF, 0x01];
    let trunc_rejected = decode_wire_v32(&trunc_pkt, &good, &mut [good; 2]).is_err();

    let invariant_ok = base_final_digest == oracle_digest
        && v2_final_digest == oracle_digest
        && base_wire_ok
        && v2_wire_ok
        && k1_nack_ok
        && k1_recover_ok
        && k3_nack_ok
        && k3_recover_ok
        && credit_u5_ok
        && rfc_ok
        && lean_rejected
        && urgent_preempt_ok
        && trunc_rejected;

    // Rollback state and codec state, and the bytes sent. Both arms bill the bytes that their snapshots hold,
    // not only the used ones; a product must reserve SNAPSHOT_WORST_BYTES for each of v2.
    let base_state = size_of_val(&base_snaps) + base_links.iter().map(WireV3Tx::resident_bytes).sum::<usize>();
    let v2_state = size_of_val(&v2_snaps) - v2_snaps.len() * size_of::<Vec<u8>>()
        + v2_snaps.iter().map(|s| s.rows.capacity()).sum::<usize>()
        + v2_log.contacts.capacity() * size_of::<[u8; 2]>()
        + v2_log.woken.capacity() * size_of::<WakeUndo12>();
    let baseline_bytes = base_state as u64 + base_wire_bytes;
    let v2_bytes = v2_state as u64 + v2_wire_bytes;
    let snap_mean = snap_bytes / snap_count;

    let digest = mix_u64(
        mix_u64(oracle_digest, v2_wire_bytes),
        black_box_u64(base_ret) ^ black_box_u64(v2_ret),
    );

    KernelReport {
        id: "O12",
        name: "coop_wire_v32_rollback_v2",
        subsystem: "D40/NW2",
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
            "vs Wire v3 plan (M6 has no rollback), no loss, two lost packets covered on both sides: sent {base_wire_bytes}B -> {v2_wire_bytes}B (K = 3), rollback state {base_state}B -> {v2_state}B; snapshot mean {snap_mean}B, largest {snap_most}B, worst case {SNAPSHOT_WORST_BYTES}B; up to {widest_taint} of 64 actors replayed"
        ),
    }
}

// ============================================================================
// O13: coop_rejoin_wal_sreplay_v2 (D40 NW2 / NW4, D25 Seam)
// ============================================================================

const O13_REGIONS: usize = 32;
const O13_SUBCHUNKS_PER_REG: usize = 16; // 16 * 4 KiB = 64 KiB region
const O13_TOTAL_SUBCHUNKS: usize = O13_REGIONS * O13_SUBCHUNKS_PER_REG; // 512 sub-chunks
const O13_LEAF_BYTES: usize = 4096;
const O13_SUBCHUNK_SIM_BYTES: usize = 256; // of each leaf, filled and hashed in the hot loop
const O13_PEERS: usize = 3;
const O13_SREPLAY_TICKS: usize = 4096;


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum ReceiptLane { Cue, Combat, Foley, Meta }

impl ReceiptHdr4 {
    fn lane(self) -> ReceiptLane {
        use ReceiptLane::*;
        [Cue, Combat, Foley, Meta][usize::from(self.lane_len >> 14)]
    }

    fn len(self) -> usize { usize::from(self.lane_len & 0x3fff) + 1 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiptKey {
    pub run: u64,
    pub epoch: u64,
    pub tick: u64,
}

/// Distances from head, not wrapped end offsets: full and empty are distinct.
/// `confirmed` includes the published but still pinned prefix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LaneCursor {
    head: usize,
    confirmed: usize,
    used: usize,
}

impl LaneCursor {
    fn advance(pos: usize, by: usize, cap: usize) -> usize {
        debug_assert!(pos < cap && by <= cap);
        let end = pos + by;
        if end >= cap { end - cap } else { end }
    }

    fn release(&mut self, len: usize, cap: usize) {
        self.head = Self::advance(self.head, len, cap);
        self.confirmed -= len;
        self.used -= len;
    }
}

/// Eight shared slots. Only the internal slot counters wrap, with distance <= 8.
/// The table + streams cost exactly 96/128 KiB. SimScratch also owns the control
/// fields and buffer descriptors, counted separately in the O13 resident bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnarReceiptRingV2 {
    table: ReceiptTable,
    streams: [Box<[u8]>; 4],
    lanes: [LaneCursor; 4],
    headers: LaneCursor,
    run: u64,
    epoch: u64,
    next_tick: Option<u64>,
    readers: u16,
    conf_head: u32, // oldest retained, including outstanding reads
    published: u32, // first not yet sent
    conf_tail: u32,
    spec_tail: u32,
}

impl ColumnarReceiptRingV2 {
    pub fn new(first: ReceiptKey, desktop: bool, readers: u16) -> Self {
        assert!(readers != 0);
        let kib = if desktop { [64, 32, 8, 22] } else { [64, 4, 4, 22] };
        Self {
            table: ReceiptTable {
                headers: [ReceiptHdr4::default(); RECEIPT_HEADERS],
                spans: [TickSpanMark16::default(); 8],
            },
            streams: kib.map(|n| vec![0; n * 1024].into_boxed_slice()),
            lanes: Default::default(),
            headers: Default::default(),
            run: first.run,
            epoch: first.epoch,
            next_tick: Some(first.tick),
            readers,
            conf_head: 0,
            published: 0,
            conf_tail: 0,
            spec_tail: 0,
        }
    }

    fn key(&self, tick: u64) -> ReceiptKey {
        ReceiptKey { run: self.run, epoch: self.epoch, tick }
    }

    fn peak(&self) -> [usize; 4] {
        [13_856, if self.streams[1].len() == 4096 { 576 } else { 4_608 }, 512, 5_120]
    }

    /// One synchronous writer. `rows` are the ordered typed runs of the sealed fixture.
    /// Before the first write, reserve the requested headers and a full peak in
    /// *every* predicted lane. Retain only actual bytes. A zero-row tick is valid.
    pub fn append(&mut self, key: ReceiptKey, confirmed: bool, rows: &[(ReceiptLane, &[u8])]) -> bool {
        if self.key(key.tick) != key || self.next_tick != Some(key.tick)
            || self.spec_tail.wrapping_sub(self.conf_head) == 8
            || confirmed && self.conf_tail != self.spec_tail
            || rows.len() > RECEIPT_HEADERS - self.headers.used
        {
            return false;
        }
        let peak = self.peak();
        let mut need = [0usize; 4];
        for &(lane, bytes) in rows {
            let i = lane as usize;
            if bytes.is_empty() || bytes.len() > peak[i] - need[i] {
                return false;
            }
            need[i] += bytes.len();
        }
        for i in 0..4 {
            let reserve = if confirmed { need[i] } else { peak[i] };
            if reserve > self.streams[i].len() - self.lanes[i].used {
                return false;
            }
        }
        let mut hi = LaneCursor::advance(self.headers.head, self.headers.used, RECEIPT_HEADERS);
        self.table.spans[(self.spec_tail & 7) as usize] = TickSpanMark16 {
            tick: key.tick, hdr_start: hi as u16, hdr_count: rows.len() as u16,
            readers: 0, reserved: 0,
        };
        for &(lane, bytes) in rows {
            let (stream, c) = (&mut self.streams[lane as usize], &mut self.lanes[lane as usize]);
            let start = LaneCursor::advance(c.head, c.used, stream.len());
            let n = bytes.len().min(stream.len() - start);
            stream[start..start + n].copy_from_slice(&bytes[..n]);
            if n != bytes.len() {
                stream[..bytes.len() - n].copy_from_slice(&bytes[n..]);
            }
            c.used += bytes.len();
            self.table.headers[hi] = ReceiptHdr4 {
                lane_len: ((lane as u16) << 14) | (bytes.len() - 1) as u16,
                offset: start as u16,
            };
            hi = LaneCursor::advance(hi, 1, RECEIPT_HEADERS);
        }
        self.headers.used += rows.len();
        self.spec_tail = self.spec_tail.wrapping_add(1);
        self.next_tick = key.tick.checked_add(1);
        if confirmed {
            self.conf_tail = self.spec_tail;
            self.headers.confirmed = self.headers.used;
            for c in &mut self.lanes { c.confirmed = c.used; }
        }
        true
    }

    fn header(&self, span: TickSpanMark16, row: usize) -> ReceiptHdr4 {
        self.table.headers[LaneCursor::advance(usize::from(span.hdr_start), row, RECEIPT_HEADERS)]
    }

    // Split one contiguous header interval in two. Both lane totals are
    // already known for the whole interval. Count only the shorter side,
    // at most 240 headers, and take its complement when it is the suffix.
    fn split_counts(&self, first: usize, total: usize, take: usize) -> ([usize; 4], bool) {
        let suffix = total - take < take;
        let (start, count) = if suffix { (first + take, total - take) } else { (first, take) };
        let mut at = LaneCursor::advance(self.headers.head, start, RECEIPT_HEADERS);
        let mut bytes = [0usize; 4];
        for _ in 0..count {
            let h = self.table.headers[at];
            bytes[h.lane() as usize] += h.len();
            at = LaneCursor::advance(at, 1, RECEIPT_HEADERS);
        }
        (bytes, suffix)
    }

    /// The caller supplies the agreed, valid execution frontier. A confirmation
    /// changes ownership only. Neither the headers nor the captured data change.
    pub fn confirm_through(&mut self, frontier: ReceiptKey) -> u32 {
        if frontier != self.key(frontier.tick) { return 0; }
        let before = self.conf_tail;
        let mut take = 0;
        while self.conf_tail != self.spec_tail {
            let span = self.table.spans[(self.conf_tail & 7) as usize];
            if span.tick > frontier.tick { break; }
            take += usize::from(span.hdr_count);
            self.conf_tail = self.conf_tail.wrapping_add(1);
        }
        if take != 0 {
            let h = self.headers;
            let (bytes, suffix) = self.split_counts(h.confirmed, h.used - h.confirmed, take);
            for (lane, n) in self.lanes.iter_mut().zip(bytes) {
                lane.confirmed = if suffix { lane.used - n } else { lane.confirmed + n };
            }
            self.headers.confirmed += take;
        }
        self.conf_tail.wrapping_sub(before)
    }

    /// Constant-time suffix cancellation, even for a full header ring.
    pub fn cancel_speculative(&mut self) -> u32 {
        let cancelled = self.spec_tail.wrapping_sub(self.conf_tail);
        if cancelled != 0 {
            self.next_tick = Some(self.table.spans[(self.conf_tail & 7) as usize].tick);
            self.headers.used = self.headers.confirmed;
            for c in &mut self.lanes { c.used = c.confirmed; }
            self.spec_tail = self.conf_tail;
        }
        cancelled
    }

    /// One presentation pump. Each mask identifies the readers with prepaid
    /// space at that ordinal. Stop at the first blocked tick. Empty ticks consume
    /// one of four credits even though they need no reader or queue space.
    pub fn publish(&mut self, ready: [u16; 4]) -> [Option<ReceiptKey>; 4] {
        let mut sent = [None; 4];
        for (out, mask) in sent.iter_mut().zip(ready) {
            if self.published == self.conf_tail { break; }
            let span = &mut self.table.spans[(self.published & 7) as usize];
            if span.hdr_count != 0 {
                if mask & self.readers != self.readers { break; }
                span.readers = self.readers;
            }
            *out = Some(ReceiptKey { run: self.run, epoch: self.epoch, tick: span.tick });
            self.published = self.published.wrapping_add(1);
        }
        self.retire();
        sent
    }

    fn pinned(&self, key: ReceiptKey, reader: u8) -> Option<usize> {
        let span = self.table.spans[(self.conf_head & 7) as usize];
        let offset = key.tick.checked_sub(span.tick)?;
        if key != self.key(key.tick) || reader >= 16
            || offset >= u64::from(self.published.wrapping_sub(self.conf_head))
        {
            return None;
        }
        let slot = (self.conf_head.wrapping_add(offset as u32) & 7) as usize;
        (self.table.spans[slot].readers & (1 << reader) != 0).then_some(slot)
    }

    /// Only outstanding readers can borrow bytes. No padding at the wrap.
    pub fn row(&self, key: ReceiptKey, reader: u8, index: usize) -> Option<(ReceiptLane, &[u8], &[u8])> {
        let span = self.table.spans[self.pinned(key, reader)?];
        if index >= usize::from(span.hdr_count) { return None; }
        let h = self.header(span, index);
        let bytes = &self.streams[h.lane() as usize];
        let start = usize::from(h.offset);
        let n = h.len().min(bytes.len() - start);
        Some((h.lane(), &bytes[start..start + n], &bytes[..h.len() - n]))
    }

    pub fn acknowledge(&mut self, key: ReceiptKey, reader: u8) -> bool {
        let Some(slot) = self.pinned(key, reader) else { return false };
        self.table.spans[slot].readers &= !(1 << reader);
        self.retire();
        true
    }

    fn retire(&mut self) {
        let mut take = 0;
        while self.conf_head != self.published {
            let span = self.table.spans[(self.conf_head & 7) as usize];
            if span.readers != 0 { break; }
            take += usize::from(span.hdr_count);
            self.conf_head = self.conf_head.wrapping_add(1);
        }
        if take != 0 {
            // Count within the confirmed prefix only. A private suffix can
            // remain live, including when all confirmed bytes are released.
            let (bytes, suffix) = self.split_counts(0, self.headers.confirmed, take);
            for ((lane, stream), n) in self.lanes.iter_mut().zip(&self.streams).zip(bytes) {
                lane.release(if suffix { lane.confirmed - n } else { n }, stream.len());
            }
            self.headers.release(take, RECEIPT_HEADERS);
        }
    }
}

/// Bounded RLE decoder. The first pass checks every token against `encoded` and `max_out_len`, the second
/// writes, so an error leaves `out` as it was.
pub fn decode_bounded_rle(encoded: &[u8], out: &mut [u8], max_out_len: usize) -> Result<usize, &'static str> {
    if max_out_len > out.len() {
        return Err("max_out_len exceeds destination buffer");
    }
    let mut decoded = 0;
    for write in [false, true] {
        let (mut ip, mut op) = (0usize, 0usize);
        while ip < encoded.len() {
            let tag = encoded[ip];
            let n = usize::from(tag & 0x7F) + 1; // of a byte run or of literals
            let is_run = tag & 0x80 != 0;
            let Some(src) = encoded.get(ip + 1..ip + 1 + if is_run { 1 } else { n }) else {
                return Err(if is_run { "truncated RLE run" } else { "truncated RLE literal" });
            };
            if n > max_out_len - op {
                return Err("zip-bomb: decoded length exceeds max_out_len");
            }
            if write && is_run {
                out[op..op + n].fill(src[0]);
            } else if write {
                out[op..op + n].copy_from_slice(src);
            }
            ip += 1 + src.len();
            op += n;
        }
        decoded = op;
    }
    Ok(decoded)
}

fn encode_xor_rle(base: &[u8], cur: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let n = base.len().min(cur.len());
    let mut i = 0usize;
    while i < n {
        let x = base[i] ^ cur[i];
        let mut run = 1usize;
        while i + run < n && run < 128 && (base[i + run] ^ cur[i + run]) == x {
            run += 1;
        }
        if run >= 3 {
            out.push(0x80 | ((run - 1) as u8));
            out.push(x);
            i += run;
        } else {
            let start = i;
            let mut lit = 0usize;
            while i + lit < n && lit < 128 {
                let cx = base[i + lit] ^ cur[i + lit];
                if i + lit + 2 < n
                    && (base[i + lit + 1] ^ cur[i + lit + 1]) == cx
                    && (base[i + lit + 2] ^ cur[i + lit + 2]) == cx
                {
                    break;
                }
                lit += 1;
            }
            if lit == 0 {
                lit = 1;
            }
            out.push((lit - 1) as u8);
            for k in 0..lit {
                out.push(base[start + k] ^ cur[start + k]);
            }
            i += lit;
        }
    }
}

/// BLAKE3-256(tag || bytes 0..224) of a 256 B record.
fn record_seal(tag: &[u8; 8], record: &[u8; 256]) -> [u8; 32] {
    let mut sealed = [0u8; 8 + 224];
    sealed[..8].copy_from_slice(tag);
    sealed[8..].copy_from_slice(&record[..224]);
    blake3_256(&sealed)
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|i| b[at + i]))
}

fn digest_at(b: &[u8], at: usize) -> [u8; 32] {
    std::array::from_fn(|i| b[at + i])
}

const WAL_TAG: &[u8; 8] = b"SAPWAL01";
const WAL_DONE: u8 = 1;
const WAL_PREPARED_CONTINUE: u8 = 2;

impl WalCommit256 {
    /// The record as it goes to disk, sealed.
    pub fn to_bytes(&self) -> [u8; 256] {
        let mut b = [0u8; 256];
        for (at, v) in [(0, self.tx_id), (8, self.store_incarnation), (16, self.certified_floor), (24, self.new_generation)] {
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        (b[32], b[33]) = (self.target_slot, self.state);
        b[34..36].copy_from_slice(&self.version.to_le_bytes());
        for (at, d) in [(40, &self.prev_pair_root), (72, &self.new_pair_root), (104, &self.pack_digest), (136, &self.archive_ref)] {
            b[at..at + 32].copy_from_slice(d);
        }
        b[168..176].copy_from_slice(&self.file_len.to_le_bytes());
        let seal = record_seal(WAL_TAG, &b);
        b[224..].copy_from_slice(&seal);
        b
    }

    /// `None` unless the seal, version, state, slot and zero bytes are right.
    pub fn from_bytes(b: &[u8; 256]) -> Option<Self> {
        let r = Self {
            tx_id: u64_at(b, 0),
            store_incarnation: u64_at(b, 8),
            certified_floor: u64_at(b, 16),
            new_generation: u64_at(b, 24),
            target_slot: b[32],
            state: b[33],
            version: u16::from_le_bytes([b[34], b[35]]),
            _zero0: 0,
            prev_pair_root: digest_at(b, 40),
            new_pair_root: digest_at(b, 72),
            pack_digest: digest_at(b, 104),
            archive_ref: digest_at(b, 136),
            file_len: u64_at(b, 168),
            _zero1: [0; 48],
            seal: digest_at(b, 224),
        };
        // `to_bytes` writes zeros and a fresh seal, so one compare covers both
        let state_ok = match r.state {
            WAL_DONE => r.file_len == 0,
            WAL_PREPARED_CONTINUE => r.file_len != 0,
            _ => false,
        };
        (r.version == 1 && state_ok && r.target_slot < 2 && r.to_bytes() == *b).then_some(r)
    }
}

const SECTOR_BYTES: usize = 512; // written whole or not at all
const SAVE_PAYLOAD_BYTES: usize = 1_496;
const SLOT_BYTES: usize = 8 + 32 + SAVE_PAYLOAD_BYTES; // generation, identity, payload
/// The model's short pack: magic, transaction, both slot identities before and after, then one slot image. The
/// pack of D40 has a 64 B header, four slot identities of 80 B, 64 B part rows and an intent body, and is not
/// built here. The rule that picks the save is the same.
const PACK_HEAD_BYTES: usize = 8 + 8 + 4 * 32;
const PACK_MAGIC: &[u8; 8] = b"SAPPACK1";
/// Places of the circular journal, two for each commit: the DONE record and the record of its Continue file.
const WAL_RECORDS: usize = 8;
const _: () = assert!(WAL_RECORDS >= 4 && WAL_RECORDS % 2 == 0);

/// The power fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PowerFailed;

/// Counts sector writes and flushes and fails after a chosen number of them.
struct Power {
    events_left: Option<usize>,
}

impl Power {
    fn event(&mut self) -> Result<(), PowerFailed> {
        match &mut self.events_left {
            Some(0) => Err(PowerFailed),
            Some(n) => {
                *n -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

/// A file of the crash model: what was written, and what the last flush made durable.
#[derive(Clone)]
struct CrashFile {
    written: Vec<u8>,
    durable: Vec<u8>,
}

impl CrashFile {
    fn new(bytes: usize) -> Self {
        Self { written: vec![0; bytes], durable: vec![0; bytes] }
    }

    fn write(&mut self, at: usize, bytes: &[u8], power: &mut Power) -> Result<(), PowerFailed> {
        let mut done = 0;
        while done < bytes.len() {
            let n = (SECTOR_BYTES - (at + done) % SECTOR_BYTES).min(bytes.len() - done);
            power.event()?;
            self.written[at + done..][..n].copy_from_slice(&bytes[done..done + n]);
            done += n;
        }
        Ok(())
    }

    fn flush(&mut self, power: &mut Power) -> Result<(), PowerFailed> {
        power.event()?;
        self.durable.copy_from_slice(&self.written);
        Ok(())
    }

    /// The file after a power cut. Bit `i` of `kept` says that sector `i` reached the disk unflushed;
    /// a sector past the last bit did not.
    fn after_cut(&self, kept: u32) -> Vec<u8> {
        let mut out = self.durable.clone();
        for (i, (out, written)) in out.chunks_mut(SECTOR_BYTES).zip(self.written.chunks(SECTOR_BYTES)).enumerate() {
            if kept.checked_shr(i as u32).is_some_and(|k| k & 1 != 0) {
                out.copy_from_slice(written);
            }
        }
        out
    }
}

/// BLAKE3-256 of the two identities, A then B. An identity is 32 B in the model and 80 B in D40.
fn pair_root(ids: &[[u8; 32]; 2]) -> [u8; 32] {
    blake3_256(&ids.concat())
}

/// A slot image: generation, BLAKE3-256(generation || payload), payload.
fn slot_image(generation: u64, payload: &[u8]) -> Vec<u8> {
    let sealed = [&generation.to_le_bytes()[..], payload].concat();
    [&sealed[..8], &blake3_256(&sealed), payload].concat()
}

/// Generation and identity of a slot image whose bytes are whole. A file of any other length than a slot is
/// refused before a byte is read or hashed.
fn read_slot(image: &[u8]) -> Option<(u64, [u8; 32])> {
    if image.len() != SLOT_BYTES {
        return None;
    }
    let sealed = [&image[..8], &image[40..]].concat();
    let id = digest_at(image, 8);
    (blake3_256(&sealed) == id).then(|| (u64_at(image, 0), id))
}

const CONTINUE_MAGIC: &[u8; 8] = b"SAPCONT1";
const CONTINUE_HEAD_BYTES: usize = 128;
/// Tier, mod set and build that a prepared Continue file was made for.
const O13_PROFILE: [u8; 32] = [0x71; 32];

/// `prepared_continue.sav` of the save that `done` names: magic, incarnation, transaction, generation, profile,
/// root of the loaded state and `continue_digest`, then the tables at a multiple of 64 bytes.
fn continue_file(done: &WalCommit256, profile: &[u8; 32], sim_root: &[u8; 32], tables: &[u8]) -> Vec<u8> {
    let mut file = Vec::with_capacity(CONTINUE_HEAD_BYTES + tables.len());
    file.extend_from_slice(CONTINUE_MAGIC);
    for id in [done.store_incarnation, done.tx_id, done.new_generation] {
        file.extend_from_slice(&id.to_le_bytes());
    }
    file.extend_from_slice(profile);
    file.extend_from_slice(sim_root);
    file.extend_from_slice(&[0; 32]);
    file.extend_from_slice(tables);
    let digest = continue_digest(&file);
    file[96..128].copy_from_slice(&digest);
    file
}

/// BLAKE3-256 of the file without its own digest at 96..128.
fn continue_digest(file: &[u8]) -> [u8; 32] {
    blake3_256(&[&file[..96], &file[CONTINUE_HEAD_BYTES..]].concat())
}

/// The tables of a prepared Continue file, if `r` names these bytes and they were made for this profile. In the
/// model the tables are the whole state, so their digest is its root. `None` means the full decode.
fn open_continue<'a>(r: &WalCommit256, file: &'a [u8], profile: &[u8; 32]) -> Option<&'a [u8]> {
    if file.len() as u64 != r.file_len || file.len() < CONTINUE_HEAD_BYTES {
        return None;
    }
    let tables = &file[CONTINUE_HEAD_BYTES..];
    (file[..8] == *CONTINUE_MAGIC
        && [u64_at(file, 8), u64_at(file, 16), u64_at(file, 24)] == [r.store_incarnation, r.tx_id, r.new_generation]
        && digest_at(file, 32) == *profile
        && digest_at(file, 96) == r.pack_digest
        && continue_digest(file) == r.pack_digest
        && digest_at(file, 64) == blake3_256(tables))
    .then_some(tables)
}

/// What a restart may do with the save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery<'a> {
    /// No commit record and no slot.
    Empty,
    /// The save of the last commit record: its generation and payload.
    Committed(u64, &'a [u8]),
    /// That save is lost, or the journal is. The newest whole slot, if there is one, may only be read.
    Unresolved(Option<(u64, &'a [u8])>),
}

/// What is on disk when the game starts again.
#[derive(Clone)]
struct DiskImage {
    slots: [Vec<u8>; 2],
    pack: Vec<u8>, // empty when its directory entry was lost
    wal: Vec<u8>,
    prepared: Vec<u8>, // prepared_continue.sav
}

impl DiskImage {
    /// The whole records of one state, the last transaction first.
    fn records(&self, incarnation: u64, state: u8) -> Vec<WalCommit256> {
        let mut found: Vec<WalCommit256> = self
            .wal
            .chunks_exact(256)
            .filter_map(|b| WalCommit256::from_bytes(b.try_into().expect("a chunk of 256")))
            .filter(|r| r.state == state && r.store_incarnation == incarnation && r.new_generation > r.certified_floor)
            .collect();
        found.sort_unstable_by_key(|r| std::cmp::Reverse(r.tx_id));
        found
    }

    /// Only the last commit record counts: its save comes from its slot, or from its pack when the slot is not
    /// written yet. An older record never stands in for it, and a pack without a record is aborted.
    fn recover(&self, incarnation: u64) -> Recovery<'_> {
        let slots = self.slots.each_ref().map(|s| read_slot(s).map(|(generation, _)| (generation, &s[40..])));
        let newest = slots.into_iter().flatten().max_by_key(|&(generation, _)| generation);
        let Some(&r) = self.records(incarnation, WAL_DONE).first() else {
            return if newest.is_none() { Recovery::Empty } else { Recovery::Unresolved(newest) };
        };
        if newest.is_some_and(|(generation, _)| generation > r.new_generation) {
            return Recovery::Unresolved(newest); // its record is gone
        }
        match slots[usize::from(r.target_slot)] {
            Some((generation, payload)) if generation == r.new_generation => Recovery::Committed(generation, payload),
            _ => match self.pack_payload(&r) {
                Some(payload) => Recovery::Committed(r.new_generation, payload),
                None => Recovery::Unresolved(newest),
            },
        }
    }

    /// The payload in the pack, if this is the pack that the record names.
    fn pack_payload(&self, r: &WalCommit256) -> Option<&[u8]> {
        if self.pack.len() != PACK_HEAD_BYTES + SLOT_BYTES || blake3_256(&self.pack) != r.pack_digest {
            return None;
        }
        let ids: [[u8; 32]; 4] = std::array::from_fn(|i| digest_at(&self.pack, 16 + 32 * i));
        let image = &self.pack[PACK_HEAD_BYTES..];
        (self.pack[..8] == *PACK_MAGIC
            && u64_at(&self.pack, 8) == r.tx_id
            && pair_root(&[ids[0], ids[1]]) == r.prev_pair_root
            && pair_root(&[ids[2], ids[3]]) == r.new_pair_root
            && read_slot(image) == Some((r.new_generation, ids[2 + usize::from(r.target_slot)])))
        .then_some(&image[40..])
    }

    /// The tables of the prepared Continue file, if its record repeats the commit record of the save that loads
    /// and names these bytes. Otherwise the save is decoded in full.
    fn prepared_continue(&self, incarnation: u64, profile: &[u8; 32]) -> Option<&[u8]> {
        let Recovery::Committed(..) = self.recover(incarnation) else { return None };
        let done = *self.records(incarnation, WAL_DONE).first()?;
        let same_save = |r: &&WalCommit256| {
            WalCommit256 { state: WAL_DONE, file_len: 0, pack_digest: done.pack_digest, seal: done.seal, ..**r } == done
        };
        let records = self.records(incarnation, WAL_PREPARED_CONTINUE);
        records.iter().find(same_save).and_then(|r| open_continue(r, &self.prepared, profile))
    }
}

/// Two-slot save store with a journal. `commit` is done when it returns; `settle` copies the save to its slot
/// later, and only then may the next commit write over the pack.
#[derive(Clone)]
struct SaveStore {
    incarnation: u64,
    generation: u64, // also the last transaction
    slots: [CrashFile; 2],
    ids: [[u8; 32]; 2],
    pack: CrashFile,
    pack_entry: CrashFile, // one byte: the pack's name is in its directory
    wal: CrashFile,
    done_at: usize, // place of the newest DONE record; after a restart the scan of the journal finds it
    done: Option<WalCommit256>,
    prepared: CrashFile,
}

impl SaveStore {
    /// A store that has saved `payload` as generation 1 and 2, with room for `table_bytes` of Continue tables.
    fn new(incarnation: u64, payload: &[u8], table_bytes: usize) -> Self {
        let mut s = Self {
            incarnation,
            generation: 0,
            slots: [CrashFile::new(SLOT_BYTES), CrashFile::new(SLOT_BYTES)],
            ids: [[0; 32]; 2],
            pack: CrashFile::new(PACK_HEAD_BYTES + SLOT_BYTES),
            pack_entry: CrashFile { written: vec![1], durable: vec![1] },
            wal: CrashFile::new(WAL_RECORDS * 256),
            done_at: WAL_RECORDS - 2,
            done: None,
            prepared: CrashFile::new(CONTINUE_HEAD_BYTES + table_bytes),
        };
        let mut power = Power { events_left: None };
        for _ in 0..2 {
            s.commit(payload, false, &mut power).and_then(|_| s.settle(&mut power)).expect("the power is on");
        }
        s
    }

    /// Writes a journal record at its place and flushes it. The newest DONE record is at `done_at`, the record
    /// of its Continue file at the next place, over an older one for the same save, and the next DONE record
    /// after that. So no write goes over the newest DONE record.
    fn write_record(&mut self, at: usize, record: &WalCommit256, power: &mut Power) -> Result<(), PowerFailed> {
        self.wal.write(at * 256, &record.to_bytes(), power)?;
        self.wal.flush(power)
    }

    /// Two flushes (pack, journal), or three when the pack is a new file and its directory must be flushed
    /// too. Returns the bytes hashed and written and the flushes.
    fn commit(&mut self, payload: &[u8], new_pack_file: bool, power: &mut Power) -> Result<u64, PowerFailed> {
        let generation = self.generation + 1;
        let target = (generation & 1) as usize;
        let image = slot_image(generation, payload);
        let mut ids = self.ids;
        ids[target] = digest_at(&image, 8);
        let mut pack = Vec::with_capacity(self.pack.written.len());
        pack.extend_from_slice(PACK_MAGIC);
        pack.extend_from_slice(&generation.to_le_bytes());
        pack.extend_from_slice(&[self.ids, ids].concat().concat());
        pack.extend_from_slice(&image);
        let record = WalCommit256 {
            tx_id: generation,
            store_incarnation: self.incarnation,
            certified_floor: self.generation,
            new_generation: generation,
            target_slot: target as u8,
            state: WAL_DONE,
            version: 1,
            _zero0: 0,
            prev_pair_root: pair_root(&self.ids),
            new_pair_root: pair_root(&ids),
            pack_digest: blake3_256(&pack),
            archive_ref: [0; 32],
            file_len: 0,
            _zero1: [0; 48],
            seal: [0; 32],
        };
        let hashed = (image.len() - 32) + 2 * 64 + pack.len() + 232;
        let written = pack.len() + 256;

        if new_pack_file {
            self.pack = CrashFile::new(pack.len());
            self.pack_entry = CrashFile { written: vec![1], durable: vec![0] };
        }
        self.pack.write(0, &pack, power)?;
        self.pack.flush(power)?;
        if new_pack_file {
            self.pack_entry.flush(power)?;
        }
        let at = (self.done_at + 2) % WAL_RECORDS;
        self.write_record(at, &record, power)?;
        (self.generation, self.ids, self.done, self.done_at) = (generation, ids, Some(record), at);
        Ok((hashed + written) as u64 + if new_pack_file { 3 } else { 2 })
    }

    /// Copies the committed save from the pack to its slot: one more flush.
    fn settle(&mut self, power: &mut Power) -> Result<u64, PowerFailed> {
        let target = (self.generation & 1) as usize;
        let image = &self.pack.written[PACK_HEAD_BYTES..];
        self.slots[target].write(0, image, power)?;
        self.slots[target].flush(power)?;
        Ok(SLOT_BYTES as u64 + 1)
    }

    /// Off the save path: writes the prepared Continue file of the last save, then its record. Two flushes, and
    /// neither can hurt the save, however often the file is written again. `decoded` is what the full decode of
    /// that save gives; its root goes in the file.
    fn prepare_continue(&mut self, tables: &[u8], decoded: &[u8], power: &mut Power) -> Result<u64, PowerFailed> {
        let Some(done) = self.done else { return Ok(0) };
        let file = continue_file(&done, &O13_PROFILE, &blake3_256(decoded), tables);
        self.prepared.write(0, &file, power)?;
        self.prepared.flush(power)?;
        let (state, file_len) = (WAL_PREPARED_CONTINUE, file.len() as u64);
        let record = WalCommit256 { state, file_len, pack_digest: digest_at(&file, 96), ..done };
        self.write_record(self.done_at + 1, &record, power)?;
        // The root, the digest of the file without itself, the file, the record sealed and written, two flushes
        Ok(decoded.len() as u64 + (file_len - 32) + file_len + 232 + 256 + 2)
    }

    /// Bits 0 to 3 of `kept` are the sectors of whichever file was not flushed, bit 4 the pack's name.
    fn after_cut(&self, kept: u32) -> DiskImage {
        DiskImage {
            slots: self.slots.each_ref().map(|s| s.after_cut(kept)),
            pack: if self.pack_entry.after_cut(kept >> 4) == [1] { self.pack.after_cut(kept) } else { Vec::new() },
            wal: self.wal.after_cut(kept),
            prepared: self.prepared.after_cut(kept),
        }
    }
}

/// With its header the prepared Continue file of the crash runs has two sectors.
const CRASH_TABLE_BYTES: usize = 2 * SECTOR_BYTES - CONTINUE_HEAD_BYTES;

/// Cuts the power after every sector write and flush of a save and starts again from every choice of unflushed
/// sectors that reached the disk. The save must be the old one or the new one, the new one once `commit`
/// returned, and the old one if nothing unflushed survived before that. The prepared Continue file must be the
/// one of the save that loads, or refused. Returns the digests of the distinct disk images tried.
fn crash_every_point(new_pack_file: bool) -> Result<std::collections::BTreeSet<[u8; 32]>, String> {
    let (old, new) = ([0x11u8; SAVE_PAYLOAD_BYTES], [0x22u8; SAVE_PAYLOAD_BYTES]);
    let (old_table, new_table) = ([0x33u8; CRASH_TABLE_BYTES], [0x44u8; CRASH_TABLE_BYTES]);
    let mut base = SaveStore::new(7, &old, old_table.len());
    // The Continue file of the old save was written more often than the journal has places
    for _ in 0..=WAL_RECORDS {
        base.prepare_continue(&old_table, &old_table, &mut Power { events_left: None }).map_err(|e| format!("{e:?}"))?;
    }
    let mut images = std::collections::BTreeSet::new();
    for events in 0.. {
        let mut store = base.clone();
        let mut power = Power { events_left: Some(events) };
        let committed = store.commit(&new, new_pack_file, &mut power).is_ok();
        let settled = committed && store.settle(&mut power).is_ok();
        let prepared = settled && store.prepare_continue(&new_table, &new_table, &mut power).is_ok();
        for kept in 0..32 {
            let disk = store.after_cut(kept);
            images.insert(blake3_256(&[&disk.slots[0][..], &disk.slots[1], &disk.pack, &disk.wal, &disk.prepared].concat()));
            let got = disk.recover(7);
            let is_old = got == Recovery::Committed(2, &old);
            let is_new = got == Recovery::Committed(3, &new);
            let right = if committed { is_new } else { is_old || is_new && kept != 0 };
            let table_right = match disk.prepared_continue(7, &O13_PROFILE) {
                Some(table) => is_new && table == new_table || is_old && table == old_table,
                None => !prepared && !(is_old && !committed),
            };
            if !right || !table_right {
                return Err(format!("cut after {events} events, sectors {kept:#b}: {got:?}"));
            }
        }
        if prepared {
            break;
        }
    }
    Ok(images)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SreplayError {
    Malformed(&'static str),
    /// The first block of ticks that is not what was recorded.
    WrongBlock { first_tick: u32 },
}

const SREPLAY_NEUTRAL: u8 = 0x01;
const SREPLAY_ACTION: u8 = 0x02;
const SREPLAY_BLOCK_TICKS: usize = 60;

/// BLAKE3-256(prev || the block's actions, 8 B each); a last block of fewer than 60 ticks also hashes its
/// length (u32). This is the kernel's model: the replay file chains the closing digests of every control under
/// "SREPLAY5/CHAIN".
fn sreplay_block(prev: &[u8; 32], actions: &[u16]) -> [u8; 32] {
    let mut buf = [0u8; 32 + SREPLAY_BLOCK_TICKS * 8];
    buf[..32].copy_from_slice(prev);
    let mut len = 32;
    for &a in actions {
        buf[len..len + 8].copy_from_slice(&u64::from(a).to_le_bytes());
        len += 8;
    }
    if actions.len() < SREPLAY_BLOCK_TICKS {
        buf[len..len + 4].copy_from_slice(&(actions.len() as u32).to_le_bytes());
        len += 4;
    }
    blake3_256(&buf[..len])
}

/// One checkpoint for each second of ticks. Returns the bytes hashed.
fn sreplay_chain(actions: &[u16], chain: &mut Vec<[u8; 32]>) -> u64 {
    chain.clear();
    let mut prev = [0u8; 32];
    for block in actions.chunks(SREPLAY_BLOCK_TICKS) {
        prev = sreplay_block(&prev, block);
        chain.push(prev);
    }
    (chain.len() * 32 + actions.len() * 8) as u64
}

/// SREPLAY v5.1 tick stream, records of 8 packed bytes: a neutral span (tag 0x01, ticks u32, flags u24), which
/// ends at every checkpoint, or one action (tag 0x02, action u16, zeros; the file has the whole batch here).
fn encode_sreplay_v51(actions: &[u16], stream: &mut Vec<u8>) {
    stream.clear();
    let mut t = 0usize;
    while t < actions.len() {
        let block_end = (t / SREPLAY_BLOCK_TICKS + 1) * SREPLAY_BLOCK_TICKS;
        let run = actions[t..block_end.min(actions.len())].iter().take_while(|&&a| a == 0).count();
        let mut record = [0u8; 8];
        if run > 0 {
            record[0] = SREPLAY_NEUTRAL;
            record[1..5].copy_from_slice(&(run as u32).to_le_bytes());
        } else {
            record[0] = SREPLAY_ACTION;
            record[1..3].copy_from_slice(&actions[t].to_le_bytes());
        }
        stream.extend_from_slice(&record);
        t += run.max(1);
    }
}

/// Fail-closed decoder: refuses unknown tags, flags this version does not know, empty spans, spans across a
/// checkpoint, a span split in two, trailing bytes and another tick count, then checks every block against
/// `chain`. So one replay has one form. `actions` is written last: an error leaves it as it was.
pub fn decode_sreplay_v51_strict(
    stream: &[u8],
    chain: &[[u8; 32]],
    expected_ticks: u32,
    actions: &mut Vec<u16>,
) -> Result<(), SreplayError> {
    use SreplayError::{Malformed, WrongBlock};
    let records = stream.chunks_exact(8);
    if !records.remainder().is_empty() {
        return Err(Malformed("trailing bytes"));
    }
    let span_ticks = |r: &[u8]| u32::from_le_bytes([r[1], r[2], r[3], r[4]]) as usize;
    let (mut ticks, mut after_span) = (0usize, false);
    for r in records.clone() {
        let left = expected_ticks as usize - ticks;
        let in_block = ticks % SREPLAY_BLOCK_TICKS;
        let is_span = r[0] == SREPLAY_NEUTRAL;
        let run = match r[0] {
            SREPLAY_NEUTRAL if r[5..] == [0; 3] => span_ticks(r),
            SREPLAY_NEUTRAL => return Err(Malformed("unknown span flags")),
            SREPLAY_ACTION if r[3..] == [0; 5] && r[1..3] != [0; 2] => 1,
            SREPLAY_ACTION => return Err(Malformed("bad action record")),
            _ => return Err(Malformed("unknown tag")),
        };
        if run == 0 || run > left.min(SREPLAY_BLOCK_TICKS - in_block) {
            return Err(Malformed("empty span, or one past a checkpoint or the end"));
        }
        if is_span && after_span && in_block != 0 {
            return Err(Malformed("a neutral span is split"));
        }
        ticks += run;
        after_span = is_span;
    }
    if ticks != expected_ticks as usize || chain.len() != ticks.div_ceil(SREPLAY_BLOCK_TICKS) {
        return Err(Malformed("truncated stream"));
    }
    let decoded = || {
        records.clone().flat_map(|r| match r[0] {
            SREPLAY_ACTION => std::iter::repeat_n(u16::from_le_bytes([r[1], r[2]]), 1),
            _ => std::iter::repeat_n(0, span_ticks(r)),
        })
    };
    let (mut prev, mut block, mut next) = ([0u8; 32], [0u16; SREPLAY_BLOCK_TICKS], decoded());
    for (i, want) in chain.iter().enumerate() {
        let first = i * SREPLAY_BLOCK_TICKS;
        let block = &mut block[..SREPLAY_BLOCK_TICKS.min(ticks - first)];
        block.fill_with(|| next.next().unwrap_or(0));
        prev = sreplay_block(&prev, block);
        if prev != *want {
            return Err(WrongBlock { first_tick: first as u32 });
        }
    }
    actions.clear();
    actions.reserve(ticks);
    actions.extend(decoded());
    Ok(())
}

/// Digest of one 4 KiB leaf of the rejoin manifest, bound to its place.
fn rejoin_leaf(idx: usize, bytes: &[u8]) -> [u8; 32] {
    blake3_merge_256(b"REJOINLF", &[&(idx as u32).to_le_bytes(), bytes])
}

// Only this owner can give out a mutable leaf. Its invalidations have an
// independent lifetime from rollback, save dirty bits and any guest manifest.
// Replacing the page (including a change of layout) starts cold.
mod rejoin_page {
    use super::{rejoin_leaf, O13_LEAF_BYTES, O13_TOTAL_SUBCHUNKS};

    pub(super) struct Page<const N: usize> {
        data: Vec<[u8; N]>,
        digests: Vec<[u8; 32]>,
        stale: [u32; O13_TOTAL_SUBCHUNKS / 32],
    }

    impl<const N: usize> Page<N> {
        pub(super) fn new(data: Vec<[u8; N]>) -> Self {
            assert!((1..=O13_LEAF_BYTES).contains(&N) && data.len() == O13_TOTAL_SUBCHUNKS);
            Self {
                data,
                digests: vec![[0; 32]; O13_TOTAL_SUBCHUNKS],
                stale: [u32::MAX; O13_TOTAL_SUBCHUNKS / 32],
            }
        }

        pub(super) fn edit(&mut self, i: usize) -> Option<&mut [u8; N]> {
            let leaf = self.data.get_mut(i)?;
            self.stale[i / 32] |= 1 << (i % 32);
            Some(leaf)
        }

        // Both borrows pin one synchronous cut until the last read. A caller
        // with writes outside this owner must take the cold path instead.
        pub(super) fn cut(&mut self) -> (&[[u8; N]], &[[u8; 32]], usize) {
            let mut refreshed = 0;
            for (word, bits) in self.stale.iter_mut().enumerate() {
                while *bits != 0 {
                    let i = 32 * word + bits.trailing_zeros() as usize;
                    self.digests[i] = rejoin_leaf(i, &self.data[i]);
                    *bits &= *bits - 1;
                    refreshed += 1;
                }
            }
            (&self.data, &self.digests, refreshed)
        }

        pub(super) fn index_bytes(&self) -> usize {
            std::mem::size_of_val(&self.stale) + self.digests.capacity() * 32
        }
    }
}

// The caller supplies a verified, matching Day-1 slice or the required zero
// base. Never XOR against the guest's current leaf. Scratch stays private until
// both the exact extent and all 32 bytes of the expected digest have matched.
fn rebuild_rejoin_leaf(
    index: usize, base: &[u8], encoded: &[u8], expected: &[u8; 32], scratch: &mut [u8],
) -> Option<[u8; 32]> {
    if index >= O13_TOTAL_SUBCHUNKS || !(1..=O13_LEAF_BYTES).contains(&base.len()) {
        return None;
    }
    let n = decode_bounded_rle(encoded, scratch, base.len()).ok()?;
    if n != base.len() { return None; }
    for (d, b) in scratch[..n].iter_mut().zip(base) { *d ^= b; }
    let leaf = rejoin_leaf(index, &scratch[..n]);
    (leaf == *expected).then_some(leaf)
}

fn table_bytes(table: &[u32]) -> Vec<u8> {
    table.iter().flat_map(|e| e.to_le_bytes()).collect()
}

/// Open-addressed table of the resident keys, `key | 1` at the first free entry. Returns the entries visited.
fn build_resident_table(keys: &[u32], table: &mut [u32]) -> u64 {
    table.fill(0);
    let mut visited = 0;
    for &k in keys {
        let mut slot = k as usize & (table.len() - 1);
        visited += 1;
        while table[slot] != 0 {
            slot = (slot + 1) & (table.len() - 1);
            visited += 1;
        }
        table[slot] = k | 1;
    }
    visited
}

fn run_o13() -> KernelReport {
    let mut rng = SplitMix64::new(0x5A99_0013_0001_u64);

    // 1) 512 sub-chunks (32 regions * 16 sub-chunks), of which the host changed 12 since the guest left
    let mut base_chunks = vec![[0u8; O13_SUBCHUNK_SIM_BYTES]; O13_TOTAL_SUBCHUNKS];
    for c in &mut base_chunks {
        c.fill((rng.next_u32() & 0xFF) as u8);
    }
    let mut cur_chunks = base_chunks.clone();
    let mut host_page = rejoin_page::Page::new(base_chunks.clone());
    let dirty_indices = [3usize, 19, 44, 71, 112, 165, 208, 259, 301, 350, 412, 488];
    // Both arms replay the same stores on each pass. No unchanged-value shortcut
    // is permitted, even when a second write stores exactly the first value.
    let edit = |idx: usize, leaf: &mut [u8; O13_SUBCHUNK_SIM_BYTES]| {
        for k in 0..16 {
            leaf[k] = base_chunks[idx][k] ^ 0x5A_u8.wrapping_add(k as u8);
        }
    };
    // The guest sends the manifest of what it still has
    let guest_manifest: Vec<[u8; 32]> = base_chunks.iter().enumerate().map(|(i, c)| rejoin_leaf(i, c)).collect();
    let guest_root = blake3_256(&guest_manifest.concat());

    // 2) Prepared Continue (.sav) pre-indexed flat map (2,048 resident entries), and a save
    let resident_keys: [u32; 2048] = std::array::from_fn(|i| (i as u32).wrapping_mul(2654435761));
    let mut prepared_sav_table = vec![0u32; 4096];
    build_resident_table(&resident_keys, &mut prepared_sav_table);
    let prepared_tables = table_bytes(&prepared_sav_table);
    let save_payload = [0x3Cu8; SAVE_PAYLOAD_BYTES];

    // 3) SREPLAY v5.1 tick sequence (4,096 ticks, 97% neutral)
    let mut replay_actions = [0u16; O13_SREPLAY_TICKS];
    for t in (0..O13_SREPLAY_TICKS).step_by(32) {
        replay_actions[t] = ((t >> 5) as u16) | 1;
    }

    // The staging buffer has the product size; the model fills 256 B of each 4 KiB leaf
    let mut base_stage = vec![0u8; O13_TOTAL_SUBCHUNKS * O13_LEAF_BYTES];
    let mut base_bitmap = vec![0u64; 65_536 / 64];
    let mut base_ht = vec![0u32; 4096];
    let mut base_slot = CrashFile::new(SLOT_BYTES);
    let mut base_receipts: Vec<(u32, [u8; 4])> = Vec::with_capacity(512);
    let mut base_stream: Vec<u8> = Vec::with_capacity(O13_SREPLAY_TICKS * 8);
    let mut base_chain = Vec::with_capacity(O13_SREPLAY_TICKS.div_ceil(SREPLAY_BLOCK_TICKS));
    let mut base_check = Vec::with_capacity(base_chain.capacity());
    let mut base_rows = Vec::with_capacity(O13_SREPLAY_TICKS);
    let mut base_rows_ok = false;

    let mut v2_missing = [0u32; O13_TOTAL_SUBCHUNKS / 32];
    let mut refreshed = 0usize;
    let mut rebuilt_ok = false;
    let mut v2_rle_buf = Vec::with_capacity(O13_LEAF_BYTES + O13_LEAF_BYTES / 128);
    let mut v2_dec_buf = vec![0u8; O13_LEAF_BYTES];
    let mut v2_old_leaf = vec![0u8; O13_LEAF_BYTES];
    let mut v2_pacer = BoundedPacer416 {
        chunk_budget: 256,
        peer_count: O13_PEERS as u32,
        in_flight: [0; 4],
        cursor: [0; 4],
        window_buf: [0; 360],
    };
    let mut v2_dirty = DirtyStripeTrackerV3Da::new();
    let first = ReceiptKey { run: 1, epoch: 1, tick: 0 };
    let mut v2_receipts = ColumnarReceiptRingV2::new(first, true, 1);
    let mut v2_stream: Vec<u8> = Vec::with_capacity(4_096);
    let mut v2_chain = Vec::with_capacity(base_chain.capacity());
    let mut v2_actions: Vec<u16> = Vec::with_capacity(O13_SREPLAY_TICKS);
    let mut v2_replay = Err(SreplayError::Malformed("not run"));
    let store_init = SaveStore::new(1, &save_payload, prepared_tables.len());
    let mut v2_store = store_init.clone();
    let mut v2_sav_ok = false;

    let marks: [u32; 17] = std::array::from_fn(|i| if i < 16 { i as u32 * 16 + 3 } else { 28_000 });
    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_rejoin_digest = 0u64;
    let mut v2_rejoin_digest = 0u64;

    // Work of both arms: a byte hashed, compared, copied, coded or written, a word, table entry or stripe
    // visited, a receipt and a flush are 1 each.
    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        1,
        2,
        || {
            let mut work = 0u64;
            let mut acc = 0u64;

            // (a) One staged snapshot of the whole world, hashed once and shared by the three peers
            let mut pd = 0u64;
            for &i in &dirty_indices { edit(i, &mut cur_chunks[i]); }
            work += (16 * dirty_indices.len()) as u64;
            for (i, (chunk, stage)) in cur_chunks.iter().zip(base_stage.chunks_exact_mut(O13_LEAF_BYTES)).enumerate() {
                let stage = &mut stage[..O13_SUBCHUNK_SIM_BYTES];
                stage.copy_from_slice(chunk);
                pd = mix_u64(pd, digest_lo_u64(&rejoin_leaf(i, stage)));
                work += 2 * O13_SUBCHUNK_SIM_BYTES as u64;
            }
            base_rejoin_digest = pd;
            acc = mix_u64(acc, pd);

            // (b) A flat bitmap of the 65,536 stripes: mark, then scan and clear every word
            for &s in &marks {
                base_bitmap[s as usize >> 6] |= 1 << (s & 63);
            }
            let mut seen = 0u32;
            for word in &mut base_bitmap {
                seen += std::mem::take(word).count_ones();
            }
            acc = mix_u64(acc, u64::from(seen));
            work += marks.len() as u64 + base_bitmap.len() as u64;

            // (c) Receipts in a plain queue: 4 confirmed and 4 speculative ticks of 8, then a cancel.
            // The fixed fixture order implies each lane from its ordinal at zero storage cost.
            base_receipts.clear();
            for t in 0..8u32 {
                for i in 0..8u8 {
                    base_receipts.push((t, [t as u8 + i, t as u8, 0, 0]));
                    work += 1;
                }
            }
            base_receipts.truncate(4 * 8);

            // (d) M6's single slot (new file, then its directory: two flushes) and the full decode on Continue
            let mut power = Power { events_left: None };
            let image = slot_image(3, &save_payload);
            let saved = base_slot.write(0, &image, &mut power).and_then(|()| base_slot.flush(&mut power));
            acc = mix_u64(acc, u64::from(saved.is_ok()));
            work += (image.len() - 32 + image.len()) as u64 + 2;
            work += build_resident_table(&resident_keys, &mut base_ht);

            // (e) One 8 B action a tick with the same checkpoints, written and then read back
            base_stream.clear();
            for &a in &replay_actions {
                base_stream.extend_from_slice(&u64::from(a).to_le_bytes());
            }
            work += sreplay_chain(&replay_actions, &mut base_chain);
            base_rows.clear();
            base_rows.extend(base_stream.chunks_exact(8).map(|r| u16::from_le_bytes([r[0], r[1]])));
            work += sreplay_chain(&base_rows, &mut base_check);
            work += 2 * base_stream.len() as u64;
            base_rows_ok = base_rows == replay_actions && base_check == base_chain;

            base_work = work;
            acc
        },
        || {
            let mut work = 0u64;
            let mut acc = 0u64;

            // (a) The warmup builds the host's own cold index of all 512 leaves.
            // Each subsequent pass dirties the same 12. Compare every host leaf
            // to the guest once, then traverse the complement of those same masks.
            for &i in &dirty_indices {
                edit(i, host_page.edit(i).expect("a leaf in the page"));
            }
            let (chunks, leaves, hashes) = host_page.cut();
            refreshed = hashes;
            work += (17 * dirty_indices.len() + v2_missing.len()
                + hashes * (O13_SUBCHUNK_SIM_BYTES + 1) + 32 * leaves.len()) as u64;
            for (page, (now, had)) in leaves.chunks_exact(32).zip(guest_manifest.chunks_exact(32)).enumerate() {
                let have_mask = (0..32).fold(0u32, |m, k| m | u32::from(now[k] == had[k]) << k);
                let req = RejoinHaveReq40 { manifest_root: guest_root, page_idx: page as u32, have_mask };
                v2_missing[page] = !req.have_mask;
                let root = digest_lo_u64(&req.manifest_root);
                acc = mix_u64(acc, root ^ u64::from(req.page_idx) << 32 ^ u64::from(req.have_mask));
            }
            let mut pd = 0u64;
            let mut sent = 0u64;
            rebuilt_ok = true;
            for (i, had) in guest_manifest.iter().enumerate() {
                let mut leaf = *had;
                if v2_missing[i / 32] & (1 << (i % 32)) != 0 {
                    let old = &mut v2_old_leaf[..O13_SUBCHUNK_SIM_BYTES];
                    old.copy_from_slice(&base_chunks[i]);
                    encode_xor_rle(old, &chunks[i], &mut v2_rle_buf);
                    let Some(got) = rebuild_rejoin_leaf(i, &base_chunks[i], &v2_rle_buf, &leaves[i], &mut v2_dec_buf)
                    else { rebuilt_ok = false; break };
                    leaf = got;
                    sent += 1;
                    // Read, code, rebuild, hash and verify the full digest.
                    work += (4 * O13_SUBCHUNK_SIM_BYTES + 2 * v2_rle_buf.len() + 32) as u64;
                }
                pd = mix_u64(pd, digest_lo_u64(&leaf));
            }
            // All peers read the same encoded leaves
            v2_pacer.cursor[..O13_PEERS].fill(sent);
            v2_rejoin_digest = pd;
            acc = mix_u64(acc, pd);

            // (b) Split-clear DirtyStripeTrackerV3Da: clearing the rollback tier keeps the save pages
            let mut cap = [0u64; 64];
            v2_dirty.cut_save(&mut cap);
            for &s in &marks {
                v2_dirty.mark_stripe(s);
            }
            work += marks.len() as u64 + v2_dirty.clear_rollback_only();

            // (c) 8-tick ColumnarReceiptRingV2 (4 confirmed + 4 speculative, then a cancel)
            // Isolated benchmark iterations, no published or pinned readers.
            v2_receipts.next_tick = Some(0);
            v2_receipts.lanes = Default::default();
            v2_receipts.headers = Default::default();
            (v2_receipts.conf_tail, v2_receipts.spec_tail) = (0, 0);
            for tick in 0..8u64 {
                let words: [[u8; 4]; 8] = std::array::from_fn(|i| [tick as u8 + i as u8, tick as u8, 0, 0]);
                let lanes = [ReceiptLane::Cue, ReceiptLane::Combat, ReceiptLane::Foley, ReceiptLane::Meta];
                let rows: [_; 8] = std::array::from_fn(|i| (lanes[i % 4], &words[i][..]));
                assert!(v2_receipts.append(ReceiptKey { tick, ..first }, tick < 4, &rows));
                work += 8;
            }
            let cancelled = v2_receipts.cancel_speculative();
            acc = mix_u64(acc, u64::from(cancelled));

            // (d) Journal commit into the preallocated pack, slot copy, prepared Continue file, and a Continue
            //     that checks the file's digest and the state root in place of the full decode
            v2_store.clone_from(&store_init);
            let mut power = Power { events_left: None };
            let commit_work = v2_store.commit(&save_payload, false, &mut power);
            let settle_work = v2_store.settle(&mut power);
            let prepare_work = v2_store.prepare_continue(&prepared_tables, &prepared_tables, &mut power);
            for w in [commit_work, settle_work, prepare_work] {
                work += w.unwrap_or(0);
            }
            v2_sav_ok = v2_store.generation == 3
                && v2_store.wal.durable.chunks_exact(256).any(|b| {
                    WalCommit256::from_bytes(b.try_into().expect("a chunk of 256"))
                        .is_some_and(|r| r.state == WAL_PREPARED_CONTINUE && r.tx_id == 3 && open_continue(&r, &v2_store.prepared.durable, &O13_PROFILE).is_some())
                });
            work += (v2_store.prepared.durable.len() - 32 + prepared_tables.len()) as u64;

            // (e) SREPLAY v5.1 stream with a BLAKE3 checkpoint a second, written and then read back
            encode_sreplay_v51(&replay_actions, &mut v2_stream);
            let chain_work = sreplay_chain(&replay_actions, &mut v2_chain);
            v2_replay = decode_sreplay_v51_strict(&v2_stream, &v2_chain, O13_SREPLAY_TICKS as u32, &mut v2_actions);
            acc = mix_u64(acc, v2_chain.last().map_or(0, digest_lo_u64));
            work += 2 * chain_work + 2 * v2_stream.len() as u64;

            v2_work = work;
            acc
        },
    );

    // Mandatory semantic & security negative controls:
    // 1) clear_rollback_only() leaves the 17 save pages.
    let dirty_split_ok = v2_dirty.count_save_dirty() == 17 && v2_dirty.exact_mark_count == 0;
    // 2) 8-tick receipt ring preserved confirmed [0..4) while cancelling speculative [4..8).
    let receipt_ok = v2_receipts.conf_head == 0 && v2_receipts.conf_tail == 4 && v2_receipts.spec_tail == 4
        && v2_receipts.publish([1; 4]) == std::array::from_fn(|i| Some(v2_receipts.key(i as u64)))
        && base_receipts.iter().enumerate().all(|(i, &(t, word))| {
            v2_receipts.row(v2_receipts.key(u64::from(t)), 0, i % 8).is_some_and(|(lane, a, b)| {
                lane as usize == i % 4 && a == word && b.is_empty()
            })
        })
        && v2_receipts.publish([1; 4]) == [None; 4];
    // 3) Anti-zip-bomb: payload claiming 2 * 128 = 256 B into max_out_len = 128 rejected!
    let bomb = [0xFFu8, 0xAA, 0xFF, 0xAA];
    let mut bomb_out = [0u8; 256];
    let zip_bomb_rejected = decode_bounded_rle(&bomb, &mut bomb_out, 128).is_err();
    // 4) A power cut at every sector write and flush of a save, with a preallocated and with a new pack file.
    let crash_images = [false, true].map(crash_every_point);
    let crash_ok = crash_images.iter().all(Result::is_ok);
    let crash_count = crash_images.iter().flatten().flatten().collect::<std::collections::BTreeSet<_>>().len();
    // 5) SREPLAY v5.1 gives the actions back and fails closed on trailing bytes, truncation and a changed action.
    let ticks = O13_SREPLAY_TICKS as u32;
    let mut scratch = Vec::new();
    let mut refused = |stream: &[u8], ticks: u32| decode_sreplay_v51_strict(stream, &v2_chain, ticks, &mut scratch).is_err();
    let mut flipped = v2_stream.clone();
    flipped[1] ^= 4;
    let sreplay_ok = v2_replay.is_ok()
        && v2_actions == replay_actions
        && refused(&[&v2_stream[..], &[0; 4]].concat(), ticks)
        && refused(&v2_stream, ticks + 1)
        && refused(&flipped, ticks);
    // 6) The manifest compare finds the 12 changed leaves, and the guest ends with the host's world.
    let mut wanted = [0u32; O13_TOTAL_SUBCHUNKS / 32];
    for i in dirty_indices { wanted[i / 32] |= 1 << (i % 32); }
    let rejoin_parity = rebuilt_ok && refreshed == dirty_indices.len() && v2_missing == wanted
        && v2_pacer.cursor[..O13_PEERS] == [dirty_indices.len() as u64; O13_PEERS]
        && v2_rejoin_digest == base_rejoin_digest;
    // 7) The prepared table equals a full decode, and one wrong entry is noticed.
    let mut disk = v2_store.after_cut(0);
    let prepared_equals_decode = disk.prepared_continue(1, &O13_PROFILE) == Some(&table_bytes(&base_ht)[..]);
    disk.prepared[CONTINUE_HEAD_BYTES + 4 * 4_095] ^= 1;
    let sav_ok = v2_sav_ok && prepared_equals_decode && disk.prepared_continue(1, &O13_PROFILE).is_none();

    let invariant_ok = dirty_split_ok
        && receipt_ok
        && zip_bomb_rejected
        && crash_ok
        && sreplay_ok
        && base_rows_ok
        && rejoin_parity
        && sav_ok;

    // RAM that outlives a call. The files of the crash model stand for the disk and are on neither side.
    let chain_bytes = |c: &Vec<[u8; 32]>| c.capacity() * 32;
    let baseline_bytes = (base_stage.capacity()
        + base_bitmap.capacity() * 8
        + base_ht.capacity() * 4
        + base_receipts.capacity() * size_of::<(u32, [u8; 4])>()
        + base_stream.capacity()
        + chain_bytes(&base_chain)
        + chain_bytes(&base_check)
        + base_rows.capacity() * 2) as u64;
    let v2_bytes = (size_of_val(&v2_pacer)
        + host_page.index_bytes()
        + chain_bytes(&guest_manifest)
        + size_of_val(&v2_missing)
        + v2_rle_buf.capacity()
        + v2_dec_buf.capacity()
        + v2_old_leaf.capacity()
        + size_of_val(&v2_dirty)
        + size_of_val(&v2_receipts)
        + v2_receipts.streams.iter().map(|s| s.len()).sum::<usize>()
        + prepared_sav_table.capacity() * 4
        + v2_stream.capacity()
        + v2_actions.capacity() * 2
        + chain_bytes(&v2_chain)) as u64;

    // The bytes of every file and of the receipts, so that a changed layout changes the digest
    let mut receipts = Vec::new();
    for h in v2_receipts.table.headers {
        receipts.extend_from_slice(&h.lane_len.to_le_bytes());
        receipts.extend_from_slice(&h.offset.to_le_bytes());
    }
    for s in v2_receipts.table.spans {
        receipts.extend_from_slice(&s.tick.to_le_bytes());
        for field in [s.hdr_start, s.hdr_count, s.readers, s.reserved] {
            receipts.extend_from_slice(&field.to_le_bytes());
        }
    }
    for stream in &v2_receipts.streams { receipts.extend_from_slice(stream); }
    let written = blake3_256(
        &[
            &v2_store.wal.durable[..],
            &v2_store.pack.durable,
            &v2_store.slots[(v2_store.generation & 1) as usize].durable,
            &v2_store.prepared.durable,
            &v2_stream,
            &receipts,
        ]
        .concat(),
    );
    let digest = mix_u64(
        mix_u64(mix_u64(v2_rejoin_digest, base_rejoin_digest), digest_lo_u64(&written)),
        black_box_u64(base_ret) ^ black_box_u64(v2_ret),
    );

    KernelReport {
        id: "O13",
        name: "coop_rejoin_wal_sreplay_v2",
        subsystem: "D40/D25/NW2",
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
            "warm rejoin refreshes {refreshed} leaves (cold 512, 256 B simulated per 4 KiB), sends {} against Day-1 bytes, DirtyV3 split-clear, 8-tick DA ReceiptV2 (480 headers + 8 marks = 2 KiB, 126 KiB streams), save 2 flushes (3 with a new pack, M6's one slot 2) and off the save path 1 for the slot, 2 for the Continue file, {crash_count} distinct power-cut images, SREPLAY v5.1 {}B -> {}B with 1 s BLAKE3 checkpoints",
            v2_pacer.cursor[0],
            base_stream.len(),
            v2_stream.len()
        ),
    }
}

// ============================================================================
// O14: liveops_fastcdc_ab_scaling_v2 (D40 NW5 / NW1)
// ============================================================================

const FASTCDC_MIN: usize = 2048;
const FASTCDC_NORMAL: usize = 6_736; // D40:577 NC-2 normalized boundary
const FASTCDC_MAX: usize = 32_768;
const FASTCDC_MASK_S: u64 = 0xFFFE_0000_0000_0000; // top 15 bits zero (NC-2 strong mask)
const FASTCDC_MASK_L: u64 = 0xFFE0_0000_0000_0000; // top 11 bits zero (NC-2 weak mask)
const O14_PACK_LEN: usize = 262_144; // 256 KiB .spack binary
const O14_MAX_WLOG: u8 = 21; // <= 2 MiB delta window cap
const M6_BLOCK_ROW_BYTES: usize = 48; // one block in an M6 pack table: offset, length, codec, BLAKE3
/// `SAP-MOD06` forbidden masks of D40. The store mask also has bit 61 (`has_sim_kernel`).
const UGC_FORBIDDEN_DESKTOP_MASK: u64 = 0xC008_0500_0007_0000;
const UGC_FORBIDDEN_STORE_MASK: u64 = 0xE008_0500_0007_0000;
/// `has_wasm`, `has_rule_ir` and `has_sim_kernel`: the four kinds hold data only, so no kind may set them.
const UGC_CODE_FLAGS: u64 = 1 << 57 | 1 << 60 | 1 << 61;

/// D40:577 canonical FastCDC Gear LUT: `BLAKE3("Sapphire/Gear/1" || b)` LE8.
fn build_gear_lut() -> [u64; 256] {
    let mut lut = [0u64; 256];
    let mut msg = [0u8; 16];
    msg[..15].copy_from_slice(b"Sapphire/Gear/1");
    for b in 0..256usize {
        msg[15] = b as u8;
        let d = blake3_256(&msg);
        lut[b] = digest_lo_u64(&d);
    }
    lut
}

/// Unskipped scalar FastCDC-8K NC-2 (processes every byte from start..end). The D40:577 rule for a chunk of
/// length `l`: never a cut before 2,048; the top 15 bits zero while `l < 6,736`, then the top 11; at 32,768
/// or the end of the data always.
pub fn fastcdc_cut_scalar(data: &[u8], start: usize, gear: &[u64; 256]) -> (usize, u64) {
    let rem = data.len() - start;
    if rem <= FASTCDC_MIN {
        return (data.len(), rem as u64);
    }
    let max_end = (start + FASTCDC_MAX).min(data.len());
    let avg_end = (start + FASTCDC_NORMAL - 1).min(max_end); // the last strong test is at length 6,735
    let min_end = start + FASTCDC_MIN;

    let mut fp = 0u64;
    let mut i = start;
    while i < min_end {
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        i += 1;
    }
    if (fp & FASTCDC_MASK_S) == 0 {
        return (min_end, FASTCDC_MIN as u64);
    }
    while i < avg_end {
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        i += 1;
        if (fp & FASTCDC_MASK_S) == 0 {
            return (i, (i - start) as u64);
        }
    }
    while i < max_end {
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        i += 1;
        if (fp & FASTCDC_MASK_L) == 0 {
            return (i, (i - start) as u64);
        }
    }
    (max_end, (max_end - start) as u64)
}

/// 4-way jump-skipped FastCDC-8K NC-2: jumps to `start + MIN - 64` (1,984 B skipped) and warms up over 64
/// bytes, which gives the scalar `fp` at `start + MIN`, then scans 4-way unrolled.
pub fn fastcdc_cut_v2(data: &[u8], start: usize, gear: &[u64; 256]) -> (usize, u64) {
    let rem = data.len() - start;
    if rem <= FASTCDC_MIN {
        return (data.len(), 1);
    }
    let max_end = (start + FASTCDC_MAX).min(data.len());
    let avg_end = (start + FASTCDC_NORMAL - 1).min(max_end); // the last strong test is at length 6,735
    let min_end = start + FASTCDC_MIN;

    // Jump-skip 1,984 bytes! 64 left-shifts completely flush all prior bits from u64 fp.
    let mut fp = 0u64;
    let warm_start = min_end - 64;
    let mut i = warm_start;
    while i < min_end {
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i + 1])]);
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i + 2])]);
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i + 3])]);
        i += 4;
    }
    let mut scanned = 64u64;
    if (fp & FASTCDC_MASK_S) == 0 {
        return (min_end, scanned);
    }

    // 4-way unrolled strong-mask phase
    while i + 4 <= avg_end {
        let f0 = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        if (f0 & FASTCDC_MASK_S) == 0 {
            return (i + 1, scanned + 1);
        }
        let f1 = (f0 << 1).wrapping_add(gear[usize::from(data[i + 1])]);
        if (f1 & FASTCDC_MASK_S) == 0 {
            return (i + 2, scanned + 2);
        }
        let f2 = (f1 << 1).wrapping_add(gear[usize::from(data[i + 2])]);
        if (f2 & FASTCDC_MASK_S) == 0 {
            return (i + 3, scanned + 3);
        }
        let f3 = (f2 << 1).wrapping_add(gear[usize::from(data[i + 3])]);
        if (f3 & FASTCDC_MASK_S) == 0 {
            return (i + 4, scanned + 4);
        }
        fp = f3;
        i += 4;
        scanned += 4;
    }
    while i < avg_end {
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        i += 1;
        scanned += 1;
        if (fp & FASTCDC_MASK_S) == 0 {
            return (i, scanned);
        }
    }

    // 4-way unrolled weak-mask phase
    while i + 4 <= max_end {
        let f0 = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        if (f0 & FASTCDC_MASK_L) == 0 {
            return (i + 1, scanned + 1);
        }
        let f1 = (f0 << 1).wrapping_add(gear[usize::from(data[i + 1])]);
        if (f1 & FASTCDC_MASK_L) == 0 {
            return (i + 2, scanned + 2);
        }
        let f2 = (f1 << 1).wrapping_add(gear[usize::from(data[i + 2])]);
        if (f2 & FASTCDC_MASK_L) == 0 {
            return (i + 3, scanned + 3);
        }
        let f3 = (f2 << 1).wrapping_add(gear[usize::from(data[i + 3])]);
        if (f3 & FASTCDC_MASK_L) == 0 {
            return (i + 4, scanned + 4);
        }
        fp = f3;
        i += 4;
        scanned += 4;
    }
    while i < max_end {
        fp = (fp << 1).wrapping_add(gear[usize::from(data[i])]);
        i += 1;
        scanned += 1;
        if (fp & FASTCDC_MASK_L) == 0 {
            return (i, scanned);
        }
    }
    (max_end, scanned)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PatchOp {
    is_copy: bool,
    base_off: u32,
    len: u32,
    lit_off: u32,
}

/// Validates bounded delta windowLog <= 21 (<= 2 MiB) before decoding.
pub fn validate_delta_wlog(wlog: u8) -> Result<usize, &'static str> {
    if wlog > O14_MAX_WLOG {
        return Err("delta windowLog exceeds 21 (2 MiB cap)");
    }
    Ok(1usize << wlog)
}

/// Root of a list of 64 KiB chunks: BLAKE3-256("SAPCHNK1" || BLAKE3-256 of each chunk || length u64 LE).
/// It is not a tree, so one chunk is checked against its digest in the list and the list against the root.
pub fn chunk_list_root(data: &[u8]) -> [u8; 32] {
    let mut h = Blake3Hasher::new();
    h.update(b"SAPCHNK1");
    for chunk in data.chunks(65_536) {
        h.update(&blake3_256(chunk));
    }
    h.update(&(data.len() as u64).to_le_bytes());
    h.finalize()
}

const TRIAL_TAG: &[u8; 8] = b"SAPTRIAL";
const TRIAL_HAS_PENDING_KEY: u8 = 1;
const TRIAL_QUARANTINED: u8 = 2;
const TRIAL_MAX_STARTS: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialError {
    Downgrade,
    WrongSigner,
    /// The successor key is all zero, which no signer has.
    ZeroSuccessorKey,
    NoTrial,
    /// The trial used its starts without a confirm. The last playable release starts instead.
    Quarantined,
    NeverStarted,
}

impl AbTrialRecord256 {
    pub fn new(root_key: [u8; 32], incarnation: u64, build: u64, version: u64, playable_digest: [u8; 32]) -> Self {
        Self {
            trusted_root_key: root_key,
            pending_key: [0; 32],
            candidate_digest: [0; 32],
            last_playable_digest: playable_digest,
            incarnation,
            build,
            floor_version: version,
            active_version: version,
            trial_version: 0,
            trial_starts: 0,
            active_slot: 0,
            flags: 0,
            record_version: 1,
            _zero: [0; 52],
            seal: [0; 32],
        }
    }

    /// Stages a release as a trial. The caller has checked its signature: `verified_signer` is the key that
    /// signed it. A successor key waits in `pending_key` until `confirm`.
    pub fn install(
        &mut self,
        version: u64,
        verified_signer: &[u8; 32],
        candidate_digest: [u8; 32],
        successor_key: Option<[u8; 32]>,
    ) -> Result<(), TrialError> {
        if version <= self.floor_version {
            return Err(TrialError::Downgrade);
        }
        if *verified_signer != self.trusted_root_key {
            return Err(TrialError::WrongSigner);
        }
        if successor_key == Some([0; 32]) {
            return Err(TrialError::ZeroSuccessorKey);
        }
        self.floor_version = version;
        self.trial_version = version;
        self.trial_starts = 0;
        self.candidate_digest = candidate_digest;
        self.pending_key = successor_key.unwrap_or_default();
        self.flags = if successor_key.is_some() { TRIAL_HAS_PENDING_KEY } else { 0 };
        Ok(())
    }

    /// Charges a start of the trial. The record must be durable before the launch, so a launch that is killed
    /// counts. The third start is refused and drops the trial; the version floor and the root key stay.
    pub fn begin_trial_start(&mut self) -> Result<u8, TrialError> {
        if self.trial_version == 0 {
            return Err(TrialError::NoTrial);
        }
        if self.trial_starts == TRIAL_MAX_STARTS {
            self.flags = TRIAL_QUARANTINED;
            self.pending_key = [0; 32];
            self.candidate_digest = [0; 32];
            (self.trial_version, self.trial_starts) = (0, 0);
            return Err(TrialError::Quarantined);
        }
        self.trial_starts += 1;
        Ok(self.trial_starts)
    }

    /// The trial ran well: it becomes the active release, and only now its successor key the root key.
    pub fn confirm(&mut self) -> Result<(), TrialError> {
        if self.trial_version == 0 {
            return Err(TrialError::NoTrial);
        }
        if self.trial_starts == 0 {
            return Err(TrialError::NeverStarted);
        }
        self.active_version = self.trial_version;
        self.last_playable_digest = self.candidate_digest;
        self.active_slot ^= 1;
        if self.flags & TRIAL_HAS_PENDING_KEY != 0 {
            self.trusted_root_key = self.pending_key;
        }
        self.pending_key = [0; 32];
        self.candidate_digest = [0; 32];
        (self.trial_version, self.trial_starts, self.flags) = (0, 0, 0);
        Ok(())
    }

    /// The record as it goes to disk, sealed.
    pub fn to_bytes(&self) -> [u8; 256] {
        let mut b = [0u8; 256];
        let digests = [&self.trusted_root_key, &self.pending_key, &self.candidate_digest, &self.last_playable_digest];
        for (d, out) in digests.iter().zip(b.chunks_exact_mut(32)) {
            out.copy_from_slice(*d);
        }
        let numbers = [self.incarnation, self.build, self.floor_version, self.active_version, self.trial_version];
        for (v, out) in numbers.iter().zip(b[128..].chunks_exact_mut(8)) {
            out.copy_from_slice(&v.to_le_bytes());
        }
        b[168..172].copy_from_slice(&[self.trial_starts, self.active_slot, self.flags, self.record_version]);
        let seal = record_seal(TRIAL_TAG, &b);
        b[224..].copy_from_slice(&seal);
        b
    }

    /// `None` unless the seal, version, ranges and zero bytes are right and the pending key is there exactly
    /// when its flag says so.
    pub fn from_bytes(b: &[u8; 256]) -> Option<Self> {
        let r = Self {
            trusted_root_key: digest_at(b, 0),
            pending_key: digest_at(b, 32),
            candidate_digest: digest_at(b, 64),
            last_playable_digest: digest_at(b, 96),
            incarnation: u64_at(b, 128),
            build: u64_at(b, 136),
            floor_version: u64_at(b, 144),
            active_version: u64_at(b, 152),
            trial_version: u64_at(b, 160),
            trial_starts: b[168],
            active_slot: b[169],
            flags: b[170],
            record_version: b[171],
            _zero: [0; 52],
            seal: digest_at(b, 224),
        };
        let in_range = r.record_version == 1 && r.trial_starts <= TRIAL_MAX_STARTS && r.active_slot < 2 && r.flags < 4;
        let key_ok = (r.flags & TRIAL_HAS_PENDING_KEY != 0) == (r.pending_key != [0; 32]);
        (in_range && key_ok && r.to_bytes() == *b).then_some(r)
    }
}

/// Android 15+ page-floor zero-copy mmap: the page below `apk_off` and whole pages to the end of the data.
/// `None` for a page size that is no power of two, or a mapping whose length or end does not fit in 64 bits.
pub fn android_page_floor_mmap(apk_off: u64, spack_len: u64, page_size: u64) -> Option<AndroidMmapSlice24> {
    if !page_size.is_power_of_two() {
        return None;
    }
    let mask = page_size - 1;
    let delta = apk_off & mask;
    let map_len = spack_len.checked_add(delta)?.checked_add(mask)? & !mask;
    let map_off = apk_off - delta;
    map_off.checked_add(map_len)?; // it ends at or after the data
    Some(AndroidMmapSlice24 { map_off, map_len, delta })
}

/// Deterministic O(N) `96 -> 64` T1->T2 Steam Deck drop-in epoch-cut demotion using
/// `select_nth_unstable(63)` over exact integer `(dist_sq_q16, stable_actor_id)` keys. The kept ids are
/// sorted, because the order inside the partition is not specified. The digest does not depend on it.
pub fn demote_t1_96_to_64(
    actor_dist_sq: &[(u32, u32); 96], // (dist_sq_q16, stable_actor_id)
    out_kept_t1: &mut [u32; 64],
) -> u64 {
    let mut buf = *actor_dist_sq;
    let _ = buf.select_nth_unstable(63);
    let mut xor_acc = 0u64;
    let mut sum_acc = 0u64;
    for (&(dsq, id), kept) in buf.iter().zip(out_kept_t1.iter_mut()) {
        *kept = id;
        let term = mix_u64(u64::from(id), det_isqrt_u64(u64::from(dsq)));
        xor_acc ^= term;
        sum_acc = sum_acc.wrapping_add(term);
    }
    out_kept_t1.sort_unstable();
    mix_u64(xor_acc, sum_acc)
}

/// Eight ticks of a small sim under a tier: the kept T1 actors move at full rate, the others every fourth
/// tick. It gets the whole governor state, so a presentation value that it read would show in the digest.
/// `extra` is what else a tick reads from the governor; the real sim reads nothing.
fn g8_sim_digest(actors: &[(u32, u32); 96], gov: &TierGovState32, extra: fn(&TierGovState32) -> u32) -> u64 {
    let mut kept = [0u32; 64];
    let mut h = demote_t1_96_to_64(actors, &mut kept);
    let mut pos = actors.map(|(dsq, _)| dsq);
    for tick in 0..8u32 {
        for (i, &(_, id)) in actors.iter().enumerate() {
            let full_rate = usize::from(gov.t1_limit) > kept.len() || kept.binary_search(&id).is_ok();
            if full_rate || (tick + gov.epoch_cut_id) % 4 == 0 {
                pos[i] = pos[i].wrapping_mul(5).wrapping_add(id).wrapping_add(extra(gov));
            }
        }
        h = pos.iter().fold(h, |h, &p| mix_u64(h, u64::from(p)));
    }
    h
}

const UGC_MAX_ENCODED_BYTES: u32 = 261_760;
const UGC_MAX_DECODED_BYTES: u32 = 262_144;
/// The four exchange kinds, numbered 1 to 4 as in D40 section 4: pawn, blueprint, world recipe, authored book.
const UGC_KINDS: std::ops::RangeInclusive<u16> = 1..=4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UgcChannel {
    /// Desktop and engineering builds.
    Desktop,
    /// Apple App Store and Google Play builds.
    Store,
}

/// Header rules of `.sapphireugc v2`. The code flags are refused on every channel. Signature, content hash
/// and the domain bits that each kind allows are checked after it, by the sanitizer (NW3).
pub fn validate_ugc_header(hdr: &UgcHeader256, channel: UgcChannel) -> bool {
    let channel_mask = match channel {
        UgcChannel::Desktop => UGC_FORBIDDEN_DESKTOP_MASK,
        UgcChannel::Store => UGC_FORBIDDEN_STORE_MASK,
    };
    (hdr.capability_mask & (channel_mask | UGC_CODE_FLAGS)) == 0
        && hdr.ugc_version == 2
        && UGC_KINDS.contains(&hdr.ugc_kind)
        && hdr.reserved_pad == [0; 2]
        && hdr.reserved_zero == [0; 64]
        && hdr.encoded_len <= UGC_MAX_ENCODED_BYTES
        && hdr.decoded_len <= UGC_MAX_DECODED_BYTES
        && u64::from(hdr.decoded_len) <= 16 * u64::from(hdr.encoded_len)
}

// Local fixture bounds: an installed segment and a replacement of up to two
// segments. Every nonterminal cut advances at least FASTCDC_MIN bytes.
const O14_SEGMENT: usize = 65_536;
const O14_MAX_CUTS: usize = (2 * O14_SEGMENT).div_ceil(FASTCDC_MIN);
const _: () = assert!(size_of::<PatchOp>() == 16);

mod installed_segment {
    use super::{blake3_256, fastcdc_cut_v2, FASTCDC_MIN, O14_SEGMENT};

    // A release builder can reuse an installed digest only when the bytes
    // that produced it stay pinned and the complete new byte string matches.
    #[derive(Clone, Copy)]
    pub(super) struct Installed<'a> {
        bytes: &'a [u8],
        digest: [u8; 32],
    }

    impl<'a> Installed<'a> {
        pub(super) fn new(bytes: &'a [u8]) -> Self {
            Self { bytes, digest: blake3_256(bytes) }
        }

        pub(super) fn digest(&self) -> [u8; 32] { self.digest }
        pub(super) fn bytes(&self) -> &'a [u8] { self.bytes }

        pub(super) fn list(&self, target: &[u8], work: &mut u64) -> [u8; 32] {
            if target.len() == self.bytes.len() {
                *work += target.len() as u64;
                if target == self.bytes { return self.digest; }
            }
            *work += target.len() as u64;
            blake3_256(target)
        }
    }

    struct Cut16 {
        prefix: [u8; 8],
        start: u32,
        end: u32,
    }

    const _: () = assert!(std::mem::size_of::<Cut16>() == 16);

    pub(super) struct Cuts<'a> {
        bytes: &'a [u8],
        gear: &'a [u64; 256],
        rows: Vec<Cut16>,
    }

    impl<'a> Cuts<'a> {
        pub(super) fn new(bytes: &'a [u8], gear: &'a [u64; 256]) -> Option<Self> {
            if bytes.len() > O14_SEGMENT { return None; }
            let mut rows = Vec::with_capacity(O14_SEGMENT.div_ceil(FASTCDC_MIN));
            let mut start = 0;
            while start < bytes.len() {
                let (end, _) = fastcdc_cut_v2(bytes, start, gear);
                let mut prefix = [0; 8];
                let n = 8.min(end - start);
                prefix[..n].copy_from_slice(&bytes[start..start + n]);
                rows.push(Cut16 { prefix, start: start as u32, end: end as u32 });
                start = end;
            }
            Some(Self { bytes, gear, rows })
        }

        pub(super) fn base(&self) -> &'a [u8] { self.bytes }
        pub(super) fn row_bytes(&self) -> usize {
            self.rows.capacity() * std::mem::size_of::<Cut16>()
        }

        // Gear restarts at every cut. A complete byte match to a previously
        // cut chunk proves *all* tests up to its end. EOF alone is not a cut
        // in a longer target. Try one candidate, then fall back to Gear and
        // first exact match in ascending offset order, including short tails.
        pub(super) fn next(&self, tail: &[u8], work: &mut u64) -> (usize, Option<usize>) {
            let prefix = &tail[..8.min(tail.len())];
            *work += prefix.len() as u64;
            let mut rejected = None;
            for r in &self.rows {
                *work += 1;
                let (start, end) = (r.start as usize, r.end as usize);
                let n = end - start;
                if n > tail.len() || end == self.bytes.len() && n != tail.len()
                    || prefix != &r.prefix[..prefix.len()]
                { continue; }
                *work += n as u64;
                if tail[..n] == self.bytes[start..end] { return (n, Some(start)); }
                rejected = Some(start);
                break;
            }
            let (n, scanned) = fastcdc_cut_v2(tail, 0, self.gear);
            *work += scanned;
            for r in &self.rows {
                *work += 1;
                let (start, end) = (r.start as usize, r.end as usize);
                if rejected == Some(start) || n != end - start || prefix != &r.prefix[..prefix.len()] {
                    continue;
                }
                // Several chunks may share a common header. Reject unlike
                // tails cheaply before another full equality comparison.
                let sample = n.min(8);
                *work += sample as u64;
                if self.bytes[end - sample..end] != tail[n - sample..n] { continue; }
                *work += n as u64;
                if tail[..n] == self.bytes[start..end] { return (n, Some(start)); }
            }
            (n, None)
        }
    }
}

use installed_segment::{Cuts, Installed};

// Find the exact matching prefix or suffix, comparing 64 B at a time.
// Charge a full comparison even for the first unequal block.
fn common_edge<const BACK: bool>(a: &[u8], b: &[u8], work: &mut u64) -> usize {
    let n = a.len().min(b.len());
    let mut i = 0;
    while n - i >= 64 {
        let at = if BACK { a.len() - i - 64 } else { i };
        let bt = if BACK { b.len() - i - 64 } else { i };
        *work += 64;
        if a[at..at + 64] != b[bt..bt + 64] { break; }
        i += 64;
    }
    while i < n {
        let byte = |s: &[u8]| s[if BACK { s.len() - 1 - i } else { i }];
        *work += 1;
        if byte(a) != byte(b) { break; }
        i += 1;
    }
    i
}

// One borrowed scatter list at the sender. On the wire, the literal slices
// are consecutive, in order, with the same offsets as in a flat literal blob.
struct PatchPlan<'a> {
    ends: Vec<u32>,
    ops: Vec<PatchOp>,
    literals: Vec<&'a [u8]>,
    lit_bytes: usize,
}

impl<'a> PatchPlan<'a> {
    fn new() -> Self {
        // At most C copy cuts and L nonempty literal runs. Factoring adds
        // at most 2L operations. L <= C+1, so C+3L <= 2(C+L)+1.
        Self {
            ends: Vec::with_capacity(O14_MAX_CUTS),
            ops: Vec::with_capacity(2 * O14_MAX_CUTS + 1),
            literals: Vec::with_capacity(O14_MAX_CUTS),
            lit_bytes: 0,
        }
    }

    fn copy<const MERGE: bool>(&mut self, at: usize, len: usize) {
        if len == 0 { return; }
        if MERGE {
            if let Some(p) = self.ops.last_mut() {
                if p.is_copy && p.base_off + p.len == at as u32 {
                    p.len += len as u32;
                    return;
                }
            }
        }
        self.ops.push(PatchOp { is_copy: true, base_off: at as u32, len: len as u32, lit_off: 0 });
    }

    fn literal(&mut self, bytes: &'a [u8]) {
        if bytes.is_empty() { return; }
        self.ops.push(PatchOp {
            is_copy: false, base_off: 0, len: bytes.len() as u32, lit_off: self.lit_bytes as u32,
        });
        self.literals.push(bytes);
        self.lit_bytes += bytes.len();
    }

    // Compare only the unmatched ranges between consecutive copy anchors.
    // Reordered anchors may cross. In that case leave the gap literal.
    fn gap(&mut self, base: &[u8], left: usize, right: usize, new: &'a [u8], work: &mut u64) {
        if new.is_empty() { return; }
        let Some(old) = base.get(left..right) else { self.literal(new); return };
        let mut front = common_edge::<false>(old, new, work);
        if front < size_of::<PatchOp>() { front = 0; }
        let mut back = common_edge::<true>(&old[front..], &new[front..], work);
        if back < size_of::<PatchOp>() { back = 0; }
        self.copy::<true>(left, front);
        self.literal(&new[front..new.len() - back]);
        self.copy::<true>(right - back, back);
    }

    // FACTOR=false preserves the original operation sequence, one per cut.
    // FACTOR=true changes only the selection of existing COPY and literal ops.
    fn build<const FACTOR: bool>(&mut self, index: &Cuts<'_>, target: &'a [u8]) -> Option<u64> {
        if target.len() > 2 * O14_SEGMENT { return None; }
        self.ends.clear();
        self.ops.clear();
        self.literals.clear();
        self.lit_bytes = 0;
        let (mut p, mut left, mut pending, mut work) = (0, 0, 0, 0);
        while p < target.len() {
            let (n, hit) = index.next(&target[p..], &mut work);
            if let Some(at) = hit {
                if FACTOR { self.gap(index.base(), left, at, &target[pending..p], &mut work); }
                self.copy::<FACTOR>(at, n);
                left = at + n;
                pending = p + n;
            } else if !FACTOR {
                self.literal(&target[p..p+n]);
            }
            p += n;
            self.ends.push(p as u32);
        }
        if FACTOR {
            self.gap(index.base(), left, index.base().len(), &target[pending..], &mut work);
            // A very short terminal hit can cost more than the saved bytes.
            // Keep the scalar cut trace even when sending one raw replacement.
            if self.wire_bytes() > target.len() + size_of::<PatchOp>() {
                self.ops.clear();
                self.literals.clear();
                self.lit_bytes = 0;
                self.literal(target);
            }
        }
        Some(work + self.ops.len() as u64)
    }

    fn wire_bytes(&self) -> usize {
        self.ops.len() * size_of::<PatchOp>() + self.lit_bytes
    }

    fn scratch_bytes(&self) -> usize {
        self.ops.capacity() * size_of::<PatchOp>() + self.ends.capacity() * 4
            + self.literals.capacity() * size_of::<&[u8]>()
    }
}

// The receiver gets only installed bytes and the operation and literal
// streams. Preflight every extent before writing the private staging area.
// A failed final digest check must discard that stage without publishing it.
fn install_segment<'a>(
    base: &[u8], ops: &[PatchOp], literals: &[&[u8]], listed: &[u8; 32], stage: &'a mut [u8],
) -> Option<&'a [u8]> {
    if base.len() > O14_SEGMENT || stage.len() > 2 * O14_SEGMENT
        || ops.len() > 2 * O14_MAX_CUTS + 1 || literals.len() > O14_MAX_CUTS
    { return None; }
    let (mut at, mut lit, mut used) = (0, 0, 0);
    for p in ops {
        let n = p.len as usize;
        if n == 0 || n > stage.len() - at { return None; }
        if p.is_copy {
            if p.lit_off != 0 || base.get(p.base_off as usize..)?.len() < n { return None; }
        } else {
            if p.base_off != 0 || p.lit_off as usize != used || literals.get(lit)?.len() != n { return None; }
            used += n;
            lit += 1;
        }
        at += n;
    }
    if at != stage.len() || lit != literals.len() { return None; }
    let mut pieces = literals.iter();
    let mut at = 0;
    for p in ops {
        let n = p.len as usize;
        let source = if p.is_copy { &base[p.base_off as usize..][..n] } else { *pieces.next()? };
        stage[at..at+n].copy_from_slice(source);
        at += n;
    }
    (blake3_256(stage) == *listed).then_some(stage)
}

fn run_o14() -> KernelReport {
    let gear = build_gear_lut();
    let mut rng = SplitMix64::new(0x5A99_0014_0001_u64);

    // 1) Installed 256 KiB .spack of four 64 KiB assets, and a release that inserts 128 B in the second one
    const SEG_SIZE: usize = O14_SEGMENT;
    const CHANGED: usize = 1;
    let mut base_pack = vec![0u8; O14_PACK_LEN];
    for b in &mut base_pack {
        *b = (rng.next_u32() & 0xFF) as u8;
    }
    let base_segs: [&[u8]; 4] = std::array::from_fn(|i| &base_pack[i * SEG_SIZE..(i + 1) * SEG_SIZE]);
    let base_seg1 = base_segs[CHANGED];
    let insertion: Vec<u8> = (0..128u8).map(|k| 0xA5_u8.wrapping_add(k)).collect();
    let target_seg1 = [&base_seg1[..30_000], &insertion, &base_seg1[30_000..]].concat();
    let mut parts = base_segs;
    parts[CHANGED] = &target_seg1;
    let target_pack = parts.concat();
    // The release builder reads independent bytes, even for unchanged assets.
    let mut rest = &target_pack[..];
    let target_segs = parts.map(|part| {
        let (segment, tail) = rest.split_at(part.len());
        rest = tail;
        segment
    });
    // The installed release's tables: the digest of each asset, which is its one block
    let installed = base_segs.map(Installed::new);

    // 2) The ordered, installed FastCDC cut index is local to this segment.
    let index = Cuts::new(base_seg1, &gear).expect("one installed segment");

    // 3) Cross-tier 96 actors distance table
    let mut actors96 = [(0u32, 0u32); 96];
    for (i, slot) in actors96.iter_mut().enumerate() {
        let dx = (rng.next_u32() % 200) as u32;
        let dz = (rng.next_u32() % 200) as u32;
        *slot = (dx * dx + dz * dz, 1000 + i as u32);
    }

    let mut base_seg1_out = vec![0u8; target_seg1.len()];
    let mut base_kept = [0u32; 64];
    let mut v2_seg1_out = vec![0u8; target_seg1.len()];
    let mut patch = PatchPlan::new();
    let mut kept_t1 = [0u32; 64];

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_wire_bytes = 0u64;
    let mut v2_wire_bytes = 0u64;
    let (mut base_seg_ok, mut v2_seg_ok) = (false, false);

    // Both arms make the release and install it. Work: a byte hashed, scanned, compared or copied, a table
    // row compared and an actor visited are 1 each. The tables of the installed release (block digests; for v2
    // also its chunk index) exist before, and neither arm is charged for making them.
    // Strengthen both arms with the same installed-digest reuse on equal whole assets.
    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        1,
        3,
        || {
            let mut work = 0u64;
            let mut acc = 0u64;
            // M6 (sapphire_patch): a release lists the BLAKE3 of every 64 KiB block; the patcher fetches each
            // block whose hash no installed pack holds, checks it, and builds the asset from both.
            let mut wire = 0usize;
            let mut at = 0usize;
            base_seg_ok = true;
            for (seg, bytes) in target_segs.iter().enumerate() {
                for block in bytes.chunks(SEG_SIZE) {
                    let listed = if block.len() == bytes.len() {
                        installed[seg].list(block, &mut work)
                    } else {
                        work += block.len() as u64;
                        blake3_256(block)
                    };
                    wire += M6_BLOCK_ROW_BYTES;
                    acc = mix_u64(acc, digest_lo_u64(&listed));
                    let hit = installed.iter().position(|d| d.digest() == listed);
                    work += hit.map_or(installed.len(), |i| i + 1) as u64;
                    let source = match hit {
                        Some(i) => installed[i].bytes(),
                        None => {
                            wire += block.len();
                            assert_eq!(seg, CHANGED);
                            block
                        }
                    };
                    if seg == CHANGED {
                        let dst = &mut base_seg1_out[at..at + block.len()];
                        dst.copy_from_slice(source);
                        base_seg_ok &= blake3_256(dst) == listed;
                        work += 2 * block.len() as u64;
                        at += block.len();
                    }
                }
            }
            base_seg_ok &= at == base_seg1_out.len();
            base_wire_bytes = wire as u64;

            // Tier admission with a full sort
            let mut tmp = actors96;
            tmp.sort_unstable();
            for (kept, a) in base_kept.iter_mut().zip(&tmp) {
                *kept = a.1;
            }
            base_kept.sort_unstable();
            work += 96 * 7 + 64 * 6;
            base_work = work;
            mix_u64(acc, u64::from(base_kept[0]))
        },
        || {
            let mut work = 0u64;
            let mut acc = 0u64;
            // v2: the same immutable-release shortcut and one patch for the changed asset.
            let mut wire = 0usize;
            v2_seg_ok = false;
            for (seg, &bytes) in target_segs.iter().enumerate() {
                let listed = installed[seg].list(bytes, &mut work);
                wire += size_of::<[u8; 32]>();
                work += 1;
                acc = mix_u64(acc, digest_lo_u64(&listed));
                if listed == installed[seg].digest() { continue; }
                assert_eq!(seg, CHANGED);
                work += patch.build::<true>(&index, bytes).expect("bounded replacement");
                wire += patch.wire_bytes();
                v2_seg_ok = install_segment(base_seg1, &patch.ops, &patch.literals, &listed, &mut v2_seg1_out).is_some();
                work += 2 * (bytes.len() + patch.ops.len()) as u64;
            }
            v2_wire_bytes = wire as u64;

            // Deterministic 96 -> 64 demotion at an epoch cut
            let dem_d = demote_t1_96_to_64(&actors96, &mut kept_t1);
            work += 2 * 96 + 64 * 6;

            v2_work = work;
            mix_u64(acc ^ dem_d, v2_wire_bytes)
        },
    );

    // Scalar reference cuts on the changed asset
    let mut scalar_seg1_cuts = Vec::with_capacity(32);
    let mut p = 0usize;
    while p < target_seg1.len() {
        let (end, _) = fastcdc_cut_scalar(&target_seg1, p, &gear);
        scalar_seg1_cuts.push(end as u32);
        p = end;
    }

    // Reconstruct the full pack (unchanged assets + patched one)
    let mut v2_segs = base_segs;
    v2_segs[CHANGED] = &v2_seg1_out;
    let v2_out = v2_segs.concat();

    // Mandatory semantic & security negative controls:
    // 1) The jump-skipped FastCDC cuts where the scalar one does.
    let cdc_bit_identical = scalar_seg1_cuts == patch.ends;
    // 2) Both arms rebuild the release; the chunk list root notices one bit; wlog > 21 is refused.
    let mut legacy = PatchPlan::new();
    let patch_exact = v2_seg_ok && base_seg_ok && v2_out == target_pack && base_seg1_out == target_seg1
        && legacy.build::<false>(&index, &target_seg1).is_some()
        && legacy.ends == patch.ends && legacy.wire_bytes() >= patch.wire_bytes()
        && install_segment(base_seg1, &legacy.ops, &legacy.literals, &blake3_256(&target_seg1), &mut v2_seg1_out)
            == Some(&target_seg1[..]);
    let root = chunk_list_root(&v2_out);
    let mut flipped = v2_out.clone();
    flipped[1024] ^= 0x01;
    let root_tamper_ok = chunk_list_root(&flipped) != root;
    let wlog_ok = validate_delta_wlog(21).is_ok() && validate_delta_wlog(22).is_err();

    // 3) A trial whose successor key is bad cannot lock out the hotfix (the root key rotates only in confirm()):
    let (key7, key8_poison, key9_good) = ([7u8; 32], [8u8; 32], [9u8; 32]);
    let mut ab = AbTrialRecord256::new(key7, 1, 100, 7, [70; 32]);
    let mut staged = [0u8; 256]; // the record on disk while the trial runs
    let ab_poison_safe = ab.install(8, &key7, [80; 32], Some(key8_poison)).is_ok()
        && ab.begin_trial_start() == Ok(1)
        && ab.begin_trial_start() == Ok(2)
        && ab.begin_trial_start() == Err(TrialError::Quarantined)
        && ab.last_playable_digest == [70; 32]
        && ab.install(8, &key7, [80; 32], None) == Err(TrialError::Downgrade)
        && ab.install(9, &key8_poison, [90; 32], None) == Err(TrialError::WrongSigner)
        && ab.install(9, &key7, [90; 32], Some([0; 32])) == Err(TrialError::ZeroSuccessorKey)
        && ab.install(9, &key7, [90; 32], Some(key9_good)).is_ok()
        && ab.confirm() == Err(TrialError::NeverStarted)
        && ab.begin_trial_start() == Ok(1)
        && {
            staged = ab.to_bytes();
            AbTrialRecord256::from_bytes(&staged).is_some_and(|r| r.trial_starts == 1)
        }
        && ab.confirm().is_ok()
        && ab.trusted_root_key == key9_good
        && ab.last_playable_digest == [90; 32];

    // 4) Android 15+ page-floor zero-copy mmap at offsets 760 and 8,389,420 (16 KiB pages!)
    let mapped = |off: u64, len: u64| {
        android_page_floor_mmap(off, len, 16_384).is_some_and(|m| {
            m.map_off % 16_384 == 0
                && m.map_len % 16_384 == 0
                && m.map_off + m.delta == off
                && m.map_off + m.map_len >= off + len
        })
    };
    let android_mmap_ok =
        mapped(760, 65_536) && mapped(8_389_420, 1_048_576) && android_page_floor_mmap(5_000, 10, 12_288).is_none();

    // 5) UgcHeader256: both channels accept a data-only mask and refuse each code flag
    let ugc_good = UgcHeader256 {
        capability_mask: 0x0001,
        created_epoch_sec: 1_750_000_000,
        encoded_len: 4096,
        decoded_len: 8192,
        ugc_version: 2,
        ugc_kind: 1,
        age_rating_flags: 0,
        reserved_pad: [0; 2],
        author_pubkey: [0; 32],
        domain_pack_hash: [0; 32],
        canonical_content_blake3: [0; 32],
        reserved_zero: [0; 64],
        ed25519_sig: [0; 64],
    };
    let ugc_ok = [UgcChannel::Desktop, UgcChannel::Store].into_iter().all(|channel| {
        validate_ugc_header(&ugc_good, channel)
            && [57, 60, 61].into_iter().all(|bit| {
                !validate_ugc_header(&UgcHeader256 { capability_mask: 1u64 << bit, ..ugc_good }, channel)
            })
    });

    // 6) The kept set equals the full sort's, and presentation tiers do not reach the sim (G8). The control
    //    sim reads the tier, and the same compare notices it.
    let mut kept_again = [0u32; 64];
    let d_dem = demote_t1_96_to_64(&actors96, &mut kept_again);
    let desk = TierGovState32 { t1_limit: 64, t2_limit: 192, l5_pres_tier: 2, epoch_cut_id: 1, ..TierGovState32::default() };
    let hot = TierGovState32 { l5_pres_tier: 0, thermal_hyst: 3, ..desk };
    let same = |extra| g8_sim_digest(&actors96, &desk, extra) == g8_sim_digest(&actors96, &hot, extra);
    let g8_ok = kept_t1 == base_kept
        && kept_again == kept_t1
        && same(|_| 0)
        && !same(|g| u32::from(g.l5_pres_tier))
        && !same(|g| u32::from(g.thermal_hyst));

    let invariant_ok = cdc_bit_identical
        && patch_exact
        && root_tamper_ok
        && wlog_ok
        && ab_poison_safe
        && android_mmap_ok
        && ugc_ok
        && g8_ok;

    // Both reference the same immutable installed and release bytes. Include
    // the local Gear table, index and sender scatter list in the v2 charge.
    let base_ram = (size_of_val(&installed) + base_seg1_out.capacity()) as u64;
    let v2_ram = (size_of_val(&installed) + size_of_val(&gear)
        + size_of_val(&index) + index.row_bytes() + size_of_val(&patch)
        + patch.scratch_bytes() + v2_seg1_out.capacity()) as u64;
    let baseline_bytes = base_wire_bytes + base_ram;
    let v2_bytes = v2_wire_bytes + v2_ram;

    let records = blake3_256(&[staged, ab.to_bytes()].concat());
    let digest = mix_u64(
        mix_u64(mix_u64(digest_lo_u64(&root), d_dem), digest_lo_u64(&records)),
        black_box_u64(base_ret) ^ black_box_u64(v2_ret),
    );

    KernelReport {
        id: "O14",
        name: "liveops_fastcdc_ab_scaling_v2",
        subsystem: "D40/NW5/NW1",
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
            "vs M6 block dedup with byte-verified digest reuse on both arms: transfer {base_wire_bytes}B -> {v2_wire_bytes}B, RAM {base_ram}B -> {v2_ram}B including v2 index (prebuilt), {} operations and {} literal bytes, FastCDC-8K cuts equal scalar, sealed A/B trial record, Android 16K mmap, G8 tier check",
            patch.ops.len(), patch.lit_bytes
        ),
    }
}

// ============================================================================
// Public Module Entry Point (O10..O14)
// ============================================================================

pub fn run_all() -> Vec<KernelReport> {
    check_abi_layouts();
    vec![run_o10(), run_o11(), run_o12(), run_o13(), run_o14()]
}

// ============================================================================
// Unit & Negative-Control Tests (O10..O14)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    // --- ABI & O10 Tests ---
    #[test]
    fn o11_undo_arena_matches_snapshot_model() {
        let base = vec![ActorState32::default(); O11_ACTORS];
        let mut a = UndoArenaV2::new_with_capacity(&base);
        // Model: full copies of (pos_x of 12 actors) per undo step.
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        let mut r = |n: u64| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed % n };
        for _round in 0..200 {
            a.reset_in_place(&base);
            let mut hist = vec![[0i32; 12]]; let mut cur = 0usize; let mut g = 0u16;
            let mut branch: Option<(AiSavepoint, Vec<[i32; 12]>, usize)> = None;
            for _ in 0..200 {
                match r(10) {
                    0..=4 => {
                        let (n, gest, v) = (r(12) as usize, r(3) as u16, r(1000) as u32);
                        a.apply_edit(n * 40, 0, gest, v).unwrap();
                        if !(gest != 0 && gest == g && cur > 0) {
                            hist.truncate(cur + 1); let c = hist[cur]; hist.push(c); cur += 1;
                        }
                        hist[cur][n] = v as i32; g = gest;
                    }
                    5 | 6 => {
                        let floor = branch.as_ref().map_or(0, |b| b.2);
                        let ok = cur > floor;
                        assert_eq!(a.undo(), ok);
                        if ok { cur -= 1; g = 0; }
                    }
                    7 => {
                        let ok = cur + 1 < hist.len();
                        assert_eq!(a.redo(), ok);
                        if ok { cur += 1; g = 0; }
                    }
                    8 => match branch.take() {
                        None => {
                            branch = Some((a.fork_ai_branch().unwrap(), hist.clone(), cur));
                            hist.truncate(cur + 1);
                            g = 0;
                        }
                        Some(b) => { assert!(a.fork_ai_branch().is_none()); branch = Some(b); }
                    },
                    _ => if let Some((sp, mut h, c)) = branch.take() {
                        let accept = r(2) != 0;
                        if accept {
                            assert!(a.accept_ai_branch(&sp, a.revision()));
                        } else {
                            assert!(a.revert_ai_branch(&sp));
                        }
                        if accept && h[c] != hist[cur] {
                            h.truncate(c + 1);
                            h.push(hist[cur]);
                            cur = c + 1;
                        } else { cur = c; }
                        hist = h;
                        g = 0;
                    },
                }
                let root = a.root_index() as u32;
                for n in 0..12 { assert_eq!(a.read_actor(root, n * 40).pos_x, hist[cur][n]); }
                assert_eq!((a.history_len(), a.cursor), (hist.len(), cur));
            }
        }
        // Abandoned redo tails are freed.
        a.reset_in_place(&base);
        for i in 0..10_000u32 { a.apply_edit(5, 0, 0, i).unwrap(); assert!(a.undo()); }
        assert_eq!((a.roots.len(), a.chunks.len(), a.patches.len()), (2, O11_CHUNKS + 1, 1));
        // One drag over 16 actors is 16 patches.
        a.reset_in_place(&base);
        for t in 0..360u32 { for n in 0..16 { a.apply_edit(n * 7, 0, 9, t + 1).unwrap(); } }
        assert_eq!((a.patches.len(), a.history_len()), (16, 2));
        assert!(a.patches.iter().all(|p| p.old_v == 0 && p.new_v == 360));
    }

    #[test]
    fn o11_fork_isolates_redo_and_qualifies_commit_by_owner_and_review() {
        let base = vec![ActorState32::default(); O11_ACTORS];
        let mut a = UndoArenaV2::new_with_capacity(&base);
        let mut other = UndoArenaV2::new_with_capacity(&base);
        for x in [&mut a, &mut other] {
            x.apply_edit(0, 0, 1, 100).unwrap();
            x.apply_edit(0, 0, 2, 200).unwrap();
            assert!(x.undo());
        }
        let old = a.revision();
        let sp = a.fork_ai_branch().unwrap();
        let foreign = other.fork_ai_branch().unwrap();
        assert_eq!(a.revision(), other.revision());
        assert!(a.revision() > old);
        assert!(!a.undo() && !a.redo());
        assert!(!a.revert_ai_branch(&foreign));
        assert!(!a.accept_ai_branch(&foreign, a.revision()));
        a.apply_edit(1, 0, 0, 3).unwrap();
        let review = a.revision();
        assert!(a.undo() && a.redo());
        assert!(!a.accept_ai_branch(&sp, review));
        let before = a.revision();
        assert!(a.revert_ai_branch(&sp));
        assert!(a.revision() > before && a.redo());
        assert_eq!(a.read_actor(a.root_index() as u32, 0).pos_x, 200);
        assert!(a.undo());
        let next = a.fork_ai_branch().unwrap();
        assert!(!a.revert_ai_branch(&sp));
        assert!(a.accept_ai_branch(&next, a.revision()));
        assert!(a.redo(), "accepting no changes keeps the parent future");
    }

    #[test]
    fn o11_accept_compacts_all_chunks_and_many_fields_to_one_undo() {
        let mut a = UndoArenaV2::new_with_capacity(&vec![ActorState32::default(); O11_ACTORS]);
        for i in 1..=100 { a.apply_edit(6, 0, 0, i).unwrap(); }
        for _ in 0..99 { assert!(a.undo()); }
        let old = a.digest_current();
        let sp = a.fork_ai_branch().unwrap();
        for i in (0..32).rev() {
            for field in [0, 1, 2] {
                a.apply_edit(i * 32, field, 0, 1).unwrap();
                a.apply_edit(i * 32, field, 0, 2).unwrap();
            }
        }
        let tip = a.digest_current();
        a.apply_edit(5, 1, 0, 99).unwrap();
        assert!(a.undo());
        let review = a.revision();
        assert!(a.accept_ai_branch(&sp, review));
        assert!(a.revision() > review);
        assert_eq!(a.digest_current(), tip);
        assert_eq!((a.roots.len(), a.chunks.len(), a.patches.len()), (3, 65, 97));
        assert!(a.patches[1..].iter().all(|p| p.old_v == 0 && p.new_v == 2));
        assert!(a.patches[1..].iter().all(|p| a.read_actor(2, p.actor as usize).rev == a.revision()));
        assert!(!a.redo() && a.undo());
        assert_eq!(a.digest_current(), old);
        assert!(a.redo());
        assert_eq!(a.digest_current(), tip);
    }

    #[test]
    fn o11_revision_limit_keeps_space_to_revert_and_refuses_before_mutation() {
        let mut base = vec![ActorState32::default(); O11_ACTORS];
        base[19].rev = u32::MAX - 3;
        let mut a = UndoArenaV2::new_with_capacity(&base);
        assert_eq!(a.revision(), u32::MAX - 3);
        let original = a.digest_current();
        let sp = a.fork_ai_branch().unwrap();
        a.apply_edit(0, 1, 0, 9).unwrap();
        let before = a.digest_current();
        assert!(!a.undo());
        assert_eq!(a.apply_edit(0, 1, 0, 8), None);
        assert_eq!(a.digest_current(), before);
        assert!(a.revert_ai_branch(&sp));
        assert_eq!(a.revision(), u32::MAX);
        assert!(a.fork_ai_branch().is_none());
        assert_eq!(a.apply_edit(1, 0, 0, 7), None);
        assert_eq!(a.digest_current(), original);
    }

    #[test]
    fn o11_branch_churn_reclaims_only_branch_roots() {
        let mut a = UndoArenaV2::new_with_capacity(&vec![ActorState32::default(); O11_ACTORS]);
        a.apply_edit(1, 0, 0, 500).unwrap();
        let future = a.digest_current();
        assert!(a.undo());
        let sp = a.fork_ai_branch().unwrap();
        for v in 0..10_000 {
            a.apply_edit(4, 2, 0, v).unwrap();
            assert!(a.undo());
        }
        assert_eq!((a.roots.len(), a.chunks.len(), a.patches.len()), (3, 34, 2));
        assert!(a.revert_ai_branch(&sp) && a.redo());
        assert_eq!(a.digest_current(), future);

        // A long parent future stays in the same allocations and can still
        // be replayed exactly after each short-lived preview is abandoned.
        for i in 1..=4_096 { a.apply_edit(0, 0, 0, i).unwrap(); }
        for _ in 1..=4_096 { assert!(a.undo()); }
        let stored = a.resident_bytes();
        let arrays = (a.roots.as_ptr(), a.chunks.as_ptr(), a.patches.as_ptr());
        for i in 0..128 {
            let sp = a.fork_ai_branch().unwrap();
            assert_eq!(a.history_len(), 2);
            assert!(!a.redo());
            assert_eq!(a.resident_bytes(), stored);
            a.apply_edit(0, 0, 0, i).unwrap();
            assert_eq!(a.history_len(), 3);
            assert_eq!(a.root_index(), 4_098);
            assert!(a.undo() && a.redo() && a.revert_ai_branch(&sp));
            assert_eq!(a.resident_bytes(), stored);
            assert_eq!((a.roots.as_ptr(), a.chunks.as_ptr(), a.patches.as_ptr()), arrays);
        }
        for i in 1..=4_096 {
            assert!(a.redo());
            assert_eq!(a.read_actor(a.root_index() as u32, 0).pos_x, i);
        }
    }

    #[test]
    fn studio_coop_ops_abi_layouts_exact() {
        check_abi_layouts();
    }

    #[test]
    fn o10_cell_merkle16_incremental_matches_cold_all_edit_counts() {
        let mut rng = SplitMix64::new(0x1010_0001);
        let mut payloads = vec![[0u8; 32]; O10_SHARD_CELLS];
        for p in &mut payloads {
            p[0..8].copy_from_slice(&rng.next_u64().to_le_bytes());
        }
        let mut m = CellMerkle16::new(3, 1, -2, &payloads);
        for &edits in &[0usize, 1, 64, 255, 4096] {
            for e in 0..edits {
                let idx = (e * 17) % O10_SHARD_CELLS;
                payloads[idx][0] ^= 0x3C;
                m.set_cell(idx, &payloads[idx]);
            }
            let (inc_root, _) = m.flush_incremental();
            let cold = CellMerkle16::new(3, 1, -2, &payloads);
            assert_eq!(inc_root, cold.internal.root);
        }
    }

    #[test]
    fn o10_signed_shard_domain_separation_distinct() {
        let payloads = vec![[0x42u8; 32]; O10_SHARD_CELLS];
        let m_neg = CellMerkle16::new(1, -1, 0, &payloads);
        let m_zero = CellMerkle16::new(1, 0, 0, &payloads);
        assert_ne!(m_neg.internal.root, m_zero.internal.root);
    }

    #[test]
    fn o10_rejects_forged_texel_digest_tail_tamper_and_seg0_16k_dict3_overflow() {
        let mut raw = [0xABu8; O10_TEX_PAYLOAD_BYTES];
        let good = compute_texel_digest(&raw);
        let mut forged = good;
        forged[31] ^= 0x80;
        assert!(verify_texel_content_digest(&raw, &good));
        assert!(!verify_texel_content_digest(&raw, &forged));

        // Mutating the final byte of a 4,096 B payload MUST be rejected (zero truncation!).
        raw[O10_TEX_PAYLOAD_BYTES - 1] ^= 0x01;
        assert!(!verify_texel_content_digest(&raw, &good));

        let mut seg0 = SpbpSeg0Check64 {
            tool_digest_lo: 1,
            tool_digest_hi: 2,
            source_date_epoch: 1_750_000_000,
            pack_header_bytes: 256,
            boot_toc_bytes: 16_384,
            boot_leaves_bytes: 4_064,
            align64_pad_bytes: 32,
            dict1_bytes: 16_384,
            dict2_bytes: 12_288,
            dict3_bytes: 12_288,
            fsst_dict_bytes: 0,
            entry_count: 127,
            codec_policy_flags: 7,
        };
        assert_eq!(verify_spbp_seg0_and_slsa(&seg0), Ok(61_696));
        seg0.dict3_bytes = 16_384;
        assert_eq!(verify_spbp_seg0_and_slsa(&seg0), Err("dict_id=3 exceeds 12 KiB Seg 0 cap"));
        seg0.dict3_bytes = 12_288;
        seg0.boot_toc_bytes = 16_384 + 3_840;
        assert_eq!(verify_spbp_seg0_and_slsa(&seg0), Ok(65_536));
        seg0.boot_toc_bytes += 1;
        assert_eq!(verify_spbp_seg0_and_slsa(&seg0), Err("SPBP v2.1 Seg 0 exceeds 65,536 B"));
        seg0.boot_toc_bytes = 16_384;
        seg0.tool_digest_lo = 0;
        seg0.tool_digest_hi = 0;
        assert!(verify_spbp_seg0_and_slsa(&seg0).is_err());
    }

    // --- O11 Tests ---
    #[test]
    fn o11_undo_arena_coalesce_undo_redo_and_ai_zero_residue_revert() {
        let base = vec![ActorState32::default(); O11_ACTORS];
        let mut arena = UndoArenaV2::new_with_capacity(&base);
        for t in 0..120u32 {
            let _ = arena.apply_edit(5, 0, 7, 100 + t);
        }
        // 120 drag ticks coalesced into 1 logical undo entry!
        assert_eq!(arena.history_len(), 2);
        let after_drag = arena.digest_current();

        let sp = arena.fork_ai_branch().unwrap();
        for a in 0..16 {
            let _ = arena.apply_edit(a, 2, 55, 777);
        }
        assert_ne!(arena.digest_current(), after_drag);
        assert!(arena.revert_ai_branch(&sp));
        assert_eq!(arena.digest_current(), after_drag);

        assert!(arena.undo());
        assert!(arena.redo());
        assert_eq!(arena.digest_current(), after_drag);
    }

    #[test]
    fn o11_recovery_journal_rejects_decreasing_rev_and_path_traversal() {
        assert!(validate_recovery_journal_entry("zones/a/actor.ron", 1, 2));
        assert!(!validate_recovery_journal_entry("zones/a/actor.ron", 5, 5));
        assert!(!validate_recovery_journal_entry("zones/a/actor.ron", 8, 3));
        assert!(!validate_recovery_journal_entry("../etc/passwd", 1, 2));
        assert!(!validate_recovery_journal_entry("/abs/path.ron", 1, 2));
    }

    #[test]
    fn o11_asset_epoch_read_coalescing_and_retiring_aba_revival() {
        let mut ledger = AssetEpochLedgerV2::new(16);
        assert_eq!(ledger.request_asset(0, 42, 76, 8192), Ok(SLOT_READING));
        // Concurrent request on same reading asset coalesces instead of failing await drain!
        assert_eq!(ledger.request_asset(0, 42, 76, 8192), Ok(SLOT_READING));
        assert_eq!(ledger.coalesced_reads, 1);
        assert!(ledger.complete_read(0, 42, 1));
        ledger.begin_retire(0);
        // The same asset again while it drains
        assert_eq!(ledger.request_asset(0, 42, 76, 8192), Ok(SLOT_READY));
        assert_eq!(ledger.revived_retiring, 1);
        // The same id with another kind or size is another asset
        assert_eq!(ledger.request_asset(0, 42, 75, 8192), Err("asset identity mismatch"));
        assert_eq!(ledger.request_asset(0, 42, 76, 8193), Err("asset identity mismatch"));
        ledger.slots[0].state_and_waiters = SLOT_READY | (SLOT_MAX_WAITERS << 2);
        assert_eq!(ledger.request_asset(0, 42, 76, 8192), Err("waiter count full"));
        assert_eq!(ledger.state(0), SLOT_READY);
    }

    #[test]
    fn o11_asset_epoch_refuses_late_reads_and_drains_after_a_replacement() {
        let mut ledger = AssetEpochLedgerV2::new(4);
        for (slot, id) in [(0, 10), (1, 11), (2, 12)] {
            assert_eq!(ledger.request_asset(slot, id, 3, 1_000), Ok(SLOT_READING));
        }
        assert!(!ledger.complete_read(3, 10, 1), "a free slot waits for nothing");
        assert!(!ledger.complete_read(0, 11, 1), "another asset");
        assert!(ledger.complete_read(1, 11, 1));
        assert!(!ledger.complete_read(1, 11, 1), "twice");
        assert!(ledger.complete_read(2, 12, 1));
        ledger.begin_retire(2);
        assert_eq!(ledger.request_asset(2, 99, 3, 10), Err("slot still pinned: retire and drain first"));
        assert!(!ledger.finish_retire(1, 11, 1), "still in use");
        assert!(ledger.finish_retire(2, 12, 1) && !ledger.finish_retire(2, 12, 1));
        assert_eq!(ledger.request_asset(2, 99, 3, 10), Ok(SLOT_READING));
        assert!(!ledger.complete_read(2, 12, 1), "a late read of the asset before");

        // Reading, ready and reading slots of the old server drain; nothing completes or comes back
        ledger.replace_server_o1().unwrap();
        for (slot, id) in [(0, 10), (1, 11), (2, 99)] {
            assert_eq!(ledger.state(slot), SLOT_RETIRING);
            assert!(!ledger.complete_read(slot, id, 1) && !ledger.complete_read(slot, id, 2));
            assert!(ledger.request_asset(slot, id, 3, ledger.slots[slot].size_bytes).is_err());
            assert!(ledger.finish_retire(slot, id, 1));
        }
        assert_eq!(ledger.pool_bytes, [0; O11_POOLS]);
        assert!(ledger.slots.iter().all(|s| *s == EpochSlot16::default()));
        ledger.incarnation_gen = u32::MAX;
        assert!(ledger.replace_server_o1().is_err());
        assert_eq!(ledger.incarnation_gen, u32::MAX);
    }

    #[test]
    fn o11_all_kinds_map_to_a_pool_or_are_refused() {
        let mut users = [0; O11_POOLS];
        for kind in 0..256u16 {
            let mut ledger = AssetEpochLedgerV2::new(1);
            match AssetEpochLedgerV2::kind_to_pool(kind) {
                Some(pool) => {
                    users[pool] += 1;
                    assert_eq!(ledger.request_asset(0, 1, kind, 1), Ok(SLOT_READING));
                }
                None => {
                    assert!(kind >= 77);
                    assert_eq!(ledger.request_asset(0, 1, kind, 1), Err("invalid asset kind"));
                }
            }
        }
        assert!(users.iter().enumerate().all(|(pool, &n)| n == 1 + u32::from(pool == 1)));
    }

    #[test]
    fn o11_btree_publish_equals_a_map_and_leaves_old_roots_alone() {
        let mut rng = SplitMix64::new(0x1111_0009);
        let mut model = std::collections::BTreeMap::new();
        let mut tree = ChunkedBTree64 { chunks: Vec::new() };
        for round in 0..400u32 {
            let grow = round < 200;
            let batch: Vec<(u32, Option<u32>)> = (0..1 + rng.next_u32() % 24)
                .map(|_| {
                    let (key, roll) = (rng.next_u32() % 3_000, rng.next_u32() % 10);
                    (key, (roll < if grow { 9 } else { 2 }).then_some(round))
                })
                .collect();
            let before: Vec<_> = tree.rows().collect();
            let (next, _) = tree.publish(&batch);
            assert!(tree.rows().eq(before.iter().copied()), "an old root changed");
            for &(k, v) in &batch {
                match v {
                    Some(v) => model.insert(k, v),
                    None => model.remove(&k),
                };
            }
            assert!(next.rows().eq(model.iter().map(|(&k, &v)| (k, v))), "round {round}");
            assert!(next.chunks.iter().all(|c| c.len > 0 && (c.len >= 32 || next.chunks.len() == 1)));
            tree = next;
        }
        for k in 0..3_000 {
            tree = tree.publish(&[(k, None)]).0;
        }
        assert!(tree.chunks.is_empty());
    }

    #[test]
    fn o11_btree_publish_copies_only_the_touched_leaves() {
        let rows: Vec<_> = (0..2_048u32).map(|i| (i * 4, i)).collect();
        let tree = ChunkedBTree64::from_sorted(&rows);
        let (next, _) = tree.publish(&[(401, Some(1)), (405, Some(2)), (4_000, None)]);
        let copied = next.chunks.iter().zip(&tree.chunks).filter(|(a, b)| !Arc::ptr_eq(a, b)).count();
        assert_eq!((next.chunks.len(), copied), (tree.chunks.len(), 2));
    }

    #[test]
    fn o11_nav_halo_is_in_centimetres_and_empty_outside_the_tile() {
        assert_eq!(nav_halo_dirty_mask(100_000, 100_000, 101_000, 101_000, 2), 0);
        assert_eq!(nav_halo_dirty_mask(-2_000, 0, -1_000, 100, 2), 0);
        assert_eq!(nav_halo_dirty_mask(0, 0, 12_800, 12_800, 2), u64::MAX);
        // Radius 3 is 6 cells of 12.5 cm: 75 cm from the edge at 16 m reaches the next sub-tile, 76 cm does not
        assert_eq!(nav_halo_dirty_mask(800, 800, 1_600 - 76, 900, 3), 0b01);
        assert_eq!(nav_halo_dirty_mask(800, 800, 1_600 - 75, 900, 3), 0b11);
        // Radius 2 is 62.5 cm, rounded up to 63
        assert_eq!(nav_halo_dirty_mask(800, 800, 1_600 - 64, 900, 2), 0b01);
        assert_eq!(nav_halo_dirty_mask(800, 800, 1_600 - 63, 900, 2), 0b11);
    }

    #[test]
    fn o11_undo_new_branch_and_reused_gesture_no_corruption() {
        let base = vec![ActorState32::default(); O11_ACTORS];
        let mut arena = UndoArenaV2::new_with_capacity(&base);
        let root0 = arena.digest_current();

        let _ = arena.apply_edit(5, 0, 1, 111);
        let root1 = arena.digest_current();
        let _ = arena.apply_edit(5, 0, 2, 222);
        assert!(arena.undo());
        assert_eq!(arena.digest_current(), root1);
        // New branch after undo MUST NOT corrupt root1 in place!
        let _ = arena.apply_edit(5, 0, 3, 333);
        assert!(arena.undo());
        assert_eq!(arena.digest_current(), root1);

        // Reusing gesture ID 1 after undoing back to root0 MUST NOT mutate root0!
        assert!(arena.undo());
        assert_eq!(arena.digest_current(), root0);
        let _ = arena.apply_edit(5, 0, 1, 444);
        assert!(arena.undo());
        assert_eq!(arena.digest_current(), root0);
    }

    #[test]
    fn o11_asset_epoch_pool_alias_no_leak_and_cap_enforced() {
        // TextureLevel (dense 25) aliases Texture (pool 1) per D20:58!
        assert_eq!(AssetEpochLedgerV2::kind_to_pool(1), Some(1));
        assert_eq!(AssetEpochLedgerV2::kind_to_pool(25), Some(1));
        assert_eq!(AssetEpochLedgerV2::kind_to_pool(26), Some(25));
        assert_eq!(AssetEpochLedgerV2::kind_to_pool(76), Some(75));

        let mut ledger = AssetEpochLedgerV2::new(8);
        assert_eq!(ledger.request_asset(0, 10, 1, 1000), Ok(SLOT_READING));
        assert_eq!(ledger.pool_bytes[1], 1000);
        // Another asset gets the slot once it is drained, and the pool the old 1000 B
        assert!(ledger.request_asset(0, 20, 25, 2000).is_err());
        assert_eq!(ledger.pool_bytes[1], 1000);
        assert!(ledger.complete_read(0, 10, 1));
        ledger.begin_retire(0);
        assert!(ledger.finish_retire(0, 10, 1));
        assert_eq!(ledger.request_asset(0, 20, 25, 2000), Ok(SLOT_READING));
        assert_eq!(ledger.pool_bytes[1], 2000);
        // Exceeding pool cap must be refused cleanly without mutating pool_bytes!
        assert!(ledger.request_asset(1, 30, 1, 100_000).is_err());
        assert_eq!(ledger.pool_bytes[1], 2000);
    }

    #[test]
    fn o11_omnisearch_100k_matches_linear_oracle_top16() {
        let omni = StudioOmniIndex::build();
        let mut out_v2 = [(0u8, 0u32); 16];
        let mut out_lin = [(0u8, 0u32); 16];
        let (c_v2, _) = omni.search_top16(b"harbwest", &mut out_v2);
        let (c_lin, _) = omni.search_linear_top16(b"harbwest", &mut out_lin);
        assert_eq!(c_v2, c_lin);
        assert!(c_v2 > 0);
        assert_eq!(out_v2[..c_v2], out_lin[..c_lin]);
        for (query, found) in [(&b""[..], 0), (b"h", 0), (b"ha", 0), (b"har", 16)] {
            assert_eq!(omni.search_top16(query, &mut out_v2).0, found);
            assert_eq!(omni.search_linear_top16(query, &mut out_lin).0, found);
            assert_eq!(out_v2[..found], out_lin[..found]);
        }
        // One typo finds nothing: O11 is an exact-substring search
        assert_eq!(omni.search_top16(b"harbwost", &mut out_v2).0, 0);
    }

    // --- O12 Tests ---
    #[test]
    fn o12_wire_v32_k1_single_drop_and_k3_burst_no_deadlock() {
        let mut rx = WireV32ReorderRx::new(2);
        for g in 1..=10u16 {
            assert_eq!(rx.on_receive(g, g as u8, 0), (u32::from(g), 0));
        }
        // Group 11 is lost: 12 arrives and brings a NACK for it
        assert_eq!(rx.on_receive(12, 12, 0), (10, 0b1));
        assert_eq!(rx.on_receive(11, 12, 0), (12, 0));

        // 13, 14 and 15 are lost
        assert_eq!(rx.on_receive(16, 16, 0), (12, 0b111));
        let _ = rx.on_receive(15, 16, 0);
        let _ = rx.on_receive(13, 16, 0);
        assert_eq!(rx.on_receive(14, 16, 0), (16, 0));

        // The very first group is lost; 0 is no group
        let mut rx = WireV32ReorderRx::new(2);
        assert_eq!(rx.on_receive(0, 0, 0), (0, 0));
        assert_eq!(rx.on_receive(2, 0, 0), (0, 0b1));
        assert_eq!(rx.on_receive(1, 0, 0), (2, 0));
    }

    #[test]
    fn o12_groups_past_the_window_are_violations_and_three_ask_for_a_keyframe() {
        for (ticks, window) in [(2usize, 12u16), (4, 8)] {
            let mut rx = WireV32ReorderRx::new(ticks);
            assert_eq!(rx.on_receive(3, 1, 0), (0, 0b11));
            // One past the window: not recorded, its credit is ignored, the NACK is for what is missing
            assert_eq!(rx.on_receive(window + 1, 5, 0), (0, 0b11));
            assert_eq!((rx.violations, rx.total_retired, rx.recv_mask), (1, 1, 0b100));
            assert_eq!(rx.on_receive(window, 1, 0).0, 0);
            assert_eq!(rx.violations, 1);
        }
        let mut rx = WireV32ReorderRx::new(2);
        for (now_ms, resync) in [(0, false), (6_000, false), (10_001, false), (15_999, true)] {
            let _ = rx.on_receive(500, 0, now_ms);
            assert_eq!(rx.resync, resync, "at {now_ms} ms");
        }
        // The number space wraps
        let mut rx = WireV32ReorderRx::new(2);
        rx.ack_frontier = 65_535;
        assert_eq!(rx.on_receive(0, 0, 0), (65_536, 0));
    }

    #[test]
    fn o12_u5_credit_counts_full_windows_and_ignores_late_headers() {
        let mut rx = WireV32ReorderRx::new(2);
        for (credit, total) in [(12u32, 12), (24, 24), (36, 36), (38, 38), (34, 38), (40, 40)] {
            let _ = rx.on_receive(1, (credit & 0x1F) as u8, 0);
            assert_eq!(rx.total_retired, total);
        }
        let mut rx = WireV32ReorderRx::new(2);
        for credit in [12, 14, 10] {
            let _ = rx.on_receive(1, credit, 0);
        }
        assert_eq!(rx.total_retired, 14, "a header of credit 10 came late");
        let mut rx = WireV32ReorderRx::new(4);
        let _ = rx.on_receive(1, 9, 0);
        assert_eq!(rx.total_retired, 0, "at G = 4 at most 8 groups are in flight");
    }

    #[test]
    fn o12_tail_timer_recovers_a_lost_window() {
        // Groups 1 to 12 are all lost, so the receiver has nothing to NACK. Round trip 60 ms, 33 ms a group.
        let mut rx = WireV32ReorderRx::new(2);
        let mut timer = TailLossTimer::new(60, 33, 0);
        let (mut acked, mut resent) = (0u32, Vec::new());
        for now in 0..10_000 {
            match timer.poll(now) {
                TailAction::Wait => {}
                TailAction::KeyframeResync => panic!("the link works again"),
                TailAction::ResendOldest => {
                    let (frontier, _) = rx.on_receive(acked as u16 + 1, 0, now);
                    resent.push(now);
                    if frontier > acked {
                        acked = frontier;
                        timer.on_progress(now);
                    }
                }
            }
            if acked == 12 {
                break;
            }
        }
        assert_eq!(resent, (1..=12).map(|k| k * 120).collect::<Vec<_>>());

        // A dead link: 120, 240, 480, 960, 1,000 ms, then a keyframe
        let mut timer = TailLossTimer::new(10, 60, 0);
        let events: Vec<_> = (0..4_000).map(|now| (now, timer.poll(now))).filter(|e| e.1 != TailAction::Wait).collect();
        let resend = |at| (at, TailAction::ResendOldest);
        assert_eq!(events[..5], [resend(120), resend(360), resend(840), resend(1_800), (2_800, TailAction::KeyframeResync)]);

        // A slow link: the first wait is never cut, and a resend always comes before the keyframe
        for (srtt, first, last) in [(499, 998, 1_998), (500, 1_000, 2_000), (700, 1_400, 2_800), (900, 1_800, 3_600)] {
            let mut timer = TailLossTimer::new(srtt, 33, 0);
            let events: Vec<_> = (0..=2 * last).map(|now| (now, timer.poll(now))).filter(|e| e.1 != TailAction::Wait).collect();
            let resync = |at| (at, TailAction::KeyframeResync);
            assert_eq!(events, [resend(first), resync(last), resend(last + first), resync(2 * last)], "srtt {srtt}");
        }
    }

    #[test]
    fn o12_first_byte_demux_follows_rfc_9443() {
        for b in 0..=255u8 {
            let direct = match b {
                0..=3 => Rfc9443Proto::Stun,
                64..=127 | 192..=255 => Rfc9443Proto::Quic,
                _ => Rfc9443Proto::Unknown,
            };
            assert_eq!(demux_rfc9443(b, false), direct, "{b}");
            let relayed = if (64..=79).contains(&b) { Rfc9443Proto::TurnChannelData } else { direct };
            assert_eq!(demux_rfc9443(b, true), relayed, "{b} from the TURN server");
        }
    }

    const G2_HDR: WireV32Hdr8 =
        WireV32Hdr8 { flags_ver: 0x70, credit_u5_flags: 9, group_lo: 0x0201, ack_group_lo: 7, nack_mask: 0x8001 };

    #[test]
    fn o12_wire_v32_group_carries_every_tick() {
        let mut rng = SplitMix64::new(0x1212_0014);
        let mut prev = InputFrame::default();
        for round in 0..3_000u32 {
            let groups = (round / 2 % 3) as u8; // less one
            let hdr = WireV32Hdr8 { flags_ver: if round % 2 == 0 { 0x70 } else { 0x60 } | groups << 2, ..G2_HDR };
            let mut tick = prev;
            let ticks: Vec<InputFrame> = (0..hdr.groups() * hdr.group_ticks())
                .map(|_| {
                    let r = rng.next_u64().to_le_bytes();
                    match r[7] % 10 {
                        0 => tick.move_x = r[0] as i8,
                        1 => tick.move_z = r[0] as i8,
                        2 => (tick.yaw_delta, tick.lean) = (r[0] as i8, (r[1] as i8).max(-127)),
                        3 => tick.buttons ^= u16::from(r[0]),
                        4 => tick.buttons ^= u16::from(r[0]) << 8,
                        5 => tick.nib_lo = r[0] & 15,
                        6 => tick.nib_hi = r[0] & 15,
                        7 => tick = InputFrame { lean: 5, ..InputFrame::from_row([r[0], r[1], r[2], 0, r[3], r[4], r[5]]) },
                        _ => {}
                    }
                    tick
                })
                .collect();
            let mut pkt = [0u8; WIRE_V32_MAX_BYTES];
            let sz = encode_wire_v32(hdr, &prev, &ticks, &mut pkt).unwrap();
            let mut got = vec![InputFrame::default(); ticks.len()];
            assert_eq!(decode_wire_v32(&pkt[..sz], &prev, &mut got), Ok(hdr));
            assert_eq!(got, ticks);
            for short in 0..sz {
                assert!(decode_wire_v32(&pkt[..short], &prev, &mut got).is_err());
            }
            // The bodies are those of the groups sent alone, oldest first
            let (mut alone, mut base) = (Vec::new(), prev);
            for group in ticks.chunks(hdr.group_ticks()) {
                let one = WireV32Hdr8 { flags_ver: hdr.flags_ver & !0x0C, ..hdr };
                let mut pkt = [0u8; WIRE_V32_MAX_BYTES];
                let sz = encode_wire_v32(one, &base, group, &mut pkt).unwrap();
                alone.extend_from_slice(&pkt[8..sz]);
                base = group[group.len() - 1];
            }
            assert_eq!(pkt[8..sz], alone);
            prev = tick;
        }
        // The longest packet: three groups of four ticks in which every byte changes
        let row = |t: usize| InputFrame::from_row([1 + (t % 2) as u8; 7].map(|b| b * 0x11));
        let ticks: Vec<_> = (0..12).map(row).collect();
        let hdr = WireV32Hdr8 { flags_ver: 0x68, ..G2_HDR };
        let mut pkt = [0u8; WIRE_V32_MAX_BYTES];
        assert_eq!(encode_wire_v32(hdr, &InputFrame::default(), &ticks, &mut pkt), Ok(WIRE_V32_MAX_BYTES));
    }

    #[test]
    fn o12_wire_v32_rejects_bad_versions_rows_masks_and_lengths() {
        let base = InputFrame::default();
        let mut got = [base; 2];
        let mut pkt = [0u8; WIRE_V32_MAX_BYTES];
        // Truncated 10-byte packet with all 9 mask bits set -> Err (no OOB panic!)
        let trunc = [0x70u8, 0, 1, 0, 0, 0, 0, 0, 0xFF, 0x01];
        assert!(decode_wire_v32(&trunc, &base, &mut got).is_err());
        // Reserved mask bit 15 set -> Err
        let reserved = [0x70u8, 0, 1, 0, 0, 0, 0, 0, 0x01, 0x81, 0x05, 0x00];
        assert_eq!(decode_wire_v32(&reserved, &base, &mut got), Err("invalid or reserved Wire v3.2 mask bits"));
        // A high nibble that changes under the mask bit of the low one
        let nibble = [0x70u8, 0, 1, 0, 0, 0, 0, 0, 0x40, 0x01, 0x15, 0x00];
        assert_eq!(decode_wire_v32(&nibble, &base, &mut got), Err("a nibble changed without its mask bit"));

        let changed = InputFrame { move_x: 3, nib_lo: 5, nib_hi: 9, ..base };
        let sz = encode_wire_v32(G2_HDR, &base, &[changed, base], &mut pkt).unwrap();
        assert!(decode_wire_v32(&pkt[..sz], &base, &mut got).is_ok());
        pkt[sz] = 0xEE;
        assert_eq!(decode_wire_v32(&pkt[..sz + 1], &base, &mut got), Err("Wire v3.2 trailing payload bytes"));
        for flags in (0..=255u8).filter(|f| f >> 5 != 3) {
            pkt[0] = flags;
            assert_eq!(decode_wire_v32(&pkt[..sz], &base, &mut got), Err("unsupported Wire version"));
        }
        // More groups, a keyframe or an extension, announced over exactly one plain group
        for flags in 0x71..=0x7Fu8 {
            pkt[0] = flags;
            let refused = match flags & 0x0F {
                f if f & 3 != 0 => "keyframes and extensions are not built: NW0",
                0x0C => "more than three groups",
                _ => "tick count does not match stride_g2 and k_minus_1",
            };
            assert_eq!(decode_wire_v32(&pkt[..sz], &base, &mut got), Err(refused), "{flags:#x}");
            let hdr = WireV32Hdr8 { flags_ver: flags, ..G2_HDR };
            assert_eq!(encode_wire_v32(hdr, &base, &[changed, base], &mut [0; WIRE_V32_MAX_BYTES]), Err(refused));
        }
        // The bytes of one group do not pass for two or three
        for (flags, ticks) in [(0x74u8, 4), (0x78, 6)] {
            pkt[0] = flags;
            assert_eq!(decode_wire_v32(&pkt[..sz], &base, &mut vec![base; ticks]), Err("truncated Wire v3.2 body"));
        }
        assert!(encode_wire_v32(G2_HDR, &base, &[base], &mut pkt).is_err(), "half a group");
        for bad in [
            InputFrame { lean: i8::MIN, ..base },
            InputFrame { nib_lo: 16, ..base },
            InputFrame { nib_hi: 16, ..base },
        ] {
            assert!(encode_wire_v32(G2_HDR, &base, &[base, bad], &mut pkt).is_err());
        }

        // Urgent revoke (bit 5) preempts saturated token bucket (tokens == 0)!
        let mut tokens = 0u32;
        assert!(!try_send_with_token_bucket(&mut tokens, WireV32Hdr8::default()));
        let urgent = WireV32Hdr8 { credit_u5_flags: 1 << 5, ..WireV32Hdr8::default() };
        assert!(try_send_with_token_bucket(&mut tokens, urgent));
    }

    #[test]
    fn o12_wire_v32_accepts_only_what_the_encoder_writes() {
        let base = InputFrame { move_x: 3, buttons: 0x0102, nib_lo: 5, ..InputFrame::default() };
        let mut got = [base; 2];
        // Each mask bit alone over a byte or nibble that is the one of the row before
        for bit in 0..8 {
            let same = base.row()[bit.min(6)];
            let pkt = [&G2_HDR.to_bytes()[..], &[1 << bit, 0x01, same, 0x00]].concat();
            assert_eq!(decode_wire_v32(&pkt, &base, &mut got), Err(WIRE_V32_NO_CHANGE), "bit {bit}");
        }
        // One nibble changed, the other only named
        let pkt = [&G2_HDR.to_bytes()[..], &[0xC0, 0x01, 0x07, 0x00]].concat();
        assert_eq!(decode_wire_v32(&pkt, &base, &mut got), Err(WIRE_V32_NO_CHANGE));

        // Every single byte value at every place: refused with the target unchanged, or the encoder's own bytes
        let ticks = [InputFrame { move_x: 4, nib_hi: 2, ..base }, InputFrame { lean: -9, buttons: 7, ..base }];
        let mut pkt = [0u8; WIRE_V32_MAX_BYTES];
        let sz = encode_wire_v32(G2_HDR, &base, &ticks, &mut pkt).unwrap();
        let untouched = [InputFrame { move_z: 77, ..base }; 2];
        let (mut accepted, mut refused) = (0, 0);
        for at in 0..sz {
            for value in 0..=255u8 {
                let mut bad = pkt[..sz].to_vec();
                bad[at] = value;
                got = untouched;
                match decode_wire_v32(&bad, &base, &mut got) {
                    Ok(hdr) => {
                        let mut again = [0u8; WIRE_V32_MAX_BYTES];
                        let n = encode_wire_v32(hdr, &base, &got, &mut again).unwrap();
                        assert_eq!(again[..n], bad, "byte {at} = {value:#x}");
                        accepted += 1;
                    }
                    Err(_) => {
                        assert_eq!(got, untouched, "byte {at} = {value:#x}");
                        refused += 1;
                    }
                }
            }
        }
        assert!(accepted > 1_000 && refused > 1_000, "{accepted} {refused}");
    }

    #[test]
    fn o12_rans_has_one_byte_string_for_each_symbol_string() {
        let (mut got, mut again) = ([0u8; 1], Vec::new());
        assert!(!rans_decode(&[0, 0, 135, 248, 0], &mut got), "a start state below the range");
        // The symbols [1, 1] with one byte left in the state: 0x8000_FF01
        assert!(!rans_decode(&[0x80, 0, 0xFF, 1, 1, 0], &mut [0; 2]), "a start state above the range");
        rans_encode(&[0], &mut again);
        assert_eq!(again, [0, 136, 126, 121]);
        let mut rng = SplitMix64::new(0x1212_0040);
        let mut accepted = 0;
        // Short strings that end in the closing state, and one byte of a good string changed
        for round in 0..200_000u32 {
            let mut symbols = [0u8; 3];
            symbols.iter_mut().for_each(|s| *s = if rng.next_u32() % 2 == 0 { rng.next_u32() as u8 } else { 0 });
            rans_encode(&symbols, &mut again);
            let mut bytes = again.clone();
            let at = rng.next_u32() as usize % bytes.len();
            bytes[at] = rng.next_u32() as u8;
            if round % 3 == 0 {
                bytes.insert(0, (round % 4) as u8);
            }
            let mut got = [0u8; 3];
            if rans_decode(&bytes, &mut got) {
                rans_encode(&got, &mut again);
                assert_eq!(again, bytes);
                accepted += 1;
            }
        }
        assert!(accepted > 100, "{accepted}");
        // Every start state that decodes one symbol to the closing state
        for s in 0..=255u8 {
            rans_encode(&[s], &mut again);
            assert!(rans_decode(&again, &mut got) && got == [s]);
        }
    }

    #[test]
    fn o12_rans_round_trips_and_refuses_damage() {
        let mut rng = SplitMix64::new(0x1212_0044);
        let mut out = Vec::new();
        for len in 0..200usize {
            let symbols: Vec<u8> =
                (0..len).map(|_| if rng.next_u32() % 4 == 0 { rng.next_u32() as u8 } else { 0 }).collect();
            rans_encode(&symbols, &mut out);
            let mut got = vec![0u8; len];
            assert!(rans_decode(&out, &mut got));
            assert_eq!(got, symbols);
            assert!(!rans_decode(&out[..out.len() - 1], &mut got));
            out.push(0);
            assert!(!rans_decode(&out, &mut got));
        }
    }

    /// Runs `spec` with snapshots and a log, corrects it to `real` and compares with a world that had `real`
    /// from the start. Returns the actors replayed.
    fn check_rollback(start: CoopWorld, spec: &[[i32; 2]], real: &[[i32; 2]], seed: u64, first: usize) -> u64 {
        let (mut w, mut oracle) = (start, start);
        let mut log = SpecLog::default();
        let mut snaps = vec![DeltaSnapshotV2::default(); spec.len()];
        for (t, &input) in spec.iter().enumerate() {
            snaps[t].capture(t as u32, &w, u64::MAX);
            w.step(input, Some(&mut log));
        }
        for &input in real {
            oracle.step(input, None);
        }
        assert_eq!(spec[..first], real[..first]);
        let (taint, _) = rollback(&mut w, &snaps, &log, seed, first, real);
        assert!(w.digest() == oracle.digest(), "replayed {taint:#x}");
        taint
    }

    #[test]
    fn o12_awake_complete_and_union_taint_match_oracle_on_phantom_contact() {
        // Player 0 touches player 1 and then slot 2, only in the speculative ticks
        assert_eq!(check_rollback(CoopWorld::new(), &[[3, 0]; 4], &[[-4, 0]; 4], 0b1, 0), 0b111);
    }

    #[test]
    fn o12_contact_that_only_the_right_inputs_make_is_replayed() {
        let mut start = CoopWorld::new();
        start.t2_pos[0] = -40;
        for (real, taint) in [([0, 0], 0b1), ([2, 0], 0b1), ([9, 0], 0b11)] {
            assert_eq!(check_rollback(start, &[[-20, 0]; 6], &[real; 6], 0b1, 0) & 0b11, taint, "{real:?}");
        }
    }

    #[test]
    fn o12_taint_passes_down_a_chain_and_reaches_slots_20_and_63() {
        let mut start = CoopWorld::new();
        start.t2_pos = std::array::from_fn(|i| i as i32 * 1_000);
        // 0 touches 20, 20 touches 63, each only once the one before was hit
        start.t2_pos[20] = 47;
        start.t2_vel[20] = 0;
        start.t2_pos[63] = 38;
        start.t2_vel[63] = 0;
        let taint = check_rollback(start, &[[-20, 0]; 6], &[[4, 0]; 6], 0b1, 0);
        assert_ne!(taint & 1 << 20, 0);
        assert_ne!(taint & 1 << 63, 0);
        assert_eq!(taint.count_ones(), 3);
    }

    #[test]
    fn o12_a_body_woken_by_a_wrong_input_sleeps_again() {
        let start = CoopWorld::new();
        for first in 0..4usize {
            // The wrong shove comes at tick `first`; before it both runs are the same
            let mut spec = [[0, 0]; 6];
            spec[first..].fill([3, 0]);
            check_rollback(start, &spec, &[[0, 0]; 6], 0b1, first);
        }
        // Woken by a right input before the wrong one: it stays awake
        let real = [[3, 0], [3, 0], [-4, 0], [-4, 0]];
        check_rollback(start, &[[3, 0]; 4], &real, 0b1, 2);
        let mut w = start;
        w.step([3, 0], None);
        assert!(w.is_awake(O12_BOULDER) && !start.is_awake(O12_BOULDER));
    }

    #[test]
    fn o12_rollback_matches_the_oracle_on_random_crowds() {
        let mut rng = SplitMix64::new(0x1212_0015);
        let mut widest = 0;
        for _ in 0..400 {
            let mut start = CoopWorld::new();
            for i in 0..O12_TIER2_ACTORS {
                start.t2_pos[i] = (rng.next_u32() % 900) as i32;
                start.t2_vel[i] = (rng.next_u32() % 7) as i32 - 3;
            }
            let mut inputs = || -> [[i32; 2]; 6] {
                std::array::from_fn(|_| [(rng.next_u32() % 17) as i32 - 8, (rng.next_u32() % 17) as i32 - 8])
            };
            let (spec, real) = (inputs(), inputs());
            widest = widest.max(check_rollback(start, &spec, &real, 0b11, 0).count_ones());
        }
        assert!(widest > 20, "a dense crowd spreads the taint, got {widest}");
    }

    #[test]
    fn o12_snapshot_holds_and_restores_exactly_its_masks() {
        let mut w = CoopWorld::new();
        w.step([3, 1], None); // wakes the boulder
        let mask = 1 << 0 | 1 << 20 | 1u64 << 63;
        let mut snap = DeltaSnapshotV2::default();
        snap.capture(1, &w, mask);
        assert_eq!(snap.bytes(), 40 + (13 + 3) * 9);
        let saved = w;
        w.step([-4, 2], None);
        let moved = w;
        snap.restore_bodies(&mut w, &[]);
        snap.restore_actors(&mut w, mask & !1);
        for i in 0..O12_TIER2_ACTORS {
            let from = if i == 20 || i == 63 { &saved } else { &moved };
            assert_eq!((w.t2_pos[i], w.t2_vel[i]), (from.t2_pos[i], from.t2_vel[i]), "actor {i}");
        }
        assert_eq!((w.jolt_pos, w.jolt_vel, w.jolt_awake_mask), (saved.jolt_pos, saved.jolt_vel, saved.jolt_awake_mask));
        // The worst case is all 128 bodies awake and all 64 actors
        w.jolt_awake_mask = [u64::MAX; 2];
        snap.capture(2, &w, u64::MAX);
        assert_eq!(snap.bytes(), SNAPSHOT_WORST_BYTES);
    }

    // --- O13 Tests ---
    #[test]
    fn o13_cuts_match_complete_rescans_across_rewrites_and_replacements() {
        let mut rng = SplitMix64::new(0x13c0_ffee);
        let mut oracle = vec![[0u8; 65]; O13_TOTAL_SUBCHUNKS];
        let mut page = rejoin_page::Page::new(oracle.clone());
        let mut stale = [true; O13_TOTAL_SUBCHUNKS];
        assert!(page.edit(usize::MAX).is_none() && page.edit(512).is_none());
        for round in 0..256 {
            if round == 128 {
                oracle.reverse();
                page = rejoin_page::Page::new(oracle.clone());
                stale.fill(true);
            }
            let writes = [0, 1, 2, 31, 32, 33, 512, 1024][round % 8];
            for j in 0..writes {
                let i = if writes == 512 { j } else { rng.next_u32() as usize % oracle.len() };
                let at = rng.next_u32() as usize % 65;
                let change = rng.next_u32() as u8;
                page.edit(i).unwrap()[at] ^= change;
                if j % 3 == 0 {
                    page.edit(i).unwrap()[at] ^= change;
                } else {
                    oracle[i][at] ^= change;
                }
                stale[i] = true;
            }
            let (data, digests, refreshed) = page.cut();
            assert_eq!(data, oracle);
            assert_eq!(refreshed, stale.iter().filter(|&&yes| yes).count());
            for (i, bytes) in oracle.iter().enumerate() {
                assert_eq!(digests[i], rejoin_leaf(i, bytes));
            }
            assert_eq!(page.cut().2, 0);
            stale.fill(false);
        }
    }

    #[test]
    fn o13_rebuild_checks_the_base_extent_and_entire_leaf_before_use() {
        let mut rng = SplitMix64::new(0x1300_f00d);
        let mut encoded = Vec::with_capacity(4_128);
        let mut scratch = [0u8; 4_096];
        for n in [1usize, 3, 127, 128, 129, 256, 512, 513, 4095, 4096] {
            for mode in 0..4 {
                let base = vec![if n == 513 { 0 } else { 91 }; n];
                let mut host = base.clone();
                for (i, byte) in host.iter_mut().enumerate() {
                    *byte ^= match mode {
                        0 => 0, 1 => 42, 2 if i % 131 < 3 => 7, _ => rng.next_u32() as u8,
                    };
                }
                let want = rejoin_leaf(511, &host);
                encode_xor_rle(&base, &host, &mut encoded);
                assert!(encoded.len() <= n + n.div_ceil(128));
                assert_eq!(rebuild_rejoin_leaf(511, &base, &encoded, &want, &mut scratch), Some(want));
                assert_eq!(scratch[..n], host);
                let mut guest = base.clone();
                guest[0] ^= 1;
                assert_eq!(rebuild_rejoin_leaf(511, &guest, &encoded, &want, &mut scratch), None);
                assert_eq!(rebuild_rejoin_leaf(510, &base, &encoded, &want, &mut scratch), None);
                assert_eq!(rebuild_rejoin_leaf(512, &base, &encoded, &want, &mut scratch), None);
                let mut wrong = want;
                wrong[31] ^= 1;
                assert_eq!(rebuild_rejoin_leaf(511, &base, &encoded, &wrong, &mut scratch), None);
                assert_eq!(rebuild_rejoin_leaf(511, &base, &encoded, &want, &mut scratch[..n-1]), None);
                assert_eq!(rebuild_rejoin_leaf(511, &base, &encoded[..encoded.len()-1], &want, &mut scratch), None);
                assert_eq!(rebuild_rejoin_leaf(511, &base, &[], &rejoin_leaf(511, &[]), &mut scratch), None);
            }
        }
        assert_eq!(encoded.capacity(), 4_128);
    }

    #[test]
    fn o13_dirty_stripe_v3_clear_rollback_only_preserves_coarse_save_8k() {
        let mut d = DirtyStripeTrackerV3Da::new();
        d.mark_stripe(16);
        d.mark_stripe(320);
        d.mark_stripe(28_100);
        assert_eq!(d.count_save_dirty(), 3);
        let _ = d.clear_rollback_only();
        assert_eq!(d.exact_mark_count, 0);
        assert_eq!(d.count_save_dirty(), 3); // coarse_save_8k 100% preserved!
        let mut cap = [0u64; 64]; d.cut_save(&mut cap);
        assert_eq!(d.count_save_dirty(), 0);
    }

    const FIRST: ReceiptKey = ReceiptKey { run: 5, epoch: 7, tick: 0 };

    fn words(ring: &mut ColumnarReceiptRingV2, tick: u64, confirmed: bool, count: usize) -> bool {
        ring.append(ring.key(tick), confirmed, &vec![(ReceiptLane::Meta, &b"test"[..]); count])
    }

    #[test]
    fn o13_receipt_ring_v2_8_ticks_cancels_speculative_preserves_confirmed() {
        let mut ring = ColumnarReceiptRingV2::new(FIRST, false, 1);
        for t in 0..8 { assert!(words(&mut ring, t, t < 4, 12)); }
        assert!(!words(&mut ring, 8, false, 1)); // exact 8-tick cap
        assert_eq!(ring.cancel_speculative(), 4);
        assert_eq!((ring.conf_head, ring.conf_tail, ring.spec_tail), (0, 4, 4));
        assert_eq!(ring.headers.used, 48);
        assert_eq!(ring.lanes[3].used, 192);
    }

    #[test]
    fn o13_receipt_ring_wraparound_and_dirty_stripe_overflow_guard() {
        let mut ring = ColumnarReceiptRingV2::new(FIRST, false, 1);
        // Push and release > 100 ticks so the 22,528 B metadata lane wraps.
        for t in 0..120u64 {
            assert!(words(&mut ring, t, true, 60));
            assert_eq!(ring.publish([1; 4]), [Some(ring.key(t)), None, None, None]);
            assert!(ring.acknowledge(ring.key(t), 0));
        }
        assert_eq!((ring.headers.used, ring.lanes[3].used), (0, 0));
        assert_eq!(ring.lanes[3].head, (120 * 60 * 4) % 22_528);
        assert!(!words(&mut ring, 120, true, 513));

        // Stripes past the 65,536 of the 32 MiB save mark no page: this tick needs lockstep, the save is full
        for stripe in [65_536, 70_000, u32::MAX] {
            let mut d = DirtyStripeTrackerV3Da::new();
            d.mark_stripe(stripe);
            assert_eq!((d.high_rb_overflow, d.save_overflow, d.count_save_dirty()), (1, 1, 0));
            assert!(d.cut_save(&mut [0; 64]) && !d.cut_save(&mut [0; 64]));
        }
    }

    #[test]
    fn o13_receipt_ring_cursors_wrap() {
        // Slot counters pass 2^32 while the logical ticks remain contiguous.
        let run = |start: u32| {
            let mut ring = ColumnarReceiptRingV2::new(FIRST, false, 1);
            (ring.conf_head, ring.published, ring.conf_tail, ring.spec_tail) = (start, start, start, start);
            let mut log = Vec::new();
            for round in 0..4u64 {
                for t in 0..8 {
                    log.push(u32::from(words(&mut ring, round * 5 + t, t < 2, 3)));
                }
                log.push(u32::from(words(&mut ring, round * 5 + 8, false, 1)));
                log.push(ring.confirm_through(ring.key(round * 5 + 4)));
                log.push(ring.cancel_speculative());
                for _ in 0..2 {
                    for k in ring.publish([1; 4]).into_iter().flatten() {
                        log.push(k.tick as u32);
                        assert!(ring.acknowledge(k, 0));
                    }
                }
                log.push((ring.headers.used + ring.lanes[3].used) as u32);
            }
            assert_eq!([ring.conf_head, ring.published, ring.conf_tail, ring.spec_tail], [start.wrapping_add(4 * 5); 4]);
            log
        };
        let fresh = run(0);
        assert_eq!(fresh[..17], [1, 1, 1, 1, 1, 1, 1, 1, 0, 3, 3, 0, 1, 2, 3, 4, 0]);
        for start in u32::MAX - 24..=u32::MAX { assert_eq!(run(start), fresh, "from {start}"); }
    }

    #[test]
    fn o13_receipts_are_confirmed_only_on_request() {
        let mut ring = ColumnarReceiptRingV2::new(ReceiptKey { tick: 10, ..FIRST }, false, 1);
        assert!(words(&mut ring, 10, false, 3) && words(&mut ring, 11, false, 2));
        assert!(!words(&mut ring, 12, true, 1), "it would confirm ticks 10 and 11");
        assert_eq!((ring.conf_tail, ring.spec_tail, ring.headers.used), (0, 2, 5));
        assert_eq!(ring.confirm_through(ring.key(9)), 0);
        assert_eq!(ring.publish([1; 4]), [None; 4]);
        let before = ring.clone();
        assert_eq!(ring.confirm_through(ring.key(10)), 1);
        assert_eq!((&ring.table, &ring.streams), (&before.table, &before.streams));
        assert_eq!(ring.publish([1; 4]), [Some(ring.key(10)), None, None, None]);
        assert_eq!(ring.cancel_speculative(), 1);
        assert!(words(&mut ring, 11, true, 1));
        assert_eq!(ring.publish([1; 4]), [Some(ring.key(11)), None, None, None]);
        for t in [10, 11] { assert!(ring.acknowledge(ring.key(t), 0)); }
        assert_eq!((ring.headers.used, ring.lanes[3].used), (0, 0));
    }

    #[test]
    fn o13_header_481_is_atomic_and_480_at_nonzero_head_is_full() {
        let mut ring = ColumnarReceiptRingV2::new(FIRST, false, 1);
        assert_eq!(size_of_val(&ring.table), 2048);
        assert!(words(&mut ring, 0, true, 479));
        ring.publish([1; 4]);
        assert!(ring.acknowledge(FIRST, 0));
        let before = ring.clone();
        assert!(!words(&mut ring, 1, false, 481));
        assert_eq!(ring, before);
        assert!(words(&mut ring, 1, false, 480));
        assert_eq!(ring.cancel_speculative(), 1);
        assert!(words(&mut ring, 1, false, 480));
        let full = ring.clone();
        assert!(!words(&mut ring, 2, false, 1));
        assert_eq!(ring, full);
        assert_eq!(ring.confirm_through(ring.key(1)), 1);
        assert_eq!(ring.publish([1; 4])[0], Some(ring.key(1)));
        for i in 0..480 {
            assert_eq!(ring.row(ring.key(1), 0, i), Some((ReceiptLane::Meta, &b"test"[..], &[][..])));
        }
        assert!(ring.acknowledge(ring.key(1), 0));
        assert_eq!((ring.headers.used, ring.headers.head), (0, 479));

        // Every possible split, including two different empty-tick cases,
        // at a nonzero header head. Both the byte and header cursors wrap.
        let lanes = [ReceiptLane::Cue, ReceiptLane::Combat, ReceiptLane::Foley, ReceiptLane::Meta];
        let rows: [_; 480] = std::array::from_fn(|i| (lanes[i % 4], &b"ABCD"[..i % 4 + 1]));
        for take in 0..=480 {
            let a = ring.key(2 + 2 * take as u64);
            let b = ring.key(a.tick + 1);
            assert!(ring.append(a, false, &rows[..take]));
            assert!(ring.append(b, false, &rows[take..]));
            assert_eq!(ring.confirm_through(a), 1);
            let counts = |runs: &[(ReceiptLane, &[u8])]| {
                let mut totals = [0; 4];
                for &(lane, bytes) in runs { totals[lane as usize] += bytes.len(); }
                totals
            };
            assert_eq!(ring.lanes.map(|x| x.confirmed), counts(&rows[..take]));
            assert_eq!(ring.confirm_through(b), 1);
            assert_eq!(ring.publish([1; 4]), [Some(a), Some(b), None, None]);
            assert_eq!(ring.acknowledge(a, 0), take != 0);
            assert_eq!(ring.lanes.map(|x| x.used), counts(&rows[take..]));
            assert_eq!(ring.acknowledge(b, 0), take != 480);
            assert_eq!((ring.headers.used, ring.headers.head), (0, 479));
        }
    }

    #[test]
    fn o13_full_width_frontiers_no_gaps_replays_or_foreign_epochs() {
        let t = u64::from(u32::MAX);
        let mut ring = ColumnarReceiptRingV2::new(ReceiptKey { tick: t, ..FIRST }, false, 1);
        assert!(words(&mut ring, t, false, 1));
        for bad in [ring.key(t), ring.key(0), ring.key(t + 2),
            ReceiptKey { run: 6, ..ring.key(t + 1) }, ReceiptKey { epoch: 6, ..ring.key(t + 1) }]
        {
            assert!(!ring.append(bad, false, &[]));
        }
        assert!(words(&mut ring, t + 1, false, 1));
        assert_eq!(ring.confirm_through(ReceiptKey { epoch: 6, ..ring.key(t + 1) }), 0);
        assert_eq!(ring.confirm_through(ring.key(t)), 1);
        assert_eq!(ring.confirm_through(ring.key(t)), 0);
        assert_eq!(ring.publish([1; 4]), [Some(ring.key(t)), None, None, None]);
        assert!(ring.acknowledge(ring.key(t), 0));
        assert!(!words(&mut ring, t, true, 1));
        assert_eq!(ring.confirm_through(ring.key(t + 1)), 1);
        let mut end = ColumnarReceiptRingV2::new(ReceiptKey { tick: u64::MAX, ..FIRST }, false, 1);
        assert!(words(&mut end, u64::MAX, false, 0));
        assert_eq!(end.cancel_speculative(), 1);
        assert!(words(&mut end, u64::MAX, true, 0));
        assert_eq!(end.publish([0; 4])[0], Some(end.key(u64::MAX)));
        assert!(!words(&mut end, 0, true, 1));
    }

    #[test]
    fn o13_four_peak_ticks_pins_wrap_and_private_suffix() {
        use ReceiptLane::*;
        for desktop in [false, true] {
            let mut r = ColumnarReceiptRingV2::new(FIRST, desktop, 0b101);
            assert_eq!(size_of::<ReceiptTable>() + r.streams.iter().map(|s| s.len()).sum::<usize>(),
                       if desktop { 128 * 1024 } else { 96 * 1024 });
            let peaks = [13_856, if desktop { 4_608 } else { 576 }, 512, 5_120];
            let data = peaks.map(|len| (0..len).map(|n| (n % 251) as u8).collect::<Vec<_>>());
            let rows = [Cue, Combat, Foley, Meta].map(|l| (l, data[l as usize].as_slice()));
            for t in 0..4 { assert!(r.append(r.key(t), false, &rows)); }
            assert!(!r.append(r.key(4), false, &[]), "even empty predictions require peak reservation");
            assert_eq!(r.confirm_through(r.key(1)), 2);
            assert_eq!(r.publish([1, 5, 5, 5]), [None; 4], "blocked predecessor");
            assert_eq!(r.publish([5; 4]), [Some(FIRST), Some(r.key(1)), None, None]);
            assert_eq!(r.publish([5; 4]), [None; 4]);
            assert_eq!(r.row(r.key(2), 0, 0), None);
            for key in [ReceiptKey { run: 4, ..FIRST }, ReceiptKey { epoch: 4, ..FIRST }, r.key(2)] {
                assert!(!r.acknowledge(key, 0));
            }
            assert!(!r.acknowledge(FIRST, 16));
            assert!(r.acknowledge(r.key(1), 2) && r.acknowledge(r.key(1), 0));
            assert!(r.acknowledge(FIRST, 0) && !r.acknowledge(FIRST, 0));
            assert_eq!(r.row(FIRST, 0, 0), None);
            assert!(!r.append(r.key(4), false, &rows), "oldest still pinned");
            assert_eq!(r.cancel_speculative(), 2);
            for t in 2..4 { assert!(r.append(r.key(t), false, &rows)); }
            assert_eq!(r.row(FIRST, 2, 0).unwrap().1, data[0]);
            assert!(r.acknowledge(FIRST, 2));
            assert_eq!(r.conf_head, 2);
            for t in 4..6 { assert!(r.append(r.key(t), false, &rows)); }
            assert_eq!(r.confirm_through(r.key(5)), 4);
            for key in r.publish([5; 4]).map(Option::unwrap) {
                for (i, &(lane, bytes)) in rows.iter().enumerate() {
                    let (got, a, b) = r.row(key, 2, i).unwrap();
                    assert_eq!(got, lane);
                    assert_eq!([a, b].concat(), bytes);
                    if key.tick == 4 && matches!(lane, Cue | Meta) { assert!(!b.is_empty()); }
                }
                for reader in [2, 0] { assert!(r.acknowledge(key, reader)); }
            }
            assert!(r.lanes.iter().all(|c| c.used == 0 && c.confirmed == 0));
            for (lane, data) in rows {
                let too_big = vec![0; data.len() + 1];
                let before = r.clone();
                assert!(!r.append(r.key(6), true, &[(Meta, b"x"), (lane, &too_big)]));
                assert_eq!(r, before);
            }
        }
    }

    #[test]
    fn o13_empty_spans_advance_once_without_new_execution() {
        let mut r = ColumnarReceiptRingV2::new(FIRST, true, 3);
        for t in 0..8 { assert!(r.append(r.key(t), false, &[])); }
        assert_eq!(r.confirm_through(r.key(7)), 8);
        for base in [0, 4] {
            assert_eq!(r.publish([0; 4]), std::array::from_fn(|i| Some(r.key(base + i as u64))));
            assert_eq!(u64::from(r.conf_head), base + 4);
        }
        assert_eq!(r.publish([3; 4]), [None; 4]);
    }

    #[test]
    fn o13_four_lanes_match_owning_fifo_across_rollback_and_reader_interleavings() {
        use std::collections::VecDeque;
        use ReceiptLane::*;
        struct Tick {
            key: ReceiptKey,
            confirmed: bool,
            pending: Option<u16>,
            rows: Vec<(ReceiptLane, Vec<u8>)>,
        }
        let mut rng = SplitMix64::new(0x70_13_60);
        for desktop in [true, false] {
            let caps = [65536, if desktop { 32768 } else { 4096 }, if desktop { 8192 } else { 4096 }, 22528];
            let peaks = [13856, if desktop { 4608 } else { 576 }, 512, 5120];
            let mut next = u64::from(u32::MAX) - 50;
            let mut ring = ColumnarReceiptRingV2::new(ReceiptKey { tick: next, ..FIRST }, desktop, 3);
            let mut q = VecDeque::<Tick>::new();
            let mut delivered = 0;
            for _ in 0..20_000 {
                let mut occupied = [0; 4];
                let mut confirmed = [0; 4];
                let mut confirmed_headers = 0;
                let mut headers = 0;
                for item in &q {
                    for (lane, data) in &item.rows {
                        occupied[*lane as usize] += data.len();
                        if item.confirmed { confirmed[*lane as usize] += data.len(); }
                    }
                    if item.confirmed { confirmed_headers += item.rows.len(); }
                    headers += item.rows.len();
                }
                assert_eq!(ring.lanes.map(|c| c.used), occupied);
                assert_eq!(ring.lanes.map(|c| c.confirmed), confirmed);
                assert_eq!(ring.headers.confirmed, confirmed_headers);
                assert_eq!(ring.headers.used, headers);
                assert_eq!(ring.next_tick, Some(next));
                assert_eq!(ring.spec_tail.wrapping_sub(ring.conf_head) as usize, q.len());
                match rng.next_u32() % 10 {
                    0..=3 => {
                        let key = ReceiptKey { tick: next, ..FIRST };
                        let confirmed = rng.next_u32() % 4 == 0;
                        let mut rows = Vec::new();
                        let mut fits = q.len() < 8 && (!confirmed || q.iter().all(|x| x.confirmed));
                        for (i, lane) in [Cue, Combat, Foley, Meta].into_iter().enumerate() {
                            let n = if rng.next_u32() % 3 == 0 { 0 } else { rng.next_u32() as usize % peaks[i] + 1 };
                            fits &= occupied[i] + if confirmed { n } else { peaks[i] } <= caps[i];
                            if n != 0 { rows.push((lane, vec![rng.next_u32() as u8; n])); }
                        }
                        let src: Vec<_> = rows.iter().map(|(l, data)| (*l, data.as_slice())).collect();
                        assert_eq!(ring.append(key, confirmed, &src), fits);
                        if fits {
                            q.push_back(Tick { key, confirmed, pending: None, rows });
                            next += 1;
                        }
                    }
                    4 => {
                        let mut count = 0;
                        while q.back().is_some_and(|x| !x.confirmed) {
                            next = q.pop_back().unwrap().key.tick;
                            count += 1;
                        }
                        assert_eq!(ring.cancel_speculative(), count);
                    }
                    5 => {
                        let tick = next - u64::from(rng.next_u32() % 4);
                        let mut count = 0;
                        for t in &mut q {
                            if !t.confirmed && t.key.tick <= tick { t.confirmed = true; count += 1; }
                        }
                        assert_eq!(ring.confirm_through(ReceiptKey { tick, ..FIRST }), count);
                    }
                    6 | 7 => {
                        let ready = std::array::from_fn(|_| (rng.next_u32() % 8) as u16 | 1);
                        let mut expected = [None; 4];
                        for (i, t) in q.iter_mut().filter(|t| t.pending.is_none()).take(4).enumerate() {
                            if !t.confirmed || !t.rows.is_empty() && ready[i] & 3 != 3 { break; }
                            expected[i] = Some(t.key);
                            t.pending = Some(if t.rows.is_empty() { 0 } else { 3 });
                            delivered += 1;
                        }
                        assert_eq!(ring.publish(ready), expected);
                    }
                    _ => {
                        let candidates: Vec<_> = q.iter_mut().filter(|t| t.pending.unwrap_or(0) != 0).collect();
                        let len = candidates.len();
                        if len > 0 {
                            let t = candidates.into_iter().nth(rng.next_u32() as usize % len).unwrap();
                            let mask = t.pending.unwrap();
                            let reader = if mask == 3 { (rng.next_u32() & 1) as u8 } else { mask.trailing_zeros() as u8 };
                            for (i, (lane, data)) in t.rows.iter().enumerate() {
                                let (actual, a, b) = ring.row(t.key, reader, i).unwrap();
                                assert_eq!(actual, *lane);
                                assert!(a.iter().chain(b).eq(data));
                            }
                            t.pending = Some(mask & !(1 << reader));
                            assert!(ring.acknowledge(t.key, reader));
                            assert!(!ring.acknowledge(t.key, reader));
                        }
                    }
                }
                while q.front().is_some_and(|x| x.pending == Some(0)) { q.pop_front(); }
            }
            assert!(delivered > 1000);
        }
    }

    /// Save cut, failed save, overflow of the high stripes, field offsets.
    macro_rules! dirty_tracker_checks {
        ($name:ident, $tracker:ty, $save_words:literal, $high:literal, $offsets:expr) => {
            #[test]
            fn $name() {
                use std::mem::offset_of;
                let mut d = <$tracker>::new();
                d.mark_stripe(16);
                let mut cut = [0u64; $save_words];
                assert!(!d.cut_save(&mut cut));
                assert_eq!((cut[0], d.count_save_dirty()), (0b10, 0));
                // A write between the cut and the ACK stays dirty for the next save
                d.mark_stripe(17);
                assert!(d.is_coarse_dirty(16));
                d.mark_stripe(40);
                // The save failed: its page comes back beside the new ones, and so does a full save
                d.restore_save(&cut, true);
                assert_eq!((d.coarse_save_8k[0], d.save_overflow), (0b110, 1));

                let mut d = <$tracker>::new();
                let first = <$tracker>::L0_STRIPES as u32;
                for i in 0..$high {
                    d.mark_stripe(first + i);
                    d.mark_stripe(first + i);
                }
                assert_eq!((d.high_rb_len, d.high_rb_overflow, d.count_exact_rb_stripes()), ($high, 0, $high));
                d.mark_stripe(first + $high);
                assert_eq!((d.high_rb_len, d.high_rb_overflow, d.save_overflow), ($high, 1, 0));
                assert!(d.is_coarse_dirty(first + $high), "the save still knows its page");
                d.mark_stripe(<$tracker>::STRIPES as u32 - 1);
                assert_eq!(d.save_overflow, 0);
                d.mark_stripe(<$tracker>::STRIPES as u32);
                assert_eq!(d.save_overflow, 1);
                d.clear_rollback_only();
                assert_eq!((d.high_rb_len, d.high_rb_overflow, d.save_overflow), (0, 0, 1));
                assert_eq!(
                    [
                        offset_of!($tracker, coarse_save_8k),
                        offset_of!($tracker, rb_l1_summary),
                        offset_of!($tracker, high_rb_stripes),
                        offset_of!($tracker, high_rb_len),
                        offset_of!($tracker, exact_mark_count),
                    ],
                    $offsets
                );
            }
        };
    }
    dirty_tracker_checks!(o13_dirty_tracker_da_save_cut_and_overflow, DirtyStripeTrackerV3Da, 64, 32, [3_456, 3_968, 4_024, 4_088, 4_092]);
    dirty_tracker_checks!(o13_dirty_tracker_ml_save_cut_and_overflow, DirtyStripeTrackerV3Ml, 16, 8, [832, 960, 976, 992, 996]);

    #[test]
    fn o13_zip_bomb_rejected() {
        let bomb = [0xFFu8, 0x00, 0xFF, 0x00];
        let mut out = [0u8; 256];
        assert!(decode_bounded_rle(&bomb, &mut out, 128).is_err());
        // A good first token before a bad one: nothing is written
        for bad in [&[0x81u8, 7, 0x80][..], &[0x81, 7, 0x01, 9], &[0x00, 7, 0xFF, 7, 0x80, 7]] {
            assert!(decode_bounded_rle(bad, &mut out, 128).is_err(), "{bad:?}");
            assert_eq!(out, [0; 256]);
        }
        assert_eq!(decode_bounded_rle(&[0x81, 7, 0x01, 8, 9], &mut out, 4), Ok(4));
        assert_eq!(out[..5], [7, 7, 8, 9, 0]);
    }

    #[test]
    fn o13_a_cut_slot_file_or_pack_never_blocks_the_other_slot() {
        let (old, new) = ([1u8; SAVE_PAYLOAD_BYTES], [2u8; SAVE_PAYLOAD_BYTES]);
        let mut power = Power { events_left: None };
        let mut store = SaveStore::new(7, &old, 1);
        store.commit(&new, false, &mut power).unwrap();
        store.settle(&mut power).unwrap();
        let whole = store.after_cut(0); // slot 0 has save 2, slot 1 save 3
        assert_eq!(whole.recover(7), Recovery::Committed(3, &new));
        for len in [0, 7, 8, 39, 40, SLOT_BYTES - 1, SLOT_BYTES + 1] {
            let cut = |slot: usize| {
                let mut disk = whole.clone();
                disk.slots[slot].resize(len, 0);
                disk
            };
            assert_eq!(read_slot(&cut(0).slots[0]), None, "{len}");
            assert_eq!(cut(0).recover(7), Recovery::Committed(3, &new), "{len}");
            // Save 3 comes from its pack, and without it slot 0 may still be read
            let mut disk = cut(1);
            assert_eq!(disk.recover(7), Recovery::Committed(3, &new), "{len}");
            disk.pack.clear();
            assert_eq!(disk.recover(7), Recovery::Unresolved(Some((2, &old))), "{len}");
        }
        // An image that proves its own bytes but has another length than a slot
        for len in [0, SAVE_PAYLOAD_BYTES - 1, SAVE_PAYLOAD_BYTES + 1] {
            assert_eq!(read_slot(&slot_image(9, &vec![3; len])), None, "{len}");
        }
        // A pack of another length, or with another magic or transaction, whose digest the record names
        let r = *whole.records(7, WAL_DONE).first().unwrap();
        let named = |pack: Vec<u8>| {
            let r = WalCommit256 { pack_digest: blake3_256(&pack), ..r };
            DiskImage { pack, ..whole.clone() }.pack_payload(&r).map(<[u8]>::to_vec)
        };
        assert_eq!(named(whole.pack.clone()).as_deref(), Some(&new[..]));
        for len in [0, 15, PACK_HEAD_BYTES - 1, PACK_HEAD_BYTES, PACK_HEAD_BYTES + 39, whole.pack.len() - 1, whole.pack.len() + 1] {
            let mut pack = whole.pack.clone();
            pack.resize(len, 0);
            assert_eq!(named(pack), None, "{len}");
        }
        for at in [0, 8, 15] {
            let mut pack = whole.pack.clone();
            pack[at] ^= 1;
            assert_eq!(named(pack), None, "byte {at}");
        }
    }

    #[test]
    fn o13_a_power_cut_anywhere_leaves_the_old_or_the_new_save() {
        // 16 choices of the 4 pack sectors, the record, 7 more of the 3 slot sectors, 3 more of the 2 sectors of
        // the Continue file, its record; a new pack can also be lost
        let (reused, new_file) = (crash_every_point(false).unwrap(), crash_every_point(true).unwrap());
        assert_eq!(reused.len(), 16 + 1 + 7 + 3 + 1);
        assert_eq!(new_file.len(), 16 + 1 + 7 + 3 + 1 + 1);
        // From the whole new pack on the images are the same: 1 before the record, 12 after it
        assert_eq!(reused.union(&new_file).count(), 44);
        let (old, new) = ([1u8; SAVE_PAYLOAD_BYTES], [2u8; SAVE_PAYLOAD_BYTES]);
        let on = || Power { events_left: None };
        let mut store = SaveStore::new(7, &old, 1);
        // Flushes: the events that are not sector writes. Pack 4 sectors, record 1, slot 3.
        for (new_pack_file, events) in [(false, 4 + 1 + 2), (true, 4 + 1 + 3)] {
            let mut power = Power { events_left: Some(events) };
            assert!(store.clone().commit(&new, new_pack_file, &mut power).is_ok());
            assert_eq!(power.events_left, Some(0));
            let mut power = Power { events_left: Some(events - 1) };
            assert_eq!(store.clone().commit(&new, new_pack_file, &mut power), Err(PowerFailed));
        }
        // Between the journal flush and the slot write, the save comes from the pack
        store.commit(&new, false, &mut on()).unwrap();
        assert_eq!(read_slot(&store.slots[1].durable).unwrap().0, 1);
        assert_eq!(store.after_cut(0).recover(7), Recovery::Committed(3, &new));
        assert_eq!(store.after_cut(0).recover(8), Recovery::Unresolved(Some((2, &old))), "a record of another store");
        // A lost journal after the slot copy does not take the save back, but the save may only be read
        let mut settled = store.clone();
        settled.settle(&mut on()).unwrap();
        let mut disk = settled.after_cut(0);
        disk.wal.fill(0);
        assert_eq!(disk.recover(7), Recovery::Unresolved(Some((3, &new))));
        // Many saves go round the journal
        for g in 4..30u8 {
            store.settle(&mut on()).unwrap();
            store.commit(&[g; SAVE_PAYLOAD_BYTES], g % 3 == 0, &mut on()).unwrap();
            assert_eq!(store.after_cut(0).recover(7), Recovery::Committed(g.into(), &[g; SAVE_PAYLOAD_BYTES]));
        }
    }

    #[test]
    fn o13_writing_the_continue_file_again_never_reaches_the_commit_record() {
        let (save, next) = ([5u8; SAVE_PAYLOAD_BYTES], [6u8; SAVE_PAYLOAD_BYTES]);
        let table = |n: usize| [n as u8; CRASH_TABLE_BYTES];
        // The third save has its two records in the middle of the journal, the fourth at its end
        for saves in 2..=4 {
            let mut store = SaveStore::new(7, &save, CRASH_TABLE_BYTES);
            let mut on = Power { events_left: None };
            for _ in 2..saves {
                store.commit(&save, false, &mut on).unwrap();
                store.settle(&mut on).unwrap();
            }
            for n in 1..=2 * WAL_RECORDS + 1 {
                for events in 0.. {
                    let mut cut = store.clone();
                    let done = cut.prepare_continue(&table(n), &table(n), &mut Power { events_left: Some(events) }).is_ok();
                    for kept in 0..32 {
                        let disk = cut.after_cut(kept);
                        assert_eq!(disk.recover(7), Recovery::Committed(saves, &save), "write {n}, cut after {events}");
                        match disk.prepared_continue(7, &O13_PROFILE) {
                            Some(got) => assert!(got == table(n) || !done && n > 1 && got == table(n - 1)),
                            None => assert!(!done),
                        }
                    }
                    if done {
                        break;
                    }
                }
                store.prepare_continue(&table(n), &table(n), &mut on).unwrap();
            }
            // The next save, cut at every point
            for events in 0.. {
                let mut cut = store.clone();
                let done = cut.commit(&next, false, &mut Power { events_left: Some(events) }).is_ok();
                for kept in 0..32 {
                    let disk = cut.after_cut(kept);
                    let new = disk.recover(7) == Recovery::Committed(saves + 1, &next);
                    assert!(new || !done && disk.recover(7) == Recovery::Committed(saves, &save), "cut after {events}");
                }
                if done {
                    break;
                }
            }
        }
    }

    #[test]
    fn o13_recovery_never_goes_back_a_generation() {
        let payload = |g: u8| [g; SAVE_PAYLOAD_BYTES];
        let mut power = Power { events_left: None };
        let mut store = SaveStore::new(7, &payload(2), 1);
        for g in 3..=9u8 {
            store.commit(&payload(g), false, &mut power).unwrap();
            store.settle(&mut power).unwrap();
        }
        let pack_9 = store.after_cut(0).pack;
        store.commit(&payload(10), false, &mut power).unwrap();
        let committed = store.after_cut(0);
        store.settle(&mut power).unwrap();

        // Pack 10 is collected after its slot copy, and pack 9 is left over or nothing is
        for pack in [pack_9.clone(), Vec::new()] {
            let disk = DiskImage { pack, ..store.after_cut(0) };
            assert_eq!(disk.recover(7), Recovery::Committed(10, &payload(10)));
        }
        // Pack 10 is lost before its slot copy: save 9 is no normal load, even with its own pack and record
        assert_eq!(committed.recover(7), Recovery::Committed(10, &payload(10)));
        for pack in [pack_9.clone(), Vec::new()] {
            let disk = DiskImage { pack, ..committed.clone() };
            assert_eq!(disk.recover(7), Recovery::Unresolved(Some((9, &payload(9)))));
            assert_eq!(disk.prepared_continue(7, &O13_PROFILE), None);
        }
        // Slot 10 is newer than the last record, with and without the pack of that record
        for pack in [pack_9, Vec::new()] {
            let mut disk = DiskImage { pack, ..store.after_cut(0) };
            disk.wal[2 * 9 % WAL_RECORDS * 256] ^= 1; // the tenth DONE record
            assert_eq!(disk.records(7, WAL_DONE)[0].tx_id, 9);
            assert_eq!(disk.recover(7), Recovery::Unresolved(Some((10, &payload(10)))));
        }
        // A record without its pack or any slot is no empty store
        let mut disk = DiskImage { pack: Vec::new(), ..store.after_cut(0) };
        disk.slots.iter_mut().for_each(|s| s[100] ^= 1);
        assert_eq!(disk.recover(7), Recovery::Unresolved(None));
    }

    #[test]
    fn o13_recovery_trusts_only_proven_bytes() {
        let (old, new) = ([1u8; SAVE_PAYLOAD_BYTES], [2u8; SAVE_PAYLOAD_BYTES]);
        let mut power = Power { events_left: None };
        let mut store = SaveStore::new(7, &old, 1);
        store.commit(&new, false, &mut power).unwrap();
        // One wrong bit anywhere in the record, or a pack that is not the one it names
        let at = 2 * 2 * 256; // the third DONE record of this store
        let record: &[u8; 256] = store.wal.durable[at..at + 256].try_into().unwrap();
        assert_eq!(WalCommit256::from_bytes(record).map(|r| r.tx_id), Some(3));
        for bit in 0..256 * 8 {
            let mut disk = store.after_cut(0);
            disk.wal[at + bit / 8] ^= 1 << (bit % 8);
            let record: &[u8; 256] = disk.wal[at..at + 256].try_into().unwrap();
            assert_eq!(WalCommit256::from_bytes(record), None, "bit {bit}");
            assert_eq!(disk.recover(7), Recovery::Committed(2, &old));
        }
        for byte in 0..store.pack.durable.len() {
            let mut disk = store.after_cut(0);
            disk.pack[byte] ^= 0x10;
            assert_eq!(disk.recover(7), Recovery::Unresolved(Some((2, &old))), "byte {byte}");
        }
        // A torn slot is not loaded, whatever generation it claims
        let mut disk = store.after_cut(0);
        disk.wal.fill(0);
        disk.slots[1] = slot_image(99, &new);
        disk.slots[1][100] ^= 1;
        assert_eq!(disk.recover(7), Recovery::Unresolved(Some((2, &old))));
        disk.slots[0][100] ^= 1;
        assert_eq!(disk.recover(7), Recovery::Empty);
    }

    #[test]
    fn o13_wal_record_layout() {
        let r = WalCommit256 {
            tx_id: 0x0102,
            store_incarnation: 2,
            certified_floor: 3,
            new_generation: 4,
            target_slot: 1,
            state: WAL_DONE,
            version: 1,
            _zero0: 0,
            prev_pair_root: [5; 32],
            new_pair_root: [6; 32],
            pack_digest: [7; 32],
            archive_ref: [8; 32],
            file_len: 0,
            _zero1: [0; 48],
            seal: [0; 32],
        };
        let b = r.to_bytes();
        assert_eq!((b[0], b[1], b[8], b[16], b[24]), (2, 1, 2, 3, 4));
        assert_eq!((b[32], b[33], b[34], b[35], b[40], b[72], b[104], b[136]), (1, 1, 1, 0, 5, 6, 7, 8));
        assert_eq!(b[224..], blake3_256(&[&b"SAPWAL01"[..], &b[..224]].concat()));
        assert_eq!(WalCommit256::from_bytes(&b), Some(WalCommit256 { seal: digest_at(&b, 224), ..r }));
        // A well-sealed record of another version, state or slot, or with bytes that must be zero
        let prepared = WalCommit256 { state: WAL_PREPARED_CONTINUE, file_len: 0x0102, ..r };
        assert_eq!(prepared.to_bytes()[168..176], [2, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(WalCommit256::from_bytes(&prepared.to_bytes()).map(|p| p.file_len), Some(0x0102));
        for bad in [
            WalCommit256 { version: 2, ..r },
            WalCommit256 { state: 0, ..r },
            WalCommit256 { state: 3, ..r },
            WalCommit256 { target_slot: 2, ..r },
            WalCommit256 { file_len: 1, ..r },
            WalCommit256 { file_len: 0, ..prepared },
        ] {
            assert_eq!(WalCommit256::from_bytes(&bad.to_bytes()), None);
        }
        for at in [36, 176, 223] {
            let mut b = b;
            b[at] = 1;
            let seal = record_seal(WAL_TAG, &b);
            b[224..].copy_from_slice(&seal);
            assert_eq!(WalCommit256::from_bytes(&b), None);
        }
    }

    #[test]
    fn o13_sreplay_returns_the_actions_and_names_the_first_wrong_block() {
        let mut rng = SplitMix64::new(0x1313_0023);
        let (mut stream, mut chain, mut got) = (Vec::new(), Vec::new(), Vec::new());
        for ticks in [0usize, 1, 59, 60, 61, 600, 1_000] {
            let actions: Vec<u16> =
                (0..ticks).map(|_| if rng.next_u32() % 9 == 0 { rng.next_u32() as u16 } else { 0 }).collect();
            encode_sreplay_v51(&actions, &mut stream);
            sreplay_chain(&actions, &mut chain);
            assert_eq!(decode_sreplay_v51_strict(&stream, &chain, ticks as u32, &mut got), Ok(()));
            assert_eq!(got, actions);
            for flip in (0..ticks).step_by(37) {
                let mut changed = actions.clone();
                changed[flip] ^= 1;
                encode_sreplay_v51(&changed, &mut stream);
                let first_tick = (flip / 60 * 60) as u32;
                assert_eq!(
                    decode_sreplay_v51_strict(&stream, &chain, ticks as u32, &mut got),
                    Err(SreplayError::WrongBlock { first_tick })
                );
            }
        }
        // A short last block is not a full one that ends in neutral ticks
        assert_ne!(sreplay_block(&[0; 32], &[7]), sreplay_block(&[0; 32], &[7, 0]));

        encode_sreplay_v51(&[0; 100], &mut stream);
        sreplay_chain(&[0; 100], &mut chain);
        assert_eq!(stream, [1, 60, 0, 0, 0, 0, 0, 0, 1, 40, 0, 0, 0, 0, 0, 0], "a span ends at the checkpoint");
        let mut refuse = |s: &[u8], ticks| {
            assert!(matches!(decode_sreplay_v51_strict(s, &chain, ticks, &mut got), Err(SreplayError::Malformed(_))), "{s:?}");
        };
        refuse(&[&stream[..], &[1]].concat(), 100);
        refuse(&[1, 100, 0, 0, 0, 0, 0, 0], 100);
        refuse(&stream, 101);
        refuse(&stream, 99);
        refuse(&[1, 0, 0, 0, 0, 0, 0, 0], 100);
        refuse(&[1, 255, 255, 255, 255, 0, 0, 0], 100);
        for (at, v) in [(0, 0), (0, 3), (5, 1), (6, 1), (7, 1)] {
            let mut bad = stream.clone();
            bad[at] = v;
            refuse(&bad, 100);
        }
        refuse(&[&[2, 0, 0, 0, 0, 0, 0, 0, 1, 59, 0, 0, 0, 0, 0, 0], &stream[8..]].concat(), 100);
        assert_eq!(decode_sreplay_v51_strict(&stream, &chain[..1], 100, &mut got), Err(SreplayError::Malformed("truncated stream")));
    }

    #[test]
    fn o13_sreplay_has_one_form_and_an_error_writes_nothing() {
        let (mut stream, mut chain, mut again) = (Vec::new(), Vec::new(), Vec::new());
        // 60 neutral ticks as spans of 20 and 40
        sreplay_chain(&[0; 60], &mut chain);
        let mut got = vec![7u16];
        let split = [1, 20, 0, 0, 0, 0, 0, 0, 1, 40, 0, 0, 0, 0, 0, 0];
        assert_eq!(decode_sreplay_v51_strict(&split, &chain, 60, &mut got), Err(SreplayError::Malformed("a neutral span is split")));
        assert_eq!(got, [7]);
        // Spans that touch at a checkpoint, and with an action between them, are the encoder's own
        let mut actions = vec![0u16; 125];
        actions[70] = 9;
        encode_sreplay_v51(&actions, &mut stream);
        sreplay_chain(&actions, &mut chain);
        assert_eq!(stream.len(), 5 * 8);
        // Every bit flipped, every cut and one record more: refused with the target unchanged. No flip gives
        // another replay, because the chain covers the actions.
        let mut tries: Vec<Vec<u8>> = (0..stream.len()).map(|n| stream[..n].to_vec()).collect();
        for bit in 0..stream.len() * 8 {
            let mut bad = stream.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            tries.push(bad);
        }
        tries.push([&stream[..], &stream[..8]].concat());
        for bad in tries {
            assert!(decode_sreplay_v51_strict(&bad, &chain, 125, &mut got).is_err(), "{bad:?}");
            assert_eq!(got, [7]);
        }
        assert_eq!(decode_sreplay_v51_strict(&stream, &chain, 125, &mut got), Ok(()));
        encode_sreplay_v51(&got, &mut again);
        assert!(got == actions && again == stream);
    }

    #[test]
    fn o13_prepared_continue_belongs_to_the_save_that_loads() {
        let keys: Vec<u32> = (0..2_048).map(|i: u32| i.wrapping_mul(2654435761)).collect();
        let mut table = vec![0u32; 4_096];
        assert!(build_resident_table(&keys, &mut table) >= 2_048);
        let tables = table_bytes(&table);
        let mut power = Power { events_left: None };
        let mut store = SaveStore::new(7, &[1; SAVE_PAYLOAD_BYTES], tables.len());
        let load = |disk: &DiskImage| disk.prepared_continue(7, &O13_PROFILE).map(<[u8]>::to_vec);
        assert_eq!(load(&store.after_cut(0)), None, "no record");
        store.prepare_continue(&tables, &tables, &mut power).unwrap();
        let good = store.after_cut(0);
        assert_eq!(load(&good), Some(tables.clone()));
        assert_eq!(good.recover(7), Recovery::Committed(2, &[1; SAVE_PAYLOAD_BYTES]), "the record is no commit");
        assert_eq!(good.prepared_continue(7, &[0x72; 32]), None, "another tier, mod set or build");
        for bit in (0..CONTINUE_HEAD_BYTES * 8).chain((0..4_096).map(|entry| (CONTINUE_HEAD_BYTES + entry * 4) * 8 + entry % 32)) {
            let mut disk = good.clone();
            disk.prepared[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(load(&disk), None, "bit {bit}");
        }
        for bytes in [0, 100, CONTINUE_HEAD_BYTES, good.prepared.len() - 1] {
            let mut disk = good.clone();
            disk.prepared.truncate(bytes);
            assert_eq!(load(&disk), None, "{bytes} bytes");
        }
        // Tables that the full decode does not give, under a right digest and record
        let mut wrong = tables.clone();
        wrong[5] ^= 1;
        let mut other = store.clone();
        other.prepare_continue(&wrong, &tables, &mut power).unwrap();
        assert_eq!(load(&other.after_cut(0)), None, "another state root");
        // Written again for the same save: the new file is good, and its record took the place of the first one
        other.prepare_continue(&wrong, &wrong, &mut power).unwrap();
        assert_eq!(load(&other.after_cut(0)), Some(wrong));
        assert_eq!(other.after_cut(0).records(7, WAL_PREPARED_CONTINUE).len(), 1);
        assert_eq!(load(&DiskImage { prepared: good.prepared.clone(), ..other.after_cut(0) }), None);
        // The next save makes the file stale, and its own file is good again
        store.commit(&[2; SAVE_PAYLOAD_BYTES], false, &mut power).unwrap();
        assert_eq!(load(&store.after_cut(0)), None);
        store.prepare_continue(&tables, &tables, &mut power).unwrap();
        assert_eq!(load(&store.after_cut(0)), Some(tables.clone()));
        // The new record does not vouch for the old file, or for one that names another store or save
        let new = store.after_cut(0);
        assert_eq!(load(&DiskImage { prepared: good.prepared.clone(), ..new.clone() }), None);
        let done = store.done.unwrap();
        let mut other_version = continue_file(&done, &O13_PROFILE, &blake3_256(&tables), &tables);
        other_version[7] = b'2';
        let digest = continue_digest(&other_version);
        other_version[96..128].copy_from_slice(&digest);
        let r = WalCommit256 { file_len: other_version.len() as u64, pack_digest: digest, ..done };
        assert_eq!(open_continue(&r, &other_version, &O13_PROFILE), None, "SAPCONT2");
        for bad in [
            WalCommit256 { store_incarnation: 8, ..done },
            WalCommit256 { tx_id: 2, ..done },
            WalCommit256 { new_generation: 2, ..done },
        ] {
            let file = continue_file(&bad, &O13_PROFILE, &blake3_256(&tables), &tables);
            let r = WalCommit256 {
                state: WAL_PREPARED_CONTINUE,
                file_len: file.len() as u64,
                pack_digest: continue_digest(&file),
                ..done
            };
            assert_eq!(open_continue(&r, &file, &O13_PROFILE), None);
            assert!(open_continue(&WalCommit256 { state: r.state, file_len: r.file_len, pack_digest: r.pack_digest, ..bad }, &file, &O13_PROFILE).is_some());
        }
    }

    #[test]
    fn o13_continue_file_layout() {
        let done = WalCommit256 {
            tx_id: 0x0203,
            store_incarnation: 4,
            certified_floor: 0,
            new_generation: 5,
            target_slot: 0,
            state: WAL_DONE,
            version: 1,
            _zero0: 0,
            prev_pair_root: [0; 32],
            new_pair_root: [0; 32],
            pack_digest: [0; 32],
            archive_ref: [0; 32],
            file_len: 0,
            _zero1: [0; 48],
            seal: [0; 32],
        };
        let f = continue_file(&done, &[6; 32], &[7; 32], &[8; 64]);
        assert_eq!((&f[..8], f.len()), (&b"SAPCONT1"[..], 128 + 64));
        assert_eq!((f[8], f[16], f[17], f[24]), (4, 3, 2, 5));
        assert_eq!((&f[32..64], &f[64..96], &f[128..]), (&[6; 32][..], &[7; 32][..], &[8; 64][..]));
        assert_eq!(f[96..128], blake3_256(&[&f[..96], &f[128..]].concat()));
    }

    // --- O14 Tests ---
    // Independent release writer: scalar every cut on both inputs, linear
    // first-match search and one flat literal blob. Replay the compact plan
    // independently by its offsets, with no references to the target.
    fn compare_patch(base: &[u8], target: &[u8], gear: &[u64; 256]) {
        let split = |s: &[u8]| {
            let (mut p, mut cuts) = (0, Vec::new());
            while p < s.len() {
                let (end, _) = fastcdc_cut_scalar(s, p, gear);
                cuts.push((p, end));
                p = end;
            }
            cuts
        };
        let old = split(base);
        let mut expected = Vec::new();
        let mut ends = Vec::new();
        let mut flat = Vec::new();
        for (start, end) in split(target) {
            let bytes = &target[start..end];
            let len = bytes.len() as u32;
            let hit = old.iter().find(|&&(a, b)| &base[a..b] == bytes);
            expected.push(if let Some(&(a, _)) = hit {
                PatchOp { is_copy: true, base_off: a as u32, len, lit_off: 0 }
            } else {
                let lit_off = flat.len() as u32;
                flat.extend_from_slice(bytes);
                PatchOp { is_copy: false, base_off: 0, len, lit_off }
            });
            ends.push(end as u32);
        }
        let index = Cuts::new(base, gear).unwrap();
        let mut plan = PatchPlan::new();
        let scratch = plan.scratch_bytes();
        plan.build::<false>(&index, target).unwrap();
        assert_eq!(plan.ops, expected);
        assert_eq!(plan.ends, ends);
        assert_eq!(plan.literals.concat(), flat);
        let legacy = plan.wire_bytes();
        plan.build::<true>(&index, target).unwrap();
        assert_eq!(plan.ends, ends);
        assert!(plan.wire_bytes() <= legacy);
        assert!(plan.wire_bytes() <= target.len() + size_of::<PatchOp>());
        assert_eq!(plan.scratch_bytes(), scratch);
        let blob = plan.literals.concat();
        assert_eq!(blob.len(), plan.lit_bytes);
        let mut replay = Vec::new();
        for p in &plan.ops {
            let source = if p.is_copy { &base[p.base_off as usize..] } else { &blob[p.lit_off as usize..] };
            replay.extend_from_slice(&source[..p.len as usize]);
        }
        assert_eq!(replay, target);
        let mut stage = vec![0; target.len()];
        let digest = Installed::new(base).list(target, &mut 0);
        assert_eq!(digest, blake3_256(target));
        assert_eq!(install_segment(base, &plan.ops, &plan.literals, &digest, &mut stage), Some(target));
    }

    #[test]
    fn o14_exact_cuts_and_replay_match_scalar_on_shifted_and_reordered_assets() {
        let gear = build_gear_lut();
        let mut rng = SplitMix64::new(0x1414_0cdc);
        for round in 0..256 {
            let n = rng.next_u32() as usize % (O14_SEGMENT + 1);
            let old: Vec<u8> = (0..n).map(|_| rng.next_u32() as u8).collect();
            let mut new = old.clone();
            let at = rng.next_u32() as usize % (n + 1);
            let end = (at + rng.next_u32() as usize % 8192).min(n);
            match round % 8 {
                0 => { new.splice(at..at, [31; 128]); }
                1 => { new.drain(at..end); }
                2 => new[at..end].reverse(),
                3 => new.rotate_left(at),
                4 => new.extend_from_slice(&old),
                5 => new.iter_mut().step_by(257).for_each(|x| *x ^= 1),
                6 => new.fill(0),
                _ => {}
            }
            compare_patch(&old, &new, &gear);
        }
    }

    #[test]
    fn o14_patch_limits_shared_prefixes_eof_and_crossing_anchors() {
        let no_cut = [1; 256]; // no mask match after 64 updates, force EOF or MAX
        for n in [0, 1, 7, 8, 15, 16, 17, 2047, 2048, 2049, 6736, 32767, 32768, 65536] {
            let old = vec![41; n];
            for extra in [0, 1, 17, 128, 2048] {
                compare_patch(&old, &vec![41; n + extra], &no_cut);
            }
        }
        let min_cuts = [0; 256];
        compare_patch(b"x", &[&[0; 2048][..], b"x"].concat(), &min_cuts);
        let mut old = vec![0; O14_SEGMENT];
        for (i, chunk) in old.chunks_exact_mut(2048).enumerate() {
            chunk[2047] = (i % 17) as u8; // same prefix, some exact duplicates
        }
        let mut new = vec![0; 2 * O14_SEGMENT];
        for (i, chunk) in new.chunks_exact_mut(2048).enumerate() {
            chunk[2047] = if i % 2 == 0 { (16 - i % 17) as u8 } else { 255 };
        }
        compare_patch(&old, &new, &min_cuts);
        compare_patch(&old, &vec![7; 2 * O14_SEGMENT], &min_cuts);
        // Even equal headers and tails require an exact interior match.
        for chunk in old.chunks_exact_mut(2048).chain(new.chunks_exact_mut(2048)) {
            chunk.swap(1013, 2047);
        }
        compare_patch(&old, &new, &min_cuts);
        assert!(Cuts::new(&new, &min_cuts).is_none());
        let index = Cuts::new(&old, &min_cuts).unwrap();
        let mut plan = PatchPlan::new();
        plan.build::<true>(&index, &old).unwrap();
        let before = plan.ops.clone();
        let oversize = vec![0; 2 * O14_SEGMENT + 1];
        assert!(plan.build::<true>(&index, &oversize).is_none());
        assert_eq!(plan.ops, before);
    }

    #[test]
    fn o14_patch_preflight_and_failed_digest_do_not_publish() {
        let copy = PatchOp { is_copy: true, base_off: 1, len: 2, lit_off: 0 };
        let lit = PatchOp { is_copy: false, base_off: 0, len: 2, lit_off: 0 };
        let listed = blake3_256(b"bcDE");
        let pieces = [&b"DE"[..]];
        let mut stage = [99; 4];
        for ops in [
            [PatchOp { base_off: u32::MAX, ..copy }, lit],
            [PatchOp { len: u32::MAX, ..copy }, lit],
            [PatchOp { lit_off: 1, ..copy }, lit],
            [copy, PatchOp { base_off: 1, ..lit }],
            [copy, PatchOp { lit_off: 1, ..lit }],
            [copy, PatchOp { len: 0, ..lit }],
            [copy, PatchOp { len: 1, ..lit }],
            [copy, PatchOp { len: u32::MAX, ..lit }],
        ] {
            assert_eq!(install_segment(b"abc", &ops, &pieces, &listed, &mut stage), None);
            assert_eq!(stage, [99; 4]);
        }
        let good = [copy, lit];
        for invalid in [vec![], vec![&b"D"[..]], vec![&b"DEF"[..]], vec![&b"DE"[..], &[]]] {
            assert_eq!(install_segment(b"abc", &good, &invalid, &listed, &mut stage), None);
            assert_eq!(stage, [99; 4]);
        }
        let mut active = *b"KEEP";
        for (base, chunk) in [(b"axx", b"DE"), (b"abc", b"De")] {
            if let Some(ready) = install_segment(base, &good, &[chunk], &listed, &mut stage) {
                active.copy_from_slice(ready);
            }
            assert_eq!(&active, b"KEEP");
        }
        assert_eq!(install_segment(b"abc", &good, &pieces, &listed, &mut stage), Some(&b"bcDE"[..]));
    }

    #[test]
    fn o14_fastcdc_4way_jump_skip_bit_identical_to_scalar() {
        let gear = build_gear_lut();
        let mut rng = SplitMix64::new(0x1414_0001);
        let mut data = vec![0u8; 65_536];
        for b in &mut data {
            *b = (rng.next_u32() & 0xFF) as u8;
        }
        let mut p = 0usize;
        while p < data.len() {
            let (e_scalar, _) = fastcdc_cut_scalar(&data, p, &gear);
            let (e_v2, _) = fastcdc_cut_v2(&data, p, &gear);
            assert_eq!(e_scalar, e_v2);
            p = e_v2;
        }
    }

    #[test]
    fn o14_200000_cuts_follow_the_d40_rule() {
        /// D40:577 word for word, one byte at a time.
        fn d40_cut(data: &[u8], gear: &[u64; 256]) -> usize {
            let mut h = 0u64;
            for (i, &b) in data.iter().enumerate() {
                h = h.wrapping_mul(2).wrapping_add(gear[usize::from(b)]);
                let l = i + 1;
                if l == 32_768 {
                    return l;
                }
                if l >= 2_048 && h >> (64 - if l < 6_736 { 15 } else { 11 }) == 0 {
                    return l;
                }
            }
            data.len()
        }
        let gear = build_gear_lut();
        let mut rng = SplitMix64::new(0x1414_0027);
        let mut data = vec![0u8; 4 << 20];
        let (mut cuts, mut total, mut at_min, mut at_normal) = (0u64, 0u64, 0, 0);
        while cuts < 200_000 {
            for w in data.chunks_exact_mut(8) {
                w.copy_from_slice(&rng.next_u64().to_le_bytes());
            }
            let mut p = 0;
            while p + FASTCDC_MAX <= data.len() && cuts < 200_000 {
                let len = d40_cut(&data[p..], &gear);
                assert_eq!(fastcdc_cut_scalar(&data, p, &gear).0, p + len);
                assert_eq!(fastcdc_cut_v2(&data, p, &gear).0, p + len);
                (cuts, total) = (cuts + 1, total + len as u64);
                at_min += u32::from(len == 2_048);
                at_normal += u32::from(len == 6_736);
                p += len;
            }
        }
        // E[L] = 8,190.14 B; the standard error of 200,000 cuts is about 11 B
        let mean = total as f64 / cuts as f64;
        assert!((mean - 8_190.14).abs() < 50.0, "mean {mean}");
        assert!(at_min > 0 && at_normal > 0, "the two edges were met {at_min} and {at_normal} times");
        // The end of the data
        for len in [1usize, 2_047, 2_048, 2_049, 2_050, 6_735, 6_736, 6_737, 32_767, 32_768, 32_769] {
            for from in 0..20 {
                let d = &data[from * 40_000..][..len];
                let want = d40_cut(d, &gear);
                assert_eq!((fastcdc_cut_scalar(d, 0, &gear).0, fastcdc_cut_v2(d, 0, &gear).0), (want, want));
            }
        }
    }

    #[test]
    fn o14_chunk_list_root_covers_every_chunk_and_the_length() {
        let mut data: Vec<u8> = (0..2usize << 20).map(|i| (i * 31 >> 7) as u8).collect();
        let root = chunk_list_root(&data);
        assert_ne!(chunk_list_root(&data[..1 << 20]), root, "a prefix of 1 MiB");
        assert_ne!(chunk_list_root(&data[..data.len() - 1]), root);
        for at in [0, 1_500_000, data.len() - 1] {
            data[at] ^= 1;
            assert_ne!(chunk_list_root(&data), root, "byte {at}");
            data[at] ^= 1;
        }
        let one = [&b"SAPCHNK1"[..], &blake3_256(b"abc"), &3u64.to_le_bytes()].concat();
        assert_eq!(chunk_list_root(b"abc"), blake3_256(&one));
    }

    #[test]
    fn o14_poison_key_trial_cannot_brick_hotfix() {
        let (k7, k8_bad, k9) = ([7u8; 32], [8u8; 32], [9u8; 32]);
        let mut ab = AbTrialRecord256::new(k7, 1, 100, 7, [70; 32]);
        assert_eq!(ab.begin_trial_start(), Err(TrialError::NoTrial));
        assert_eq!(ab.confirm(), Err(TrialError::NoTrial));
        ab.install(8, &k7, [80; 32], Some(k8_bad)).unwrap();
        // Two launches that were killed before anything could report back
        assert_eq!(ab.begin_trial_start(), Ok(1));
        assert_eq!(AbTrialRecord256::from_bytes(&ab.to_bytes()).unwrap().begin_trial_start(), Ok(2));
        assert_eq!(ab.begin_trial_start(), Ok(2));
        assert_eq!(ab.begin_trial_start(), Err(TrialError::Quarantined));
        assert_eq!((ab.trusted_root_key, ab.last_playable_digest, ab.active_version), (k7, [70; 32], 7));
        assert_eq!((ab.flags, ab.pending_key, ab.floor_version), (TRIAL_QUARANTINED, [0; 32], 8));
        assert_eq!(ab.confirm(), Err(TrialError::NoTrial));
        assert_eq!(ab.install(8, &k7, [80; 32], None), Err(TrialError::Downgrade));
        assert_eq!(ab.install(9, &k8_bad, [90; 32], None), Err(TrialError::WrongSigner));
        // An all-zero successor would be a root key that no signer has
        let before = ab;
        assert_eq!(ab.install(9, &k7, [90; 32], Some([0; 32])), Err(TrialError::ZeroSuccessorKey));
        assert_eq!(ab, before);
        ab.install(9, &k7, [90; 32], Some(k9)).unwrap();
        assert_eq!(ab.trusted_root_key, k7, "rotated before the confirm");
        assert_eq!(ab.confirm(), Err(TrialError::NeverStarted));
        ab.begin_trial_start().unwrap();
        ab.confirm().unwrap();
        assert_eq!((ab.trusted_root_key, ab.active_version, ab.active_slot, ab.trial_starts), (k9, 9, 1, 0));
        // Later crashes of the confirmed release are no trial starts
        for _ in 0..5 {
            assert_eq!(ab.begin_trial_start(), Err(TrialError::NoTrial));
        }
        assert_eq!((ab.flags, ab.active_version, ab.last_playable_digest), (0, 9, [90; 32]));
    }

    #[test]
    fn o14_trial_record_layout_and_seal() {
        let mut ab = AbTrialRecord256::new([1; 32], 0x0203, 4, 5, [6; 32]);
        ab.install(7, &[1; 32], [8; 32], Some([9; 32])).unwrap();
        ab.begin_trial_start().unwrap();
        let b = ab.to_bytes();
        assert_eq!([b[0], b[32], b[64], b[96], b[128], b[129], b[136], b[144], b[152], b[160]], [1, 9, 8, 6, 3, 2, 4, 7, 5, 7]);
        assert_eq!(b[168..172], [1, 0, TRIAL_HAS_PENDING_KEY, 1]);
        assert_eq!(b[224..], blake3_256(&[&b"SAPTRIAL"[..], &b[..224]].concat()));
        assert_eq!(AbTrialRecord256::from_bytes(&b), Some(AbTrialRecord256 { seal: digest_at(&b, 224), ..ab }));
        for bit in 0..256 * 8 {
            let mut bad = b;
            bad[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(AbTrialRecord256::from_bytes(&bad), None, "bit {bit}");
        }
        // Sealed again, but out of range
        for (at, v) in [(168, 3), (169, 2), (170, 4), (171, 2), (172, 1), (223, 1)] {
            let mut bad = b;
            bad[at] = v;
            let seal = record_seal(TRIAL_TAG, &bad);
            bad[224..].copy_from_slice(&seal);
            assert_eq!(AbTrialRecord256::from_bytes(&bad), None, "byte {at}");
        }
        // Sealed again, with the flag but no key, or with a key but no flag
        for bad in [AbTrialRecord256 { pending_key: [0; 32], ..ab }, AbTrialRecord256 { flags: 0, ..ab }] {
            assert_eq!(AbTrialRecord256::from_bytes(&bad.to_bytes()), None);
        }
    }

    #[test]
    fn o14_presentation_tiers_do_not_reach_the_sim() {
        let actors: [(u32, u32); 96] = std::array::from_fn(|i| (i as u32 * 7_919 % 1_000, i as u32));
        let gov = TierGovState32 { t1_limit: 64, l5_pres_tier: 1, epoch_cut_id: 1, ..TierGovState32::default() };
        let hot = TierGovState32 { l5_pres_tier: 3, thermal_hyst: 9, ..gov };
        let none = |_: &TierGovState32| 0;
        assert_eq!(g8_sim_digest(&actors, &gov, none), g8_sim_digest(&actors, &hot, none));
        let leak = |g: &TierGovState32| u32::from(g.l5_pres_tier);
        assert_ne!(g8_sim_digest(&actors, &gov, leak), g8_sim_digest(&actors, &hot, leak));
        // What the sim may read does change it
        for other in [TierGovState32 { t1_limit: 96, ..gov }, TierGovState32 { epoch_cut_id: 2, ..gov }] {
            assert_ne!(g8_sim_digest(&actors, &gov, none), g8_sim_digest(&actors, &other, none));
        }
    }

    #[test]
    fn o14_android_16k_mmap_and_wlog_cap() {
        let s1 = android_page_floor_mmap(760, 4096, 16_384).unwrap();
        assert_eq!((s1.map_off, s1.delta, s1.map_len), (0, 760, 16_384));

        let s2 = android_page_floor_mmap(8_389_420, 65_536, 16_384).unwrap();
        assert_eq!(s2.map_off % 16_384, 0);
        assert_eq!(s2.map_off + s2.delta, 8_389_420);
        assert_eq!(s2.map_len % 16_384, 0);
        for (off, len, page) in [
            (5_000, 10, 12_288),
            (0, 10, 0),
            (760, u64::MAX, 4_096),
            (760, u64::MAX - 1_000, 4_096),
            (u64::MAX - 100, 1_000, 16_384), // the data ends past 2^64
            (u64::MAX - 100, 50, 16_384),    // only its last page does
        ] {
            assert_eq!(android_page_floor_mmap(off, len, page), None);
        }
        let last = android_page_floor_mmap(u64::MAX - 40_000, 1_000, 16_384).unwrap();
        assert!(last.map_off.checked_add(last.map_len).is_some_and(|end| end >= u64::MAX - 39_000));

        assert!(validate_delta_wlog(21).is_ok());
        assert!(validate_delta_wlog(22).is_err());
    }

    #[test]
    fn o14_ugc_header_rules() {
        let good = UgcHeader256 {
            capability_mask: 1,
            created_epoch_sec: 1_750_000_000,
            encoded_len: 16_384,
            decoded_len: 262_144,
            ugc_version: 2,
            ugc_kind: 4,
            age_rating_flags: 0,
            reserved_pad: [0; 2],
            author_pubkey: [0; 32],
            domain_pack_hash: [0; 32],
            canonical_content_blake3: [0; 32],
            reserved_zero: [0; 64],
            ed25519_sig: [0; 64],
        };
        let accepted = |hdr: &UgcHeader256| [UgcChannel::Desktop, UgcChannel::Store].map(|c| validate_ugc_header(hdr, c));
        assert_eq!(accepted(&good), [true; 2]);
        assert_eq!(accepted(&UgcHeader256 { encoded_len: 261_760, ..good }), [true; 2]);
        // Bits 0..=15, 19..=39, 41, 43..=50 and 52..=55 name domains, 56, 58 and 59 are data flags. The rest is refused.
        for bit in 0..64u32 {
            let refused = matches!(bit, 16..=18 | 40 | 42 | 51 | 57 | 60..=63);
            let got = accepted(&UgcHeader256 { capability_mask: 1 << bit, ..good });
            assert_eq!(got, [!refused; 2], "capability bit {bit}");
        }
        let mut last_reserved = good;
        last_reserved.reserved_zero[63] = 1;
        for (what, bad) in [
            ("version 1", UgcHeader256 { ugc_version: 1, ..good }),
            ("version 3", UgcHeader256 { ugc_version: 3, ..good }),
            ("kind 0", UgcHeader256 { ugc_kind: 0, ..good }),
            ("kind 5", UgcHeader256 { ugc_kind: 5, ..good }),
            ("pad", UgcHeader256 { reserved_pad: [0, 1], ..good }),
            ("reserved", last_reserved),
            ("encoded size", UgcHeader256 { encoded_len: 261_761, ..good }),
            ("decoded size", UgcHeader256 { encoded_len: 261_760, decoded_len: 262_145, ..good }),
            ("ratio", UgcHeader256 { encoded_len: 16_383, ..good }),
        ] {
            assert_eq!(accepted(&bad), [false; 2], "{what}");
        }
    }

    #[test]
    fn o14_demote_96_to_64_select_nth_matches_full_sort_set() {
        let mut rng = SplitMix64::new(0x1414_0096);
        let mut actors = [(0u32, 0u32); 96];
        for (i, slot) in actors.iter_mut().enumerate() {
            *slot = (rng.next_u32() % 50_000, 2000 + i as u32);
        }
        let mut kept = [0u32; 64];
        let d1 = demote_t1_96_to_64(&actors, &mut kept);
        let d2 = demote_t1_96_to_64(&actors, &mut kept);
        assert_eq!(d1, d2);
        let mut full = actors;
        full.sort_unstable();
        let mut want: Vec<u32> = full[..64].iter().map(|x| x.1).collect();
        want.sort_unstable();
        assert_eq!(kept[..], want[..], "in id order");
    }

    #[test]
    fn o10_to_o14_run_all_passes_invariants() {
        let reports = run_all();
        assert_eq!(reports.len(), 5);
        for r in &reports {
            assert!(r.invariant_ok, "{} invariant failed", r.id);
        }
    }

    #[test]
    fn a5_o10_prefix_and_hash_counts() {
        let cells = vec![[0u8; 32]; O10_SHARD_CELLS];
        let mut t = CellMerkle16::new(3, 1, -2, &cells);
        let id = t.id;
        let mut p1 = [0u8; 32];
        p1[0] = 1;
        assert_ne!(id.leaf(0, &p1), id.leaf(1, &[0; 32]), "index must not XOR into the payload");
        assert_ne!(t.internal.blocks[0], t.internal.blocks[1]);
        assert_ne!(t.internal.supers[0], t.internal.supers[1]);
        t.set_cell(77, &p1);
        assert_eq!(t.flush_incremental().1, 3);
        for z in 8..16u16 { for x in 8..16u16 { t.set_cell(morton2_encode(x, z) as usize, &p1); } }
        assert_eq!(t.flush_incremental().1, 6, "one aligned 8x8 block: 4 blocks, 1 super, the root");
        for i in 0..O10_SHARD_CELLS { t.set_cell(i, &p1); }
        assert_eq!(t.flush_incremental().1, 273);
        assert_eq!(t.flush_incremental().1, 0);
        assert_eq!(size_of::<CellMerkle16Internal>(), 8_736);
    }

    #[test]
    fn o10_moving_a_subtree_or_the_shard_changes_the_root() {
        let cells: Vec<[u8; 32]> = (0..O10_SHARD_CELLS).map(|i| blake3_256(&(i as u32).to_le_bytes())).collect();
        let root = |zone, x, z, cells: &[[u8; 32]]| CellMerkle16::new(zone, x, z, cells).internal.root;
        let home = root(3, 1, -2, &cells);
        for span in [1usize, 16, 256] {
            let mut moved = cells.clone();
            for i in 0..span {
                moved.swap(i, span + i);
            }
            assert_ne!(root(3, 1, -2, &moved), home, "two neighbours of {span} cells swapped");
        }
        assert_ne!(root(3, -2, 1, &cells), home);
        assert_ne!(root(4, 1, -2, &cells), home);
        // With equal cells everywhere, only the position tells nodes apart
        let t = CellMerkle16::new(3, 1, -2, &vec![[7; 32]; O10_SHARD_CELLS]);
        let mut all: Vec<_> = t.leaves.iter().chain(&t.internal.blocks).chain(&t.internal.supers).copied().collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 4_096 + 256 + 16);
    }

    #[test]
    fn o10_a_thousand_random_edits_equal_a_full_rebuild() {
        let mut rng = SplitMix64::new(0x1010_0032);
        let mut cells = vec![[0u8; 32]; O10_SHARD_CELLS];
        let mut t = CellMerkle16::new(3, 1, -2, &cells);
        for edit in 0..1_000 {
            let i = rng.next_u32() as usize % O10_SHARD_CELLS;
            cells[i][..8].copy_from_slice(&rng.next_u64().to_le_bytes());
            t.set_cell(i, &cells[i]);
            if edit % 7 == 0 || edit == 999 {
                t.flush_incremental();
            }
        }
        let cold = CellMerkle16::new(3, 1, -2, &cells);
        assert_eq!((t.internal.root, t.leaves), (cold.internal.root, cold.leaves));
    }
}
