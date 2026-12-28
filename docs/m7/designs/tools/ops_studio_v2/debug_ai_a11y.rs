// OpsStudioCore v2 — Debug, AI-Native Introspection & Accessibility Kernels (O15–O18)
// Exclusive submodule for designs/tools/ops_studio_core_v2.rs (100% safe std-only Rust).
// ZERO FMA, ZERO libm transcendentals.
// Uses Compact Columnar Snapshot (CCS) for AI-native MCP projections.

use crate::{
    black_box_u64, blake3_256, blake3_hash64, det_isqrt_u64, fnv1a64, measure_pair_us, mix_u64,
    reduction_pct, KernelReport, SplitMix64,
};
use std::collections::HashMap;
use std::mem::{align_of, size_of};
use std::sync::atomic::{fence, AtomicU64, Ordering};
use std::sync::Mutex;

// ============================================================================
// Locked ABI Data Layouts & Compile-Time Proofs (O15–O18)
// ============================================================================

/// O15: Zero-RMW Boehm Atomic Seqlock flight-recorder slot (40 B exact).
#[repr(C, align(8))]
pub struct BoehmFlightSlot40 {
    pub seq: AtomicU64,
    pub payload: [AtomicU64; 4],
}

/// O15: Span trace record (16 B exact, align 16 per D41:58). The slot is reserved when the span begins and
/// `dur_ns` is filled when it ends, so `parent_slot` (`SPAN_NONE` for a root) is always lower than its own slot.
/// `fuel_div2` is `min(ceil(fuel / 2), 65_535)`.
/// `track_depth` packs `[track:4 | depth:4]` across CPU/GPU/Pool1-6/Thermal/Audio/Rollback/SimVm/StageVm.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ed4Span16 {
    pub start_rel_ns: u32,
    pub dur_ns: u32,
    pub zone_id: u16,
    pub parent_slot: u16,
    pub fuel_div2: u16,
    pub track_depth: u8,
    pub flags: u8,
}

/// O15: Open-addressed unified multi-domain flamegraph bucket (32 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlameBucket32 {
    pub stack_hash: u64,
    pub total_ns: u64,
    pub self_ns: u64,
    pub max_ns: u32,
    pub calls: u32,
}

/// O15: G10 shipping zero-sized trace sink (0 B exact).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NullSink;

/// O16: Unified 6-domain 60-tick keyframe header (64 B exact).
/// Domains: 0=Physics, 1=ECS, 2=Luau, 3=Wasm, 4=Slice26, 5=UI/Audio.
/// `chain_digest` covers the state of every tick up to this one, not of this tick alone.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnifiedKeyframe64 {
    pub tick: u64,
    pub chain_digest: u64,
    pub domain_digests: [u64; 6],
}

/// O16: 3-phase O(log T) binary desync bisector output (32 B exact).
/// `matched`: 0 = the runs agree, 1 = found, 2 = the starting worlds differ.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BisectResult32 {
    pub diverge_tick: u64,
    pub witness_digest: u64,
    pub entity_id: u32,
    pub pc: u32,
    pub stripe_id: u16,
    pub probes: u16,
    pub domain: u8,
    pub matched: u8,
    pub _zero: [u8; 2],
}

/// O16: Prefix-memoized Zeller ddmin-Replay snapshot slot header (32 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DdminMemoEntry32 {
    pub prefix_hash: u64,
    pub state_digest: u64,
    pub prefix_len: u32,
    pub last_tick: u32,
    pub state_slot: u16,
    pub valid: u8,
    pub _pad: [u8; 5],
}

/// O17: MCP Compact Columnar Snapshot (CCS) query descriptor (24 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct McpQuerySpec24 {
    pub domain_mask: u32,
    pub viewer_fact_mask: u32,
    pub aabb_min_q8: [i16; 2],
    pub aabb_max_q8: [i16; 2],
    pub max_rows: u16,
    pub anomaly_only: u8,
    pub perf_thresh_us: u8,
    pub mem_thresh_kb: u16,
    pub hp_thresh: u16,
}

/// O17: CoW Speculative Edit-Simulate-Diff receipt (64 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpeculativeDiffReceipt64 {
    pub sandbox_digest: u64,
    pub base_digest: u64,
    pub perf_delta_ns: i64,
    pub mem_delta_b: i64,
    pub state_diffs: u32,
    pub a11y_faults: u32,
    pub flash_faults: u32,
    pub focus_traps: u32,
    pub audio_clips: u32,
    pub first_blame_edge: u32,
    pub sarif_count: u32,
    pub rollback_clean: u32,
}

/// O17: Causal Blame DAG directed attribution edge (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlameEdge16 {
    pub cause_node: u32,
    pub effect_node: u32,
    pub delta_weight: u32,
    pub domain_and_kind: u16,
    pub tick_delta: u16,
}

/// O17: T17a 10k-node live execution heatmap slot (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeHeatmap16 {
    pub hit_count: u32,
    pub total_ns: u32,
    pub total_fuel: u32,
    pub last_tick: u32,
}

/// O18: Per-pixel-first 6-channel 64x36 Count-SAT (27,648 B exact dev RAM), for the 256x144 fixture only:
/// its u16 sums hold at most 65,535 pixels. The production linter works at composite resolution and uses D13's
/// `CountSat6ChU32` (65 x 37 x 6 x u32 = 57,720 B), because a 10-degree window at 1080p has 172,800 pixels.
pub const SAT_W: usize = 64;
pub const SAT_H: usize = 36;
pub const SAT_CELLS: usize = SAT_W * SAT_H;

#[repr(C, align(16))]
pub struct CountSat6Ch {
    pub rising_luma: [u16; SAT_CELLS],
    pub falling_luma: [u16; SAT_CELLS],
    pub union_luma: [u16; SAT_CELLS],
    pub rising_red: [u16; SAT_CELLS],
    pub falling_red: [u16; SAT_CELLS],
    pub spatial_grating: [u16; SAT_CELLS],
}

/// O18: Per-cell min/max luma envelope grid (4,608 B exact dev RAM).
#[repr(C, align(16))]
pub struct MinMaxLumaGrid {
    pub min_luma: [u8; SAT_CELLS],
    pub max_luma: [u8; SAT_CELLS],
}

/// O18: Compact flat AccessKit semantic node (32 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct A11yNode32 {
    pub node_id: u32,
    pub parent: u16,
    pub role_flags: u16,
    pub x_px: i16,
    pub y_px: i16,
    pub w_px: u16,
    pub h_px: u16,
    pub fg_rgb: u32,
    pub bg_rgb: u32,
    pub name_hash: u32,
    pub state_bits: u16,
    pub live_mode: u8,
    pub _pad: u8,
}

/// O18: 1,024-node AccessKit dirty bitset (128 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct A11yDirtyBits128 {
    pub words: [u64; 16],
}

/// O18: Compile-time locked ST8 shipping L5 memory budget (4,096 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct St8ShippingL5Lock {
    pub input_remap_profile: [u8; 2048],
    pub sdh_caption_radar: [u8; 896],
    pub motion_comfort_daltonize: [u8; 128],
    pub offline_menu_tts_queue: [u8; 960],
    pub st8_diagnostics: [u8; 64],
}

// Compile-time ABI size and alignment proofs
const _: () = assert!(size_of::<BoehmFlightSlot40>() == 40);
const _: () = assert!(align_of::<BoehmFlightSlot40>() == 8);
const _: () = assert!(size_of::<Ed4Span16>() == 16);
const _: () = assert!(align_of::<Ed4Span16>() == 16);
const _: () = assert!(size_of::<FlameBucket32>() == 32);
const _: () = assert!(align_of::<FlameBucket32>() == 8);
const _: () = assert!(size_of::<NullSink>() == 0);
const _: () = assert!(size_of::<UnifiedKeyframe64>() == 64);
const _: () = assert!(align_of::<UnifiedKeyframe64>() == 8);
const _: () = assert!(size_of::<BisectResult32>() == 32);
const _: () = assert!(align_of::<BisectResult32>() == 8);
const _: () = assert!(size_of::<DdminMemoEntry32>() == 32);
const _: () = assert!(align_of::<DdminMemoEntry32>() == 8);
const _: () = assert!(size_of::<McpQuerySpec24>() == 24);
const _: () = assert!(align_of::<McpQuerySpec24>() == 4);
const _: () = assert!(size_of::<SpeculativeDiffReceipt64>() == 64);
const _: () = assert!(align_of::<SpeculativeDiffReceipt64>() == 8);
const _: () = assert!(size_of::<BlameEdge16>() == 16);
const _: () = assert!(align_of::<BlameEdge16>() == 4);
const _: () = assert!(size_of::<NodeHeatmap16>() == 16);
const _: () = assert!(align_of::<NodeHeatmap16>() == 4);
const _: () = assert!(size_of::<CountSat6Ch>() == 27_648);
const _: () = assert!(O18_IMG_W * O18_IMG_H <= 65_535);
const _: () = assert!(size_of::<MinMaxLumaGrid>() == 4_608);
const _: () = assert!(size_of::<A11yNode32>() == 32);
const _: () = assert!(align_of::<A11yNode32>() == 4);
const _: () = assert!(size_of::<A11yDirtyBits128>() == 128);
const _: () = assert!(2048 + 896 + 128 + 960 + 64 == 4096);
const _: () = assert!(size_of::<St8ShippingL5Lock>() == 4096);
const _: () = assert!(size_of::<St8ShippingL5Lock>() <= 4096);

/// Runtime ABI layout verification hook (also invoked by CLI `--check-abi` if wired).
pub fn check_abi_layouts() {
    assert_eq!(size_of::<BoehmFlightSlot40>(), 40);
    assert_eq!(size_of::<Ed4Span16>(), 16);
    assert_eq!(size_of::<FlameBucket32>(), 32);
    assert_eq!(size_of::<NullSink>(), 0);
    assert_eq!(size_of::<UnifiedKeyframe64>(), 64);
    assert_eq!(size_of::<BisectResult32>(), 32);
    assert_eq!(size_of::<DdminMemoEntry32>(), 32);
    assert_eq!(size_of::<McpQuerySpec24>(), 24);
    assert_eq!(size_of::<SpeculativeDiffReceipt64>(), 64);
    assert_eq!(size_of::<BlameEdge16>(), 16);
    assert_eq!(size_of::<NodeHeatmap16>(), 16);
    assert_eq!(size_of::<CountSat6Ch>(), 27_648);
    assert_eq!(size_of::<MinMaxLumaGrid>(), 4_608);
    assert_eq!(size_of::<StageStrobeClamp>(), 48);
    assert_eq!(size_of::<FixedMaskClamp48<1>>(), 48);
    assert_eq!(size_of::<RedTrack>(), 40);
    assert_eq!(size_of::<A11yNode32>(), 32);
    assert_eq!(size_of::<A11yDirtyBits128>(), 128);
    assert_eq!(size_of::<St8ShippingL5Lock>(), 4096);
}

// ============================================================================
// O15: PROT_READ-Safe Boehm Seqlock, 16 B Span Ring & Multi-Domain Flamegraph
// ============================================================================

const O15_SPANS: usize = 2048;
const O15_FLAME_CAP: usize = 512; // power of 2 (> 2x 240 unique call stacks)
const O15_FLAME_MASK: usize = O15_FLAME_CAP - 1;
const O15_DOMAINS: usize = 8; // CPU, GPU, Pool1-6, Thermal, Audio, Rollback, SimVm, StageVm
const O15_SHM_FRAMES: usize = 256;
const O15_SHM_OPS: u64 = 16; // atomics and fences of one v2 write (8) and one v2 read (8)
const O15_CLOSE_TICKS_BENCH: usize = 1024;
const O15_CLOSE_STRIDE: usize = 16;
const O15_CLOSE_TAIL: usize = 512; // newest controls that keep their own digest

/// `parent_slot` of a root, and what `begin_span` returns for a span that found no room.
pub const SPAN_NONE: u16 = u16::MAX;
/// The parent of this span was dropped, so it is folded as a root.
pub const SPAN_ORPHAN: u8 = 0x40;
/// This span began in the chunk before.
pub const SPAN_CONTINUED: u8 = 0x80;
/// Bucket key of all time that found no free bucket. Stack keys are odd, so none equals it.
pub const FLAME_OTHER: u64 = 2;

/// Slots are reserved at span begin and durations are filled at span end, so a parent always lies before
/// its children, in whatever order the spans end.
pub trait TraceSink {
    /// `parent` is None for a root, else what `begin_span` returned for the parent.
    fn begin_span(&mut self, parent: Option<u16>, zone_id: u16, track_depth: u8, flags: u8, now_ns: u32) -> u16;
    fn end_span(&mut self, slot: u16, now_ns: u32, fuel: u32);
}

impl TraceSink for NullSink {
    #[inline(always)]
    fn begin_span(&mut self, _: Option<u16>, _: u16, _: u8, _: u8, _: u32) -> u16 {
        SPAN_NONE
    }
    #[inline(always)]
    fn end_span(&mut self, _: u16, _: u32, _: u32) {}
}

pub struct SapphireFlightShm {
    pub slot: BoehmFlightSlot40,
}

impl SapphireFlightShm {
    pub fn new() -> Self {
        Self {
            slot: BoehmFlightSlot40 {
                seq: AtomicU64::new(0),
                payload: [
                    AtomicU64::new(0),
                    AtomicU64::new(0),
                    AtomicU64::new(0),
                    AtomicU64::new(0),
                ],
            },
        }
    }

    /// Makes the stamp odd and returns it. `| 1`, not `+ 1`: a writer that died inside a write leaves the
    /// stamp odd in the file-backed mapping, and the next writer must keep it odd until its own data is whole.
    #[inline]
    fn begin_write(&self) -> u64 {
        let odd = self.slot.seq.load(Ordering::Relaxed) | 1;
        self.slot.seq.store(odd, Ordering::Relaxed);
        fence(Ordering::Release);
        odd
    }

    /// Single-writer Boehm seqlock publish: odd seq -> Release fence -> relaxed stores -> Release even seq.
    #[inline]
    pub fn write(&self, words: [u64; 4]) -> u64 {
        let odd = self.begin_write();
        self.slot.payload[0].store(words[0], Ordering::Relaxed);
        self.slot.payload[1].store(words[1], Ordering::Relaxed);
        self.slot.payload[2].store(words[2], Ordering::Relaxed);
        self.slot.payload[3].store(words[3], Ordering::Relaxed);
        let next_even = odd.wrapping_add(1);
        self.slot.seq.store(next_even, Ordering::Release);
        next_even
    }

    /// Zero-RMW Boehm seqlock read for a mapping the reader holds PROT_READ:
    /// `s1 = load(Relaxed); fence(Acquire); payload = load(Relaxed); fence(Acquire); s2 = load(Relaxed)`.
    /// Rust guarantees only relaxed loads of at most 8 B on read-only pages, so there is no Acquire load.
    #[inline]
    pub fn try_read(&self) -> Option<[u64; 4]> {
        let s1 = self.slot.seq.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        if s1 == 0 || (s1 & 1) != 0 {
            return None;
        }
        let w0 = self.slot.payload[0].load(Ordering::Relaxed);
        let w1 = self.slot.payload[1].load(Ordering::Relaxed);
        let w2 = self.slot.payload[2].load(Ordering::Relaxed);
        let w3 = self.slot.payload[3].load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        let s2 = self.slot.seq.load(Ordering::Relaxed);
        if s1 == s2 {
            Some([w0, w1, w2, w3])
        } else {
            None
        }
    }

    /// Single-thread protocol simulation: one thread plays writer and reader and stops each inside the
    /// other. It checks the stamp rules, not the memory order. Returns (torn reads accepted, valid reads).
    pub fn simulate_interrupts_on_one_thread(trials: usize) -> (usize, usize) {
        let shm = SapphireFlightShm::new();
        let mut torn_accepted = 0usize;
        let mut valid_reads = 0usize;
        for t in 0..trials {
            let v = (t as u64).wrapping_add(1);
            let words = [v, v.wrapping_mul(3), v.wrapping_mul(7), v.wrapping_mul(11)];
            let mode = t % 3;
            if mode == 0 {
                // Clean publish + read
                shm.write(words);
                if let Some(got) = shm.try_read() {
                    if got != words {
                        torn_accepted += 1;
                    } else {
                        valid_reads += 1;
                    }
                }
            } else if mode == 1 {
                // Writer stopped after one payload word: the reader must reject. The next write starts from
                // the odd stamp this one leaves, as after a crash.
                shm.begin_write();
                shm.slot.payload[0].store(words[0], Ordering::Relaxed);
                if shm.try_read().is_some() {
                    torn_accepted += 1;
                }
            } else {
                // A whole update lands between the reader's s1 and s2.
                shm.write(words);
                let s1 = shm.slot.seq.load(Ordering::Relaxed);
                let w0 = shm.slot.payload[0].load(Ordering::Relaxed);
                let w1 = shm.slot.payload[1].load(Ordering::Relaxed);
                let next_words = [
                    v.wrapping_add(99),
                    v.wrapping_add(199),
                    v.wrapping_add(299),
                    v.wrapping_add(399),
                ];
                shm.write(next_words);
                let w2 = shm.slot.payload[2].load(Ordering::Relaxed);
                let w3 = shm.slot.payload[3].load(Ordering::Relaxed);
                let s2 = shm.slot.seq.load(Ordering::Relaxed);
                if s1 == s2 && [w0, w1, w2, w3] != words && [w0, w1, w2, w3] != next_words {
                    torn_accepted += 1;
                }
            }
        }
        (torn_accepted, valid_reads)
    }
}

pub struct Ed4FlameArena {
    pub ring: Vec<Ed4Span16>,
    pub stack_hashes: Vec<u64>,
    pub child_dur: Vec<u32>,
    pub buckets: Vec<FlameBucket32>,
    pub used_slots: Vec<u16>,
    /// "(other)": the time of all spans whose stack found no free bucket.
    pub other: FlameBucket32,
    pub domain_totals: [u64; O15_DOMAINS],
    /// Spans that found the ring full.
    pub dropped_spans: u32,
    /// Spans that found the bucket table full. Their time is in `other`.
    pub dropped_buckets: u32,
    /// Spans whose parent does not lie before them. They are folded as roots.
    pub bad_parent: u32,
    pub close_checkpoints: Vec<u64>,
    pub close_tail: Vec<u64>,
}

impl Ed4FlameArena {
    pub fn new() -> Self {
        Self {
            ring: Vec::with_capacity(O15_SPANS),
            stack_hashes: vec![0u64; O15_SPANS],
            child_dur: vec![0u32; O15_SPANS],
            buckets: vec![FlameBucket32::default(); O15_FLAME_CAP],
            used_slots: Vec::with_capacity(O15_FLAME_CAP),
            other: FlameBucket32::default(),
            domain_totals: [0u64; O15_DOMAINS],
            dropped_spans: 0,
            dropped_buckets: 0,
            bad_parent: 0,
            close_checkpoints: Vec::with_capacity(O15_CLOSE_TICKS_BENCH / O15_CLOSE_STRIDE),
            close_tail: Vec::with_capacity(O15_CLOSE_TAIL),
        }
    }

    pub fn resident_bytes(&self) -> usize {
        size_of::<Self>()
            + self.ring.capacity() * size_of::<Ed4Span16>()
            + self.stack_hashes.capacity() * size_of::<u64>()
            + self.child_dur.capacity() * size_of::<u32>()
            + self.buckets.capacity() * size_of::<FlameBucket32>()
            + self.used_slots.capacity() * size_of::<u16>()
            + (self.close_checkpoints.capacity() + self.close_tail.capacity()) * size_of::<u64>()
    }

    #[inline]
    pub fn reset(&mut self) {
        self.ring.clear();
        for &slot in &self.used_slots {
            self.buckets[slot as usize] = FlameBucket32::default();
        }
        self.used_slots.clear();
        self.other = FlameBucket32 { stack_hash: FLAME_OTHER, ..FlameBucket32::default() };
        self.domain_totals = [0u64; O15_DOMAINS];
        (self.dropped_spans, self.dropped_buckets, self.bad_parent) = (0, 0, 0);
        self.close_checkpoints.clear();
        self.close_tail.clear();
    }

    /// Moves the full chunk to `full` and starts an empty one whose time zero is `now_ns`. Every open span
    /// ends in the old chunk and begins again, with CONTINUED, in the new one. `open` holds the callers'
    /// handles, outermost first, and gets the new ones.
    pub fn swap_chunk(&mut self, now_ns: u32, open: &mut [u16], full: &mut Vec<Ed4Span16>) {
        for &slot in open.iter().filter(|s| **s != SPAN_NONE) {
            let sp = &mut self.ring[slot as usize];
            sp.dur_ns = now_ns.wrapping_sub(sp.start_rel_ns);
        }
        full.clear();
        full.extend_from_slice(&self.ring);
        self.ring.clear();
        for (i, &slot) in open.iter().enumerate().filter(|(_, s)| **s != SPAN_NONE) {
            let old = full[slot as usize];
            let live_before = |n: usize| open[..n].iter().filter(|s| **s != SPAN_NONE).count() as u16;
            // A parent that already ended, or was dropped, is not in the new chunk.
            let parent = open[..i].iter().position(|&s| s == old.parent_slot).filter(|_| old.parent_slot != SPAN_NONE);
            let orphan = if parent.is_none() && old.parent_slot != SPAN_NONE { SPAN_ORPHAN } else { 0 };
            self.ring.push(Ed4Span16 {
                start_rel_ns: 0,
                dur_ns: 0,
                parent_slot: parent.map_or(SPAN_NONE, live_before),
                flags: old.flags | SPAN_CONTINUED | orphan,
                ..old
            });
        }
        let mut next = 0u16;
        for slot in open.iter_mut().filter(|s| **s != SPAN_NONE) {
            *slot = next; // SPAN_NONE stays: the later children of a dropped span are orphans
            next += 1;
        }
    }

    /// Two passes over the chunk. The self times of all buckets and of `other` add up to the time of the roots.
    #[inline]
    pub fn fold_into_flamegraph(&mut self) -> u64 {
        let n = self.ring.len();
        self.child_dur[..n].fill(0);
        let mut ops = 0u64;
        // Pass 1: O(1) parent stack hash + O(1) child duration attribution
        for i in 0..n {
            let sp = self.ring[i];
            let track = (sp.track_depth >> 4) as usize;
            let p = sp.parent_slot as usize;
            let parent_hash = if p < i {
                self.child_dur[p] = self.child_dur[p].saturating_add(sp.dur_ns);
                self.stack_hashes[p]
            } else {
                self.bad_parent += u32::from(sp.parent_slot != SPAN_NONE);
                root_stack_hash(track)
            };
            self.stack_hashes[i] = child_stack_hash(parent_hash, sp.zone_id, track);
            ops += 1;
        }
        // Pass 2: Single-pass open-addressed FlameBucket32 insertion + multi-domain rollup
        for i in 0..n {
            let sp = self.ring[i];
            let key = self.stack_hashes[i];
            let self_ns = u64::from(sp.dur_ns.saturating_sub(self.child_dur[i]));
            let track = ((sp.track_depth >> 4) as usize) & (O15_DOMAINS - 1);
            self.domain_totals[track] = self.domain_totals[track].wrapping_add(self_ns);

            let mut idx = (key as usize) & O15_FLAME_MASK;
            let mut found = false;
            for _ in 0..O15_FLAME_CAP {
                ops += 1;
                let b = &mut self.buckets[idx];
                if b.stack_hash == 0 {
                    b.stack_hash = key;
                    self.used_slots.push(idx as u16);
                }
                if b.stack_hash == key {
                    b.add(sp.dur_ns, self_ns);
                    found = true;
                    break;
                }
                idx = (idx + 1) & O15_FLAME_MASK;
            }
            if !found {
                self.other.add(sp.dur_ns, self_ns);
                self.dropped_buckets += 1;
            }
        }
        ops
    }
}

impl FlameBucket32 {
    #[inline]
    fn add(&mut self, dur_ns: u32, self_ns: u64) {
        self.total_ns = self.total_ns.wrapping_add(u64::from(dur_ns));
        self.self_ns = self.self_ns.wrapping_add(self_ns);
        self.max_ns = self.max_ns.max(dur_ns);
        self.calls = self.calls.wrapping_add(1);
    }
}

#[inline]
fn root_stack_hash(track: usize) -> u64 {
    0x5A99_410E_0015_0001u64 ^ (track as u64)
}

/// Always odd, so it is never an empty bucket and never `FLAME_OTHER`.
#[inline]
fn child_stack_hash(parent: u64, zone_id: u16, track: usize) -> u64 {
    mix_u64(parent, (u64::from(zone_id) << 8) | track as u64) | 1
}

impl Ed4Span16 {
    /// Fuel in units of two, rounded up: a 98,304 chunk-op stage job is stored as 49,152.
    pub fn pack_fuel(fuel: u32) -> u16 {
        fuel.div_ceil(2).min(65_535) as u16
    }

    pub fn fuel(&self) -> u32 {
        u32::from(self.fuel_div2) * 2
    }
}

impl TraceSink for Ed4FlameArena {
    #[inline]
    fn begin_span(&mut self, parent: Option<u16>, zone_id: u16, track_depth: u8, flags: u8, now_ns: u32) -> u16 {
        let slot = self.ring.len();
        if slot >= O15_SPANS {
            self.dropped_spans += 1;
            return SPAN_NONE;
        }
        let orphan = if parent == Some(SPAN_NONE) { SPAN_ORPHAN } else { 0 };
        self.ring.push(Ed4Span16 {
            start_rel_ns: now_ns,
            dur_ns: 0,
            zone_id,
            parent_slot: parent.unwrap_or(SPAN_NONE),
            fuel_div2: 0,
            track_depth,
            flags: flags | orphan,
        });
        slot as u16
    }

    #[inline]
    fn end_span(&mut self, slot: u16, now_ns: u32, fuel: u32) {
        // `SPAN_NONE` is past every ring
        if let Some(sp) = self.ring.get_mut(slot as usize) {
            sp.dur_ns = now_ns.wrapping_sub(sp.start_rel_ns);
            sp.fuel_div2 = Ed4Span16::pack_fuel(fuel);
        }
    }
}

/// Close digest of one control. Both arms of O15 make it for every control.
#[inline]
fn close_digest(tick: usize) -> u64 {
    mix_u64(0x5A99_C105_E000_0001, tick as u64)
}

/// One checkpoint: BLAKE3-64 over the checkpoint before and the digests of its up to 16 controls.
fn close_checkpoint(prev: u64, digests: &[u64]) -> u64 {
    let mut block = [0u8; 8 + 8 * O15_CLOSE_STRIDE];
    block[..8].copy_from_slice(&prev.to_le_bytes());
    for (dst, d) in block[8..].chunks_exact_mut(8).zip(digests) {
        dst.copy_from_slice(&d.to_le_bytes());
    }
    blake3_hash64(0x15_16, &block[..8 + 8 * digests.len()])
}

/// The D41 close lane: one chained 8 B checkpoint every 16 controls, and the 8 B digest of each of the
/// newest 512 controls. Returns `(stored bytes, last checkpoint)`.
pub fn compute_chained_close_checkpoints(
    total_ticks: usize,
    out_buf: &mut Vec<u64>,
    tail: &mut Vec<u64>,
) -> (usize, u64) {
    out_buf.clear();
    tail.clear();
    let mut prev = 0u64;
    let mut digests = [0u64; O15_CLOSE_STRIDE];
    let mut tick = 0usize;
    while tick < total_ticks {
        let n = O15_CLOSE_STRIDE.min(total_ticks - tick);
        for (k, d) in digests[..n].iter_mut().enumerate() {
            *d = close_digest(tick + k);
            if tick + k + O15_CLOSE_TAIL >= total_ticks {
                tail.push(*d);
            }
        }
        prev = close_checkpoint(prev, &digests[..n]);
        out_buf.push(prev);
        tick += n;
    }
    ((out_buf.len() + tail.len()) * size_of::<u64>(), prev)
}

fn generate_o15_fixture() -> (Vec<Ed4Span16>, Vec<[u64; 4]>) {
    let mut rng = SplitMix64::new(0x5A99_410E_0015_F001);
    let mut spans = Vec::with_capacity(O15_SPANS);
    // 16 groups of 128 spans = 2,048 spans with realistic 4-level hierarchy across 8 domains
    let mut cursor_ns = 1_000u32;
    for g in 0..16usize {
        let track = (g % O15_DOMAINS) as u8;
        let root_idx = spans.len();
        let root_start = cursor_ns;
        spans.push(Ed4Span16 {
            start_rel_ns: root_start,
            dur_ns: 0, // patched below
            zone_id: (g % 8) as u16,
            parent_slot: SPAN_NONE,
            fuel_div2: Ed4Span16::pack_fuel(120),
            track_depth: (track << 4) | 1,
            flags: 0x01,
        });
        let mut root_dur = 200u32;
        for c in 0..7usize {
            let mid_idx = spans.len();
            let mid_start = cursor_ns;
            spans.push(Ed4Span16 {
                start_rel_ns: mid_start,
                dur_ns: 0,
                zone_id: 8 + (c % 4) as u16,
                parent_slot: root_idx as u16,
                fuel_div2: Ed4Span16::pack_fuel(40),
                track_depth: (track << 4) | 2,
                flags: 0x02,
            });
            let mut mid_dur = 80u32;
            for l in 0..17usize {
                if spans.len() >= O15_SPANS {
                    break;
                }
                let leaf_dur = 50 + (rng.next_u32() % 450);
                spans.push(Ed4Span16 {
                    start_rel_ns: cursor_ns,
                    dur_ns: leaf_dur,
                    zone_id: 24 + (l % 6) as u16,
                    parent_slot: mid_idx as u16,
                    fuel_div2: Ed4Span16::pack_fuel(8 + l as u32),
                    track_depth: (track << 4) | 3,
                    flags: 0x04,
                });
                cursor_ns = cursor_ns.wrapping_add(leaf_dur);
                mid_dur = mid_dur.wrapping_add(leaf_dur);
            }
            spans[mid_idx].dur_ns = mid_dur;
            root_dur = root_dur.wrapping_add(mid_dur);
        }
        // Fill remaining slots in group up to 128 as direct children of root
        while spans.len() < (g + 1) * 128 && spans.len() < O15_SPANS {
            let leaf_dur = 40 + (rng.next_u32() % 200);
            spans.push(Ed4Span16 {
                start_rel_ns: cursor_ns,
                dur_ns: leaf_dur,
                zone_id: 50 + ((spans.len() % 4) as u16),
                parent_slot: root_idx as u16,
                fuel_div2: Ed4Span16::pack_fuel(5),
                track_depth: (track << 4) | 2,
                flags: 0x08,
            });
            cursor_ns = cursor_ns.wrapping_add(leaf_dur);
            root_dur = root_dur.wrapping_add(leaf_dur);
        }
        spans[root_idx].dur_ns = root_dur;
    }

    let mut shm_frames = Vec::with_capacity(O15_SHM_FRAMES);
    for f in 0..O15_SHM_FRAMES {
        let base = rng.next_u64();
        shm_frames.push([
            f as u64,
            base,
            mix_u64(base, 1),
            mix_u64(base, 2),
        ]);
    }
    (spans, shm_frames)
}

/// Drives a sink with a recorded chunk: every span begins in slot order and ends in the opposite order, so
/// each child ends before its parent.
fn replay_spans<S: TraceSink>(sink: &mut S, spans: &[Ed4Span16]) {
    for sp in spans {
        let parent = (sp.parent_slot != SPAN_NONE).then_some(sp.parent_slot);
        sink.begin_span(parent, sp.zone_id, sp.track_depth, sp.flags, sp.start_rel_ns);
    }
    for (slot, sp) in spans.iter().enumerate().rev() {
        sink.end_span(slot as u16, sp.start_rel_ns.wrapping_add(sp.dur_ns), sp.fuel());
    }
}

/// Synthetic baseline for O15 (M6 has no trace of this kind):
/// 1. Mutex-locked JSON Begin/End event logger (`2 * N` events)
/// 2. Per-word `SeqCst` flight recorder (20 atomics and fences a frame)
/// 3. One pass for the child times, then a `HashMap` bucket rollup
/// 4. A close digest kept for every control
///
/// Both arms count one step for each span event, atomic, fence, fold step, close digest and checkpoint.
fn o15_baseline_run(
    spans: &[Ed4Span16],
    shm_frames: &[[u64; 4]],
) -> (HashMap<u64, FlameBucket32>, [u64; O15_DOMAINS], u64, u64, u64) {
    let log_mutex: Mutex<Vec<String>> = Mutex::new(Vec::with_capacity(spans.len() * 2));
    let mut work = 0u64;

    // 1. Mutex-locked Begin/End JSON string logging
    for (idx, sp) in spans.iter().enumerate() {
        let track = sp.track_depth >> 4;
        let begin = format!(
            "{{\"ph\":\"B\",\"id\":{idx},\"z\":{},\"p\":{},\"t\":{track},\"ts\":{}}}",
            sp.zone_id, sp.parent_slot, sp.start_rel_ns
        );
        let end = format!(
            "{{\"ph\":\"E\",\"id\":{idx},\"z\":{},\"dur\":{},\"fuel\":{}}}",
            sp.zone_id, sp.dur_ns, sp.fuel()
        );
        if let Ok(mut guard) = log_mutex.lock() {
            guard.push(begin);
            guard.push(end);
        }
        work += 2;
    }

    // 2. Per-word SeqCst flight-recorder barriers (10 to write a frame, 10 to read it)
    let shm_words = [
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
    ];
    let mut shm_acc = 0u64;
    for fr in shm_frames {
        shm_words[0].fetch_add(1, Ordering::SeqCst);
        for i in 0..4 {
            shm_words[i + 1].store(fr[i], Ordering::SeqCst);
            fence(Ordering::SeqCst);
        }
        shm_words[0].fetch_add(1, Ordering::SeqCst);
        // Reader with SeqCst fetch_add(0) + per-word SeqCst loads
        let s1 = shm_words[0].fetch_add(0, Ordering::SeqCst);
        let mut r = 0u64;
        for i in 0..4 {
            r ^= shm_words[i + 1].load(Ordering::SeqCst);
            fence(Ordering::SeqCst);
        }
        let s2 = shm_words[0].fetch_add(0, Ordering::SeqCst);
        if s1 == s2 {
            shm_acc = mix_u64(shm_acc, r);
        }
        work += 20;
    }

    // 3. Stack hashes and child times in one pass, then HashMap bucket aggregation
    let n = spans.len();
    let mut stack_hashes = vec![0u64; n];
    let mut child = vec![0u32; n];
    for (i, sp) in spans.iter().enumerate() {
        let track = (sp.track_depth >> 4) as usize;
        let p = sp.parent_slot as usize;
        let parent_hash = if p < i {
            child[p] = child[p].saturating_add(sp.dur_ns);
            stack_hashes[p]
        } else {
            root_stack_hash(track)
        };
        stack_hashes[i] = child_stack_hash(parent_hash, sp.zone_id, track);
        work += 1;
    }

    let mut map: HashMap<u64, FlameBucket32> = HashMap::new();
    let mut domain_totals = [0u64; O15_DOMAINS];
    for (i, sp) in spans.iter().enumerate() {
        let self_ns = u64::from(sp.dur_ns.saturating_sub(child[i]));
        let track = ((sp.track_depth >> 4) as usize) & (O15_DOMAINS - 1);
        domain_totals[track] = domain_totals[track].wrapping_add(self_ns);
        let key = stack_hashes[i];
        map.entry(key)
            .or_insert(FlameBucket32 { stack_hash: key, ..FlameBucket32::default() })
            .add(sp.dur_ns, self_ns);
        work += 1;
    }

    // 4. Dense per-tick 8 B close digests
    let mut dense_close = Vec::with_capacity(O15_CLOSE_TICKS_BENCH);
    for t in 0..O15_CLOSE_TICKS_BENCH {
        dense_close.push(close_digest(t));
        work += 1;
    }

    let json_bytes: usize = log_mutex
        .lock()
        .map(|g| g.iter().map(String::capacity).sum::<usize>() + g.capacity() * size_of::<String>())
        .unwrap_or(0);
    // A std HashMap holds at most 7 entries in 8 buckets, each an entry and one control byte.
    let map_bytes = (map.capacity() * 8 / 7).next_power_of_two() * (size_of::<(u64, FlameBucket32)>() + 1);
    let total_bytes = (json_bytes
        + map_bytes
        + dense_close.capacity() * size_of::<u64>()
        + stack_hashes.capacity() * size_of::<u64>()
        + child.capacity() * size_of::<u32>()
        + size_of_val(&shm_words)) as u64;

    let mut digest = mix_u64(shm_acc, dense_close[O15_CLOSE_TICKS_BENCH - 1]);
    for d in domain_totals {
        digest = mix_u64(digest, d);
    }
    (map, domain_totals, digest, work, total_bytes)
}

fn run_o15() -> KernelReport {
    let (spans, shm_frames) = generate_o15_fixture();

    // Pre-verify parity & negative controls outside timed loop
    let (base_map, base_domains, _base_dig, base_work, base_bytes) =
        o15_baseline_run(&spans, &shm_frames);

    let shm = SapphireFlightShm::new();
    let mut arena = Ed4FlameArena::new();
    let mut null_sink = NullSink;

    let o15_v2_step = |arena: &mut Ed4FlameArena, null_sink: &mut NullSink| -> (u64, u64) {
        arena.reset();
        replay_spans(arena, &spans);
        replay_spans(null_sink, &spans);
        let mut work = 2 * spans.len() as u64;
        let mut shm_acc = 0u64;
        for &fr in &shm_frames {
            shm.write(fr);
            if let Some(got) = shm.try_read() {
                shm_acc = mix_u64(shm_acc, got[0] ^ got[1] ^ got[2] ^ got[3]);
            }
            work += O15_SHM_OPS;
        }
        work += arena.fold_into_flamegraph();
        let (_chk_bytes, chk_h) = compute_chained_close_checkpoints(
            O15_CLOSE_TICKS_BENCH,
            &mut arena.close_checkpoints,
            &mut arena.close_tail,
        );
        work += (O15_CLOSE_TICKS_BENCH + arena.close_checkpoints.len()) as u64;

        let mut dig = mix_u64(shm_acc, chk_h);
        for d in arena.domain_totals {
            dig = mix_u64(dig, d);
        }
        (dig, work)
    };

    let (v2_dig, v2_work) = o15_v2_step(&mut arena, &mut null_sink);

    // Exact semantic parity checks
    let mut flame_exact = arena.used_slots.len() == base_map.len()
        && (arena.dropped_spans, arena.dropped_buckets, arena.bad_parent) == (0, 0, 0);
    let bucket_count = arena.used_slots.len();
    let mut total_self = 0u64;
    for &slot in &arena.used_slots {
        let b = arena.buckets[slot as usize];
        total_self = total_self.wrapping_add(b.self_ns);
        match base_map.get(&b.stack_hash) {
            Some(ref_b) => {
                if *ref_b != b {
                    flame_exact = false;
                }
            }
            None => flame_exact = false,
        }
    }
    let root_total: u64 = spans
        .iter()
        .filter(|s| s.parent_slot == SPAN_NONE)
        .map(|s| u64::from(s.dur_ns))
        .sum();
    let domain_exact = arena.domain_totals == base_domains && total_self == root_total;

    // Stamp rules only: `o15_two_threads_never_read_a_torn_frame` has the real second thread.
    let (torn_accepted, valid_reads) = SapphireFlightShm::simulate_interrupts_on_one_thread(10_000);
    // 57,240 controls (15.9 min at 60 Hz): 3,578 x 8 B + 512 x 8 B = 32,720 B (31.95 KiB), D41's close lane
    let mut full_close_buf = Vec::with_capacity(3578);
    let mut full_tail_buf = Vec::with_capacity(O15_CLOSE_TAIL);
    let (full_close_bytes, full_close_hash) =
        compute_chained_close_checkpoints(57_240, &mut full_close_buf, &mut full_tail_buf);

    let invariant_ok = flame_exact
        && domain_exact
        && torn_accepted == 0
        && valid_reads > 3000
        && size_of::<NullSink>() == 0
        && size_of::<BoehmFlightSlot40>() == 40
        && size_of::<Ed4Span16>() == 16
        && size_of::<FlameBucket32>() == 32
        && full_close_bytes == 32_720;

    let v2_bytes = (arena.resident_bytes() + size_of::<BoehmFlightSlot40>()) as u64;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        2,
        6,
        || {
            let (_, _, d, _, _) = o15_baseline_run(&spans, &shm_frames);
            d
        },
        || {
            let (d, _) = o15_v2_step(&mut arena, &mut null_sink);
            d
        },
    );
    let _ = black_box_u64(base_ret ^ v2_ret);

    let digest = mix_u64(
        mix_u64(v2_dig, full_close_hash),
        mix_u64(total_self, bucket_count as u64),
    );

    KernelReport {
        id: "O15",
        name: "debug_seqlock_trace_flamegraph_v2",
        subsystem: "D41/ED4/ST7",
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
            "seqlock one-thread simulation torn={torn_accepted}/10000 buckets={bucket_count} domains=8 close_57k={full_close_bytes}B NullSink=0B",
        ),
    }
}

// ============================================================================
// O16: 6-Domain 60-Tick Keyframe Scrubber, O(log T) Bisector, ddmin & LOP_BREAK
// ============================================================================

const O16_STRIPES: usize = 64;
const O16_DOMAINS: usize = 6; // 0:Physics, 1:ECS, 2:Luau, 3:Wasm, 4:Slice26, 5:UI/Audio
const O16_TICKS: usize = 3600;
const O16_KF_STRIDE: usize = 60;
const O16_KF_COUNT: usize = O16_TICKS / O16_KF_STRIDE; // 60 keyframes
const O16_DDMIN_EVENTS: usize = 96;
const O16_MEMO_SLOTS: usize = 16;
const O16_NO_PARENT: u16 = u16::MAX;
const O16_FAIL_ENTITY: u32 = 402;

/// `entity_id` and `pc` of a result whose run was not traced.
pub const WRITER_UNKNOWN: (u32, u32) = (u32::MAX, 0);
/// Last writer of each stripe: (entity, pc).
pub type WriterTrace = [(u32, u32); O16_STRIPES];

#[derive(Clone, Copy, Debug)]
pub struct SimEvent16 {
    pub tick: u32,
    pub entity_id: u32,
    pub pc: u32,
    pub stripe_id: u8,
    pub payload: u8,
    /// Index of the event that caused this one, `O16_NO_PARENT` for none. The product takes it from the
    /// `CausalParentTag` of the event.
    pub causal_parent: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct DesyncInjection {
    pub tick: usize,
    pub domain: u8,
    pub stripe_id: u16,
    pub entity_id: u32,
    pub pc: u32,
}

#[derive(Clone, Copy)]
pub struct SixDomainState {
    pub stripes: [u64; O16_STRIPES],
}

impl SixDomainState {
    pub fn genesis() -> Self {
        let mut s = [0u64; O16_STRIPES];
        let mut rng = SplitMix64::new(0x5A99_410E_0016_0001);
        for slot in &mut s {
            *slot = rng.next_u64();
        }
        Self { stripes: s }
    }

    #[inline]
    pub fn domain_range(domain: usize) -> (usize, usize) {
        match domain {
            0 => (0, 11),  // Physics
            1 => (11, 22), // ECS
            2 => (22, 33), // Luau
            3 => (33, 44), // Wasm
            4 => (44, 54), // Slice26
            _ => (54, 64), // UI/Audio
        }
    }

    #[inline]
    pub fn stripe_to_domain(stripe: usize) -> u8 {
        if stripe < 11 {
            0
        } else if stripe < 22 {
            1
        } else if stripe < 33 {
            2
        } else if stripe < 44 {
            3
        } else if stripe < 54 {
            4
        } else {
            5
        }
    }

    #[inline]
    pub fn step_tick(&mut self, tick: usize, inj: Option<DesyncInjection>) {
        self.step_tick_traced(tick, inj, None);
    }

    /// One tick. With a trace, every write leaves its entity and pc at its stripe.
    #[inline]
    pub fn step_tick_traced(&mut self, tick: usize, inj: Option<DesyncInjection>, mut trace: Option<&mut WriterTrace>) {
        let mut wrote = |stripe: usize, entity: u32, pc: u32| {
            if let Some(t) = trace.as_deref_mut() {
                t[stripe] = (entity, pc);
            }
        };
        // Deterministic 6-domain coupled tick step
        let t = tick as u64;
        let p_idx = tick & 63;
        let next_idx = (tick + 7) & 63;
        let v = mix_u64(self.stripes[p_idx], t.wrapping_mul(0x9E37_79B9) ^ self.stripes[next_idx]);
        self.stripes[p_idx] = v;
        wrote(p_idx, 1_000 + p_idx as u32, 0x1000);
        // Touch one stripe in each of the 6 domains
        for d in 0..O16_DOMAINS {
            let (lo, hi) = Self::domain_range(d);
            let idx = lo + (tick % (hi - lo));
            self.stripes[idx] = mix_u64(self.stripes[idx], t ^ (d as u64) ^ (v >> 13));
            wrote(idx, 2_000 + idx as u32, 0x2000 + d as u32);
        }
        if let Some(d) = inj {
            if tick == d.tick {
                let s = (d.stripe_id as usize) & 63;
                self.stripes[s] ^= 1u64 << ((d.pc & 63) as u32);
                wrote(s, d.entity_id, d.pc);
            }
        }
    }

    /// Digest of the state before `tick`.
    #[inline]
    pub fn digest(&self, tick: usize) -> u64 {
        self.keyframe_header(tick, 0).combined()
    }

    #[inline]
    pub fn keyframe_header(&self, tick: usize, chain_digest: u64) -> UnifiedKeyframe64 {
        let mut dom = [0u64; O16_DOMAINS];
        for (d, slot) in dom.iter_mut().enumerate() {
            let (lo, hi) = Self::domain_range(d);
            let mut acc = 0x1600_0000_0000_0001u64 ^ (d as u64);
            for i in lo..hi {
                acc = mix_u64(acc, self.stripes[i]);
            }
            *slot = acc;
        }
        UnifiedKeyframe64 { tick: tick as u64, chain_digest, domain_digests: dom }
    }
}

impl UnifiedKeyframe64 {
    /// Digest of the state at this tick, made from the six domain digests.
    #[inline]
    pub fn combined(&self) -> u64 {
        self.domain_digests.iter().fold(0x5A99_410E_0016_CAFEu64 ^ self.tick, |acc, &d| mix_u64(acc, d))
    }
}

pub const LOP_BREAK: u8 = 1;

/// Code words of one Luau 0.740 instruction: 2 when an AUX word follows (`Luau::getOpLength`).
pub fn luau_op_length(op: u8) -> usize {
    match op {
        7 | 8 | 12 | 15 | 16 | 20 | 27..=32 | 53 | 55 | 58 | 60 | 66 | 74 | 75 | 77..=80 | 83..=88 | 90 => 2,
        _ => 1,
    }
}

/// Luau 0.740 `LOP_BREAK` with the `Proto::debuginsn` guard.
/// Stock `LOP_BREAK` reads `Proto::debuginsn[pc]`, which is NULL at `debugLevel = 0` until a debugger fills
/// it. `debuginsn` holds one opcode byte for each code word, not a copy of the words.
#[derive(Clone, Debug)]
pub struct LuauProto {
    pub code: Vec<u32>,
    pub debug_level: u8,
    pub debuginsn: Option<Vec<u8>>,
}

impl LuauProto {
    pub fn stripped_shipping(code: Vec<u32>) -> Self {
        Self {
            code,
            debug_level: 0,
            debuginsn: None,
        }
    }

    /// Patches the opcode byte of the instruction at `pc` to `LOP_BREAK`; its operands stay in place.
    /// Refuses a proto without `debuginsn` (the VM would read NULL) and an AUX word (it is data).
    pub fn arm_breakpoint_checked(&mut self, pc: usize) -> Result<(), &'static str> {
        if pc >= self.code.len() {
            return Err("pc out of bounds");
        }
        let Some(ops) = &self.debuginsn else {
            return Err("debugLevel=0 missing Proto::debuginsn (NULL deref prevented)");
        };
        let mut at = 0usize;
        while at < pc {
            at += luau_op_length(ops[at]);
        }
        if at != pc {
            return Err("pc is an AUX word, not an instruction");
        }
        self.code[pc] = (self.code[pc] & !0xFF) | u32::from(LOP_BREAK);
        Ok(())
    }

    /// Creates a dev-only private clone with `debuginsn` filled from the original bytecode.
    pub fn clone_for_dev_breakpoints(&self) -> Self {
        Self {
            code: self.code.clone(),
            debug_level: self.debug_level,
            debuginsn: Some(self.code.iter().map(|&w| w as u8).collect()),
        }
    }

    /// Runs a recursive countdown script without ever unpatching `LOP_BREAK`.
    /// Returns the final value; `hits` counts the breakpoints reached.
    pub fn execute_recursive(&self, depth: u32, acc: u64, hits: &mut u32) -> Result<u64, &'static str> {
        let mut cur = acc;
        let mut pc = 0usize;
        while pc < self.code.len() {
            let word = self.code[pc];
            let insn = if word as u8 == LOP_BREAK {
                *hits += 1;
                match self.debuginsn {
                    Some(ref ops) => (word & !0xFF) | u32::from(ops[pc]),
                    None => return Err("NULL debuginsn deref trapped"),
                }
            } else {
                word
            };
            cur = mix_u64(cur, u64::from(insn) ^ u64::from(depth));
            let len = luau_op_length(insn as u8);
            if len == 2 {
                cur = mix_u64(cur, u64::from(self.code[pc + 1]));
            }
            if pc == 1 && depth > 1 {
                cur = self.execute_recursive(depth - 1, cur, hits)?;
            }
            pc += len;
        }
        Ok(cur)
    }
}

/// Keyframe headers and snapshots of one run. The chain takes the state digest of every tick, so two chains
/// that differ once differ for ever, even when the states agree again later (BLAKE3 in the product).
fn build_o16_keyframes(
    step: impl Fn(&mut SixDomainState, usize),
) -> (Vec<UnifiedKeyframe64>, Vec<SixDomainState>) {
    let mut state = SixDomainState::genesis();
    let mut headers = Vec::with_capacity(O16_KF_COUNT);
    let mut snaps = Vec::with_capacity(O16_KF_COUNT);
    let mut chain = state.digest(0);
    for tick in 0..O16_TICKS {
        if tick % O16_KF_STRIDE == 0 {
            headers.push(state.keyframe_header(tick, chain));
            snaps.push(state);
        }
        step(&mut state, tick);
        chain = mix_u64(chain, state.digest(tick + 1));
    }
    (headers, snaps)
}

/// 3-phase O(log T) binary desync bisector over chained 60-tick keyframes. `step_a` and `step_b` run one
/// tick of each build again; `step_b` fills the writer trace when it is given one. Finds the tick, the
/// domain and the stripe. The entity and the pc come from the trace, or are `WRITER_UNKNOWN` without one.
pub fn bisect_desync_v2(
    kf_a_hdr: &[UnifiedKeyframe64],
    kf_a_snap: &[SixDomainState],
    kf_b_hdr: &[UnifiedKeyframe64],
    step_a: impl Fn(&mut SixDomainState, usize),
    step_b: impl Fn(&mut SixDomainState, usize, Option<&mut WriterTrace>),
    traced: bool,
) -> (BisectResult32, u64) {
    let mut work = 0u64;
    let mut probes = 0u16;

    // Phase 1: Binary search over the chained digests for the first keyframe after the divergence
    let mut lo = 0usize;
    let mut hi = kf_a_hdr.len(); // exclusive: first kf where A != B
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1);
        probes += 1;
        work += 1;
        if kf_a_hdr[mid].chain_digest == kf_b_hdr[mid].chain_digest {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo == 0 {
        // The starting worlds differ: there is no common state to replay from.
        return (BisectResult32 { probes, matched: 2, ..BisectResult32::default() }, work);
    }
    let window_kf = lo - 1;
    let start_tick = window_kf * O16_KF_STRIDE;
    let end_tick = (start_tick + O16_KF_STRIDE).min(O16_TICKS);

    // Phase 2: Step <= 60 ticks from the restored keyframe and compare the states
    let mut st_a = kf_a_snap[window_kf];
    let mut st_b = kf_a_snap[window_kf];
    let mut trace: WriterTrace = [WRITER_UNKNOWN; O16_STRIPES];
    for tick in start_tick..end_tick {
        step_a(&mut st_a, tick);
        step_b(&mut st_b, tick, traced.then_some(&mut trace));
        work += 3; // two steps, one comparison
        let ha = st_a.keyframe_header(tick + 1, 0);
        let hb = st_b.keyframe_header(tick + 1, 0);
        if ha.combined() != hb.combined() {
            // Phase 3: Pinpoint the domain and the stripe
            let mut dom = 0u8;
            for d in 0..O16_DOMAINS {
                work += 1;
                if ha.domain_digests[d] != hb.domain_digests[d] {
                    dom = d as u8;
                    break;
                }
            }
            let (s_lo, s_hi) = SixDomainState::domain_range(dom as usize);
            let mut stripe_id = s_lo as u16;
            let mut diff_bits = 0u64;
            for s in s_lo..s_hi {
                work += 1;
                if st_a.stripes[s] != st_b.stripes[s] {
                    stripe_id = s as u16;
                    diff_bits = st_a.stripes[s] ^ st_b.stripes[s];
                    break;
                }
            }
            let (entity_id, pc) = trace[stripe_id as usize];
            let witness = blake3_hash64(
                0x16_01,
                &(tick as u64).to_le_bytes(),
            );
            return (
                BisectResult32 {
                    diverge_tick: tick as u64,
                    witness_digest: mix_u64(witness, diff_bits),
                    entity_id,
                    pc,
                    stripe_id,
                    probes,
                    domain: dom,
                    matched: 1,
                    _zero: [0; 2],
                },
                work,
            );
        }
    }
    (BisectResult32 { probes, ..BisectResult32::default() }, work)
}

/// M6's checksum trail (`sapphire_gameplay::replay::checksums::Trail`): 8 B for the starting world and for
/// the state after every tick, 3,601 x 8 B = 28,808 B.
fn build_o16_trail(step: impl Fn(&mut SixDomainState, usize)) -> Vec<u64> {
    let mut state = SixDomainState::genesis();
    let mut trail = Vec::with_capacity(O16_TICKS + 1);
    trail.push(state.digest(0));
    for tick in 0..O16_TICKS {
        step(&mut state, tick);
        trail.push(state.digest(tick + 1));
    }
    trail
}

/// O16 baseline, as M6's `first_difference`: compares the recorded trail with the other run's checksums in
/// tick order. It finds the tick that diverged and nothing more. Returns `(tick, comparisons)`.
fn first_difference_m6(recorded: &[u64], actual: &[u64]) -> (Option<usize>, u64) {
    match recorded.iter().zip(actual).position(|(a, b)| a != b) {
        Some(i) => (Some(i.saturating_sub(1)), i as u64 + 1), // state i is the one after tick i - 1
        None => (None, recorded.len() as u64),
    }
}

fn generate_o16_ddmin_events() -> (Vec<SimEvent16>, [usize; 3]) {
    let mut rng = SplitMix64::new(0x5A99_410E_0016_DD01);
    let mut evs: Vec<SimEvent16> = Vec::with_capacity(O16_DDMIN_EVENTS);
    // Every ninth event from 2 on belongs to the failing entity and is caused by the one before it. The
    // failure is seen at event 83; it needs 11, 47 and 83 in this order.
    let triggers = [11usize, 47usize, 83usize];
    for i in 0..O16_DDMIN_EVENTS {
        let in_cone = i % 9 == 2;
        let step = if in_cone { 9 } else { 7 };
        let causal_parent = match i.checked_sub(step) {
            Some(p) if (p % 9 == 2) == in_cone => p as u16,
            _ => O16_NO_PARENT,
        };
        let stripe_id = if in_cone { 25u8 } else { (rng.next_u32() % 64) as u8 };
        evs.push(SimEvent16 {
            tick: (i as u32) * 32 + 5,
            entity_id: if in_cone { O16_FAIL_ENTITY } else { 100 + (i as u32) },
            pc: 0x100 + (i as u32) * 4,
            stripe_id,
            payload: if i == triggers[0] {
                0xA1
            } else if i == triggers[1] {
                0xB2
            } else if i == triggers[2] {
                0xC3
            } else {
                (rng.next_u32() & 0x7F) as u8
            },
            causal_parent,
        });
    }
    (evs, triggers)
}

/// Evaluates whether a subset of events reproduces the deterministic 3-step failure witness.
/// Also returns `(reproduces, work_steps, final_state_hash)`.
fn eval_ddmin_subset(
    events: &[SimEvent16],
    subset: &[u16],
    prefix_stage: u8,
    prefix_acc: u64,
    start_pos: usize,
) -> (bool, u64, u64, u8) {
    let mut stage = prefix_stage;
    let mut acc = prefix_acc;
    let mut work = 0u64;
    for &idx in &subset[start_pos..] {
        let ev = events[idx as usize];
        // Each replayed event simulates a deterministic step over its domain
        acc = mix_u64(acc, u64::from(ev.tick) ^ (u64::from(ev.payload) << 32) ^ u64::from(ev.pc));
        acc = mix_u64(acc, u64::from(ev.entity_id));
        work += 4;
        if ev.entity_id == O16_FAIL_ENTITY {
            if stage == 0 && ev.payload == 0xA1 {
                stage = 1;
            } else if stage == 1 && ev.payload == 0xB2 {
                stage = 2;
            } else if stage == 2 && ev.payload == 0xC3 {
                stage = 3;
            }
        }
    }
    (stage == 3, work, acc, stage)
}

/// Unmemoized flat Zeller ddmin baseline (replays every candidate from event 0 across all 96 events).
fn ddmin_baseline(events: &[SimEvent16]) -> (Vec<u16>, u64) {
    let count = u16::try_from(events.len()).expect("baseline event index limit");
    let mut cur: Vec<u16> = (0..count).collect();
    let mut n = 2usize;
    let mut work = 0u64;
    while cur.len() >= 2 {
        let chunk_len = (cur.len() + n - 1) / n;
        let mut reduced = false;
        // Try complements first, then chunks
        for i in 0..n {
            let start = i * chunk_len;
            if start >= cur.len() {
                break;
            }
            let end = if start + chunk_len < cur.len() {
                start + chunk_len
            } else {
                cur.len()
            };
            let mut comp = Vec::with_capacity(cur.len() - (end - start));
            comp.extend_from_slice(&cur[..start]);
            comp.extend_from_slice(&cur[end..]);
            let (fails, w, _, _) = eval_ddmin_subset(events, &comp, 0, 0x5A99_DD00, 0);
            work += w;
            if fails {
                cur = comp;
                n = if n > 2 { n - 1 } else { 2 };
                reduced = true;
                break;
            }
        }
        if !reduced {
            if n >= cur.len() {
                break;
            }
            n = if n * 2 < cur.len() { n * 2 } else { cur.len() };
        }
    }
    (cur, work)
}

/// Reusable scratch for zero-alloc causal-cone prefix-memoized Zeller `ddmin-Replay`.
pub struct DdminReplayScratch {
    pub cur: Vec<u16>,
    pub memo_hdr: [DdminMemoEntry32; O16_MEMO_SLOTS],
    pub memo_stage: [u8; O16_MEMO_SLOTS],
    pub memo_cursor: usize,
}

impl DdminReplayScratch {
    pub fn new() -> Self {
        Self::with_capacity(O16_DDMIN_EVENTS as u16)
    }

    pub fn with_capacity(max_events: u16) -> Self {
        Self {
            cur: Vec::with_capacity(usize::from(max_events)),
            memo_hdr: [DdminMemoEntry32::default(); O16_MEMO_SLOTS],
            memo_stage: [0u8; O16_MEMO_SLOTS],
            memo_cursor: 0,
        }
    }

    /// Minimizes the events that make `failure_event` fail. It starts from the causal ancestors of that
    /// event and tests them first: when they do not fail alone (a missing or wrong causal tag), it starts
    /// from all events. The result is 1-minimal and always fails; on an error `cur` holds no result.
    pub fn minimize(&mut self, events: &[SimEvent16], failure_event: u16) -> Result<u64, &'static str> {
        self.cur.clear();
        // u16::MAX denotes a missing parent, so the last usable ordinal is 65,534.
        let count = u16::try_from(events.len()).map_err(|_| "event index limit")?;
        if usize::from(failure_event) >= events.len() {
            return Err("no such event");
        }
        if events.len() > self.cur.capacity() { return Err("event scratch limit"); }
        for m in &mut self.memo_hdr {
            m.valid = 0;
        }
        self.memo_cursor = 0;

        let mut work = 0u64;
        let mut at = failure_event;
        while at != O16_NO_PARENT {
            self.cur.push(at);
            work += 1;
            let parent = events[at as usize].causal_parent;
            at = if parent < at { parent } else { O16_NO_PARENT }; // a cause comes first, so this ends
        }
        self.cur.reverse();
        let (fails, w, _, _) = eval_ddmin_subset(events, &self.cur, 0, 0x5A99_DD00, 0);
        work += w;
        if !fails {
            self.cur.clear();
            self.cur.extend(0..count);
            let (fails, w, _, _) = eval_ddmin_subset(events, &self.cur, 0, 0x5A99_DD00, 0);
            work += w;
            if !fails {
                self.cur.clear();
                return Err("the recorded events do not fail");
            }
        }

        let mut n = 2usize;

        while self.cur.len() >= 2 {
            let chunk_len = (self.cur.len() + n - 1) / n;
            let mut reduced = false;
            for i in 0..n {
                let start = i * chunk_len;
                if start >= self.cur.len() {
                    break;
                }
                let end = if start + chunk_len < self.cur.len() {
                    start + chunk_len
                } else {
                    self.cur.len()
                };
                // The candidate is cur[..start] followed by cur[end..]. Every
                // valid checkpoint is an exact prefix of cur by construction:
                // the first successful cut invalidates everything past its start.
                // Reuse the longest retained prefix. Hash equality never proves identity.
                let (mut pos, mut stage, mut acc, mut hash) = (0, 0, 0x5A99_DD00, 0x5A99_410E_0016_9999);
                if start != 0 {
                    for (slot, m) in self.memo_hdr.iter().enumerate() {
                        let len = m.prefix_len as usize;
                        if m.valid != 0 && pos < len && len <= start {
                            (pos, stage, acc, hash) = (len, self.memo_stage[slot], m.state_digest, m.prefix_hash);
                            if pos == start { break; }
                        }
                    }
                }
                if pos < start {
                    let extra = &self.cur[pos..start];
                    let (_, pw, new_acc, new_stage) = eval_ddmin_subset(events, extra, stage, acc, 0);
                    work += pw + extra.len() as u64;
                    for &idx in extra { hash = mix_u64(hash, u64::from(idx)); }
                    (stage, acc) = (new_stage, new_acc);
                    let slot = self.memo_cursor % O16_MEMO_SLOTS;
                    self.memo_cursor += 1;
                    self.memo_hdr[slot] = DdminMemoEntry32 {
                        prefix_hash: hash,
                        state_digest: acc,
                        prefix_len: start as u32,
                        last_tick: events[self.cur[start - 1] as usize].tick,
                        state_slot: slot as u16,
                        valid: 1,
                        _pad: [0; 5],
                    };
                    self.memo_stage[slot] = stage;
                }
                let (fails, w, _, _) = eval_ddmin_subset(events, &self.cur[end..], stage, acc, 0);
                work += w;
                if fails {
                    for m in &mut self.memo_hdr {
                        if m.prefix_len as usize > start { m.valid = 0; }
                    }
                    self.cur.drain(start..end);
                    n = if n > 2 { n - 1 } else { 2 };
                    reduced = true;
                    break;
                }
            }
            if !reduced {
                if n >= self.cur.len() {
                    break;
                }
                n = if n * 2 < self.cur.len() {
                    n * 2
                } else {
                    self.cur.len()
                };
            }
        }
        Ok(work)
    }
}

/// Verifies that a minimized event subset is provably 1-minimal:
/// (1) the subset reproduces the failure, AND (2) dropping ANY single element stops reproducing!
pub fn verify_one_minimal(events: &[SimEvent16], subset: &[u16]) -> bool {
    if events.len() > usize::from(O16_NO_PARENT)
        || subset.iter().any(|&i| usize::from(i) >= events.len())
        || subset.windows(2).any(|w| w[0] >= w[1])
    {
        return false;
    }
    let (repro, _, _, _) = eval_ddmin_subset(events, subset, 0, 0x5A99_DD00, 0);
    if !repro || subset.is_empty() {
        return false;
    }
    let mut drop_one = Vec::with_capacity(subset.len().saturating_sub(1));
    for skip in 0..subset.len() {
        drop_one.clear();
        for (i, &v) in subset.iter().enumerate() {
            if i != skip {
                drop_one.push(v);
            }
        }
        let (still_repro, _, _, _) = eval_ddmin_subset(events, &drop_one, 0, 0x5A99_DD00, 0);
        if still_repro {
            return false;
        }
    }
    true
}

fn scrub_from_keyframes(kf_snaps: &[SixDomainState], target_tick: usize) -> (SixDomainState, u64) {
    let kf_idx = target_tick / O16_KF_STRIDE;
    let mut st = kf_snaps[kf_idx];
    let start = kf_idx * O16_KF_STRIDE;
    let mut work = 0u64;
    for t in start..target_tick {
        st.step_tick(t, None);
        work += 1;
    }
    (st, work)
}

fn scrub_from_genesis(target_tick: usize) -> (SixDomainState, u64) {
    let mut st = SixDomainState::genesis();
    for t in 0..target_tick {
        st.step_tick(t, None);
    }
    (st, target_tick as u64)
}

fn run_o16() -> KernelReport {
    let inj = DesyncInjection {
        tick: 2743,
        domain: 3, // Wasm domain
        stripe_id: 37,
        entity_id: 7_301,
        pc: 0x0400 | 19,
    };
    let step_a = |st: &mut SixDomainState, tick: usize| st.step_tick(tick, None);
    let step_b = |st: &mut SixDomainState, tick: usize, trace: Option<&mut WriterTrace>| {
        st.step_tick_traced(tick, Some(inj), trace)
    };
    let trail_a = build_o16_trail(step_a);
    let trail_b = build_o16_trail(|st, tick| step_b(st, tick, None));
    let (kf_a_hdr, kf_a_snap) = build_o16_keyframes(step_a);
    let (kf_b_hdr, _kf_b_snap) = build_o16_keyframes(|st, tick| step_b(st, tick, None));
    let (dd_events, triggers) = generate_o16_ddmin_events();
    let failure_event = triggers[2] as u16;
    let scrub_targets = [1187usize, 2459usize, 3113usize, 3581usize];

    let (base_tick, base_bisect_w) = first_difference_m6(&trail_a, &trail_b);
    let (base_dd_min, base_dd_w) = ddmin_baseline(&dd_events);
    let mut base_scrub_w = 0u64;
    let mut base_scrub_dig = 0u64;
    for &t in &scrub_targets {
        let (st, w) = scrub_from_genesis(t);
        base_scrub_w += w;
        base_scrub_dig = mix_u64(base_scrub_dig, st.digest(t));
    }
    let base_work = base_bisect_w + base_dd_w + base_scrub_w;

    let mut dd_scratch = DdminReplayScratch::new();
    let (v2_bisect, v2_bisect_w) = bisect_desync_v2(&kf_a_hdr, &kf_a_snap, &kf_b_hdr, step_a, step_b, true);
    let v2_dd_w = dd_scratch.minimize(&dd_events, failure_event).unwrap_or(0);
    let mut v2_scrub_w = 0u64;
    let mut v2_scrub_dig = 0u64;
    for &t in &scrub_targets {
        let (st, w) = scrub_from_keyframes(&kf_a_snap, t);
        v2_scrub_w += w;
        v2_scrub_dig = mix_u64(v2_scrub_dig, st.digest(t));
    }
    let v2_work = v2_bisect_w + v2_dd_w + v2_scrub_w;

    // Verify LOP_BREAK Proto::debuginsn guard + recursive execution without unpatching
    let mut stripped = LuauProto::stripped_shipping(vec![0x11, 0x22, 0x33, 0x44]);
    let null_guard_ok = stripped.arm_breakpoint_checked(1).is_err();
    let mut dev_proto = stripped.clone_for_dev_breakpoints();
    let dev_arm_ok = dev_proto.arm_breakpoint_checked(1).is_ok();
    let mut bp_hits = 0u32;
    let rec_bp = dev_proto.execute_recursive(5, 0x5A99, &mut bp_hits);
    let mut no_bp_hits = 0u32;
    let rec_plain = stripped.execute_recursive(5, 0x5A99, &mut no_bp_hits);
    let lop_break_ok = null_guard_ok
        && dev_arm_ok
        && bp_hits == 5
        && rec_bp.is_ok()
        && rec_bp == rec_plain;

    // The tick against M6's trail; the rest, which M6 does not find, against the fault that was put in.
    let bisect_exact = v2_bisect.matched == 1
        && Some(v2_bisect.diverge_tick as usize) == base_tick
        && v2_bisect.domain == inj.domain
        && v2_bisect.stripe_id == inj.stripe_id
        && (v2_bisect.entity_id, v2_bisect.pc) == (inj.entity_id, inj.pc);
    let ddmin_exact = dd_scratch.cur == base_dd_min && verify_one_minimal(&dd_events, &dd_scratch.cur);
    let sminrepro_bytes = dd_scratch.cur.len() * size_of::<SimEvent16>() + 64;
    let invariant_ok = bisect_exact
        && v2_scrub_dig == base_scrub_dig
        && ddmin_exact
        && sminrepro_bytes <= 4096
        && lop_break_ok;

    // Each arm bills what it keeps. M6 keeps one trail of 8 B a tick and no snapshot, so it scrubs from
    // tick 0. Run B's own trail is left out of the M6 bill, which is the strict side for v2.
    let snapshot_bytes = kf_a_snap.capacity() * size_of::<SixDomainState>();
    let base_bytes = (trail_a.capacity() * size_of::<u64>()
        + O16_DDMIN_EVENTS * 2 * size_of::<u16>()) as u64;
    let v2_bytes = (kf_a_hdr.capacity() * size_of::<UnifiedKeyframe64>()
        + kf_b_hdr.capacity() * size_of::<UnifiedKeyframe64>()
        + snapshot_bytes
        + dd_scratch.cur.capacity() * size_of::<u16>()
        + size_of::<[DdminMemoEntry32; O16_MEMO_SLOTS]>()
        + size_of::<[u8; O16_MEMO_SLOTS]>()
        + sminrepro_bytes) as u64;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        2,
        6,
        || {
            let (b, _) = first_difference_m6(&trail_a, &trail_b);
            let (m, _) = ddmin_baseline(&dd_events);
            let mut d = mix_u64(b.unwrap_or(0) as u64, m.len() as u64);
            for &t in &scrub_targets {
                let (st, _) = scrub_from_genesis(t);
                d = mix_u64(d, st.stripes[0]);
            }
            d
        },
        || {
            let (b, _) = bisect_desync_v2(&kf_a_hdr, &kf_a_snap, &kf_b_hdr, step_a, step_b, true);
            let _ = dd_scratch.minimize(&dd_events, failure_event);
            let mut d = mix_u64(b.witness_digest, dd_scratch.cur.len() as u64);
            for &t in &scrub_targets {
                let (st, _) = scrub_from_keyframes(&kf_a_snap, t);
                d = mix_u64(d, st.stripes[0]);
            }
            d
        },
    );
    let _ = black_box_u64(base_ret ^ v2_ret);

    let digest = mix_u64(
        mix_u64(v2_bisect.witness_digest, v2_scrub_dig),
        mix_u64(
            rec_bp.unwrap_or(0),
            (v2_bisect.diverge_tick << 16) | u64::from(v2_bisect.stripe_id),
        ),
    );

    KernelReport {
        id: "O16",
        name: "debug_bisect_ddmin_timetravel_v2",
        subsystem: "D41/ED7/ST1",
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
            "bisect_tick={} dom={} stripe={} entity={} probes={} ddmin_len={} sminrepro={}B lop_break_hits={}; with the {}B of scrub snapshots in M6 too: scrub work {}={}, memory {}B vs {}B",
            v2_bisect.diverge_tick,
            v2_bisect.domain,
            v2_bisect.stripe_id,
            v2_bisect.entity_id,
            v2_bisect.probes,
            dd_scratch.cur.len(),
            sminrepro_bytes,
            bp_hits,
            snapshot_bytes,
            v2_scrub_w,
            v2_scrub_w,
            base_bytes as usize + snapshot_bytes,
            v2_bytes
        ),
    }
}

// ============================================================================
// O17: AI-Native MCP CCS Projector, CoW Sandbox, Causal Blame & 10k T17a SCC
// ============================================================================

const O17_ENTITIES: usize = 2048;
const O17_UI_NODES: usize = 128;
const O17_AUDIO_VOICES: usize = 64;
const O17_CCS_SLAB_BYTES: usize = 16_384;
const O17_T17A_NODES: usize = 10_000;
const O17_T17A_EDGES_PER_NODE: usize = 2;
const O17_SUBGRAPH_SIZE: usize = 40; // 250 weakly-coupled subgraphs = 10,000 nodes
const O17_BLAME_NODES: usize = 128;
const O17_BANNER_NODE: usize = 9;

#[inline]
pub fn is_forbidden_lutag(lutag: u8) -> bool {
    (lutag > 7) | (lutag == 5)
}

pub struct LiveWorldSoA {
    pub pos_x_q8: Vec<i16>,
    pub pos_z_q8: Vec<i16>,
    pub hp: Vec<u16>,
    pub archetype: Vec<u16>,
    pub lutag: Vec<u8>,
    pub fact_mask: Vec<u32>,
    pub flags: Vec<u16>,
    pub ui_fg_rgb: Vec<u32>,
    pub ui_bg_rgb: Vec<u32>,
    pub ui_area_permille: Vec<u16>, // share of the screen
    /// One edge a node, to the node that takes the focus next. The last node leaves the screen.
    pub ui_focus: T17aGraphCsr,
    pub audio_peak_q12: Vec<u16>, // > 4096 == clip
    pub pool5_bytes: u64,
    pub frame_ns: u64,
}

impl LiveWorldSoA {
    pub fn generate() -> Self {
        let mut rng = SplitMix64::new(0x5A99_410E_0017_0001);
        let mut pos_x_q8 = Vec::with_capacity(O17_ENTITIES);
        let mut pos_z_q8 = Vec::with_capacity(O17_ENTITIES);
        let mut hp = Vec::with_capacity(O17_ENTITIES);
        let mut archetype = Vec::with_capacity(O17_ENTITIES);
        let mut lutag = Vec::with_capacity(O17_ENTITIES);
        let mut fact_mask = Vec::with_capacity(O17_ENTITIES);
        let mut flags = Vec::with_capacity(O17_ENTITIES);

        for i in 0..O17_ENTITIES {
            let x = ((rng.next_u32() % 4000) as i32 - 2000) as i16;
            let z = ((rng.next_u32() % 4000) as i32 - 2000) as i16;
            let h = 10 + (rng.next_u32() % 100) as u16;
            // Sprinkle forbidden LUTAGs (5, 8, 9, 10) alongside safe tags (0..4, 6, 7)
            let tag = match i % 16 {
                3 => 5,
                7 => 8,
                11 => 9,
                15 => 10,
                k => (k % 5) as u8,
            };
            let fmask = if i % 5 == 0 { 0x04 } else { 0x03 };
            pos_x_q8.push(x);
            pos_z_q8.push(z);
            hp.push(h);
            archetype.push((i % 32) as u16);
            lutag.push(tag);
            fact_mask.push(fmask);
            flags.push((i & 0xFF) as u16);
        }

        let ui_fg_rgb = vec![0xF8F8F8u32; O17_UI_NODES];
        let ui_bg_rgb = vec![0x101014u32; O17_UI_NODES];
        let mut ui_area_permille = vec![4u16; O17_UI_NODES];
        ui_area_permille[O17_BANNER_NODE] = 300; // a banner over 30% of the screen
        let ui_focus = T17aGraphCsr {
            node_off: (0..=O17_UI_NODES as u32).map(|i| i.min(O17_UI_NODES as u32 - 1)).collect(),
            edges: (1..O17_UI_NODES as u32).collect(),
            edit: GraphEdit::default(),
        };
        let audio_peak_q12 = vec![3200u16; O17_AUDIO_VOICES];
        Self {
            pos_x_q8,
            pos_z_q8,
            hp,
            archetype,
            lutag,
            fact_mask,
            flags,
            ui_fg_rgb,
            ui_bg_rgb,
            ui_area_permille,
            ui_focus,
            audio_peak_q12,
            pool5_bytes: 5_568 * 1024,
            frame_ns: 6_400_000,
        }
    }

    fn valid_ecs_columns(&self) -> bool {
        let n = self.hp.len();
        n <= O17_ENTITIES && [
            self.pos_x_q8.len(), self.pos_z_q8.len(), self.archetype.len(),
            self.lutag.len(), self.fact_mask.len(), self.flags.len(),
        ].into_iter().all(|len| len == n)
    }

    /// Host-only snapshot identity, computed once off the query and patch paths.
    /// Column lengths and option tags make the serialization unambiguous.
    pub fn blake3_digest(&self) -> [u8; 32] {
        let mut buf = Vec::with_capacity(O17_ENTITIES * 15 + O17_UI_NODES * 18 + 256);
        buf.extend_from_slice(b"O17-world-v2");
        macro_rules! columns {
            ($($column:expr),+) => { $(
                buf.extend_from_slice(&($column.len() as u64).to_le_bytes());
                for value in &$column { buf.extend_from_slice(&value.to_le_bytes()); }
            )+ };
        }
        columns!(self.pos_x_q8, self.pos_z_q8, self.hp, self.archetype, self.lutag, self.fact_mask,
            self.flags, self.ui_fg_rgb, self.ui_bg_rgb, self.ui_area_permille, self.ui_focus.node_off,
            self.ui_focus.edges, self.audio_peak_q12);
        let GraphEdit { cut, add } = self.ui_focus.edit;
        buf.push(u8::from(cut.is_some()));
        if let Some(u) = cut { buf.extend_from_slice(&u.to_le_bytes()); }
        buf.push(u8::from(add.is_some()));
        if let Some((u, v)) = add {
            buf.extend_from_slice(&u.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend_from_slice(&self.pool5_bytes.to_le_bytes());
        buf.extend_from_slice(&self.frame_ns.to_le_bytes());
        blake3_256(&buf)
    }

    /// Hold the immutable base alongside its identity. A stale digest from an
    /// earlier world cannot be supplied by a patch author.
    pub fn sandbox_base(&self) -> Result<SandboxBase<'_>, &'static str> {
        let n = self.ui_fg_rgb.len();
        let g = &self.ui_focus;
        if !self.valid_ecs_columns() || n > O17_UI_NODES
            || self.ui_bg_rgb.len() != n || self.ui_area_permille.len() != n
            || g.node_off.len() != n + 1 || g.node_off[0] != 0
            || g.node_off[n] as usize != g.edges.len()
            || g.node_off.windows(2).any(|p| p[0] > p[1] || p[1] - p[0] > 1)
            || g.edges.iter().any(|&v| v as usize >= n) || g.edit != GraphEdit::default()
        {
            return Err("invalid sandbox columns");
        }
        Ok(SandboxBase { world: self, digest: self.blake3_digest() })
    }
}

pub struct SandboxBase<'a> {
    world: &'a LiveWorldSoA,
    digest: [u8; 32],
}

impl SandboxBase<'_> {
    fn digest64(&self) -> u64 { u64::from_le_bytes(self.digest[..8].try_into().unwrap()) }
}

/// The one query domain this kernel builds. The other D41 domains (ui, physics, audio, budgets) and the
/// perf and memory thresholds are specified, not built: a query that asks for them is refused.
pub const MCP_DOMAIN_ECS: u32 = 0x02;

/// FactToken64 gate: the viewer must hold every fact bit of the row. A row without bits is public.
#[inline]
pub fn fact_blocked(row_mask: u32, viewer_mask: u32) -> bool {
    row_mask & !viewer_mask != 0
}

/// Issued and rechecked by the host, separate from the caller's query. Revoke
/// or change the viewer by advancing the host generation, even on A -> B -> A.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerGrant {
    pub viewer: u64,
    pub revision: u64,
    pub facts: u32,
}

/// The session pins an immutable snapshot and the entire validated query.
/// Only dense result ordinals leave the host. Resuming at the private scan
/// offset visits each physical row once, plus one lookahead per continuation.
pub struct EcsProjection<'a> {
    world: &'a LiveWorldSoA,
    grant: ViewerGrant,
    query: McpQuerySpec24,
    scan: usize,
    pending: u16,
    ordinal: u32,
    closed: bool,
    work: u64, // host-only benchmark accounting
}

#[derive(Debug, PartialEq, Eq)]
pub struct CcsPage<'a> {
    pub bytes: &'a [u8],
    pub rows: u32,
    pub truncated: bool,
    pub next_cursor: u32,
}

/// A fixed 16 KiB slab. Only the whole rows of a successful page are accessible.
pub struct CcsSlabWriter {
    buf: Vec<u8>,
    len: usize,
    rows_emitted: u32,
    truncated: bool,
    row_digest: u64,
}

impl CcsSlabWriter {
    pub fn new() -> Self {
        Self {
            buf: vec![0u8; O17_CCS_SLAB_BYTES],
            len: 0, rows_emitted: 0, truncated: false, row_digest: 0,
        }
    }

    #[inline]
    fn push_bytes(&mut self, bytes: &[u8]) -> bool {
        if self.len + bytes.len() > self.buf.len() {
            return false;
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        true
    }

    #[inline]
    fn push_u32_ascii(&mut self, mut v: u32) -> bool {
        let mut tmp = [0u8; 10];
        let mut start = tmp.len();
        loop {
            start -= 1;
            tmp[start] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 { break; }
        }
        self.push_bytes(&tmp[start..])
    }

    #[inline]
    fn push_i16_ascii(&mut self, v: i16) -> bool {
        if v < 0 {
            if !self.push_bytes(b"-") {
                return false;
            }
            let mag = (-(i32::from(v))) as u32;
            self.push_u32_ascii(mag)
        } else {
            self.push_u32_ascii(v as u32)
        }
    }

    fn push_row(&mut self, ordinal: u32, x: i16, z: i16, hp: u16, arch: u16, dist: u32) -> bool {
        let start = self.len;
        if !self.push_u32_ascii(ordinal)
            || !self.push_bytes(b",") || !self.push_i16_ascii(x)
            || !self.push_bytes(b",") || !self.push_i16_ascii(z)
            || !self.push_bytes(b",") || !self.push_u32_ascii(u32::from(hp))
            || !self.push_bytes(b",") || !self.push_u32_ascii(u32::from(arch))
            || !self.push_bytes(b",") || !self.push_u32_ascii(dist)
            || !self.push_bytes(b"\n")
        {
            self.len = start;
            return false;
        }
        self.rows_emitted += 1;
        self.row_digest = fold_ecs_row(self.row_digest, ordinal, x, z, hp, arch, dist);
        true
    }
}

fn fold_ecs_row(hash: u64, ordinal: u32, x: i16, z: i16, hp: u16, arch: u16, dist: u32) -> u64 {
    let coords = u64::from(ordinal) | (u64::from(x as u16) << 32) | (u64::from(z as u16) << 48);
    let values = u64::from(hp) | (u64::from(arch) << 16) | (u64::from(dist) << 32);
    mix_u64(mix_u64(hash, coords), values)
}

impl<'a> EcsProjection<'a> {
    pub fn open(world: &'a LiveWorldSoA, grant: ViewerGrant, q: McpQuerySpec24) -> Result<Self, &'static str> {
        if q.domain_mask != MCP_DOMAIN_ECS || q.perf_thresh_us != 0 || q.mem_thresh_kb != 0 {
            return Err("unsupported query field");
        }
        if q.max_rows == 0 || q.anomaly_only > 1
            || (0..2).any(|i| q.aabb_min_q8[i] > q.aabb_max_q8[i])
        {
            return Err("invalid query");
        }
        if fact_blocked(q.viewer_fact_mask, grant.facts) { return Err("ungranted viewer facts"); }
        if !world.valid_ecs_columns() { return Err("invalid ECS columns"); }
        Ok(Self { world, grant, query: q, scan: 0, pending: 0, ordinal: 0, closed: false, work: 0 })
    }

    pub fn page<'b>(&mut self, current: ViewerGrant, cursor: u32, out: &'b mut CcsSlabWriter)
        -> Result<CcsPage<'b>, &'static str>
    {
        if current != self.grant {
            self.closed = true;
            return Err("stale viewer grant");
        }
        if self.closed || cursor != self.ordinal { return Err("invalid cursor"); }
        out.len = 0;
        out.rows_emitted = 0;
        out.truncated = false;
        out.row_digest = 0x5A99_CC51_0017_0001;
        out.push_bytes(b"CCS1|ecs:ordinal,x,z,hp,arch,dist\n");
        let (q, world) = (self.query, self.world);
        let center = |i: usize| (i32::from(q.aabb_min_q8[i]) + i32::from(q.aabb_max_q8[i])) / 2;
        let (cx, cz) = (center(0), center(1));
        // Validate a block of tags and fact masks before any payload access.
        // Keep unconsumed bits with the private scan offset on a short page.
        let n = world.hp.len();
        let tags = &world.lutag[..n];
        let facts = &world.fact_mask[..n];
        let xx = &world.pos_x_q8[..n];
        let zz = &world.pos_z_q8[..n];
        let from = self.scan;
        let mut pending = std::mem::take(&mut self.pending);
        let fresh = if pending == 0 { from } else { (from + 16).min(n) };
        self.scan = n;
        'rows: for begin in (from..n).step_by(16) {
            let mut allowed = std::mem::take(&mut pending);
            if allowed == 0 {
                let mut grant = |j: usize| {
                    let i = begin + j;
                    let ok = !is_forbidden_lutag(tags[i]) & !fact_blocked(facts[i], q.viewer_fact_mask);
                    allowed |= u16::from(ok) << j;
                };
                if begin + 16 <= n {
                    for j in 0..16 { grant(j); }
                } else {
                    for j in 0..n - begin { grant(j); }
                }
            }
            while allowed != 0 {
                let i = begin + allowed.trailing_zeros() as usize;
                let remaining = allowed;
                allowed &= allowed - 1;
                let hp = world.hp[i];
                if q.anomaly_only != 0 && hp >= q.hp_thresh { continue; }
                let (x, z) = (xx[i], zz[i]);
                if x < q.aabb_min_q8[0] || x > q.aabb_max_q8[0]
                    || z < q.aabb_min_q8[1] || z > q.aabb_max_q8[1]
                {
                    continue;
                }
                let dx = i64::from(i32::from(x) - cx);
                let dz = i64::from(i32::from(z) - cz);
                let dist = det_isqrt_u64((dx * dx + dz * dz) as u64) as u32;
                if out.rows_emitted == u32::from(q.max_rows)
                    || !out.push_row(self.ordinal, x, z, hp, world.archetype[i], dist)
                {
                    // Only a visible match can signal truncation.
                    self.scan = begin;
                    self.pending = remaining;
                    out.truncated = true;
                    break 'rows;
                }
                self.ordinal += 1;
            }
        }
        let end = (self.scan + 16).min(n);
        self.work += (end - fresh) as u64 + u64::from(out.truncated) + u64::from(out.rows_emitted) * 6;
        self.closed = !out.truncated;
        Ok(CcsPage {
            bytes: &out.buf[..out.len], rows: out.rows_emitted, truncated: out.truncated,
            next_cursor: if out.truncated { self.ordinal } else { 0 },
        })
    }
}

/// Speculative edit patch applied in sandbox (never mutates live host world!).
#[derive(Clone, Copy)]
pub struct SpeculativePatch<'a> {
    /// Host-authorized sandbox indices only. Public CCS ordinals are not handles.
    pub target_entities: &'a [u16],
    pub hp_delta: i16,
    /// (node, new text colour)
    pub ui_text_rgb: (usize, u32),
    /// (node, node that takes the focus after it)
    pub ui_focus_next: (usize, u32),
    /// (node, frames between two switches of text and background colour; 0 = steady)
    pub ui_blink: (usize, u32),
    /// (voice, gain in Q12)
    pub audio_gain_q12: (usize, u32),
    /// Pool 5 bytes and frame time of the edit, as measured by the caller: this kernel has no script or
    /// asset to run, so it only passes them on.
    pub extra_pool5_bytes: i64,
    pub extra_frame_ns: i64,
}

/// Fold the non-ECS edits after the sorted entity changes. Fixed field tags
/// distinguish equal-valued changes in different domains. A no-op contributes
/// nothing, and performance and memory counters remain separate receipt fields.
fn fold_aux_edits(mut hash: u64, base: &LiveWorldSoA, patch: &SpeculativePatch) -> u64 {
    let mut change = |tag: u64, index: usize, value: u32| {
        hash = mix_u64(mix_u64(hash, (index as u64) << 8 | tag), u64::from(value));
    };
    let (node, color) = patch.ui_text_rgb;
    if color != base.ui_fg_rgb[node] { change(1, node, color); }
    let (from, to) = patch.ui_focus_next;
    if base.ui_focus.edge(GraphEdit::default(), from as u32, 0) != Some(to) {
        change(2, from, to);
    }
    let (node, half_period) = patch.ui_blink;
    if half_period != 0 { change(3, node, half_period); }
    let (voice, gain) = patch.audio_gain_q12;
    let old = u32::from(base.audio_peak_q12[voice]);
    let peak = u32::try_from((u64::from(old) * u64::from(gain)) >> 12).unwrap_or(u32::MAX);
    if peak != old { change(4, voice, peak); }
    hash
}

pub const SANDBOX_TICKS: u16 = 60; // one second
pub const WCAG_AAA_X10: u32 = 70;

/// True when a screen share blinking with this half period makes more than six opposing changes in a second.
fn blink_flashes(fg_rgb: u32, bg_rgb: u32, half_period: u32, area_permille: u16) -> bool {
    if half_period == 0 || !flash_area_hazard(usize::from(area_permille), 1_000) {
        return false;
    }
    let luma = |rgb: u32| rgb_to_luma_q16((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8) as u16;
    let (on, off) = (luma(fg_rgb), luma(bg_rgb));
    let mut track = FlashTrack32::new();
    let mut over = false;
    for f in 0..u32::from(SANDBOX_TICKS) {
        let shown = if (f / half_period) % 2 == 0 { off } else { on };
        over |= track.push(shown, u64::from(f) * 16_667);
    }
    over
}

/// Graph nodes a receipt blames: 120 frame hitch, 121 pool 5 growth, 122 contrast, 123 focus trap.
fn receipt_symptoms(r: &SpeculativeDiffReceipt64) -> ([u32; 4], usize) {
    let mut out = [0u32; 4];
    let mut n = 0usize;
    for (node, hit) in [
        (120, r.perf_delta_ns > 0),
        (121, r.mem_delta_b > 0),
        (122, r.a11y_faults > 0),
        (123, r.focus_traps > 0),
    ] {
        if hit {
            out[n] = node;
            n += 1;
        }
    }
    (out, n)
}

const O17_COW_CAP: usize = 64; // power of 2 (>= 4x 16 dirty entities)
const O17_COW_MASK: usize = O17_COW_CAP - 1;

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct CowSlot8 {
    pub entity_id: u32, // u32::MAX = empty
    pub hp: u16,
    pub pos_x: i16,
}

/// Compact fixed 64-slot sparse open-addressed CoW overlay (584 B, no heap).
pub struct CowSandboxOverlay {
    pub slots: [CowSlot8; O17_COW_CAP],
    pub dirty_slots: [u8; O17_COW_CAP],
    pub dirty_len: usize,
}

impl CowSandboxOverlay {
    pub fn new() -> Self {
        Self {
            slots: [CowSlot8 {
                entity_id: u32::MAX,
                hp: 0,
                pos_x: 0,
            }; O17_COW_CAP],
            dirty_slots: [0u8; O17_COW_CAP],
            dirty_len: 0,
        }
    }

    #[inline]
    fn find_slot(&self, eid: u32) -> Option<usize> {
        let mut idx = ((eid.wrapping_mul(0x9E37_79B1)) as usize) & O17_COW_MASK;
        for _ in 0..O17_COW_CAP {
            let cur = self.slots[idx].entity_id;
            if cur == eid {
                return Some(idx);
            }
            if cur == u32::MAX {
                return None;
            }
            idx = (idx + 1) & O17_COW_MASK;
        }
        None
    }

    /// False when all 64 slots hold other entities: the edit is too large for this sandbox.
    #[inline]
    #[must_use]
    fn write_entity(&mut self, eid: u32, hp: u16, pos_x: i16) -> bool {
        let mut idx = ((eid.wrapping_mul(0x9E37_79B1)) as usize) & O17_COW_MASK;
        for _ in 0..O17_COW_CAP {
            let cur = self.slots[idx].entity_id;
            if cur == eid || cur == u32::MAX {
                self.slots[idx] = CowSlot8 {
                    entity_id: eid,
                    hp,
                    pos_x,
                };
                if cur == u32::MAX {
                    self.dirty_slots[self.dirty_len] = idx as u8;
                    self.dirty_len += 1;
                }
                return true;
            }
            idx = (idx + 1) & O17_COW_MASK;
        }
        false
    }

    /// O(dirty): clears only the touched slots.
    fn roll_back(&mut self) -> u64 {
        for &s in &self.dirty_slots[..self.dirty_len] {
            self.slots[s as usize].entity_id = u32::MAX;
        }
        let work = self.dirty_len as u64;
        self.dirty_len = 0;
        work
    }

    #[inline]
    fn read_hp(&self, base: &LiveWorldSoA, eid: u32) -> u16 {
        if let Some(slot) = self.find_slot(eid) {
            self.slots[slot].hp
        } else {
            base.hp[eid as usize]
        }
    }

    #[inline]
    fn read_pos_x(&self, base: &LiveWorldSoA, eid: u32) -> i16 {
        if let Some(slot) = self.find_slot(eid) {
            self.slots[slot].pos_x
        } else {
            base.pos_x_q8[eid as usize]
        }
    }

    /// Runs 60 deterministic ticks in the sparse CoW overlay, computes the diff receipt and rolls back
    /// O(dirty). The caller fills `first_blame_edge`. On an error the overlay is empty again as well.
    pub fn execute_and_rollback(
        &mut self,
        snapshot: &SandboxBase<'_>,
        patch: &SpeculativePatch,
        scc: &mut T17aIncrementalWorkspace,
    ) -> Result<(SpeculativeDiffReceipt64, u64), &'static str> {
        let (base, base_digest) = (snapshot.world, snapshot.digest64());
        let ui = [patch.ui_text_rgb.0, patch.ui_focus_next.0, patch.ui_focus_next.1 as usize, patch.ui_blink.0];
        if ui.iter().any(|&n| n >= base.ui_fg_rgb.len()) || patch.audio_gain_q12.0 >= base.audio_peak_q12.len() {
            return Err("no such node or voice");
        }
        let mut work = 0u64;
        // Apply patch strictly into sparse CoW overlay
        for &eid_u16 in patch.target_entities {
            let eid = u32::from(eid_u16);
            if eid as usize >= base.hp.len() {
                self.roll_back();
                return Err("no such entity");
            }
            let cur_hp = self.read_hp(base, eid);
            let cur_x = self.read_pos_x(base, eid);
            let new_hp = (i32::from(cur_hp) + i32::from(patch.hp_delta)).clamp(0, 1000) as u16;
            if !self.write_entity(eid, new_hp, cur_x.wrapping_add(4)) {
                self.roll_back();
                return Err("sandbox full");
            }
            work += 1;
        }
        // Simulate 60 ticks over ONLY dirty slots
        for tick in 0..SANDBOX_TICKS {
            let dec = if tick % 20 == 0 { 1u16 } else { 0u16 };
            for k in 0..self.dirty_len {
                let s = self.dirty_slots[k] as usize;
                self.slots[s].hp = self.slots[s].hp.saturating_sub(dec);
                self.slots[s].pos_x = self.slots[s].pos_x.wrapping_add(1);
                work += 1;
            }
        }
        // State diff, hashed in ascending entity order so the order of the targets does not matter
        let slots = &self.slots;
        self.dirty_slots[..self.dirty_len].sort_unstable_by_key(|&s| slots[s as usize].entity_id);
        let mut state_diffs = 0u32;
        let mut sandbox_dig = base_digest;
        for k in 0..self.dirty_len {
            let s = self.dirty_slots[k] as usize;
            let slot = self.slots[s];
            let idx = slot.entity_id as usize;
            if slot.hp != base.hp[idx] || slot.pos_x != base.pos_x_q8[idx] {
                state_diffs += 1;
                sandbox_dig = mix_u64(
                    sandbox_dig,
                    (idx as u64)
                        ^ (u64::from(slot.hp) << 16)
                        ^ (u64::from(slot.pos_x as u16) << 32),
                );
            }
            work += 1;
        }

        // Oracles, each on the one node or voice that the patch changes
        let (node, fg) = patch.ui_text_rgb;
        let bg = base.ui_bg_rgb[node];
        let a11y_faults =
            u32::from(wcag_contrast_x10(fg, bg) < WCAG_AAA_X10 && wcag_contrast_x10(base.ui_fg_rgb[node], bg) >= WCAG_AAA_X10);
        let (from, to) = patch.ui_focus_next;
        let edit = GraphEdit { cut: Some(from as u32), add: Some((from as u32, to)) };
        // Every node has one way on, so nothing leaves a cycle: a new cyclic SCC is a trap.
        let (focus_traps, _, scc_work) = scc.tarjan_incremental(&base.ui_focus, edit, from as u32);
        let (node, half_period) = patch.ui_blink;
        let blink_fg = if node == patch.ui_text_rgb.0 { fg } else { base.ui_fg_rgb[node] };
        let flash_faults = u32::from(blink_flashes(blink_fg, base.ui_bg_rgb[node], half_period, base.ui_area_permille[node]));
        let (voice, gain) = patch.audio_gain_q12;
        let audio_clips = u32::from((u64::from(base.audio_peak_q12[voice]) * u64::from(gain)) >> 12 > 4_096);
        work += scc_work + 3;

        work += self.roll_back();
        let rollback_clean = u32::from(self.dirty_len == 0 && self.slots.iter().all(|s| s.entity_id == u32::MAX));
        work += O17_COW_CAP as u64;

        let receipt = SpeculativeDiffReceipt64 {
            sandbox_digest: fold_aux_edits(sandbox_dig, base, patch),
            base_digest,
            perf_delta_ns: patch.extra_frame_ns,
            mem_delta_b: patch.extra_pool5_bytes,
            state_diffs,
            a11y_faults,
            flash_faults,
            focus_traps,
            audio_clips,
            first_blame_edge: u32::MAX,
            sarif_count: a11y_faults + focus_traps + audio_clips + flash_faults,
            rollback_clean,
        };
        Ok((receipt, work))
    }
}

/// Causal Blame DAG with prebuilt reverse-CSR adjacency for widest-path attribution: the score of a
/// root is the sum, over the symptoms, of the widest path from it (the weight of a path is its weakest edge).
pub struct CausalBlameGraph {
    pub edges: Vec<BlameEdge16>,
    pub rev_off: Vec<u32>,
    pub rev_edges: Vec<u32>, // indices into `edges`
}

impl CausalBlameGraph {
    pub fn build_fixture() -> Self {
        let mut edges = Vec::new();
        // Root culprit node 7 causes hitch(120), pool5 leak(121), contrast drop(122), focus trap(123)
        // via multi-hop chains, alongside unrelated background edges
        let culprit_chains: &[(u32, u32, u32, u16)] = &[
            (7, 20, 400, 1),
            (20, 50, 400, 1),
            (50, 120, 400, 1), // hitch
            (7, 21, 350, 2),
            (21, 51, 350, 2),
            (51, 121, 350, 2), // pool5 leak
            (7, 22, 250, 3),
            (22, 122, 250, 3), // contrast drop
            (7, 23, 200, 4),
            (23, 123, 200, 4), // focus trap
            (3, 30, 80, 1),
            (30, 120, 80, 1), // minor secondary contributor
            (5, 31, 60, 2),
            (31, 121, 60, 2), // minor secondary contributor
        ];
        for &(c, e, w, dk) in culprit_chains {
            edges.push(BlameEdge16 {
                cause_node: c,
                effect_node: e,
                delta_weight: w,
                domain_and_kind: dk,
                tick_delta: 2,
            });
        }
        // Add 240 background non-fault edges across nodes 60..119
        let mut rng = SplitMix64::new(0x5A99_B1A3_0017);
        for i in 0..240u32 {
            let src = 60 + (i % 50);
            let dst = 60 + ((i + 7 + (rng.next_u32() % 5)) % 58);
            if src < dst {
                edges.push(BlameEdge16 {
                    cause_node: src,
                    effect_node: dst,
                    delta_weight: 10 + (i % 30),
                    domain_and_kind: 0,
                    tick_delta: 1,
                });
            }
        }
        Self::from_edges(edges)
    }

    pub fn from_edges(edges: Vec<BlameEdge16>) -> Self {
        let mut counts = vec![0u32; O17_BLAME_NODES + 1];
        for e in &edges {
            counts[e.effect_node as usize + 1] += 1;
        }
        for i in 1..=O17_BLAME_NODES {
            counts[i] += counts[i - 1];
        }
        let mut rev_edges = vec![0u32; edges.len()];
        let mut cur = counts.clone();
        for (idx, e) in edges.iter().enumerate() {
            let pos = cur[e.effect_node as usize] as usize;
            rev_edges[pos] = idx as u32;
            cur[e.effect_node as usize] += 1;
        }
        Self {
            edges,
            rev_off: counts,
            rev_edges,
        }
    }

    /// Reverse search over the CSR from each symptom, as `rank_top_culprit`, with `in_edges(node)`.
    pub fn rank_top_culprit_v2(&self, symptoms: &[u32], scratch: &mut BlameScratch) -> BlameRank {
        self.rank_top_culprit(symptoms, scratch, |node, visit| {
            let lo = self.rev_off[node as usize] as usize;
            let hi = self.rev_off[node as usize + 1] as usize;
            for &ei in &self.rev_edges[lo..hi] {
                visit(ei);
            }
            (hi - lo) as u64
        })
    }

    /// Naive baseline: the same search with an unindexed edge-list scan for each node, O(V_cone * E).
    pub fn rank_top_culprit_baseline(&self, symptoms: &[u32]) -> BlameRank {
        self.rank_top_culprit(symptoms, &mut BlameScratch::new(), |node, visit| {
            for (ei, e) in self.edges.iter().enumerate() {
                if e.effect_node == node {
                    visit(ei as u32);
                }
            }
            self.edges.len() as u64
        })
    }

    /// Keeps the widest path found so far from each node to the symptom and goes on only from a wider one,
    /// so it ends on cycles and does not repeat shared parts. On a tie the lower node index wins.
    #[inline]
    fn rank_top_culprit(
        &self,
        symptoms: &[u32],
        s: &mut BlameScratch,
        for_in_edges: impl Fn(u32, &mut dyn FnMut(u32)) -> u64,
    ) -> BlameRank {
        s.scores.fill(0);
        s.first_edge.fill(u32::MAX);
        let mut work = 0u64;
        for &sym in symptoms {
            s.best.fill(0);
            s.via.fill(u32::MAX);
            s.queue.clear();
            s.best[sym as usize] = u32::MAX;
            s.queue.push((sym, u32::MAX));
            let mut head = 0usize;
            while head < s.queue.len() {
                let (node, carry) = s.queue[head];
                head += 1;
                if carry < s.best[node as usize] {
                    continue; // a wider path to this node came later
                }
                let mut has_cause = false;
                let (best, via, queue) = (&mut s.best, &mut s.via, &mut s.queue);
                work += for_in_edges(node, &mut |ei| {
                    has_cause = true;
                    let e = self.edges[ei as usize];
                    let w = e.delta_weight.min(carry);
                    if w > best[e.cause_node as usize] {
                        best[e.cause_node as usize] = w;
                        via[e.cause_node as usize] = ei;
                        queue.push((e.cause_node, w));
                    }
                });
                s.is_root[node as usize] = !has_cause;
            }
            for node in 0..O17_BLAME_NODES {
                if s.best[node] != 0 && node != sym as usize && s.is_root[node] {
                    s.scores[node] = s.scores[node].saturating_add(s.best[node]);
                    if s.first_edge[node] == u32::MAX {
                        s.first_edge[node] = s.via[node];
                    }
                }
            }
        }
        let mut top = BlameRank { node: u32::MAX, score: 0, first_edge: u32::MAX, work };
        for (idx, &sc) in s.scores.iter().enumerate() {
            if sc > top.score {
                (top.node, top.score, top.first_edge) = (idx as u32, sc, s.first_edge[idx]);
            }
        }
        top
    }
}

/// `node` is u32::MAX when no root reaches a symptom. `first_edge` is the first edge of the widest path from
/// `node` to the first symptom it reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlameRank {
    pub node: u32,
    pub score: u32,
    pub first_edge: u32,
    pub work: u64,
}

pub struct BlameScratch {
    pub queue: Vec<(u32, u32)>,
    pub scores: [u32; O17_BLAME_NODES],
    pub best: [u32; O17_BLAME_NODES],
    pub via: [u32; O17_BLAME_NODES],
    pub first_edge: [u32; O17_BLAME_NODES],
    pub is_root: [bool; O17_BLAME_NODES],
}

impl BlameScratch {
    pub fn new() -> Self {
        Self {
            queue: Vec::with_capacity(64),
            scores: [0; O17_BLAME_NODES],
            best: [0; O17_BLAME_NODES],
            via: [u32::MAX; O17_BLAME_NODES],
            first_edge: [u32::MAX; O17_BLAME_NODES],
            is_root: [false; O17_BLAME_NODES],
        }
    }

    pub fn resident_bytes(&self) -> usize {
        size_of::<Self>() + self.queue.capacity() * size_of::<(u32, u32)>()
    }
}

/// A trial edit of a graph that is not written into it: drops the stored edges of `cut`, then adds `add`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphEdit {
    pub cut: Option<u32>,
    pub add: Option<(u32, u32)>,
}

/// Sparse CSR graph (10,000 nodes in the fixture) for Tarjan SCC. A cyclic SCC has two or more nodes, or one
/// node with an edge to itself.
pub struct T17aGraphCsr {
    pub node_off: Vec<u32>,
    pub edges: Vec<u32>,
    pub edit: GraphEdit,
}

impl T17aGraphCsr {
    pub fn build_10k_dag() -> Self {
        let mut node_off = Vec::with_capacity(O17_T17A_NODES + 1);
        let mut edges = Vec::with_capacity(O17_T17A_NODES * O17_T17A_EDGES_PER_NODE);
        let mut off = 0u32;
        for u in 0..O17_T17A_NODES {
            node_off.push(off);
            let base = (u / O17_SUBGRAPH_SIZE) * O17_SUBGRAPH_SIZE;
            let local = u - base;
            // Strict forward edges inside each 40-node dialogue/rule subgraph -> initially a DAG!
            if local + 1 < O17_SUBGRAPH_SIZE {
                edges.push((u + 1) as u32);
                off += 1;
            }
            if local + 3 < O17_SUBGRAPH_SIZE {
                edges.push((u + 3) as u32);
                off += 1;
            }
        }
        node_off.push(off);
        Self {
            node_off,
            edges,
            edit: GraphEdit::default(),
        }
    }

    pub fn inject_cycle_edge(&mut self, u: u32, v: u32) {
        self.edit.add = Some((u, v));
    }

    pub fn node_count(&self) -> usize {
        self.node_off.len() - 1
    }

    /// The `pos`th edge of `u` under `edit`, or None after the last.
    #[inline]
    fn edge(&self, edit: GraphEdit, u: u32, pos: usize) -> Option<u32> {
        let (lo, hi) = (self.node_off[u as usize] as usize, self.node_off[u as usize + 1] as usize);
        let stored = if edit.cut == Some(u) { 0 } else { hi - lo };
        if pos < stored {
            return Some(self.edges[lo + pos]);
        }
        match edit.add {
            Some((from, to)) if from == u && pos == stored => Some(to),
            _ => None,
        }
    }

    pub fn tarjan_full_baseline(&self) -> (u32, u32, u64) {
        self.tarjan_full(self.edit)
    }

    /// Iterative Tarjan SCC over the whole graph. Returns `(cyclic SCCs, nodes in them, work)`.
    pub fn tarjan_full(&self, edit: GraphEdit) -> (u32, u32, u64) {
        let n = self.node_count();
        let mut index = vec![0u32; n];
        let mut lowlink = vec![0u32; n];
        let mut on_stack = vec![false; n];
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        let mut call_stack: Vec<(u32, usize, bool)> = Vec::with_capacity(64); // (node, edge, has a self edge)
        let mut next_idx = 1u32;
        let mut cyclic_sccs = 0u32;
        let mut cyclic_nodes = 0u32;
        let mut work = 0u64;

        for start in 0..n {
            work += 1;
            if index[start] != 0 {
                continue;
            }
            let su = start as u32;
            index[start] = next_idx;
            lowlink[start] = next_idx;
            next_idx += 1;
            stack.push(su);
            on_stack[start] = true;
            call_stack.push((su, 0, false));

            while let Some((u, edge_pos, self_edge)) = call_stack.last_mut() {
                let u_usize = *u as usize;
                if let Some(v) = self.edge(edit, *u, *edge_pos) {
                    *edge_pos += 1;
                    *self_edge |= v == *u;
                    work += 1;
                    let v_usize = v as usize;
                    if index[v_usize] == 0 {
                        index[v_usize] = next_idx;
                        lowlink[v_usize] = next_idx;
                        next_idx += 1;
                        stack.push(v);
                        on_stack[v_usize] = true;
                        call_stack.push((v, 0, false));
                    } else if on_stack[v_usize] {
                        if index[v_usize] < lowlink[u_usize] {
                            lowlink[u_usize] = index[v_usize];
                        }
                    }
                } else {
                    let (finished_u, has_self_edge) = (*u, *self_edge);
                    let finished_low = lowlink[u_usize];
                    let finished_idx = index[u_usize];
                    call_stack.pop();
                    if let Some(&(parent, _, _)) = call_stack.last() {
                        let p = parent as usize;
                        if finished_low < lowlink[p] {
                            lowlink[p] = finished_low;
                        }
                    }
                    if finished_low == finished_idx {
                        let mut sz = 0u32;
                        while let Some(w) = stack.pop() {
                            on_stack[w as usize] = false;
                            sz += 1;
                            if w == finished_u {
                                break;
                            }
                        }
                        if sz > 1 || has_self_edge {
                            cyclic_sccs += 1;
                            cyclic_nodes += sz;
                        }
                    }
                }
            }
        }
        (cyclic_sccs, cyclic_nodes, work)
    }
}

const O17_SCC_CAP: usize = 256; // power of 2 compact open-addressed Tarjan visited table
const O17_SCC_MASK: usize = O17_SCC_CAP - 1;
const O17_HEAT_CAP: usize = 256; // power of 2 active-node heatmap table
const O17_HEAT_MASK: usize = O17_HEAT_CAP - 1;

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default)]
pub struct TarjanSlot16 {
    pub node_id: u32,
    pub epoch: u32,
    pub index: u32,
    pub lowlink_onstack: u32, // bit 31 = on_stack, bits 0..30 = lowlink
}

/// Sparse open-addressed incremental Tarjan SCC scratch and 256-slot active heatmap. A search that reaches
/// more than 256 nodes falls back to the full search, which allocates.
pub struct T17aIncrementalWorkspace {
    pub epoch: u32,
    pub scc_table: Vec<TarjanSlot16>,
    pub stack: Vec<u32>,
    pub call_stack: Vec<(u32, u32, u32, bool)>, // (node_id, edge_pos, scc_slot, has a self edge)
    pub heat_keys: Vec<u32>,                  // u32::MAX = empty
    pub heatmap: Vec<NodeHeatmap16>,
    /// Hits of nodes that found the 256-slot table full.
    pub dropped_heat: u32,
}

impl T17aIncrementalWorkspace {
    pub fn new() -> Self {
        Self {
            epoch: 0,
            scc_table: vec![TarjanSlot16::default(); O17_SCC_CAP],
            stack: Vec::with_capacity(64),
            call_stack: Vec::with_capacity(64),
            heat_keys: vec![u32::MAX; O17_HEAT_CAP],
            heatmap: vec![NodeHeatmap16::default(); O17_HEAT_CAP],
            dropped_heat: 0,
        }
    }

    pub fn resident_bytes(&self) -> usize {
        size_of::<Self>()
            + self.scc_table.capacity() * size_of::<TarjanSlot16>()
            + self.stack.capacity() * size_of::<u32>()
            + self.call_stack.capacity() * size_of::<(u32, u32, u32, bool)>()
            + self.heat_keys.capacity() * size_of::<u32>()
            + self.heatmap.capacity() * size_of::<NodeHeatmap16>()
    }

    /// Slot of `node` and whether it was seen. The slot is usize::MAX when the table is full.
    #[inline]
    fn probe_scc(&self, node: u32, ep: u32) -> (usize, bool) {
        let mut idx = ((node.wrapping_mul(0x9E37_79B1)) as usize) & O17_SCC_MASK;
        for _ in 0..O17_SCC_CAP {
            let s = self.scc_table[idx];
            if s.epoch != ep {
                return (idx, false);
            }
            if s.node_id == node {
                return (idx, true);
            }
            idx = (idx + 1) & O17_SCC_MASK;
        }
        (usize::MAX, false)
    }

    /// Incremental Tarjan SCC starting strictly from the edited edge's endpoint `seed_u`
    /// using a compact 256-slot epoch-stamped open-addressed table (0 dense 10k allocs!).
    pub fn tarjan_incremental_from_edge(&mut self, g: &T17aGraphCsr, seed_u: u32) -> (u32, u32, u64) {
        self.tarjan_incremental(g, g.edit, seed_u)
    }

    pub fn tarjan_incremental(&mut self, g: &T17aGraphCsr, edit: GraphEdit, seed_u: u32) -> (u32, u32, u64) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            for s in &mut self.scc_table {
                s.epoch = 0;
            }
            self.epoch = 1;
        }
        let ep = self.epoch;
        self.stack.clear();
        self.call_stack.clear();

        let mut next_idx = 1u32;
        let mut cyclic_sccs = 0u32;
        let mut cyclic_nodes = 0u32;
        let mut work = 1u64;

        let (su_slot, _) = self.probe_scc(seed_u, ep);
        self.scc_table[su_slot] = TarjanSlot16 {
            node_id: seed_u,
            epoch: ep,
            index: next_idx,
            lowlink_onstack: next_idx | 0x8000_0000,
        };
        next_idx += 1;
        self.stack.push(su_slot as u32);
        self.call_stack.push((seed_u, 0, su_slot as u32, false));

        while let Some(&(u, edge_pos, u_slot, self_edge)) = self.call_stack.last() {
            let u_slot = u_slot as usize;
            if let Some(v) = g.edge(edit, u, edge_pos as usize) {
                if let Some(top) = self.call_stack.last_mut() {
                    top.1 += 1;
                    top.3 |= v == u;
                }
                work += 1;
                let (v_slot, seen) = self.probe_scc(v, ep);
                if v_slot == usize::MAX {
                    let (sccs, nodes, full_work) = g.tarjan_full(edit);
                    return (sccs, nodes, work + full_work);
                }
                if !seen {
                    self.scc_table[v_slot] = TarjanSlot16 {
                        node_id: v,
                        epoch: ep,
                        index: next_idx,
                        lowlink_onstack: next_idx | 0x8000_0000,
                    };
                    next_idx += 1;
                    self.stack.push(v_slot as u32);
                    self.call_stack.push((v, 0, v_slot as u32, false));
                } else if (self.scc_table[v_slot].lowlink_onstack & 0x8000_0000) != 0 {
                    let v_idx = self.scc_table[v_slot].index;
                    let u_low = self.scc_table[u_slot].lowlink_onstack & 0x7FFF_FFFF;
                    if v_idx < u_low {
                        self.scc_table[u_slot].lowlink_onstack = v_idx | 0x8000_0000;
                    }
                }
            } else {
                let finished_low = self.scc_table[u_slot].lowlink_onstack & 0x7FFF_FFFF;
                let finished_idx = self.scc_table[u_slot].index;
                self.call_stack.pop();
                if let Some(&(_, _, p_slot, _)) = self.call_stack.last() {
                    let p_slot = p_slot as usize;
                    let p_low = self.scc_table[p_slot].lowlink_onstack & 0x7FFF_FFFF;
                    if finished_low < p_low {
                        let p_flag = self.scc_table[p_slot].lowlink_onstack & 0x8000_0000;
                        self.scc_table[p_slot].lowlink_onstack = finished_low | p_flag;
                    }
                }
                if finished_low == finished_idx {
                    let mut sz = 0u32;
                    while let Some(w_slot_u32) = self.stack.pop() {
                        let w_slot = w_slot_u32 as usize;
                        self.scc_table[w_slot].lowlink_onstack &= 0x7FFF_FFFF;
                        sz += 1;
                        if w_slot == u_slot {
                            break;
                        }
                    }
                    if sz > 1 || self_edge {
                        cyclic_sccs += 1;
                        cyclic_nodes += sz;
                    }
                }
            }
        }
        (cyclic_sccs, cyclic_nodes, work)
    }

    #[inline]
    pub fn record_heat(&mut self, node_id: u32, ns: u32, fuel: u32, tick: u32) {
        let mut idx = ((node_id.wrapping_mul(0x9E37_79B1)) as usize) & O17_HEAT_MASK;
        for _ in 0..O17_HEAT_CAP {
            let k = self.heat_keys[idx];
            if k == node_id || k == u32::MAX {
                if k == u32::MAX {
                    self.heat_keys[idx] = node_id;
                    self.heatmap[idx] = NodeHeatmap16::default();
                }
                let h = &mut self.heatmap[idx];
                h.hit_count = h.hit_count.wrapping_add(1);
                h.total_ns = h.total_ns.wrapping_add(ns);
                h.total_fuel = h.total_fuel.wrapping_add(fuel);
                h.last_tick = tick;
                return;
            }
            idx = (idx + 1) & O17_HEAT_MASK;
        }
        self.dropped_heat += 1;
    }

    #[inline]
    pub fn get_heat(&self, node_id: u32) -> Option<NodeHeatmap16> {
        let mut idx = ((node_id.wrapping_mul(0x9E37_79B1)) as usize) & O17_HEAT_MASK;
        for _ in 0..O17_HEAT_CAP {
            let k = self.heat_keys[idx];
            if k == node_id {
                return Some(self.heatmap[idx]);
            }
            if k == u32::MAX {
                return None;
            }
            idx = (idx + 1) & O17_HEAT_MASK;
        }
        None
    }
}

/// Synthetic baseline for O17 (M6 has none of these tools): full JSON dump + post-filter + full-clone sandbox
/// + unindexed blame + full 10k Tarjan SCC + HashMap heatmap. Both arms get the world digest ready made and
/// count one step for each row test, edge, entity tick and heat event.
fn o17_baseline_run(
    world: &LiveWorldSoA,
    base_dig: u64,
    q: McpQuerySpec24,
    patch: &SpeculativePatch,
    blame: &CausalBlameGraph,
    graph: &T17aGraphCsr,
    heat_events: &[(u32, u32, u32)],
) -> (u64, SpeculativeDiffReceipt64, u32, (u32, u32), u64, u64) {
    let mut work = 0u64;

    // 1. Full JSON serialization of all 2,048 entities + UI + Audio, then post-hoc filter
    let mut json = String::with_capacity(O17_ENTITIES * 96);
    json.push_str("{\"entities\":[");
    let mut filtered_rows = 0u32;
    let mut ccs_row_digest = 0x5A99_CC51_0017_0001u64;
    let cx = (i32::from(q.aabb_min_q8[0]) + i32::from(q.aabb_max_q8[0])) / 2;
    let cz = (i32::from(q.aabb_min_q8[1]) + i32::from(q.aabb_max_q8[1])) / 2;
    for i in 0..O17_ENTITIES {
        use std::fmt::Write;
        let _ = write!(
            json,
            "{{\"id\":{i},\"x\":{},\"z\":{},\"hp\":{},\"arch\":{},\"tag\":{},\"fact\":{}}},",
            world.pos_x_q8[i],
            world.pos_z_q8[i],
            world.hp[i],
            world.archetype[i],
            world.lutag[i],
            world.fact_mask[i]
        );
        work += 7;
        // Post-hoc filter matching exact same query
        let x = world.pos_x_q8[i];
        let z = world.pos_z_q8[i];
        if x >= q.aabb_min_q8[0]
            && x <= q.aabb_max_q8[0]
            && z >= q.aabb_min_q8[1]
            && z <= q.aabb_max_q8[1]
            && (q.anomaly_only == 0 || world.hp[i] < q.hp_thresh)
            && !is_forbidden_lutag(world.lutag[i])
            && !fact_blocked(world.fact_mask[i], q.viewer_fact_mask)
            && filtered_rows < u32::from(q.max_rows)
        {
            let dx = (i32::from(x) - cx) as i64;
            let dz = (i32::from(z) - cz) as i64;
            let dist = det_isqrt_u64((dx * dx + dz * dz) as u64) as u32;
            ccs_row_digest = fold_ecs_row(ccs_row_digest, filtered_rows, x, z, world.hp[i], world.archetype[i], dist);
            filtered_rows += 1;
        }
    }
    json.push_str("]}");

    // 2. Full-clone speculative sandbox (deep copies all SoA Vecs + scans all 2,048 entities for diff)
    let mut clone_hp = world.hp.clone();
    let mut clone_x = world.pos_x_q8.clone();
    let clone_z = world.pos_z_q8.clone();
    let clone_arch = world.archetype.clone();
    let clone_flags = world.flags.clone();
    work += (O17_ENTITIES * 5) as u64;
    for &eid in patch.target_entities {
        let idx = eid as usize;
        clone_hp[idx] = (i32::from(clone_hp[idx]) + i32::from(patch.hp_delta)).clamp(0, 1000) as u16;
        clone_x[idx] = clone_x[idx].wrapping_add(4);
    }
    let mut targets = patch.target_entities.to_vec(); // an entity named twice is still one entity
    targets.sort_unstable();
    targets.dedup();
    for tick in 0..SANDBOX_TICKS {
        for &eid in &targets {
            let idx = eid as usize;
            clone_hp[idx] = clone_hp[idx].saturating_sub(if tick % 20 == 0 { 1 } else { 0 });
            clone_x[idx] = clone_x[idx].wrapping_add(1);
            work += 1;
        }
    }
    let mut state_diffs = 0u32;
    let mut s_dig = base_dig;
    for i in 0..O17_ENTITIES {
        work += 1;
        if clone_hp[i] != world.hp[i] || clone_x[i] != world.pos_x_q8[i] {
            state_diffs += 1;
            s_dig = mix_u64(
                s_dig,
                (i as u64)
                    ^ (u64::from(clone_hp[i]) << 16)
                    ^ (u64::from(clone_x[i] as u16) << 32),
            );
        }
    }
    // Every node and voice is checked again on patched copies
    let mut fg = world.ui_fg_rgb.clone();
    fg[patch.ui_text_rgb.0] = patch.ui_text_rgb.1;
    let mut peaks: Vec<u32> = world.audio_peak_q12.iter().map(|&p| u32::from(p)).collect();
    let (voice, gain) = patch.audio_gain_q12;
    peaks[voice] = u32::try_from((u64::from(peaks[voice]) * u64::from(gain)) >> 12).unwrap_or(u32::MAX);
    let mut a11y_faults = 0u32;
    let mut flash_faults = 0u32;
    for (n, &bg) in world.ui_bg_rgb.iter().enumerate() {
        let had = wcag_contrast_x10(world.ui_fg_rgb[n], bg) >= WCAG_AAA_X10;
        a11y_faults += u32::from(had && wcag_contrast_x10(fg[n], bg) < WCAG_AAA_X10);
        let half_period = if n == patch.ui_blink.0 { patch.ui_blink.1 } else { 0 };
        flash_faults += u32::from(blink_flashes(fg[n], bg, half_period, world.ui_area_permille[n]));
        work += 2;
    }
    let audio_clips = peaks.iter().filter(|&&p| p > 4_096).count() as u32;
    work += peaks.len() as u64;
    let (from, to) = patch.ui_focus_next;
    let mut focus = T17aGraphCsr {
        node_off: world.ui_focus.node_off.clone(),
        edges: world.ui_focus.edges.clone(),
        edit: GraphEdit::default(),
    };
    let edge = focus.node_off[from] as usize;
    if focus.node_off[from] == focus.node_off[from + 1] {
        focus.edges.insert(edge, to);
        for off in &mut focus.node_off[from + 1..] { *off += 1; }
    } else {
        focus.edges[edge] = to;
    }
    let (focus_traps, _, focus_work) = focus.tarjan_full_baseline();
    work += focus_work;
    let mut receipt = SpeculativeDiffReceipt64 {
        sandbox_digest: fold_aux_edits(s_dig, world, patch),
        base_digest: base_dig,
        perf_delta_ns: patch.extra_frame_ns,
        mem_delta_b: patch.extra_pool5_bytes,
        state_diffs,
        a11y_faults,
        flash_faults,
        focus_traps,
        audio_clips,
        first_blame_edge: u32::MAX,
        sarif_count: a11y_faults + flash_faults + focus_traps + audio_clips,
        rollback_clean: 1, // the clone is thrown away
    };

    // 3. Unindexed Causal Blame scan
    let (symptoms, n) = receipt_symptoms(&receipt);
    let top = blame.rank_top_culprit_baseline(&symptoms[..n]);
    receipt.first_blame_edge = top.first_edge;
    work += top.work;

    // 4. Full-graph 10k-node Tarjan SCC + HashMap heatmap
    let (sccs, cyc_nodes, tw) = graph.tarjan_full_baseline();
    work += tw;
    let mut hmap: HashMap<u32, NodeHeatmap16> = HashMap::with_capacity(heat_events.len());
    for &(nid, ns, fuel) in heat_events {
        let e = hmap.entry(nid).or_default();
        e.hit_count = e.hit_count.wrapping_add(1);
        e.total_ns = e.total_ns.wrapping_add(ns);
        e.total_fuel = e.total_fuel.wrapping_add(fuel);
        e.last_tick = 42;
        work += 1;
    }

    let clone_bytes = (clone_hp.capacity()
        + clone_x.capacity()
        + clone_z.capacity()
        + clone_arch.capacity()
        + clone_flags.capacity()
        + targets.capacity())
        * size_of::<u16>()
        + (fg.capacity() + peaks.capacity() + focus.node_off.capacity() + focus.edges.capacity()) * size_of::<u32>();
    let map_buckets = (hmap.capacity() * 8 / 7).next_power_of_two();
    let tarjan_bytes =
        graph.node_count() * (4 + 4 + 1) + map_buckets * (size_of::<(u32, NodeHeatmap16)>() + 1);
    let total_bytes = (json.capacity() + clone_bytes + tarjan_bytes + size_of::<BlameScratch>()) as u64;

    (ccs_row_digest, receipt, top.node, (sccs, cyc_nodes), work, total_bytes)
}

fn run_o17() -> KernelReport {
    let world = LiveWorldSoA::generate();
    let snapshot = world.sandbox_base().expect("valid immutable fixture");
    let pre_digest_256 = snapshot.digest;
    let base_dig64 = snapshot.digest64();

    let query = McpQuerySpec24 {
        domain_mask: MCP_DOMAIN_ECS,
        viewer_fact_mask: 0x03, // the two public bits, not the secret 0x04
        aabb_min_q8: [-600, -600],
        aabb_max_q8: [600, 600],
        max_rows: 64,
        anomaly_only: 1,
        perf_thresh_us: 0,
        mem_thresh_kb: 0,
        hp_thresh: 40,
    };
    let patch = SpeculativePatch {
        target_entities: &[4, 17, 33, 64, 128, 256, 300, 512, 600, 777, 900, 1024, 1200, 1400, 1700, 1999],
        hp_delta: -12,
        ui_text_rgb: (14, 0x707070),  // 3.7:1 on the dark panel
        ui_focus_next: (29, 20),      // focus never leaves 20..=29
        ui_blink: (O17_BANNER_NODE, 8), // seven changes in a second
        audio_gain_q12: (3, 6_144),   // x 1.5
        extra_pool5_bytes: 32_768,
        extra_frame_ns: 12_500_000,
    };
    let blame = CausalBlameGraph::build_fixture();

    let mut t17a = T17aGraphCsr::build_10k_dag();
    // Inject a 6-node cycle inside subgraph #120 (nodes 4800..4840): 4815 -> 4810!
    t17a.inject_cycle_edge(4815, 4810);

    let mut heat_events = Vec::with_capacity(256);
    for i in 0..256u32 {
        heat_events.push((4800 + (i % 40), 120 + (i * 3), 4 + (i & 7)));
    }

    let (base_ccs_dig, base_rcpt, base_culprit, base_scc, base_work, base_bytes) =
        o17_baseline_run(&world, base_dig64, query, &patch, &blame, &t17a, &heat_events);

    let mut ccs = CcsSlabWriter::new();
    let mut cow = CowSandboxOverlay::new();
    let mut blame_ws = BlameScratch::new();
    let mut t17a_ws = T17aIncrementalWorkspace::new();

    let o17_v2_step = |ccs: &mut CcsSlabWriter,
                       cow: &mut CowSandboxOverlay,
                       blame_ws: &mut BlameScratch,
                       t17a_ws: &mut T17aIncrementalWorkspace|
     -> (u64, SpeculativeDiffReceipt64, u32, (u32, u32), u64) {
        let grant = ViewerGrant { viewer: 7, revision: 1, facts: 3 };
        let mut session = EcsProjection::open(&world, grant, query).expect("a query for ECS rows");
        session.page(grant, 0, ccs).expect("first page");
        let (ccs_dig, w1) = (ccs.row_digest, session.work);
        let (mut rcpt, w2) =
            cow.execute_and_rollback(&snapshot, &patch, t17a_ws).expect("16 known entities");
        let (symptoms, n) = receipt_symptoms(&rcpt);
        let top = blame.rank_top_culprit_v2(&symptoms[..n], blame_ws);
        rcpt.first_blame_edge = top.first_edge;
        let (sccs, cyc_nodes, w4) = t17a_ws.tarjan_incremental_from_edge(&t17a, 4815);
        for &(nid, ns, fuel) in &heat_events {
            t17a_ws.record_heat(nid, ns, fuel, 42);
        }
        let w5 = heat_events.len() as u64;
        (ccs_dig, rcpt, top.node, (sccs, cyc_nodes), w1 + w2 + top.work + w4 + w5)
    };

    let (v2_ccs_dig, v2_rcpt, v2_culprit, v2_scc, v2_work) =
        o17_v2_step(&mut ccs, &mut cow, &mut blame_ws, &mut t17a_ws);
    let post_digest_256 = world.blake3_digest();
    let ccs_len = ccs.len;
    let ccs_rows = ccs.rows_emitted;
    let ccs_bytes_hash = fnv1a64(&ccs.buf[..ccs_len]);

    let invariant_ok = v2_ccs_dig == base_ccs_dig
        && ccs_len <= O17_CCS_SLAB_BYTES
        && ccs_rows > 0
        && !ccs.truncated
        && post_digest_256 == pre_digest_256
        && v2_rcpt == base_rcpt
        && v2_rcpt.sarif_count == 4
        && v2_rcpt.rollback_clean == 1
        && v2_rcpt.first_blame_edge == 0 // edge 7 -> 20, the first of the fixture
        && v2_culprit == base_culprit
        && v2_culprit == 7
        && v2_scc == base_scc
        && v2_scc == (1, 6);

    let v2_bytes = (ccs.buf.capacity() + size_of::<CcsSlabWriter>() + size_of::<EcsProjection>()
        + size_of::<CowSandboxOverlay>()
        + blame_ws.resident_bytes()
        + t17a_ws.resident_bytes()) as u64;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        2,
        6,
        || {
            let (d, r, c, (s, n), _, _) =
                o17_baseline_run(&world, base_dig64, query, &patch, &blame, &t17a, &heat_events);
            mix_u64(d ^ r.sandbox_digest, (u64::from(c) << 32) | (u64::from(s) << 16) | u64::from(n))
        },
        || {
            let (d, r, c, (s, n), _) =
                o17_v2_step(&mut ccs, &mut cow, &mut blame_ws, &mut t17a_ws);
            mix_u64(d ^ r.sandbox_digest, (u64::from(c) << 32) | (u64::from(s) << 16) | u64::from(n))
        },
    );
    let _ = black_box_u64(base_ret ^ v2_ret);

    let digest = mix_u64(
        mix_u64(v2_ccs_dig ^ ccs_bytes_hash, v2_rcpt.sandbox_digest),
        mix_u64(u64::from(v2_culprit), (u64::from(v2_scc.0) << 16) | u64::from(v2_scc.1)),
    );

    KernelReport {
        id: "O17",
        name: "ai_mcp_query_sandbox_blame_v2",
        subsystem: "D41/ST1/ED2a",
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
            "ccs={ccs_len}B rows={ccs_rows} dense visible ordinals, host grant checked per page, faults={} blame=#{v2_culprit} t17a_10k_scc=({},{})",
            v2_rcpt.sarif_count, v2_scc.0, v2_scc.1
        ),
    }
}

// ============================================================================
// O18: Per-Pixel-First 6-Ch Count-SAT BT.1702-3, WCAG AAA & AccessKit Sync
// ============================================================================

const O18_IMG_W: usize = 256;
const O18_IMG_H: usize = 144;
const O18_WIN_CELLS_W: usize = 16; // 64 px (10-deg FOV width)
const O18_WIN_CELLS_H: usize = 12; // 48 px (10-deg FOV height)
const O18_WIN_W: usize = O18_WIN_CELLS_W * 4;
const O18_WIN_H: usize = O18_WIN_CELLS_H * 4;
const O18_WIN_PIXELS: u16 = (O18_WIN_W * O18_WIN_H) as u16; // 3,072 px
const O18_FLASH_AREA_THRESH: u16 = O18_WIN_PIXELS / 4; // 768 px (25% of 10-deg FOV)
const O18_GRATING_WORDS: usize = O18_IMG_W * O18_IMG_H / 64; // 4,608 B, one bit a pixel
const O18_A11Y_NODES: usize = 1024;
const O18_A11Y_FRAMES: usize = 30;

/// Exact IEC 61966-2-1 sRGB EOTF quantized to Q16 [0..=65535] (512 B .rodata, 0 libm!).
pub const SRGB_TO_LIN_Q16: [u16; 256] = [
        0,    20,    40,    60,    80,    99,   119,   139,   159,   179,   199,   219,   241,   264,   288,   313,
      340,   367,   396,   427,   458,   491,   526,   562,   599,   637,   677,   718,   761,   805,   851,   898,
      947,   997,  1048,  1101,  1156,  1212,  1270,  1330,  1391,  1453,  1517,  1583,  1651,  1720,  1790,  1863,
     1937,  2013,  2090,  2170,  2250,  2333,  2418,  2504,  2592,  2681,  2773,  2866,  2961,  3058,  3157,  3258,
     3360,  3464,  3570,  3678,  3788,  3900,  4014,  4129,  4247,  4366,  4488,  4611,  4736,  4864,  4993,  5124,
     5257,  5392,  5530,  5669,  5810,  5953,  6099,  6246,  6395,  6547,  6700,  6856,  7014,  7174,  7335,  7500,
     7666,  7834,  8004,  8177,  8352,  8528,  8708,  8889,  9072,  9258,  9445,  9635,  9828, 10022, 10219, 10417,
    10619, 10822, 11028, 11235, 11446, 11658, 11873, 12090, 12309, 12530, 12754, 12980, 13209, 13440, 13673, 13909,
    14146, 14387, 14629, 14874, 15122, 15371, 15623, 15878, 16135, 16394, 16656, 16920, 17187, 17456, 17727, 18001,
    18277, 18556, 18837, 19121, 19407, 19696, 19987, 20281, 20577, 20876, 21177, 21481, 21787, 22096, 22407, 22721,
    23038, 23357, 23678, 24002, 24329, 24658, 24990, 25325, 25662, 26001, 26344, 26688, 27036, 27386, 27739, 28094,
    28452, 28813, 29176, 29542, 29911, 30282, 30656, 31033, 31412, 31794, 32179, 32567, 32957, 33350, 33745, 34143,
    34544, 34948, 35355, 35764, 36176, 36591, 37008, 37429, 37852, 38278, 38706, 39138, 39572, 40009, 40449, 40891,
    41337, 41785, 42236, 42690, 43147, 43606, 44069, 44534, 45002, 45473, 45947, 46423, 46903, 47385, 47871, 48359,
    48850, 49344, 49841, 50341, 50844, 51349, 51858, 52369, 52884, 53401, 53921, 54445, 54971, 55500, 56032, 56567,
    57105, 57646, 58190, 58737, 59287, 59840, 60396, 60955, 61517, 62082, 62650, 63221, 63795, 64372, 64952, 65535,
];

/// Exact ST 2084 HDR PQ EOTF LUT quantized to cd/m^2 [0..=10000] (512 B .rodata, 0 libm!).
pub const PQ_TO_NITS_U16: [u16; 256] = [
        0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,
        0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     0,     1,     1,
        1,     1,     1,     1,     1,     1,     1,     1,     1,     1,     1,     1,     2,     2,     2,     2,
        2,     2,     2,     2,     3,     3,     3,     3,     3,     4,     4,     4,     4,     4,     5,     5,
        5,     6,     6,     6,     6,     7,     7,     8,     8,     8,     9,     9,    10,    10,    11,    11,
       12,    13,    13,    14,    14,    15,    16,    17,    17,    18,    19,    20,    21,    22,    23,    24,
       25,    26,    27,    28,    30,    31,    32,    34,    35,    37,    38,    40,    42,    44,    46,    47,
       49,    52,    54,    56,    58,    61,    63,    66,    68,    71,    74,    77,    80,    84,    87,    90,
       94,    98,   102,   106,   110,   114,   119,   124,   128,   133,   139,   144,   150,   155,   161,   168,
      174,   181,   188,   195,   202,   210,   218,   226,   235,   244,   253,   263,   273,   283,   294,   305,
      316,   328,   340,   353,   366,   380,   394,   409,   424,   440,   456,   473,   490,   509,   527,   547,
      567,   588,   610,   632,   655,   680,   705,   731,   757,   785,   814,   844,   875,   907,   940,   975,
     1010,  1047,  1086,  1125,  1167,  1209,  1254,  1299,  1347,  1396,  1447,  1500,  1555,  1612,  1671,  1732,
     1796,  1862,  1930,  2000,  2074,  2150,  2229,  2311,  2395,  2483,  2575,  2669,  2768,  2870,  2975,  3085,
     3199,  3317,  3439,  3566,  3698,  3835,  3977,  4125,  4278,  4437,  4602,  4773,  4951,  5136,  5327,  5526,
     5733,  5948,  6171,  6403,  6643,  6893,  7153,  7423,  7703,  7994,  8297,  8612,  8939,  9279,  9633, 10000,
];

#[inline]
pub fn rgb_to_luma_q16(r: u8, g: u8, b: u8) -> u32 {
    let rl = u32::from(SRGB_TO_LIN_Q16[r as usize]);
    let gl = u32::from(SRGB_TO_LIN_Q16[g as usize]);
    let bl = u32::from(SRGB_TO_LIN_Q16[b as usize]);
    (13_933 * rl + 46_871 * gl + 4_732 * bl) >> 16
}

/// Exact integer WCAG 2.2 AAA contrast test (`7.0:1` normal, `4.5:1` large, `3.0:1` UI) — zero libm!
#[inline]
pub fn wcag_contrast_x10(fg_rgb: u32, bg_rgb: u32) -> u32 {
    let l1 = rgb_to_luma_q16(((fg_rgb >> 16) & 0xFF) as u8, ((fg_rgb >> 8) & 0xFF) as u8, (fg_rgb & 0xFF) as u8);
    let l2 = rgb_to_luma_q16(((bg_rgb >> 16) & 0xFF) as u8, ((bg_rgb >> 8) & 0xFF) as u8, (bg_rgb & 0xFF) as u8);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    // (L_hi + 0.05) / (L_lo + 0.05) scaled by 10, where 0.05 * 65535 = 3277
    ((hi + 3277) * 10) / (lo + 3277)
}

#[inline]
pub fn wcag_aaa_target_ok(w_px: u16, h_px: u16) -> bool {
    w_px >= 44 && h_px >= 44
}

/// WCAG 2.2 and BT.1702-3: flashes over exactly a quarter of the area still pass.
#[inline]
pub fn flash_area_hazard(flashing: usize, area: usize) -> bool {
    flashing * 4 > area
}

fn saturated_red(v: [u32; 3]) -> bool {
    v[0] > 0 && v[0] * 5 >= 4 * (v[0] + v[1] + v[2])
}

/// Direction of a red transition (+1 into a saturated red, -1 out of it, 0 none), WCAG 2.2 as
/// `sapphire_testkit::flashes` reads it: one state has R / (R + G + B) >= 0.8 and the two states are more
/// than 0.2 apart in CIE 1976 u'v'. Inputs are linear Q16. A state darker than 0.005 reads as D65 white.
pub fn red_transition(p: [u32; 3], c: [u32; 3]) -> i8 {
    let (pr, cr) = (saturated_red(p), saturated_red(c));
    if !pr && !cr {
        return 0;
    }
    let uv = |v: [u32; 3]| -> [i64; 2] {
        let [r, g, b] = v.map(u64::from);
        let y = 2_126 * r + 7_152 * g + 722 * b;
        if y < 3_276_750 {
            return [12_965, 30_692]; // 0.19783, 0.46832 in Q16
        }
        let x = 4_124 * r + 3_576 * g + 1_805 * b;
        let z = 193 * r + 1_192 * g + 9_505 * b;
        let d = x + 15 * y + 3 * z;
        [(((4 * x) << 16) / d) as i64, (((9 * y) << 16) / d) as i64]
    };
    let (a, b) = (uv(p), uv(c));
    let (du, dv) = (a[0] - b[0], a[1] - b[1]);
    if du * du + dv * dv <= 171_798_691 {
        return 0;
    }
    match (pr, cr) {
        (false, true) => 1,
        (true, false) => -1,
        _ if c[0] >= p[0] => 1,
        _ => -1,
    }
}

/// BT.1702-3 Annex 1 guideline 2, one line of pixels: more than five light-dark pairs whose steps meet the
/// flash luminance rule. `mark` gets every pixel index from the first to the last step of such a run.
/// A run ends when no step comes for more than a tenth of the line.
fn grating_line(n: usize, luma: impl Fn(usize) -> u32, mut mark: impl FnMut(usize)) {
    let max_gap = n / 10;
    let (mut lo, mut hi) = (luma(0), luma(0));
    let (mut dir, mut steps, mut first, mut last) = (0i8, 0u32, 0usize, 0usize);
    let mut close = |steps: u32, first: usize, last: usize| {
        if steps > 10 {
            (first..=last).for_each(&mut mark);
        }
    };
    for x in 1..n {
        let l = luma(x);
        lo = lo.min(l);
        hi = hi.max(l);
        let d = if l - lo >= 6_554 && lo < 52_429 && dir != 1 {
            1
        } else if hi - l >= 6_554 && l < 52_429 && dir != -1 {
            -1
        } else {
            0
        };
        if d == 0 && ((dir == 1 && l == hi) || (dir == -1 && l == lo)) {
            (lo, hi) = (l, l); // still moving the same way: follow the extreme
        }
        if d != 0 {
            if steps == 0 {
                first = x;
            }
            (dir, steps, last, lo, hi) = (d, steps + 1, x, l, l);
        } else if steps > 0 && x - last > max_gap {
            close(steps, first, last);
            (steps, dir, lo, hi) = (0, 0, l, l);
        }
    }
    close(steps, first, last);
}

/// One bit a pixel: rows OR columns.
pub fn grating_mask(rgb: &[[u8; 3]], out: &mut [u64; O18_GRATING_WORDS]) {
    out.fill(0);
    let l = |i: usize| rgb_to_luma_q16(rgb[i][0], rgb[i][1], rgb[i][2]);
    for y in 0..O18_IMG_H {
        grating_line(O18_IMG_W, |x| l(y * O18_IMG_W + x), |x| {
            let i = y * O18_IMG_W + x;
            out[i >> 6] |= 1 << (i & 63);
        });
    }
    for x in 0..O18_IMG_W {
        grating_line(O18_IMG_H, |y| l(y * O18_IMG_W + x), |y| {
            let i = y * O18_IMG_W + x;
            out[i >> 6] |= 1 << (i & 63);
        });
    }
}

/// `still` = all grating pixels, `moving` = all pixels of the gratings that change direction, oscillate, flash or
/// reverse in contrast: the whole pattern, not only its changed pixels. `moving_grating` counts them.
pub fn grating_hazard(still: usize, moving: usize) -> bool {
    let n = O18_IMG_W * O18_IMG_H;
    still * 5 > n * 2 || moving * 4 > n
}

/// Pixels of the connected regions of `mask` that hold at least one pixel that went `back_and_forth`. Pixels that
/// touch at a corner are connected. A smooth flow in one direction counts as moving too, and a reviewer decides
/// about it.
pub fn moving_grating(mask: &[u64; O18_GRATING_WORDS], back_and_forth: impl Fn(usize) -> bool) -> usize {
    let mut left = *mask;
    let mut open = Vec::new();
    let mut moving = 0;
    for start in 0..O18_IMG_W * O18_IMG_H {
        let mut take = |i: usize, open: &mut Vec<usize>| {
            if left[i >> 6] >> (i & 63) & 1 != 0 {
                left[i >> 6] &= !(1 << (i & 63));
                open.push(i);
            }
        };
        take(start, &mut open);
        let (mut size, mut moves) = (0, false);
        while let Some(i) = open.pop() {
            size += 1;
            moves |= back_and_forth(i);
            let (x, y) = (i % O18_IMG_W, i / O18_IMG_W);
            for ny in y.saturating_sub(1)..=(y + 1).min(O18_IMG_H - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(O18_IMG_W - 1) {
                    take(ny * O18_IMG_W + nx, &mut open);
                }
            }
        }
        if moves {
            moving += size;
        }
    }
    moving
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlashWindowSummary {
    pub max_rising_luma: u16,
    pub max_falling_luma: u16,
    pub max_union_luma: u16,
    pub max_rising_red: u16,
    pub max_falling_red: u16,
    pub max_union_red: u16,
    pub max_spatial_grating: u16,
}

/// Five independent 12-bit counters fit in a u64. No carry can cross a
/// field: at most 64 * 48 = 3072 pixels, and outgoing contributions are
/// removed before incoming ones are added. Polarity unions are disjoint.
/// These widths are for the 256x144 fixture only.
const _: () = assert!(O18_WIN_W * O18_WIN_H < 4096 && O18_GRATING_WORDS >= O18_IMG_W);

fn sweep_windows<const STEP: usize>(columns: &mut [u64], pixel: impl Fn(usize) -> u64, mut visit: impl FnMut(u64)) {
    const { assert!(STEP == 1 || (STEP == 4 && O18_WIN_H % 4 == 0 && O18_IMG_H % 4 == 0)); }
    let columns = &mut columns[..O18_IMG_W];
    columns.fill(0);
    for y in (0..O18_IMG_H).step_by(STEP) {
        for (x, col) in columns.iter_mut().enumerate() {
            if y >= O18_WIN_H { *col -= pixel((y - O18_WIN_H) * O18_IMG_W + x); }
            *col += pixel(y * O18_IMG_W + x);
        }
        if y + STEP < O18_WIN_H { continue; }
        let mut sum: u64 = columns[..O18_WIN_W].iter().sum();
        visit(sum);
        for x in O18_WIN_W..O18_IMG_W {
            sum = sum - columns[x - O18_WIN_W] + columns[x];
            visit(sum);
        }
    }
}

impl CountSat6Ch {
    pub fn zeroed() -> Self {
        Self {
            rising_luma: [0; SAT_CELLS],
            falling_luma: [0; SAT_CELLS],
            union_luma: [0; SAT_CELLS],
            rising_red: [0; SAT_CELLS],
            falling_red: [0; SAT_CELLS],
            spatial_grating: [0; SAT_CELLS],
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        self.rising_luma.fill(0);
        self.falling_luma.fill(0);
        self.union_luma.fill(0);
        self.rising_red.fill(0);
        self.falling_red.fill(0);
        self.spatial_grating.fill(0);
    }

    #[inline]
    fn build_2d_prefix(arr: &mut [u16; SAT_CELLS]) {
        for y in 0..SAT_H {
            let row = y * SAT_W;
            let mut row_acc = 0u16;
            for x in 0..SAT_W {
                row_acc = row_acc.wrapping_add(arr[row + x]);
                let above = if y > 0 { arr[row - SAT_W + x] } else { 0 };
                arr[row + x] = row_acc.wrapping_add(above);
            }
        }
    }

    #[inline]
    pub fn rect_sum(sat: &[u16; SAT_CELLS], x0: usize, y0: usize, x1: usize, y1: usize) -> u16 {
        let br = sat[y1 * SAT_W + x1];
        let tr = if y0 > 0 { sat[(y0 - 1) * SAT_W + x1] } else { 0 };
        let bl = if x0 > 0 { sat[y1 * SAT_W + (x0 - 1)] } else { 0 };
        let tl = if x0 > 0 && y0 > 0 {
            sat[(y0 - 1) * SAT_W + (x0 - 1)]
        } else {
            0
        };
        br.wrapping_sub(tr).wrapping_sub(bl).wrapping_add(tl)
    }

    /// Preserve the phase of every 4x4 tile until all 18,721 pixel origins have
    /// been covered. Then turn each bitmap into its count and prefix in place.
    pub fn analyze_frame_pair(
        &mut self,
        prev_rgb: &[[u8; 3]],
        curr_rgb: &[[u8; 3]],
        minmax: &mut MinMaxLumaGrid,
    ) -> (FlashWindowSummary, u64) {
        self.clear();
        let mut grating_bits = [0u64; O18_GRATING_WORDS]; // on the stack, billed in run_o18
        grating_mask(curr_rgb, &mut grating_bits);
        minmax.min_luma.fill(255);
        minmax.max_luma.fill(0);
        let mut work = 2 * (O18_IMG_W * O18_IMG_H) as u64; // the row pass and the column pass

        // Per-pixel classification BEFORE downsampling to the 64x36 grid, which would average 1-2 px lines away
        for y in 0..O18_IMG_H {
            let cy = y >> 2;
            let row_off = y * O18_IMG_W;
            for x in 0..O18_IMG_W {
                let idx = row_off + x;
                let p = prev_rgb[idx];
                let c = curr_rgb[idx];

                let cr = u32::from(SRGB_TO_LIN_Q16[c[0] as usize]);
                let cg = u32::from(SRGB_TO_LIN_Q16[c[1] as usize]);
                let cb = u32::from(SRGB_TO_LIN_Q16[c[2] as usize]);
                let lc = (13_933 * cr + 46_871 * cg + 4_732 * cb) >> 16;

                let cell = cy * SAT_W + (x >> 2);
                let l8 = (lc >> 8) as u8;
                if l8 < minmax.min_luma[cell] {
                    minmax.min_luma[cell] = l8;
                }
                if l8 > minmax.max_luma[cell] {
                    minmax.max_luma[cell] = l8;
                }

                let bit = 1u16 << ((y & 3) * 4 + (x & 3));
                if grating_bits[idx >> 6] >> (idx & 63) & 1 != 0 { self.spatial_grating[cell] |= bit; }
                work += 1;
                // Equal colors can still contribute to the spatial grating above.
                if p == c { continue; }
                let pr = u32::from(SRGB_TO_LIN_Q16[p[0] as usize]);
                let pg = u32::from(SRGB_TO_LIN_Q16[p[1] as usize]);
                let pb = u32::from(SRGB_TO_LIN_Q16[p[2] as usize]);
                let lp = (13_933 * pr + 46_871 * pg + 4_732 * pb) >> 16;
                // General BT.1702-3 / WCAG 2.2 flash: |dL| >= 0.10 (6554) & min(L) < 0.80 (52429)
                let (hi_l, lo_l) = if lc >= lp { (lc, lp) } else { (lp, lc) };
                if (hi_l - lo_l) >= 6554 && lo_l < 52_429 {
                    if lc > lp {
                        self.rising_luma[cell] |= bit;
                    } else {
                        self.falling_luma[cell] |= bit;
                    }
                    self.union_luma[cell] |= bit;
                }

                match red_transition([pr, pg, pb], [cr, cg, cb]) {
                    1 => self.rising_red[cell] |= bit,
                    -1 => self.falling_red[cell] |= bit,
                    _ => {}
                }
            }
        }

        // The grating mask has been consumed. Reuse its storage for the
        // moving columns, with one packed add or subtract per entering or leaving pixel.
        let mut best = FlashWindowSummary::default();
        // A band of four identical flag rows makes every window sum at
        // y=4k+r a linear interpolation of the sums at 4k and 4k+4. This
        // holds for each x, each polarity and their unions. When all bands
        // pass the test, the extrema therefore occur at aligned y. Check
        // every x in either case. Any differing bit forces the full sweep.
        let mut mismatch = 0u16;
        for plane in [&self.rising_luma, &self.falling_luma, &self.rising_red,
                      &self.falling_red, &self.spatial_grating] {
            for &v in plane { mismatch |= (v ^ (v >> 4)) & 0x0fff; }
        }
        let pixel = |i: usize| {
            let (x, y) = (i % O18_IMG_W, i / O18_IMG_W);
            let cell = (y >> 2) * SAT_W + (x >> 2);
            let bit = ((y & 3) << 2) + (x & 3);
            let flag = |plane: &[u16; SAT_CELLS]| u64::from((plane[cell] >> bit) & 1);
            flag(&self.rising_luma) | flag(&self.falling_luma) << 12
                | flag(&self.rising_red) << 24 | flag(&self.falling_red) << 36
                | flag(&self.spatial_grating) << 48
        };
        let visit = |sum: u64| {
            let [rl, fl, rr, fr, sg] = std::array::from_fn(|i| ((sum >> (12 * i)) & 0xfff) as u16);
            best.max_rising_luma = best.max_rising_luma.max(rl);
            best.max_falling_luma = best.max_falling_luma.max(fl);
            best.max_union_luma = best.max_union_luma.max(rl + fl);
            best.max_rising_red = best.max_rising_red.max(rr);
            best.max_falling_red = best.max_falling_red.max(fr);
            best.max_union_red = best.max_union_red.max(rr + fr);
            best.max_spatial_grating = best.max_spatial_grating.max(sg);
        };
        let step = if mismatch == 0 {
            sweep_windows::<4>(&mut grating_bits, pixel, visit);
            best.max_rising_luma *= 4;
            best.max_falling_luma *= 4;
            best.max_union_luma *= 4;
            best.max_rising_red *= 4;
            best.max_falling_red *= 4;
            best.max_union_red *= 4;
            best.max_spatial_grating *= 4;
            4
        } else {
            sweep_windows::<1>(&mut grating_bits, pixel, visit);
            1
        };
        // Charge the row test, five flag reads per vertical update, packed
        // column reads across each scanline and both popcount and prefix.
        work += (5 * SAT_CELLS + 5 * O18_IMG_W * (2 * O18_IMG_H - O18_WIN_H) / step
            + ((O18_IMG_H - O18_WIN_H) / step + 1) * (2 * O18_IMG_W - O18_WIN_W)
            + SAT_CELLS * 12) as u64;
        for plane in [&mut self.rising_luma, &mut self.falling_luma, &mut self.union_luma,
                      &mut self.rising_red, &mut self.falling_red, &mut self.spatial_grating] {
            for cell in plane.iter_mut() { *cell = cell.count_ones() as u16; }
            Self::build_2d_prefix(plane);
        }
        (best, work)
    }
}

/// BT.1702-3 HDR pair in cd/m^2: a change of 20 or more from a darker state under 160, or from a brighter
/// one a Michelson contrast above 1/17. The two rules meet at 160 to 180.
#[inline]
pub fn hdr_flash_pair(a_nits: u16, b_nits: u16) -> bool {
    let (hi, lo) = (u32::from(a_nits.max(b_nits)), u32::from(a_nits.min(b_nits)));
    (lo < 160 && hi - lo >= 20) || (lo >= 160 && 17 * (hi - lo) > hi + lo)
}

/// Counts the pixels of a PQ frame pair that `hdr_flash_pair` flags, and applies the area rule.
/// Missing or unequal planes have no valid count and fail the pair.
pub fn hdr_pq_flash_violation(prev_pq_y: &[u8], curr_pq_y: &[u8]) -> (usize, bool) {
    if prev_pq_y.is_empty() || prev_pq_y.len() != curr_pq_y.len() { return (0, true); }
    let mut count = 0usize;
    for (&p, &c) in prev_pq_y.iter().zip(curr_pq_y.iter()) {
        count += usize::from(hdr_flash_pair(PQ_TO_NITS_U16[p as usize], PQ_TO_NITS_U16[c as usize]));
    }
    (count, flash_area_hazard(count, prev_pq_y.len()))
}

/// Six counted changes pass. A seventh opposing change in a second fails.
/// The Q16 luminance and sRGB endpoint controls share this time history.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ChangeTrack<T> {
    /// Last six changes in microseconds modulo 2^32, oldest at head.
    /// A stand-alone track can overreport after a very long pause. The
    /// per-pixel cut linter guards every gap with one full-width clock.
    times_us: [u32; 6],
    signal: T,
    seen: u8,
    head: u8,
    dir: i8,
    started: u8,
}

/// Original 32 B layout: six timestamps, low and high Q16, four control bytes.
pub type FlashTrack32 = ChangeTrack<[u16; 2]>;
const _: () = assert!(size_of::<FlashTrack32>() == 32);

pub const FLASH_SWING: u16 = 6_554;
pub const FLASH_DARK: u16 = 52_429;
pub const FLASH_WINDOW_US: u64 = 1_000_000;

impl<T> ChangeTrack<T> {
    const fn empty(signal: T) -> Self {
        Self { times_us: [0; 6], signal, seen: 0, head: 0, dir: 0, started: 0 }
    }

    fn full(&self, now_us: u64) -> bool {
        self.seen == 6 && self.age(6, now_us) < FLASH_WINDOW_US
    }

    /// Age of the nth change from the end, 1 = the last one.
    fn age(&self, n: usize, now_us: u64) -> u64 {
        u64::from((now_us as u32).wrapping_sub(self.times_us[(self.head as usize + 6 - n) % 6]))
    }

    fn forget(&mut self, now_us: u64) {
        if self.seen > 0 && self.age(1, now_us) >= FLASH_WINDOW_US { self.seen = 0; }
    }

    fn back_and_forth(&self, now_us: u64) -> bool {
        self.seen >= 2 && self.age(2, now_us) < FLASH_WINDOW_US
    }

    /// The inclusive last microsecond of the violation, so even a seventh
    /// change at u64::MAX is visible. Zero is reserved for no violation.
    fn record(&mut self, d: i8, now_us: u64) -> Option<u64> {
        debug_assert!(d != 0 && d != self.dir);
        let until = self.full(now_us).then(||
            now_us.saturating_add(FLASH_WINDOW_US - 1 - self.age(6, now_us)));
        self.times_us[self.head as usize] = now_us as u32;
        self.head = (self.head + 1) % 6;
        self.seen = (self.seen + 1).min(6);
        self.dir = d;
        until
    }
}

impl FlashTrack32 {
    pub const fn new() -> Self { Self::empty([0; 2]) }

    /// Direction of the swing since the last counted change.
    fn change(&self, luma: u16) -> i8 {
        let [lo, hi] = self.signal;
        if self.dir != 1 && luma > lo && luma - lo >= FLASH_SWING && lo < FLASH_DARK {
            1
        } else if self.dir != -1 && hi > luma && hi - luma >= FLASH_SWING && luma < FLASH_DARK {
            -1
        } else {
            0
        }
    }

    pub fn push(&mut self, luma: u16, now_us: u64) -> bool {
        self.push_until(luma, now_us).is_some()
    }

    fn push_until(&mut self, luma: u16, now_us: u64) -> Option<u64> {
        if self.started == 0 {
            self.started = 1;
            self.signal = [luma; 2];
            return None;
        }
        self.forget(now_us);
        let d = self.change(luma);
        if d == 0 {
            let [lo, hi] = self.signal;
            self.signal = match self.dir {
                1 if luma >= hi => [luma; 2],
                -1 if luma <= lo => [luma; 2],
                _ => [lo.min(luma), hi.max(luma)],
            };
            return None;
        }
        self.signal = [luma; 2];
        self.record(d, now_us)
    }
}

/// Independent temporal oracle for one short, captured pixel trace. Count
/// alternating red transitions over ordered, disjoint sample intervals that
/// may share endpoints. Timestamp each change at the right endpoint. This
/// interpretation admits more paths than one particular choice of extrema.
/// It uses the same Q16 pair predicate, not a separate colour model.
///
/// For each prefix, length (1..=7) and final direction, retain the latest
/// possible first counted frame (one-based, zero means impossible). A later
/// start dominates an earlier one for *every* future suffix. For an edge
/// i -> j, extend only opposite-direction chains ending by i. O(7 n²)
/// time, 7,168 reusable tool bytes plus borrowed samples and the witness.
pub struct RedTraceOracle {
    latest: [[[u16; 2]; 7]; 256],
}
const _: () = assert!(size_of::<RedTraceOracle>() == 7_168);

impl RedTraceOracle {
    pub fn new() -> Self { Self { latest: [[[0; 2]; 7]; 256] } }

    /// Return seven zero-based endpoint pairs at the earliest violation.
    pub fn witness(&mut self, times_us: &[u64], rgb: &[[u8; 3]])
        -> Result<Option<[[u8; 2]; 7]>, &'static str>
    {
        if rgb.len() > self.latest.len() || times_us.len() != rgb.len() {
            return Err("invalid red trace length");
        }
        if times_us.windows(2).any(|t| t[0] > t[1]) { return Err("cut clock regressed"); }
        let linear = |i: usize| rgb[i].map(|v| u32::from(SRGB_TO_LIN_Q16[v as usize]));
        let direction = |i, j| match red_transition(linear(i), linear(j)) {
            -1 => Some(0usize), 1 => Some(1), _ => None,
        };
        self.latest[0] = [[0; 2]; 7];
        for j in 1..rgb.len() {
            let mut best = self.latest[j - 1];
            for i in 0..j {
                let Some(d) = direction(i, j) else { continue };
                best[0][d] = j as u16 + 1;
                for k in 1..7 {
                    best[k][d] = best[k][d].max(self.latest[i][k - 1][1 - d]);
                }
            }
            self.latest[j] = best;
            for (mut d, first) in best[6].into_iter().enumerate() {
                if first == 0 || times_us[j] - times_us[usize::from(first) - 1] >= FLASH_WINDOW_US {
                    continue;
                }
                // Retrace only a failing chain. An unchanged prefix winner
                // needs no parent pointer, because its endpoint can be found
                // by walking back to the frame that first attained the value.
                let mut pairs = [[0; 2]; 7];
                let mut end = j;
                for k in (0..7).rev() {
                    while end > 0 && self.latest[end - 1][k][d] == first { end -= 1; }
                    let start = (0..end).find(|&i| direction(i, end) == Some(d)
                        && (k == 0 || self.latest[i][k - 1][1 - d] == first))
                        .expect("the winning prefix has a realizing endpoint");
                    pairs[k] = [start as u8, end as u8];
                    end = start;
                    d = 1 - d;
                }
                return Ok(Some(pairs));
            }
        }
        Ok(None)
    }
}

/// Three preceding colour runs and a longer swing anchor, in the same
/// 40 B as the old red track. Reset all endpoints on a counted change,
/// so a later pair can share an endpoint but cannot overlap its interior.
/// Longer arbitrary chromatic ramps still need the trace oracle.
type RedTrack = ChangeTrack<[[u8; 3]; 4]>;
const _: () = assert!(size_of::<RedTrack>() == 40);

impl RedTrack {
    fn push_red(&mut self, rgb: [u8; 3], now_us: u64) -> Option<u64> {
        self.forget(now_us);
        if self.started == 0 {
            self.started = 1;
            self.signal = [rgb; 4];
            return None;
        }
        let [last, prev, older, anchor] = self.signal;
        if rgb == last { return None; }
        let linear = |p: [u8; 3]| p.map(|v| u32::from(SRGB_TO_LIN_Q16[v as usize]));
        let lin = linear(rgb);
        let mut same_direction = false;
        let from = [last, anchor, prev, older];
        for (i, &p) in from.iter().enumerate() {
            if p == rgb || from[..i].contains(&p) { continue; }
            let d = red_transition(linear(p), lin);
            if d == 0 { continue; }
            if d != self.dir {
                self.signal = [rgb; 4];
                return self.record(d, now_us);
            }
            same_direction = true;
        }
        // Before any counted change, retain the first saturated endpoint
        // if the initial colour was neutral and near both swing extremes.
        let turn = same_direction || self.dir == 0 && saturated_red(lin) && !saturated_red(linear(anchor));
        self.signal = [rgb, last, prev, if turn { rgb } else { anchor }];
        None
    }
}

/// What `FlashCutLinter::push` found in the second that ends at this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlashCutVerdict {
    /// Most pixels of one 10-degree window with more than six opposing changes, and of the whole frame.
    pub general_window: u16,
    pub general_screen: u16,
    pub red_window: u16,
    pub red_screen: u16,
    /// Pixels of all gratings of the frame, and of those in which a pixel went back and forth in this second.
    pub grating: u16,
    pub grating_moving: u16,
}

impl FlashCutVerdict {
    /// A flash area is too large, or gratings cover more than 40% of the screen. No reviewer can clear this.
    fn certain(&self) -> bool {
        let over = |window: u16, screen: u16| {
            flash_area_hazard(usize::from(window), usize::from(O18_WIN_PIXELS))
                || flash_area_hazard(usize::from(screen), O18_IMG_W * O18_IMG_H)
        };
        over(self.general_window, self.general_screen)
            || over(self.red_window, self.red_screen)
            || grating_hazard(usize::from(self.grating), 0)
    }

    pub fn fails(&self) -> bool {
        self.certain() || self.needs_review()
    }

    /// The frame fails only by the 25% rule for moving gratings, and the linter cannot see if they flow smoothly in
    /// one direction, which is exempt. The cut fails until a reviewer confirms that for each such frame.
    pub fn needs_review(&self) -> bool {
        !self.certain() && grating_hazard(usize::from(self.grating), usize::from(self.grating_moving))
    }
}

/// Per-pixel flash and stripe linter over the frames of a cut, at the fixture size (tool RAM only). Every pixel follows its own peaks and
/// valleys for luminance. Red retains three preceding runs and one longer swing
/// anchor. This does not prove every possible chromatic path. A cut fails
/// when this linter or M6's `sapphire_testkit::flashes` fails it; see `needs_review` for the one open case.
pub struct FlashCutLinter {
    general: Vec<FlashTrack32>,
    red: Vec<RedTrack>,
    /// Inclusive deadline for the last seven changes of a pixel, general and red.
    hot_until_us: [Vec<u64>; 2],
    last_sample_us: u64,
}

impl FlashCutLinter {
    pub fn new() -> Self {
        let n = O18_IMG_W * O18_IMG_H;
        Self {
            general: vec![FlashTrack32::new(); n],
            red: vec![RedTrack::empty([[0; 3]; 4]); n],
            hot_until_us: [vec![0; n], vec![0; n]],
            last_sample_us: 0,
        }
    }

    pub fn push(&mut self, rgb: &[[u8; 3]], now_us: u64) -> FlashCutVerdict {
        self.try_push(rgb, now_us).expect("complete frame and monotone cut time")
    }

    pub fn try_push(&mut self, rgb: &[[u8; 3]], now_us: u64) -> Result<FlashCutVerdict, &'static str> {
        if rgb.len() != O18_IMG_W * O18_IMG_H { return Err("invalid flash frame"); }
        let gap = now_us.checked_sub(self.last_sample_us).ok_or("cut clock regressed")?;
        self.last_sample_us = now_us;
        // All pixels use the same clock. One full-width gap check is enough
        // to rule out resurrecting old changes after a long pause or a seek.
        if gap >= FLASH_WINDOW_US {
            for track in &mut self.general { track.seen = 0; }
            for r in &mut self.red { r.seen = 0; }
        }
        let active = |deadline: u64| deadline != 0 && now_us <= deadline;
        let mut screen = [0u16; 2];
        for (i, px) in rgb.iter().enumerate() {
            let luma = rgb_to_luma_q16(px[0], px[1], px[2]) as u16;
            if let Some(until) = self.general[i].push_until(luma, now_us) {
                self.hot_until_us[0][i] = until;
            }
            if let Some(until) = self.red[i].push_red(*px, now_us) {
                self.hot_until_us[1][i] = until;
            }
            for k in 0..2 {
                screen[k] += u16::from(active(self.hot_until_us[k][i]));
            }
        }
        let mut window = [0u16; 2];
        let mut mask = [0u64; O18_GRATING_WORDS];
        if screen != [0, 0] {
            sweep_windows::<1>(&mut mask, |i| {
                u64::from(active(self.hot_until_us[0][i]))
                    | u64::from(active(self.hot_until_us[1][i])) << 12
            }, |sum| {
                window[0] = window[0].max((sum & 0xfff) as u16);
                window[1] = window[1].max((sum >> 12) as u16);
            });
        }
        grating_mask(rgb, &mut mask);
        let back_and_forth =
            |i: usize| self.general[i].back_and_forth(now_us) || self.red[i].back_and_forth(now_us);
        Ok(FlashCutVerdict {
            grating: mask.iter().map(|w| w.count_ones() as u16).sum(),
            grating_moving: moving_grating(&mask, back_and_forth) as u16,
            general_window: window[0],
            general_screen: screen[0],
            red_window: window[1],
            red_screen: screen[1],
        })
    }
}

/// Stage visual emitter classes sharing a single budget per view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageEmitter {
    Light = 0,
    Post = 1,
    Material = 2,
    Decal = 3,
    Ui = 4,
}

/// One track per view for the uniform additive SDR control only. Its output
/// must be exactly the saturated sum at every pixel. Constant sum is insufficient
/// for disjoint emitters. See FixedMaskClamp48 for a separate fixed-mask control.
/// Neither control replaces the post-UI composite linter or human review.
#[repr(C)]
pub struct StageStrobeClamp {
    pub track: FlashTrack32,
    pub shown: [u16; 5],
    pub _zero: u16,
    pub clamped_frames: u32,
}

const _: () = assert!(size_of::<StageStrobeClamp>() == 48);

impl StageStrobeClamp {
    pub fn new() -> Self {
        Self { track: FlashTrack32::new(), shown: [0; 5], _zero: 0, clamped_frames: 0 }
    }

    pub fn resolve(&mut self, requested: [u16; 5], now_us: u64) -> ([u16; 5], bool) {
        // The screen saturates, the mix does not: interpolate on the unsaturated totals.
        let total = |v: &[u16; 5]| v.iter().map(|&x| i64::from(x)).sum::<i64>();
        let sat = |v: i64| v.min(65_535) as u16;
        let (want_total, have_total) = (total(&requested), total(&self.shown));
        let want = sat(want_total);
        let t = &self.track;
        let mut out = requested;
        let clamp = t.started != 0 && t.change(want) != 0 && t.full(now_us);
        if clamp {
            // 8 below the swing: the five interpolated values round by less than 5 in all.
            let [lo, hi] = t.signal;
            let (a, b) = (hi.saturating_sub(FLASH_SWING - 8), lo.saturating_add(FLASH_SWING - 8));
            let got = i64::from(want.clamp(a.min(b), a.max(b)));
            let (num, den) = (got - have_total, want_total - have_total);
            let f = if den == 0 { 0 } else { ((num << 16) / den).clamp(0, 65_536) };
            for (o, &p) in out.iter_mut().zip(&self.shown) {
                *o = (i64::from(p) + (((i64::from(*o) - i64::from(p)) * f) >> 16)) as u16;
            }
            self.clamped_frames = self.clamped_frames.saturating_add(1);
        }
        self.track.push(sat(total(&out)), now_us);
        self.shown = out;
        (out, clamp)
    }
}

/// The only compositor admitted by the fixed-mask control: linear SDR,
/// immutable background and gains, one final floor, saturation. The host
/// owns the input plane and must prove its binding for the whole cut. No
/// moving masks, gain > 1, HDR, colour or dynamic post effects are modelled.
#[derive(Clone, Copy)]
pub struct FixedLumaPixel {
    background: u16,
    gains_q16: [u32; 5],
}

impl FixedLumaPixel {
    pub fn new(background: u16, gains_q16: [i32; 5]) -> Option<Self> {
        gains_q16.iter().all(|g| (0..=65_536).contains(g))
            .then(|| Self { background, gains_q16: gains_q16.map(|g| g as u32) })
    }

    fn luminance(self, levels: [u16; 5]) -> u16 {
        let sum: u64 = self.gains_q16.into_iter().zip(levels)
            .map(|(gain, v)| u64::from(gain) * u64::from(v)).sum();
        (u64::from(self.background) + (sum >> 16)).min(65_535) as u16
    }
}

/// Alternative 48 B control, selected for the entire cut instead of the
/// uniform model. Includes a borrow of the immutable host-owned input.
/// D = max(total increase, total decrease) bounds every pixel's change.
/// Charge min(D, S) per sample, S = 6,554. Six complete swings need at
/// least 6*S on disjoint sample intervals. A seventh opposing change in
/// a second implies six such swings, even if the first began earlier.
/// Five timestamped full buckets + a remainder keep the debit < 6*S:
/// each completed bucket is charged at its LAST contributing sample.
/// The resulting suppression can be severe even for harmless transitions.
#[repr(C)]
pub struct FixedMaskClamp48<'a, const N: usize> {
    plane: &'a [FixedLumaPixel; N],
    last_us: u64,
    full_us: [u32; 5],
    shown: [u16; 5],
    partial: u16,
}
const _: () = assert!(size_of::<FixedMaskClamp48<1>>() == 48);

impl<'a, const N: usize> FixedMaskClamp48<'a, N> {
    pub fn new(plane: &'a [FixedLumaPixel; N], initial: [u16; 5], now_us: u64) -> Option<Self> {
        if N == 0 { return None; }
        let expired = (now_us as u32).wrapping_sub(FLASH_WINDOW_US as u32);
        Some(Self { plane, last_us: now_us, full_us: [expired; 5], shown: initial, partial: 0 })
    }

    pub fn luminance(&self, i: usize) -> Option<u16> {
        self.plane.get(i).map(|pixel| pixel.luminance(self.shown))
    }

    fn variation(from: [u16; 5], to: [u16; 5]) -> u32 {
        let (mut up, mut down) = (0, 0);
        for (a, b) in from.into_iter().zip(to) {
            up += u32::from(b.saturating_sub(a));
            down += u32::from(a.saturating_sub(b));
        }
        up.max(down)
    }

    pub fn resolve(&mut self, requested: [u16; 5], now_us: u64) -> Option<([u16; 5], bool)> {
        let gap = now_us.checked_sub(self.last_us)?;
        self.last_us = now_us;
        if gap >= FLASH_WINDOW_US { self.partial = 0; }
        let now = now_us as u32;
        let mut free = None;
        for (i, time) in self.full_us.iter_mut().enumerate() {
            if gap >= FLASH_WINDOW_US || now.wrapping_sub(*time) >= FLASH_WINDOW_US as u32 {
                *time = now.wrapping_sub(FLASH_WINDOW_US as u32);
                free = Some(i);
            }
        }
        let swing = u32::from(FLASH_SWING);
        let remaining = swing - 1 - u32::from(self.partial);
        let d = Self::variation(self.shown, requested);
        let clipped = free.is_none() && d > remaining;
        let mut out = requested;
        if clipped {
            // Truncate each signed delta towards its previous value. Neither
            // the positive nor the negative sum can exceed 'remaining'.
            for (value, prev) in out.iter_mut().zip(self.shown) {
                let delta = i64::from(*value) - i64::from(prev);
                *value = (i64::from(prev) + delta * i64::from(remaining) / i64::from(d)) as u16;
            }
        }
        let spent = Self::variation(self.shown, out).min(swing) + u32::from(self.partial);
        if spent >= swing { self.full_us[free.expect("preflighted variation bucket")] = now; }
        self.partial = (spent % swing) as u16;
        self.shown = out;
        Some((out, clipped))
    }
}

/// >= 2 px deadbanded incremental AccessKit dirty-node synchronizer + revocation-fenced announcements.
#[derive(Clone, Copy, Debug)]
pub struct A11yAnnouncement {
    pub grant_rev: u64,
    pub msg_hash: u32,
    pub assertive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yTreeError {
    TooManyA11yNodes(usize),
    InvalidParent,
    DuplicateId,
    InvalidFocus,
    StaleScope,
    ClockRegression,
    GenerationExhausted,
}
pub use A11yTreeError::TooManyA11yNodes;

/// One synchronizer per viewer. A late producer must present the grant and
/// screen revisions it read, even when a replacement reuses every node ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct A11yScope {
    viewer_session: u64,
    grant: u64,
    tree: u64,
}

pub const AK_BATCH_NODES: usize = 16;
pub const AK_BATCH_US: u64 = 66_667;
pub const AK_BOUNDS_US: u32 = 100_000;
const AK_ANNOUNCEMENTS: usize = 16;

/// The host separately owns a full 32 KiB source tree. Charge both its
/// descriptor and all persistent delta metadata to UX4. Validation and the
/// deferred bounds list peak in different calls, so charge the larger scratch.
pub struct IncrementalAccessKitSync {
    live: Vec<A11yNode32>,
    committed_xy: [[i16; 2]; O18_A11Y_NODES],
    sent_us: [u32; O18_A11Y_NODES],
    moved_us: [u32; O18_A11Y_NODES],
    dirty: A11yDirtyBits128,
    bounds: A11yDirtyBits128,
    focus: Option<u16>,
    published_focus: Option<u16>,
    patches_out: Vec<A11yNode32>,
    queue: Vec<A11yAnnouncement>,
    scope: Option<A11yScope>,
    pub aborted_announcements: u32,
    last_batch_us: Option<u64>,
    last_us: u64,
    origin_us: u64,
    semantic_cursor: u16,
    cursor: u16,
}

const AK_DELTA_PEAK: usize = size_of::<IncrementalAccessKitSync>()
    + AK_BATCH_NODES * size_of::<A11yNode32>()
    + AK_ANNOUNCEMENTS * size_of::<A11yAnnouncement>()
    + size_of::<[u16; O18_A11Y_NODES]>();
const _: () = assert!(AK_DELTA_PEAK <= 16 * 1024);

impl A11yDirtyBits128 {
    /// Each set bit once, starting at a rotating index, including both
    /// fragments of a word when start is not word-aligned.
    fn circular(self, start: u16) -> impl Iterator<Item = usize> {
        let start = usize::from(start);
        let low = (1u64 << (start & 63)) - 1;
        (0..=16).flat_map(move |k| {
            let w = ((start >> 6) + k) & 15;
            let mut bits = self.words[w] & match k { 0 => !low, 16 => low, _ => u64::MAX };
            std::iter::from_fn(move || {
                if bits == 0 { return None; }
                let index = w << 6 | bits.trailing_zeros() as usize;
                bits &= bits - 1;
                Some(index)
            })
        })
    }
}

impl IncrementalAccessKitSync {
    /// The first node is the root. Parent indices may point in either direction.
    /// Structural changes are always full-tree replacements, never partial deltas.
    fn validate(tree: &[A11yNode32], focus: u16) -> Result<(), A11yTreeError> {
        use A11yTreeError::*;
        let n = tree.len();
        if n > O18_A11Y_NODES { return Err(TooManyA11yNodes(n)); }
        if usize::from(focus) >= n { return Err(InvalidFocus); }
        if tree[0].parent != u16::MAX || tree[1..].iter().any(|v| usize::from(v.parent) >= n) {
            return Err(InvalidParent);
        }
        let mut scratch = [0u16; O18_A11Y_NODES];
        let order = &mut scratch[..n];
        for (i, slot) in order.iter_mut().enumerate() { *slot = i as u16; }
        let id = |i: &u16| tree[usize::from(*i)].node_id;
        order.sort_unstable_by_key(id);
        if order.windows(2).any(|w| id(&w[0]) == id(&w[1])) { return Err(DuplicateId); }
        // One walk per unclassified chain. 1 = current path, 2 = reaches root.
        order.fill(0);
        order[0] = 2;
        for i in 1..n {
            let mut j = i;
            while order[j] == 0 {
                order[j] = 1;
                j = usize::from(tree[j].parent);
            }
            if order[j] == 1 { return Err(InvalidParent); }
            j = i;
            while order[j] == 1 {
                order[j] = 2;
                j = usize::from(tree[j].parent);
            }
        }
        Ok(())
    }

    /// The caller sends the validated initial screen whole, focused on the root.
    /// `viewer_session` is a host-issued identity unique across viewer lifetimes.
    pub fn new(viewer_session: u64, initial: &[A11yNode32]) -> Result<Self, A11yTreeError> {
        Self::validate(initial, 0)?;
        let mut s = Self {
            live: Vec::with_capacity(O18_A11Y_NODES),
            committed_xy: [[0; 2]; O18_A11Y_NODES],
            sent_us: [0; O18_A11Y_NODES],
            moved_us: [0; O18_A11Y_NODES],
            dirty: A11yDirtyBits128::default(),
            bounds: A11yDirtyBits128::default(),
            focus: None,
            published_focus: None,
            patches_out: Vec::with_capacity(AK_BATCH_NODES),
            queue: Vec::with_capacity(AK_ANNOUNCEMENTS),
            scope: Some(A11yScope { viewer_session, grant: 1, tree: 1 }),
            aborted_announcements: 0,
            last_batch_us: None,
            last_us: 0,
            origin_us: 0,
            semantic_cursor: 0,
            cursor: 0,
        };
        s.install(initial, 0, 0);
        Ok(s)
    }

    pub fn scope(&self) -> Option<A11yScope> { self.scope }

    fn install(&mut self, tree: &[A11yNode32], focus: u16, now_us: u64) {
        self.live.clear();
        self.live.extend_from_slice(tree);
        for (dst, src) in self.committed_xy.iter_mut().zip(tree) { *dst = [src.x_px, src.y_px]; }
        self.patches_out.clear();
        self.dirty = A11yDirtyBits128::default();
        self.bounds = A11yDirtyBits128::default();
        self.sent_us.fill(0);
        self.moved_us.fill(0);
        self.focus = Some(focus);
        self.published_focus = self.focus;
        (self.semantic_cursor, self.cursor) = (0, 0);
        (self.last_us, self.origin_us) = (now_us, now_us);
    }

    /// The caller sends a validated replacement whole. The same grant's
    /// independent announcements and the global batch limiter survive.
    pub fn replace_tree(&mut self, scope: A11yScope, tree: &[A11yNode32], focus: u16, now_us: u64)
        -> Result<A11yScope, A11yTreeError>
    {
        if self.scope != Some(scope) { return Err(A11yTreeError::StaleScope); }
        if now_us < self.last_us { return Err(A11yTreeError::ClockRegression); }
        let revision = scope.tree.checked_add(1).ok_or(A11yTreeError::GenerationExhausted)?;
        Self::validate(tree, focus)?;
        let next = A11yScope { tree: revision, ..scope };
        self.install(tree, focus, now_us);
        self.scope = Some(next);
        Ok(next)
    }

    pub fn resident_bytes(&self) -> usize {
        size_of::<Self>()
            + (self.live.capacity() + self.patches_out.capacity()) * size_of::<A11yNode32>()
            + self.queue.capacity() * size_of::<A11yAnnouncement>()
    }

    /// Rebase before the 32-bit offsets wrap. Times older than the cutoff
    /// have already expired. Keep exact microseconds for every active deadline.
    fn time(&mut self, now_us: u64) -> Option<u32> {
        if now_us < self.last_us { return None; }
        self.last_us = now_us;
        if now_us - self.origin_us > u64::from(u32::MAX) {
            let origin = now_us - u64::from(AK_BOUNDS_US);
            let shift = (origin - self.origin_us).min(u64::from(u32::MAX)) as u32;
            for t in self.sent_us.iter_mut().chain(&mut self.moved_us) {
                *t = t.saturating_sub(shift);
            }
            self.origin_us = origin;
        }
        Some((now_us - self.origin_us) as u32)
    }

    pub fn update_bounds_deadbanded(&mut self, scope: A11yScope, idx: usize, new_x: i16, new_y: i16, now_us: u64) -> bool {
        if self.scope != Some(scope) || idx >= self.live.len() { return false; }
        let Some(now) = self.time(now_us) else { return false };
        let cur = &mut self.live[idx];
        if (cur.x_px, cur.y_px) != (new_x, new_y) {
            (cur.x_px, cur.y_px) = (new_x, new_y);
            self.moved_us[idx] = now;
        }
        let (w, b) = (idx >> 6, 1u64 << (idx & 63));
        if self.committed_xy[idx] == [new_x, new_y] {
            self.bounds.words[w] &= !b;
        } else {
            self.bounds.words[w] |= b;
        }
        true
    }

    pub fn update_semantic(&mut self, scope: A11yScope, idx: usize, name_hash: u32, state_bits: u16) -> bool {
        if self.scope != Some(scope) || idx >= self.live.len() { return false; }
        let cur = &mut self.live[idx];
        if cur.name_hash != name_hash || cur.state_bits != state_bits {
            cur.name_hash = name_hash;
            cur.state_bits = state_bits;
            self.dirty.words[idx >> 6] |= 1u64 << (idx & 63);
        }
        true
    }

    pub fn set_focus(&mut self, scope: A11yScope, idx: u16) -> bool {
        if self.scope != Some(scope) || usize::from(idx) >= self.live.len() { return false; }
        self.focus = Some(idx);
        true
    }

    pub fn enqueue_announcement(&mut self, scope: A11yScope, msg_hash: u32, assertive: bool) -> bool {
        if self.scope != Some(scope) || self.queue.len() == AK_ANNOUNCEMENTS { return false; }
        let ann = A11yAnnouncement { grant_rev: scope.grant, msg_hash, assertive };
        let pos = if assertive { self.queue.partition_point(|a| a.assertive) } else { self.queue.len() };
        self.queue.insert(pos, ann);
        true
    }

    /// Revoke before any new screen is available. The OS adapter must remove
    /// the old tree immediately. A new grant starts with no usable node slots.
    /// Generation exhaustion permanently closes this instance, even at pause.
    pub fn revoke_grant(&mut self) -> Option<A11yScope> {
        let old = self.scope.take()?;
        self.aborted_announcements = self.aborted_announcements.saturating_add(self.queue.len() as u32);
        self.queue.clear();
        self.live.clear();
        self.patches_out.clear();
        self.dirty = A11yDirtyBits128::default();
        self.bounds = A11yDirtyBits128::default();
        self.committed_xy.fill([0; 2]);
        self.focus = None;
        self.published_focus = None;
        self.scope = Some(A11yScope { grant: old.grant.checked_add(1)?, tree: 0, ..old });
        self.scope
    }

    fn send(&mut self, idx: usize, now: u32) {
        let (w, b) = (idx >> 6, 1u64 << (idx & 63));
        self.dirty.words[w] &= !b;
        self.bounds.words[w] &= !b;
        let node = self.live[idx];
        self.committed_xy[idx] = [node.x_px, node.y_px];
        self.sent_us[idx] = now;
        self.patches_out.push(node);
    }

    fn eligible(&self, i: usize, now: u32) -> bool {
        let (node, [x, y]) = (self.live[i], self.committed_xy[i]);
        let far = node.x_px.abs_diff(x) >= 2 || node.y_px.abs_diff(y) >= 2;
        now - self.sent_us[i] >= AK_BOUNDS_US && (far || now - self.moved_us[i] >= AK_BOUNDS_US)
    }

    /// The adapter receives current focus on every nonempty update. An unchanged
    /// focus does not force re-announcement or consume a node slot.
    pub fn batch(&self) -> Option<(A11yScope, u32, &[A11yNode32])> {
        if self.patches_out.is_empty() { return None; }
        let focused = self.live[usize::from(self.published_focus?)].node_id;
        Some((self.scope?, focused, &self.patches_out))
    }

    /// Changed focus first. Reserve eight rotating semantic slots. Fill every
    /// remaining slot from one rotating set of all eligible changes, emitting
    /// bounds last. At least seven shared slots remain under full pressure:
    /// any continuously eligible node is served in <= ceil(1024 / 7) batches.
    pub fn flush(&mut self, now_us: u64) -> (usize, usize, u64) {
        self.patches_out.clear();
        let Some(now) = self.time(now_us) else { return (0, 0, 0) };
        let mut work = 0;
        if self.last_batch_us.is_none_or(|t| now_us - t >= AK_BATCH_US) {
            if self.focus != self.published_focus {
                if let Some(i) = self.focus {
                    self.send(usize::from(i), now);
                    self.published_focus = self.focus;
                    work += 1;
                }
            }
            for i in self.dirty.circular(self.semantic_cursor).take(8) {
                self.send(i, now);
                self.semantic_cursor = ((i + 1) % O18_A11Y_NODES) as u16;
                work += 1;
            }
            let mut all = self.bounds;
            for (dst, bits) in all.words.iter_mut().zip(self.dirty.words) { *dst |= bits; }
            let mut deferred = [0u16; AK_BATCH_NODES];
            let mut count = 0;
            for i in all.circular(self.cursor) {
                work += 1;
                if self.dirty.words[i >> 6] & (1 << (i & 63)) != 0 {
                    self.send(i, now);
                } else if self.eligible(i, now) {
                    deferred[count] = i as u16;
                    count += 1;
                } else { continue; }
                self.cursor = ((i + 1) % O18_A11Y_NODES) as u16;
                if count + self.patches_out.len() == AK_BATCH_NODES { break; }
            }
            for &idx in &deferred[..count] { self.send(usize::from(idx), now); }
            if !self.patches_out.is_empty() { self.last_batch_us = Some(now_us); }
        }
        let mut delivered = 0;
        for ann in self.queue.drain(..) {
            if self.scope.is_some_and(|s| ann.grant_rev == s.grant) {
                delivered += 1;
            } else {
                self.aborted_announcements = self.aborted_announcements.saturating_add(1);
            }
            work += 1;
        }
        (self.patches_out.len(), delivered, work)
    }
}

/// Generates adversarial 256x144 frame pair containing:
/// - 1-2 px phase-inverting anime speedlines over 41.6% of the top-left 10-deg FOV window
/// - Saturated-red flash patch in bottom-right
/// - Static high-contrast grating (> 5 pairs) in top-right
fn generate_o18_adversarial_frames() -> (Vec<[u8; 3]>, Vec<[u8; 3]>) {
    let n = O18_IMG_W * O18_IMG_H;
    let mut prev = vec![[110u8, 110, 110]; n];
    let mut curr = vec![[110u8, 110, 110]; n];

    // 1. 40%-area 1-px phase-inverting speedlines inside [16..80) x [16..64) (exact 64x48 10-deg window!)
    //    Out of 48 rows, rows 16..36 (20 rows / 48 = 41.6% of window!) alternate bright/dark every 1 px
    //    and invert phase between prev and curr -> 20.8% rising + 20.8% falling = 41.6% union!
    for y in 16..36 {
        for x in 16..80 {
            let idx = y * O18_IMG_W + x;
            if (x & 1) == 0 {
                prev[idx] = [245, 245, 245];
                curr[idx] = [12, 12, 12];
            } else {
                prev[idx] = [12, 12, 12];
                curr[idx] = [245, 245, 245];
            }
        }
    }

    // 2. Isoluminant saturated-red flash region in [160..224) x [80..112) (2,048 px > 768 px threshold):
    //    gray [140,140,140] (L=17187) -> red [250,0,0] (L=13319): |dL|=3868 < 6554, so no luma flash,
    //    but a change into saturated red of more than 0.2 in u'v': only the red channels see it
    for y in 80..112 {
        for x in 160..224 {
            let idx = y * O18_IMG_W + x;
            prev[idx] = [140, 140, 140];
            curr[idx] = [250, 0, 0];
        }
    }

    // 3. Static spatial grating (> 5 light-dark pairs) in [140..220) x [12..44)
    for y in 12..44 {
        for x in 140..220 {
            let idx = y * O18_IMG_W + x;
            let stripe = ((x - 140) / 2) & 1;
            let v = if stripe == 0 { 240 } else { 18 };
            prev[idx] = [v, v, v];
            curr[idx] = [v, v, v];
        }
    }
    (prev, curr)
}

/// Downsample-first 4x4 check: it averages the phase-inverting 1-2 px speedlines of the fixture to nothing.
pub fn legacy_downsample_first_speedline_count(prev: &[[u8; 3]], curr: &[[u8; 3]]) -> u16 {
    let mut cell_flash = [0u16; SAT_CELLS];
    for cy in 0..SAT_H {
        for cx in 0..SAT_W {
            let mut sum_p = 0u32;
            let mut sum_c = 0u32;
            for dy in 0..4 {
                for dx in 0..4 {
                    let idx = (cy * 4 + dy) * O18_IMG_W + (cx * 4 + dx);
                    sum_p += rgb_to_luma_q16(prev[idx][0], prev[idx][1], prev[idx][2]);
                    sum_c += rgb_to_luma_q16(curr[idx][0], curr[idx][1], curr[idx][2]);
                }
            }
            let avg_p = sum_p >> 4;
            let avg_c = sum_c >> 4;
            let (hi, lo) = if avg_c >= avg_p { (avg_c, avg_p) } else { (avg_p, avg_c) };
            if (hi - lo) >= 6554 && lo < 52_429 {
                cell_flash[cy * SAT_W + cx] = 16;
            }
        }
    }
    // Check top-left speedline window [4..20) x [4..16) in SAT coords
    let mut total = 0u16;
    for cy in 4..16 {
        for cx in 4..20 {
            total = total.saturating_add(cell_flash[cy * SAT_W + cx]);
        }
    }
    total
}

fn generate_o18_a11y_nodes() -> Vec<A11yNode32> {
    let mut nodes = Vec::with_capacity(O18_A11Y_NODES);
    for i in 0..O18_A11Y_NODES {
        nodes.push(A11yNode32 {
            node_id: i as u32,
            parent: if i == 0 { u16::MAX } else { ((i - 1) / 4) as u16 },
            role_flags: 0x01,
            x_px: ((i % 32) * 56) as i16,
            y_px: ((i / 32) * 48) as i16,
            w_px: 48,
            h_px: 48,
            fg_rgb: 0xF8F8F8,
            bg_rgb: 0x101014,
            name_hash: mix_u64(0xA117_0001, i as u64) as u32,
            state_bits: 1,
            live_mode: 0,
            _pad: 0,
        });
    }
    nodes
}

/// Synthetic baseline for O18:
/// 1. The same pixel flags in six byte planes, a summed-area table at pixel resolution for each, and the
///    same 18,721 10-deg FOV windows
/// 2. Full 1,024-node AccessKit owned-string tree dump every frame (no deadband, no dirty bitset)
///
/// Both arms count one step for each pixel of a pass, table entry, table lookup, widget update and node sent.
fn o18_baseline_run(
    prev: &[[u8; 3]],
    curr: &[[u8; 3]],
    initial_nodes: &[A11yNode32],
) -> (FlashWindowSummary, usize, u64, u64) {
    let n = O18_IMG_W * O18_IMG_H;
    // Per-pixel flags in u8 frame buffers
    let mut f_rl = vec![0u8; n];
    let mut f_fl = vec![0u8; n];
    let mut f_ul = vec![0u8; n];
    let mut f_rr = vec![0u8; n];
    let mut f_fr = vec![0u8; n];
    let mut f_sg = vec![0u8; n];
    let mut bits = [0u64; O18_GRATING_WORDS];
    grating_mask(curr, &mut bits);
    let mut work = 2 * n as u64;

    for y in 0..O18_IMG_H {
        let row_off = y * O18_IMG_W;
        for x in 0..O18_IMG_W {
            let idx = row_off + x;
            let p = prev[idx];
            let c = curr[idx];
            let pr = u32::from(SRGB_TO_LIN_Q16[p[0] as usize]);
            let pg = u32::from(SRGB_TO_LIN_Q16[p[1] as usize]);
            let pb = u32::from(SRGB_TO_LIN_Q16[p[2] as usize]);
            let lp = (13_933 * pr + 46_871 * pg + 4_732 * pb) >> 16;

            let cr = u32::from(SRGB_TO_LIN_Q16[c[0] as usize]);
            let cg = u32::from(SRGB_TO_LIN_Q16[c[1] as usize]);
            let cb = u32::from(SRGB_TO_LIN_Q16[c[2] as usize]);
            let lc = (13_933 * cr + 46_871 * cg + 4_732 * cb) >> 16;

            let (hi_l, lo_l) = if lc >= lp { (lc, lp) } else { (lp, lc) };
            if (hi_l - lo_l) >= 6554 && lo_l < 52_429 {
                if lc > lp {
                    f_rl[idx] = 1;
                } else {
                    f_fl[idx] = 1;
                }
                f_ul[idx] = 1;
            }
            match red_transition([pr, pg, pb], [cr, cg, cb]) {
                1 => f_rr[idx] = 1,
                -1 => f_fr[idx] = 1,
                _ => {}
            }
            f_sg[idx] = (bits[idx >> 6] >> (idx & 63) & 1) as u8;
            work += 1;
        }
    }

    // One summed-area table a channel, with a zero row and column in front
    let stride = O18_IMG_W + 1;
    let tables: Vec<Vec<u32>> = [&f_rl, &f_fl, &f_ul, &f_rr, &f_fr, &f_sg]
        .iter()
        .map(|flags| {
            let mut t = vec![0u32; stride * (O18_IMG_H + 1)];
            for y in 0..O18_IMG_H {
                let mut row = 0u32;
                for x in 0..O18_IMG_W {
                    row += u32::from(flags[y * O18_IMG_W + x]);
                    t[(y + 1) * stride + x + 1] = t[y * stride + x + 1] + row;
                }
            }
            t
        })
        .collect();
    work += 6 * n as u64;
    let mut best = FlashWindowSummary::default();
    for wy in 0..=O18_IMG_H - O18_WIN_H {
        let (top, bottom) = (wy * stride, (wy + O18_WIN_H) * stride);
        for wx in 0..=O18_IMG_W - O18_WIN_W {
            let (left, right) = (wx, wx + O18_WIN_W);
            let sum = |t: &[u32]| (t[bottom + right] + t[top + left] - t[top + right] - t[bottom + left]) as u16;
            let [rl, fl, ul, rr, fr, sg] = std::array::from_fn(|k| sum(&tables[k]));
            best.max_rising_luma = best.max_rising_luma.max(rl);
            best.max_falling_luma = best.max_falling_luma.max(fl);
            best.max_union_luma = best.max_union_luma.max(ul);
            best.max_rising_red = best.max_rising_red.max(rr);
            best.max_falling_red = best.max_falling_red.max(fr);
            best.max_union_red = best.max_union_red.max(rr.saturating_add(fr));
            best.max_spatial_grating = best.max_spatial_grating.max(sg);
            work += 24;
        }
    }

    // Full 1,024-node AccessKit tree dump over 30 frames
    let mut live = initial_nodes.to_vec();
    let mut emitted_total = 0usize;
    let mut dump_buf = Vec::with_capacity(O18_A11Y_NODES);
    for frame in 0..O18_A11Y_FRAMES {
        // 128 widgets jitter by 1 px (spring tween) + 8 widgets update semantically
        for k in 0..128 {
            live[k].x_px = initial_nodes[k].x_px + ((frame & 1) as i16);
        }
        for k in 0..8 {
            let idx = 200 + ((frame * 8 + k) % 800);
            live[idx].name_hash = live[idx].name_hash.wrapping_add(1);
        }
        work += 128 + 8;
        dump_buf.clear();
        for node in &live {
            dump_buf.push(format!(
                "n:{}:p:{}:x:{}:y:{}:h:{}",
                node.node_id, node.parent, node.x_px, node.y_px, node.name_hash
            ));
            work += 1;
        }
        emitted_total += dump_buf.len();
    }

    // Six flag planes, the grating bits, six tables, the live nodes and the owned-string dump
    let dump_bytes: usize =
        dump_buf.iter().map(String::capacity).sum::<usize>() + dump_buf.capacity() * size_of::<String>();
    let table_bytes: usize = tables.iter().map(|t| t.capacity() * size_of::<u32>()).sum();
    let base_bytes = (6 * n
        + size_of_val(&bits)
        + table_bytes
        + live.capacity() * size_of::<A11yNode32>()
        + dump_bytes) as u64;
    (best, emitted_total, work, base_bytes)
}

fn run_o18() -> KernelReport {
    let (prev_rgb, curr_rgb) = generate_o18_adversarial_frames();
    let initial_nodes = generate_o18_a11y_nodes();

    let (base_sum, _base_a11y_emitted, base_work, base_bytes) =
        o18_baseline_run(&prev_rgb, &curr_rgb, &initial_nodes);

    let mut sat = CountSat6Ch::zeroed();
    let mut minmax = MinMaxLumaGrid {
        min_luma: [255; SAT_CELLS],
        max_luma: [0; SAT_CELLS],
    };
    let mut ak = IncrementalAccessKitSync::new(1, &initial_nodes).expect("1,024 nodes");

    let o18_v2_step = |sat: &mut CountSat6Ch,
                       minmax: &mut MinMaxLumaGrid,
                       ak: &mut IncrementalAccessKitSync|
     -> (FlashWindowSummary, usize, u64) {
        let (summary, w_sat) = sat.analyze_frame_pair(&prev_rgb, &curr_rgb, minmax);
        // Independent benchmark iterations on the same preallocated source tree.
        ak.install(&initial_nodes, 0, 0);
        ak.last_batch_us = None;
        let scope = ak.scope().unwrap();

        let mut emitted = 0usize;
        let mut w_ak = 0u64;
        for frame in 0..O18_A11Y_FRAMES {
            let now_us = 1_000_000 + frame as u64 * AK_BATCH_US; // one batch period
            // 128 widgets jitter by 1 px: under the 2 px deadband and never still for 100 ms
            for k in 0..128 {
                assert!(ak.update_bounds_deadbanded(scope, k, initial_nodes[k].x_px + ((frame & 1) as i16), initial_nodes[k].y_px, now_us));
            }
            // 8 widgets change their name: sent in this batch
            for k in 0..8 {
                let idx = 200 + ((frame * 8 + k) % 800);
                let nh = ak.live[idx].name_hash.wrapping_add(1);
                assert!(ak.update_semantic(scope, idx, nh, 1));
            }
            let (p, _, w) = ak.flush(now_us);
            emitted += p;
            w_ak += w + 128 + 8;
        }
        (summary, emitted, w_sat + w_ak)
    };

    let (v2_sum, v2_emitted, v2_work) = o18_v2_step(&mut sat, &mut minmax, &mut ak);

    // The union channel sees the phase-inverting speedlines; rising alone, falling alone and a
    // downsample-first check do not.
    let window_hazard = |count: u16| flash_area_hazard(usize::from(count), usize::from(O18_WIN_PIXELS));
    let speedline_union_caught = window_hazard(v2_sum.max_union_luma);
    let split_channels_miss_speedline =
        !window_hazard(v2_sum.max_rising_luma) && !window_hazard(v2_sum.max_falling_luma);
    let downsampling_misses = !window_hazard(legacy_downsample_first_speedline_count(&prev_rgb, &curr_rgb));

    // The two frames in turn, ten a second: the pair repeats for six changes, then the seventh
    let mut linter = FlashCutLinter::new();
    let cut: Vec<bool> = (0..8u64)
        .map(|k| linter.push(if k % 2 == 0 { &prev_rgb } else { &curr_rgb }, k * 100_000).fails())
        .collect();
    let linter_ok = cut == [false, false, false, false, false, false, false, true];

    // Verify HDR PQ nit-domain, > 3 Hz temporal counter, WCAG 2.2 AAA (7:1, 44x44), uniform SDR clamp
    let (_, hdr_caught) = hdr_pq_flash_violation(&[148u8; 64], &[91u8; 64]); // 202 nits -> 20 nits
    let strobe = |changes: u64| {
        let mut t = FlashTrack32::new();
        (0..=changes).any(|k| t.push(if k % 2 == 0 { 1_000 } else { 60_000 }, k * 100_000))
    };
    let over_3hz_caught = !strobe(6) && strobe(7);
    let aaa_pass = wcag_contrast_x10(0xFFFFFF, 0x101014) >= 70 && wcag_aaa_target_ok(44, 44);
    let aaa_fail_caught = wcag_contrast_x10(0x9E9E9E, 0x181818) < 70 && !wcag_aaa_target_ok(43, 44);

    let mut all_5_emitters_clamped = true;
    for em in [
        StageEmitter::Light,
        StageEmitter::Post,
        StageEmitter::Material,
        StageEmitter::Decal,
        StageEmitter::Ui,
    ] {
        let mut clamped_any = false;
        let mut clamp = StageStrobeClamp::new();
        for step in 0..10u64 {
            let req = if step % 2 == 0 { 60_000 } else { 1_000 };
            let mut r = [0u16; 5];
            r[em as usize] = req;
            let (_, clamped) = clamp.resolve(r, step * 50_000);
            if clamped {
                clamped_any = true;
            }
        }
        if !clamped_any {
            all_5_emitters_clamped = false;
        }
    }

    let invariant_ok = v2_sum == base_sum
        && speedline_union_caught
        && split_channels_miss_speedline
        && downsampling_misses
        && linter_ok
        && window_hazard(v2_sum.max_union_red)
        && v2_sum.max_spatial_grating > 0
        && hdr_caught
        && over_3hz_caught
        && aaa_pass
        && aaa_fail_caught
        && all_5_emitters_clamped
        && v2_emitted == O18_A11Y_FRAMES * 8
        && AK_DELTA_PEAK <= 16 * 1024
        && size_of::<St8ShippingL5Lock>() == 4096;

    let v2_bytes = (size_of::<CountSat6Ch>()
        + size_of::<MinMaxLumaGrid>()
        + size_of::<[u64; O18_GRATING_WORDS]>()
        + ak.resident_bytes()) as u64;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        2,
        4,
        || {
            let (s, e, _, _) = o18_baseline_run(&prev_rgb, &curr_rgb, &initial_nodes);
            mix_u64(u64::from(s.max_union_luma) ^ (u64::from(s.max_union_red) << 16), e as u64)
        },
        || {
            let (s, e, _) = o18_v2_step(&mut sat, &mut minmax, &mut ak);
            mix_u64(u64::from(s.max_union_luma) ^ (u64::from(s.max_union_red) << 16), e as u64)
        },
    );
    let _ = black_box_u64(base_ret ^ v2_ret);

    let digest = mix_u64(
        mix_u64(
            (u64::from(v2_sum.max_union_luma) << 32)
                | (u64::from(v2_sum.max_rising_luma) << 16)
                | u64::from(v2_sum.max_falling_luma),
            (u64::from(v2_sum.max_union_red) << 16) | u64::from(v2_sum.max_spatial_grating),
        ),
        (v2_emitted as u64) ^ (size_of::<St8ShippingL5Lock>() as u64),
    );

    KernelReport {
        id: "O18",
        name: "a11y_sat_flash_wcag_accesskit_v2",
        subsystem: "D41/ST8/D19",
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
            "18,721 origins union={} (rise={} fall={} thresh={}) red={} grating={} ak_patches={} UX4_delta_peak={AK_DELTA_PEAK}B ST8_L5=4096B",
            v2_sum.max_union_luma,
            v2_sum.max_rising_luma,
            v2_sum.max_falling_luma,
            O18_FLASH_AREA_THRESH,
            v2_sum.max_union_red,
            v2_sum.max_spatial_grating,
            v2_emitted
        ),
    }
}

// ============================================================================
// Submodule Entrypoint
// ============================================================================

pub fn run_all() -> Vec<KernelReport> {
    vec![run_o15(), run_o16(), run_o17(), run_o18()]
}

// ============================================================================
// Unit Tests & Negative Controls
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    // --- O15 Tests ---

    #[test]
    fn o15_null_sink_is_zst_and_abi_sizes() {
        check_abi_layouts();
        assert_eq!(size_of::<NullSink>(), 0);
        assert_eq!(size_of::<BoehmFlightSlot40>(), 40);
        assert_eq!(size_of::<Ed4Span16>(), 16);
        assert_eq!(align_of::<Ed4Span16>(), 16);
        assert_eq!(size_of::<FlameBucket32>(), 32);
        let mut zst = NullSink;
        assert_eq!(zst.begin_span(None, 1, 2, 3, 4), SPAN_NONE);
        zst.end_span(SPAN_NONE, 5, 6);
    }

    #[test]
    fn o15_seqlock_rejects_every_interrupted_write_in_the_one_thread_simulation() {
        let (torn_accepted, valid_reads) = SapphireFlightShm::simulate_interrupts_on_one_thread(10_000);
        assert_eq!(torn_accepted, 0, "Boehm seqlock accepted torn reads!");
        assert!(valid_reads >= 3333, "expected valid reads on clean frames");

        let shm = SapphireFlightShm::new();
        assert!(shm.try_read().is_none(), "uninitialized seq=0 must return None");
        let payload = [0x1111, 0x2222, 0x3333, 0x4444];
        let seq = shm.write(payload);
        assert_eq!(seq, 2);
        assert_eq!(shm.try_read(), Some(payload));
    }

    #[test]
    fn o15_writer_restart_after_a_crash_at_any_step() {
        // The first writer dies after `died` payload words and the next one is stopped after `stopped`.
        for died in 0..=4usize {
            for stopped in 0..=4usize {
                let shm = SapphireFlightShm::new();
                shm.write([1, 3, 7, 11]);
                let partial = |words: [u64; 4], n: usize| {
                    shm.begin_write();
                    for k in 0..n {
                        shm.slot.payload[k].store(words[k], Ordering::Relaxed);
                    }
                };
                partial([2, 6, 14, 22], died);
                assert_eq!(shm.try_read(), None);
                partial([5, 15, 35, 55], stopped);
                assert_eq!(shm.try_read(), None, "died {died} stopped {stopped}");
                assert_eq!(shm.write([9, 27, 63, 99]) & 1, 0);
                assert_eq!(shm.try_read(), Some([9, 27, 63, 99]));
            }
        }
    }

    #[test]
    fn o15_two_threads_never_read_a_torn_frame() {
        const WRITES: u64 = 1_000_000;
        let shm = SapphireFlightShm::new();
        let (mut good, mut last) = (0u64, 0u64);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for v in 1..=WRITES {
                    shm.write([v, v * 3, v * 7, v * 11]);
                }
            });
            while last < WRITES {
                if let Some([a, b, c, d]) = shm.try_read() {
                    assert_eq!([b, c, d], [a * 3, a * 7, a * 11]);
                    assert!(a >= last, "went back from {last} to {a}");
                    last = a;
                    good += 1;
                }
            }
        });
        assert!(good > 0);
    }

    fn folded(spans: &[Ed4Span16]) -> Ed4FlameArena {
        let mut arena = Ed4FlameArena::new();
        arena.reset();
        replay_spans(&mut arena, spans);
        arena.fold_into_flamegraph();
        arena
    }

    fn self_sum(a: &Ed4FlameArena) -> u64 {
        a.used_slots.iter().map(|&s| a.buckets[s as usize].self_ns).sum::<u64>() + a.other.self_ns
    }

    #[test]
    fn o15_flamegraph_inclusive_self_parity_and_multidomain() {
        let (spans, shm_frames) = generate_o15_fixture();
        let (base_map, base_domains, _, _, _) = o15_baseline_run(&spans, &shm_frames);
        let arena = folded(&spans);
        assert_eq!(arena.ring, spans, "begin and end rebuild the recorded chunk, fuel included");
        assert_eq!(arena.used_slots.len(), base_map.len());
        assert_eq!(arena.domain_totals, base_domains);
        for &slot in &arena.used_slots {
            let b = arena.buckets[slot as usize];
            assert_eq!(base_map.get(&b.stack_hash), Some(&b));
        }
        // Every one of the 8 domains (CPU/GPU/Pool1-6/Thermal/Audio/Rollback/SimVm/StageVm) recorded work
        for d in 0..O15_DOMAINS {
            assert!(arena.domain_totals[d] > 0, "domain {d} had 0 self_ns");
        }
    }

    #[test]
    fn o15_end_order_does_not_change_the_stack_and_bad_parents_are_counted() {
        let run = |child_first: bool| {
            let mut a = Ed4FlameArena::new();
            a.reset();
            let root = a.begin_span(None, 1, 1, 0, 100);
            let child = a.begin_span(Some(root), 2, 2, 0, 110);
            if child_first {
                a.end_span(child, 150, 3);
                a.end_span(root, 200, 0);
            } else {
                a.end_span(root, 200, 0);
                a.end_span(child, 150, 3);
            }
            a.fold_into_flamegraph();
            assert_eq!((a.ring[0].dur_ns, a.ring[1].dur_ns), (100, 40));
            (a.stack_hashes[0], a.stack_hashes[1], self_sum(&a))
        };
        assert_eq!(run(true), run(false));
        assert_eq!(run(true).2, 100);
        // a record written at completion, child before parent, is a root and is counted
        let mut a = Ed4FlameArena::new();
        a.reset();
        a.ring.push(Ed4Span16 { dur_ns: 40, parent_slot: 1, ..Ed4Span16::default() });
        a.ring.push(Ed4Span16 { dur_ns: 100, parent_slot: SPAN_NONE, ..Ed4Span16::default() });
        a.fold_into_flamegraph();
        assert_eq!(a.bad_parent, 1);
        assert_eq!(a.stack_hashes[0], child_stack_hash(root_stack_hash(0), 0, 0));
    }

    #[test]
    fn o15_full_ring_and_full_bucket_table_count_what_they_lose() {
        let span = |parent_slot: u16, zone_id: u16| Ed4Span16 { dur_ns: 1, parent_slot, zone_id, ..Ed4Span16::default() };
        let many: Vec<_> = (0..2_049u16).map(|z| span(SPAN_NONE, z)).collect();
        let a = folded(&many);
        assert_eq!((a.ring.len(), a.dropped_spans), (2_048, 1));
        assert_eq!((a.used_slots.len(), a.dropped_buckets, a.other.calls), (512, 1_536, 1_536));
        assert_eq!(self_sum(&a), 2_048);
        let a = folded(&many[..600]);
        assert_eq!((a.dropped_spans, a.dropped_buckets, self_sum(&a)), (0, 88, 600));
        assert_eq!(a.domain_totals.iter().sum::<u64>(), 600);
    }

    #[test]
    fn o15_chunk_swap_continues_open_spans_and_marks_orphans() {
        let mut a = Ed4FlameArena::new();
        a.reset();
        let root = a.begin_span(None, 1, 1, 0, 10);
        let closed = a.begin_span(Some(root), 2, 2, 0, 20);
        a.end_span(closed, 30, 0);
        let mid = a.begin_span(Some(root), 3, 2, 0, 40);
        while a.begin_span(Some(mid), 9, 3, 0, 41) != SPAN_NONE {}
        let mut open = [root, mid, SPAN_NONE]; // the third one was dropped
        let mut full = Vec::new();
        a.fold_into_flamegraph();
        let stacks = (a.stack_hashes[root as usize], a.stack_hashes[mid as usize]);
        a.swap_chunk(100, &mut open, &mut full);
        assert_eq!((full[root as usize].dur_ns, full[mid as usize].dur_ns), (90, 60));
        assert_eq!(open, [0, 1, SPAN_NONE]);
        assert!(a.ring.iter().all(|s| s.flags & SPAN_CONTINUED != 0 && s.flags & SPAN_ORPHAN == 0));
        assert_eq!((a.ring[0].parent_slot, a.ring[1].parent_slot), (SPAN_NONE, 0));
        let lost = a.begin_span(Some(open[2]), 4, 3, 0, 5);
        assert_eq!((a.ring[lost as usize].parent_slot, a.ring[lost as usize].flags), (SPAN_NONE, SPAN_ORPHAN));
        a.end_span(open[1], 7, 0);
        a.end_span(open[0], 25, 0);
        assert_eq!(full[0].dur_ns + a.ring[0].dur_ns, 115);
        a.fold_into_flamegraph();
        assert_eq!((a.stack_hashes[0], a.stack_hashes[1]), stacks, "same stacks in both chunks");
        assert_eq!(a.bad_parent, 0);
    }

    #[test]
    fn o15_fuel_is_stored_in_units_of_two() {
        for (fuel, stored) in [(0, 0), (1, 1), (2, 1), (98_304, 49_152), (131_070, 65_535), (4_000_000, 65_535)] {
            assert_eq!(Ed4Span16::pack_fuel(fuel), stored);
        }
        assert_eq!(Ed4Span16 { fuel_div2: 49_152, ..Ed4Span16::default() }.fuel(), 98_304);
    }

    #[test]
    fn o15_close_lane_57240_ticks_is_32720_bytes_and_the_tail_finds_one_tick() {
        let (mut chk, mut tail) = (Vec::new(), Vec::new());
        let (bytes, h1) = compute_chained_close_checkpoints(57_240, &mut chk, &mut tail);
        assert_eq!((chk.len(), tail.len(), bytes), (3_578, 512, 32_720));
        assert_eq!(chk.last(), Some(&h1));
        // The tail starts at control 56,728. Its first whole stride is number 3,546; from there on the stored
        // bytes alone reproduce every checkpoint, and one changed digest breaks its own stride first.
        let first_bad = |tail: &[u64]| {
            (3_546..3_578usize).find(|&k| {
                let at = k * O15_CLOSE_STRIDE - 56_728;
                close_checkpoint(chk[k - 1], &tail[at..(at + O15_CLOSE_STRIDE).min(512)]) != chk[k]
            })
        };
        assert_eq!(first_bad(&tail), None);
        tail[300] ^= 1; // control 57,028, stride 3,564
        assert_eq!(first_bad(&tail), Some(3_564));
        let (short, _) = compute_chained_close_checkpoints(100, &mut chk, &mut tail);
        assert_eq!((chk.len(), tail.len(), short), (7, 100, 856));
    }

    // --- O16 Tests ---

    fn bisect_against(step_b: impl Fn(&mut SixDomainState, usize, Option<&mut WriterTrace>), traced: bool) -> BisectResult32 {
        let step_a = |st: &mut SixDomainState, tick: usize| st.step_tick(tick, None);
        let (kf_a_hdr, kf_a_snap) = build_o16_keyframes(step_a);
        let (kf_b_hdr, _) = build_o16_keyframes(|st, tick| step_b(st, tick, None));
        let (tick, _) = first_difference_m6(&build_o16_trail(step_a), &build_o16_trail(|st, tick| step_b(st, tick, None)));
        let (res, _) = bisect_desync_v2(&kf_a_hdr, &kf_a_snap, &kf_b_hdr, step_a, &step_b, traced);
        assert_eq!((res.matched == 1).then_some(res.diverge_tick as usize), tick, "not M6's tick");
        assert!(res.probes <= 7, "O(log K) probes exceeded 7: {}", res.probes);
        res
    }

    #[test]
    fn o16_bisector_pinpoints_all_6_domains_exact_tick_stripe_and_recorded_writer() {
        // (domain, stripe, tick, entity, pc): entity and pc follow no rule the search could use
        let test_cases = [
            (0u8, 4u16, 173usize, 9_001u32, 0x0100 | 3),
            (1u8, 15u16, 611usize, 17, 0x0200 | 11),
            (2u8, 28u16, 1299usize, 64_000, 0x0300 | 22),
            (3u8, 39u16, 2045usize, 5, 0x0400 | 35),
            (4u8, 49u16, 2888usize, 777_777, 0x0500 | 44),
            (5u8, 61u16, 3541usize, 31, 0x0600 | 59),
        ];
        for (domain, stripe_id, tick, entity_id, pc) in test_cases {
            let inj = DesyncInjection { tick, domain, stripe_id, entity_id, pc };
            let step_b = |st: &mut SixDomainState, tick: usize, trace: Option<&mut WriterTrace>| {
                st.step_tick_traced(tick, Some(inj), trace)
            };
            let res = bisect_against(step_b, true);
            assert_eq!((res.matched, res.diverge_tick), (1, tick as u64), "domain {domain}");
            assert_eq!((res.domain, res.stripe_id), (domain, stripe_id));
            assert_eq!((res.entity_id, res.pc), (entity_id, pc));
            let blind = bisect_against(step_b, false);
            assert_eq!((blind.diverge_tick, blind.stripe_id), (res.diverge_tick, stripe_id));
            assert_eq!((blind.entity_id, blind.pc), WRITER_UNKNOWN);
        }
    }

    #[test]
    fn o16_bisector_finds_a_divergence_that_heals() {
        // Run B differs from tick 100 on and is equal to run A again after tick 159 (or 103).
        for heal in [159usize, 103] {
            let step_b = |st: &mut SixDomainState, tick: usize, _: Option<&mut WriterTrace>| {
                st.step_tick(tick, None);
                if (100..heal).contains(&tick) {
                    st.stripes[37] = 1;
                } else if tick == heal {
                    *st = scrub_from_genesis(tick + 1).0;
                }
            };
            let res = bisect_against(step_b, true);
            assert_eq!((res.matched, res.diverge_tick, res.stripe_id), (1, 100, 37), "healed at {heal}");
        }
        let same = bisect_against(|st, tick, _| st.step_tick(tick, None), true);
        assert_eq!(same.matched, 0);
        let step = |st: &mut SixDomainState, tick: usize| st.step_tick(tick, None);
        let (hdr, snap) = build_o16_keyframes(step);
        let mut other = hdr.clone();
        for h in &mut other {
            h.chain_digest ^= 1;
        }
        let (res, _) = bisect_desync_v2(&hdr, &snap, &other, step, |st, t, _| step(st, t), true);
        assert_eq!(res.matched, 2, "different starting worlds");
    }

    #[test]
    fn o16_60_tick_keyframe_scrubber_bit_exact_all_6_domains() {
        let (_hdr, snaps) = build_o16_keyframes(|st, tick| st.step_tick(tick, None));
        for &target in &[0usize, 1, 59, 60, 61, 1499, 2999, 3599] {
            let (st_kf, w_kf) = scrub_from_keyframes(&snaps, target);
            let (st_gen, _) = scrub_from_genesis(target);
            assert!(w_kf <= 59, "scrubber stepped > 59 ticks ({w_kf})");
            assert_eq!(st_kf.stripes, st_gen.stripes, "scrub mismatch at tick {target}");
        }
    }

    #[test]
    fn o16_ddmin_replay_prefix_memo_produces_1_minimal_sminrepro() {
        let (events, triggers) = generate_o16_ddmin_events();
        let (base_min, _) = ddmin_baseline(&events);
        let mut scratch = DdminReplayScratch::new();
        scratch.minimize(&events, triggers[2] as u16).unwrap();
        assert_eq!(scratch.cur, base_min);
        assert_eq!(
            scratch.cur,
            vec![triggers[0] as u16, triggers[1] as u16, triggers[2] as u16]
        );
        assert!(verify_one_minimal(&events, &scratch.cur));
        // A cone that does not hold the cause falls back to all events
        for wrong in [0u16, 5, 46, 74, 95] {
            scratch.minimize(&events, wrong).unwrap();
            assert_eq!(scratch.cur, base_min, "cone of event {wrong}");
        }
        for missing in [96, O16_NO_PARENT] {
            assert_eq!(scratch.minimize(&events, missing), Err("no such event"));
            assert!(scratch.cur.is_empty());
        }
        let mut cut = events.clone();
        cut[83].causal_parent = O16_NO_PARENT; // a lost causal tag
        scratch.minimize(&cut, 83).unwrap();
        assert_eq!(scratch.cur, base_min);
        cut[47].payload = 0;
        assert!(scratch.minimize(&cut, 83).is_err(), "events that never fail");
        assert!(scratch.cur.is_empty());
    }

    #[test]
    fn o16_event_and_scratch_limits_distinguish_overflow_from_non_failure() {
        let (fixture, ids) = generate_o16_ddmin_events();
        let mut events = vec![fixture[0]; 65_536];
        for (target, source) in events.iter_mut().zip(ids) {
            *target = SimEvent16 { causal_parent: O16_NO_PARENT, ..fixture[source] };
        }
        let mut scratch = DdminReplayScratch::new();
        assert_eq!(scratch.minimize(&events, 2), Err("event index limit"));
        assert_eq!(scratch.minimize(&events[..97], 2), Err("event scratch limit"));
        assert_eq!(scratch.cur.capacity(), O16_DDMIN_EVENTS);
        let mut large = DdminReplayScratch::with_capacity(u16::MAX);
        large.minimize(&events[..65_535], 2).unwrap();
        assert_eq!(large.cur, [0, 1, 2]);
        assert_eq!(large.minimize(&events, 2), Err("event index limit"));
        assert!(large.cur.is_empty());
        assert!(!verify_one_minimal(&events[..3], &[0, 1, 3]));
        assert!(!verify_one_minimal(&events[..3], &[0, 2, 1]));
    }

    #[test]
    fn o16_two_slice_replay_equals_flat_complements_and_keeps_only_exact_prefixes() {
        let mut rng = SplitMix64::new(0x16_dd_00);
        let mut scratch = DdminReplayScratch::new();
        let (fixture, _) = generate_o16_ddmin_events();
        for len in 3..=96 {
            for _ in 0..12 {
                let mut events = fixture[..len].to_vec();
                for ev in &mut events {
                    ev.causal_parent = O16_NO_PARENT; // force full fallback
                    ev.entity_id = O16_FAIL_ENTITY;
                    ev.payload = [0xA1, 0xB2, 0xC3, 0, 1, 2, 3][rng.next_u32() as usize % 7];
                }
                events[0].payload = 0xA1;
                events[len / 2].payload = 0xB2;
                events[len - 1].payload = 0xC3;
                scratch.minimize(&events, (len - 1) as u16).unwrap();
                assert_eq!(scratch.cur, ddmin_baseline(&events).0);
                assert!(verify_one_minimal(&events, &scratch.cur));
                for (slot, m) in scratch.memo_hdr.iter().enumerate().filter(|(_, m)| m.valid != 0) {
                    let prefix = &scratch.cur[..m.prefix_len as usize];
                    let (_, _, acc, stage) = eval_ddmin_subset(&events, prefix, 0, 0x5A99_DD00, 0);
                    assert_eq!((acc, stage), (m.state_digest, scratch.memo_stage[slot]));
                }
            }
        }
    }

    #[test]
    fn o16_lop_break_patches_one_opcode_byte_and_never_an_aux_word() {
        // LOADNIL, GETIMPORT + AUX, SUB: the AUX word looks like a LOP_BREAK
        let words = vec![0xAABB_CC02u32, 0x1234_560C, 0x0000_0001, 0x0102_0322];
        let mut shipping = LuauProto::stripped_shipping(words.clone());
        assert!(
            shipping.arm_breakpoint_checked(1).is_err(),
            "must reject LOP_BREAK on debugLevel=0 without Proto::debuginsn"
        );
        let mut dev = shipping.clone_for_dev_breakpoints();
        assert_eq!(dev.debuginsn, Some(vec![0x02, 0x0C, 0x01, 0x22]), "one byte a code word");
        assert_eq!(dev.arm_breakpoint_checked(2), Err("pc is an AUX word, not an instruction"));
        assert!(dev.arm_breakpoint_checked(4).is_err());
        assert_eq!(dev.code, words);
        assert!(dev.arm_breakpoint_checked(1).is_ok());
        assert_eq!(dev.code, [0xAABB_CC02, 0x1234_5601, 0x0000_0001, 0x0102_0322], "operands stay");
        // Breakpoint remains armed across recursive re-entry without unpatch race
        let mut hits_dev = 0u32;
        let out_dev = dev.execute_recursive(8, 0xCAFE, &mut hits_dev).unwrap();
        let mut hits_ship = 0u32;
        let out_ship = shipping.execute_recursive(8, 0xCAFE, &mut hits_ship).unwrap();
        assert_eq!(hits_dev, 8);
        assert_eq!(hits_ship, 0);
        assert_eq!(out_dev, out_ship);
        assert_eq!(dev.code[1] as u8, LOP_BREAK);
    }

    // --- O17 Tests ---

    const ECS_QUERY: McpQuerySpec24 = McpQuerySpec24 {
        domain_mask: MCP_DOMAIN_ECS,
        viewer_fact_mask: 0x03,
        aabb_min_q8: [-800, -800],
        aabb_max_q8: [800, 800],
        max_rows: 128,
        anomaly_only: 1,
        perf_thresh_us: 0,
        mem_thresh_kb: 0,
        hp_thresh: 50,
    };

    const VIEW: ViewerGrant = ViewerGrant { viewer: 17, revision: 4, facts: 3 };
    const FULL_QUERY: McpQuerySpec24 = McpQuerySpec24 {
        aabb_min_q8: [i16::MIN; 2], aabb_max_q8: [i16::MAX; 2],
        anomaly_only: 0, max_rows: u16::MAX, ..ECS_QUERY
    };

    /// Flat oracle: filter first, then enumerate and render with the standard
    /// formatter. Find the integer distance by binary search, independently.
    fn expected_rows(world: &LiveWorldSoA, q: McpQuerySpec24) -> Vec<String> {
        let mut result = Vec::new();
        for i in 0..world.hp.len() {
            if ![0, 1, 2, 3, 4, 6, 7].contains(&world.lutag[i])
                || world.fact_mask[i] & q.viewer_fact_mask != world.fact_mask[i] { continue; }
            let (x, z, hp) = (world.pos_x_q8[i], world.pos_z_q8[i], world.hp[i]);
            if !(q.aabb_min_q8[0]..=q.aabb_max_q8[0]).contains(&x)
                || !(q.aabb_min_q8[1]..=q.aabb_max_q8[1]).contains(&z)
                || q.anomaly_only == 1 && hp >= q.hp_thresh { continue; }
            let mut d2 = 0;
            for (j, coord) in [x, z].into_iter().enumerate() {
                let center = (i64::from(q.aabb_min_q8[j]) + i64::from(q.aabb_max_q8[j])) / 2;
                d2 += (i64::from(coord) - center).pow(2);
            }
            let (mut lo, mut hi) = (0i64, 100_000i64);
            while hi - lo > 1 {
                let k = (lo + hi) / 2;
                if k * k <= d2 { lo = k; } else { hi = k; }
            }
            result.push(format!("{},{x},{z},{hp},{},{lo}", result.len(), world.archetype[i]));
        }
        result
    }

    fn checked_pages(world: &LiveWorldSoA, q: McpQuerySpec24, grant: ViewerGrant) -> Vec<(Vec<u8>, u32, u64)> {
        let mut ccs = CcsSlabWriter::new();
        let mut session = EcsProjection::open(world, grant, q).unwrap();
        let mut pages = Vec::new();
        let mut rows = Vec::new();
        let mut cursor = 0;
        loop {
            let page = session.page(grant, cursor, &mut ccs).unwrap();
            assert!(page.bytes.len() <= 16_384);
            let text = std::str::from_utf8(page.bytes).unwrap();
            assert!(text.starts_with("CCS1|ecs:ordinal,x,z,hp,arch,dist\n") && text.ends_with('\n'));
            rows.extend(text.lines().skip(1).map(str::to_owned));
            assert_eq!(rows.len(), (cursor + page.rows) as usize);
            assert!(page.rows <= u32::from(q.max_rows));
            let (more, next, bytes) = (page.truncated, page.next_cursor, page.bytes.to_vec());
            pages.push((bytes, next, ccs.row_digest));
            if !more {
                assert_eq!(next, 0);
                assert_eq!(session.page(grant, 0, &mut ccs), Err("invalid cursor"));
                break;
            }
            assert!(next > cursor && next as usize == rows.len());
            cursor = next;
        }
        assert_eq!(rows, expected_rows(world, q));
        assert_eq!(session.work as usize, world.hp.len() + pages.len() - 1 + 6 * rows.len());
        pages
    }

    #[test]
    fn o17_ccs_projector_parity_and_fact_token_lutag_security() {
        let mut world = LiveWorldSoA::generate();
        assert!(!expected_rows(&world, ECS_QUERY).is_empty());
        checked_pages(&world, ECS_QUERY, VIEW);
        world.fact_mask.fill(0);
        for (i, t) in world.lutag.iter_mut().enumerate() { *t = i as u8; }
        assert_eq!(expected_rows(&world, FULL_QUERY).len(), 7 * 8);
        checked_pages(&world, FULL_QUERY, VIEW); // all 256 tag bytes, including unknown values
        world.lutag.fill(0);
        for n in (0..=33).rev() {
            world.pos_x_q8.truncate(n);
            world.pos_z_q8.truncate(n);
            world.hp.truncate(n);
            world.archetype.truncate(n);
            world.lutag.truncate(n);
            world.fact_mask.truncate(n);
            world.flags.truncate(n);
            for max_rows in [1, 3, 15, 16, 17] {
                checked_pages(&world, McpQuerySpec24 { max_rows, ..FULL_QUERY }, VIEW);
            }
        }
    }

    #[test]
    fn o17_a_row_needs_every_fact_bit_and_unbuilt_fields_are_refused() {
        for (viewer, shown) in [(0x01, 2), (0x03, 3), (0x07, 5)] {
            let mut world = LiveWorldSoA::generate();
            world.lutag.fill(0);
            world.hp.fill(100);
            for (i, mask) in [0x00, 0x01, 0x03, 0x04, 0x05].into_iter().enumerate() {
                world.hp[i] = 1;
                world.fact_mask[i] = mask;
            }
            let q = McpQuerySpec24 { viewer_fact_mask: viewer, anomaly_only: 1, ..FULL_QUERY };
            assert_eq!(expected_rows(&world, q).len(), shown);
            checked_pages(&world, q, ViewerGrant { facts: viewer, ..VIEW });
        }
        let mut world = LiveWorldSoA::generate();
        for q in [
            McpQuerySpec24 { domain_mask: 0x03, ..ECS_QUERY },
            McpQuerySpec24 { domain_mask: 0, ..ECS_QUERY },
            McpQuerySpec24 { perf_thresh_us: 16, ..ECS_QUERY },
            McpQuerySpec24 { mem_thresh_kb: 64, ..ECS_QUERY },
        ] {
            assert_eq!(EcsProjection::open(&world, VIEW, q).err(), Some("unsupported query field"));
        }
        for q in [
            McpQuerySpec24 { max_rows: 0, ..ECS_QUERY },
            McpQuerySpec24 { anomaly_only: 2, ..ECS_QUERY },
            McpQuerySpec24 { aabb_max_q8: [-801, 0], ..ECS_QUERY },
            McpQuerySpec24 { aabb_min_q8: [0, 801], ..ECS_QUERY },
            McpQuerySpec24 { viewer_fact_mask: 7, ..ECS_QUERY },
        ] { assert!(EcsProjection::open(&world, VIEW, q).is_err()); }
        world.fact_mask.pop();
        assert!(EcsProjection::open(&world, VIEW, FULL_QUERY).is_err());
    }

    #[test]
    fn o17_a_full_slab_ends_on_a_whole_row_and_the_cursor_goes_on() {
        let mut world = LiveWorldSoA::generate();
        world.lutag.fill(0);
        world.fact_mask.fill(0);
        world.pos_x_q8[0] = i16::MIN;
        world.pos_z_q8[0] = i16::MAX;
        world.hp[0] = u16::MAX;
        world.archetype[0] = u16::MAX;
        for max_rows in [1, 100, u16::MAX] {
            let q = McpQuerySpec24 { max_rows, ..FULL_QUERY };
            assert!(checked_pages(&world, q, VIEW).len() > 2);
        }
    }

    #[test]
    fn o17_hidden_rows_cannot_shift_ordinals_cursors_or_page_identity() {
        let mut world = LiveWorldSoA::generate();
        let q = McpQuerySpec24 { max_rows: 1, ..FULL_QUERY };
        world.fact_mask.fill(4);
        world.lutag.fill(0);
        world.fact_mask[..3].fill(3);
        world.pos_x_q8[0] = 42;
        let before = checked_pages(&world, q, VIEW);
        for i in 0..3 {
            let j = [20, 103, 2046][i];
            world.pos_x_q8.swap(i, j);
            world.pos_z_q8.swap(i, j);
            world.hp.swap(i, j);
            world.archetype.swap(i, j);
            world.fact_mask.swap(i, j);
        }
        world.lutag[1] = 11;
        world.fact_mask[1] = 0;
        world.hp[3] = 1;
        assert_eq!(checked_pages(&world, q, VIEW), before);
        world.pos_x_q8[20] = -42; // same distance, different coordinate
        let after = checked_pages(&world, q, VIEW);
        assert_ne!(after[0].2, before[0].2);
        assert_eq!(after[1..], before[1..]);
    }

    #[test]
    fn o17_continuation_is_scoped_to_snapshot_query_and_live_viewer() {
        let world = LiveWorldSoA::generate();
        let mut ccs = CcsSlabWriter::new();
        let q = McpQuerySpec24 { max_rows: 1, ..FULL_QUERY };
        for other in [ViewerGrant { viewer: 8, ..VIEW }, ViewerGrant { revision: 5, ..VIEW },
                      ViewerGrant { facts: 1, ..VIEW }] {
            let mut s = EcsProjection::open(&world, VIEW, q).unwrap();
            assert_eq!(s.page(VIEW, 0, &mut ccs).unwrap().next_cursor, 1);
            for bad in [0, 2, u32::MAX] {
                assert_eq!(s.page(VIEW, bad, &mut ccs), Err("invalid cursor"));
            }
            assert_eq!(s.page(other, 1, &mut ccs), Err("stale viewer grant"));
            assert_eq!(s.page(VIEW, 1, &mut ccs), Err("invalid cursor"));
            let mut fresh = EcsProjection::open(&world, VIEW, FULL_QUERY).unwrap();
            assert_eq!(fresh.page(VIEW, 1, &mut ccs), Err("invalid cursor"));
        }
    }

    #[test]
    fn o17_base_identity_covers_all_columns_and_rejects_incomplete_graphs() {
        let digest = LiveWorldSoA::generate().blake3_digest();
        macro_rules! changed {
            ($($field:ident),+) => { $(
                let mut w = LiveWorldSoA::generate();
                w.$field[0] ^= 1;
                assert_ne!(w.blake3_digest(), digest, stringify!($field));
            )+ };
        }
        changed!(pos_x_q8, pos_z_q8, hp, archetype, lutag, fact_mask, flags, ui_fg_rgb,
                 ui_bg_rgb, ui_area_permille, audio_peak_q12);
        let mut w = LiveWorldSoA::generate();
        w.ui_focus.edges[0] = 2;
        assert_ne!(w.blake3_digest(), digest);
        w.ui_focus.node_off[0] = 1;
        assert!(w.sandbox_base().is_err());
        let mut w = LiveWorldSoA::generate();
        w.ui_focus.edit.add = Some((0, 2));
        assert_ne!(w.blake3_digest(), digest);
        assert!(w.sandbox_base().is_err());
    }

    const CLEAN_PATCH: SpeculativePatch = SpeculativePatch {
        target_entities: &[],
        hp_delta: 0,
        ui_text_rgb: (0, 0xF8F8F8),
        ui_focus_next: (0, 1),
        ui_blink: (O17_BANNER_NODE, 0),
        audio_gain_q12: (0, 4_096),
        extra_pool5_bytes: 0,
        extra_frame_ns: 0,
    };

    #[test]
    fn o17_cow_sandbox_diff_and_rollback() {
        let world = LiveWorldSoA::generate();
        let snapshot = world.sandbox_base().unwrap();
        let mut cow = CowSandboxOverlay::new();
        let mut scc = T17aIncrementalWorkspace::new();
        let mut run = |ids: &[u16]| {
            let patch = SpeculativePatch { target_entities: ids, hp_delta: -5, ..CLEAN_PATCH };
            cow.execute_and_rollback(&snapshot, &patch, &mut scc).map(|r| r.0)
        };
        let up: Vec<u16> = (1..=16).collect();
        let down: Vec<u16> = (1..=16).rev().collect();
        let rcpt = run(&up).unwrap();
        assert_eq!((rcpt.state_diffs, rcpt.sarif_count, rcpt.rollback_clean), (16, 0, 1));
        assert_eq!(run(&down).unwrap(), rcpt, "the order of the targets does not matter");
        // 64 entities fit, the 65th fails the query and leaves nothing behind
        let many: Vec<u16> = (100..165).collect();
        assert_eq!(run(&many[..64]).unwrap().state_diffs, 64);
        assert_eq!(run(&many), Err("sandbox full"));
        assert_eq!(run(&[1, 2_048]), Err("no such entity"));
        assert_eq!(run(&up).unwrap(), rcpt);
        assert_eq!(cow.dirty_len, 0);
        assert!(cow.slots.iter().all(|s| s.entity_id == u32::MAX));
        assert!(size_of::<CowSandboxOverlay>() <= 640);
    }

    #[test]
    fn o17_sandbox_identity_separates_changes_with_equal_fault_counts() {
        let world = LiveWorldSoA::generate();
        let snapshot = world.sandbox_base().unwrap();
        let mut scc = T17aIncrementalWorkspace::new();
        let mut cow = CowSandboxOverlay::new();
        let mut hashes = std::collections::BTreeSet::new();
        for patch in [
            CLEAN_PATCH,
            SpeculativePatch { ui_text_rgb: (0, 0xFFFFFF), ..CLEAN_PATCH },
            SpeculativePatch { ui_focus_next: (0, 2), ..CLEAN_PATCH },
            SpeculativePatch { ui_blink: (0, 30), ..CLEAN_PATCH },
            SpeculativePatch { audio_gain_q12: (0, 4_000), ..CLEAN_PATCH },
        ] {
            let (r, _) = cow.execute_and_rollback(&snapshot, &patch, &mut scc).unwrap();
            assert_eq!((r.state_diffs, r.sarif_count, r.rollback_clean), (0, 0, 1));
            if hashes.is_empty() { assert_eq!(r.base_digest, r.sandbox_digest); }
            assert!(hashes.insert(r.sandbox_digest));
        }
        assert_eq!(snapshot.digest, world.blake3_digest());
    }

    #[test]
    fn o17_receipt_oracles_follow_the_edit_and_match_the_baseline() {
        let world = LiveWorldSoA::generate();
        let blame = CausalBlameGraph::build_fixture();
        let snapshot = world.sandbox_base().unwrap();
        let dig = snapshot.digest64();
        let run = |patch: SpeculativePatch| {
            let mut scc = T17aIncrementalWorkspace::new();
            let (mut r, _) = CowSandboxOverlay::new().execute_and_rollback(&snapshot, &patch, &mut scc).unwrap();
            let (sym, n) = receipt_symptoms(&r);
            r.first_blame_edge = blame.rank_top_culprit_v2(&sym[..n], &mut BlameScratch::new()).first_edge;
            let base = o17_baseline_run(&world, dig, ECS_QUERY, &patch, &blame, &T17aGraphCsr::build_10k_dag(), &[]).1;
            assert_eq!(r, base);
            [r.a11y_faults, r.flash_faults, r.focus_traps, r.audio_clips]
        };
        assert_eq!(run(CLEAN_PATCH), [0; 4]);
        assert_eq!(run(SpeculativePatch { target_entities: &[7, 9, 7, 7], hp_delta: -3, ..CLEAN_PATCH }), [0; 4]);
        // text colours around 7:1 on the dark panel
        assert!(wcag_contrast_x10(0x9A9A9A, 0x101014) < 70 && wcag_contrast_x10(0xA8A8A8, 0x101014) >= 70);
        assert_eq!(run(SpeculativePatch { ui_text_rgb: (14, 0x9A9A9A), ..CLEAN_PATCH }), [1, 0, 0, 0]);
        assert_eq!(run(SpeculativePatch { ui_text_rgb: (14, 0xA8A8A8), ..CLEAN_PATCH }), [0; 4]);
        // 8 frames a half period are seven changes in a second, 9 are six; a small node is no flash
        assert_eq!(run(SpeculativePatch { ui_blink: (O17_BANNER_NODE, 8), ..CLEAN_PATCH }), [0, 1, 0, 0]);
        assert_eq!(run(SpeculativePatch { ui_blink: (O17_BANNER_NODE, 9), ..CLEAN_PATCH }), [0; 4]);
        assert_eq!(run(SpeculativePatch { ui_blink: (10, 8), ..CLEAN_PATCH }), [0; 4]);
        // The blink test must use the patched foreground even on a compound edit.
        assert_eq!(run(SpeculativePatch {
            ui_blink: (O17_BANNER_NODE, 8), ui_text_rgb: (O17_BANNER_NODE, 0x101014), ..CLEAN_PATCH
        }), [1, 0, 0, 0]);
        // back to an earlier node or to itself is a trap, a jump ahead is not
        assert_eq!(run(SpeculativePatch { ui_focus_next: (29, 20), ..CLEAN_PATCH }), [0, 0, 1, 0]);
        assert_eq!(run(SpeculativePatch { ui_focus_next: (29, 29), ..CLEAN_PATCH }), [0, 0, 1, 0]);
        assert_eq!(run(SpeculativePatch { ui_focus_next: (29, 60), ..CLEAN_PATCH }), [0; 4]);
        assert_eq!(run(SpeculativePatch { ui_focus_next: (O17_UI_NODES - 1, 0), ..CLEAN_PATCH }), [0, 0, 1, 0]);
        // a peak of 3,200 reaches 4,096 at x 1.28
        assert_eq!(run(SpeculativePatch { audio_gain_q12: (3, 5_242), ..CLEAN_PATCH }), [0; 4]);
        for loud in [5_300, 1_342_178, u32::MAX] {
            assert_eq!(run(SpeculativePatch { audio_gain_q12: (3, loud), ..CLEAN_PATCH }), [0, 0, 0, 1]);
        }
    }

    fn blame_graph(edges: &[(u32, u32, u32)]) -> CausalBlameGraph {
        let edges: Vec<_> = edges
            .iter()
            .map(|&(cause_node, effect_node, delta_weight)| BlameEdge16 { cause_node, effect_node, delta_weight, ..BlameEdge16::default() })
            .collect();
        CausalBlameGraph::from_edges(edges)
    }

    #[test]
    fn o17_causal_blame_dag_ranks_injected_culprit_first() {
        let blame = CausalBlameGraph::build_fixture();
        let symptoms = [120u32, 121, 122, 123];
        let base = blame.rank_top_culprit_baseline(&symptoms);
        let v2 = blame.rank_top_culprit_v2(&symptoms, &mut BlameScratch::new());
        assert_eq!((v2.node, v2.score, v2.first_edge), (7, 1200, 0));
        assert_eq!((base.node, base.score, base.first_edge), (7, 1200, 0));
        assert!(v2.work < base.work);
    }

    #[test]
    fn o17_blame_search_ends_on_diamonds_and_cycles() {
        let both = |g: &CausalBlameGraph, sym: &[u32]| {
            let v2 = g.rank_top_culprit_v2(sym, &mut BlameScratch::new());
            let base = g.rank_top_culprit_baseline(sym);
            assert_eq!((v2.node, v2.score, v2.first_edge), (base.node, base.score, base.first_edge));
            v2
        };
        // 16 diamonds in a row: 65,536 paths over 64 edges
        let mut e = Vec::new();
        for k in 0..16u32 {
            let n = 3 * k;
            e.extend([(n, n + 1, 9), (n, n + 2, 9), (n + 1, n + 3, 9), (n + 2, n + 3, 9)]);
        }
        let top = both(&blame_graph(&e), &[48]);
        assert_eq!((top.node, top.score, top.work), (0, 9, 64));
        // a cycle of two nodes, with and without a root behind it
        let top = both(&blame_graph(&[(1, 2, 5), (2, 1, 5)]), &[2]);
        assert_eq!((top.node, top.score), (u32::MAX, 0));
        assert!(top.work <= 4);
        let top = both(&blame_graph(&[(1, 2, 5), (2, 1, 5), (0, 1, 3)]), &[2]);
        assert_eq!((top.node, top.score, top.first_edge), (0, 3, 2));
        // the widest of two paths counts, once; on a tie the lower node wins
        let top = both(&blame_graph(&[(1, 5, 4), (1, 6, 9), (6, 5, 7)]), &[5]);
        assert_eq!((top.node, top.score, top.first_edge), (1, 7, 1));
        assert_eq!(both(&blame_graph(&[(4, 5, 7), (3, 5, 7)]), &[5]).node, 3);
    }

    #[test]
    fn o17_scc_self_edges_and_more_than_256_reachable_nodes() {
        let mut g = T17aGraphCsr::build_10k_dag();
        let mut ws = T17aIncrementalWorkspace::new();
        g.inject_cycle_edge(4815, 4815);
        assert_eq!(g.tarjan_full_baseline().0, 1);
        let (sccs, nodes, _) = ws.tarjan_incremental_from_edge(&g, 4815);
        assert_eq!((sccs, nodes), (1, 1));
        // a chain of 400 nodes that ends in a cycle: more than the table holds
        for (back, want) in [(390u32, (1, 10)), (399, (1, 1))] {
            let mut chain = T17aGraphCsr {
                node_off: (0..=400u32).map(|i| i.min(399)).collect(),
                edges: (1..400).collect(),
                edit: GraphEdit::default(),
            };
            chain.inject_cycle_edge(399, back);
            let (sccs, nodes, _) = ws.tarjan_incremental_from_edge(&chain, 0);
            assert_eq!((sccs, nodes), want);
            let (sccs, nodes, _) = chain.tarjan_full_baseline();
            assert_eq!((sccs, nodes), want);
        }
        // the heatmap keeps 256 nodes and counts the rest
        for n in 0..300 {
            ws.record_heat(n, 1, 1, 1);
        }
        assert_eq!(ws.dropped_heat, 44);
    }

    #[test]
    fn o17_t17a_10k_incremental_tarjan_scc_and_heatmap16() {
        let mut g = T17aGraphCsr::build_10k_dag();
        let mut ws = T17aIncrementalWorkspace::new();
        // Clean DAG has 0 cycles
        assert_eq!(g.tarjan_full_baseline().0, 0);
        assert_eq!(ws.tarjan_incremental_from_edge(&g, 4815).0, 0);

        // Inject cycle 4815 -> 4810 (nodes 4810..=4815 form a 6-node SCC!)
        g.inject_cycle_edge(4815, 4810);
        let (bs, bn, bw) = g.tarjan_full_baseline();
        let (vs, vn, vw) = ws.tarjan_incremental_from_edge(&g, 4815);
        assert_eq!((vs, vn), (1, 6));
        assert_eq!((vs, vn), (bs, bn));
        assert!(vw * 50 < bw, "incremental SCC should visit < 2% of 10k graph");

        ws.record_heat(4815, 500, 12, 99);
        let h = ws.get_heat(4815).expect("recorded node must exist in sparse heatmap");
        assert_eq!(h.hit_count, 1);
        assert_eq!(h.total_ns, 500);
        assert!(ws.resident_bytes() <= 12_288, "sparse workspace exceeded 12 KiB");
    }

    // --- O18 Tests ---

    #[test]
    fn o18_off_grid_flash_is_seen_in_pairs_and_temporal_windows() {
        let off = frame(|_, _| [0; 3]);
        let mut sat = CountSat6Ch::zeroed();
        let mut grid = MinMaxLumaGrid { min_luma: [0; SAT_CELLS], max_luma: [0; SAT_CELLS] };
        for color in [[255; 3], [255, 0, 0]] {
            // Two strips exactly enclosed at x=2. Every 4-pixel origin misses
            // at least two columns. 720 passes the threshold and 816 fails.
            let on = frame(|x, y| if y < 48 && ((2..11).contains(&x) || (58..66).contains(&x)) {
                color
            } else { [0; 3] });
            let (best, _) = sat.analyze_frame_pair(&off, &on, &mut grid);
            assert_eq!(best.max_union_luma, 816);
            assert_eq!(best.max_union_red, if color[1] == 0 { 816 } else { 0 });
            let aligned = (0..=48).map(|x| CountSat6Ch::rect_sum(&sat.union_luma, x, 0, x + 15, 11)).max();
            assert_eq!(aligned, Some(720));
            let mut linter = FlashCutLinter::new();
            for k in 0..8 {
                let verdict = linter.push(if k % 2 == 0 { &off } else { &on }, k * 100_000);
                assert_eq!(verdict.fails(), k == 7);
                if k == 7 {
                    assert_eq!((verdict.general_window, verdict.general_screen), (816, 816));
                    assert_eq!(verdict.red_window, best.max_union_red);
                }
            }
        }
    }

    #[test]
    fn o18_adjacent_red_transitions_can_both_be_near_the_initial_colour() {
        let (anchor, red, green) = ([255, 145, 0], [255, 0, 0], [0, 148, 0]);
        let linear = |rgb: [u8; 3]| rgb.map(|c| u32::from(SRGB_TO_LIN_Q16[c as usize]));
        for v in [red, green] { assert_eq!(red_transition(linear(anchor), linear(v)), 0); }
        assert_eq!(red_transition(linear(red), linear(green)), -1);
        let mut linter = FlashCutLinter::new();
        linter.push(&frame(|_, _| anchor), 0);
        for k in 0..10 {
            let px = if k % 2 == 0 { red } else { green };
            let result = linter.push(&frame(|_, _| px), (k + 1) * 50_000);
            assert_eq!(result.red_window, if k >= 7 { 3072 } else { 0 });
            assert_eq!(result.red_screen, if k >= 7 { 36_864 } else { 0 });
        }
    }

    #[test]
    fn o18_red_swing_and_short_trace_oracle_cross_neutral_intermediates() {
        red_oracle_checks();
        let (a, red, green) = ([194, 110, 0], [255, 0, 0], [0, 148, 0]);
        let mut linter = FlashCutLinter::new();
        linter.push(&frame(|_, _| a), 0);
        for k in 0..20 {
            let px = [red, a, green, a][k % 4];
            let result = linter.push(&frame(|_, _| px), (k as u64 + 1) * 20_000);
            assert_eq!(result.red_window, if k >= 14 { 3072 } else { 0 });
            assert_eq!(result.general_window, 0);
        }
    }

    fn red_oracle_checks() {
        let (r, g, a) = ([255, 0, 0], [0, 148, 0], [194, 110, 0]);
        let mut oracle = RedTraceOracle::new();
        let linear = |p: [u8; 3]| p.map(|v| u32::from(SRGB_TO_LIN_Q16[v as usize]));
        let dir = |p, q| red_transition(linear(p), linear(q));
        // Only r <-> g counts. Compare the full recurrence with a simple
        // alternation count after removing the neutral samples.
        for v in [a, r, g] {
            assert_eq!((dir(v, a), dir(a, v), dir(v, v)), (0, 0, 0));
        }
        assert_eq!((dir(r, g), dir(g, r)), (-1, 1));
        let t: [u64; 10] = std::array::from_fn(|i| i as u64 * 50_000);
        for mut code in 0..3usize.pow(10) {
            let pixels: [_; 10] = std::array::from_fn(|_| {
                let c = [a, r, g][code % 3];
                code /= 3;
                c
            });
            let mut prev = None;
            let mut steps = 0;
            let mut end = None;
            for (j, &c) in pixels.iter().enumerate() {
                if c == a { continue; }
                if prev.replace(c).is_some_and(|p| p != c) { steps += 1; }
                if steps == 7 { end = Some(j as u8); break; }
            }
            let mut stream = RedTrack::empty([[0; 3]; 4]);
            let caught = (0..pixels.len()).find(|&i| stream.push_red(pixels[i], t[i]).is_some());
            assert_eq!(caught.map(|i| i as u8), end);
            let result = oracle.witness(&t, &pixels).unwrap();
            assert_eq!(result.map(|w| w[6][1]), end);
            if let Some(w) = result {
                let mut last = 0;
                let mut previous = 0;
                for [i, j] in w {
                    let d = dir(pixels[usize::from(i)], pixels[usize::from(j)]);
                    assert!(last <= i && i < j && d != 0 && d != previous);
                    (last, previous) = (j, d);
                }
            }
        }
        assert_eq!(oracle.witness(&[], &[]), Ok(None));
        assert!(oracle.witness(&t[..1], &[]).is_err());
        assert!(oracle.witness(&[1, 0], &[r, g]).is_err());
        assert!(oracle.witness(&[0; 257], &[r; 257]).is_err());
        let mut pixels = [a; 256];
        pixels[248..].copy_from_slice(&[r, g, r, g, r, g, r, g]);
        let mut times: [_; 256] = std::array::from_fn(|i| i as u64);
        times[255] = times[249] + FLASH_WINDOW_US;
        assert_eq!(oracle.witness(&times, &pixels), Ok(None));
        times[255] -= 1;
        let w = oracle.witness(&times, &pixels).unwrap().unwrap();
        assert_eq!(w, std::array::from_fn(|i| [248 + i as u8, 249 + i as u8]));

        // Both adjacent and initial-anchor checks can miss this saturated
        // intermediate. The offline endpoint oracle still finds a witness.
        let (a, g) = ([255, 95, 0], [125, 145, 0]);
        assert!(saturated_red(linear(a)));
        let p: [_; 16] = std::array::from_fn(|i| [a, r, a, g][i % 4]);
        assert!(p.windows(2).all(|v| dir(v[0], v[1]) == 0 && dir(a, v[1]) == 0));
        let t: [_; 16] = std::array::from_fn(|i| i as u64 * 20_000);
        let w = oracle.witness(&t, &p).unwrap().unwrap();
        let mut track = RedTrack::empty([[0; 3]; 4]);
        for (j, &c) in p.iter().enumerate() {
            assert_eq!(track.push_red(c, t[j]).is_some(), j == 15);
        }
        assert_eq!(w, std::array::from_fn(|i| [1 + 2 * i as u8, 3 + 2 * i as u8]));

        // Three distinct intermediates put the endpoints outside the short
        // history. Require the exact check on such traces. A negative from
        // the streaming heuristic alone is insufficient for clearance.
        let (b, c) = ([255, 96, 0], [255, 97, 0]);
        let p: [_; 32] = std::array::from_fn(|i| [a, r, b, c, a, g, b, c][i % 8]);
        for j in 0..p.len() {
            assert_eq!(dir(a, p[j]), 0);
            for i in j.saturating_sub(3)..j { assert_eq!(dir(p[i], p[j]), 0); }
        }
        let t: [_; 32] = std::array::from_fn(|i| i as u64 * 20_000);
        let w = oracle.witness(&t, &p).unwrap().unwrap();
        assert_eq!(w, std::array::from_fn(|i| [1 + 4 * i as u8, 5 + 4 * i as u8]));
    }

    #[test]
    fn o18_packed_sweep_matches_full_pixel_tables_at_all_sixteen_phases() {
        let nodes = generate_o18_a11y_nodes();
        let mut sat = CountSat6Ch::zeroed();
        let mut grid = MinMaxLumaGrid { min_luma: [0; SAT_CELLS], max_luma: [0; SAT_CELLS] };
        for phase in 0..16 {
            let (left, top) = (100 + phase % 4, 48 + phase / 4);
            let fixture = |invert: bool| frame(|x, y| {
                if !(left..left + 64).contains(&x) || !(top..top + 48).contains(&y) { return [0; 3]; }
                let mut color = if x % 3 == 0 { [255; 3] } else { [255, 0, 0] };
                if ((x + 7 * y + phase) % 5 < 2) == invert { color = [0; 3]; }
                color
            });
            let (prev, curr) = (fixture(false), fixture(true));
            let got = sat.analyze_frame_pair(&prev, &curr, &mut grid).0;
            assert_eq!(got.max_union_luma, O18_WIN_PIXELS);
            assert_eq!(got, o18_baseline_run(&prev, &curr, &nodes).0, "phase {phase}");
            assert_eq!(sat.union_luma[SAT_CELLS - 1], O18_WIN_PIXELS);
        }
        let full = frame(|_, _| [255, 0, 0]);
        let dark = frame(|_, _| [0; 3]);
        let (got, aligned_work) = sat.analyze_frame_pair(&full, &dark, &mut grid);
        assert_eq!((got.max_falling_luma, got.max_falling_red), (3072, 3072));
        assert_eq!(sat.falling_red[SAT_CELLS - 1], 36_864);
        for phase in 0..4 {
            let mut bands = frame(|x, y| {
                let k = (x * 37 + y / 4 * 13 + phase) % 41;
                if k < 12 { [255; 3] } else if k < 23 { [255, 0, 0] } else { [0; 3] }
            });
            let (summary, work) = sat.analyze_frame_pair(&bands, &dark, &mut grid);
            assert_eq!(summary, o18_baseline_run(&bands, &dark, &nodes).0);
            assert_eq!(work, aligned_work);
            bands[phase * O18_IMG_W] = [0; 3]; // a single off-band pixel invalidates the proof
            let (summary, work) = sat.analyze_frame_pair(&bands, &dark, &mut grid);
            assert_eq!(summary, o18_baseline_run(&bands, &dark, &nodes).0);
            assert!(work > aligned_work);
        }
    }

    #[test]
    fn o18_union_channel_sees_speedlines_that_split_and_downsampled_checks_miss() {
        let (prev, curr) = generate_o18_adversarial_frames();
        let mut sat = CountSat6Ch::zeroed();
        let mut minmax = MinMaxLumaGrid {
            min_luma: [255; SAT_CELLS],
            max_luma: [0; SAT_CELLS],
        };
        let (sum, _) = sat.analyze_frame_pair(&prev, &curr, &mut minmax);
        // 41.6% of the window, 20.8% each way
        assert_eq!(sum.max_union_luma, 1_280);
        assert_eq!((sum.max_rising_luma, sum.max_falling_luma), (640, 640));
        assert_eq!(O18_FLASH_AREA_THRESH, 768);
        // A 4x4 average cancels the alternating pixels
        assert_eq!(legacy_downsample_first_speedline_count(&prev, &curr), 0);
    }

    #[test]
    fn o18_red_flash_3hz_hdr_pq_grating_and_wcag_aaa_contrast() {
        let (prev, curr) = generate_o18_adversarial_frames();
        let mut sat = CountSat6Ch::zeroed();
        let mut minmax = MinMaxLumaGrid {
            min_luma: [255; SAT_CELLS],
            max_luma: [0; SAT_CELLS],
        };
        let (sum, _) = sat.analyze_frame_pair(&prev, &curr, &mut minmax);
        assert!(sum.max_union_red > O18_FLASH_AREA_THRESH, "missed saturated red flash");
        assert!(sum.max_spatial_grating > 0, "missed static spatial grating");

        // HDR PQ nit-domain check: 181 nits (idx 145) -> 20 nits (idx 91) => d=161 >= 20, min=20 < 160
        for (a, b) in [(0, 0), (1, 0), (7, 8), (8, 7)] {
            assert_eq!(hdr_pq_flash_violation(&[0; 8][..a], &[0; 8][..b]), (0, true));
        }
        let (cnt, viol) = hdr_pq_flash_violation(&[145u8; 32], &[91u8; 32]);
        assert!(viol && cnt == 32);
        // High-bright HDR pulse above 160 cd/m^2 darker gate (253 -> 409 nits) has Michelson contrast 0.24 > 1/17
        assert!(hdr_pq_flash_violation(&[154u8; 32], &[167u8; 32]).1);
        assert!(!hdr_pq_flash_violation(&[154u8; 32], &[155u8; 32]).1);
        // the two rules meet at 160 to 180 cd/m^2, contrast 1/17
        assert!(hdr_flash_pair(159, 179) && !hdr_flash_pair(159, 178));
        assert!(!hdr_flash_pair(160, 180) && hdr_flash_pair(160, 181));
        // exactly a quarter of the pixels passes
        let mut curr_pq = [145u8; 32];
        curr_pq[..8].fill(91);
        assert_eq!(hdr_pq_flash_violation(&[145u8; 32], &curr_pq), (8, false));
        curr_pq[8] = 91;
        assert_eq!(hdr_pq_flash_violation(&[145u8; 32], &curr_pq), (9, true));

        // WCAG 2.2 AAA (7.0:1 normal text, 44x44 px target)
        assert!(wcag_contrast_x10(0xFFFFFF, 0x000000) >= 200);
        assert!(wcag_contrast_x10(0x9E9E9E, 0x161616) < 70);
        assert!(wcag_aaa_target_ok(44, 44));
        assert!(!wcag_aaa_target_ok(43, 44));
    }

    #[test]
    fn o18_uniform_stage_strobe_clamp_all_5_emitters() {
        for em in [
            StageEmitter::Light,
            StageEmitter::Post,
            StageEmitter::Material,
            StageEmitter::Decal,
            StageEmitter::Ui,
        ] {
            let mut clamped_hits = 0u32;
            let mut clamp = StageStrobeClamp::new();
            for f in 0..10u64 {
                let req = if f % 2 == 0 { 62_000 } else { 500 };
                let mut r = [0u16; 5];
                r[em as usize] = req;
                let (_, clamped) = clamp.resolve(r, f * 50_000);
                if clamped {
                    clamped_hits += 1;
                }
            }
            assert!(clamped_hits > 0, "emitter {:?} bypassed strobe clamp!", em);
        }
    }

    #[test]
    fn o18_accesskit_2px_deadband_dirty_sync_and_revocation_abort() {
        let nodes = generate_o18_a11y_nodes();
        let mut ak = IncrementalAccessKitSync::new(1, &nodes).unwrap();
        let scope = ak.scope().unwrap();
        // 1 px spring jitter emits 0 patches!
        for k in 0..64 {
            assert!(ak.update_bounds_deadbanded(scope, k, nodes[k].x_px + 1, nodes[k].y_px - 1, 1_000_000));
        }
        let (patches, _, _) = ak.flush(1_000_000);
        assert_eq!(patches, 0, "1 px spring jitter must emit 0 AccessKit IPC patches");

        // >= 2 px movement emits exact dirty patch
        assert!(ak.update_bounds_deadbanded(scope, 5, nodes[5].x_px + 2, nodes[5].y_px, 1_010_000));
        let (patches2, _, _) = ak.flush(1_010_000);
        assert_eq!(patches2, 1);

        // Revocation-fenced announcement abort
        assert!(ak.enqueue_announcement(scope, 0xDEAD_BEEF, true));
        let next = ak.revoke_grant().unwrap();
        assert!(!ak.enqueue_announcement(scope, 0xDEAD_BEEF, true));
        assert!(ak.enqueue_announcement(next, 0xCAFE_BABE, false));
        let (_, delivered, _) = ak.flush(1_011_000);
        assert_eq!(delivered, 1);
        assert_eq!(ak.aborted_announcements, 1);
    }

    #[test]
    fn o18_st8_shipping_l5_lock_exact_4096_bytes() {
        assert_eq!(size_of::<St8ShippingL5Lock>(), 4096);
        assert_eq!(align_of::<St8ShippingL5Lock>(), 64);
    }

    #[test]
    fn o18_grating_counts_regular_ticks() {
        let n = O18_IMG_W * O18_IMG_H;
        let mut frame = vec![[18u8, 18, 18]; n];
        // Bright 1-px ticks every 5 pixels across all rows: a dark gap under a tenth of the row does not end
        // the pattern
        for y in 0..O18_IMG_H {
            for x in (5..O18_IMG_W).step_by(5) {
                frame[y * O18_IMG_W + x] = [240, 240, 240];
            }
        }
        let mut sat = CountSat6Ch::zeroed();
        let mut minmax = MinMaxLumaGrid {
            min_luma: [255; SAT_CELLS],
            max_luma: [0; SAT_CELLS],
        };
        let (sum, _) = sat.analyze_frame_pair(&frame, &frame, &mut minmax);
        assert!(sum.max_spatial_grating > 0, "51 regular light-dark pairs are a grating");
    }

    // --- A5 ---
    fn frame(f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<[u8; 3]> {
        (0..O18_IMG_W * O18_IMG_H).map(|i| f(i % O18_IMG_W, i / O18_IMG_W)).collect()
    }

    #[test]
    fn a5_grating_widths_directions_and_controls() {
        let count = |f: &dyn Fn(usize, usize) -> bool| {
            let img = frame(|x, y| if f(x, y) { [240; 3] } else { [18; 3] });
            let mut m = [0u64; 576];
            grating_mask(&img, &mut m);
            m.iter().map(|w| w.count_ones() as usize).sum::<usize>()
        };
        let n = O18_IMG_W * O18_IMG_H;
        for w in [1usize, 2, 3, 4, 8, 16] {
            let v = count(&|x, _| x / w % 2 == 0);
            println!("vertical {w}: {:.3}", v as f64 / n as f64);
            assert!(grating_hazard(v, 0), "vertical {w}");
        }
        for w in [1usize, 2, 4, 8, 12] {
            let h = count(&|_, y| y / w % 2 == 0);
            println!("horizontal {w}: {:.3}", h as f64 / n as f64);
            assert!(grating_hazard(h, 0), "horizontal {w}");
        }
        assert!(grating_hazard(count(&|x, y| (x + y) / 6 % 2 == 0), 0), "diagonal");
        // five pairs pass, six fail
        let bars = |pairs: usize| count(&|x, _| x < pairs * 40 && x % 40 < 20);
        println!("bars 5 {} 6 {}", bars(5), bars(6));
        assert_eq!(bars(5), 0);
        assert!(bars(6) > 0);
        // a smooth ramp and one hard edge are not stripes
        assert_eq!(count(&|x, _| x > 128), 0);
        // low contrast pairs of 0.11 count, 0.09 do not (BT.1702-3 uses the flash step, not Michelson 0.4)
        let step = |a: u8, b: u8| {
            let img = frame(|x, _| if x / 4 % 2 == 0 { [a; 3] } else { [b; 3] });
            let mut m = [0u64; 576];
            grating_mask(&img, &mut m);
            m.iter().any(|&w| w != 0)
        };
        assert!(step(188, 200) == (rgb_to_luma_q16(200, 200, 200) - rgb_to_luma_q16(188, 188, 188) >= 6554));
        assert!(step(150, 175) && !step(150, 160));
    }

    #[test]
    fn a5_red_rule_matches_the_float_reference() {
        let lin = |v: u8| f64::from(SRGB_TO_LIN_Q16[v as usize]) / 65535.0;
        let uv = |c: [u8; 3]| {
            let [r, g, b] = c.map(lin);
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            if y < 0.005 { return (0.19783, 0.46832); }
            let (x, z) = (0.4124 * r + 0.3576 * g + 0.1805 * b, 0.0193 * r + 0.1192 * g + 0.9505 * b);
            let d = x + 15.0 * y + 3.0 * z;
            (4.0 * x / d, 9.0 * y / d)
        };
        let red = |c: [u8; 3]| { let [r, g, b] = c.map(lin); r > 0.0 && r / (r + g + b) >= 0.8 };
        let mut rng = 0x9e37u64;
        let (mut hits, mut near) = (0, 0);
        for k in 0..2_000_000u32 {
            rng = mix_u64(rng, u64::from(k));
            let b = rng.to_le_bytes();
            let (p, c) = (if k & 1 == 0 { [b[0], b[1] >> 2, b[2] >> 2] } else { [b[0], b[1], b[2]] }, [b[3], b[4] >> 1, b[5] >> 1]);
            let q = |c: [u8; 3]| c.map(|v| u32::from(SRGB_TO_LIN_Q16[v as usize]));
            let (a, z) = (uv(p), uv(c));
            let d = ((a.0 - z.0).powi(2) + (a.1 - z.1).powi(2)).sqrt();
            let want = (red(p) || red(c)) && d > 0.2;
            let got = red_transition(q(p), q(c)) != 0;
            let edge = |c: [u8; 3]| { let [r, g, b] = q(c); r * 5 == 4 * (r + g + b) };
            if (d - 0.2).abs() < 1e-4 || edge(p) || edge(c) { near += 1; continue; }
            assert_eq!(got, want, "{p:?} {c:?} {d}");
            hits += u32::from(got);
        }
        println!("red hits {hits}, skipped at the edge {near}");
        assert!(hits > 1000);
        // the retired 20/320 rule fired on two dark reds of the same hue; WCAG 2.2 does not
        let q = |c: [u8; 3]| c.map(|v| u32::from(SRGB_TO_LIN_Q16[v as usize]));
        assert_eq!(red_transition(q([200, 0, 0]), q([255, 0, 0])), 0);
        assert_eq!(red_transition(q([140, 140, 140]), q([250, 0, 0])), 1);
        assert_eq!(red_transition(q([250, 0, 0]), q([140, 140, 140])), -1);
    }

    /// Independent count: greedy peaks and valleys over a recorded output.
    fn worst_second(sig: &[(u64, u16)]) -> usize {
        let mut t = Vec::new();
        let (mut lo, mut hi, mut dir) = (sig[0].1, sig[0].1, 0);
        for &(at, v) in sig {
            if dir != 1 && v.saturating_sub(lo) >= 6554 && lo < 52429 { t.push(at); (dir, lo, hi) = (1, v, v); }
            else if dir != -1 && hi.saturating_sub(v) >= 6554 && v < 52429 { t.push(at); (dir, lo, hi) = (-1, v, v); }
            else if dir == 1 && v > hi || dir == -1 && v < lo { (lo, hi) = (v, v); }
            else { (lo, hi) = (lo.min(v), hi.max(v)); }
        }
        (0..t.len()).map(|i| t[i..].iter().take_while(|&&x| x - t[i] < 1_000_000).count()).max().unwrap_or(0)
    }

    #[test]
    fn o18_disjoint_halves_defeat_a_uniform_sum_but_not_the_fixed_mask_bound() {
        assert!(FixedLumaPixel::new(0, [-1; 5]).is_none());
        assert!(FixedLumaPixel::new(0, [65_537; 5]).is_none());
        let pixels = [
            FixedLumaPixel::new(0, [65536, 0, 0, 0, 0]).unwrap(),
            FixedLumaPixel::new(0, [0, 65536, 0, 0, 0]).unwrap(),
        ];
        let a = [20_000, 0, 0, 0, 0];
        let b = [0, 20_000, 0, 0, 0];
        let mut scalar = StageStrobeClamp::new();
        let mut fixed = FixedMaskClamp48::new(&pixels, a, 0).unwrap();
        let mut history = [Vec::new(), Vec::new(), Vec::new()];
        for k in 0..10 {
            let t = k * 50_000;
            let r = if k % 2 == 0 { a } else { b };
            assert_eq!(scalar.resolve(r, t), (r, false), "uniform sum is steady");
            history[0].push((t, r[0])); // disjoint rendering of the same commands
            fixed.resolve(r, t).unwrap();
            for i in 0..2 { history[i + 1].push((t, fixed.luminance(i).unwrap())); }
        }
        assert_eq!(worst_second(&history[0]), 9);
        for h in &history[1..] { assert!(worst_second(h) <= 6); }
        assert_eq!(fixed.resolve(a, 100), None, "clock regression");
        assert_eq!(fixed.resolve(a, 1 << 33), Some((a, false)), "suspended clock");
    }

    #[test]
    fn o18_fixed_mask_all_binary_supports_and_fractional_gains_against_exact_deque() {
        use std::collections::VecDeque;
        let mut rng = SplitMix64::new(0x18_48);
        let pixels: [FixedLumaPixel; 40] = std::array::from_fn(|mask| {
            let gains = std::array::from_fn(|i| if mask < 32 {
                ((mask >> i) & 1) as i32 * 65536
            } else { (rng.next_u32() % 65_537) as i32 });
            FixedLumaPixel::new(if mask < 32 { 0 } else { 5_000 }, gains).unwrap()
        });
        let mut suppressed = 0;
        for seed in 0..32 {
            let mut time = (1u64 << 32) - 300_000;
            let mut c = FixedMaskClamp48::new(&pixels, [0; 5], time).unwrap();
            let mut cost = VecDeque::new();
            let mut histories = pixels.map(|p| vec![(time, p.background)]);
            for _ in 0..512 {
                time += u64::from(rng.next_u32() % 90_000);
                let levels = std::array::from_fn(|_| (rng.next_u32() as u16) >> (seed % 7));
                let old = c.shown;
                let (out, clamped) = c.resolve(levels, time).unwrap();
                suppressed += usize::from(clamped);
                let bound = (0..32).map(|mask| {
                    (0..5).filter(|i| mask & (1 << i) != 0)
                        .map(|i| i32::from(out[i]) - i32::from(old[i])).sum::<i32>().unsigned_abs()
                }).max().unwrap();
                cost.push_back((time, bound.min(6_554)));
                while time - cost[0].0 >= 1_000_000 { cost.pop_front(); }
                assert!(cost.iter().map(|p| p.1).sum::<u32>() < 6 * 6_554);
                for (i, h) in histories.iter_mut().enumerate() {
                    let v = c.luminance(i).unwrap();
                    assert!(u32::from(v.abs_diff(h.last().unwrap().1)) <= bound);
                    h.push((time, v));
                }
            }
            for h in &histories { assert!(worst_second(h) <= 6); }
        }
        println!("fixed-mask stress: {suppressed} of 16,384 requests attenuated");
        assert!(suppressed > 0);
    }

    #[test]
    fn a5_clamp_never_shows_a_seventh_change() {
        for hz in [30u64, 60, 120, 240] {
            let dt = 1_000_000 / hz;
            let run = |name: &str, f: &dyn Fn(u64) -> [(StageEmitter, u16); 2]| {
                let mut c = StageStrobeClamp::new();
                let mut out = Vec::new();
                for k in 0..hz * 6 {
                    let mut r = [0u16; 5];
                    for (e, v) in f(k) { r[e as usize] = v; }
                    let sum: u32 = c.resolve(r, k * dt).0.iter().map(|&v| u32::from(v)).sum();
                    out.push((k * dt, sum.min(65535) as u16));
                }
                let w = worst_second(&out);
                println!("{hz} Hz {name}: worst {w} clamped {:?}", c.clamped_frames);
                assert!(w <= 6, "{hz} {name} {w}");
                c.clamped_frames
            };
            use StageEmitter::*;
            run("square", &|k| [(Light, if k / 2 % 2 == 0 { 62_000 } else { 500 }), (Post, 0)]);
            assert!(run("ramp", &|k| [(Light, [0, 6000, 12000, 6000][k as usize % 4]), (Post, 0)]) > 0);
            let opposite = |k: u64| if k / 3 % 2 == 0 { (20_000, 0) } else { (0, 20_000) };
            let two = |k: u64| [(Light, opposite(k).0), (Decal, opposite(k).1)];
            assert_eq!(run("opposite phase", &two), 0, "the sum on the screen is steady");
            run("two emitters", &|k| [(Light, if k % 4 < 2 { 9_000 } else { 0 }), (Decal, if k % 6 < 3 { 9_000 } else { 0 })]);
            run("all five", &|k| [(Material, mix_u64(9, k / 3) as u16 >> 1), (Decal, mix_u64(11, k / 2) as u16 >> 1)]);
            run("bright", &|k| [(Post, if k % 3 == 0 { 65_000 } else { 51_000 }), (Ui, if k % 2 == 0 { 0 } else { 5_000 })]);
            run("noise", &|k| [(Light, mix_u64(3, k) as u16), (Ui, mix_u64(5, k) as u16 >> 2)]);
        }
        // fuzz: any mix of five emitters at uneven frame times
        for seed in 0..400u64 {
            let mut c = StageStrobeClamp::new();
            let (mut now, mut out) = (0u64, Vec::new());
            for k in 0..600u64 {
                let r: [u16; 5] = std::array::from_fn(|e| (mix_u64(seed * 8 + e as u64, k >> (seed & 3)) as u16) >> ((seed >> 2) & 3));
                now += 2_000 + mix_u64(seed, k) % 40_000;
                out.push((now, c.resolve(r, now).0.iter().map(|&v| u32::from(v)).sum::<u32>().min(65535) as u16));
            }
            assert!(worst_second(&out) <= 6, "seed {seed}");
        }
        // three flashes a second are untouched
        let mut c = StageStrobeClamp::new();
        for k in 0..60u64 {
            let v = if (k / 10) % 2 == 0 { 0 } else { 60_000 };
            assert_eq!(c.resolve([v, 0, 0, 0, 0], k * 16_667), ([v, 0, 0, 0, 0], false));
        }
    }

    #[test]
    fn a5_counter_catches_a_slow_sine_of_small_steps() {
        let mut t = FlashTrack32::new();
        let any = (0..120u64).any(|k| {
            let ph = (k as f64) * 5.0 / 60.0 * std::f64::consts::TAU;
            t.push((20_000.0 + 8_192.0 * ph.sin()) as u16, k * 16_667)
        });
        assert!(any, "5 Hz, 0.25 peak to peak");
    }

    /// Fails of a cut whose frame `k` shows `f(k, x, y)`, at 60 frames a second.
    fn lint(frames: u64, f: impl Fn(u64, usize, usize) -> [u8; 3]) -> Option<FlashCutVerdict> {
        let mut linter = FlashCutLinter::new();
        (0..frames).map(|k| linter.push(&frame(|x, y| f(k, x, y)), k * 16_667)).find(|v| v.fails())
    }

    #[test]
    fn o18_cut_linter_counts_changes_a_pixel_and_applies_both_areas() {
        let square = |k: u64, half: u64| if k / half % 2 == 0 { [20u8; 3] } else { [240; 3] };
        // six changes in a second pass, seven fail
        assert_eq!(lint(120, |k, _, _| square(k, 10)), None);
        assert!(lint(120, |k, _, _| square(k, 8)).is_some());
        // four single changes that never come back are two flashes
        assert_eq!(lint(60, |k, _, _| square(k.min(48), 12)), None);
        // a 5 Hz sine of 0.25: no step between two frames is a flash, the cut is
        let sine = |k: u64| {
            let l = 0.31 + 0.125 * (k as f64 * 5.0 / 60.0 * std::f64::consts::TAU).sin();
            let code = SRGB_TO_LIN_Q16.partition_point(|&v| f64::from(v) < l * 65_535.0) as u8;
            [code; 3]
        };
        let step = |k: u64| rgb_to_luma_q16(sine(k)[0], 0, 0).abs_diff(rgb_to_luma_q16(sine(k + 1)[0], 0, 0));
        assert!((0..60).all(|k| step(k) < 6_554));
        assert!(lint(90, |k, _, _| sine(k)).is_some());
        // a slow ramp up is one change
        assert_eq!(lint(60, |k, _, _| [(k * 4) as u8; 3]), None);
        // 64 x 12 px are exactly a quarter of a 10-degree window and pass, one more pixel fails
        let patch = |extra: bool| {
            lint(60, |k, x, y| {
                let inside = (64..128).contains(&x) && (48..60).contains(&y) || extra && (x, y) == (64, 60);
                if inside { square(k, 8) } else { [20; 3] }
            })
        };
        assert_eq!(patch(false), None);
        assert_eq!(patch(true).map(|v| v.general_window), Some(769));
        // equal luminance, into red and out of it: only the red count fails
        let red = lint(60, |k, _, _| if k / 8 % 2 == 0 { [140; 3] } else { [250, 0, 0] }).unwrap();
        assert_eq!(red.general_window, 0);
        assert_eq!(red.red_screen as usize, O18_IMG_W * O18_IMG_H);
        assert_eq!(lint(120, |k, _, _| if k / 10 % 2 == 0 { [140; 3] } else { [250, 0, 0] }), None);
        // two reds of one hue are not a red change
        assert_eq!(lint(60, |k, _, _| if k / 8 % 2 == 0 { [200, 0, 0] } else { [215, 0, 0] }), None);
    }

    #[test]
    fn o18_grating_areas_are_40_percent_still_and_25_percent_moving() {
        let n = O18_IMG_W * O18_IMG_H;
        assert!(!grating_hazard(n * 2 / 5, 0) && grating_hazard(n * 2 / 5 + 1, 0));
        assert!(!grating_hazard(n / 4, n / 4) && grating_hazard(n / 4 + 1, n / 4 + 1));
    }

    #[test]
    fn o18_stripes_that_swing_by_one_pixel_count_with_their_whole_area() {
        let n = O18_IMG_W * O18_IMG_H;
        // 8 px stripes on the top 30% of the screen, moved to the right by `shift`.
        let stripes = |x: usize, y: usize, shift: usize| if 10 * y < 3 * O18_IMG_H && (x + 16 - shift) / 8 % 2 == 0 { [240u8; 3] } else { [18; 3] };
        // They swing by 1 px every half second: two changes a second at most, so no flash rule sees them.
        let swing = |k: u64| (k / 30 % 2) as usize;
        let found = lint(90, |k, x, y| stripes(x, y, swing(k))).expect("swinging stripes over 25% fail");
        assert_eq!((found.general_screen, found.red_screen), (0, 0));
        assert_eq!((found.grating, found.grating_moving), (10_604, 10_604));
        assert!(found.needs_review());
        // Control: the changed pixels alone stay far below the limit.
        let changed = (0..n).filter(|i| stripes(i % O18_IMG_W, i / O18_IMG_W, 0) != stripes(i % O18_IMG_W, i / O18_IMG_W, 1)).count();
        assert_eq!(changed, 1_408);
        assert!(!grating_hazard(10_604, changed));
        // The same stripes at rest pass, also beside a patch that blinks twice a second and does not touch them.
        assert_eq!(lint(120, |_, x, y| stripes(x, y, 0)), None);
        let blink = |k: u64, x: usize, y: usize| if y >= 100 && x < 40 && k / 15 % 2 == 0 { [240; 3] } else { stripes(x, y, 0) };
        assert_eq!(lint(120, blink), None);
        // Stripes on 20% of the screen may swing.
        assert_eq!(lint(120, |k, x, y| if 10 * y < 2 * O18_IMG_H { stripes(x, y, swing(k)) } else { [18; 3] }), None);
        // A smooth flow in one direction, slow enough for the flash rules, fails until a reviewer clears it. Stripes on
        // the whole screen and a flash cannot be cleared.
        let flow = lint(120, |k, x, y| stripes(x, y, (k / 5 % 16) as usize)).expect("a flow over 25% is reported");
        assert!(flow.general_screen == 0 && flow.needs_review());
        let full = lint(2, |_, x, _| stripes(x, 0, 0)).expect("still stripes over 40% fail");
        assert!(!full.needs_review());
        let flash = lint(120, |k, _, _| if k / 8 % 2 == 0 { [20; 3] } else { [240; 3] }).expect("a flash fails");
        assert!(!flash.needs_review());
    }

    #[test]
    fn o18_a_cut_or_a_fade_to_still_stripes_is_no_movement() {
        let stripes = |x: usize, y: usize, shift: usize| if 10 * y < 3 * O18_IMG_H && (x + shift) / 8 % 2 == 0 { [240u8; 3] } else { [18; 3] };
        for from in [0u8, 128, 255] {
            // a hard cut from a flat frame
            assert_eq!(lint(180, |k, x, y| if k < 60 { [from; 3] } else { stripes(x, y, 0) }), None, "cut from {from}");
            // a fade of half a second
            let fade = |k: u64, x: usize, y: usize| {
                let t = k.clamp(60, 90) - 60;
                stripes(x, y, 0).map(|v| ((u64::from(from) * (30 - t) + u64::from(v) * t) / 30) as u8)
            };
            assert_eq!(lint(180, fade), None, "fade from {from}");
        }
        // a cut from still stripes to other still stripes, into red, and one contrast reversal
        for (shift, red) in [(4, false), (8, false), (0, true), (8, true)] {
            let shot = |k: u64, x: usize, y: usize| {
                if k < 60 { return stripes(x, y, 0); }
                let px = stripes(x, y, shift);
                if red && px[0] == 240 { [250, 0, 0] } else { px }
            };
            assert_eq!(lint(180, shot), None, "cut to shift {shift}, red {red}");
        }
        // Control: after the cut the stripes swing as before, and that still fails.
        let moving = lint(180, |k, x, y| if k < 60 { [0; 3] } else { stripes(x, y, (k / 30 % 2) as usize) });
        assert!(moving.is_some_and(|v| v.needs_review()));
    }

    #[test]
    fn o18_an_old_change_does_not_come_back_after_71_minutes() {
        // Two changes of every striped pixel, then a still picture across 2^32 us, one frame a minute.
        let shot = |on: bool| frame(|x, y| if on && 10 * y < 3 * O18_IMG_H && x / 8 % 2 == 0 { [240; 3] } else { [18; 3] });
        let (dark, stripes) = (shot(false), shot(true));
        let mut linter = FlashCutLinter::new();
        for (frame, t) in [(&stripes, 0), (&dark, 250_000), (&stripes, 500_000)] {
            linter.push(frame, t);
        }
        assert!(linter.push(&stripes, 900_000).needs_review(), "a pattern that blinked");
        let mut paused = FlashCutLinter::new();
        for (frame, t) in [(&stripes, 0), (&dark, 250_000), (&stripes, 500_000)] {
            paused.push(frame, t);
        }
        assert!(paused.try_push(&dark, 499_999).is_err());
        assert!(paused.try_push(&[], 510_000).is_err());
        assert_eq!(paused.push(&stripes, (1u64 << 32) + 500_000).grating_moving, 0);

        let red = frame(|_, _| [255, 0, 0]);
        for gap in [999_999, 1_000_000] {
            let mut ending = FlashCutLinter::new();
            for i in 0..7 {
                ending.push(if i % 2 == 0 { &dark } else { &red }, u64::MAX - gap - 1 + i);
            }
            let v = ending.push(&red, u64::MAX);
            let expected = if gap < FLASH_WINDOW_US { O18_WIN_PIXELS } else { 0 };
            assert_eq!((v.general_window, v.red_window), (expected, expected));
        }
        for t in (2_000_000..(1u64 << 32)).step_by(60_000_000) {
            assert_eq!(linter.push(&stripes, t).grating_moving, 0, "at {t}");
        }
        for t in [100_000, 300_000, 600_000, 900_000, 1_400_000] {
            let v = linter.push(&stripes, (1 << 32) + t);
            assert!(!v.fails() && v.grating_moving == 0, "{t} us after the wrap");
        }
    }

    #[test]
    fn o18_accesskit_budget_priority_backpressure_and_grant_exhaustion() {
        let nodes = generate_o18_a11y_nodes();
        let mut s = IncrementalAccessKitSync::new(42, &nodes).unwrap();
        let bytes = s.resident_bytes();
        assert_eq!(bytes - 32_768 + 2_048, AK_DELTA_PEAK);
        println!("AccessKit live tree 32768 B, delta peak {AK_DELTA_PEAK} B, resident {bytes} B");
        let scope = s.scope().unwrap();
        for i in 0..16 { assert!(s.enqueue_announcement(scope, i, i % 2 == 1)); }
        assert!(!s.enqueue_announcement(scope, 17, true));
        assert_eq!(s.resident_bytes(), bytes);
        assert!(s.queue.iter().map(|a| a.msg_hash).eq((1..16).step_by(2).chain((0..16).step_by(2))));
        s.aborted_announcements = u32::MAX - 1;
        let max = A11yScope { grant: u64::MAX, ..scope };
        s.scope = Some(max);
        assert_eq!(s.revoke_grant(), None);
        assert_eq!(s.aborted_announcements, u32::MAX);
        assert!(!s.enqueue_announcement(max, 18, true));
        assert_eq!(s.flush(1_000_000), (0, 0, 0));
        assert_eq!(s.replace_tree(max, &nodes, 0, 1_000_000), Err(A11yTreeError::StaleScope));
        assert!(s.batch().is_none() && s.queue.is_empty());
    }

    #[test]
    fn o18_accesskit_revoke_preempts_pending_names_bounds_focus_and_cached_output() {
        let nodes = generate_o18_a11y_nodes();
        let mut s = IncrementalAccessKitSync::new(42, &nodes).unwrap();
        let old = s.scope().unwrap();
        let foreign = IncrementalAccessKitSync::new(7, &nodes).unwrap().scope().unwrap();
        assert!(!s.update_semantic(foreign, 0, 999, 1));
        assert!(s.update_semantic(old, 1, 99, 1));
        assert_eq!(s.flush(0).0, 1);
        assert!(s.batch().is_some());
        assert!(s.update_semantic(old, 900, 123, 1));
        assert!(s.update_bounds_deadbanded(old, 800, 7, 9, 1));
        assert!(s.set_focus(old, 900));
        assert!(s.enqueue_announcement(old, 8, true));
        let new = s.revoke_grant().unwrap();
        assert!(s.batch().is_none() && s.live.is_empty() && s.queue.is_empty());
        assert_eq!(s.aborted_announcements, 1);
        assert!(!s.update_semantic(new, 900, 123, 1));
        assert_eq!(s.flush(1), (0, 0, 0));
        let current = s.replace_tree(new, &nodes, 0, 1).unwrap();
        assert!(!s.update_semantic(old, 900, 123, 1));
        assert!(!s.update_bounds_deadbanded(new, 800, 7, 9, 2));
        assert!(!s.set_focus(old, 900));
        assert!(s.update_semantic(current, 1, 100, 1));
        assert_eq!(s.flush(AK_BATCH_US - 1).0, 0, "rebind cannot bypass limiter");
        assert_eq!(s.flush(AK_BATCH_US).0, 1);
        let (scope, focus, rows) = s.batch().unwrap();
        assert_eq!((scope, focus, rows[0].node_id), (current, 0, 1));
        assert_eq!(s.flush(1_000_000).0, 0);
    }

    #[test]
    fn o18_accesskit_tree_and_focus_are_atomic_even_for_out_of_order_parents() {
        use A11yTreeError::*;
        let mut nodes = generate_o18_a11y_nodes()[..8].to_vec();
        let mut s = IncrementalAccessKitSync::new(11, &nodes).unwrap();
        let initial = s.scope().unwrap();
        assert!(s.set_focus(initial, 7));
        assert!(!s.set_focus(initial, 8));
        assert_eq!(s.replace_tree(initial, &nodes[..6], 7, 0), Err(InvalidFocus));
        nodes[7].node_id = 1;
        assert_eq!(s.replace_tree(initial, &nodes, 0, 0), Err(DuplicateId));
        nodes[7].node_id = 1001;
        nodes[7].parent = 8;
        assert_eq!(s.replace_tree(initial, &nodes, 0, 0), Err(InvalidParent));
        nodes[7].parent = 1;
        nodes[1].parent = 7;
        assert_eq!(s.replace_tree(initial, &nodes, 0, 0), Err(InvalidParent));
        assert_eq!(s.flush(1).0, 1);
        assert_eq!(s.batch().unwrap().1, 7);
        nodes[7].parent = 0;
        let new = s.replace_tree(initial, &nodes, 7, 1).unwrap();
        assert!(s.batch().is_none());
        assert!(!s.enqueue_announcement(initial, 55, false));
        assert!(s.update_semantic(new, 1, 123, 2));
        assert!(s.set_focus(new, 7));
        assert_eq!(s.flush(1 + AK_BATCH_US).0, 1);
        let (_, focus, rows) = s.batch().unwrap();
        assert_eq!((focus, rows[0].node_id), (1001, 1), "focus retained without duplicate");
    }

    #[test]
    fn o18_accesskit_under_permanent_pressure_every_eligible_node_makes_progress() {
        let nodes = generate_o18_a11y_nodes();
        let mut s = IncrementalAccessKitSync::new(2, &nodes).unwrap();
        let scope = s.scope().unwrap();
        let mut seen = [false; O18_A11Y_NODES];
        for i in 512..1024 {
            assert!(s.update_bounds_deadbanded(scope, i, nodes[i].x_px + 1, nodes[i].y_px, 0));
        }
        assert!(s.update_semantic(scope, 900, 88, 7));
        for k in 0..O18_A11Y_NODES.div_ceil(7) {
            for i in 0..512 { assert!(s.update_semantic(scope, i, k as u32, 9)); }
            let focus = 1 + k as u16 % 2;
            assert!(s.set_focus(scope, focus));
            let (n, _, _) = s.flush(100_000 + k as u64 * AK_BATCH_US);
            assert_eq!(n, 16);
            let (_, id, batch) = s.batch().unwrap();
            assert_eq!((id, batch[0].node_id), (u32::from(focus), id));
            let mut in_bounds = false;
            for (pos, row) in batch.iter().enumerate() {
                assert!(!batch[..pos].iter().any(|p| p.node_id == row.node_id));
                let i = row.node_id as usize;
                if row.state_bits == 1 { in_bounds = true; } else { assert!(!in_bounds); }
                if i == 900 { assert_eq!(row.name_hash, 88); }
                if i >= 512 { assert_eq!(row.x_px, nodes[i].x_px + 1); }
                seen[i] = true;
            }
        }
        assert!(seen.into_iter().all(|v| v));
    }

    #[test]
    fn o18_accesskit_exact_microsecond_deadlines_rebase_at_wrap_and_after_sleep() {
        let nodes = generate_o18_a11y_nodes();
        for start in [999, (1 << 32) - 10_001, (1 << 41) + 999, u64::MAX - 200_001] {
            let mut s = IncrementalAccessKitSync::new(55, &nodes).unwrap();
            let scope = s.scope().unwrap();
            assert!(s.update_semantic(scope, 0, 88, 1));
            assert!(s.update_semantic(scope, 1, 99, 1));
            assert_eq!(s.flush(start).0, 2);
            assert!(s.update_bounds_deadbanded(scope, 0, i16::MIN, 0, start + 1));
            assert!(s.update_bounds_deadbanded(scope, 1, nodes[1].x_px + 1, 0, start + 2));
            assert!(!s.update_bounds_deadbanded(scope, 1, 0, 0, start));
            assert_eq!(s.flush(start + 99_999).0, 0);
            assert_eq!(s.flush(start + 100_000).0, 1);
            assert_eq!(s.batch().unwrap().2[0].node_id, 0);
            assert_eq!(s.flush(start + 100_000 + AK_BATCH_US).0, 1);
            assert_eq!(s.batch().unwrap().2[0].node_id, 1);
        }
    }

    #[test]
    fn a5_accesskit_cadence() {
        let nodes = generate_o18_a11y_nodes();
        assert_eq!(IncrementalAccessKitSync::new(1, &vec![nodes[0]; 1_025]).err(), Some(TooManyA11yNodes(1_025)));
        let mut ak = IncrementalAccessKitSync::new(1, &nodes).unwrap();
        let scope = ak.scope().unwrap();
        assert!(ak.update_semantic(scope, 7, 1, 1));
        assert_eq!(ak.replace_tree(scope, &vec![nodes[0]; 1_025], 0, 0), Err(TooManyA11yNodes(1_025)));
        assert_eq!(ak.live.len(), 1_024);
        assert!(ak.enqueue_announcement(scope, 1, false));
        ak.replace_tree(scope, &nodes[..40], 0, 0).unwrap();
        assert_eq!(ak.live.len(), 40);
        let (patches, delivered, _) = ak.flush(1_000_000);
        assert_eq!((patches, delivered), (0, 1), "the caller sends the new tree whole");
        // one node moving 2 px a frame for a second: 10 updates, then its last position
        let mut ak = IncrementalAccessKitSync::new(1, &nodes).unwrap();
        let scope = ak.scope().unwrap();
        let (mut sent, mut t) = (0, 1_000_000u64);
        for k in 0..60i16 {
            assert!(ak.update_bounds_deadbanded(scope, 3, nodes[3].x_px + 2 * k, nodes[3].y_px, t));
            sent += ak.flush(t).0;
            t += 16_667;
        }
        println!("moving node: {sent} updates");
        assert!((8..=10).contains(&sent));
        for _ in 0..30 {
            ak.flush(t);
            t += 16_667;
        }
        assert_eq!(ak.committed_xy[3][0], nodes[3].x_px + 118);
        // settles 1 px off: corrected once, 100 ms after it stopped
        assert!(ak.update_bounds_deadbanded(scope, 3, nodes[3].x_px + 119, nodes[3].y_px, t));
        assert_eq!(ak.flush(t + 99_000).0, 0);
        assert_eq!(ak.flush(t + 101_000).0, 1);
        // 200 semantic changes and a focus change: focus first, 16 a batch, all out in 13 batches
        t += 1_000_000;
        for k in 0..200 { assert!(ak.update_semantic(scope, 300 + k, k as u32, 9)); }
        assert!(ak.set_focus(scope, 900));
        let (mut batches, mut total) = (0, 0);
        for k in 0..60u64 {
            let n = ak.flush(t + k * 16_667).0;
            assert!(n <= 16);
            if batches == 0 { assert_eq!(ak.patches_out[0].node_id, 900); }
            batches += usize::from(n > 0);
            total += n;
        }
        assert_eq!((batches, total), (13, 201));
        // 400 nodes moving for ever: nobody waits more than 400 / 16 batches
        let mut ak = IncrementalAccessKitSync::new(1, &nodes).unwrap();
        let scope = ak.scope().unwrap();
        let mut last = [0u64; 400];
        let mut worst = 0;
        for k in 0..1_200u64 {
            let t = 10_000_000 + k * 16_667;
            for i in 0..400usize { assert!(ak.update_bounds_deadbanded(scope, i, (k * 2 % 30_000) as i16, 0, t)); }
            ak.flush(t);
            for p in &ak.patches_out { let i = p.node_id as usize; worst = worst.max(k - last[i]); last[i] = k; }
        }
        println!("400 moving nodes: longest wait {worst} frames");
        assert!(worst <= 130 && last.iter().all(|&l| 1_200 - l <= 130));
    }

    #[test]
    fn final_track_wrap_is_only_ever_strict() {
        // Compare with an exact u64 oracle across the 2^32 us wrap and over long gaps.
        struct Ref { t: Vec<u64>, lo: u16, hi: u16, dir: i8 }
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
        let (mut same, mut strict) = (0u64, 0u64);
        for start in [0u64, (1 << 32) - 3_000_000, 5_000_000_000] {
            let mut now = start;
            let mut t = FlashTrack32::new();
            t.push(1_000, now);
            let mut r = Ref { t: vec![], lo: 1_000, hi: 1_000, dir: 0 };
            for k in 0..200_000u64 {
                now += if rnd() % 1_000 == 0 { 4_294_000_000 + rnd() % 2_000_000 } else { 16_667 * (1 + rnd() % 14) };
                let l = if k % 2 == 0 { 60_000 } else { 1_000 };
                let over = t.push(l, now);
                let n = r.t.len();
                let want = n >= 6 && now - r.t[n - 6] < 1_000_000;
                r.t.push(now);
                r.dir = if l > r.hi { 1 } else { -1 };
                (r.lo, r.hi) = (l, l);
                assert!(over || !want, "missed at {now}");
                if over == want { same += 1 } else { strict += 1 }
            }
        }
        println!("same {same} strict-only {strict}");
        assert!(same > 590_000);
    }
}
