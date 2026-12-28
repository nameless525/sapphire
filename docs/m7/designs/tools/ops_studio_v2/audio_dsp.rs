// OpsStudioCore v2 — Interactive Audio, Spatialization, Foley & Music Kernels (O6–O9)
// Exclusive submodule for designs/tools/ops_studio_core_v2.rs (std-only, zero FMA, zero libm).
// Zero steady-state heap allocations inside timed v2 loops.

use crate::{
    black_box_u64, blake3_hash64, det_isqrt_u64, measure_pair_us, mix_u64, reduction_pct,
    KernelReport, SplitMix64,
};
use std::cmp::Reverse;
use std::mem::{align_of, size_of, size_of_val};

// ============================================================================
// Pure-Rust Zero-libm / Zero-FMA Deterministic Math Primitives
// ============================================================================

const PI_F32: f32 = 3.14159265358979323846;
const TWO_PI_F32: f32 = 6.28318530717958647692;
const INV_HALF_PI_F32: f32 = 0.63661977236758134308;
const HALF_PI_HI_F32: f32 = 1.5707963705062866;
const HALF_PI_LO_F32: f32 = -4.371139000186243e-8;

/// Deterministic alternating Nyquist anti-denormal offset (±2^-60 = ±8.6736e-19, -361 dBFS).
/// Prevents x86-64 subnormal microcode stalls while remaining bit-exact across ARM64 & x86-64
/// without FTZ/DAZ.
const ANTI_DENORMAL_EPS: f32 = 8.673617379884035e-19;
const MIN_NORMAL_F32: f32 = 1.1754944e-38;

/// Exact Gazsi / de Soras M=7 Order-15 polyphase half-band allpass coefficients
/// (fp = 11 kHz, fs = 13 kHz @ 48 kHz; stopband <= -88.03 dB on 13..24 kHz).
const HIIR_M7_EVEN: [f32; 4] = [0.05066114, 0.35907501, 0.69161403, 0.94151294];
const HIIR_M7_ODD: [f32; 3] = [0.18427657, 0.53548074, 0.82392544];

/// Precomputed 64-sample raised-cosine micro-fade table in Q15 (0.5 * (1 + cos(pi * i / 64))).
/// Stored in .rodata (128 B); guarantees zero clicks on voice steals & virtual->physical handoffs.
const COS_FADE_64_Q15: [i16; 64] = [
    32767, 32747, 32688, 32590, 32452, 32276, 32062, 31809, 31520, 31194, 30832, 30436, 30006,
    29543, 29048, 28523, 27968, 27386, 26777, 26143, 25486, 24806, 24107, 23388, 22653, 21903,
    21139, 20364, 19580, 18787, 17989, 17187, 16384, 15580, 14778, 13980, 13187, 12403, 11628,
    10864, 10114, 9379, 8660, 7961, 7281, 6624, 5990, 5381, 4799, 4244, 3719, 3224, 2761, 2331,
    1935, 1573, 1247, 958, 705, 491, 315, 177, 79, 20,
];

#[inline]
fn det_abs_f32(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7fff_ffff)
}

#[inline]
fn det_min_f32(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

#[inline]
fn det_max_f32(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

#[inline]
fn det_clamp_f32(x: f32, lo: f32, hi: f32) -> f32 {
    det_min_f32(det_max_f32(x, lo), hi)
}

#[inline]
fn det_round_i32(x: f32) -> i32 {
    if x >= 0.0 {
        (x + 0.5) as i32
    } else {
        (x - 0.5) as i32
    }
}

#[inline]
fn canon_f32_bits(x: f32) -> u32 {
    if x == 0.0 {
        0
    } else {
        x.to_bits()
    }
}

/// Pure-Rust zero-libm IEEE-754 square root (bit seed + 4 Newton iterations, < 0.5 ULP).
#[inline]
fn det_sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits(0x1fc0_0000u32.wrapping_add(x.to_bits() >> 1));
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y
}

/// Pure-Rust zero-libm, zero-FMA Cody-Waite quarter-period minimax sin/cos (< 1 ULP).
#[inline]
fn det_sin_cos_f32(x: f32) -> (f32, f32) {
    let q = det_round_i32(x * INV_HALF_PI_F32);
    let qf = q as f32;
    let r = (x - qf * HALF_PI_HI_F32) - qf * HALF_PI_LO_F32;
    let r2 = r * r;

    // Degree-9 odd minimax for sin(r) on [-pi/4, pi/4]
    let s_poly = r
        * (1.0
            + r2 * (-1.6666667e-1
                + r2 * (8.333333e-3 + r2 * (-1.984127e-4 + r2 * 2.755732e-6))));
    // Degree-8 even minimax for cos(r) on [-pi/4, pi/4]
    let c_poly = 1.0
        + r2 * (-0.5 + r2 * (4.1666668e-2 + r2 * (-1.3888889e-3 + r2 * 2.4801587e-5)));

    match q & 3 {
        0 => (s_poly, c_poly),
        1 => (c_poly, -s_poly),
        2 => (-s_poly, -c_poly),
        _ => (-c_poly, s_poly),
    }
}

/// Pure-Rust zero-libm tan(x) on [0.0, 1.48] for Cytomic TPT-SVF cutoff warping.
#[inline]
fn det_tan_half_pi_f32(x: f32) -> f32 {
    let xc = det_clamp_f32(x, 0.0, 1.48);
    let (s, c) = det_sin_cos_f32(xc);
    s / c
}

/// Pure-Rust zero-libm Padé [3/2] tanh waveshaper (exact clamping on [-3, 3]).
#[inline]
fn det_tanh_pade_f32(x: f32) -> f32 {
    let xc = det_clamp_f32(x, -3.0, 3.0);
    let x2 = xc * xc;
    (xc * (27.0 + x2)) / (27.0 + 9.0 * x2)
}

#[inline]
fn det_f32_01(rng: &mut SplitMix64) -> f32 {
    ((rng.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
}

// ============================================================================
// Locked ABI Data Layouts & Compile-Time Proofs (O6–O9)
// ============================================================================

/// O6: Compact 32 B audio command.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedCtxCmd32 {
    pub sample_time: u64,
    pub occurrence_id: u64,
    pub emitter_id: u16,
    pub priority_q16: u16,
    pub opcode: u8, // 0 = Start, 1 = Stop, 2 = Revoke, 3 = Param
    pub phase: u8,
    pub bus_id: u8,
    pub flags: u8,
    pub gain_q15: i16,
    pub pitch_q12: u16,
    pub param_a: u16,
    pub param_b: u16,
}

/// O6: Off-callback virtual-voice descriptor (32 B exact, 1,024 emitters; the emitter is the index).
/// The playhead is not advanced while nothing changes: it follows from the sample it was last set at.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VirtualVoice32 {
    pub start_sample: u64, // absolute sample at which the playhead was `start_cursor + start_frac_q16 / 65,536`
    pub start_cursor: u32,
    pub loop_len: u32,
    pub pitch_q16: u32,
    pub born: u32, // low 32 bits of the sample the voice started at, for "older first"
    pub score_q15: u16,
    pub gain_q15: u16, // the score it was last heard with
    pub start_frac_q16: u16,
    pub phys_slot: u8, // 0xff = none
    pub state: u8,     // bits 0-1: 0 = idle, 1 = virtual, 2 = physical; bit 2 = one-shot; bits 3-7 zero
}

/// O6: Clickless 64-sample raised-cosine steal-tail slot (16 B exact; 4 slots = 64 B).
/// The victim's last output sample and its quadrature give amplitude and phase together.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StealTail16 {
    pub start_sample: f32,
    pub quadrature: f32,
    pub phase_inc: f32,
    pub rem_samples: u16,
    pub active: u8,
    pub delay: u8, // samples of this quantum before the tail starts
}

/// O6: New cues that found no free fade slot, best first, as rows of the command pool (48 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StealWait48 {
    pub rows: [u16; 20],
    pub count: u32,
    pub zero: u32,
}

/// O6: One 256-sample bucket of `TimingWheel64`: a run of the sorted `u16` index array (8 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BucketHead8 {
    pub start: u32,
    pub len: u16,
    pub epoch: u16, // sample_time >> 14
}

/// O6: Van Herk / Gil-Werman O(1) 96-sample sliding-window limiter minimum (392 B exact).
/// M6 keeps a run of up to 97 (index, gain) pairs of 16 B = 1,552 B.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VanHerkLimiter392 {
    pub suffix_min: [f32; 96], // raw samples of this block below the cursor, suffix minima of the last above
    pub prefix_min: f32,
    pub cursor: u32,
}

/// O6: Exact 1-bank 2^46 fixed-point running sum with lo_count fallback (24 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RollingSumQ46 {
    pub hi_acc: u64,
    pub lo_sum: f64,
    pub lo_count: u8,
    pub pad: [u8; 7],
}

/// O7: Active-bus-gated SoA-8 Cytomic TPT-SVF bank (224 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SvfSoA8 {
    pub ic1eq: [f32; 8],
    pub ic2eq: [f32; 8],
    pub a1: [f32; 8],
    pub a2: [f32; 8],
    pub a3: [f32; 8],
    pub g: [f32; 8],
    pub dg: [f32; 8],
}

/// O7: 2-channel M=7 Order-15 polyphase HIIR interpolator for < 8 kHz FormantSynth (80 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HiirM7Interp80 {
    pub state_l: [f32; 10],
    pub state_r: [f32; 10],
}

/// O7: 4-channel 1st-Order Ambisonics (FOA W,X,Y,Z) shared 16-tap binaural HRTF (256 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FoaHrtf256 {
    pub sh_hist: [[f32; 16]; 4],
}

/// O7: Stackless flat zero-libm SoundPatch procedural DSP bytecode VM (128 B/voice exact).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SoundPatchVm128 {
    pub phase: [f32; 4],
    pub freq_inc: [f32; 4],
    pub env: [f32; 4],
    pub svf_ic1: [f32; 2],
    pub svf_ic2: [f32; 2],
    pub regs: [f32; 8],
    pub rng_state: u32,
    pub op_count: u16,
    pub active: u8,
    pub pad: u8,
    pub code: [u16; 12],
}

/// O8: 4 B Pareto acoustic path entry. All-zero bytes are an invalid path.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortalPath32 {
    pub dist_q2: u8,        // 0..=254 => 0.00..63.50 m, 255 = unreachable
    pub loss_db_q1: u8,     // 0..=254 => 0.0..127.0 dB, 255 = unreachable
    pub hops_and_flags: u8, // bits 0-1 hops, 2 open_direct, 3 valid, 4-7 exit_portal
    pub path_id: u8,        // bits 0-3 dst room, bit 7 Pareto slot
}

/// O8: Active BS3 cross-realm acoustic link (24 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bs3PortalLink24 {
    pub entry_plane: u8,
    pub exit_plane: u8,
    pub entry_room: u8,
    pub exit_room: u8,
    pub open_q8: u8,
    pub loss_db_q1: u8,
    pub exit_portal: u8,
    pub flags: u8,
    pub rot_s3: u32,
    pub entry_pos_q2: [i16; 3],
    pub exit_pos_q2: [i16; 3],
}

/// O8: Top-2 Pareto acoustic cache, byte-identical in OpsStudio O8, WorldRender G7/G13 and WorldSim W16.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct PortalAcousticCacheV2 {
    pub icell_id: u32,
    pub sound_portal_rev: u32,
    pub flags: u32, // bits 0-15 dirty rooms. O8 owns bits 16-31 while rebuilding/querying its private copy.
    pub bs3_link_count: u32,
    pub pairs: [[[PortalPath32; 2]; 16]; 16],
    pub bs3_links: [Bs3PortalLink24; 8],
}
const _: () = {
    assert!(size_of::<PortalPath32>() == 4);
    assert!(size_of::<Bs3PortalLink24>() == 24);
    assert!(size_of::<PortalAcousticCacheV2>() == 2256);
    assert!(std::mem::align_of::<PortalAcousticCacheV2>() == 16);
    assert!(std::mem::offset_of!(PortalAcousticCacheV2, pairs) == 16);
    assert!(std::mem::offset_of!(PortalAcousticCacheV2, bs3_links) == 2064);
    assert!(std::mem::offset_of!(Bs3PortalLink24, rot_s3) == 8);
    assert!(std::mem::offset_of!(Bs3PortalLink24, entry_pos_q2) == 12);
    assert!(std::mem::offset_of!(Bs3PortalLink24, exit_pos_q2) == 18);
};

/// Smallest-Three decode to Q14 row-major rotation, integer only. Component order x, y, z, w.
pub fn rot_s3_to_q14(packed: u32) -> [[i32; 3]; 3] {
    const K_Q30: i64 = 742_180; // round(2^30 / (sqrt(2) * 1023))
    let largest = (packed >> 30) as usize;
    let mut q = [0i64; 4];
    let mut sum = 0i64;
    let mut shift = 20u32;
    for i in 0..4 {
        if i == largest {
            continue;
        }
        q[i] = (2 * i64::from((packed >> shift) & 0x3ff) - 1023) * K_Q30;
        sum += q[i] * q[i];
        shift = shift.saturating_sub(10);
    }
    q[largest] = det_isqrt_u64(((1i64 << 60) - sum).max(0) as u64) as i64;
    let m = |a: i64, b: i64| (a * b) >> 29; // 2ab in Q30
    let [x, y, z, w] = q;
    let one = 1i64 << 30;
    let r = [
        [one - m(y, y) - m(z, z), m(x, y) - m(z, w), m(x, z) + m(y, w)],
        [m(x, y) + m(z, w), one - m(x, x) - m(z, z), m(y, z) - m(x, w)],
        [m(x, z) - m(y, w), m(y, z) + m(x, w), one - m(x, x) - m(y, y)],
    ];
    r.map(|row| row.map(|v| ((v + (1 << 15)) >> 16) as i32))
}

/// O8: Score v4.1 exact rational Bresenham musical clock (32 B exact, zero drift).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ScoreClock32 {
    pub sample_pos: u64,
    pub phase_num: u64,
    pub samples_per_pulse_q: u32,
    pub phase_rem: u32,
    pub phase_den: u32,
    pub pulse_idx: u32,
}

/// O8: Independent live-clock pause-immune ST8 Menu TTS formant voice (128 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LiveMenuTtsVoice128 {
    pub live_clock_samples: u64,
    pub f_ic1: [f32; 3],
    pub f_ic2: [f32; 3],
    pub f_g: [f32; 3],
    pub f_k: [f32; 3],
    pub glottal_phase: f32,
    pub pitch_inc: f32,
    pub env: f32,
    pub phoneme_samples_rem: u32,
    pub phoneme_ring: [u8; 32],
    pub ring_head: u8,
    pub ring_tail: u8,
    pub active: u8,
    pub pad: [u8; 21],
}

/// O9: Direct-mapped 2 KiB L1 spatial Foley coalescer bucket (8 B exact; 256 slots = 2,048 B).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FoleyBucket8 {
    pub key_hash32: u32,
    pub last_tick: u16,
    pub loudness_q8: u8,
    pub count: u8,
}

/// O9: Predictive TTD SPSC streaming prefetch slot (16 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PrefetchSlot16 {
    pub stream_id: u16,
    pub pitch_q12: u16, // Hard-clamped <= 5062 (1.2358x) for real-time streams
    pub cursor_blk: u32,
    pub target_blk: u32,
    pub ttd_quanta: u16,
    pub avail_frames: u16,
}

/// O9: Compact physics Foley contact input record (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoleyContact16 {
    pub pos_q4: [i16; 3],
    pub vel_n_q8: i16,
    pub impulse_q8: u16,
    pub mat_pair: u16,     // low byte (mat_a << 4) | mat_b with a <= b, high byte 0
    pub anchor_id: u8,
    pub flags: u8,         // bits 0-3 event kind, bits 4-7 plane_slot
    pub fragment_key: u16, // rank of the public fragment key inside this tick
}

impl FoleyContact16 {
    /// Exact coalescing key: plane_slot, event kind, material pair, 2 m cell on x, y and z (49 bits).
    #[inline]
    fn key(&self) -> u64 {
        let cell = |v: i16| ((v >> 5) as u16 as u64) & 0x7ff;
        u64::from(self.flags)
            | u64::from(self.mat_pair & 0xff) << 8
            | cell(self.pos_q4[0]) << 16
            | cell(self.pos_q4[1]) << 27
            | cell(self.pos_q4[2]) << 38
    }

    /// Louder first, then the lower fragment key: never arrival order.
    #[inline]
    fn before(&self, o: &Self) -> bool {
        (self.impulse_q8, o.fragment_key) > (o.impulse_q8, self.fragment_key)
    }
}

// Compile-time ABI size & alignment proofs
const _: () = assert!(size_of::<SharedCtxCmd32>() == 32 && align_of::<SharedCtxCmd32>() == 8);
const _: () = assert!(size_of::<VirtualVoice32>() == 32 && align_of::<VirtualVoice32>() == 8);
const _: () = assert!(size_of::<StealTail16>() == 16 && align_of::<StealTail16>() == 4);
const _: () = assert!(size_of::<StealWait48>() == 48 && align_of::<StealWait48>() == 4);
const _: () = assert!(size_of::<BucketHead8>() == 8 && align_of::<BucketHead8>() == 4);
const _: () = assert!(size_of::<VanHerkLimiter392>() == 392 && align_of::<VanHerkLimiter392>() == 4);
const _: () = assert!(size_of::<RollingSumQ46>() == 24 && align_of::<RollingSumQ46>() == 8);
const _: () = assert!(size_of::<SvfSoA8>() == 224 && align_of::<SvfSoA8>() == 4);
const _: () = assert!(size_of::<HiirM7Interp80>() == 80 && align_of::<HiirM7Interp80>() == 4);
const _: () = assert!(size_of::<FoaHrtf256>() == 256 && align_of::<FoaHrtf256>() == 4);
const _: () = assert!(size_of::<SoundPatchVm128>() == 128 && align_of::<SoundPatchVm128>() == 4);
const _: () = assert!(size_of::<PortalPath32>() == 4 && align_of::<PortalPath32>() == 1);
const _: () = assert!(size_of::<Bs3PortalLink24>() == 24 && align_of::<Bs3PortalLink24>() == 4);
const _: () = assert!(size_of::<PortalAcousticCacheV2>() == 2256);
const _: () = assert!(size_of::<ScoreClock32>() == 32 && align_of::<ScoreClock32>() == 8);
const _: () = assert!(size_of::<LiveMenuTtsVoice128>() == 128 && align_of::<LiveMenuTtsVoice128>() == 8);
const _: () = assert!(size_of::<FoleyBucket8>() == 8 && align_of::<FoleyBucket8>() == 4);
const _: () = assert!(size_of::<PrefetchSlot16>() == 16 && align_of::<PrefetchSlot16>() == 4);
const _: () = assert!(size_of::<FoleyContact16>() == 16 && align_of::<FoleyContact16>() == 4);

pub fn check_abi_layouts() {
    assert_eq!(size_of::<SharedCtxCmd32>(), 32);
    assert_eq!(size_of::<VirtualVoice32>(), 32);
    assert_eq!(size_of::<StealTail16>(), 16);
    assert_eq!(size_of::<StealWait48>(), 48);
    assert_eq!(size_of::<BucketHead8>(), 8);
    assert_eq!(size_of::<VanHerkLimiter392>(), 392);
    assert_eq!(size_of::<SvfSoA8>(), 224);
    assert_eq!(size_of::<HiirM7Interp80>(), 80);
    assert_eq!(size_of::<FoaHrtf256>(), 256);
    assert_eq!(size_of::<SoundPatchVm128>(), 128);
    assert_eq!(size_of::<PortalPath32>(), 4);
    assert_eq!(size_of::<Bs3PortalLink24>(), 24);
    assert_eq!(size_of::<PortalAcousticCacheV2>(), 2256);
    assert_eq!(size_of::<ScoreClock32>(), 32);
    assert_eq!(size_of::<LiveMenuTtsVoice128>(), 128);
    assert_eq!(size_of::<FoleyBucket8>(), 8);
    assert_eq!(size_of::<PrefetchSlot16>(), 16);
}

// ============================================================================
// KERNEL O6: 64-Bucket Timing Wheel and Urgent Lane + 1,024-Emitter Virtual Voices +
//            64-Sample Cosine Steal-Tail + 392 B Van Herk O(1) Limiter
// ============================================================================

const O6_QUANTA: usize = 16;
const O6_QUANTUM_SAMPLES: usize = 256;
const O6_TOTAL_SAMPLES: usize = O6_QUANTA * O6_QUANTUM_SAMPLES; // 4,096
const O6_EMITTERS: usize = 1024;
const O6_PHYS_SLOTS: usize = 24;
const O6_LIMITER_W: usize = 96;
const O6_DEMOTE_SCORE: u16 = 65; // -54 dB in Q15 amplitude
const O6_PROMOTE_SCORE: u16 = 130; // -48 dB in Q15 amplitude (6 dB hysteresis)
const O6_HYSTERESIS: u16 = O6_PROMOTE_SCORE - O6_DEMOTE_SCORE; // margin of a swap
/// First sample. Bucket 60, so the run crosses the end of the wheel and of the u16 epoch.
const O6_T0: u64 = (1 << 30) - 1_024;
const O6_POOL_ROWS: usize = 2_600; // the smaller of the two D19 command pools
const O6_LOOP_LEN: u32 = 48_000;
const O6_TONE_CYCLES: u64 = 458; // about 458 Hz at 1x
/// A tone moves at most 0.075 of its amplitude a sample at 1.25x and the fade at most 0.025.
const O6_MAX_TAIL_STEP: f32 = 0.1;
const NO_ROW: u16 = u16::MAX;
// SharedCtxCmd32 flags. The last two belong to the pool: `accept` refuses a row that brings them.
const CMD_URGENT: u8 = 1;
const CMD_CUE: u8 = 2; // a Start that asks for a physical voice; priority_q16 is its score
const CMD_ONE_SHOT: u8 = 4; // it ends instead of going virtual
const CMD_WAITING: u8 = 8;
const CMD_PLAYED: u8 = 16;
const CMD_LAST_OPCODE: u8 = 3; // Param
// VirtualVoice32 states
const IDLE: u8 = 0;
const VIRTUAL: u8 = 1;
const PHYSICAL: u8 = 2;
const ONE_SHOT: u8 = 4;
const Q46_SCALE: f64 = 70_368_744_177_664.0; // 2^46
const Q46_INV_SCALE: f64 = 1.0 / Q46_SCALE; // 2^-46
const Q46_HI_MIN_VAL: f64 = 1.0 / 8_388_608.0; // 2^-23 (D11:68 exact f32 LSB >= 2^-46 cutoff)

impl VanHerkLimiter392 {
    fn new() -> Self {
        Self {
            suffix_min: [1.0; O6_LIMITER_W],
            prefix_min: 1.0,
            cursor: 0,
        }
    }

    /// O(1) amortized exact Gil-Werman / Van Herk sliding-window min over W = 96 samples.
    /// Slots `idx..` of `suffix_min` hold the suffix minima of the previous block and slots `..idx` the raw
    /// samples of this one, so `min(prefix_min, suffix_min[idx])` covers the window `[n-W+1 ..= n]` once slot
    /// `idx` holds the minimum of what follows it.
    #[inline]
    fn push_and_min(&mut self, x: f32) -> (f32, u64) {
        let idx = self.cursor as usize;
        let mut work = 2u64;
        if idx == 0 {
            // The whole raw block is in place: turn each slot into the minimum of the slots after it.
            let mut acc = f32::INFINITY;
            for slot in self.suffix_min.iter_mut().rev() {
                let raw = *slot;
                *slot = acc;
                acc = det_min_f32(acc, raw);
            }
            self.prefix_min = x;
            work += O6_LIMITER_W as u64;
        } else {
            self.prefix_min = det_min_f32(self.prefix_min, x);
        }
        let out = det_min_f32(self.prefix_min, self.suffix_min[idx]);
        self.suffix_min[idx] = x;
        self.cursor = if idx + 1 == O6_LIMITER_W { 0 } else { idx as u32 + 1 };
        (out, work)
    }
}

impl RollingSumQ46 {
    fn new() -> Self {
        Self {
            hi_acc: (O6_LIMITER_W as u64) << 46,
            lo_sum: O6_LIMITER_W as f64,
            lo_count: 0,
            pad: [0; 7],
        }
    }

    /// 1-bank 2^46 fixed-point running sum with exact canonical resum() fallback when lo_count > 0.
    /// Any f32 >= 2^-23 has its lowest significand bit >= 2^-46, so (v * 2^46) is an exact integer;
    /// any 0 < v < 2^-23 increments lo_count and triggers canonical ordered f64 resum() (0-ULP exact!).
    #[inline]
    fn step(&mut self, old_v: f64, new_v: f64, ring: &[f32; O6_LIMITER_W], head: usize) -> (f64, u64) {
        let old_lo = old_v > 0.0 && old_v < Q46_HI_MIN_VAL;
        let new_lo = new_v > 0.0 && new_v < Q46_HI_MIN_VAL;
        if old_lo {
            self.lo_count = self.lo_count.saturating_sub(1);
        } else {
            let old_q = (old_v * Q46_SCALE) as u64;
            self.hi_acc = self.hi_acc.wrapping_sub(old_q);
        }
        if new_lo {
            self.lo_count = self.lo_count.saturating_add(1);
        } else {
            let new_q = (new_v * Q46_SCALE) as u64;
            self.hi_acc = self.hi_acc.wrapping_add(new_q);
        }
        if self.lo_count == 0 {
            let exact = (self.hi_acc as f64) * Q46_INV_SCALE;
            self.lo_sum = exact;
            (exact, 2)
        } else {
            // Exact canonical-order resum matching M6 ordered f64 window sum bit-for-bit.
            let mut sum = 0.0f64;
            let mut idx = head;
            for _ in 0..O6_LIMITER_W {
                sum += f64::from(ring[idx]);
                idx += 1;
                if idx == O6_LIMITER_W {
                    idx = 0;
                }
            }
            self.lo_sum = sum;
            (sum, O6_LIMITER_W as u64)
        }
    }
}

struct O6Workload {
    cmds: Vec<SharedCtxCmd32>,
    urgent_cmds: Vec<SharedCtxCmd32>,
    initial_voices: Vec<VirtualVoice32>,
    dirty_per_q: Vec<Vec<(u16, u16)>>, // (emitter, new score), about 48 a quantum
    pitch_per_q: Vec<Vec<(u16, u32)>>, // (emitter, new pitch), 8 a quantum
    limiter_gains: Vec<f32>,           // 4,096 samples
}

fn o6_cmd(sample_time: u64, occurrence_id: u64, emitter_id: u16, priority_q16: u16, opcode: u8, flags: u8) -> SharedCtxCmd32 {
    SharedCtxCmd32 {
        sample_time,
        occurrence_id,
        emitter_id,
        priority_q16,
        opcode,
        phase: 0,
        bus_id: 0,
        flags,
        gain_q15: 20_000,
        pitch_q12: 4096,
        param_a: 0,
        param_b: 0,
    }
}

fn build_o6_workload() -> O6Workload {
    let mut rng = SplitMix64::new(0x0606_5A99_410E_0001);
    // 1,536 scheduled commands across 16 quanta + 24 cues at one sample + 32 urgent stops/revokes
    let mut cmds = Vec::with_capacity(1560);
    for i in 0..1536usize {
        let q = i % O6_QUANTA;
        let offset = (rng.next_u32() as usize) % O6_QUANTUM_SAMPLES;
        let sample_time = (q * O6_QUANTUM_SAMPLES + offset) as u64;
        // Quantum 3 chronological-merge witnesses:
        // - i == 3 is an explicit normal Start at sample 768 (must execute BEFORE urgent Stop at 800 & 1020!)
        // - remaining quantum 3 starts sit at >= 801 so urgent Stop at sample 800 preempts them
        let st = if i == 3 {
            768
        } else if q == 3 && sample_time <= 800 {
            801 + (i as u64 & 63)
        } else {
            sample_time
        };
        let op = if i != 3 && (i & 7) == 0 { 3 } else { 0 };
        let (emitter, priority) = ((rng.next_u32() as u16) % (O6_EMITTERS as u16), (rng.next_u32() as u16) & 0x0fff);
        cmds.push(o6_cmd(O6_T0 + st, 1000 + i as u64, emitter, priority, op, 0));
    }
    // 24 looping cues, each louder than every playing voice, all at one sample of quantum 8
    for i in 0..O6_PHYS_SLOTS as u16 {
        let at = O6_T0 + 8 * O6_QUANTUM_SAMPLES as u64 + 40;
        cmds.push(o6_cmd(at, 50_000 + u64::from(i), 900 + i, 5_000 + (i * 7) % 24 * 11, 0, CMD_CUE));
    }

    let mut urgent_cmds = Vec::with_capacity(32);
    // Explicit priority witness #1: urgent Stop at sample 800 (quantum 3, offset 32)
    urgent_cmds.push(o6_cmd(O6_T0 + 800, 99_999, 7, 65_000, 1, CMD_URGENT));
    // Explicit priority witness #2: urgent Stop at sample 1020 (quantum 3, offset 252)
    // MUST NOT overtake normal Start at sample 768 (D19:244 chronological invariant!)
    urgent_cmds.push(o6_cmd(O6_T0 + 1020, 99_998, 9, 65_000, 1, CMD_URGENT));
    for i in 2..32usize {
        let q = i % O6_QUANTA;
        let st = (q * O6_QUANTUM_SAMPLES + ((i * 19) % O6_QUANTUM_SAMPLES)) as u64;
        let (emitter, priority) = ((i * 13) as u16 % (O6_EMITTERS as u16), 60_000 + i as u16);
        let op = if (i & 1) == 0 { 1 } else { 2 };
        urgent_cmds.push(o6_cmd(O6_T0 + st, 90_000 + i as u64, emitter, priority, op, CMD_URGENT));
    }

    // 1,024 loops that have been playing for a while; the first 24 are heard
    let mut initial_voices = Vec::with_capacity(O6_EMITTERS);
    for e in 0..O6_EMITTERS {
        let score = if e < O6_PHYS_SLOTS {
            2400 + (e as u16) * 37
        } else if e == 500 {
            95 // -51 dB hysteresis witness
        } else {
            (rng.next_u32() as u16) % 240
        };
        initial_voices.push(VirtualVoice32 {
            start_sample: O6_T0,
            start_cursor: rng.next_u32() % O6_LOOP_LEN,
            loop_len: O6_LOOP_LEN,
            pitch_q16: 49_152 + (rng.next_u32() & 0x7fff), // 0.75x to 1.25x
            born: (O6_T0 - 4_096) as u32,
            score_q15: score,
            gain_q15: score,
            start_frac_q16: rng.next_u32() as u16,
            phys_slot: if e < O6_PHYS_SLOTS { e as u8 } else { 0xff },
            state: if e < O6_PHYS_SLOTS { PHYSICAL } else { VIRTUAL },
        });
    }

    let mut dirty_per_q = Vec::with_capacity(O6_QUANTA);
    let mut pitch_per_q = Vec::with_capacity(O6_QUANTA);
    for q in 0..O6_QUANTA {
        // Emitter 500 oscillates gently inside [-54, -48] dB band (86..104)
        let mut dirty = vec![(500u16, if (q & 1) == 0 { 88 } else { 102 })];
        // 47 other emitters move dynamically, triggering promotions & steals
        for k in 0..47usize {
            let e = (q * 37 + k * 21) % O6_EMITTERS;
            let score = if k < 4 {
                3200 + ((q as u16) * 41) + (k as u16) * 19
            } else if k < 8 {
                40 // drop below -54 dB
            } else {
                (rng.next_u32() as u16) % 400
            };
            if e != 500 {
                dirty.push((e as u16, score));
            }
        }
        dirty_per_q.push(dirty);
        let mut change = || ((rng.next_u32() as u16) % O6_EMITTERS as u16, 49_152 + (rng.next_u32() & 0x7fff));
        pitch_per_q.push((0..8).map(|_| change()).collect());
    }

    // 4,096 limiter peak-target gains in (0.125 ..= 1.0]
    let mut limiter_gains = Vec::with_capacity(O6_TOTAL_SAMPLES);
    for i in 0..O6_TOTAL_SAMPLES {
        let spike = if (i % 137) < 9 {
            0.25 + 0.05 * ((i % 9) as f32)
        } else {
            0.75 + 0.25 * det_f32_01(&mut rng)
        };
        limiter_gains.push(det_clamp_f32(spike, 0.125, 1.0));
    }

    O6Workload {
        cmds,
        urgent_cmds,
        initial_voices,
        dirty_per_q,
        pitch_per_q,
        limiter_gains,
    }
}

/// Sample time, ends before starts, priority high to low, occurrence.
#[inline]
fn cmd32_sort_key(c: &SharedCtxCmd32) -> (u64, bool, u16, u64) {
    (
        c.sample_time,
        !matches!(c.opcode, 1 | 2),
        u16::MAX - c.priority_q16,
        c.occurrence_id,
    )
}

/// The admitted 32 B command rows and one link for each: a row is free, waits for its bucket to be
/// published or in reach, or belongs to the index array, Lane 0 or the wait list.
#[derive(Clone)]
struct CmdPool {
    rows: Vec<SharedCtxCmd32>,
    next: Vec<u16>,
    free_head: u16,
    free_len: u16,
}

impl CmdPool {
    fn new(rows: usize) -> Self {
        let mut pool = Self {
            rows: vec![o6_cmd(0, 0, 0, 0, 0, 0); rows],
            next: vec![0; rows],
            free_head: 0,
            free_len: 0,
        };
        pool.reset();
        pool
    }

    fn reset(&mut self) {
        let n = self.next.len();
        for (i, l) in self.next.iter_mut().enumerate() {
            *l = if i + 1 < n { i as u16 + 1 } else { NO_ROW };
        }
        (self.free_head, self.free_len) = (0, n as u16);
    }

    fn alloc(&mut self, c: &SharedCtxCmd32) -> Option<u16> {
        let row = self.free_head;
        if row == NO_ROW {
            return None;
        }
        self.free_head = self.next[row as usize];
        self.free_len -= 1;
        self.rows[row as usize] = *c;
        Some(row)
    }

    fn free(&mut self, row: u16) {
        self.next[row as usize] = self.free_head;
        self.free_head = row;
        self.free_len += 1;
    }

    /// The callback has played this row. A cue that waits for a fade slot keeps it.
    fn played(&mut self, row: u16) {
        let flags = &mut self.rows[row as usize].flags;
        if *flags & CMD_WAITING != 0 {
            *flags |= CMD_PLAYED;
        } else {
            self.free(row);
        }
    }

    /// The cue left the wait list. If its quantum is still being played, `played` frees the row.
    fn stop_waiting(&mut self, row: u16) {
        let flags = &mut self.rows[row as usize].flags;
        *flags &= !CMD_WAITING;
        if *flags & CMD_PLAYED != 0 {
            self.free(row);
        }
    }

    fn bytes(&self) -> usize {
        self.rows.capacity() * size_of::<SharedCtxCmd32>() + self.next.capacity() * 2
    }
}

/// Why the Stage could not hand over a group. Nothing of the group was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CmdRefused {
    PoolFull,
    Lane0Full,
    /// Too many commands wait beyond the span.
    LaterFull,
    /// A sample time `LATER_HORIZON` or more ahead.
    TooFar,
    /// An unknown opcode or flag, or an emitter that does not exist.
    BadRow,
}

/// A command may lie this many samples ahead: 43.7 s, in which sound travels 15 km, so the thunder of any
/// strike in sight fits. It is far below the 2^30 samples after which a bucket epoch repeats.
const LATER_HORIZON: u64 = 1 << 21;

/// 64 buckets of 256 samples (16,384 samples, 341.3 ms) over one row pool. The Stage sorts and publishes a
/// bucket once; the callback only reads.
#[derive(Clone)]
struct TimingWheel64 {
    heads: [BucketHead8; 64],
    lane0: [u16; 64], // urgent commands and late ones, sorted
    lane0_len: usize,
    order: Vec<u16>, // as many entries as the pool; a bucket owns start..start + len, wrapping
    order_end: usize,
    pending: [u16; 64], // Stage side: rows accepted for a bucket that is not published yet
    sort_buf: Vec<u16>,
    next_bucket: u64, // first bucket not published yet, sample_time >> 8
    later: u16,       // Stage side: the last row that waits beyond the span. The links make a ring: its next is the first
    later_len: u16,   // at most a quarter of the pool, so far commands never keep near ones out
    refused: u32,
}

impl TimingWheel64 {
    fn new(rows: usize) -> Self {
        Self {
            heads: [BucketHead8::default(); 64],
            lane0: [0; 64],
            lane0_len: 0,
            order: vec![0; rows],
            order_end: 0,
            pending: [NO_ROW; 64],
            sort_buf: Vec::with_capacity(rows),
            next_bucket: 0,
            later: NO_ROW,
            later_len: 0,
            refused: 0,
        }
    }

    fn reset(&mut self, now: u64) {
        self.heads = [BucketHead8::default(); 64];
        (self.lane0_len, self.order_end, self.refused) = (0, 0, 0);
        self.pending = [NO_ROW; 64];
        self.next_bucket = now >> 8;
        (self.later, self.later_len) = (NO_ROW, 0);
    }

    /// Stage: takes a whole group or none of it. `now` is the first sample of the next quantum. A command at or
    /// past the span waits in `later`; an urgent one, or one whose bucket is already published, goes to Lane 0.
    /// Every command holds a pool row from here on, so the pool bounds what a guest can queue.
    fn accept(&mut self, pool: &mut CmdPool, group: &[SharedCtxCmd32], now: u64) -> Result<u64, CmdRefused> {
        if let Err(why) = self.check(pool, group, now) {
            self.refused += 1;
            return Err(why);
        }
        let mut work = group.len() as u64;
        for c in group {
            let Some(row) = pool.alloc(c) else { break }; // counted above
            work += self.place(pool, row, now);
        }
        Ok(work)
    }

    /// The rules for a whole group. The length comes first, so a refusal reads at most as many rows as the pool has.
    fn check(&self, pool: &CmdPool, group: &[SharedCtxCmd32], now: u64) -> Result<(), CmdRefused> {
        if group.len() > pool.free_len as usize {
            return Err(CmdRefused::PoolFull);
        }
        let (mut later, mut lane0) = (self.later_len as usize, self.lane0_len);
        for c in group {
            // The callback uses the emitter as an index, and the other flags say who frees the row
            let known = c.opcode <= CMD_LAST_OPCODE && c.flags & !(CMD_URGENT | CMD_CUE | CMD_ONE_SHOT) == 0;
            if !known || c.emitter_id as usize >= O6_EMITTERS {
                return Err(CmdRefused::BadRow);
            }
            if c.sample_time.saturating_sub(now) >= LATER_HORIZON {
                return Err(CmdRefused::TooFar);
            }
            if Self::is_later(c, now) {
                later += 1;
            } else if self.is_lane0(c) {
                lane0 += 1;
            }
        }
        if later > self.later_cap() {
            return Err(CmdRefused::LaterFull);
        }
        if lane0 > self.lane0.len() {
            return Err(CmdRefused::Lane0Full);
        }
        Ok(())
    }

    /// Most rows that may wait beyond the span.
    fn later_cap(&self) -> usize {
        self.order.len() / 4
    }

    fn is_later(c: &SharedCtxCmd32, now: u64) -> bool {
        c.sample_time >> 8 >= (now >> 8) + 64
    }

    fn is_lane0(&self, c: &SharedCtxCmd32) -> bool {
        c.flags & CMD_URGENT != 0 || c.sample_time >> 8 < self.next_bucket
    }

    /// Puts an accepted row where its sample time belongs. Returns the comparisons.
    fn place(&mut self, pool: &mut CmdPool, row: u16, now: u64) -> u64 {
        let c = pool.rows[row as usize];
        let lane0 = self.is_lane0(&c);
        let later = Self::is_later(&c, now);
        let full = !later && lane0 && self.lane0_len == self.lane0.len();
        self.refused += u32::from(full); // `check` has counted, so only a row that waited comes here
        if later || full {
            let first = if self.later_len == 0 { row } else { std::mem::replace(&mut pool.next[self.later as usize], row) };
            pool.next[row as usize] = first;
            self.later = row;
            self.later_len += 1;
            return 0;
        }
        if !lane0 {
            let head = &mut self.pending[(c.sample_time >> 8) as usize & 63];
            pool.next[row as usize] = *head;
            *head = row;
            return 0;
        }
        let (mut at, mut work) = (self.lane0_len, 0);
        while at > 0 {
            work += 1;
            if cmd32_sort_key(&pool.rows[self.lane0[at - 1] as usize]) <= cmd32_sort_key(&c) {
                break;
            }
            self.lane0[at] = self.lane0[at - 1];
            at -= 1;
        }
        self.lane0[at] = row;
        self.lane0_len += 1;
        work
    }

    /// Stage: places the commands beyond the span again, in the order of arrival. Those still beyond it, or for a
    /// full Lane 0, stay in that order.
    fn offer_later(&mut self, pool: &mut CmdPool, now: u64) {
        let waiting = std::mem::take(&mut self.later_len);
        if waiting == 0 {
            return;
        }
        let mut row = pool.next[self.later as usize];
        self.later = NO_ROW;
        for _ in 0..waiting {
            let next = pool.next[row as usize];
            self.place(pool, row, now);
            row = next;
        }
    }

    /// Stage: sorts the next bucket and publishes it. No later command may touch it, except through Lane 0.
    fn publish(&mut self, pool: &CmdPool) -> u64 {
        let slot = self.next_bucket as usize & 63;
        self.sort_buf.clear();
        let mut row = std::mem::replace(&mut self.pending[slot], NO_ROW);
        while row != NO_ROW {
            self.sort_buf.push(row);
            row = pool.next[row as usize];
        }
        let len = self.sort_buf.len();
        let mut work = 2 * len as u64; // gathered and copied
        self.sort_buf.sort_unstable_by(|a, b| {
            work += 1;
            cmd32_sort_key(&pool.rows[*a as usize]).cmp(&cmd32_sort_key(&pool.rows[*b as usize]))
        });
        let start = self.order_end;
        for &row in &self.sort_buf {
            self.order[self.order_end] = row;
            self.order_end = (self.order_end + 1) % self.order.len();
        }
        self.heads[slot] = BucketHead8 {
            start: start as u32,
            len: len as u16,
            epoch: (self.next_bucket >> 6) as u16,
        };
        self.next_bucket += 1;
        work
    }

    /// Callback: plays bucket `bucket` and what Lane 0 holds up to its end, in one order. One index read a
    /// command. Then the Stage takes the rows back.
    fn play(&mut self, pool: &mut CmdPool, bucket: u64, mut play: impl FnMut(&mut CmdPool, u16)) -> u64 {
        let head = self.heads[bucket as usize & 63];
        let len = if head.epoch == (bucket >> 6) as u16 { head.len as usize } else { 0 };
        let end = (bucket + 1) << 8;
        let (mut wi, mut ui, mut work) = (0usize, 0usize, 0u64);
        loop {
            let urgent = self.lane0[..self.lane0_len].get(ui).copied();
            let urgent = urgent.filter(|&r| pool.rows[r as usize].sample_time < end);
            let queued = (wi < len).then(|| self.order[(head.start as usize + wi) % self.order.len()]);
            let row = match (urgent, queued) {
                (None, None) => break,
                (Some(u), Some(w)) => {
                    work += 1;
                    let key = |r: u16| cmd32_sort_key(&pool.rows[r as usize]);
                    if key(u) < key(w) { u } else { w }
                }
                (Some(r), None) | (None, Some(r)) => r,
            };
            if urgent == Some(row) {
                ui += 1;
            } else {
                wi += 1;
            }
            work += 1;
            play(pool, row);
            pool.played(row);
        }
        self.lane0.copy_within(ui..self.lane0_len, 0);
        self.lane0_len -= ui;
        work
    }

    fn bytes(&self) -> usize {
        size_of_val(self) + (self.order.capacity() + self.sort_buf.capacity()) * 2
    }
}

impl VirtualVoice32 {
    /// Playhead at `now` in 1/65,536 frames.
    fn position_q16(&self, now: u64) -> u64 {
        let moved = (now - self.start_sample) * u64::from(self.pitch_q16);
        ((u64::from(self.start_cursor) << 16) + u64::from(self.start_frac_q16) + moved) % (u64::from(self.loop_len) << 16)
    }

    fn rebase(&mut self, now: u64, pitch_q16: u32) {
        let p = self.position_q16(now);
        (self.start_sample, self.start_cursor, self.start_frac_q16) = (now, (p >> 16) as u32, p as u16);
        self.pitch_q16 = pitch_q16;
    }

    fn kind(&self) -> u8 {
        self.state & 3
    }

    /// Samples since the voice started, None when it has no output before `now`: it starts there or later in
    /// this quantum. The count wraps after 24.8 hours, which only changes who counts as older.
    fn age(&self, now: u64) -> Option<u32> {
        let age = (now as u32).wrapping_sub(self.born);
        (age != 0 && age < u32::MAX - 255).then_some(age)
    }

    /// The test tone of a voice: a sine with a whole number of cycles in the loop. Returns its last output
    /// before `now`, the quadrature of that sample and the phase step.
    fn last_output(&self, now: u64) -> (f32, f32, f32) {
        let turn = u64::from(self.loop_len) << 16;
        let cycles = self.position_q16(now) * O6_TONE_CYCLES % turn;
        let step = TWO_PI_F32 * (O6_TONE_CYCLES as f32) / (self.loop_len as f32) * (self.pitch_q16 as f32) * (1.0 / 65_536.0);
        let (s, c) = det_sin_cos_f32((cycles as f32) / (turn as f32) * TWO_PI_F32 - step);
        let gain = f32::from(self.gain_q15) * (1.0 / 32_768.0);
        (gain * s, gain * c, step)
    }
}

/// A voice that left its physical slot, for the click measurement.
#[derive(Clone, Copy)]
struct Handoff {
    at: u64,
    tail: StealTail16,
}

/// Voice table, governor, fade slots and wait list. Both arms run these same rules. The baseline steps every
/// playhead each quantum and scans every voice; v2 derives playheads and reads score buckets.
#[derive(Clone)]
struct VoiceBank {
    indexed: bool,
    voices: Vec<VirtualVoice32>,
    occ: [[u64; 16]; 4], // v2: virtual voices by score bucket
    phys: [u16; O6_PHYS_SLOTS],
    tails: [StealTail16; 4],
    wait: StealWait48,
    dropped: u32,
    // Results, the same on both arms and not billed
    trail: u64, // hash of every decision
    tail_out: Vec<f32>,
    handoffs: Vec<Handoff>,
    starts: Vec<(u16, u64)>, // cue emitter and the sample it was first heard at
    moves_500: u32,
    waited: u32,
}

const O6_BUCKET_MAX: [u16; 4] = [O6_PROMOTE_SCORE - 1, 499, 1_999, u16::MAX];

fn score_bucket(score: u16) -> usize {
    O6_BUCKET_MAX.iter().position(|&m| score <= m).unwrap_or(3)
}

impl VoiceBank {
    fn new(indexed: bool, voices: &[VirtualVoice32]) -> Self {
        let mut bank = Self {
            indexed,
            voices: voices.to_vec(),
            occ: [[0; 16]; 4],
            phys: [NO_ROW; O6_PHYS_SLOTS],
            tails: [StealTail16::default(); 4],
            wait: StealWait48::default(),
            dropped: 0,
            trail: 0,
            tail_out: Vec::with_capacity(O6_TOTAL_SAMPLES),
            handoffs: Vec::new(),
            starts: Vec::new(),
            moves_500: 0,
            waited: 0,
        };
        bank.reset(voices);
        bank
    }

    fn reset(&mut self, voices: &[VirtualVoice32]) {
        self.voices.copy_from_slice(voices);
        self.occ = [[0; 16]; 4];
        self.phys = [NO_ROW; O6_PHYS_SLOTS];
        for (e, v) in voices.iter().enumerate() {
            match v.kind() {
                VIRTUAL => self.occ[score_bucket(v.score_q15)][e >> 6] |= 1 << (e & 63),
                PHYSICAL => self.phys[v.phys_slot as usize] = e as u16,
                _ => {}
            }
        }
        self.tails = [StealTail16::default(); 4];
        self.wait = StealWait48::default();
        (self.dropped, self.trail, self.moves_500, self.waited) = (0, 0x6006_b00c, 0, 0);
        self.tail_out.clear();
        self.handoffs.clear();
        self.starts.clear();
    }

    fn set_kind(&mut self, e: u16, kind: u8, slot: u8) {
        let (w, bit) = (e as usize >> 6, 1u64 << (e & 63));
        let v = &mut self.voices[e as usize];
        let row = &mut self.occ[score_bucket(v.score_q15)][w];
        *row = if kind == VIRTUAL { *row | bit } else { *row & !bit };
        self.moves_500 += u32::from(e == 500 && v.kind() != kind);
        if v.phys_slot != 0xff {
            self.phys[v.phys_slot as usize] = NO_ROW;
        }
        (v.state, v.phys_slot) = (v.state & !3 | kind, slot);
        if slot != 0xff {
            self.phys[slot as usize] = e;
        }
    }

    fn set_score(&mut self, e: u16, score: u16) {
        let kind = self.voices[e as usize].kind();
        if kind == VIRTUAL {
            let (w, bit) = (e as usize >> 6, 1u64 << (e & 63));
            self.occ[score_bucket(self.voices[e as usize].score_q15)][w] &= !bit;
            self.occ[score_bucket(score)][w] |= bit;
        }
        self.voices[e as usize].score_q15 = score;
    }

    fn free_slot(&self) -> Option<usize> {
        self.phys.iter().position(|&e| e == NO_ROW)
    }

    /// The quietest voice heard before `now`: lowest score, then oldest, then lowest id.
    fn quietest_physical(&self, now: u64, work: &mut u64) -> Option<u16> {
        *work += self.phys.len() as u64;
        let heard = self.phys.iter().copied().filter(|&e| e != NO_ROW);
        let heard = heard.filter(|&e| self.voices[e as usize].age(now).is_some());
        heard.min_by_key(|&e| {
            let v = &self.voices[e as usize];
            (v.score_q15, Reverse(v.age(now)), e)
        })
    }

    /// The loudest virtual voice, ties to the lower id, if it scores at least `need`.
    fn loudest_virtual(&self, need: u16, now: u64, work: &mut u64) -> Option<u16> {
        let mut best: Option<(u16, u16)> = None; // score, id
        let mut see = |e: usize| {
            let v = &self.voices[e];
            *work += 1;
            let eligible = v.kind() == VIRTUAL && v.age(now).is_some();
            if eligible && best.is_none_or(|(s, _)| v.score_q15 > s) {
                best = Some((v.score_q15, e as u16));
            }
            eligible
        };
        if self.indexed {
            for b in (0..4).rev().take_while(|&b| O6_BUCKET_MAX[b] >= need) {
                let mut found = false;
                for (w, &word) in self.occ[b].iter().enumerate() {
                    let mut m = word;
                    while m != 0 {
                        found |= see((w << 6) + m.trailing_zeros() as usize);
                        m &= m - 1;
                    }
                }
                if found {
                    break; // every lower bucket is quieter
                }
            }
        } else {
            for e in 0..self.voices.len() {
                see(e);
            }
        }
        best.filter(|&(s, _)| s >= need).map(|(_, e)| e)
    }

    /// Fades voice `e` out from its last output before `now`. False, with nothing changed, when all four
    /// slots are in use: a running tail is never overwritten.
    fn fade_out(&mut self, e: u16, now: u64) -> bool {
        let Some(slot) = self.tails.iter_mut().find(|t| t.active == 0) else {
            return false;
        };
        let (start_sample, quadrature, phase_inc) = self.voices[e as usize].last_output(now);
        *slot = StealTail16 {
            start_sample,
            quadrature,
            phase_inc,
            rem_samples: 64,
            active: 1,
            delay: now as u8,
        };
        self.handoffs.push(Handoff { at: now, tail: *slot });
        let one_shot = self.voices[e as usize].state & ONE_SHOT != 0;
        self.set_kind(e, if one_shot { IDLE } else { VIRTUAL }, 0xff);
        true
    }

    fn note(&mut self, what: u64, e: u16, now: u64) {
        let pos = self.voices[e as usize].position_q16(now);
        self.trail = mix_u64(self.trail, what << 32 | u64::from(e)) ^ mix_u64(now, pos);
    }

    /// Starts cue `c` at `now`, heard in `slot` or virtual. The emitter's old voice must not be heard any more:
    /// `fade_out` comes first.
    fn start(&mut self, c: &SharedCtxCmd32, now: u64, slot: Option<usize>) {
        let e = c.emitter_id;
        self.set_kind(e, IDLE, 0xff);
        self.voices[e as usize] = VirtualVoice32 {
            start_sample: now,
            start_cursor: 0,
            loop_len: O6_LOOP_LEN,
            pitch_q16: u32::from(c.pitch_q12) << 4,
            born: now as u32,
            score_q15: c.priority_q16,
            gain_q15: c.priority_q16,
            start_frac_q16: 0,
            phys_slot: 0xff,
            state: if c.flags & CMD_ONE_SHOT != 0 { ONE_SHOT } else { 0 },
        };
        match slot {
            Some(s) => {
                self.set_kind(e, PHYSICAL, s as u8);
                self.starts.push((e, now));
            }
            None => self.set_kind(e, VIRTUAL, 0xff),
        }
        self.note(1, e, now);
    }

    /// A cue takes a free voice, or the quietest one when it is louder and a fade slot is free. True when the
    /// cue is settled, false when it has to wait for a fade slot.
    fn try_cue(&mut self, c: &SharedCtxCmd32, now: u64, work: &mut u64) -> bool {
        let own = self.voices[c.emitter_id as usize].kind() == PHYSICAL;
        let mut slot = if own { None } else { self.free_slot() };
        if slot.is_none() {
            // a cue on an emitter that is already heard replaces that voice
            let victim = if own { Some(c.emitter_id) } else { self.quietest_physical(now, work) };
            let beaten = victim.filter(|&p| own || c.priority_q16 > self.voices[p as usize].score_q15);
            if let Some(p) = beaten {
                if !self.fade_out(p, now) {
                    return false;
                }
                slot = self.free_slot();
            }
        }
        if slot.is_none() && c.flags & CMD_ONE_SHOT != 0 {
            self.dropped += 1; // the voice limit: a one-shot is lost, a loop goes on unheard
        } else {
            self.start(c, now, slot);
        }
        true
    }

    /// First sample of a quantum: score and pitch changes, then the cues that wait, best first.
    fn begin_quantum(&mut self, pool: &mut CmdPool, now: u64, dirty: &[(u16, u16)], pitch: &[(u16, u32)]) -> u64 {
        let mut work = (dirty.len() + pitch.len()) as u64;
        if !self.indexed {
            for v in &mut self.voices {
                v.rebase(now, v.pitch_q16);
            }
            work += self.voices.len() as u64;
        }
        for &(e, p) in pitch {
            self.voices[e as usize].rebase(now, p);
        }
        for &(e, score) in dirty {
            self.set_score(e, score);
        }
        while self.wait.count > 0 {
            let row = self.wait.rows[0];
            let cue = pool.rows[row as usize];
            if !self.try_cue(&cue, now, &mut work) {
                break;
            }
            self.unwait(0);
            pool.stop_waiting(row);
        }
        work
    }

    fn unwait(&mut self, at: usize) {
        self.wait.rows.copy_within(at + 1.., at);
        self.wait.count -= 1;
    }

    /// One command of the quantum that starts at `quantum`: cues, and stops of waiting cues. Other commands are
    /// only delivered here.
    fn command(&mut self, pool: &mut CmdPool, row: u16, quantum: u64, work: &mut u64) {
        let c = pool.rows[row as usize];
        let n = self.wait.count as usize;
        if matches!(c.opcode, 1 | 2) {
            let waits = |r: &u16| pool.rows[*r as usize].occurrence_id == c.occurrence_id;
            if let Some(at) = self.wait.rows[..n].iter().position(waits) {
                let stopped = self.wait.rows[at];
                self.unwait(at);
                pool.stop_waiting(stopped);
            }
        } else if c.opcode == 0 && c.flags & CMD_CUE != 0 && !self.try_cue(&c, quantum.max(c.sample_time), work) {
            if n == self.wait.rows.len() {
                // No fade slot and no place to wait. A one-shot is lost. So is a new cue on an emitter that is
                // heard: its old voice plays on, because a restart would cut it. Any other loop goes on unheard.
                if c.flags & CMD_ONE_SHOT != 0 || self.voices[c.emitter_id as usize].kind() == PHYSICAL {
                    self.dropped += 1;
                } else {
                    self.start(&c, quantum.max(c.sample_time), None);
                }
                return;
            }
            let rank = |c: &SharedCtxCmd32| (u16::MAX - c.priority_q16, c.occurrence_id);
            let ahead = |r: &u16| rank(&pool.rows[*r as usize]) < rank(&c);
            let at = self.wait.rows[..n].iter().take_while(|r| ahead(r)).count();
            self.wait.rows.copy_within(at..n, at + 1);
            self.wait.rows[at] = row;
            self.wait.count += 1;
            self.waited += 1;
            pool.rows[row as usize].flags |= CMD_WAITING;
        }
    }

    /// After the new cues: demotions, then at most four promotions, both at the quantum's first sample. Then
    /// the fades are rendered.
    fn end_quantum(&mut self, now: u64) -> u64 {
        let mut work = self.phys.len() as u64;
        for slot in 0..self.phys.len() {
            let e = self.phys[slot];
            if e != NO_ROW {
                let v = &self.voices[e as usize];
                if v.score_q15 < O6_DEMOTE_SCORE && v.age(now).is_some() && self.fade_out(e, now) {
                    self.note(2, e, now);
                }
            }
        }
        for _ in 0..4 {
            let mut slot = self.free_slot();
            let mut victim = None;
            let mut need = O6_PROMOTE_SCORE;
            if slot.is_none() {
                victim = self.quietest_physical(now, &mut work);
                let Some(p) = victim else { break };
                need = need.max(self.voices[p as usize].score_q15.saturating_add(O6_HYSTERESIS));
            }
            let Some(v) = self.loudest_virtual(need, now, &mut work) else { break };
            if let Some(p) = victim {
                if !self.fade_out(p, now) {
                    break; // keep the victim and try again in the next quantum
                }
                slot = self.free_slot();
            }
            let Some(s) = slot else { break };
            self.set_kind(v, PHYSICAL, s as u8);
            self.note(3, v, now);
        }
        for &e in self.phys.iter().filter(|&&e| e != NO_ROW) {
            let v = &mut self.voices[e as usize];
            v.gain_q15 = v.score_q15;
        }

        let from = self.tail_out.len();
        self.tail_out.resize(from + O6_QUANTUM_SAMPLES, 0.0);
        for t in self.tails.iter_mut().filter(|t| t.active != 0) {
            for out in self.tail_out[from + t.delay as usize..].iter_mut().take(t.rem_samples as usize) {
                *out += t.sample();
                t.rem_samples -= 1;
                work += 1;
            }
            (t.delay, t.active) = (0, u8::from(t.rem_samples > 0));
        }
        work
    }

    /// Allocated state. The baseline does not need the score buckets.
    fn bytes(&self) -> usize {
        self.voices.capacity() * size_of::<VirtualVoice32>()
            + if self.indexed { size_of_val(&self.occ) } else { 0 }
            + size_of_val(&self.phys)
            + size_of_val(&self.tails)
            + size_of_val(&self.wait)
    }
}

impl StealTail16 {
    /// The victim's tone `k` samples after its last output, k may be negative.
    fn tone(&self, k: f32) -> f32 {
        let (s, c) = det_sin_cos_f32(self.phase_inc * k);
        self.start_sample * c + self.quadrature * s
    }

    fn sample(&self) -> f32 {
        let k = 64 - self.rem_samples as usize;
        self.tone(k as f32 + 1.0) * f32::from(COS_FADE_64_Q15[k]) * (1.0 / 32_767.0)
    }

    fn amplitude(&self) -> f32 {
        det_sqrt_f32(self.start_sample * self.start_sample + self.quadrature * self.quadrature)
    }
}

/// Largest sample-to-sample step, relative to the sounding amplitude, of a test signal made of every victim
/// (faded in over the 64 samples before its handoff) plus `tail_out`, the tails the bank rendered from
/// `first` on. Without tails it is a hard cut.
fn largest_handoff_step(first: u64, handoffs: &[Handoff], tail_out: &[f32]) -> f32 {
    let mut signal = tail_out.to_vec();
    let mut level = vec![0.0f32; tail_out.len()];
    for h in handoffs {
        let at = (h.at - first) as usize;
        for n in at.saturating_sub(64)..at {
            let rise = f32::from(COS_FADE_64_Q15[at - 1 - n]) * (1.0 / 32_767.0);
            // the rise peaks at the last output, k = 0
            signal[n] += h.tail.tone(n as f32 - (at as f32 - 1.0)) * rise;
        }
        let end = (at + 65).min(level.len());
        for l in &mut level[at.saturating_sub(64)..end] {
            *l += h.tail.amplitude();
        }
    }
    let steps = signal.windows(2).zip(&level[1..]).filter(|(_, &l)| l > 0.0);
    steps.fold(0.0, |m, (w, &l)| det_max_f32(m, det_abs_f32(w[1] - w[0]) / l))
}

/// M6 `Limiter::frame` without the peak detector and the release, which v2 leaves out too: a run of rising
/// minima, a running f64 sum of the last W minima, added up again once a block.
struct M6Limiter {
    held: [(u64, f32); O6_LIMITER_W + 1],
    held_start: usize,
    held_len: usize,
    averaged: [f32; O6_LIMITER_W],
    averaged_next: usize,
    averaged_sum: f64,
    frames: u64,
}

impl M6Limiter {
    fn new() -> Self {
        Self {
            held: [(0, 1.0); O6_LIMITER_W + 1],
            held_start: 0,
            held_len: 0,
            averaged: [1.0; O6_LIMITER_W],
            averaged_next: 0,
            averaged_sum: O6_LIMITER_W as f64,
            frames: 0,
        }
    }

    fn frame(&mut self, needs: f32) -> (f32, f64, u64) {
        let mut work = 3u64; // the push and the two sums
        let index = self.frames;
        self.frames += 1;
        let capacity = self.held.len();
        while self.held_len > 0 {
            work += 1;
            if self.held[(self.held_start + self.held_len - 1) % capacity].1 < needs {
                break;
            }
            self.held_len -= 1;
        }
        self.held[(self.held_start + self.held_len) % capacity] = (index, needs);
        self.held_len += 1;
        if self.held[self.held_start].0 + O6_LIMITER_W as u64 <= index {
            self.held_start = (self.held_start + 1) % capacity;
            self.held_len -= 1;
        }
        let held = self.held[self.held_start].1;
        let oldest = std::mem::replace(&mut self.averaged[self.averaged_next], held);
        self.averaged_sum += f64::from(held) - f64::from(oldest);
        self.averaged_next = (self.averaged_next + 1) % O6_LIMITER_W;
        (held, self.averaged_sum, work)
    }

    fn resum(&mut self) -> u64 {
        self.averaged_sum = self.averaged.iter().map(|&g| f64::from(g)).sum();
        O6_LIMITER_W as u64
    }
}

struct O6BaselineState {
    pool: CmdPool,
    heap: Vec<u16>,
    bank: VoiceBank,
    limiter: M6Limiter,
    delivered: Vec<u64>,
    min_out: Vec<f32>,
    sum_out: Vec<f64>,
}

impl O6BaselineState {
    fn new(wl: &O6Workload) -> Self {
        Self {
            pool: CmdPool::new(O6_POOL_ROWS),
            heap: Vec::with_capacity(O6_POOL_ROWS),
            bank: VoiceBank::new(false, &wl.initial_voices),
            limiter: M6Limiter::new(),
            delivered: Vec::new(),
            min_out: vec![1.0; O6_TOTAL_SAMPLES],
            sum_out: vec![O6_LIMITER_W as f64; O6_TOTAL_SAMPLES],
        }
    }

    fn bytes(&self) -> u64 {
        (self.pool.bytes() + self.heap.capacity() * 2 + self.bank.bytes() + size_of_val(&self.limiter)) as u64
    }
}

/// Binary heap of rows by command key, in the callback. Work: one for each comparison.
fn heap_push(heap: &mut Vec<u16>, rows: &[SharedCtxCmd32], row: u16) -> u64 {
    let key = |r: u16| cmd32_sort_key(&rows[r as usize]);
    let mut work = 1u64;
    let mut i = heap.len();
    heap.push(row);
    while i > 0 {
        let parent = (i - 1) >> 1;
        work += 1;
        if key(heap[i]) >= key(heap[parent]) {
            break;
        }
        heap.swap(i, parent);
        i = parent;
    }
    work
}

fn heap_pop(heap: &mut Vec<u16>, rows: &[SharedCtxCmd32]) -> u64 {
    let key = |r: u16| cmd32_sort_key(&rows[r as usize]);
    let mut work = 1u64;
    heap.swap_remove(0);
    let mut i = 0usize;
    loop {
        let mut best = 2 * i + 1;
        if best >= heap.len() {
            return work;
        }
        if best + 1 < heap.len() {
            work += 1;
            best += usize::from(key(heap[best + 1]) < key(heap[best]));
        }
        work += 1;
        if key(heap[i]) <= key(heap[best]) {
            return work;
        }
        heap.swap(i, best);
        i = best;
    }
}

fn o6_quantum_start(q: usize) -> u64 {
    O6_T0 + (q * O6_QUANTUM_SAMPLES) as u64
}

fn run_o6_baseline(wl: &O6Workload, st: &mut O6BaselineState) -> (u64, u64) {
    let mut work = 0u64;
    st.pool.reset();
    st.heap.clear();
    st.delivered.clear();
    st.bank.reset(&wl.initial_voices);
    st.limiter = M6Limiter::new();

    for c in wl.cmds.iter().chain(&wl.urgent_cmds) {
        let row = st.pool.alloc(c).expect("the pool holds the workload");
        work += heap_push(&mut st.heap, &st.pool.rows, row);
    }
    for q in 0..O6_QUANTA {
        let now = o6_quantum_start(q);
        work += st.bank.begin_quantum(&mut st.pool, now, &wl.dirty_per_q[q], &wl.pitch_per_q[q]);
        while let Some(&row) = st.heap.first() {
            work += 1;
            let c = st.pool.rows[row as usize];
            if c.sample_time >= now + O6_QUANTUM_SAMPLES as u64 {
                break;
            }
            work += heap_pop(&mut st.heap, &st.pool.rows);
            st.delivered.push(c.occurrence_id);
            st.bank.command(&mut st.pool, row, now, &mut work);
            st.pool.played(row);
        }
        work += st.bank.end_quantum(now);
        for s in q * O6_QUANTUM_SAMPLES..(q + 1) * O6_QUANTUM_SAMPLES {
            let (min, sum, w) = st.limiter.frame(wl.limiter_gains[s]);
            (st.min_out[s], st.sum_out[s]) = (min, sum);
            work += w;
        }
        work += st.limiter.resum();
    }
    (o6_digest(0x6006_0001, &st.delivered, &st.bank, st.min_out[O6_TOTAL_SAMPLES - 1]), work)
}

fn o6_digest(seed: u64, delivered: &[u64], bank: &VoiceBank, last_min: f32) -> u64 {
    let digest = delivered.iter().fold(seed, |d, &occ| mix_u64(d, occ));
    let digest = mix_u64(digest, bank.trail);
    let digest = bank.tail_out.iter().fold(digest, |d, &y| mix_u64(d, u64::from(canon_f32_bits(y))));
    mix_u64(digest, u64::from(canon_f32_bits(last_min)))
}

struct O6V2State {
    pool: CmdPool,
    wheel: TimingWheel64,
    bank: VoiceBank,
    van_herk: VanHerkLimiter392,
    rolling_sum: RollingSumQ46,
    sum_ring: [f32; O6_LIMITER_W],
    delivered: Vec<u64>,
    min_out: Vec<f32>,
    sum_out: Vec<f64>,
}

impl O6V2State {
    fn new(wl: &O6Workload) -> Self {
        Self {
            pool: CmdPool::new(O6_POOL_ROWS),
            wheel: TimingWheel64::new(O6_POOL_ROWS),
            bank: VoiceBank::new(true, &wl.initial_voices),
            van_herk: VanHerkLimiter392::new(),
            rolling_sum: RollingSumQ46::new(),
            sum_ring: [1.0; O6_LIMITER_W],
            delivered: Vec::new(),
            min_out: vec![1.0; O6_TOTAL_SAMPLES],
            sum_out: vec![O6_LIMITER_W as f64; O6_TOTAL_SAMPLES],
        }
    }

    fn bytes(&self) -> u64 {
        (self.pool.bytes()
            + self.wheel.bytes()
            + self.bank.bytes()
            + size_of_val(&self.van_herk)
            + size_of_val(&self.rolling_sum)
            + size_of_val(&self.sum_ring)) as u64
    }
}

/// Stage and callback together, so the work and time of sorting are in the v2 figures.
fn run_o6_v2(wl: &O6Workload, st: &mut O6V2State) -> (u64, u64) {
    let mut work = 0u64;
    st.pool.reset();
    st.wheel.reset(O6_T0);
    st.delivered.clear();
    st.bank.reset(&wl.initial_voices);
    st.van_herk = VanHerkLimiter392::new();
    st.rolling_sum = RollingSumQ46::new();
    st.sum_ring = [1.0; O6_LIMITER_W];
    let mut head = 0usize;

    for group in [&wl.cmds, &wl.urgent_cmds] {
        work += st.wheel.accept(&mut st.pool, group, O6_T0).expect("the pool holds the workload");
    }
    for q in 0..O6_QUANTA {
        let now = o6_quantum_start(q);
        st.wheel.offer_later(&mut st.pool, now);
        work += st.wheel.publish(&st.pool);
        work += st.bank.begin_quantum(&mut st.pool, now, &wl.dirty_per_q[q], &wl.pitch_per_q[q]);
        let (bank, delivered) = (&mut st.bank, &mut st.delivered);
        let mut cue_work = 0u64;
        work += st.wheel.play(&mut st.pool, now >> 8, |pool, row| {
            delivered.push(pool.rows[row as usize].occurrence_id);
            bank.command(pool, row, now, &mut cue_work);
        });
        work += cue_work + st.bank.end_quantum(now);

        // Van Herk 392 B O(1) sliding-window min + 1-bank 2^46 running sum
        for s in q * O6_QUANTUM_SAMPLES..(q + 1) * O6_QUANTUM_SAMPLES {
            let (mn, vh_w) = st.van_herk.push_and_min(wl.limiter_gains[s]);
            st.min_out[s] = mn;
            let old = std::mem::replace(&mut st.sum_ring[head], mn);
            head = (head + 1) % O6_LIMITER_W;
            let (sum, rs_w) = st.rolling_sum.step(f64::from(old), f64::from(mn), &st.sum_ring, head);
            st.sum_out[s] = sum;
            work += vh_w + rs_w;
        }
    }
    (o6_digest(0x6006_0002, &st.delivered, &st.bank, st.min_out[O6_TOTAL_SAMPLES - 1]), work)
}

/// After steady quanta, no virtual voice is at or above the quietest physical score plus the margin.
fn voices_settle(bank: &VoiceBank, quanta: usize) -> bool {
    let mut bank = bank.clone();
    let mut pool = CmdPool::new(1);
    for q in 0..quanta {
        let now = o6_quantum_start(O6_QUANTA + q);
        bank.begin_quantum(&mut pool, now, &[], &[]);
        bank.end_quantum(now);
    }
    let of = |kind| bank.voices.iter().filter(move |v| v.kind() == kind).map(|v| v.score_q15);
    let quietest = of(PHYSICAL).min().unwrap_or(0);
    of(VIRTUAL).max().unwrap_or(0) < quietest.saturating_add(O6_HYSTERESIS).max(O6_PROMOTE_SCORE)
}

fn verify_rolling_q46_mixed_exponent_parity() -> bool {
    // Mixed-exponent torture test covering BOTH:
    // (a) [1.0]*94 + [2^-47, 2^-47] (breaks 5-bank rolling_q32!)
    // (b) f32::from_bits(0x3380_0001) = 2^-24 + 2^-47 in [2^-46, 2^-23) (catches wrong 2^-46 cutoff!)
    let cases = [f32::from_bits(0x2800_0000), f32::from_bits(0x3380_0001)];
    for tiny in cases {
        let mut ring = [1.0f32; O6_LIMITER_W];
        let mut rs = RollingSumQ46::new();
        let mut head = 0usize;
        for step in 0..108usize {
            let new_v = if step == 94 || step == 95 { tiny } else { 1.0 };
            let old_v = std::mem::replace(&mut ring[head], new_v);
            head = (head + 1) % O6_LIMITER_W;
            let (got, _) = rs.step(f64::from(old_v), f64::from(new_v), &ring, head);
            let ordered = ring[head..].iter().chain(&ring[..head]);
            let oracle = ordered.fold(0.0f64, |sum, &v| sum + f64::from(v));
            if got.to_bits() != oracle.to_bits() {
                return false;
            }
        }
    }
    true
}

fn run_kernel_o6() -> KernelReport {
    let wl = build_o6_workload();
    let mut base_st = O6BaselineState::new(&wl);
    let mut v2_st = O6V2State::new(&wl);
    let (base_dig, base_work) = run_o6_baseline(&wl, &mut base_st);
    let (v2_dig, v2_work) = run_o6_v2(&wl, &mut v2_st);

    // Same commands in the same order, same voice decisions, same rendered tails, same 1,024 playheads
    let cmd_parity = base_st.delivered == v2_st.delivered && v2_st.delivered.len() == wl.cmds.len() + wl.urgent_cmds.len();
    let end = o6_quantum_start(O6_QUANTA);
    let (bb, vb) = (&base_st.bank, &v2_st.bank);
    let cursors_ok = bb.voices.iter().zip(&vb.voices).all(|(b, v)| b.position_q16(end) == v.position_q16(end));
    let voices_ok = bb.trail == vb.trail && bb.phys == vb.phys && bb.tail_out == vb.tail_out && cursors_ok;
    let settled_ok = voices_settle(vb, 16);
    let hyst_500 = vb.moves_500;
    // 24 cues at one sample: 4 start there, 20 wait and none is lost
    let cue_at = o6_quantum_start(8) + 40;
    let late = vb.starts.iter().map(|&(_, at)| at - cue_at).max().unwrap_or(u64::MAX);
    let cues_ok = vb.starts.len() == 24 && vb.waited == 20 && vb.dropped == 0 && late <= 1_536;

    // Exact 0-ULP Van Herk limiter parity & RollingSumQ46 parity
    let bits = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
    let limiter_exact = bits(&base_st.sum_out, &v2_st.sum_out) && base_st.min_out == v2_st.min_out;
    let mixed_q46_ok = verify_rolling_q46_mixed_exponent_parity();
    let steal_step = largest_handoff_step(O6_T0, &vb.handoffs, &vb.tail_out);
    let hard_step = largest_handoff_step(O6_T0, &vb.handoffs, &[0.0; O6_TOTAL_SAMPLES]);
    let clickless_ok = steal_step <= O6_MAX_TAIL_STEP && hard_step >= 0.45;
    let invariant_ok = cmd_parity
        && voices_ok
        && settled_ok
        && cues_ok
        && hyst_500 == 0
        && limiter_exact
        && mixed_q46_ok
        && clickless_ok;
    let handoffs = vb.handoffs.len();

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        2,
        6,
        || run_o6_baseline(&wl, &mut base_st).0,
        || run_o6_v2(&wl, &mut v2_st).0,
    );

    // Allocated state of each arm. Command, minimum, sum and tail output buffers are the same and left out.
    let base_bytes = base_st.bytes();
    let v2_bytes = v2_st.bytes();
    let digest = mix_u64(
        mix_u64(base_dig, v2_dig),
        black_box_u64(base_ret ^ v2_ret),
    );

    KernelReport {
        id: "O6",
        name: "audio_cmd_vvoice_limiter_v2",
        subsystem: "D19/UX5",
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
            "cmd_parity={cmd_parity} voices_eq={voices_ok} settled={settled_ok} hyst_chatter={hyst_500} \
             24_cues_last_late={late} handoffs={handoffs} steal_step={steal_step:.4}_vs_{hard_step:.4} \
             vanherk_0ulp={limiter_exact} q46_2m23={mixed_q46_ok}; Stage sort is in the v2 figures"
        ),
    }
}

// ============================================================================
// KERNEL O7: Active-Bus-Gated SoA-8 Cytomic TPT-SVF + Full-Rate 48 kHz Q15
//            Prime Dual-Room FDN-8 + 256 B 4-Ch FOA HRTF + SoundPatch VM
// ============================================================================

const O7_QUANTA: usize = 16;
const O7_QUANTUM_SAMPLES: usize = 256;
const O7_TOTAL_SAMPLES: usize = O7_QUANTA * O7_QUANTUM_SAMPLES; // 4,096
const O7_VOICES: usize = 24;
const O7_HRIR_TAPS: usize = 16;
const O7_FIR49_TAPS: usize = 49;

/// Prime full-rate 48 kHz delay lengths of D19 (27.1..68.1 ms, total 18,014 Q15 samples = 36,028 B).
const FDN8_PRIME_DELAYS: [usize; 8] = [1301, 1559, 1811, 2081, 2371, 2657, 2963, 3271];
const FDN8_TOTAL_Q15: usize = 1301 + 1559 + 1811 + 2081 + 2371 + 2657 + 2963 + 3271;
const _: () = assert!(FDN8_TOTAL_Q15 == 18_014);
/// First sample of each delay line in the slab.
const FDN8_OFFSETS: [usize; 8] = {
    let mut off = [0usize; 8];
    let mut i = 1;
    while i < 8 {
        off[i] = off[i - 1] + FDN8_PRIME_DELAYS[i - 1];
        i += 1;
    }
    off
};
/// The filter damping both arms use.
const O7_SVF_K: f32 = 0.707;
/// 16-tap symmetric/antisymmetric minimum-phase FOA binaural SH FIR kernels (.rodata).
const FOA_SH_FIR: [[f32; O7_HRIR_TAPS]; 4] = [
    // W (omni symmetric)
    [
        0.38, 0.24, 0.14, 0.08, 0.04, 0.02, 0.01, 0.005, 0.002, 0.001, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0,
    ],
    // X (front-back symmetric pinna cue)
    [
        0.16, 0.12, -0.09, -0.05, 0.03, 0.02, -0.01, -0.005, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0,
    ],
    // Y (left-right antisymmetric ILD+ITD cue)
    [
        0.28, 0.22, 0.14, 0.08, -0.04, -0.03, -0.02, -0.01, 0.005, 0.002, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0,
    ],
    // Z (elevation symmetric pinna notch)
    [
        0.10, -0.08, 0.06, -0.04, 0.02, -0.01, 0.005, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ],
];

impl HiirM7Interp80 {
    fn new() -> Self {
        Self {
            state_l: [0.0; 10],
            state_r: [0.0; 10],
        }
    }

    /// 1-sample 24 kHz -> 2-sample 48 kHz M=7 polyphase allpass interpolation (channel slice of 10).
    #[inline]
    fn process_ch(state: &mut [f32; 10], x: f32, ad: f32) -> (f32, f32) {
        // Even branch (4 cascaded 1st-order allpass stages)
        let mut y0 = x;
        let mut prev_in = state[0];
        state[0] = x;
        for s in 0..4 {
            let c = HIIR_M7_EVEN[s];
            let prev_out = state[1 + s];
            let out = c * (y0 - prev_out) + prev_in + ad;
            prev_in = prev_out;
            state[1 + s] = out;
            y0 = out;
        }
        // Odd branch (3 cascaded 1st-order allpass stages)
        let mut y1 = x;
        let mut prev_in_o = state[5];
        state[5] = x;
        for s in 0..3 {
            let c = HIIR_M7_ODD[s];
            let prev_out = state[6 + s];
            let out = c * (y1 - prev_out) + prev_in_o - ad;
            prev_in_o = prev_out;
            state[6 + s] = out;
            y1 = out;
        }
        (y0, y1)
    }

    #[inline]
    fn interp_stereo(&mut self, xl: f32, xr: f32, ad: f32) -> ((f32, f32), (f32, f32)) {
        let l = Self::process_ch(&mut self.state_l, xl, ad);
        let r = Self::process_ch(&mut self.state_r, xr, ad);
        (l, r)
    }
}

/// Evaluate theoretical complex magnitude |H(w)| of M=7 polyphase halfband at angle w (0..pi)
/// using pure zero-libm det_sin_cos_f32.
fn hiir_m7_mag_at_hz(hz: f32) -> f32 {
    let w = PI_F32 * hz / 24_000.0;
    let (s2, c2) = det_sin_cos_f32(-2.0 * w);
    // Even branch product of (c + z^-2) / (1 + c*z^-2)
    let (mut b0_r, mut b0_i) = (1.0f32, 0.0f32);
    for &a in &HIIR_M7_EVEN {
        let nr = a + c2;
        let ni = s2;
        let dr = 1.0 + a * c2;
        let di = a * s2;
        let den = dr * dr + di * di;
        let qr = (nr * dr + ni * di) / den;
        let qi = (ni * dr - nr * di) / den;
        let tr = b0_r * qr - b0_i * qi;
        let ti = b0_r * qi + b0_i * qr;
        b0_r = tr;
        b0_i = ti;
    }
    // Odd branch: z^-1 * product of (c + z^-2) / (1 + c*z^-2)
    let (s1, c1) = det_sin_cos_f32(-w);
    let (mut b1_r, mut b1_i) = (c1, s1);
    for &a in &HIIR_M7_ODD {
        let nr = a + c2;
        let ni = s2;
        let dr = 1.0 + a * c2;
        let di = a * s2;
        let den = dr * dr + di * di;
        let qr = (nr * dr + ni * di) / den;
        let qi = (ni * dr - nr * di) / den;
        let tr = b1_r * qr - b1_i * qi;
        let ti = b1_r * qi + b1_i * qr;
        b1_r = tr;
        b1_i = ti;
    }
    let hr = 0.5 * (b0_r + b1_r);
    let hi = 0.5 * (b0_i + b1_i);
    det_sqrt_f32(hr * hr + hi * hi)
}

/// Orthogonal dual-room FDN-8 feedback matrix: diag(H_4/2, H_4/2) * Givens(theta).
/// Strictly passive (||y||_2 == ||x||_2) and bitwise 0.0 crossfeed at theta == 0.0.
#[inline]
fn fdn8_ortho_mix(x: [f32; 8], cos_t: f32, sin_t: f32) -> [f32; 8] {
    let mut g = [0.0f32; 8];
    for i in 0..4 {
        let a = x[i];
        let b = x[i + 4];
        g[i] = cos_t * a - sin_t * b;
        g[i + 4] = sin_t * a + cos_t * b;
    }
    let mut y = [0.0f32; 8];
    // Room A: H_4 / 2
    let a01 = g[0] + g[1];
    let s01 = g[0] - g[1];
    let a23 = g[2] + g[3];
    let s23 = g[2] - g[3];
    y[0] = 0.5 * (a01 + a23);
    y[1] = 0.5 * (s01 + s23);
    y[2] = 0.5 * (a01 - a23);
    y[3] = 0.5 * (s01 - s23);

    // Room B: H_4 / 2
    let b01 = g[4] + g[5];
    let d01 = g[4] - g[5];
    let b23 = g[6] + g[7];
    let d23 = g[6] - g[7];
    y[4] = 0.5 * (b01 + b23);
    y[5] = 0.5 * (d01 + d23);
    y[6] = 0.5 * (b01 - b23);
    y[7] = 0.5 * (d01 - d23);
    y
}

/// SoundPatchVm128 opcodes (packed u16: [op:4 | dst:4 | src_a:4 | src_b:4]).
const SP_OP_POLYBLEP_SAW: u16 = 1;
const SP_OP_WHITE_NOISE: u16 = 2;
const SP_OP_ENV_DECAY: u16 = 3;
const SP_OP_PADE_TANH: u16 = 4;
const SP_OP_TPT_SVF: u16 = 5;
const SP_OP_MUL: u16 = 6;
const SP_OP_ADD: u16 = 7;

#[inline]
fn sp_encode(op: u16, dst: u16, a: u16, b: u16) -> u16 {
    ((op & 0xf) << 12) | ((dst & 0xf) << 8) | ((a & 0xf) << 4) | (b & 0xf)
}

impl SoundPatchVm128 {
    fn new_foley_patch(seed: u32, freq_hz: f32) -> Self {
        let mut code = [0u16; 12];
        code[0] = sp_encode(SP_OP_POLYBLEP_SAW, 0, 0, 0);
        code[1] = sp_encode(SP_OP_WHITE_NOISE, 1, 0, 0);
        code[2] = sp_encode(SP_OP_ADD, 2, 0, 1);
        code[3] = sp_encode(SP_OP_TPT_SVF, 3, 2, 0);
        code[4] = sp_encode(SP_OP_PADE_TANH, 4, 3, 0);
        code[5] = sp_encode(SP_OP_ENV_DECAY, 5, 0, 0);
        code[6] = sp_encode(SP_OP_MUL, 0, 4, 5);
        Self {
            phase: [0.0; 4],
            freq_inc: [freq_hz / 48_000.0, 0.0, 0.0, 0.0],
            env: [1.0, 0.9994, 0.0, 0.0],
            svf_ic1: [0.0; 2],
            svf_ic2: [0.0; 2],
            regs: [0.0; 8],
            rng_state: seed | 1,
            op_count: 7,
            active: 1,
            pad: 0,
            code,
        }
    }

    /// The correction and its work.
    #[inline]
    fn polyblep(t: f32, dt: f32) -> (f32, u64) {
        if t < dt {
            let u = t / dt;
            (u + u - u * u - 1.0, 4)
        } else if t > 1.0 - dt {
            let u = (t - 1.0) / dt;
            (u * u + u + u + 1.0, 5)
        } else {
            (0.0, 0)
        }
    }

    /// One sample and its work: the arithmetic of each opcode, where a multiply with the add it feeds, a lone
    /// add, a division and an xorshift step count one each. The filter counts 12, as in both voice loops.
    #[inline]
    fn step_sample(&mut self, ad: f32) -> (f32, u64) {
        if self.active == 0 {
            return (0.0, 0);
        }
        let n = (self.op_count as usize).min(12);
        let mut work = 0u64;
        for i in 0..n {
            let ins = self.code[i];
            let op = (ins >> 12) & 0xf;
            let dst = ((ins >> 8) & 0x7) as usize;
            let a = ((ins >> 4) & 0x7) as usize;
            let b = (ins & 0x7) as usize;
            work += match op {
                SP_OP_POLYBLEP_SAW => {
                    let osc = a & 3;
                    let dt = self.freq_inc[osc];
                    let mut p = self.phase[osc] + dt;
                    if p >= 1.0 {
                        p -= 1.0;
                    }
                    self.phase[osc] = p;
                    let (blep, blep_work) = Self::polyblep(p, dt);
                    let saw = 2.0 * p - 1.0 - blep;
                    self.regs[dst] = saw * 0.45;
                    4 + blep_work
                }
                SP_OP_WHITE_NOISE => {
                    let mut x = self.rng_state;
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    self.rng_state = x;
                    let nf = ((x as i32) as f32) * (1.0 / 2_147_483_648.0);
                    self.regs[dst] = nf * 0.15;
                    5
                }
                SP_OP_ENV_DECAY => {
                    self.env[0] *= self.env[1];
                    self.regs[dst] = self.env[0];
                    1
                }
                SP_OP_PADE_TANH => {
                    self.regs[dst] = det_tanh_pade_f32(self.regs[a] * 1.4);
                    6
                }
                SP_OP_TPT_SVF => {
                    let g = 0.22f32;
                    let k = 0.75f32;
                    let a1 = 1.0 / (1.0 + g * (g + k));
                    let a2 = g * a1;
                    let a3 = g * a2;
                    let v3 = self.regs[a] - self.svf_ic2[0];
                    let v1 = a1 * self.svf_ic1[0] + a2 * v3;
                    let v2 = self.svf_ic2[0] + a2 * self.svf_ic1[0] + a3 * v3;
                    self.svf_ic1[0] = 2.0 * v1 - self.svf_ic1[0] + ad;
                    self.svf_ic2[0] = 2.0 * v2 - self.svf_ic2[0] - ad;
                    self.regs[dst] = v2;
                    12
                }
                SP_OP_MUL => {
                    self.regs[dst] = self.regs[a] * self.regs[b];
                    1
                }
                SP_OP_ADD => {
                    self.regs[dst] = self.regs[a] + self.regs[b];
                    1
                }
                _ => 0,
            };
        }
        (self.regs[0], work)
    }
}

struct O7Workload {
    voice_active_mask: u32,
    voice_g_start: [f32; O7_VOICES], // tan(pi * cutoff / rate) at the first sample
    voice_dg: [f32; O7_VOICES],      // and its step for each sample
    voice_dir: [[f32; 3]; O7_VOICES], // unit (x, y, z)
    voice_itd_samples: [usize; O7_VOICES],
    voice_samples: Vec<f32>,          // [O7_VOICES * O7_TOTAL_SAMPLES]
    foley_pcm_banks: Vec<i16>,        // 4 * 8,192 i16 pre-baked Foley banks (65,536 B, D19:265)
    door_theta_per_q: [f32; O7_QUANTA],
    dense_fdn_mat: [[f32; 8]; 8],
    fir49_taps: [f32; O7_FIR49_TAPS],
    per_voice_hrir_l: [[f32; O7_HRIR_TAPS]; O7_VOICES],
    per_voice_hrir_r: [[f32; O7_HRIR_TAPS]; O7_VOICES],
}

fn build_o7_workload() -> O7Workload {
    let mut rng = SplitMix64::new(0x0707_5A99_410E_0002);
    // Voices 0..12 active spatialized, 12..16 active Foley (PCM bank in base vs SoundPatch VM in v2), 16..24 dormant
    let voice_active_mask: u32 = 0x0000_ffff;
    let mut voice_g_start = [0.0f32; O7_VOICES];
    let mut voice_dg = [0.0f32; O7_VOICES];
    let mut voice_dir = [[0.0f32; 3]; O7_VOICES];
    let mut voice_itd_samples = [0usize; O7_VOICES];
    let mut per_voice_hrir_l = [[0.0f32; O7_HRIR_TAPS]; O7_VOICES];
    let mut per_voice_hrir_r = [[0.0f32; O7_HRIR_TAPS]; O7_VOICES];

    for v in 0..O7_VOICES {
        let (start, end) = (600.0 + (v as f32) * 140.0, 2400.0 + (v as f32) * 210.0);
        voice_g_start[v] = det_tan_half_pi_f32(PI_F32 * start / 48_000.0);
        let g_end = det_tan_half_pi_f32(PI_F32 * end / 48_000.0);
        voice_dg[v] = (g_end - voice_g_start[v]) * (1.0 / (O7_TOTAL_SAMPLES as f32));
        let az = (v as f32) * (TWO_PI_F32 / (O7_VOICES as f32));
        let (sa, ca) = det_sin_cos_f32(az);
        let el = ((v as f32) - 12.0) * 0.04;
        let (se, ce) = det_sin_cos_f32(el);
        voice_dir[v] = [ca * ce, sa * ce, se];
        voice_itd_samples[v] = (det_abs_f32(sa) * 24.0) as usize;
        for t in 0..O7_HRIR_TAPS {
            let sym = FOA_SH_FIR[0][t]
                + voice_dir[v][0] * FOA_SH_FIR[1][t]
                + voice_dir[v][2] * FOA_SH_FIR[3][t];
            let anti = voice_dir[v][1] * FOA_SH_FIR[2][t];
            per_voice_hrir_l[v][t] = sym + anti;
            per_voice_hrir_r[v][t] = sym - anti;
        }
    }

    let mut voice_samples = vec![0.0f32; O7_VOICES * O7_TOTAL_SAMPLES];
    for v in 0..12 {
        let inc = (220.0 + (v as f32) * 53.0) * (TWO_PI_F32 / 48_000.0);
        for n in 0..O7_TOTAL_SAMPLES {
            let (s, _) = det_sin_cos_f32((n as f32) * inc);
            voice_samples[v * O7_TOTAL_SAMPLES + n] = s * 0.12;
        }
    }
    // Pre-baked 4 * 8,192-sample i16 Foley variation banks (65,536 B) matching v2's 4 SoundPatch voices!
    let mut foley_pcm_banks = vec![0i16; 4 * 8192];
    let freqs = [185.0f32, 240.0, 310.0, 415.0];
    let seeds = [0x11u32, 0x22, 0x33, 0x44];
    for p in 0..4 {
        let mut vm = SoundPatchVm128::new_foley_patch(seeds[p], freqs[p]);
        for n in 0..8192usize {
            let ad = if (n & 1) == 0 { ANTI_DENORMAL_EPS } else { -ANTI_DENORMAL_EPS };
            let (y, _) = vm.step_sample(ad);
            foley_pcm_banks[p * 8192 + n] =
                det_clamp_f32(y * 0.12 * 32767.0, -32767.0, 32767.0) as i16;
        }
    }

    let mut door_theta_per_q = [0.0f32; O7_QUANTA];
    for q in 0..O7_QUANTA {
        door_theta_per_q[q] = (q as f32) * (PI_F32 * 0.25 / (O7_QUANTA as f32));
    }

    // Orthogonal dense 8x8 matrix (H_8 / sqrt(8)) for the baseline FDN
    let mut dense_fdn_mat = [[0.0f32; 8]; 8];
    let inv_s8 = 1.0 / det_sqrt_f32(8.0);
    for r in 0..8usize {
        for c in 0..8usize {
            let parity = (r & c).count_ones() & 1;
            dense_fdn_mat[r][c] = if parity == 0 { inv_s8 } else { -inv_s8 };
        }
    }

    let mut fir49_taps = [0.0f32; O7_FIR49_TAPS];
    for i in 0..O7_FIR49_TAPS {
        let d = (i as f32) - 24.0;
        fir49_taps[i] = if i == 24 {
            0.3333333
        } else {
            let (s, _) = det_sin_cos_f32(PI_F32 * d / 3.0);
            (s / (PI_F32 * d)) * (0.54 + 0.46 * det_sin_cos_f32(PI_F32 * d / 24.0).1)
        };
    }
    let _ = rng.next_u64();

    O7Workload {
        voice_active_mask,
        voice_g_start,
        voice_dg,
        voice_dir,
        voice_itd_samples,
        voice_samples,
        foley_pcm_banks,
        door_theta_per_q,
        dense_fdn_mat,
        fir49_taps,
        per_voice_hrir_l,
        per_voice_hrir_r,
    }
}

struct O7BaselineState {
    ic1: [f32; O7_VOICES],
    ic2: [f32; O7_VOICES],
    itd_hist: [[f32; 32]; O7_VOICES],            // 3,072 B per-voice ITD delay lines
    hrir_hist: [[f32; O7_HRIR_TAPS]; O7_VOICES], // 1,536 B
    fir_hist: [f32; O7_FIR49_TAPS],
    fdn_delays: Vec<f32>, // FDN8_TOTAL_Q15 f32 samples
    fdn_pos: [usize; 8],
    // Outputs, the same size on both arms and not billed
    out_l: Vec<f32>,
    out_r: Vec<f32>,
    dry_l: Vec<f32>, // the HRIR sum without the ITD tap, which v2 has not
    dry_r: Vec<f32>,
    itd_peak: f32,
}

impl O7BaselineState {
    fn new() -> Self {
        Self {
            ic1: [0.0; O7_VOICES],
            ic2: [0.0; O7_VOICES],
            itd_hist: [[0.0; 32]; O7_VOICES],
            hrir_hist: [[0.0; O7_HRIR_TAPS]; O7_VOICES],
            fir_hist: [0.0; O7_FIR49_TAPS],
            fdn_delays: vec![0.0; FDN8_TOTAL_Q15],
            fdn_pos: [0; 8],
            out_l: vec![0.0; O7_TOTAL_SAMPLES],
            out_r: vec![0.0; O7_TOTAL_SAMPLES],
            dry_l: vec![0.0; O7_TOTAL_SAMPLES],
            dry_r: vec![0.0; O7_TOTAL_SAMPLES],
            itd_peak: 0.0,
        }
    }

    /// One sample of the dense 8x8 network: read, mix, write, then advance.
    #[inline]
    fn fdn_step(&mut self, mat: &[[f32; 8]; 8], inject: [f32; 8]) -> [f32; 8] {
        let rd: [f32; 8] = std::array::from_fn(|lane| self.fdn_delays[FDN8_OFFSETS[lane] + self.fdn_pos[lane]]);
        for lane in 0..8 {
            let mut sum = 0.0f32;
            for c in 0..8 {
                sum += mat[lane][c] * rd[c];
            }
            let p = self.fdn_pos[lane];
            self.fdn_delays[FDN8_OFFSETS[lane] + p] = sum * 0.88 + inject[lane];
            self.fdn_pos[lane] = if p + 1 == FDN8_PRIME_DELAYS[lane] { 0 } else { p + 1 };
        }
        rd
    }
}

/// Per-voice coefficients live in the workload; the baseline needs them all, so they are billed here.
fn o7_base_bytes(wl: &O7Workload, st: &O7BaselineState) -> u64 {
    let positions = 3 * size_of::<usize>(); // HRIR, ITD and FIR cursors
    let state = size_of_val(&st.ic1)
        + size_of_val(&st.ic2)
        + size_of_val(&st.itd_hist)
        + size_of_val(&st.hrir_hist)
        + size_of_val(&st.fir_hist)
        + size_of_val(&st.fdn_delays[..])
        + size_of_val(&st.fdn_pos)
        + positions;
    let coefficients = size_of_val(&wl.voice_g_start)
        + size_of_val(&wl.voice_dg)
        + size_of_val(&wl.per_voice_hrir_l)
        + size_of_val(&wl.per_voice_hrir_r)
        + size_of_val(&wl.dense_fdn_mat)
        + size_of_val(&wl.fir49_taps)
        + size_of_val(&wl.voice_itd_samples);
    (state + coefficients) as u64
}

/// The 16 active voices, each with a ramped SVF, a 32-sample ITD line and a 16-tap stereo HRIR, then a 49-tap FIR
/// guard and a dense 8x8 f32 FDN. Work: one for each multiply-add, 12 for a filter. Neither arm counts its source
/// and output gains and its bus sums, and the ITD tap, which v2 has not, is not counted here.
fn run_o7_baseline(wl: &O7Workload, st: &mut O7BaselineState) -> (u64, u64) {
    st.ic1 = [0.0; O7_VOICES];
    st.ic2 = [0.0; O7_VOICES];
    st.itd_hist = [[0.0; 32]; O7_VOICES];
    st.hrir_hist = [[0.0; O7_HRIR_TAPS]; O7_VOICES];
    st.fir_hist = [0.0; O7_FIR49_TAPS];
    st.fdn_delays.fill(0.0);
    st.fdn_pos = [0; 8];
    st.itd_peak = 0.0;

    let mut work = 0u64;
    let mut hr_pos = 0usize;
    let mut itd_pos = 0usize;
    let mut fir_pos = 0usize;

    for n in 0..O7_TOTAL_SAMPLES {
        let mut dry_l = 0.0f32;
        let mut dry_r = 0.0f32;
        let mut itd_l = 0.0f32;
        let mut wet_in = 0.0f32;

        for v in (0..O7_VOICES).filter(|v| wl.voice_active_mask >> v & 1 != 0) {
            let g = wl.voice_g_start[v] + wl.voice_dg[v] * (n as f32);
            let a1 = 1.0 / (1.0 + g * (g + O7_SVF_K));
            let a2 = g * a1;
            let a3 = g * a2;
            // Voices 12..16 play the pre-baked i16 Foley banks
            let x = if (12..16).contains(&v) {
                let bank = v - 12;
                f32::from(wl.foley_pcm_banks[bank * 8192 + (n & 8191)]) * (1.0 / 32767.0)
            } else {
                wl.voice_samples[v * O7_TOTAL_SAMPLES + n]
            };
            let v3 = x - st.ic2[v];
            let v1 = a1 * st.ic1[v] + a2 * v3;
            let v2 = st.ic2[v] + a2 * st.ic1[v] + a3 * v3;
            st.ic1[v] = 2.0 * v1 - st.ic1[v];
            st.ic2[v] = 2.0 * v2 - st.ic2[v];
            wet_in += v2;

            // Per-voice 32-sample ITD delay + 16-tap stereo HRIR convolution
            st.itd_hist[v][itd_pos] = v2;
            itd_l += st.itd_hist[v][(itd_pos + 32 - wl.voice_itd_samples[v]) & 31] * 0.05;
            st.hrir_hist[v][hr_pos] = v2;
            for tap in 0..O7_HRIR_TAPS {
                let h = st.hrir_hist[v][(hr_pos + O7_HRIR_TAPS - tap) & (O7_HRIR_TAPS - 1)];
                dry_l += h * wl.per_voice_hrir_l[v][tap];
                dry_r += h * wl.per_voice_hrir_r[v][tap];
            }
            work += 12 + (O7_HRIR_TAPS * 2) as u64;
        }
        hr_pos = (hr_pos + 1) & (O7_HRIR_TAPS - 1);
        itd_pos = (itd_pos + 1) & 31;

        // 49-tap FIR anti-alias guard
        st.fir_hist[fir_pos] = wet_in * 0.25;
        let mut guarded = 0.0f32;
        for tap in 0..O7_FIR49_TAPS {
            let idx = (fir_pos + O7_FIR49_TAPS - tap) % O7_FIR49_TAPS;
            guarded += st.fir_hist[idx] * wl.fir49_taps[tap];
        }
        fir_pos = (fir_pos + 1) % O7_FIR49_TAPS;
        work += O7_FIR49_TAPS as u64;

        let send = guarded * 0.25;
        let rd = st.fdn_step(&wl.dense_fdn_mat, [send, send, send, send, 0.0, 0.0, 0.0, 0.0]);
        work += 64 + 16;

        (st.dry_l[n], st.dry_r[n]) = (dry_l, dry_r);
        st.itd_peak = det_max_f32(st.itd_peak, det_abs_f32(itd_l));
        st.out_l[n] = dry_l + itd_l + 0.2 * (rd[0] + rd[2] + rd[4] + rd[6]);
        st.out_r[n] = dry_r + 0.2 * (rd[1] + rd[3] + rd[5] + rd[7]);
    }
    (o7_digest(0x7007_0001, &st.out_l, &st.out_r), work)
}

fn o7_digest(seed: u64, l: &[f32], r: &[f32]) -> u64 {
    let every_32 = l.iter().zip(r).step_by(32);
    every_32.fold(seed, |d, (&l, &r)| mix_u64(mix_u64(d, u64::from(canon_f32_bits(l))), u64::from(canon_f32_bits(r))))
}

/// The separate buses an export writes. The live path mixes them in the same order.
#[derive(Default)]
struct O7Stems {
    dry_l: Vec<f32>,
    dry_r: Vec<f32>,
    wet_l: Vec<f32>,
    wet_r: Vec<f32>,
    formant_l: Vec<f32>,
    formant_r: Vec<f32>,
}

impl O7Stems {
    fn clear(&mut self) {
        for bus in [&mut self.dry_l, &mut self.dry_r, &mut self.wet_l, &mut self.wet_r, &mut self.formant_l, &mut self.formant_r] {
            bus.clear();
        }
    }

    fn bytes(&self) -> usize {
        let buses = [&self.dry_l, &self.dry_r, &self.wet_l, &self.wet_r, &self.formant_l, &self.formant_r];
        buses.iter().map(|b| b.capacity() * size_of::<f32>()).sum()
    }

    /// The mixed output.
    fn mix(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        (0..self.dry_l.len()).map(|i| {
            (self.dry_l[i] + self.wet_l[i] + self.formant_l[i], self.dry_r[i] + self.wet_r[i] + self.formant_r[i])
        })
    }
}

struct O7V2State {
    svf_banks: [SvfSoA8; 3], // 3 * 224 B = 672 B
    foa: FoaHrtf256,         // 256 B
    foa_pos: usize,
    hiir: HiirM7Interp80, // 80 B
    prev_fl1: f32,
    prev_fr1: f32,
    patches: [SoundPatchVm128; 4], // 512 B
    fdn_q15: Vec<i16>,             // 18,014 * 2 B = 36,028 B
    fdn_pos: [usize; 8],
    fdn_lp: [f32; 8],
    stems: O7Stems, // one quantum of the live mix, 6 * 1,024 B; the baseline mixes sample by sample
    // Outputs, the same size on both arms and not billed
    out_l: Vec<f32>,
    out_r: Vec<f32>,
    dry_l: Vec<f32>,
    dry_r: Vec<f32>,
}

/// After a live run, when the stem buffers have their size. The voice directions are v2's per-voice coefficients.
fn o7_v2_bytes(wl: &O7Workload, st: &O7V2State) -> u64 {
    (size_of_val(&st.svf_banks)
        + size_of_val(&st.foa)
        + size_of_val(&st.foa_pos)
        + size_of_val(&st.hiir)
        + 2 * size_of::<f32>()
        + size_of_val(&st.patches)
        + size_of_val(&st.fdn_q15[..])
        + size_of_val(&st.fdn_pos)
        + size_of_val(&st.fdn_lp)
        + st.stems.bytes()
        + size_of_val(&wl.voice_dir)
        + size_of_val(&FOA_SH_FIR)) as u64
}

fn o7_patches() -> [SoundPatchVm128; 4] {
    [
        SoundPatchVm128::new_foley_patch(0x11, 185.0),
        SoundPatchVm128::new_foley_patch(0x22, 240.0),
        SoundPatchVm128::new_foley_patch(0x33, 310.0),
        SoundPatchVm128::new_foley_patch(0x44, 415.0),
    ]
}

impl O7V2State {
    fn new(wl: &O7Workload) -> Self {
        let zero = SvfSoA8 {
            ic1eq: [0.0; 8],
            ic2eq: [0.0; 8],
            a1: [0.0; 8],
            a2: [0.0; 8],
            a3: [0.0; 8],
            g: [0.0; 8],
            dg: [0.0; 8],
        };
        let mut st = Self {
            svf_banks: [zero; 3],
            foa: FoaHrtf256 {
                sh_hist: [[0.0; 16]; 4],
            },
            foa_pos: 0,
            hiir: HiirM7Interp80::new(),
            prev_fl1: 0.0,
            prev_fr1: 0.0,
            patches: o7_patches(),
            fdn_q15: vec![0i16; FDN8_TOTAL_Q15],
            fdn_pos: [0; 8],
            fdn_lp: [0.0; 8],
            stems: O7Stems::default(),
            out_l: vec![0.0; O7_TOTAL_SAMPLES],
            out_r: vec![0.0; O7_TOTAL_SAMPLES],
            dry_l: vec![0.0; O7_TOTAL_SAMPLES],
            dry_r: vec![0.0; O7_TOTAL_SAMPLES],
        };
        st.start(wl);
        st
    }

    /// Back to the first sample: silence in every history, filters at their start cutoff.
    fn start(&mut self, wl: &O7Workload) {
        for (b, bank) in self.svf_banks.iter_mut().enumerate() {
            bank.ic1eq = [0.0; 8];
            bank.ic2eq = [0.0; 8];
            for lane in 0..8 {
                let g = wl.voice_g_start[b * 8 + lane];
                let a1 = 1.0 / (1.0 + g * (g + O7_SVF_K));
                bank.g[lane] = g;
                bank.dg[lane] = wl.voice_dg[b * 8 + lane];
                bank.a1[lane] = a1;
                bank.a2[lane] = g * a1;
                bank.a3[lane] = g * g * a1;
            }
        }
        self.foa.sh_hist = [[0.0; 16]; 4];
        self.foa_pos = 0;
        self.hiir = HiirM7Interp80::new();
        self.prev_fl1 = 0.0;
        self.prev_fr1 = 0.0;
        self.patches = o7_patches();
        self.fdn_q15.fill(0);
        self.fdn_pos = [0; 8];
        self.fdn_lp = [0.0; 8];
    }

    /// One sample of the Q15 prime-delay network with diag(H_4/2, H_4/2) * Givens(theta): read, damp, mix, write,
    /// then advance.
    #[inline]
    fn fdn_step(&mut self, inject: [f32; 8], cos_t: f32, sin_t: f32, ad: f32) -> [f32; 8] {
        let mut rd = [0.0f32; 8];
        for lane in 0..8 {
            let s = f32::from(self.fdn_q15[FDN8_OFFSETS[lane] + self.fdn_pos[lane]]) * (1.0 / 32768.0);
            // Passive 1-pole HF air damping + anti-denormal
            let lp = 0.72 * s + 0.28 * self.fdn_lp[lane] + ad;
            self.fdn_lp[lane] = lp;
            rd[lane] = lp;
        }
        let mixed = fdn8_ortho_mix(rd, cos_t, sin_t);
        for lane in 0..8 {
            let p = self.fdn_pos[lane];
            let fb = mixed[lane] * 0.86 + inject[lane];
            self.fdn_q15[FDN8_OFFSETS[lane] + p] = det_clamp_f32(fb * 32767.0, -32767.0, 32767.0) as i16;
            self.fdn_pos[lane] = if p + 1 == FDN8_PRIME_DELAYS[lane] { 0 } else { p + 1 };
        }
        rd
    }

    /// Renders frames `from..to` onto the end of `stems`. Everything that lasts longer than the call is in `self`.
    /// Work: one for each multiply-add, scalar, by the rule of the baseline. The patches count their own.
    fn render(&mut self, wl: &O7Workload, from: usize, to: usize, stems: &mut O7Stems) -> u64 {
        let mut work = 0u64;
        let (mut sin_t, mut cos_t) = det_sin_cos_f32(wl.door_theta_per_q[from / O7_QUANTUM_SAMPLES]);
        for n in from..to {
            if n % O7_QUANTUM_SAMPLES == 0 {
                (sin_t, cos_t) = det_sin_cos_f32(wl.door_theta_per_q[n / O7_QUANTUM_SAMPLES]);
            }
            let ad = if (n & 1) == 0 { ANTI_DENORMAL_EPS } else { -ANTI_DENORMAL_EPS };
            let mut foa = [0.0f32; 4]; // W, X, Y, Z

            // Active-bus-gated SoA-8 Cytomic TPT-SVF (the dormant bank 2 is skipped)
            for bank in 0..3 {
                if (wl.voice_active_mask >> (bank * 8)) & 0xff == 0 {
                    continue;
                }
                let mut voice_in = [0.0f32; 8];
                for (lane, x) in voice_in.iter_mut().enumerate() {
                    let v = bank * 8 + lane;
                    *x = if v < 12 {
                        wl.voice_samples[v * O7_TOTAL_SAMPLES + n]
                    } else {
                        let (ps, pw) = self.patches[v - 12].step_sample(ad);
                        work += pw;
                        ps * 0.12
                    };
                }
                // Vectorizable SoA-8 TPT-SVF with smooth per-sample g += dg & Newton a1 (zero fdiv, zero zipper!)
                let sb = &mut self.svf_banks[bank];
                for lane in 0..8 {
                    let g = sb.g[lane];
                    sb.g[lane] = g + sb.dg[lane];
                    let denom = 1.0 + g * (g + O7_SVF_K);
                    let a1_prev = sb.a1[lane];
                    let a1 = a1_prev * (2.0 - a1_prev * denom);
                    let a2 = g * a1;
                    let a3 = g * a2;
                    sb.a1[lane] = a1;
                    sb.a2[lane] = a2;
                    sb.a3[lane] = a3;
                    let v3 = voice_in[lane] - sb.ic2eq[lane];
                    let v1 = a1 * sb.ic1eq[lane] + a2 * v3;
                    let v2 = sb.ic2eq[lane] + a2 * sb.ic1eq[lane] + a3 * v3;
                    sb.ic1eq[lane] = 2.0 * v1 - sb.ic1eq[lane] + ad;
                    sb.ic2eq[lane] = 2.0 * v2 - sb.ic2eq[lane] - ad;

                    // Encode into shared 4-channel FOA B-format
                    let dir = &wl.voice_dir[bank * 8 + lane];
                    foa[0] += v2;
                    foa[1] += v2 * dir[0];
                    foa[2] += v2 * dir[1];
                    foa[3] += v2 * dir[2];
                }
                work += 8 * (12 + 4); // eight voices: filter and FOA encode
            }

            // Shared 4-channel FOA 16-tap binaural HRTF decode
            for (hist, x) in self.foa.sh_hist.iter_mut().zip(foa) {
                hist[self.foa_pos] = x;
            }
            let hist = &self.foa.sh_hist;
            let mut sym_acc = 0.0f32;
            let mut anti_acc = 0.0f32;
            for tap in 0..O7_HRIR_TAPS {
                let idx = (self.foa_pos + O7_HRIR_TAPS - tap) & (O7_HRIR_TAPS - 1);
                sym_acc += hist[0][idx] * FOA_SH_FIR[0][tap]
                    + hist[1][idx] * FOA_SH_FIR[1][tap]
                    + hist[3][idx] * FOA_SH_FIR[3][tap];
                anti_acc += hist[2][idx] * FOA_SH_FIR[2][tap];
            }
            self.foa_pos = (self.foa_pos + 1) & (O7_HRIR_TAPS - 1);
            work += (O7_HRIR_TAPS * 4) as u64;
            stems.dry_l.push(sym_acc + anti_acc);
            stems.dry_r.push(sym_acc - anti_acc);

            let send = foa[0] * 0.12;
            let rd = self.fdn_step([send, send, send, send, 0.0, 0.0, 0.0, 0.0], cos_t, sin_t, ad);
            // damping 16, rotation 16, two H_4/2 24, feedback and send 16, Q15 in and out 16
            work += 16 + 16 + 24 + 16 + 16;
            stems.wet_l.push(0.2 * (rd[0] + rd[2] + rd[4] + rd[6]));
            stems.wet_r.push(0.2 * (rd[1] + rd[3] + rd[5] + rd[7]));

            // M=7 HIIR 2x interpolator strictly for < 8 kHz FormantSynth:
            // emit (fl0, fr0) on even sample and stored (fl1, fr1) on odd sample (zero 24 kHz zero-stuffing image!)
            let (fl, fr) = if (n & 1) == 0 {
                let ((fl0, fl1), (fr0, fr1)) = self.hiir.interp_stereo(send * 0.05, send * 0.05, ad);
                (self.prev_fl1, self.prev_fr1) = (fl1, fr1);
                work += 14;
                (fl0, fr0)
            } else {
                (self.prev_fl1, self.prev_fr1)
            };
            stems.formant_l.push(fl * 0.01);
            stems.formant_r.push(fr * 0.01);
        }
        work
    }
}

/// UX5: the callback pulls 256 frames and mixes them at once.
fn run_o7_v2_live(wl: &O7Workload, st: &mut O7V2State) -> (u64, u64) {
    st.start(wl);
    let mut work = 0u64;
    let mut stems = std::mem::take(&mut st.stems);
    for q in 0..O7_QUANTA {
        let from = q * O7_QUANTUM_SAMPLES;
        stems.clear();
        work += st.render(wl, from, from + O7_QUANTUM_SAMPLES, &mut stems);
        st.dry_l[from..from + O7_QUANTUM_SAMPLES].copy_from_slice(&stems.dry_l);
        st.dry_r[from..from + O7_QUANTUM_SAMPLES].copy_from_slice(&stems.dry_r);
        for (i, (l, r)) in stems.mix().enumerate() {
            (st.out_l[from + i], st.out_r[from + i]) = (l, r);
        }
    }
    st.stems = stems;
    (o7_digest(0x7007_0002, &st.out_l, &st.out_r), work)
}

/// FM5: an export renders whole stems in blocks of `block` frames, which do not line up with the control quanta,
/// and mixes them at the end.
fn render_o7_offline(wl: &O7Workload, st: &mut O7V2State, block: usize) -> (Vec<f32>, Vec<f32>) {
    st.start(wl);
    let mut stems = O7Stems::default();
    let mut from = 0usize;
    while from < O7_TOTAL_SAMPLES {
        let to = (from + block).min(O7_TOTAL_SAMPLES);
        st.render(wl, from, to, &mut stems);
        from = to;
    }
    stems.mix().unzip()
}

/// Largest dry difference between the two arms: the 16-bit Foley banks against the live patches, and Newton steps
/// against divisions in the filter ramp.
const O7_MAX_DRY_ERROR: f32 = 1.0e-4;

/// Largest dry error on either ear, and the peak of the ITD tap that only the baseline has.
fn o7_dry_error(base: &O7BaselineState, v2: &O7V2State) -> (f32, f32) {
    let peak = |a: &[f32], b: &[f32]| a.iter().zip(b).fold(0.0f32, |m, (x, y)| det_max_f32(m, det_abs_f32(x - y)));
    let err = det_max_f32(peak(&base.dry_l, &v2.dry_l), peak(&base.dry_r, &v2.dry_r));
    (err, base.itd_peak)
}

fn verify_o7_dsp_invariants() -> (bool, bool, bool, bool, bool) {
    // 1. Closed-door theta = 0.0 isolation: Room B output is bitwise 0.0 when exciting Room A
    let room_a_only = [0.6f32, -0.4, 0.3, -0.2, 0.0, 0.0, 0.0, 0.0];
    let (s0, c0) = det_sin_cos_f32(0.0);
    let out_closed = fdn8_ortho_mix(room_a_only, c0, s0);
    let closed_door_ok = out_closed[4] == 0.0
        && out_closed[5] == 0.0
        && out_closed[6] == 0.0
        && out_closed[7] == 0.0;

    // 2. Passivity / norm preservation across theta in [0, pi/4]
    let mut passive_ok = true;
    let in_norm_sq: f32 = room_a_only.iter().map(|v| v * v).sum();
    for step in 0..=8 {
        let th = (step as f32) * (PI_F32 * 0.25 / 8.0);
        let (st_v, ct_v) = det_sin_cos_f32(th);
        let y = fdn8_ortho_mix(room_a_only, ct_v, st_v);
        let out_norm_sq: f32 = y.iter().map(|v| v * v).sum();
        if det_abs_f32(out_norm_sq - in_norm_sq) > 1e-4 {
            passive_ok = false;
        }
    }

    // 3. Anti-denormal decay check: 4,096 silent tail samples produce 0 NaN/Inf/subnormal
    let mut lp = [1e-20f32; 8];
    let mut no_subnormal_ok = true;
    for n in 0..4096usize {
        let ad = if (n & 1) == 0 {
            ANTI_DENORMAL_EPS
        } else {
            -ANTI_DENORMAL_EPS
        };
        for lane in 0..8 {
            lp[lane] = 0.85 * lp[lane] + ad;
            let a = det_abs_f32(lp[lane]);
            if !lp[lane].is_finite() || (a > 0.0 && a < MIN_NORMAL_F32) {
                no_subnormal_ok = false;
            }
        }
    }

    // 4. 12 kHz alias proof: full-rate 48 kHz FDN has 0 transition alias;
    //    M=7 24 kHz round-trip aliases at 12 kHz with |H(12k)|^2 ~= 0.5 (-6.02 dBc)!
    let m7_at_12k = hiir_m7_mag_at_hz(12_000.0);
    let m7_roundtrip_12k = m7_at_12k * m7_at_12k; // ~ 0.50 (-6.02 dBc)
    let alias_proof_ok = m7_roundtrip_12k > 0.45 && m7_roundtrip_12k < 0.55;

    // 5. M=7 interpolator stopband on 13..24 kHz <= -88.0 dB (linear <= 4.0e-5)
    let mut stopband_ok = true;
    let mut hz = 13_000.0f32;
    while hz <= 24_000.0 {
        if hiir_m7_mag_at_hz(hz) > 4.0e-5 {
            stopband_ok = false;
            break;
        }
        hz += 250.0;
    }

    (closed_door_ok, passive_ok, no_subnormal_ok, alias_proof_ok, stopband_ok)
}

fn run_kernel_o7() -> KernelReport {
    let wl = build_o7_workload();
    let mut base_st = O7BaselineState::new();
    let mut v2_st = O7V2State::new(&wl);
    let mut offline = O7V2State::new(&wl);

    let (base_dig, base_work) = run_o7_baseline(&wl, &mut base_st);
    let (v2_live_dig, v2_work) = run_o7_v2_live(&wl, &mut v2_st);
    // The export renders stems in blocks of another length and mixes them: every sample must be the same
    let (off_l, off_r) = render_o7_offline(&wl, &mut offline, 1_000);
    let same = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
    let ux5_fm5_parity = same(&v2_st.out_l, &off_l) && same(&v2_st.out_r, &off_r);
    // Dry sound against the per-voice HRIRs, and what the ITD tap that v2 leaves out adds
    let (dry_err, itd_peak) = o7_dry_error(&base_st, &v2_st);
    let dry_ok = dry_err <= O7_MAX_DRY_ERROR;

    let (closed_ok, passive_ok, anti_denorm_ok, alias_ok, stopband_ok) = verify_o7_dsp_invariants();
    let invariant_ok =
        ux5_fm5_parity && dry_ok && closed_ok && passive_ok && anti_denorm_ok && alias_ok && stopband_ok;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        1,
        4,
        || run_o7_baseline(&wl, &mut base_st).0,
        || run_o7_v2_live(&wl, &mut v2_st).0,
    );

    // Filter, delay and coefficient state of each arm. The Foley sounds are an asset and a line of their own.
    let base_bytes = o7_base_bytes(&wl, &base_st);
    let v2_bytes = o7_v2_bytes(&wl, &v2_st);
    let pcm_bytes = size_of_val(&wl.foley_pcm_banks[..]);
    let patch_bytes = size_of_val(&v2_st.patches);
    let digest = mix_u64(
        mix_u64(base_dig, v2_live_dig),
        black_box_u64(base_ret ^ v2_ret),
    );

    KernelReport {
        id: "O7",
        name: "audio_dsp_fdn_hrtf_patch_v2",
        subsystem: "D19/UX5",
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
            "ux5_fm5_eq={} dry_err={:.6}<={} (no ITD tap in v2, peak {:.4}) foley_asset={}B->{}B \
             closed_iso={} passive={} no_subnorm={} alias12k_proof={} m7_sb_88db={}",
            ux5_fm5_parity, dry_err, O7_MAX_DRY_ERROR, itd_peak, pcm_bytes, patch_bytes, closed_ok, passive_ok, anti_denorm_ok, alias_ok, stopband_ok
        ),
    }
}

// ============================================================================
// KERNEL O8: Incremental min-loss + min-distance PortalAcousticCacheV2 + BS3 SO(3)
//            Cross-Realm Link + Score v4.1 Rational Bresenham + Live Menu TTS
// ============================================================================

const O8_ROOMS: usize = 16;
const O8_EMITTERS: usize = 256;
const O8_TICKS: usize = 64;
const O8_SCORE_PULSES: usize = 4096;
const PATH_INVALID: PortalPath32 = PortalPath32 {
    dist_q2: 255,
    loss_db_q1: 255,
    hops_and_flags: 0,
    path_id: 0,
};

impl PortalPath32 {
    #[inline]
    fn new(dist_q2: u8, loss_db_q1: u8, open_direct: bool, exit_portal: u8, hops: u8) -> Self {
        Self {
            dist_q2,
            loss_db_q1,
            hops_and_flags: (hops & 3) | (u8::from(open_direct) << 2) | 8 | (exit_portal << 4),
            path_id: 0,
        }
    }

    #[cfg(test)]
    fn exit_portal(self) -> u8 {
        self.hops_and_flags >> 4
    }

    #[inline]
    fn to_u32(self) -> u32 {
        u32::from_le_bytes([self.dist_q2, self.loss_db_q1, self.hops_and_flags, self.path_id])
    }

    #[inline]
    fn is_valid(self) -> bool {
        (self.hops_and_flags & 8) != 0
    }
}

/// Shortest-arc unsigned azimuth_q8 step (prevents +-pi 255->0 wrap pop!). The step rounds away from
/// zero, so panning reaches its target from both sides.
#[inline]
fn shortest_arc_azimuth_q8(cur: u8, target: u8, step_frac_q8: u8) -> u8 {
    let delta = target.wrapping_sub(cur) as i8;
    let p = i32::from(delta) * i32::from(step_frac_q8);
    let adv = (if p > 0 { (p + 255) >> 8 } else { p >> 8 }) as i8;
    cur.wrapping_add(adv as u8)
}

/// HI3 underwater immersion state machine with +-8 cm waterline hysteresis.
#[inline]
fn update_hi3_submerged(was_submerged: bool, depth_cm: i16) -> bool {
    if was_submerged {
        depth_cm > -8
    } else {
        depth_cm >= 8
    }
}

/// BI6 speed-of-sound deterministic thunder sample arrival (343.0 m/s @ 48 kHz).
#[inline]
fn bi6_thunder_arrival_sample(strike_sample: u64, dist_cm: u64) -> u64 {
    strike_sample + (dist_cm * 48_000) / 34_300
}

#[inline]
fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

impl ScoreClock32 {
    /// Exact rational Bresenham pulse clock for arbitrary milli-BPM (e.g. 137_000 mBPM) and pulses/beat.
    /// Exact step per pulse = 2_880_000_000 / (mbpm * pulses_per_beat) samples at 48 kHz,
    /// reduced by gcd so high-subdivision clocks (e.g. 300_000 mBPM * 65_536) never truncate u32!
    pub fn new(mbpm: u32, pulses_per_beat: u32) -> Self {
        let raw_num = 2_880_000_000u64; // 48_000 * 60 * 1_000
        let raw_den = u64::from(mbpm) * u64::from(pulses_per_beat);
        assert!(raw_den > 0, "ScoreClock32 denominator must be positive");
        let g = gcd_u64(raw_num, raw_den);
        let num = raw_num / g;
        let den = raw_den / g;
        assert!(
            den <= u64::from(u32::MAX),
            "ScoreClock32 reduced denominator {den} exceeds u32::MAX"
        );
        let q = (num / den) as u32;
        let rem = (num % den) as u32;
        Self {
            sample_pos: 0,
            phase_num: 0,
            samples_per_pulse_q: q,
            phase_rem: rem,
            phase_den: den as u32,
            pulse_idx: 0,
        }
    }

    /// Zero-division overflow-proof Bresenham pulse advance (0-sample drift over 200+ hours!).
    #[inline]
    pub fn advance(&mut self) -> u64 {
        let den = u64::from(self.phase_den);
        let rem = u64::from(self.phase_rem);
        let gap = den - rem;
        let carry = if self.phase_num >= gap {
            self.phase_num -= gap;
            1u64
        } else {
            self.phase_num += rem;
            0u64
        };
        self.sample_pos += u64::from(self.samples_per_pulse_q) + carry;
        self.pulse_idx = self.pulse_idx.wrapping_add(1);
        self.sample_pos
    }

    /// Start sample of a pickup of `pickup_pulses` that ends on pulse `exit_pulse`: the sample `advance`
    /// gives for the pulse it starts on, with the same floor.
    #[inline]
    pub fn pickup_start_sample(&self, exit_pulse: u64, pickup_pulses: u32) -> u64 {
        let den = u128::from(self.phase_den);
        let step_num = u128::from(self.samples_per_pulse_q) * den + u128::from(self.phase_rem);
        let start = exit_pulse.saturating_sub(u64::from(pickup_pulses));
        (u128::from(start) * step_num / den) as u64
    }
}

impl LiveMenuTtsVoice128 {
    pub fn new() -> Self {
        Self {
            live_clock_samples: 0,
            f_ic1: [0.0; 3],
            f_ic2: [0.0; 3],
            f_g: [0.048, 0.145, 0.285], // ~730 Hz, 2100 Hz, 4000 Hz vowel formants
            f_k: [0.18, 0.22, 0.26],
            glottal_phase: 0.0,
            pitch_inc: 140.0 / 48_000.0,
            env: 0.0,
            phoneme_samples_rem: 0,
            phoneme_ring: [0; 32],
            ring_head: 0,
            ring_tail: 0,
            active: 0,
            pad: [0; 21],
        }
    }

    pub fn enqueue_phoneme(&mut self, phoneme: u8) {
        let next = (self.ring_tail + 1) & 31;
        if next != self.ring_head {
            self.phoneme_ring[self.ring_tail as usize] = phoneme;
            self.ring_tail = next;
            self.active = 1;
        }
    }

    /// Renders strictly on the continuous live output clock — immune to gameplay pause / co-op hold!
    pub fn render_live_block(&mut self, out: &mut [f32]) -> f32 {
        let mut energy = 0.0f32;
        for (i, slot) in out.iter_mut().enumerate() {
            self.live_clock_samples += 1;
            if self.phoneme_samples_rem == 0 {
                if self.ring_head != self.ring_tail {
                    let ph = self.phoneme_ring[self.ring_head as usize];
                    self.ring_head = (self.ring_head + 1) & 31;
                    self.f_g[0] = 0.032 + f32::from(ph & 7) * 0.008;
                    self.f_g[1] = 0.110 + f32::from((ph >> 3) & 7) * 0.015;
                    self.phoneme_samples_rem = 128;
                    self.env = 0.65;
                } else {
                    self.active = 0;
                    *slot = 0.0;
                    continue;
                }
            }
            self.phoneme_samples_rem -= 1;
            self.glottal_phase += self.pitch_inc;
            if self.glottal_phase >= 1.0 {
                self.glottal_phase -= 1.0;
            }
            let src = (2.0 * self.glottal_phase - 1.0) * self.env;
            let ad = if (i & 1) == 0 {
                ANTI_DENORMAL_EPS
            } else {
                -ANTI_DENORMAL_EPS
            };
            let mut sum = 0.0f32;
            for f in 0..3 {
                let g = self.f_g[f];
                let k = self.f_k[f];
                let a1 = 1.0 / (1.0 + g * (g + k));
                let a2 = g * a1;
                let a3 = g * a2;
                let v3 = src - self.f_ic2[f];
                let v1 = a1 * self.f_ic1[f] + a2 * v3;
                let v2 = self.f_ic2[f] + a2 * self.f_ic1[f] + a3 * v3;
                self.f_ic1[f] = 2.0 * v1 - self.f_ic1[f] + ad;
                self.f_ic2[f] = 2.0 * v2 - self.f_ic2[f] - ad;
                sum += v1 * 0.35;
            }
            *slot = sum;
            energy += sum * sum;
        }
        energy
    }
}

#[derive(Clone, Copy)]
struct PortalEdge {
    to: u8,
    dist_q2: u8,
    loss_q1_db: u8,
    rev: u8, // index of the opposite edge in adj[to]; also the exit portal seen from `to`
}

/// A common offset requires a geometry proof. Other emitter/listener positions supply
/// distances to the directed apertures in source and destination local-ID order.
#[derive(Clone, Copy)]
enum O8Legs {
    Common(u8),
    Apertures { first: [u8; 4], last: [u8; 4], same_room: u8 },
}

#[derive(Clone, Copy)]
struct O8EmitterQuery {
    src_room: u8,
    dst_room: u8,
    plane_slot: u8,
    interior_dist_q2_m: u8,
    hearing_range_q2_m: u8,
    pos_q4: [i16; 3],
    listener_pos_q4: [i16; 3],
}

struct O8Workload {
    adj: [[PortalEdge; 4]; O8_ROOMS],
    adj_len: [u8; O8_ROOMS],
    queries: Vec<O8EmitterQuery>,
    door_events: [(usize, usize, u8); 4], // (tick, room_u, new_loss_q1_db)
    bs3_links: [Bs3PortalLink24; 2],
}

const LISTENER_Q4: [i16; 3] = [16, 0, 48]; // on the exit portal of link 0

/// Identity and x' = -z, z' = x, as `pack_quat_smallest3` (physics_core_v2.rs) encodes them.
const S3_IDENTITY: u32 = 3 << 30 | 512 << 20 | 512 << 10 | 512;
const S3_YAW_90: u32 = 1 << 30 | 512 << 20 | 512 << 10;

fn build_o8_workload() -> O8Workload {
    let mut adj = [[PortalEdge {
        to: 0,
        dist_q2: 0,
        loss_q1_db: 0,
        rev: 0,
    }; 4]; O8_ROOMS];
    let mut adj_len = [0u8; O8_ROOMS];

    let mut add_edge = |u: usize, v: usize, dist_q2: u8, loss_q1: u8| {
        let (lu, lv) = (adj_len[u], adj_len[v]);
        assert!(lu < 4 && lv < 4, "room {u} or {v} has more than 4 portals");
        let e = |to: usize, rev: u8| PortalEdge { to: to as u8, dist_q2, loss_q1_db: loss_q1, rev };
        adj[u][lu as usize] = e(v, lv);
        adj[v][lv as usize] = e(u, lu);
        adj_len[u] += 1;
        adj_len[v] += 1;
    };

    // Embed D18:113 Pareto counterexample directly between rooms 0 and 2:
    // Path A via room 1: 6.0 m (24 q2) / 1.0 dB (2 q1)
    // Path B via room 3: 3.0 m (12 q2) / 4.0 dB (8 q1)
    add_edge(0, 1, 12, 1);
    add_edge(1, 2, 12, 1);
    add_edge(0, 3, 6, 4);
    add_edge(3, 2, 6, 4);

    // Remaining 16-room .icell hall/cathedral topology up to 48+ m range (> 25.5 m old cap!)
    for r in 3..O8_ROOMS - 1 {
        add_edge(r, r + 1, 24 + ((r as u8 & 3) * 4), 2 + (r as u8 & 3));
    }
    add_edge(4, 9, 32, 3);
    add_edge(6, 12, 28, 4);
    add_edge(8, 14, 36, 2);
    add_edge(2, 5, 20, 3);
    add_edge(1, 7, 44, 2);
    add_edge(10, 15, 48, 3);

    let mut rng = SplitMix64::new(0x0808_5A99_410E_0003);
    let mut queries = Vec::with_capacity(O8_EMITTERS);
    // Query 0: D18 Pareto witness (room 0 -> 2, +2m interior = 8 q2, 7m range = 28 q2)
    queries.push(O8EmitterQuery {
        src_room: 0,
        dst_room: 2,
        plane_slot: 0,
        interior_dist_q2_m: 8,
        hearing_range_q2_m: 28,
        pos_q4: [16, 0, 16],
            listener_pos_q4: LISTENER_Q4,
    });
    // Query 1: Genuine > 25.5 m cathedral shout (1 -> 7 -> 8 -> 14 = 44+36+36 = 116 q2 = 29.0 m > 25.5 m!)
    queries.push(O8EmitterQuery {
        src_room: 1,
        dst_room: 14,
        plane_slot: 0,
        interior_dist_q2_m: 8,
        hearing_range_q2_m: 220, // 55.0 m
        pos_q4: [80, 0, 32],
            listener_pos_q4: LISTENER_Q4,
    });
    // Query 2: Cross-realm plane_slot=1 emitter right behind open BS3 portal 0
    queries.push(O8EmitterQuery {
        src_room: 0,
        dst_room: 0,
        plane_slot: 1,
        interior_dist_q2_m: 8,
        hearing_range_q2_m: 64,
        pos_q4: [64, 0, 32], // 4.0 m, 2.0 m in plane 1
            listener_pos_q4: LISTENER_Q4,
    });
    for _ in 3..O8_EMITTERS {
        let src = (rng.next_u32() as u8) & 15;
        let dst = (rng.next_u32() as u8) & 15;
        let plane = if (rng.next_u32() & 31) == 0 { 1 } else { 0 };
        queries.push(O8EmitterQuery {
            src_room: src,
            dst_room: dst,
            plane_slot: plane,
            interior_dist_q2_m: 4 + ((rng.next_u32() as u8) & 15),
            hearing_range_q2_m: 120 + ((rng.next_u32() as u8) & 127),
            pos_q4: [
                ((rng.next_u32() & 255) as i16) - 128,
                0,
                ((rng.next_u32() & 255) as i16) - 128,
            ],
            listener_pos_q4: LISTENER_Q4,
        });
    }

    let bs3_links = [
        Bs3PortalLink24 {
            entry_plane: 1,
            exit_plane: 0,
            open_q8: 255,
            loss_db_q1: 2,
            exit_portal: 7,
            rot_s3: S3_YAW_90,
            entry_pos_q2: [8, 0, 4],
            exit_pos_q2: [4, 0, 12],
            ..Default::default()
        },
        Bs3PortalLink24 {
            entry_plane: 2,
            exit_plane: 0,
            entry_room: 4,
            exit_room: 4,
            open_q8: 0,
            loss_db_q1: 120,
            exit_portal: 8,
            rot_s3: S3_IDENTITY,
            ..Default::default()
        },
    ];

    O8Workload {
        adj,
        adj_len,
        queries,
        door_events: [(16, 5, 10), (32, 5, 2), (48, 9, 14), (56, 9, 3)],
        bs3_links,
    }
}

/// A tie has a deterministic direction even when parallel apertures have equal attenuation.
#[inline]
fn loss_key(p: PortalPath32) -> (u8, u8, u8, u8) {
    (p.loss_db_q1, p.dist_q2, p.hops_and_flags & 3, p.hops_and_flags >> 4)
}

/// Keep the two terminal extrema. Return false if three mutually incomparable costs coexist.
/// Once false the whole source row stays uncertified until its next full rebuild.
#[inline]
fn pareto2_insert(pair: &mut [PortalPath32; 2], cand: PortalPath32) -> bool {
    let [low, short] = *pair;
    let comparable = |p: PortalPath32| {
        (cand.dist_q2 <= p.dist_q2 && cand.loss_db_q1 <= p.loss_db_q1) ||
        (cand.dist_q2 >= p.dist_q2 && cand.loss_db_q1 >= p.loss_db_q1)
    };
    let complete = !short.is_valid() || comparable(low) || comparable(short);
    let near = if short.is_valid() { short } else { low };
    let low = if loss_key(cand) < loss_key(low) { cand } else { low };
    let near = if (cand.dist_q2, loss_key(cand)) < (near.dist_q2, loss_key(near)) { cand } else { near };
    *pair = [low, if near.dist_q2 < low.dist_q2 { near } else { PATH_INVALID }];
    complete
}

/// Visit at most 4 + 16 + 64 directed crossings, preserving the first and last local door IDs.
/// Reject 255 before it can alias a valid sum. Common offsets allow the removal of a
/// round trip to the source (nonnegative costs, fewer hops win ties). Door-specific ones do not.
fn portal_walks<const COMMON: bool>(
    src: usize, adj: &[[PortalEdge; 4]; O8_ROOMS], len: &[u8; O8_ROOMS],
    mut emit: impl FnMut(usize, usize, PortalPath32),
) -> u64 {
    let mut work = 0;
    let edges = |u: usize| &adj[u][..len[u] as usize];
    work += u64::from(len[src]);
    for (first, a) in edges(src).iter().enumerate() {
        if a.dist_q2 == 255 || a.loss_q1_db == 255 { continue; }
        let u = a.to as usize;
        emit(u, first, PortalPath32::new(a.dist_q2, a.loss_q1_db, a.loss_q1_db <= 6, a.rev, 1));
        work += u64::from(len[u]);
        for b in edges(u) {
            let Some(d) = add_q(a.dist_q2, b.dist_q2) else { continue };
            let Some(l) = add_q(a.loss_q1_db, b.loss_q1_db) else { continue };
            let v = b.to as usize;
            if COMMON && v == src { continue; }
            emit(v, first, PortalPath32::new(d, l, false, b.rev, 2));
            work += u64::from(len[v]);
            for c in edges(v) {
                let Some(dc) = add_q(d, c.dist_q2) else { continue };
                let Some(lc) = add_q(l, c.loss_q1_db) else { continue };
                emit(c.to as usize, first, PortalPath32::new(dc, lc, false, c.rev, 3));
            }
        }
    }
    work
}

fn compute_pareto_row(
    src: usize,
    adj: &[[PortalEdge; 4]; O8_ROOMS],
    adj_len: &[u8; O8_ROOMS],
    out_row: &mut [[PortalPath32; 2]; O8_ROOMS],
) -> (u64, bool) {
    out_row.fill([PATH_INVALID; 2]);
    out_row[src][0] = PortalPath32::new(0, 0, true, 0, 0);
    let mut complete = true;
    let work = portal_walks::<true>(src, adj, adj_len, |v, _, path| {
        complete &= pareto2_insert(&mut out_row[v], path);
    });
    for (dst, pair) in out_row.iter_mut().enumerate() {
        for (slot, p) in pair.iter_mut().enumerate() {
            if p.is_valid() { p.path_id = dst as u8 | (slot as u8) << 7; }
        }
    }
    (work, complete)
}

/// 255 is "unreachable", so a sum of 255 or more ends the path.
#[inline]
fn add_q(a: u8, b: u8) -> Option<u8> {
    a.checked_add(b).filter(|&v| v < 255)
}

#[inline]
fn select_best_in_range(pair: [PortalPath32; 2], interior_q2: u8, range_q2: u8) -> PortalPath32 {
    let mut best = PATH_INVALID;
    for p in pair {
        if !p.is_valid() {
            continue;
        }
        let Some(tot_d) = add_q(p.dist_q2, interior_q2) else {
            continue;
        };
        if tot_d <= range_q2
            && (!best.is_valid()
                || p.loss_db_q1 < best.loss_db_q1
                || (p.loss_db_q1 == best.loss_db_q1 && tot_d < best.dist_q2))
        {
            best = PortalPath32 { dist_q2: tot_d, ..p };
        }
    }
    best
}

/// D43 publication. With a common offset the least-loss route is conclusive if it fits.
/// The shortest route bounds a miss and is exact at its own range. In the gap, a third
/// route can win. Different endpoint costs can also reorder *every* cached choice.
fn publish_route(
    pair: [PortalPath32; 2], complete: bool, src: usize, dst: usize, legs: O8Legs, range: u8,
    adj: &[[PortalEdge; 4]; O8_ROOMS], len: &[u8; O8_ROOMS], work: &mut u64,
) -> PortalPath32 {
    let limit = range.min(254);
    let (first, last, same) = match legs {
        O8Legs::Common(offset) => {
            let p = select_best_in_range(pair, offset, limit);
            if complete || !p.is_valid() || p.path_id & 128 == 0 || p.dist_q2 == limit {
                return p;
            }
            ([offset; 4], [0; 4], offset)
        }
        O8Legs::Apertures { first, last, same_room } => (first, last, same_room),
    };
    let mut best = if src == dst && same <= limit { PortalPath32::new(same, 0, true, 0, 0) } else { PATH_INVALID };
    *work += portal_walks::<false>(src, adj, len, |v, entry, mut p| {
        if v != dst { return; }
        let exit = (p.hops_and_flags >> 4) as usize;
        let total = u16::from(first[entry]) + u16::from(p.dist_q2) + u16::from(last[exit]);
        if total > u16::from(limit) { return; }
        p.dist_q2 = total as u8;
        if loss_key(p) < loss_key(best) { best = p; }
    });
    // The result is private to this query, never a replacement for a stored room-pair slot.
    if best.is_valid() {
        best.path_id = dst as u8;
        if let O8Legs::Common(offset) = legs {
            let short = pair[1];
            if short.is_valid() && short.loss_db_q1 == best.loss_db_q1 && short.hops_and_flags == best.hops_and_flags
                && add_q(short.dist_q2, offset) == Some(best.dist_q2) { best.path_id = short.path_id; }
        }
    }
    best
}

/// Map a source through every open link from its plane to the listener's plane and keep the
/// lowest (loss, distance); equal keys keep the lower link index. Positions are Q4 metres.
#[inline]
fn resolve_bs3_cross_realm(
    q: &O8EmitterQuery,
    listener_plane: u8,
    links: &[Bs3PortalLink24],
) -> Option<(PortalPath32, [i32; 3])> {
    let mut best: Option<(PortalPath32, [i32; 3])> = None;
    for (li, l) in links.iter().enumerate() {
        if l.open_q8 == 0 || l.entry_plane != q.plane_slot || l.exit_plane != listener_plane {
            continue;
        }
        let r = rot_s3_to_q14(l.rot_s3);
        let d: [i64; 3] =
            std::array::from_fn(|k| i64::from(q.pos_q4[k]) - 4 * i64::from(l.entry_pos_q2[k]));
        let virt: [i64; 3] = std::array::from_fn(|k| {
            let v: i64 = (0..3).map(|c| i64::from(r[k][c]) * d[c]).sum();
            ((v + (1 << 13)) >> 14) + 4 * i64::from(l.exit_pos_q2[k])
        });
        let sq: i64 = (0..3).map(|k| (virt[k] - i64::from(q.listener_pos_q4[k])).pow(2)).sum();
        let root = det_isqrt_u64(sq as u64);
        let dist = (root + u64::from(root * root < sq as u64)).div_ceil(4); // rounded up, as every edge
        if dist > u64::from(q.hearing_range_q2_m.min(254)) || l.loss_db_q1 == 255 {
            continue;
        }
        let mut p = PortalPath32::new(dist as u8, l.loss_db_q1, l.loss_db_q1 <= 6, l.exit_portal, 1);
        p.path_id = 0x40 | li as u8;
        if best.is_none_or(|(b, _)| (p.loss_db_q1, p.dist_q2) < (b.loss_db_q1, b.dist_q2)) {
            best = Some((p, virt.map(|v| v as i32)));
        }
    }
    best
}

/// A door is one portal: both directed edges take the new loss.
fn set_portal_loss(adj: &mut [[PortalEdge; 4]; O8_ROOMS], u: usize, ei: usize, loss: u8) {
    let e = adj[u][ei];
    adj[u][ei].loss_q1_db = loss;
    adj[e.to as usize][e.rev as usize].loss_q1_db = loss;
}

/// Independent oracle: every walk of at most 3 edges, no labels.
fn exhaustive_3hop(adj: &[[PortalEdge; 4]; O8_ROOMS], len: &[u8; O8_ROOMS], src: usize) -> [[(u16, u16); 2]; O8_ROOMS] {
    const NONE: (u16, u16) = (u16::MAX, u16::MAX);
    let mut best = [[NONE; 2]; O8_ROOMS]; // [0] = (loss, dist) minimum, [1] = (dist, loss) minimum
    best[src] = [(0, 0); 2];
    let mut stack = vec![(src, 0u16, 0u16, 0u8)];
    while let Some((u, d, l, hops)) = stack.pop() {
        if hops == 3 {
            continue;
        }
        for e in &adj[u][..len[u] as usize] {
            let (nd, nl, v) = (d + u16::from(e.dist_q2), l + u16::from(e.loss_q1_db), e.to as usize);
            if nd < 255 && nl < 255 {
                best[v][0] = best[v][0].min((nl, nd));
                best[v][1] = best[v][1].min((nd, nl));
                stack.push((v, nd, nl, hops + 1));
            }
        }
    }
    best
}

/// Slot 0 is the least-loss path; slot 1 is the shortest path when it is strictly shorter.
fn cache_matches_oracle(c: &PortalAcousticCacheV2, adj: &[[PortalEdge; 4]; O8_ROOMS], len: &[u8; O8_ROOMS]) -> bool {
    (0..O8_ROOMS).all(|src| {
        let o = exhaustive_3hop(adj, len, src);
        (0..O8_ROOMS).all(|dst| {
            let [p0, p1] = c.pairs[src][dst];
            let [(l0, d0), (d1, l1)] = o[dst];
            let ok0 = p0.is_valid() == (l0 != u16::MAX)
                && (!p0.is_valid() || (u16::from(p0.loss_db_q1), u16::from(p0.dist_q2)) == (l0, d0));
            let ok1 = p1.is_valid() == (d1 < d0)
                && (!p1.is_valid() || (u16::from(p1.dist_q2), u16::from(p1.loss_db_q1)) == (d1, l1));
            ok0 && ok1
        })
    })
}

/// Independent check over all pairs, all ranges and every walk. Retain the two-slot
/// error as a negative control and require exact equality on the published result.
fn max_excess_loss_q1(
    c: &PortalAcousticCacheV2, adj: &[[PortalEdge; 4]; O8_ROOMS], len: &[u8; O8_ROOMS],
) -> Option<(u16, u16)> {
    let mut worst = [0u16; 2];
    for src in 0..O8_ROOMS {
        // Independently rank by (loss, distance, hops, arrival door). Untimed verification only.
        let mut best = vec![[(u16::MAX, 255u8, 255u8, 255u8); 255]; O8_ROOMS];
        best[src][0] = (0, 0, 0, 0);
        let mut stack = vec![(src, 0usize, 0u16, 0u8)];
        while let Some((u, d, l, hops)) = stack.pop() {
            for e in adj[u][..len[u] as usize].iter().filter(|_| hops < 3) {
                let (nd, nl, v) = (d + e.dist_q2 as usize, l + u16::from(e.loss_q1_db), e.to as usize);
                if nd < 255 && nl < 255 {
                    best[v][nd] = best[v][nd].min((nl, nd as u8, hops + 1, e.rev));
                    stack.push((v, nd, nl, hops + 1));
                }
            }
        }
        for dst in 0..O8_ROOMS {
            let mut expected = best[dst][0];
            for range in 0..=254u8 {
                expected = expected.min(best[dst][range as usize]);
                let pair = c.pairs[src][dst];
                let raw = select_best_in_range(pair, 0, range);
                let result = publish_route(pair, c.flags & (1 << (16 + src)) != 0, src, dst, O8Legs::Common(0), range, adj, len, &mut 0);
                for (i, p) in [raw, result].into_iter().enumerate() {
                    if p.is_valid() != (expected.0 != u16::MAX) { return None; }
                    if p.is_valid() {
                        let diff = u16::from(p.loss_db_q1).checked_sub(expected.0)?;
                        worst[i] = worst[i].max(diff);
                        if diff == 0 && (p.dist_q2, p.hops_and_flags & 3, p.hops_and_flags >> 4)
                            != (expected.1, expected.2, expected.3) { return None; }
                    }
                }
            }
        }
    }
    Some((worst[0], worst[1]))
}

/// S95. Routes through 1, 2 and 3 have (distance, loss) = (30,2), (20,5), (10,20).
fn third_path_fixture() -> ([[PortalEdge; 4]; O8_ROOMS], [u8; O8_ROOMS]) {
    let none = PortalEdge { to: 0, dist_q2: 0, loss_q1_db: 0, rev: 0 };
    let mut adj = [[none; 4]; O8_ROOMS];
    let mut len = [0u8; O8_ROOMS];
    for (i, (d, l)) in [(15u8, 1u8), (10, 2), (5, 10)].into_iter().enumerate() {
        let mid = i + 1;
        adj[0][i] = PortalEdge { to: mid as u8, dist_q2: d, loss_q1_db: l, rev: 0 };
        adj[mid] = [PortalEdge { to: 0, dist_q2: d, loss_q1_db: l, rev: i as u8 }, PortalEdge { to: 4, dist_q2: d, loss_q1_db: l + u8::from(i == 1), rev: i as u8 }, none, none];
        adj[4][i] = PortalEdge { to: mid as u8, dist_q2: d, loss_q1_db: l + u8::from(i == 1), rev: 1 };
        len[mid] = 2;
    }
    (len[0], len[4]) = (3, 3);
    (adj, len)
}

struct O8BaselineState {
    adj: [[PortalEdge; 4]; O8_ROOMS],
    rows: [[[PortalPath32; 2]; O8_ROOMS]; O8_ROOMS],
    results: Vec<PortalPath32>,
}

impl O8BaselineState {
    fn new(wl: &O8Workload) -> Self {
        Self {
            adj: wl.adj,
            rows: [[[PATH_INVALID; 2]; O8_ROOMS]; O8_ROOMS],
            results: vec![PATH_INVALID; O8_TICKS * O8_EMITTERS],
        }
    }
}

fn run_o8_baseline(wl: &O8Workload, st: &mut O8BaselineState) -> (u64, u64) {
    st.adj = wl.adj;
    let mut work = 0u64;
    let mut digest = 0x8008_0001u64;

    for tick in 0..O8_TICKS {
        for &(dt, room_u, new_loss) in &wl.door_events {
            if tick == dt {
                set_portal_loss(&mut st.adj, room_u, 0, new_loss);
            }
        }
        // All 16 source rows once a tick, with the search v2 uses, then a lookup for each emitter.
        let mut complete = 0u16;
        for (r, row) in st.rows.iter_mut().enumerate() {
            let (visits, certified) = compute_pareto_row(r, &st.adj, &wl.adj_len, row);
            work += visits;
            complete |= u16::from(certified) << r;
        }
        for (qi, q) in wl.queries.iter().enumerate() {
            let best = if q.plane_slot == 0 {
                work += 1;
                let (src, dst) = (q.src_room as usize, q.dst_room as usize);
                publish_route(st.rows[src][dst], complete & (1 << src) != 0, src, dst,
                    O8Legs::Common(q.interior_dist_q2_m), q.hearing_range_q2_m, &st.adj, &wl.adj_len, &mut work)
            } else if let Some((p, v)) = resolve_bs3_cross_realm(q, 0, &wl.bs3_links) {
                work += 2;
                digest = mix_u64(digest, (v[0] as u64) ^ ((v[2] as u64) << 16));
                p
            } else {
                PATH_INVALID
            };
            st.results[tick * O8_EMITTERS + qi] = best;
            digest = mix_u64(
                digest,
                u64::from(best.to_u32()),
            );
        }
    }

    // Score: one u128 division for each of 4,096 pulses (137 BPM, 4 pulses/beat)
    let den = 137_000u128 * 4u128;
    let mut last_sample = 0u64;
    for p in 1..=O8_SCORE_PULSES as u128 {
        last_sample = (p * 2_880_000_000u128 / den) as u64;
        work += 1;
    }
    digest = mix_u64(digest, last_sample);
    (digest, work)
}

struct O8V2State {
    adj: [[PortalEdge; 4]; O8_ROOMS],
    cache: PortalAcousticCacheV2,
    score: ScoreClock32,
    results: Vec<PortalPath32>,
}

impl O8V2State {
    fn new(wl: &O8Workload) -> Self {
        let mut bs3_links = [Bs3PortalLink24::default(); 8];
        bs3_links[0] = wl.bs3_links[0];
        bs3_links[1] = wl.bs3_links[1];
        Self {
            adj: wl.adj,
            cache: PortalAcousticCacheV2 {
                icell_id: 1,
                sound_portal_rev: 1,
                flags: 0xffff,
                bs3_link_count: 2,
                pairs: [[[PATH_INVALID; 2]; O8_ROOMS]; O8_ROOMS],
                bs3_links,
            },
            score: ScoreClock32::new(137_000, 4),
            results: vec![PATH_INVALID; O8_TICKS * O8_EMITTERS],
        }
    }

    fn rebuild_dirty(&mut self, adj_len: &[u8; O8_ROOMS]) -> u64 {
        let mut work = 0u64;
        let mut m = self.cache.flags & 0xffff;
        self.cache.flags &= !(m | (m << 16));
        while m != 0 {
            let r = m.trailing_zeros() as usize;
            m &= m - 1;
            let (visits, certified) = compute_pareto_row(r, &self.adj, adj_len, &mut self.cache.pairs[r]);
            work += visits;
            self.cache.flags |= u32::from(certified) << (16 + r);
        }
        work
    }

    fn door_changed(&mut self, room: usize, door: usize, len: &[u8; O8_ROOMS]) -> u64 {
        // The changed door consumes one hop. Affected sources are at most two
        // hops from either endpoint in the paired graph. Visit each frontier once.
        let mut dirty = 1u32 << room | 1u32 << self.adj[room][door].to;
        let mut frontier = dirty;
        let mut work = 0;
        for _ in 0..2 {
            let mut next = 0;
            while frontier != 0 {
                let u = frontier.trailing_zeros() as usize;
                frontier &= frontier - 1;
                for e in &self.adj[u][..len[u] as usize] {
                    work += 1;
                    next |= 1u32 << e.to;
                }
            }
            frontier = next & !dirty;
            dirty |= next;
        }
        self.cache.flags |= dirty;
        self.cache.sound_portal_rev += 1;
        work + self.rebuild_dirty(len)
    }
}

fn run_o8_v2(wl: &O8Workload, st: &mut O8V2State) -> (u64, u64) {
    st.adj = wl.adj;
    st.cache.sound_portal_rev = 1;
    st.cache.flags = 0xffff;
    let mut work = st.rebuild_dirty(&wl.adj_len);
    let mut digest = 0x8008_0002u64;

    for tick in 0..O8_TICKS {
        for &(dt, room_u, new_loss) in &wl.door_events {
            if tick == dt {
                set_portal_loss(&mut st.adj, room_u, 0, new_loss);
                work += st.door_changed(room_u, 0, &wl.adj_len);
            }
        }
        // Certified lookup or exact bounded search, plus the BS3 SO(3) cross-realm bridge.
        let links = &st.cache.bs3_links[..st.cache.bs3_link_count as usize];
        for (qi, q) in wl.queries.iter().enumerate() {
            let best = if q.plane_slot == 0 {
                work += 1;
                let (src, dst) = (q.src_room as usize, q.dst_room as usize);
                let complete = st.cache.flags & (1 << (16 + src)) != 0;
                publish_route(st.cache.pairs[src][dst], complete, src, dst,
                    O8Legs::Common(q.interior_dist_q2_m), q.hearing_range_q2_m, &st.adj, &wl.adj_len, &mut work)
            } else if let Some((p, v)) = resolve_bs3_cross_realm(q, 0, links) {
                work += 2;
                digest = mix_u64(digest, (v[0] as u64) ^ ((v[2] as u64) << 16));
                p
            } else {
                PATH_INVALID
            };
            st.results[tick * O8_EMITTERS + qi] = best;
            digest = mix_u64(
                digest,
                u64::from(best.to_u32()),
            );
        }
    }

    // Score v4.1 exact zero-division Bresenham over 4,096 pulses
    st.score = ScoreClock32::new(137_000, 4);
    let mut last_sample = 0u64;
    for _ in 0..O8_SCORE_PULSES {
        last_sample = st.score.advance();
        work += 1;
    }
    digest = mix_u64(digest, last_sample);
    (digest, work)
}

/// Menu speech on the live output clock while gameplay is paused. The baseline has no such voice, so it is
/// checked here and left out of the comparison.
fn render_menu_tts() -> f32 {
    let mut tts = LiveMenuTtsVoice128::new();
    tts.enqueue_phoneme(11);
    tts.enqueue_phoneme(27);
    tts.render_live_block(&mut [0.0; 256])
}

fn verify_o8_score_200h_zero_drift() -> (bool, i64) {
    // 137 BPM quarter-beats over 200 hours = 1,644,000 beats
    // Verify exact Bresenham matches u128 formula with 0-sample drift while f32 drifts > 400 samples!
    let beats = 1_644_000u64;
    let mut clk = ScoreClock32::new(137_000, 1);
    let mut f32_acc = 0.0f32;
    let f32_step = (2_880_000_000.0f64 / 137_000.0f64) as f32;
    for _ in 0..beats {
        clk.advance();
        f32_acc += f32_step;
    }
    let exact = ((u128::from(beats) * 2_880_000_000u128) / 137_000u128) as u64;
    let f32_drift = (f32_acc as i64) - (exact as i64);
    (clk.sample_pos == exact, f32_drift)
}

/// Every pickup that ends on one of the first `pulses` pulses starts on a sample the clock itself gives.
fn pickup_on_pulse_grid(mbpm: u32, pulses_per_beat: u32, pulses: usize) -> bool {
    let mut clock = ScoreClock32::new(mbpm, pulses_per_beat);
    let mut grid = vec![0u64];
    grid.extend((0..pulses).map(|_| clock.advance()));
    (0..=pulses).all(|m| (0..=m.min(16)).all(|k| clock.pickup_start_sample(m as u64, k as u32) == grid[m - k]))
}

fn o8_base_bytes(st: &O8BaselineState) -> u64 {
    (size_of_val(&st.adj) + size_of_val(&st.rows)) as u64
}

fn o8_v2_bytes(st: &O8V2State) -> u64 {
    (size_of_val(&st.adj) + size_of_val(&st.cache) + size_of_val(&st.score)) as u64
}

fn run_kernel_o8() -> KernelReport {
    let wl = build_o8_workload();
    let mut base_st = O8BaselineState::new(&wl);
    let mut v2_st = O8V2State::new(&wl);

    let (base_dig, base_work) = run_o8_baseline(&wl, &mut base_st);
    let (v2_dig, v2_work) = run_o8_v2(&wl, &mut v2_st);
    let tts_energy = render_menu_tts();
    let tts_bits = u64::from(canon_f32_bits(tts_energy));
    let v2_dig = mix_u64(v2_dig, tts_bits);

    // 1. The cached rows give all 16,384 queries the answer of rows built that tick. Both use the same
    //    search, which `cache_matches_oracle` checks against an exhaustive one.
    let portal_parity = base_st.results == v2_st.results;
    let excess = max_excess_loss_q1(&v2_st.cache, &v2_st.adj, &wl.adj_len);
    let (adj, len) = third_path_fixture();
    let mut adverse = v2_st.cache;
    adverse.flags = 0;
    for (src, row) in adverse.pairs.iter_mut().enumerate() {
        let (_, complete) = compute_pareto_row(src, &adj, &len, row);
        adverse.flags |= u32::from(complete) << (16 + src);
    }
    let third = max_excess_loss_q1(&adverse, &adj, &len);
    let exact = matches!(excess, Some((_, 0))) && third == Some((15, 0));
    // An equal offset would falsely bring the 6 m path into range. Charge the first
    // and last legs independently and select the 3 m path through room 3.
    let legs = O8Legs::Apertures { first: [4, 0, 0, 0], last: [4, 0, 0, 0], same_room: 0 };
    let via_three = publish_route(v2_st.cache.pairs[0][2], true, 0, 2, legs, 28, &v2_st.adj, &wl.adj_len, &mut 0);
    let endpoints_ok = (via_three.dist_q2, via_three.loss_db_q1, via_three.hops_and_flags >> 4) == (12, 8, 1);
    // 2. D18 Pareto witness: query 0 selects 3m+2m=5m (20 q2) / 4dB (8 q1) path (valid within 7m!)
    let pareto_witness_ok =
        v2_st.results[0].dist_q2 == 20 && v2_st.results[0].loss_db_q1 == 8;
    // 3. Genuine > 25.5 m (> 102 q2) multi-room path check (proves legacy 25.5 m u8 dm overflow fixed!)
    let lr_entry = v2_st.cache.pairs[1][14][0];
    let long_range_ok = lr_entry.is_valid()
        && lr_entry.dist_q2 > 102
        && v2_st.results[1].is_valid()
        && v2_st.results[1].dist_q2 > 102;
    // 4. Open BS3 cross-realm witness (query 2 audible!) + closed BS3 zero-bleed check
    let bs3_open_ok = v2_st.results[2].is_valid() && v2_st.results[2].loss_db_q1 == 2;
    let closed_q = O8EmitterQuery {
        src_room: 4,
        dst_room: 4,
        plane_slot: 2,
        interior_dist_q2_m: 4,
        hearing_range_q2_m: 120,
        pos_q4: [0, 0, 0],
        listener_pos_q4: [0, 0, 0],
    };
    let bs3_closed_ok = resolve_bs3_cross_realm(&closed_q, 0, &wl.bs3_links).is_none();
    // 5. Score 200h zero-drift + f32 drift negative control
    let (score_zero_drift, f32_drift) = verify_o8_score_200h_zero_drift();
    let f32_drifts_ok = f32_drift.abs() > 400;
    // 6. Pause-immune live-clock ST8 Menu TTS produces non-zero audio
    let tts_ok = tts_energy > 1e-4;
    // 7. Shortest-arc azimuth wrap & HI3 underwater hysteresis
    let az_ok = shortest_arc_azimuth_q8(254, 2, 128) == 0;
    let hi3_ok = !update_hi3_submerged(false, 5)
        && update_hi3_submerged(false, 9)
        && update_hi3_submerged(true, -5)
        && !update_hi3_submerged(true, -9);
    let bi6_ok = bi6_thunder_arrival_sample(10_000, 34_300) == 58_000
        && pickup_on_pulse_grid(137_000, 4, 256);

    let invariant_ok = portal_parity
        && endpoints_ok
        && exact
        && cache_matches_oracle(&v2_st.cache, &v2_st.adj, &wl.adj_len)
        && pareto_witness_ok
        && long_range_ok
        && bs3_open_ok
        && bs3_closed_ok
        && score_zero_drift
        && f32_drifts_ok
        && tts_ok
        && az_ok
        && hi3_ok
        && bi6_ok;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        1,
        5,
        || run_o8_baseline(&wl, &mut base_st).0,
        || mix_u64(run_o8_v2(&wl, &mut v2_st).0, tts_bits),
    );

    // The query results have the same size on both arms and are left out.
    let base_bytes = o8_base_bytes(&base_st);
    let v2_bytes = o8_v2_bytes(&v2_st);
    let digest = mix_u64(
        mix_u64(base_dig, v2_dig),
        black_box_u64(base_ret ^ v2_ret),
    );

    KernelReport {
        id: "O8",
        name: "audio_portal_music_v2",
        subsystem: "D19/D14/D18/D28/D43",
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
            "3-hop search: (cached,published) excess_q1={:?}, third={:?}, published_exact={} \
             same_as_rebuilt_rows={} d18_wit={} bs3_open={} score_200h_drift=0(f32={}) tts_live={:.4}",
            excess, third, endpoints_ok && exact, portal_parity, pareto_witness_ok, bs3_open_ok && bs3_closed_ok, f32_drift, tts_energy
        ),
    }
}

// ============================================================================
// KERNEL O9: Gravity-Deadbanded 2 KiB L1 Foley Spatial Coalescer +
//            O(M) 4p Anchor-Fair Radix Top-16 + Sorted M9 Shatter +
//            TTD Predictive SPSC Prefetcher (<= 1.2358x Clamp, 0 Underruns!)
// ============================================================================

const O9_TICKS: usize = 32;
const O9_CONTACTS_PER_TICK: usize = 512;
const O9_DEADBAND_Q8: i16 = 90; // 0.3516 m/s (rejects 0.32..0.34 m/s resting contacts!)
const O9_STREAMS: usize = 24;
const O9_RING_CAPACITY_FRAMES: u32 = 11_520; // 768 KiB SPSC ring capacity (D19:256)
const O9_STALL_INTERNAL_FRAMES: u32 = 9_216; // 18 pulls * 509 frames rounded to 256-frame quanta
/// 1.2358x, the fastest real-time pitch. ceil(9,216 x 5062 / 4096) = 11,390 frames, plus the 127 read frames
/// of a part-read block (credit returns by whole 128-frame blocks) and 3 interpolation taps = 11,520.
const O9_MAX_PITCH_Q12: u16 = 5062;
const O9_UNREADABLE_FRAMES: u32 = 127 + 3;
const O9_RING_SAMPLES: usize = 16_384; // samples held in each arm's ring
const _: () = assert!(
    O9_RING_CAPACITY_FRAMES - spsc_stall_required_frames(O9_STALL_INTERNAL_FRAMES, O9_MAX_PITCH_Q12)
        >= O9_UNREADABLE_FRAMES
);

/// Exact SPSC stall consumption helper (integer ceiling arithmetic).
#[inline]
const fn spsc_stall_required_frames(internal_frames: u32, pitch_q12: u16) -> u32 {
    let prod = internal_frames as u64 * pitch_q12 as u64;
    ((prod + 4095) >> 12) as u32
}

/// The pitch a real-time stream plays at. A faster request plays at the limit and is counted.
#[inline]
fn realtime_pitch(req_q12: u16, clamped: &mut u32) -> u16 {
    *clamped += u32::from(req_q12 > O9_MAX_PITCH_Q12);
    req_q12.min(O9_MAX_PITCH_Q12)
}

/// One output of D19 NV3 quantization: `a` is the Q30 FIR sum, `d` the difference of two u16 draws, `shift`
/// 0 for Q15 (`2A + D`) and 1 for Q14 (`A + D`). Signed nearest-even division by 65,536, checked for i16.
#[inline]
fn quantize_frame(a: i64, d: i64, shift: u8) -> Option<i16> {
    let n = (a << (1 - shift)) + d;
    let (q, r) = (n >> 16, n & 0xffff);
    i16::try_from(q + i64::from(r > 0x8000 || (r == 0x8000 && q & 1 == 1))).ok()
}

/// Stateless Block-FP HP-TPDF quantization of one block of at most 128 frames (D19:254-255). Returns the
/// finest scale that fits every frame: 0 = Q15, 1 = Q14. A block with a non-finite sample, or one that does
/// not fit Q14, is rejected: `dst` is silence and the result is None. The dither depends only on the stream
/// and the frame number, so the frames do not depend on how workers split a block that fits Q15.
fn quantize_block_hp_tpdf(
    src: &[f32],
    dst: &mut [i16],
    global_sample_base: u64,
    stream_id: u32,
) -> Option<u8> {
    let stream_key = blake3_hash64(stream_id, b"sapphire_q15_hp_tpdf_v2");
    let draw = |idx: u64| (mix_u64(stream_key, idx) & 0xffff) as i64;
    if src.iter().all(|&x| det_abs_f32(x) < 4.0) {
        // false for NaN, so the sums below are finite and small
        for shift in 0..=1u8 {
            let mut prev = draw(global_sample_base.wrapping_sub(1));
            let fits = src.iter().zip(dst.iter_mut()).enumerate().all(|(i, (&x, out))| {
                let cur = draw(global_sample_base + i as u64);
                let a = (f64::from(x) * 1_073_741_824.0) as i64;
                let q = quantize_frame(a, cur - prev, shift);
                prev = cur;
                *out = q.unwrap_or(0);
                q.is_some()
            });
            if fits {
                return Some(shift);
            }
        }
    }
    dst.fill(0);
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShatterRec {
    body_id: u16,
    loudness: u16,
}

struct O9Workload {
    contacts_per_tick: Vec<Vec<FoleyContact16>>,
    m9_history_sorted: Vec<Vec<ShatterRec>>, // 48 sorted existing shatter records/tick
    m9_incoming_sorted: Vec<Vec<ShatterRec>>, // 16 sorted incoming shatter records/tick
    initial_streams: [PrefetchSlot16; O9_STREAMS],
    pcm_block: [f32; 256],
}

fn build_o9_workload() -> O9Workload {
    let mut rng = SplitMix64::new(0x0909_5A99_410E_0004);
    let mut contacts_per_tick = Vec::with_capacity(O9_TICKS);
    let mut m9_history_sorted = Vec::with_capacity(O9_TICKS);
    let mut m9_incoming_sorted = Vec::with_capacity(O9_TICKS);

    for t in 0..O9_TICKS {
        let mut cs = Vec::with_capacity(O9_CONTACTS_PER_TICK);
        // 384 resting-pile contacts at 0.32..0.34 m/s (vel_n_q8 in 82..88 < 90 deadband!)
        for i in 0..384usize {
            cs.push(FoleyContact16 {
                pos_q4: [
                    ((i & 15) as i16) * 4,
                    0,
                    (((i >> 4) & 15) as i16) * 4,
                ],
                vel_n_q8: 82 + ((i & 5) as i16),
                impulse_q8: 120 + ((i & 31) as u16),
                mat_pair: (i & 7) as u16,
                anchor_id: (i & 3) as u8,
                flags: 0,
                fragment_key: (i as u16) + 100,
            });
        }
        // 128 active impacts: Player 0 floods 64 max-impulse explosions, Players 1..3 have 21..22 hits!
        for i in 0..128usize {
            let (anchor, imp) = if i < 64 {
                (0u8, 5000 + ((rng.next_u32() as u16) & 1023))
            } else {
                let a = (1 + ((i - 64) % 3)) as u8;
                (a, 600 + ((rng.next_u32() as u16) & 511))
            };
            cs.push(FoleyContact16 {
                pos_q4: [
                    ((rng.next_u32() & 127) as i16) * 8,
                    0,
                    ((rng.next_u32() & 127) as i16) * 8,
                ],
                vel_n_q8: 220 + ((rng.next_u32() & 255) as i16),
                impulse_q8: imp,
                mat_pair: (rng.next_u32() as u16) & 15,
                anchor_id: anchor,
                flags: 1,
                fragment_key: 1000 + (t as u16) * 200 + (i as u16),
            });
        }
        contacts_per_tick.push(cs);

        // M9 shatter history (48 sorted by body_id) + incoming (16 sorted by body_id)
        let mut hist = Vec::with_capacity(48);
        for k in 0..48usize {
            hist.push(ShatterRec {
                body_id: (k as u16) * 3 + 1,
                loudness: 200 + ((rng.next_u32() as u16) & 255),
            });
        }
        let mut inc = Vec::with_capacity(16);
        for k in 0..16usize {
            inc.push(ShatterRec {
                body_id: (k as u16) * 6 + 1, // overlaps half of hist
                loudness: 220 + ((rng.next_u32() as u16) & 255),
            });
        }
        m9_history_sorted.push(hist);
        m9_incoming_sorted.push(inc);
    }

    let mut initial_streams = [PrefetchSlot16 {
        stream_id: 0,
        pitch_q12: 4096,
        cursor_blk: 0,
        target_blk: 64,
        ttd_quanta: 0,
        avail_frames: 2048,
    }; O9_STREAMS];
    for i in 0..O9_STREAMS {
        let req_pitch = if i == 0 {
            5325 // 1.30x requested -> plays at 5062 (1.2358x)
        } else if i < 6 {
            4915 // 1.20x
        } else {
            3072 + ((i as u16) * 80)
        };
        initial_streams[i] = PrefetchSlot16 {
            stream_id: i as u16,
            pitch_q12: req_pitch,
            cursor_blk: 0,
            target_blk: 64,
            ttd_quanta: 0,
            avail_frames: if i < 4 { 768 } else { 2048 + ((i as u16) * 256) },
        };
    }

    let mut pcm_block = [0.0f32; 256];
    for (i, slot) in pcm_block.iter_mut().enumerate() {
        let (s, _) = det_sin_cos_f32((i as f32) * 0.13);
        *slot = s * 0.6;
    }

    O9Workload {
        contacts_per_tick,
        m9_history_sorted,
        m9_incoming_sorted,
        initial_streams,
        pcm_block,
    }
}

/// Hash map and sort buffer of the reference, kept between ticks.
#[derive(Default)]
struct RefScratch {
    map: std::collections::HashMap<(u8, u64), FoleyContact16>,
    all: Vec<FoleyContact16>,
}

impl RefScratch {
    fn bytes(&self) -> usize {
        self.map.capacity() * size_of::<((u8, u64), FoleyContact16)>()
            + self.all.capacity() * size_of::<FoleyContact16>()
    }
}

struct O9BaselineState {
    scratch: RefScratch,
    underruns: u32,
    clamped: u32,
    kept: Vec<FoleyContact16>,
    shatter_out: Vec<ShatterRec>,
    streams: [PrefetchSlot16; O9_STREAMS],
    f32_ring: Vec<f32>,
}

impl O9BaselineState {
    fn new(wl: &O9Workload) -> Self {
        Self {
            scratch: RefScratch::default(),
            underruns: 0,
            clamped: 0,
            kept: Vec::with_capacity(16),
            shatter_out: Vec::with_capacity(16),
            streams: wl.initial_streams,
            f32_ring: vec![0.0f32; O9_RING_SAMPLES],
        }
    }

    fn bytes(&self) -> u64 {
        (size_of_val(self)
            + self.scratch.bytes()
            + self.kept.capacity() * size_of::<FoleyContact16>()
            + self.shatter_out.capacity() * size_of::<ShatterRec>()
            + self.f32_ring.capacity() * size_of::<f32>()) as u64
    }
}

/// Reference and fair baseline: hash map on the exact key, one full sort, four slots per anchor, then spill.
fn reference_top16(cs: &[FoleyContact16], st: &mut RefScratch, out: &mut Vec<FoleyContact16>) -> (usize, u64) {
    let mut work = 0u64;
    let RefScratch { map, all } = st;
    map.clear();
    for c in cs {
        work += 1;
        if c.vel_n_q8.unsigned_abs() < O9_DEADBAND_Q8 as u16 {
            continue;
        }
        work += 1;
        map.entry((c.anchor_id & 3, c.key()))
            .and_modify(|w: &mut FoleyContact16| {
                if c.before(w) {
                    *w = *c;
                }
            })
            .or_insert(*c);
    }
    all.clear();
    all.extend(map.values());
    all.sort_unstable_by_key(|c| (c.anchor_id, c.fragment_key)); // removes hash order; not billed
    all.sort_by(|a, b| {
        work += 1;
        (b.impulse_q8, a.fragment_key).cmp(&(a.impulse_q8, b.fragment_key))
    });
    out.clear();
    for anchor in 0..4 {
        out.extend(all.iter().filter(|c| c.anchor_id & 3 == anchor).take(4));
    }
    let mut taken = [0u8; 4];
    for c in all.iter() {
        let t = &mut taken[(c.anchor_id & 3) as usize];
        *t += 1;
        if *t > 4 && out.len() < 16 {
            out.push(*c);
        }
        work += 1;
        if out.len() == 16 && taken.iter().all(|&t| t >= 4) {
            break;
        }
    }
    (out.len(), work + out.len() as u64)
}

fn run_o9_baseline(wl: &O9Workload, st: &mut O9BaselineState) -> (u64, u64, u32, Vec<ShatterRec>) {
    let mut work = 0u64;
    let mut digest = 0x9009_0001u64;
    let mut resting_leaked = 0u32;
    let mut last_shatter = Vec::new();
    st.streams = wl.initial_streams;
    (st.underruns, st.clamped) = (0, 0);
    for s in &mut st.streams {
        s.pitch_q12 = realtime_pitch(s.pitch_q12, &mut st.clamped);
    }

    for t in 0..O9_TICKS {
        let cs = &wl.contacts_per_tick[t];
        let (n, w) = reference_top16(cs, &mut st.scratch, &mut st.kept);
        work += w;
        for c in &st.kept[..n] {
            if c.vel_n_q8.unsigned_abs() < O9_DEADBAND_Q8 as u16 {
                resting_leaked += 1;
            }
            digest = mix_u64(digest, u64::from(c.fragment_key) ^ (u64::from(c.impulse_q8) << 16));
        }

        // M9 shatter: a binary search of the sorted history for each incoming record
        st.shatter_out.clear();
        let hist = &wl.m9_history_sorted[t];
        for &inc in &wl.m9_incoming_sorted[t] {
            let mut merged = inc;
            let found = hist.binary_search_by(|h| {
                work += 1;
                h.body_id.cmp(&inc.body_id)
            });
            if let Ok(at) = found {
                merged.loudness = merged.loudness.max(hist[at].loudness);
            }
            st.shatter_out.push(merged);
        }
        if t == O9_TICKS - 1 {
            last_shatter = st.shatter_out.clone();
        }

        // Refill every stream that is under 1,024 frames, with no order between streams
        for s in &mut st.streams {
            work += 1;
            let req = ((256u32 * u32::from(s.pitch_q12)) >> 12) as u16;
            st.underruns += u32::from(s.avail_frames < req);
            s.avail_frames = s.avail_frames.saturating_sub(req);
            if s.avail_frames < 1024 {
                s.avail_frames += 512;
                s.cursor_blk += 1;
                work += 1;
            }
        }
    }

    // f32 copy (2x the bytes of i16)
    st.f32_ring[..256].copy_from_slice(&wl.pcm_block);
    work += 256;
    digest = mix_u64(digest, u64::from(canon_f32_bits(st.f32_ring[127])));
    (digest, work, resting_leaked, last_shatter)
}

struct O9V2State {
    buckets: [FoleyBucket8; 256], // 2,048 B L1 coalescer exact!
    bucket_winner_idx: [u16; 256], // 512 B winning contact index per active bucket (0 duplicate cells!)
    active_slots: [u8; 256],       // 256 B touched bucket slot list
    radix_bins: [[[u16; 16]; 16]; 4], // 2,048 B, contact indices: [anchor][log_bin][slot]
    radix_len: [[u8; 16]; 4],
    radix_taken: [[u8; 16]; 4],
    top16: [FoleyContact16; 16],
    shatter_out: [ShatterRec; 16],
    streams: [PrefetchSlot16; O9_STREAMS],
    q15_ring: [i16; O9_RING_SAMPLES],
    dropped: u32,
    underruns: u32,
    clamped: u32,
    rejected_blocks: u32,
}

const EMPTY_CONTACT: FoleyContact16 = FoleyContact16 {
    pos_q4: [0; 3],
    vel_n_q8: 0,
    impulse_q8: 0,
    mat_pair: 0,
    anchor_id: 0,
    flags: 0,
    fragment_key: 0,
};

impl O9V2State {
    fn new(wl: &O9Workload) -> Self {
        Self {
            buckets: [FoleyBucket8 {
                key_hash32: 0,
                last_tick: 0xffff,
                loudness_q8: 0,
                count: 0,
            }; 256],
            bucket_winner_idx: [0; 256],
            active_slots: [0; 256],
            radix_bins: [[[0; 16]; 16]; 4],
            radix_len: [[0; 16]; 4],
            radix_taken: [[0; 16]; 4],
            top16: [EMPTY_CONTACT; 16],
            shatter_out: [ShatterRec {
                body_id: 0,
                loudness: 0,
            }; 16],
            streams: wl.initial_streams,
            q15_ring: [0; O9_RING_SAMPLES],
            dropped: 0,
            underruns: 0,
            clamped: 0,
            rejected_blocks: 0,
        }
    }
}

/// Coalesces contacts in 2 KiB L1 Morton buckets (strictly 1 winning contact per spatial cell!),
/// buckets unique cell winners into O(M) 4-anchor x 16-bin logarithmic radix, and selects top-16
/// via Pass 1 (4 guaranteed slots/anchor) + Pass 2 (global-priority spill pass when out_n < 16, D43:131).
fn select_foley_top16(
    contacts: &[FoleyContact16],
    tick_u16: u16,
    st: &mut O9V2State,
) -> (usize, [u8; 4], u32, u64) {
    let mut work = 0u64;
    let mut active_len = 0usize;
    let tick_u16 = tick_u16 % 65_535; // 0xffff marks an empty bucket
    if tick_u16 == 0 {
        for b in &mut st.buckets {
            b.last_tick = 0xffff;
        }
    }
    st.radix_len = [[0; 16]; 4];
    st.radix_taken = [[0; 16]; 4];

    for (ci, c) in contacts.iter().enumerate() {
        work += 1;
        if c.vel_n_q8.unsigned_abs() < O9_DEADBAND_Q8 as u16 {
            continue;
        }
        let key = c.key();
        let h = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let base = usize::from(c.anchor_id & 3) << 6;
        let mut slot = usize::MAX;
        let mut quietest = base | (h >> 58) as usize; // the first slot probed: in use this tick when it is read
        for p in 0..64usize {
            work += 1;
            let sl = base | (((h >> 58) as usize + p) & 63);
            let b = st.buckets[sl];
            if b.last_tick != tick_u16 {
                st.active_slots[active_len] = sl as u8;
                active_len += 1;
                st.buckets[sl] = FoleyBucket8 { key_hash32: h as u32, last_tick: tick_u16, loudness_q8: 0, count: 0 };
                st.bucket_winner_idx[sl] = ci as u16;
                slot = sl;
                break;
            }
            let w = &contacts[st.bucket_winner_idx[sl] as usize];
            if b.key_hash32 == h as u32 && w.key() == key {
                slot = sl;
                break;
            }
            if contacts[st.bucket_winner_idx[quietest] as usize].before(w) {
                quietest = sl;
            }
        }
        if slot == usize::MAX {
            st.dropped += 1; // 64 distinct cells for this anchor: the quietest one goes
            if !c.before(&contacts[st.bucket_winner_idx[quietest] as usize]) {
                continue;
            }
            slot = quietest;
            st.buckets[slot].key_hash32 = h as u32;
            st.buckets[slot].count = 0;
            st.bucket_winner_idx[slot] = ci as u16;
        }
        if c.before(&contacts[st.bucket_winner_idx[slot] as usize]) {
            st.bucket_winner_idx[slot] = ci as u16;
        }
        let b = &mut st.buckets[slot];
        b.count = b.count.saturating_add(1);
        b.loudness_q8 = (contacts[st.bucket_winner_idx[slot] as usize].impulse_q8 >> 5).min(255) as u8;
    }

    for i in 0..active_len {
        let ci = st.bucket_winner_idx[st.active_slots[i] as usize];
        let c = contacts[ci as usize];
        let anchor = (c.anchor_id & 3) as usize;
        let bin = (15 - (c.impulse_q8 | 1).leading_zeros() as usize).min(15);
        let len = st.radix_len[anchor][bin] as usize;
        let row = &mut st.radix_bins[anchor][bin];
        let mut at = len;
        while at > 0 && c.before(&contacts[row[at - 1] as usize]) {
            at -= 1;
            work += 1;
        }
        if at < 16 {
            row.copy_within(at..len.min(15), at + 1);
            row[at] = ci;
            st.radix_len[anchor][bin] = (len + 1).min(16) as u8;
        }
        work += 1;
    }

    // Pass 1 selection: 4 guaranteed slots per co-op player
    let mut out_n = 0usize;
    let mut per_anchor = [0u8; 4];
    let mut resting_emitted = 0u32;
    for anchor in 0..4 {
        let mut bin = 16usize;
        while bin > 0 && per_anchor[anchor] < 4 {
            bin -= 1;
            let cnt = st.radix_len[anchor][bin] as usize;
            let mut k = 0usize;
            while k < cnt && per_anchor[anchor] < 4 && out_n < 16 {
                let c = contacts[st.radix_bins[anchor][bin][k] as usize];
                st.top16[out_n] = c;
                out_n += 1;
                per_anchor[anchor] += 1;
                k += 1;
                if c.vel_n_q8.unsigned_abs() < O9_DEADBAND_Q8 as u16 {
                    resting_emitted += 1;
                }
            }
            st.radix_taken[anchor][bin] = k as u8;
        }
    }

    // Pass 2 selection (D43:131 global-priority spill): when out_n < 16, fill remaining slots
    // globally from highest impulse bin down across all anchors without duplicating any picked contact!
    if out_n < 16 {
        let mut bin = 16usize;
        while bin > 0 && out_n < 16 {
            bin -= 1;
            // Merge the four sorted lists so the spill is by global priority, not by anchor number.
            while out_n < 16 {
                let mut pick: Option<(usize, FoleyContact16)> = None;
                for anchor in 0..4 {
                    let k = st.radix_taken[anchor][bin];
                    if k < st.radix_len[anchor][bin] {
                        let c = contacts[st.radix_bins[anchor][bin][k as usize] as usize];
                        if pick.is_none_or(|(_, p)| c.before(&p)) {
                            pick = Some((anchor, c));
                        }
                    }
                }
                let Some((anchor, c)) = pick else { break };
                st.radix_taken[anchor][bin] += 1;
                st.top16[out_n] = c;
                out_n += 1;
                per_anchor[anchor] += 1;
            }
        }
    }

    (out_n, per_anchor, resting_emitted, work + out_n as u64)
}

/// One 256-frame quantum of every stream, then the refills: most urgent of 8 time-to-depletion buckets first,
/// as many 512-frame blocks as the quantum used, never past the ring.
fn prefetch_tick(st: &mut O9V2State) -> u64 {
    let mut work = 0u64;
    let mut urg_mask = [0u32; 8];
    let mut demand = 0u32;
    for (si, s) in st.streams.iter_mut().enumerate() {
        s.pitch_q12 = realtime_pitch(s.pitch_q12, &mut st.clamped); // a live control can raise it
        let req = ((256u32 * u32::from(s.pitch_q12)) >> 12) as u16;
        st.underruns += u32::from(s.avail_frames < req);
        s.avail_frames = s.avail_frames.saturating_sub(req);
        demand += u32::from(req);
        let ttd = ((u32::from(s.avail_frames) << 4) / u32::from(s.pitch_q12.max(1))) as u16;
        s.ttd_quanta = ttd;
        urg_mask[(ttd as usize).min(7)] |= 1u32 << si;
        work += 1;
    }
    let mut refills = 0u32;
    let budget = demand.div_ceil(512); // 13 for the 24-stream workload
    for mut m in urg_mask {
        while m != 0 && refills < budget {
            let s = &mut st.streams[m.trailing_zeros() as usize];
            m &= m - 1;
            work += 1;
            if u32::from(s.avail_frames) + 512 > O9_RING_CAPACITY_FRAMES {
                continue;
            }
            s.avail_frames += 512;
            s.cursor_blk += 1;
            refills += 1;
        }
    }
    work
}

fn run_o9_v2(
    wl: &O9Workload,
    st: &mut O9V2State,
) -> (u64, u64, u32, [u8; 4], [ShatterRec; 16]) {
    let mut work = 0u64;
    let mut digest = 0x9009_0002u64;
    let mut resting_emitted = 0u32;
    let mut last_per_anchor = [0u8; 4];

    for b in &mut st.buckets {
        b.last_tick = 0xffff;
    }
    st.streams = wl.initial_streams;
    (st.dropped, st.underruns, st.clamped, st.rejected_blocks) = (0, 0, 0, 0);
    for s in &mut st.streams {
        // Clamp at admission (D19:256: a stream outlasts a 180.3 ms refill gap)
        s.pitch_q12 = realtime_pitch(s.pitch_q12, &mut st.clamped);
    }

    for t in 0..O9_TICKS {
        let (out_n, per_anchor, rest_n, f_work) =
            select_foley_top16(&wl.contacts_per_tick[t], t as u16, st);
        work += f_work;
        resting_emitted += rest_n;
        last_per_anchor = per_anchor;
        for i in 0..out_n {
            let c = st.top16[i];
            digest = mix_u64(digest, u64::from(c.fragment_key) ^ (u64::from(c.impulse_q8) << 16));
        }

        // 2. Sorted-cursor M9 shatter merge (one two-pointer scan)
        let hist = &wl.m9_history_sorted[t];
        let inc = &wl.m9_incoming_sorted[t];
        let mut hi = 0usize;
        for (ii, &item) in inc.iter().enumerate() {
            while hi < hist.len() && hist[hi].body_id < item.body_id {
                hi += 1;
                work += 1;
            }
            let mut merged = item;
            work += 1;
            if hi < hist.len() && hist[hi].body_id == item.body_id && hist[hi].loudness > merged.loudness {
                merged.loudness = hist[hi].loudness;
            }
            st.shatter_out[ii] = merged;
        }

        // 3. Predictive TTD SPSC prefetcher
        work += prefetch_tick(st);
    }

    // 4. Stateless Q15/Q14 Block-FP HP-TPDF quantization (128-frame blocks, half the bytes of f32)
    let mut scales = [0u64; 2];
    for (b, scale) in scales.iter_mut().enumerate() {
        let r = b * 128..b * 128 + 128;
        let q = quantize_block_hp_tpdf(&wl.pcm_block[r.clone()], &mut st.q15_ring[r.clone()], r.start as u64, 7);
        st.rejected_blocks += u32::from(q.is_none());
        *scale = u64::from(q.unwrap_or(0xff));
        work += 2 * 128; // a draw and a division for each frame
    }
    digest = mix_u64(
        digest,
        (st.q15_ring[127] as u16 as u64) | (scales[0] << 16) | (scales[1] << 24),
    );

    (digest, work, resting_emitted, last_per_anchor, st.shatter_out)
}

fn run_kernel_o9() -> KernelReport {
    let wl = build_o9_workload();
    let mut base_st = O9BaselineState::new(&wl);
    let mut v2_st = O9V2State::new(&wl);

    let (base_dig, base_work, _base_rest, base_shatter) = run_o9_baseline(&wl, &mut base_st);
    let (v2_dig, v2_work, v2_rest, per_anchor, v2_shatter) = run_o9_v2(&wl, &mut v2_st);

    // 1. Resting-pile deadband emits 0 triggers
    let deadband_ok = v2_rest == 0;
    // 2. 4p anchor-fair radix guarantees >= 2 (exact 4) slots per player even under P0 storm
    let fair_ok = per_anchor == [4, 4, 4, 4];
    // 3. Sorted-cursor M9 shatter merge equals a search for each record
    let shatter_ok = base_shatter.as_slice() == &v2_shatter[..];
    // 4. 180.3 ms 18-pull stall: 5062 fits with the 130 frames that cannot be read, 5063 does not, and
    //    1.3x needs 461 frames more than the whole ring
    let stall = |pitch| spsc_stall_required_frames(O9_STALL_INTERNAL_FRAMES, pitch) + O9_UNREADABLE_FRAMES;
    let req_max = stall(O9_MAX_PITCH_Q12);
    let req_130 = ((u64::from(O9_STALL_INTERNAL_FRAMES) * 13 + 9) / 10) as u32; // exact 1.3x = 11,981
    let stall_ok = req_max <= O9_RING_CAPACITY_FRAMES
        && stall(O9_MAX_PITCH_Q12 + 1) > O9_RING_CAPACITY_FRAMES
        && (req_130 - O9_RING_CAPACITY_FRAMES) == 461;
    // 5. Stateless Q15/Q14 Block-FP HP-TPDF quantization bit-exact across worker splits + Q14 overshoot promotion!
    let mut split_q15 = [0i16; 256];
    let split_scales_ok = (0..4).all(|k| {
        let r = k * 64..k * 64 + 64;
        quantize_block_hp_tpdf(&wl.pcm_block[r.clone()], &mut split_q15[r.clone()], r.start as u64, 7) == Some(0)
    });
    let mut hot_src = [0.5f32; 128];
    hot_src[17] = 1.35; // > 1.0 overshoot -> must promote to Q14 (scale_shift == 1) without clipping!
    let mut hot_dst = [0i16; 128];
    let hot_shift = quantize_block_hp_tpdf(&hot_src, &mut hot_dst, 0, 9);
    let q15_split_ok = split_scales_ok
        && split_q15 == v2_st.q15_ring[..256]
        && hot_shift == Some(1)
        && v2_st.rejected_blocks == 0
        && hot_dst[17] > 21_500
        && hot_dst[17] < 22_800;

    let mut refs = Vec::new();
    let mut scratch = RefScratch::default();
    let mut probe = O9V2State::new(&wl);
    let top_ok = wl.contacts_per_tick.iter().enumerate().all(|(t, cs)| {
        let (n, _) = reference_top16(cs, &mut scratch, &mut refs);
        let (m, ..) = select_foley_top16(cs, t as u16, &mut probe);
        n == m && refs[..n].iter().all(|r| probe.top16[..m].contains(r))
    });
    let invariant_ok = top_ok
        && (v2_st.underruns, base_st.underruns) == (0, 0)
        && (v2_st.clamped, base_st.clamped) == (1, 1)
        && deadband_ok && fair_ok && shatter_ok && stall_ok && q15_split_ok;

    let (base_us, v2_us, base_ret, v2_ret) = measure_pair_us(
        1,
        5,
        || run_o9_baseline(&wl, &mut base_st).0,
        || run_o9_v2(&wl, &mut v2_st).0,
    );

    // Allocated state of each arm; the rings hold the same number of samples
    let base_bytes = base_st.bytes();
    let v2_bytes = size_of_val(&v2_st) as u64;
    let digest = mix_u64(
        mix_u64(base_dig, v2_dig),
        black_box_u64(base_ret ^ v2_ret),
    );

    KernelReport {
        id: "O9",
        name: "audio_foley_spsc_prefetch_v2",
        subsystem: "D19/D43",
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
            "deadband_rest={} anchors={:?} m9_exact={} pitch<={} stall+130={}/{}(1.3x short {}) underruns={} \
             clamped={} q15_eq={}; work bills 2 a frame to quantize, 1 to copy f32",
            v2_rest,
            per_anchor,
            shatter_ok,
            O9_MAX_PITCH_Q12,
            req_max,
            O9_RING_CAPACITY_FRAMES,
            req_130 - O9_RING_CAPACITY_FRAMES,
            v2_st.underruns,
            v2_st.clamped,
            q15_split_ok
        ),
    }
}

// ============================================================================
// Public Submodule Entrypoint
// ============================================================================

pub fn run_all() -> Vec<KernelReport> {
    check_abi_layouts();
    vec![
        run_kernel_o6(),
        run_kernel_o7(),
        run_kernel_o8(),
        run_kernel_o9(),
    ]
}

// ============================================================================
// Unit, ABI, Determinism & Negative-Control Tests (>= 16 tests)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    // --- O6 Tests ---

    fn quiet_loops(scores: &[u16]) -> Vec<VirtualVoice32> {
        let heard = scores.len().min(O6_PHYS_SLOTS);
        let mut rng = SplitMix64::new(0x0606);
        let mut voices = Vec::new();
        for e in 0..O6_EMITTERS {
            let score = scores.get(e).copied().unwrap_or(0);
            voices.push(VirtualVoice32 {
                start_sample: O6_T0,
                start_cursor: rng.next_u32() % O6_LOOP_LEN,
                loop_len: O6_LOOP_LEN,
                pitch_q16: 65_536,
                born: (O6_T0 - 1_000) as u32,
                score_q15: score,
                gain_q15: score,
                start_frac_q16: 0,
                phys_slot: if e < heard { e as u8 } else { 0xff },
                state: if e < heard { PHYSICAL } else { VIRTUAL },
            });
        }
        voices
    }

    /// Runs `step` and checks that every voice that left its slot in it has a fade.
    fn faded<T>(bank: &mut VoiceBank, step: impl FnOnce(&mut VoiceBank) -> T) -> T {
        let heard = |b: &VoiceBank| b.phys.map(|e| (e, b.voices.get(e as usize).map(|v| v.born)));
        let (before, fades) = (heard(bank), bank.handoffs.len());
        let out = step(bank);
        let left = before.iter().zip(heard(bank)).filter(|(old, new)| old.0 != NO_ROW && **old != *new).count();
        assert!(left <= bank.handoffs.len() - fades, "{left} voices left their slots, {} fades", bank.handoffs.len() - fades);
        out
    }

    /// Plays `cmds`, all accepted at the start, for `quanta` quanta.
    fn play_quanta(bank: &mut VoiceBank, cmds: &[SharedCtxCmd32], quanta: usize) -> CmdPool {
        let mut pool = CmdPool::new(O6_POOL_ROWS);
        let mut wheel = TimingWheel64::new(O6_POOL_ROWS);
        wheel.reset(O6_T0);
        wheel.accept(&mut pool, cmds, O6_T0).unwrap();
        for q in 0..quanta {
            let now = o6_quantum_start(q);
            wheel.publish(&pool);
            faded(bank, |b| b.begin_quantum(&mut pool, now, &[], &[]));
            wheel.play(&mut pool, now >> 8, |pool, row| faded(bank, |b| b.command(pool, row, now, &mut 0)));
            faded(bank, |b| b.end_quantum(now));
        }
        pool
    }

    #[test]
    fn o6_abi_layouts_and_urgent_lane_preempts_future_start() {
        check_abi_layouts();
        let wl = build_o6_workload();
        let mut base_st = O6BaselineState::new(&wl);
        let mut st = O6V2State::new(&wl);
        run_o6_baseline(&wl, &mut base_st);
        run_o6_v2(&wl, &mut st);
        let mut want: Vec<_> = wl.cmds.iter().chain(&wl.urgent_cmds).collect();
        want.sort_by_key(|c| cmd32_sort_key(c));
        let want: Vec<u64> = want.iter().map(|c| c.occurrence_id).collect();
        assert_eq!(st.delivered, want, "two-pointer Lane 0 + wheel merge must match a full sort");
        assert_eq!(base_st.delivered, want, "the heap baseline too");
        // named witnesses: start@768 < urgent stop@800 < start@>=801, and stop@1020 does not overtake start@768
        let at = |occ: u64| want.iter().position(|&o| o == occ).unwrap();
        let is_start = |c: &&SharedCtxCmd32| c.occurrence_id != 1003 && c.sample_time > O6_T0 + 800;
        let after = wl.cmds.iter().filter(is_start).map(|c| at(c.occurrence_id)).min().unwrap();
        assert!(at(1003) < at(99_999) && at(99_999) < after && at(1003) < at(99_998));
        assert_eq!(st.pool.free_len as usize, O6_POOL_ROWS, "every row came back");
    }

    #[test]
    fn o6_wheel_plays_200_commands_at_one_sample_in_order() {
        let mut pool = CmdPool::new(O6_POOL_ROWS);
        let mut wheel = TimingWheel64::new(O6_POOL_ROWS);
        wheel.reset(O6_T0);
        let mut rng = SplitMix64::new(200);
        let cmds: Vec<_> = (0..200u64)
            .map(|i| o6_cmd(O6_T0 + 77, i, 0, (rng.next_u32() & 7) as u16, (rng.next_u32() & 3) as u8, 0))
            .collect();
        wheel.accept(&mut pool, &cmds, O6_T0).unwrap();
        wheel.publish(&pool);
        let mut got = Vec::new();
        wheel.play(&mut pool, O6_T0 >> 8, |pool, row| got.push(cmd32_sort_key(&pool.rows[row as usize])));
        assert_eq!(got.len(), 200);
        assert!(got.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn o6_wheel_holds_six_and_ten_controls_from_every_offset() {
        // A control is 800 samples. Ten that start 224 samples into a bucket end 8,224 samples ahead.
        for controls in [6u64, 10] {
            for offset in 0..256u64 {
                let start = O6_T0 + offset;
                let mut pool = CmdPool::new(256);
                let mut wheel = TimingWheel64::new(256);
                wheel.reset(O6_T0);
                for k in 0..controls {
                    let group: Vec<_> = [0, 255, 513, 799]
                        .iter()
                        .map(|d| o6_cmd(start + k * 800 + d, k * 1_000 + d, 0, 0, 0, 0))
                        .collect();
                    wheel.accept(&mut pool, &group, O6_T0).unwrap();
                }
                assert_eq!(wheel.later_len, 0);
                let mut n = 0;
                for bucket in O6_T0 >> 8..(O6_T0 >> 8) + 64 {
                    wheel.publish(&pool);
                    wheel.play(&mut pool, bucket, |pool, row| {
                        assert_eq!(pool.rows[row as usize].sample_time >> 8, bucket);
                        n += 1;
                    });
                }
                assert_eq!((n, pool.free_len), (controls * 4, 256));
            }
        }
    }

    #[test]
    fn o6_wheel_keeps_commands_past_the_span_on_the_stage_side() {
        let mut pool = CmdPool::new(8);
        let mut wheel = TimingWheel64::new(8);
        wheel.reset(O6_T0);
        let (inside, outside) = (O6_T0 + 16_383, O6_T0 + 16_384);
        let group = [o6_cmd(inside, 1, 0, 0, 0, 0), o6_cmd(outside, 2, 0, 0, 0, 0)];
        wheel.accept(&mut pool, &group, O6_T0).unwrap();
        assert_eq!((pool.free_len, wheel.later_len), (6, 1), "a command beyond the span holds its pool row");
        assert_eq!(pool.rows[wheel.later as usize].occurrence_id, 2);
        let mut played = Vec::new();
        for q in 0..80 {
            let now = o6_quantum_start(q);
            wheel.offer_later(&mut pool, now);
            wheel.publish(&pool);
            wheel.play(&mut pool, now >> 8, |pool, row| played.push((pool.rows[row as usize].occurrence_id, now)));
            if q == 10 {
                // a command for a sample that has passed goes to Lane 0 and plays in the next quantum
                wheel.accept(&mut pool, &[o6_cmd(now - 700, 3, 0, 0, 0, 0)], now + 256).unwrap();
                assert_eq!(wheel.lane0_len, 1);
            }
        }
        let at = |t: u64| t & !255;
        assert_eq!(played, [(3, o6_quantum_start(11)), (1, at(inside)), (2, at(outside))]);
        assert_eq!((pool.free_len, wheel.later_len), (8, 0));
    }

    #[test]
    fn o6_wheel_bounds_what_waits_beyond_the_span() {
        let mut pool = CmdPool::new(64);
        let mut wheel = TimingWheel64::new(64);
        wheel.reset(O6_T0);
        let far = |n: u64, first: u64| -> Vec<_> {
            (0..n).map(|i| o6_cmd(O6_T0 + 20_000 + i, first + i, 0, 0, 0, 0)).collect()
        };
        let bytes = wheel.bytes() + pool.bytes();
        wheel.accept(&mut pool, &far(15, 0), O6_T0).unwrap();
        // A near command and two far ones for one free place: the whole group is refused
        let mut mixed = far(2, 100);
        mixed.push(o6_cmd(O6_T0 + 10, 102, 0, 0, 0, 0));
        let state = |pool: &CmdPool, wheel: &TimingWheel64| {
            (pool.next.clone(), pool.free_len, wheel.pending, wheel.later, wheel.later_len, wheel.lane0_len)
        };
        let before = state(&pool, &wheel);
        assert_eq!(wheel.accept(&mut pool, &mixed, O6_T0), Err(CmdRefused::LaterFull));
        assert_eq!(state(&pool, &wheel), before);
        wheel.accept(&mut pool, &far(1, 15), O6_T0).unwrap();
        let before = state(&pool, &wheel);
        assert_eq!(wheel.accept(&mut pool, &far(1, 200), O6_T0), Err(CmdRefused::LaterFull));
        assert_eq!(wheel.accept(&mut pool, &vec![far(1, 0)[0]; 100_000], O6_T0), Err(CmdRefused::PoolFull));
        // Sample times at and past the horizon, near the end of u64 too, with a good command before them
        for at in [O6_T0 + LATER_HORIZON, 1 << 63, u64::MAX] {
            let group = [o6_cmd(O6_T0 + 10, 300, 0, 0, 0, 0), o6_cmd(at, 301, 0, 0, 0, 0)];
            assert_eq!(wheel.accept(&mut pool, &group, O6_T0), Err(CmdRefused::TooFar));
        }
        assert_eq!(state(&pool, &wheel), before);
        assert_eq!((wheel.refused, wheel.bytes() + pool.bytes()), (6, bytes), "no refusal and no far command allocates");
        // The far commands leave three quarters of the pool to near ones, and all of them play
        let near: Vec<_> = (0..48).map(|i| o6_cmd(O6_T0 + i, 400 + i, 0, 0, 0, 0)).collect();
        wheel.accept(&mut pool, &near, O6_T0).unwrap();
        let mut n = 0;
        for q in 0..96 {
            let now = o6_quantum_start(q);
            wheel.offer_later(&mut pool, now);
            wheel.publish(&pool);
            wheel.play(&mut pool, now >> 8, |_, _| n += 1);
        }
        assert_eq!((n, pool.free_len, wheel.later_len), (64, 64, 0));
        // The last sample before the horizon is accepted
        let now = o6_quantum_start(96);
        wheel.accept(&mut pool, &[o6_cmd(now + LATER_HORIZON - 1, 500, 0, 0, 0, 0)], now).unwrap();
        assert_eq!(wheel.later_len, 1);
    }

    #[test]
    fn o6_wheel_refuses_rows_that_the_callback_cannot_take() {
        let mut pool = CmdPool::new(64);
        let mut wheel = TimingWheel64::new(64);
        wheel.reset(O6_T0);
        let mut bank = VoiceBank::new(true, &build_o6_workload().initial_voices);
        let good = o6_cmd(O6_T0, 1, 1_023, 60_000, 0, CMD_CUE);
        let mut cases: Vec<_> = (0..8).map(|bit| (SharedCtxCmd32 { flags: 1 << bit, ..good }, bit < 3)).collect();
        cases.push((SharedCtxCmd32 { flags: 7, ..good }, true));
        cases.extend([(0, true), (1_023, true), (1_024, false), (u16::MAX, false)].map(|(emitter_id, ok)| {
            (SharedCtxCmd32 { emitter_id, ..good }, ok)
        }));
        cases.extend((0..=u8::MAX).map(|opcode| (SharedCtxCmd32 { opcode, ..good }, opcode < 4)));
        let mut refused = 0;
        for (q, &(row, ok)) in cases.iter().enumerate() {
            let now = o6_quantum_start(q);
            let row = SharedCtxCmd32 { sample_time: now + 9, ..row };
            // The row in question is the last of a full pool, or one past the span
            let mut group = vec![SharedCtxCmd32 { opcode: 3, sample_time: now, ..good }; 63];
            group.push(row);
            let far = SharedCtxCmd32 { sample_time: now + 20_000, ..row };
            let before = (pool.next.clone(), pool.rows.clone(), pool.free_len, wheel.pending, wheel.lane0);
            if ok {
                wheel.accept(&mut pool, &group, now).unwrap();
            } else {
                refused += 2;
                assert_eq!(wheel.accept(&mut pool, &group, now), Err(CmdRefused::BadRow), "{row:?}");
                assert_eq!(wheel.accept(&mut pool, &[far], now), Err(CmdRefused::BadRow), "{far:?}");
                assert_eq!((pool.next.clone(), pool.rows.clone(), pool.free_len, wheel.pending, wheel.lane0), before);
            }
            wheel.offer_later(&mut pool, now);
            wheel.publish(&pool);
            bank.begin_quantum(&mut pool, now, &[], &[]);
            let mut n = 0;
            wheel.play(&mut pool, now >> 8, |pool, row| {
                bank.command(pool, row, now, &mut 0);
                n += 1;
            });
            bank.end_quantum(now);
            // One steal a quantum always finds a fade slot, so no cue still waits with its row
            assert_eq!((n, pool.free_len, wheel.refused), (if ok { 64 } else { 0 }, 64, refused), "{row:?}");
        }
        assert_eq!(refused, 2 * (5 + 2 + 252));
    }

    #[test]
    fn o6_the_wait_for_lane0_keeps_the_order_of_arrival() {
        for waited in 0..4u64 {
            let mut pool = CmdPool::new(400);
            let mut wheel = TimingWheel64::new(400);
            wheel.reset(O6_T0);
            let first = O6_T0 + 16_384 + 256 * waited;
            let group: Vec<_> = (0..80).map(|i| o6_cmd(first + i, i, 0, 0, 0, CMD_URGENT)).collect();
            wheel.accept(&mut pool, &group, O6_T0).unwrap();
            let mut played = Vec::new();
            for q in 0..70 {
                let now = o6_quantum_start(q);
                wheel.offer_later(&mut pool, now);
                wheel.publish(&pool);
                wheel.play(&mut pool, now >> 8, |pool, row| {
                    played.push((pool.rows[row as usize].occurrence_id, now - (first & !255)));
                });
            }
            let want: Vec<_> = (0..80).map(|i| (i, if i < 64 { 0 } else { 256 })).collect();
            assert_eq!(played, want, "after {waited} quanta");
            assert_eq!((pool.free_len, wheel.later_len), (400, 0));
        }
    }

    #[test]
    fn o6_urgent_commands_from_beyond_the_span_wait_for_room_in_lane0() {
        let mut pool = CmdPool::new(400);
        let mut wheel = TimingWheel64::new(400);
        wheel.reset(O6_T0);
        let group: Vec<_> = (0..80).map(|i| o6_cmd(O6_T0 + 16_384 + i, i, 0, 0, 0, CMD_URGENT)).collect();
        wheel.accept(&mut pool, &group, O6_T0).unwrap();
        let mut played = Vec::new();
        for q in 0..66 {
            let now = o6_quantum_start(q);
            wheel.offer_later(&mut pool, now);
            if q == 1 {
                assert_eq!((wheel.lane0_len, wheel.later_len), (64, 16), "a full Lane 0 keeps the rest waiting");
            }
            wheel.publish(&pool);
            wheel.play(&mut pool, now >> 8, |pool, row| played.push(pool.rows[row as usize].occurrence_id));
        }
        played.sort_unstable();
        assert_eq!(played, (0..80).collect::<Vec<_>>());
        assert_eq!((pool.free_len, wheel.refused), (400, 16 * 64), "each refused retry is counted");
    }

    #[test]
    fn o6_wheel_refuses_a_group_whole_when_the_pool_or_lane0_is_full() {
        let mut pool = CmdPool::new(100);
        let mut wheel = TimingWheel64::new(100);
        wheel.reset(O6_T0);
        let group = |n: u64, first: u64, flags: u8| -> Vec<_> {
            (0..n).map(|i| o6_cmd(O6_T0 + 300 + i, first + i, 0, 0, 0, flags)).collect()
        };
        wheel.accept(&mut pool, &group(30, 0, 0), O6_T0).unwrap();
        wheel.accept(&mut pool, &group(60, 100, CMD_URGENT), O6_T0).unwrap();
        let before = (pool.next.clone(), pool.free_len, wheel.pending, wheel.lane0);
        assert_eq!(wheel.accept(&mut pool, &group(11, 200, 0), O6_T0), Err(CmdRefused::PoolFull));
        assert_eq!(wheel.accept(&mut pool, &group(5, 300, CMD_URGENT), O6_T0), Err(CmdRefused::Lane0Full));
        assert_eq!((pool.next.clone(), pool.free_len, wheel.pending, wheel.lane0), before);
        assert_eq!(wheel.refused, 2);
        let mut n = 0;
        for bucket in O6_T0 >> 8..(O6_T0 >> 8) + 4 {
            wheel.publish(&pool);
            wheel.play(&mut pool, bucket, |_, _| n += 1);
        }
        assert_eq!((n, pool.free_len), (90, 100));
        wheel.accept(&mut pool, &group(5, 300, CMD_URGENT), O6_T0 + 1_024).unwrap(); // the retry fits
    }

    #[test]
    fn o6_clickless_steal_tail_vs_hard_cut_negative_control() {
        let wl = build_o6_workload();
        let mut st = O6V2State::new(&wl);
        run_o6_v2(&wl, &mut st);
        let bank = &st.bank;
        assert!(bank.handoffs.len() >= 24);
        let hard = largest_handoff_step(O6_T0, &bank.handoffs, &[0.0; O6_TOTAL_SAMPLES]);
        let soft = largest_handoff_step(O6_T0, &bank.handoffs, &bank.tail_out);
        assert!(hard >= 0.45, "negative control: a hard cut must produce an audible spike ({hard})");
        assert!(soft <= O6_MAX_TAIL_STEP, "the rendered tails must be clickless ({soft})");
        // Control: a tail that does not start from the victim's phase clicks.
        let mut wrong = bank.tail_out.clone();
        for h in &bank.handoffs {
            let from = (h.at - O6_T0) as usize;
            let mut t = h.tail;
            (t.start_sample, t.quadrature) = (t.quadrature, t.start_sample);
            let mut right = h.tail;
            for out in &mut wrong[from..(from + 64).min(O6_TOTAL_SAMPLES)] {
                *out += t.sample() - right.sample();
                t.rem_samples -= 1;
                right.rem_samples -= 1;
            }
        }
        assert!(largest_handoff_step(O6_T0, &bank.handoffs, &wrong) > 0.45);
    }

    #[test]
    fn o6_hysteresis_blocks_minus_51db_chatter() {
        let wl = build_o6_workload();
        let mut st = O6V2State::new(&wl);
        run_o6_v2(&wl, &mut st);
        assert_eq!(st.bank.moves_500, 0, "emitter hovering at -51 dB must have 0 virtual<->physical transitions");
        // the same for a heard emitter at -51 dB with nothing louder around; below -54 dB it goes
        let mut bank = VoiceBank::new(true, &quiet_loops(&[95; 10]));
        let mut pool = CmdPool::new(1);
        for q in 0..20 {
            let dirty = [(3u16, if q & 1 == 0 { 88 } else { 102 }), (200, 129)];
            bank.begin_quantum(&mut pool, o6_quantum_start(q), &dirty, &[]);
            bank.end_quantum(o6_quantum_start(q));
        }
        assert!(bank.voices[3].kind() == PHYSICAL && bank.voices[200].kind() == VIRTUAL);
        bank.begin_quantum(&mut pool, o6_quantum_start(20), &[(3, 64)], &[]);
        bank.end_quantum(o6_quantum_start(20));
        assert_eq!((bank.voices[3].kind(), bank.handoffs.len()), (VIRTUAL, 1), "a demotion makes a tail");
    }

    #[test]
    fn o6_steady_loud_virtual_voices_are_promoted_four_a_quantum() {
        // 24 heard voices at 1,000 and n louder virtual ones whose scores never change
        for n in [1usize, 4, 5, 9] {
            let mut scores = vec![1_000u16; O6_PHYS_SLOTS];
            scores.extend((0..n).map(|i| 1_500 + i as u16 * 3));
            for indexed in [false, true] {
                let mut bank = VoiceBank::new(indexed, &quiet_loops(&scores));
                let mut pool = CmdPool::new(1);
                for q in 0..n.div_ceil(4) {
                    bank.begin_quantum(&mut pool, o6_quantum_start(q), &[], &[]);
                    bank.end_quantum(o6_quantum_start(q));
                    let heard = bank.phys.iter().filter(|&&e| e as usize >= O6_PHYS_SLOTS).count();
                    assert_eq!(heard, n.min(4 * (q + 1)));
                    let loudest = O6_PHYS_SLOTS + n - 1;
                    assert_eq!(bank.voices[loudest].kind(), PHYSICAL, "loudest first");
                }
                assert!(voices_settle(&bank, 0));
            }
        }
        // inside the margin nothing moves
        let mut scores = vec![1_000u16; O6_PHYS_SLOTS];
        scores.push(1_000 + O6_HYSTERESIS - 1);
        let mut bank = VoiceBank::new(true, &quiet_loops(&scores));
        bank.end_quantum(O6_T0);
        assert!(bank.handoffs.is_empty());
        bank.set_score(24, 1_000 + O6_HYSTERESIS);
        bank.end_quantum(o6_quantum_start(1));
        assert_eq!((bank.voices[24].kind(), bank.voices[0].kind()), (PHYSICAL, VIRTUAL));
    }

    #[test]
    fn o6_a_running_tail_is_never_overwritten() {
        let mut bank = VoiceBank::new(true, &quiet_loops(&[1_000; 24]));
        for e in 0..4 {
            assert!(bank.fade_out(e, O6_T0 + 250));
        }
        let (tails, phys) = (bank.tails, bank.phys);
        assert!(!bank.fade_out(9, O6_T0 + 255));
        assert_eq!((bank.tails, bank.phys), (tails, phys));
        bank.end_quantum(O6_T0); // 6 of 64 samples are out; the slots stay taken through the next quantum's start
        assert!(bank.tails.iter().all(|t| t.active == 1 && t.rem_samples == 58));
        assert!(!bank.fade_out(9, o6_quantum_start(1)));
        bank.end_quantum(o6_quantum_start(1));
        assert!(bank.fade_out(9, o6_quantum_start(2)));
    }

    #[test]
    fn o6_24_steals_at_one_sample_start_in_priority_order_without_clicks() {
        for offset in 0..256u64 {
            let mut bank = VoiceBank::new(true, &quiet_loops(&[1_000; 24]));
            let at = O6_T0 + 256 + offset;
            let cues: Vec<_> =
                (0..24u16).map(|i| o6_cmd(at, u64::from(i), 100 + i, 3_000 + (i * 5) % 24, 0, CMD_CUE | CMD_ONE_SHOT)).collect();
            let pool = play_quanta(&mut bank, &cues, 10);
            assert_eq!((bank.starts.len(), bank.waited, bank.dropped), (24, 20, 0));
            assert_eq!(bank.starts.iter().filter(|s| s.1 == at).count(), 4);
            assert!(bank.starts.iter().all(|s| s.1 - at <= 1_536));
            let order: Vec<u16> = bank.starts.iter().map(|s| bank.voices[s.0 as usize].score_q15).collect();
            assert!(order.windows(2).all(|w| w[0] > w[1]), "offset {offset}: {order:?}");
            assert!(bank.phys.iter().all(|&e| (100..124).contains(&e)));
            assert!(largest_handoff_step(O6_T0, &bank.handoffs, &bank.tail_out) <= O6_MAX_TAIL_STEP);
            assert_eq!((pool.free_len as usize, bank.wait.count), (O6_POOL_ROWS, 0));
        }
    }

    #[test]
    fn o6_a_cue_stopped_while_it_waits_never_starts() {
        for stop_at in [10u64, 256 + 30] {
            // stopped in the quantum it arrived in, and in a later one
            let mut bank = VoiceBank::new(true, &quiet_loops(&[1_000; 24]));
            let mut cmds: Vec<_> = (0..12u16).map(|i| o6_cmd(O6_T0, u64::from(i), 100 + i, 3_000 - i, 0, CMD_CUE)).collect();
            cmds.push(o6_cmd(O6_T0 + stop_at, 11, 111, 0, 1, CMD_URGENT));
            let pool = play_quanta(&mut bank, &cmds, 6);
            assert_eq!(bank.starts.len(), 11);
            assert!(bank.starts.iter().all(|s| s.0 != 111));
            assert_eq!((bank.wait.count, pool.free_len as usize), (0, O6_POOL_ROWS));
        }
    }

    #[test]
    fn o6_cues_past_the_voice_limit_go_virtual_or_are_counted() {
        // too quiet to steal: a loop goes on unheard, a one-shot is dropped
        let mut bank = VoiceBank::new(true, &quiet_loops(&[1_000; 24]));
        let cmds = [o6_cmd(O6_T0 + 5, 1, 100, 900, 0, CMD_CUE), o6_cmd(O6_T0 + 5, 2, 101, 900, 0, CMD_CUE | CMD_ONE_SHOT)];
        play_quanta(&mut bank, &cmds, 1);
        assert_eq!((bank.voices[100].kind(), bank.voices[100].score_q15), (VIRTUAL, 900));
        assert_eq!((bank.voices[101].score_q15, bank.dropped, bank.starts.len()), (0, 1, 0));
        // 26 louder cues at once: 4 start, 20 wait, and the last two find the list full
        let mut bank = VoiceBank::new(true, &quiet_loops(&[1_000; 24]));
        let cmds: Vec<_> = (0..26u16)
            .map(|i| o6_cmd(O6_T0, u64::from(i), 100 + i, 3_000 - i, 0, CMD_CUE | if i == 25 { CMD_ONE_SHOT } else { 0 }))
            .collect();
        play_quanta(&mut bank, &cmds, 1);
        assert_eq!((bank.wait.count, bank.dropped, bank.voices[124].kind()), (20, 1, VIRTUAL));
    }

    #[test]
    fn o6_a_heard_voice_is_never_cut_when_fades_and_wait_list_are_full() {
        // 24 louder cues take the four fades and the 20 waiting places, then a loop cue comes for heard emitter 23 one sample later
        let mut bank = VoiceBank::new(true, &quiet_loops(&[1_000; 24]));
        let mut cmds: Vec<_> = (0..24u16).map(|i| o6_cmd(O6_T0 + 9, u64::from(i), 100 + i, 3_000 - i, 0, CMD_CUE)).collect();
        cmds.push(o6_cmd(O6_T0 + 10, 24, 23, 5_000, 0, CMD_CUE));
        let old = bank.voices[23];
        play_quanta(&mut bank, &cmds, 1); // checks the fade of every voice that leaves its slot
        assert_eq!((bank.wait.count, bank.handoffs.len(), bank.dropped), (20, 4, 1));
        assert!(bank.phys.iter().all(|&e| e != NO_ROW));
        assert_eq!((bank.voices[23].kind(), bank.voices[23].born), (PHYSICAL, old.born));
    }

    #[test]
    fn o6_a_voice_that_starts_later_does_not_hide_a_lower_bucket() {
        for indexed in [false, true] {
            let mut bank = VoiceBank::new(indexed, &quiet_loops(&[1_000; 24]));
            bank.set_score(700, 1_500);
            bank.set_score(800, 9_000);
            assert_eq!(bank.loudest_virtual(1_065, O6_T0, &mut 0), Some(800));
            bank.voices[800].born = O6_T0 as u32 + 9; // starts later in this quantum
            assert_eq!(bank.loudest_virtual(1_065, O6_T0, &mut 0), Some(700));
            assert_eq!(bank.loudest_virtual(1_501, O6_T0, &mut 0), None);
        }
    }

    #[test]
    fn o6_buckets_and_full_scan_agree_on_random_cues() {
        for seed in 0..600u64 {
            let mut rng = SplitMix64::new(seed);
            let mut pick = |n: u32| rng.next_u32() % n;
            let scores: Vec<u16> = (0..60).map(|_| pick(2_600) as u16).collect();
            let count = 20 + pick(50);
            let cmds: Vec<_> = (0..count)
                .map(|i| {
                    let at = O6_T0 + u64::from(pick(3) * 256 + pick(4) * 60);
                    let one_shot = if pick(4) == 0 { CMD_ONE_SHOT } else { 0 };
                    let opcode = u8::from(pick(12) == 0);
                    let occurrence = if opcode == 1 { pick(count) } else { i };
                    o6_cmd(at, u64::from(occurrence), pick(90) as u16, (1_000 + pick(4_000)) as u16, opcode, CMD_CUE | one_shot)
                })
                .collect();
            let run = |indexed| {
                let mut bank = VoiceBank::new(indexed, &quiet_loops(&scores));
                play_quanta(&mut bank, &cmds, 8);
                let tail: Vec<u32> = bank.tail_out.iter().map(|x| x.to_bits()).collect();
                (bank.trail, bank.phys, tail, bank.starts, bank.dropped)
            };
            assert!(run(true) == run(false), "seed {seed}");
        }
    }

    #[test]
    fn o6_playheads_equal_a_sample_by_sample_count() {
        let wl = build_o6_workload();
        let mut bank = VoiceBank::new(true, &wl.initial_voices);
        let mut pool = CmdPool::new(1);
        let mut brute: Vec<_> = wl.initial_voices.iter().map(|v| (v.position_q16(O6_T0), v.pitch_q16)).collect();
        for q in 0..O6_QUANTA {
            let now = o6_quantum_start(q);
            for &(e, p) in &wl.pitch_per_q[q] {
                brute[e as usize].1 = p;
            }
            bank.begin_quantum(&mut pool, now, &[], &wl.pitch_per_q[q]);
            for (pos, pitch) in &mut brute {
                for _ in 0..O6_QUANTUM_SAMPLES {
                    *pos = (*pos + u64::from(*pitch)) % (u64::from(O6_LOOP_LEN) << 16);
                }
            }
        }
        let end = o6_quantum_start(O6_QUANTA);
        for (e, (v, b)) in bank.voices.iter().zip(&brute).enumerate() {
            assert_eq!(v.position_q16(end), b.0, "emitter {e}");
        }
    }

    #[test]
    fn o6_bytes_are_the_allocated_state() {
        let wl = build_o6_workload();
        let pool = O6_POOL_ROWS * 34;
        let bank = 1_024 * 32 + 48 + 64 + 48;
        assert_eq!(O6BaselineState::new(&wl).bytes() as usize, pool + O6_POOL_ROWS * 2 + bank + 97 * 16 + 384 + 40);
        let wheel = size_of::<TimingWheel64>() + O6_POOL_ROWS * 4;
        assert_eq!(O6V2State::new(&wl).bytes() as usize, pool + wheel + bank + 512 + 392 + 24 + 384);
    }

    #[test]
    fn o6_van_herk_392b_and_q46_mixed_exponent_zero_ulp_parity() {
        let wl = build_o6_workload();
        let mut base_st = O6BaselineState::new(&wl);
        let mut v2_st = O6V2State::new(&wl);
        let _ = run_o6_baseline(&wl, &mut base_st);
        let _ = run_o6_v2(&wl, &mut v2_st);
        for s in 0..O6_TOTAL_SAMPLES {
            assert_eq!(
                base_st.min_out[s].to_bits(),
                v2_st.min_out[s].to_bits(),
                "Van Herk 392 B min diverged at sample {s}"
            );
            assert_eq!(
                base_st.sum_out[s].to_bits(),
                v2_st.sum_out[s].to_bits(),
                "RollingSumQ46 diverged at sample {s}"
            );
        }
        assert!(
            verify_rolling_q46_mixed_exponent_parity(),
            "RollingSumQ46 must match ordered f64 on 2^-47 AND f32::from_bits(0x3380_0001) in [2^-46, 2^-23)"
        );
    }

    // --- O7 Tests ---

    #[test]
    fn o7_full_rate_fdn8_closed_door_isolation_and_passivity() {
        let (closed_ok, passive_ok, _, _, _) = verify_o7_dsp_invariants();
        assert!(closed_ok, "closed-door theta=0.0 must have bitwise 0.0 Room B leakage");
        assert!(passive_ok, "diag(H_4/2, H_4/2)*Givens(theta) must preserve L2 energy");
    }

    #[test]
    fn o7_anti_denormal_tail_zero_subnormals_and_zero_nans() {
        let (_, _, anti_denorm_ok, _, _) = verify_o7_dsp_invariants();
        assert!(anti_denorm_ok, "±2^-60 anti-denormal must prevent subnormals/NaN/Inf on silent tail");
    }

    #[test]
    fn o7_12khz_alias_negative_control_and_m7_interp_stopband() {
        let (_, _, _, alias_proof_ok, stopband_ok) = verify_o7_dsp_invariants();
        assert!(alias_proof_ok, "24 kHz M=7 round-trip must prove ~-6.02 dBc alias at 12 kHz");
        assert!(stopband_ok, "M=7 interpolator stopband on 13..24 kHz must be <= -88.0 dB");
    }

    #[test]
    fn o7_ux5_live_vs_fm5_offline_bit_exact_and_soundpatch_zero_libm() {
        let wl = build_o7_workload();
        let mut live = O7V2State::new(&wl);
        run_o7_v2_live(&wl, &mut live);
        for block in [1usize, 7, 1_000, O7_TOTAL_SAMPLES] {
            let mut st = O7V2State::new(&wl);
            let (l, r) = render_o7_offline(&wl, &mut st, block);
            assert!(l == live.out_l && r == live.out_r, "offline blocks of {block} must equal live blocks of 256");
        }
        // Control: a renderer that loses its place in one history at a block boundary is caught.
        let mut st = O7V2State::new(&wl);
        st.start(&wl);
        let mut stems = O7Stems::default();
        st.render(&wl, 0, 500, &mut stems);
        st.foa_pos = 0;
        st.render(&wl, 500, 1_000, &mut stems);
        assert!(stems.dry_l[..500] == live.dry_l[..500] && stems.dry_l[500..] != live.dry_l[500..1_000]);

        let mut vm = SoundPatchVm128::new_foley_patch(0xabc, 220.0);
        let (mut rms, mut billed) = (0.0f32, Vec::new());
        for i in 0..2_048 {
            let ad = if (i & 1) == 0 { ANTI_DENORMAL_EPS } else { -ANTI_DENORMAL_EPS };
            let (y, work) = vm.step_sample(ad);
            assert!(y.is_finite());
            // saw 4, noise 5, add 1, filter 12, tanh 6, envelope 1, product 1; 4 or 5 more next to the saw's edge
            assert!(matches!(work, 30 | 34 | 35), "work {work}");
            billed.push(work);
            rms += y * y;
        }
        assert!(vm.op_count <= 12 && [30, 34, 35].iter().all(|w| billed.contains(w)));
        assert!(rms > 1e-4, "SoundPatchVm128 must synthesize finite non-zero procedural audio");
    }

    #[test]
    fn o7_first_echo_of_every_delay_line_is_at_its_length() {
        let wl = build_o7_workload();
        for lane in 0..8 {
            let mut inject = [0.0f32; 8];
            inject[lane] = 0.5;
            let (mut base, mut v2) = (O7BaselineState::new(), O7V2State::new(&wl));
            let mut first = [None; 2];
            for n in 0..=FDN8_PRIME_DELAYS[lane] {
                let x = if n == 0 { inject } else { [0.0; 8] };
                let heard = [base.fdn_step(&wl.dense_fdn_mat, x), v2.fdn_step(x, 1.0, 0.0, 0.0)];
                for (f, rd) in first.iter_mut().zip(heard) {
                    if f.is_none() && rd.iter().any(|&y| y != 0.0) {
                        *f = Some(n);
                    }
                }
            }
            assert_eq!(first, [Some(FDN8_PRIME_DELAYS[lane]); 2], "lane {lane}");
        }
        assert_eq!(FDN8_PRIME_DELAYS.iter().sum::<usize>(), 18_014);
        assert_eq!(FDN8_OFFSETS[7] + FDN8_PRIME_DELAYS[7], FDN8_TOTAL_Q15);
        assert!(FDN8_PRIME_DELAYS.iter().all(|&d| (2..d).take_while(|k| k * k <= d).all(|k| d % k != 0)));
    }

    #[test]
    fn o7_dry_sound_matches_the_per_voice_hrirs_and_bytes_are_the_allocated_state() {
        let wl = build_o7_workload();
        let (mut base, mut v2) = (O7BaselineState::new(), O7V2State::new(&wl));
        run_o7_baseline(&wl, &mut base);
        run_o7_v2_live(&wl, &mut v2);
        let (err, itd) = o7_dry_error(&base, &v2);
        let peak = base.dry_l.iter().fold(0.0f32, |m, &y| det_max_f32(m, det_abs_f32(y)));
        assert!(err <= O7_MAX_DRY_ERROR && peak > 100.0 * O7_MAX_DRY_ERROR, "error {err}, peak {peak}");
        assert!(itd > O7_MAX_DRY_ERROR, "the omitted ITD tap is not hidden in the error");
        // Control: one sample late is outside the bound.
        v2.dry_l.rotate_right(1);
        assert!(o7_dry_error(&base, &v2).0 > O7_MAX_DRY_ERROR);
        assert_eq!(o7_v2_bytes(&wl, &v2), 672 + 256 + 8 + 80 + 8 + 512 + 36_028 + 64 + 32 + 6 * 1_024 + 288 + 256);
        assert_eq!(o7_base_bytes(&wl, &base), 192 + 3_072 + 1_536 + 196 + 72_056 + 64 + 24 + 192 + 3_072 + 256 + 196 + 192);
    }

    // --- O8 Tests ---

    #[test]
    fn o8_d18_pareto_counterexample_beats_single_path_cache() {
        let wl = build_o8_workload();
        let mut st = O8V2State::new(&wl);
        let _ = run_o8_v2(&wl, &mut st);
        // Rooms 0 -> 2: Path A = 6m / 1dB (slot 0), Path B = 3m / 4dB (slot 1)
        let pair = st.cache.pairs[0][2];
        assert_eq!(pair[0].dist_q2, 24);
        assert_eq!(pair[0].loss_db_q1, 2);
        assert_eq!(pair[1].dist_q2, 12);
        assert_eq!(pair[1].loss_db_q1, 8);
        // Query 0 has +2m interior (8 q2) and 7m range (28 q2):
        // Single-path slot 0 (6m+2m=8m > 7m) FAILS, while Top-2 Pareto picks slot 1 (3m+2m=5m / 4dB)!
        assert!(!select_best_in_range([pair[0], PATH_INVALID], 8, 28).is_valid());
        let picked = select_best_in_range(pair, 8, 28);
        assert!(picked.is_valid());
        assert_eq!(picked.dist_q2, 20);
        assert_eq!(picked.loss_db_q1, 8);
    }

    #[test]
    fn o8_bs3_cross_realm_portal_open_propagates_and_closed_blocks() {
        let wl = build_o8_workload();
        // Open BS3 portal (plane 1 -> 0, 90-degree SO(3) rotation)
        let open_res = resolve_bs3_cross_realm(&wl.queries[2], 0, &wl.bs3_links);
        assert!(open_res.is_some(), "open BS3 portal must propagate cross-realm audio");
        let (p, v) = open_res.unwrap();
        let (rx, rz) = (v[0], v[2]);
        assert!(p.dist_q2 <= 64 && p.loss_db_q1 == 2 && p.exit_portal() == 7);
        // Verify rotated virtual coordinates moved away from entry plane origin
        assert!(rx != wl.queries[2].pos_q4[0] as i32 || rz != wl.queries[2].pos_q4[2] as i32);

        // Closed BS3 portal (plane 2 -> 0, open_q8 = 0) must block 100%
        let closed_q = O8EmitterQuery {
            src_room: 4,
            dst_room: 4,
            plane_slot: 2,
            interior_dist_q2_m: 4,
            hearing_range_q2_m: 120,
            pos_q4: [0, 0, 0],
            listener_pos_q4: [0, 0, 0],
        };
        assert!(resolve_bs3_cross_realm(&closed_q, 0, &wl.bs3_links).is_none());
    }

    #[test]
    fn o8_score_v41_200h_zero_drift_pickup_and_bi6_thunder() {
        let (zero_drift, f32_drift) = verify_o8_score_200h_zero_drift();
        assert!(zero_drift, "ScoreClock32 must have exact 0-sample drift at 137 BPM over 200h");
        assert!(f32_drift.abs() > 400, "negative control: f32 beat accumulator drifts ({f32_drift})");

        // a pickup starts on the clock's own pulse grid; 97 BPM, pulse 17, 4 pulses was one sample late
        for bpm in [60u32, 97, 120, 123, 137, 180] {
            assert!(pickup_on_pulse_grid(bpm * 1_000, 4, 400), "{bpm} BPM");
        }
        let clk = ScoreClock32::new(97_000, 4);
        assert_eq!(clk.pickup_start_sample(17, 4), 96_494);
        assert_eq!(clk.pickup_start_sample(3, 4), 0);
        // High-subdivision gcd reduction test (test_m7_audio_score.py:103: 300_000 mBPM * 65_536 > u32::MAX!)
        let mut hi_clk = ScoreClock32::new(300_000, 65_536);
        for _ in 0..65_536 {
            hi_clk.advance();
        }
        // At 300 BPM (5 beats/s), 1 beat = 65,536 pulses = 9,600 samples exact!
        assert_eq!(hi_clk.sample_pos, 9_600);
        // Genuine > 25.5 m (> 102 q2) multi-room acoustic path check (1 -> 7 -> 8 -> 14 = 29.0 m = 116 q2)
        let wl = build_o8_workload();
        let mut st = O8V2State::new(&wl);
        let _ = run_o8_v2(&wl, &mut st);
        assert!(st.cache.pairs[1][14][0].is_valid());
        assert!(st.cache.pairs[1][14][0].dist_q2 > 102);
        // BI6 speed-of-sound thunder at 343 m (34,300 cm) arrives exactly 48,000 samples (1.0 s) later
        assert_eq!(bi6_thunder_arrival_sample(10_000, 34_300), 58_000);
    }

    #[test]
    fn o8_live_menu_tts_pause_immune_and_azimuth_hi3_guards() {
        let mut tts = LiveMenuTtsVoice128::new();
        tts.enqueue_phoneme(9);
        tts.enqueue_phoneme(18);
        let mut buf = [0.0f32; 256];
        let energy = tts.render_live_block(&mut buf);
        assert!(energy > 1e-4, "live-clock ST8 Menu TTS must render audio during pause/hold");
        assert_eq!(tts.live_clock_samples, 256);

        // Shortest-arc azimuth across 255 -> 0 boundary moves +2 (never -254)
        assert_eq!(shortest_arc_azimuth_q8(254, 2, 128), 0);
        // a small step reaches its target from both sides, for every start and target
        for step in [1u8, 64, 128, 255] {
            for start in 0..=255u8 {
                for target in [0u8, 3, 127, 250] {
                    let mut a = start;
                    for _ in 0..1_500 {
                        a = shortest_arc_azimuth_q8(a, target, step);
                    }
                    assert_eq!(a, target, "from {start}, step {step}");
                }
            }
        }
        // HI3 +-8 cm underwater hysteresis prevents wave-surface chatter
        assert!(!update_hi3_submerged(false, 7));
        assert!(update_hi3_submerged(false, 8));
        assert!(update_hi3_submerged(true, -7));
        assert!(!update_hi3_submerged(true, -8));
    }

    // --- O9 Tests ---

    #[test]
    fn o9_gravity_deadband_eliminates_resting_pile_chatter() {
        let wl = build_o9_workload();
        let mut st = O9V2State::new(&wl);
        let (_, _, resting_emitted, _, _) = run_o9_v2(&wl, &mut st);
        assert_eq!(resting_emitted, 0, "resting contacts < 0.35 m/s must emit 0 Foley triggers");
    }

    #[test]
    fn o9_4p_anchor_fair_radix_prevents_coop_starvation() {
        let wl = build_o9_workload();
        let mut st = O9V2State::new(&wl);
        let (_, _, _, per_anchor, _) = run_o9_v2(&wl, &mut st);
        assert_eq!(per_anchor, [4, 4, 4, 4], "all 4 players must receive 4 slots under P0 storm");
    }

    /// Frames a stream cannot read during the 180.3 ms gap. The ring is full of whole 128-frame blocks, the
    /// oldest tap still in use is `held` frames into the first one, and each output frame reads taps -1..=2.
    fn gap_underruns(pitch_q12: u16, held: u64, phase_q12: u64) -> u32 {
        let start = ((held + 1) << 12) + phase_q12;
        (0..u64::from(O9_STALL_INTERNAL_FRAMES))
            .filter(|n| ((start + n * u64::from(pitch_q12)) >> 12) + 2 >= u64::from(O9_RING_CAPACITY_FRAMES))
            .count() as u32
    }

    #[test]
    fn o9_stall_180ms_zero_underruns_at_pitch_5062_and_not_at_5063() {
        let req = spsc_stall_required_frames(O9_STALL_INTERNAL_FRAMES, O9_MAX_PITCH_Q12);
        assert_eq!((req, O9_RING_CAPACITY_FRAMES - req), (11_390, 130));
        let worst = |pitch| {
            (0..128).flat_map(|held| [0, 1, 2_048, 4_095].map(|ph| gap_underruns(pitch, held, ph))).max().unwrap()
        };
        assert_eq!(worst(O9_MAX_PITCH_Q12), 0);
        assert!(worst(O9_MAX_PITCH_Q12 + 1) > 0);
        assert!(worst(5_079) > 0, "the old 1.24x limit runs dry");
        // 1.3x needs 461 frames more than the whole ring (11,981 - 11,520)
        let req_130 = ((u64::from(O9_STALL_INTERNAL_FRAMES) * 13 + 9) / 10) as u32;
        assert_eq!(req_130 - O9_RING_CAPACITY_FRAMES, 461);
    }

    #[test]
    fn o9_streams_never_run_dry_for_20000_ticks_and_live_pitch_is_clamped() {
        let wl = build_o9_workload();
        let mut st = O9V2State::new(&wl);
        for tick in 0..20_000u32 {
            if tick % 1_000 == 0 {
                st.streams[3].pitch_q12 = 6_000; // a control raises a live stream past the limit
            }
            prefetch_tick(&mut st);
            assert!(st.streams.iter().all(|s| u32::from(s.avail_frames) <= O9_RING_CAPACITY_FRAMES));
            assert!(st.streams.iter().all(|s| s.pitch_q12 <= O9_MAX_PITCH_Q12));
        }
        assert_eq!((st.underruns, st.clamped), (0, 21)); // stream 0 once, stream 3 twenty times
    }

    #[test]
    fn o9_integer_quantizer_follows_d19_and_rejects_bad_sources() {
        // D37 overshoot control: 35,000 at Q15 does not fit, 17,500 at Q14 does
        let a = 1_146_886_716i64;
        for (a, want) in [(a, 17_500), (-a, -17_500)] {
            assert_eq!(quantize_frame(a, 0, 0), None);
            assert_eq!(quantize_frame(a, 0, 1), Some(want));
        }
        // ties go to the even value, on both sides of zero
        for (half, want) in [(1i64, 0), (3, 2), (5, 2), (7, 4), (-1, 0), (-3, -2), (-5, -2)] {
            assert_eq!(quantize_frame(half << 15, 0, 1), Some(want), "{half} halves");
        }
        assert_eq!(quantize_frame(0x7fff_7fff, 0, 1), Some(32_767));
        assert_eq!(quantize_frame(0x7fff_8000, 0, 1), None);
        let mut dst = [1i16; 128];
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 3.0, -3.0, 1e30] {
            let mut src = [0.5f32; 128];
            src[90] = bad;
            dst.fill(1);
            assert_eq!(quantize_block_hp_tpdf(&src, &mut dst, 0, 9), None, "{bad}");
            assert_eq!(dst, [0; 128], "a rejected block is silence");
        }
        // error against the source stays under half a step plus one step of dither
        let wl = build_o9_workload();
        assert_eq!(quantize_block_hp_tpdf(&wl.pcm_block[..128], &mut dst, 0, 7), Some(0));
        for (x, q) in wl.pcm_block.iter().zip(dst) {
            assert!((f64::from(*x) * 32_768.0 - f64::from(q)).abs() <= 1.5);
        }
    }

    #[test]
    fn o9_bytes_are_the_allocated_state() {
        let wl = build_o9_workload();
        let st = O9V2State::new(&wl);
        assert_eq!(size_of_val(&st), 5_712 + 2 * O9_RING_SAMPLES);
        let mut base = O9BaselineState::new(&wl);
        let _ = run_o9_baseline(&wl, &mut base);
        assert!(base.scratch.map.capacity() >= 100 && base.bytes() as usize > 4 * O9_RING_SAMPLES);
    }

    #[test]
    fn o9_m9_shatter_parity_and_q15_hp_tpdf_split_exact() {
        let wl = build_o9_workload();
        let mut base_st = O9BaselineState::new(&wl);
        let mut v2_st = O9V2State::new(&wl);
        let (_, _, _, base_shatter) = run_o9_baseline(&wl, &mut base_st);
        let (_, _, _, _, v2_shatter) = run_o9_v2(&wl, &mut v2_st);
        assert_eq!(base_shatter.as_slice(), &v2_shatter[..], "sorted M9 merge must match linear oracle");

        let mut split = [0i16; 256];
        for k in 0..8 {
            let r = k * 32..k * 32 + 32;
            let scale = quantize_block_hp_tpdf(&wl.pcm_block[r.clone()], &mut split[r.clone()], r.start as u64, 7);
            assert_eq!(scale, Some(0));
        }
        assert_eq!(split, v2_st.q15_ring[..256], "stateless Q15 HP-TPDF must be bit-exact across worker splits");
    }

    #[test]
    fn o9_same_cell_dedup_global_spill_pass_and_q14_promotion() {
        let wl = build_o9_workload();
        let mut st = O9V2State::new(&wl);

        // 1. Same-cell deduplication: quieter then louder contact in identical (cell, material)
        //    must emit ONLY the single louder contact (0 duplicate cells in top16!).
        let mut dup_contacts = vec![
            FoleyContact16 {
                pos_q4: [16, 0, 16],
                vel_n_q8: 300,
                impulse_q8: 400,
                mat_pair: 3,
                anchor_id: 0,
                flags: 1,
                fragment_key: 1,
            },
            FoleyContact16 {
                pos_q4: [16, 0, 16],
                vel_n_q8: 300,
                impulse_q8: 4000,
                mat_pair: 3,
                anchor_id: 0,
                flags: 1,
                fragment_key: 2,
            },
        ];
        let (out_n, _, _, _) = select_foley_top16(&dup_contacts, 1, &mut st);
        assert_eq!(out_n, 1, "same spatial cell must emit strictly 1 winning contact");
        assert_eq!(st.top16[0].fragment_key, 2, "louder contact must win the spatial bucket");

        // 2. Pass 2 global-priority spill (D43:131): only 2 active anchors (10 hits each, 0 on anchors 2..3)
        //    Pass 1 gives 4+4 = 8; Pass 2 must spill remaining slots to reach full 16 outputs!
        dup_contacts.clear();
        for i in 0..20usize {
            dup_contacts.push(FoleyContact16 {
                pos_q4: [(i as i16) * 32, 0, (i as i16) * 24],
                vel_n_q8: 320,
                impulse_q8: 1000 + (i as u16) * 150,
                mat_pair: (i as u16) & 15,
                anchor_id: (i & 1) as u8, // strictly anchors 0 and 1
                flags: 1,
                fragment_key: 50 + i as u16,
            });
        }
        let (spill_n, per_a, _, _) = select_foley_top16(&dup_contacts, 2, &mut st);
        assert_eq!(spill_n, 16, "Pass 2 global-priority spill must fill all 16 slots when <4 anchors active");
        assert_eq!(per_a[2], 0);
        assert_eq!(per_a[3], 0);
        assert_eq!(per_a[0] + per_a[1], 16);

        // 3. Q15 -> Q14 Block-FP scale promotion on > 1.0 overshoot without hard clipping!
        let mut hot = [0.25f32; 128];
        hot[42] = 1.35;
        let mut dst = [0i16; 128];
        let scale = quantize_block_hp_tpdf(&hot, &mut dst, 0, 19).unwrap();
        assert_eq!(scale, 1, "overshoot > 1.0 must promote Block-FP scale_shift to Q14 (1)");
        // 1.35 * 16384 ~= 22118 (not hard-clipped to 32767!)
        assert!((dst[42] - 22_118).abs() <= 4, "unexpected Q14 sample: {}", dst[42]);
    }

    #[test]
    fn audio_dsp_all_4_kernels_correct_and_bit_deterministic() {
        let r1 = run_all();
        let r2 = run_all();
        assert_eq!(r1.len(), 4);
        for (a, b) in r1.iter().zip(r2.iter()) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.digest, b.digest, "{} digest must be bit-deterministic", a.id);
            assert!(a.invariant_ok, "{} invariant_ok=false ({})", a.id, a.notes);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
        }
    }

    // --- A5 additions ---
    #[test]
    fn o8_two_slots_drop_a_middle_pareto_point_and_the_loss_is_reported() {
        // (dist, loss) = (30, 2), (20, 5), (10, 20): the documented limit of two slots
        let p = |d, l| PortalPath32::new(d, l, false, 0, 1);
        let mut pair = [PATH_INVALID; 2];
        for c in [p(30, 2), p(20, 5), p(10, 20)] {
            pareto2_insert(&mut pair, c);
        }
        assert_eq!((pair[0].dist_q2, pair[1].dist_q2), (30, 10));
        assert_eq!(select_best_in_range(pair, 0, 25).loss_db_q1, 20, "7.5 dB quieter than the dropped path");
        // the same front in a graph: 0 -> 4 through rooms 1, 2 and 3
        let (adj, len) = third_path_fixture();
        let wl = build_o8_workload();
        let mut st = O8V2State::new(&wl);
        st.adj = adj;
        st.rebuild_dirty(&len);
        assert!(cache_matches_oracle(&st.cache, &adj, &len));
        assert_eq!(max_excess_loss_q1(&st.cache, &adj, &len), Some((15, 0)));
        assert_eq!(st.cache.flags & (1 << 16), 0, "the three-route row cannot be certified");
        st.cache.flags |= 1 << 16;
        assert_eq!(max_excess_loss_q1(&st.cache, &adj, &len), Some((15, 15)), "false certificate leaks the raw error");
        st.cache.flags &= !(1 << 16);
        st.cache.pairs[0][4][1] = PATH_INVALID;
        assert_eq!(max_excess_loss_q1(&st.cache, &adj, &len), None, "control: a missing path is seen");
    }

    #[test]
    fn o8_exact_search_uses_endpoint_apertures_and_destination_ties() {
        let (mut adj, len) = third_path_fixture();
        let mut row = [[PATH_INVALID; 2]; O8_ROOMS];
        compute_pareto_row(0, &adj, &len, &mut row);
        let mut work = 0;
        let short = publish_route(row[4], false, 0, 4, O8Legs::Common(0), 10, &adj, &len, &mut work);
        let low = publish_route(row[4], false, 0, 4, O8Legs::Common(0), 30, &adj, &len, &mut work);
        assert_eq!((short.exit_portal(), low.exit_portal(), work), (2, 0, 0));
        let middle = publish_route(row[4], false, 0, 4, O8Legs::Common(5), 25, &adj, &len, &mut work);
        assert!(work > 0 && work <= 84);
        assert_eq!((middle.exit_portal(), middle.dist_q2, middle.loss_db_q1), (1, 25, 5));
        for far in 0..=10 {
            let legs = O8Legs::Apertures { first: [far, 2, 0, 0], last: [10 - far, 2, 0, 0], same_room: 0 };
            let p = publish_route(row[4], false, 0, 4, legs, 39, &adj, &len, &mut 0);
            assert_eq!((p.exit_portal(), p.dist_q2, p.loss_db_q1), (1, 24, 5));
        }
        let invalid = O8Legs::Apertures { first: [245; 4], last: [0; 4], same_room: 255 };
        assert_eq!(publish_route(row[4], false, 0, 4, invalid, 255, &adj, &len, &mut 0), PATH_INVALID);
        // The last route is equal in cost to the middle one, so the lower destination ID wins.
        adj[0][2].dist_q2 = 10;
        adj[0][2].loss_q1_db = 2;
        adj[3][1].dist_q2 = 10;
        adj[3][1].loss_q1_db = 3;
        compute_pareto_row(0, &adj, &len, &mut row);
        let p = publish_route(row[4], false, 0, 4, O8Legs::Common(0), 25, &adj, &len, &mut 0);
        assert_eq!(p.exit_portal(), 1);
    }

    #[test]
    fn o8_middle_prefix_is_the_only_continuation_under_both_255_caps() {
        let none = PortalEdge { to: 0, dist_q2: 0, loss_q1_db: 0, rev: 0 };
        let mut adj = [[none; 4]; O8_ROOMS];
        let mut len = [0; O8_ROOMS];
        for (i, (d, l)) in [(240, 2), (100, 50), (10, 245)].into_iter().enumerate() {
            adj[0][i] = PortalEdge { to: 1, dist_q2: d, loss_q1_db: l, rev: i as u8 };
            adj[1][i] = PortalEdge { to: 0, ..adj[0][i] };
        }
        adj[1][3] = PortalEdge { to: 2, dist_q2: 20, loss_q1_db: 20, rev: 0 };
        adj[2][0] = PortalEdge { to: 1, rev: 3, ..adj[1][3] };
        len[..3].copy_from_slice(&[3, 4, 1]);
        let mut row = [[PATH_INVALID; 2]; O8_ROOMS];
        compute_pareto_row(0, &adj, &len, &mut row);
        let p = publish_route(row[2], false, 0, 2, O8Legs::Common(0), 254, &adj, &len, &mut 0);
        assert_eq!((p.dist_q2, p.loss_db_q1), (120, 70));
    }

    #[test]
    fn o8_every_committed_door_revision_matches_every_range() {
        let wl = build_o8_workload();
        let mut st = O8V2State::new(&wl);
        st.rebuild_dirty(&wl.adj_len);
        for (_, room, loss) in wl.door_events {
            set_portal_loss(&mut st.adj, room, 0, loss);
            st.door_changed(room, 0, &wl.adj_len);
            assert!(cache_matches_oracle(&st.cache, &st.adj, &wl.adj_len));
            assert!(matches!(max_excess_loss_q1(&st.cache, &st.adj, &wl.adj_len), Some((_, 0))));
        }
    }

    #[test]
    fn o8_bytes_are_the_allocated_state() {
        let wl = build_o8_workload();
        assert_eq!(o8_base_bytes(&O8BaselineState::new(&wl)), 16 * 4 * 4 + 16 * 16 * 2 * 4);
        assert_eq!(o8_v2_bytes(&O8V2State::new(&wl)), 16 * 4 * 4 + 2_256 + 32);
    }

    #[test]
    fn a5_o8_links_height_order_listener_and_rotation() {
        assert_eq!(rot_s3_to_q14(3 << 30 | 512 << 20 | 512 << 10 | 512)[0][0], 16384);
        let r = rot_s3_to_q14(S3_YAW_90);
        println!("yaw90 {r:?} ident {:?}", rot_s3_to_q14(S3_IDENTITY));
        for row in 0..3 { for k in 0..3 {
            let want = [[0, 0, -16384], [0, 16384, 0], [16384, 0, 0]][row][k];
            assert!((r[row][k] - want).abs() <= 32, "{r:?}");
        } }
        let wl = build_o8_workload();
        let mut q = wl.queries[2];
        q.pos_q4 = [i16::MIN, i16::MAX, i16::MIN];
        assert!(resolve_bs3_cross_realm(&q, 0, &wl.bs3_links).is_none());
        q = wl.queries[2];
        q.pos_q4[1] = 30_000;
        assert!(resolve_bs3_cross_realm(&q, 0, &wl.bs3_links).is_none());
        let mut loud = wl.bs3_links[0];
        loud.loss_db_q1 = 40;
        for order in [[wl.bs3_links[0], loud], [loud, wl.bs3_links[0]]] {
            assert_eq!(resolve_bs3_cross_realm(&wl.queries[2], 0, &order).unwrap().0.loss_db_q1, 2);
        }
        let mut other = wl.bs3_links[0];
        other.exit_plane = 1;
        other.entry_plane = 0;
        // Distance is rounded up, and one hop of at most 3 dB is open and direct
        let near = Bs3PortalLink24 { rot_s3: S3_IDENTITY, entry_pos_q2: [0; 3], exit_pos_q2: [0; 3], ..wl.bs3_links[0] };
        q = O8EmitterQuery { pos_q4: [323, 0, 0], listener_pos_q4: [0; 3], hearing_range_q2_m: 81, ..wl.queries[2] };
        let p = resolve_bs3_cross_realm(&q, 0, &[near]).unwrap().0;
        assert_eq!((p.dist_q2, p.hops_and_flags & 4), (81, 4));
        q.hearing_range_q2_m = 80;
        assert!(resolve_bs3_cross_realm(&q, 0, &[near]).is_none());
        q = wl.queries[2];
        q.plane_slot = 0;
        assert!(resolve_bs3_cross_realm(&q, 1, &[other]).is_some());
        assert!(resolve_bs3_cross_realm(&q, 0, &[other]).is_none());
    }

    #[test]
    fn o9_a_small_tick_after_a_large_one_reads_only_its_own_contacts() {
        let c = |cell: i16, impulse_q8: u16| FoleyContact16 {
            pos_q4: [cell * 32, 0, 0], vel_n_q8: 300, impulse_q8, mat_pair: 3, anchor_id: 0, flags: 1, fragment_key: cell as u16 };
        let first_slot = |c: &FoleyContact16| c.key().wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 58;
        let large: Vec<_> = (0..512).map(|i| c(i, 4_000)).collect();
        let mut st = O9V2State::new(&build_o9_workload());
        for slot in 0..64u64 {
            // two cells that start at the same slot, after a tick that used all 64 slots
            let two: Vec<_> = (0..1_000).map(|i| c(i, 900 + i as u16)).filter(|c| first_slot(c) == slot).take(2).collect();
            assert_eq!(two.len(), 2);
            select_foley_top16(&large, 1 + 2 * slot as u16, &mut st);
            assert!(st.bucket_winner_idx[..64].iter().any(|&i| i > 1));
            let (n, ..) = select_foley_top16(&two, 2 + 2 * slot as u16, &mut st);
            assert_eq!((n, st.top16[0], st.top16[1]), (2, two[1], two[0]), "slot {slot}");
        }
    }

    #[test]
    fn a5_o9_order_wrap_floors_and_one_anchor() {
        let c = |p: [i16; 3], imp: u16, k: u16, flags: u8, anchor: u8| FoleyContact16 {
            pos_q4: p, vel_n_q8: i16::MIN, impulse_q8: imp, mat_pair: 3, anchor_id: anchor, flags, fragment_key: k };
        let wl = build_o9_workload();
        let mut st = O9V2State::new(&wl);
        // two floors, two planes, two kinds stay apart; one 2 m cell merges to the lower key at equal impulse
        let cs = [c([0, 0, 0], 900, 9, 1, 0), c([31, 0, 31], 900, 4, 1, 0), c([0, 48, 0], 900, 5, 1, 0), c([0, 0, 0], 900, 6, 1 | 1 << 4, 0), c([0, 0, 0], 900, 7, 2, 0)];
        for tick in [0u16, 1, 65_534, 65_535, 3] {
            let (n, ..) = select_foley_top16(&cs, tick, &mut st);
            let mut ks: Vec<_> = st.top16[..n].iter().map(|c| c.fragment_key).collect();
            ks.sort();
            assert_eq!(ks, [4, 5, 6, 7], "tick {tick}");
        }
        // one player alone, 40 cells inside one impulse octave: still 16, still the loudest
        let one: Vec<_> = (0..40i16).map(|i| c([i * 32, 0, 0], 4096 + (i as u16 * 37) % 4000, i as u16, 1, 2)).collect();
        let (n, ..) = select_foley_top16(&one, 5, &mut st);
        let mut r = Vec::new();
        let mut sc = RefScratch::default();
        assert_eq!((n, reference_top16(&one, &mut sc, &mut r).0), (16, 16));
        assert!(r.iter().all(|x| st.top16.contains(x)));
        // arrival order never matters, also with a full 64-slot range
        let mut rng = SplitMix64::new(7);
        for round in 0..200u16 {
            let mut cs: Vec<_> = (0..300u16).map(|k| c([(rng.next_u32() as i16) >> 4, (rng.next_u32() as i16) >> 8, (rng.next_u32() as i16) >> 4], rng.next_u32() as u16, k, (rng.next_u32() & 0x33) as u8, (rng.next_u32() & 3) as u8)).collect();
            let (n, ..) = select_foley_top16(&cs, round, &mut st);
            let mut a = st.top16[..n].to_vec();
            cs.reverse();
            let (m, ..) = select_foley_top16(&cs, round.wrapping_add(1000), &mut st);
            let mut b = st.top16[..m].to_vec();
            a.sort_by_key(|c| c.fragment_key);
            b.sort_by_key(|c| c.fragment_key);
            assert_eq!(a, b, "round {round}");
            reference_top16(&cs, &mut sc, &mut r);
            r.sort_by_key(|c| c.fragment_key);
            assert_eq!(a, r, "round {round} dropped {}", st.dropped);
        }
        println!("dropped cells {}", st.dropped);
    }
}
