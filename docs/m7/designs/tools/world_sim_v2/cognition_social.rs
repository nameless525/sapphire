// WorldSimCore v2 — Cognition, Social, Gossip & Governor Kernels (W1–W4)
// Exclusive submodule for designs/tools/world_sim_core_v2.rs (100% safe std-only Rust).
// ZERO FMA, ZERO libm transcendentals, ZERO steady-state heap allocations inside timed v2 loops.

use crate::{
    black_box_u64, fnv1a64, measure_us, mix_u64, reduction_pct, KernelReport, SplitMix64,
};
use std::collections::HashMap;
use std::mem::{align_of, size_of};

// ============================================================================
// Locked ABI Data Layouts & Compile-Time Proofs (W1–W4)
// ============================================================================

/// W1: Rounded Q1.15 16-segment pre-differenced response curve LUT (64 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct CurveLut16 {
    pub base: [i16; 16],
    pub delta: [i16; 16],
}

/// W1: Cache-line-aligned per-actor cognition hot state (64 B exact). `ActorReflexHot64` of D21 is
/// another record: one line shared by 64 actors.
/// Accumulates S2 cues in `dirty_channels_pending` so 30 Hz skipped parity ticks never drop cues,
/// and tracks a bound per pruned action. Only unmasked scores are exact. Masked entries
/// are private upper bounds for this utility-only argmax, never CG6 blend inputs.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct ActorPolicyHot64 {
    pub dirty_channels_pending: u32,
    pub ws1_venue_dirty_bit: u32,
    pub action_scores: [u16; 16],
    pub winning_action: u8,
    pub cadence_phase: u8,
    pub pruned_mask: u16,
    pub reflex_epoch: u32,
    pub ambient_wake_epoch: u32,
    pub need_due_mask: u32,
    pub actor_rank: u16,
    pub pruned_ceiling: u16,
    pub _pad: [u8; 4],
}

/// W1: Safe-Rust CG6 v3-MonarchL1 stack workspace (256 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct Cg6StackScratch256 {
    pub rep_table: [u8; 64],
    pub scatter: [u8; 64],
    pub h1: [i8; 64],
    pub h2: [i8; 64],
}

/// W1: 128-bit bit-vector world state for bounded depth-4 GOAP planner (16 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct State128(pub [u64; 2]);

/// W2: Unary/Dyadic factored CiF persistent pair delta (16 B exact).
/// 32,768 B holds 2,048 slots = 8 permanent pinned pairs for all 256 DA actors (0% Belady thrash).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct DyadDelta16 {
    pub target_and_ctx: u32,
    pub active_dyad_mask: u32,
    pub dyad_acc: [i8; 8],
}

/// W2: Derived index for eight chunks of 16 episodes. Rebuild at load.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EpochChunkIndex64 {
    pub chunk_tag_mask: [u16; 8],
    pub chunk_actor_sig: [u16; 8],
    pub chunk_max_imp: [u8; 8],
    /// Local slots maximizing B (low nibble) and B + relative day (high nibble).
    pub chunk_top_slot: [u8; 8],
    pub chunk_valence_hi: [i8; 8],
    pub chunk_min_day: [u8; 8],
}

/// W2: 384 B Log-Shift Half-Life Barrett Decay LUT (128 B F_SUB + 256 B M_SUB_48).
/// Eliminates mulhi_s16 sign flips, 18.13h saturation (covers 1s..100yr), and AVX2 u32 off-by-1.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct SfdbDecayLutV2 {
    pub f_sub: [u32; 32],
    pub m_sub_48: [u64; 32],
}

/// W2: 8 B episode row. Bits: template 0..10, actor 10..15, venue 15..19, importance 19..25,
/// valence + 4 25..28, day after `day_base` 28..36, signature 36..64.
/// `EpisodicTemplateTable` holds 64 templates per tag, so `tag = template >> 6`.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct TemplateEpisode8(pub u64);

/// W2: the D23 resident record, 1,536 B. Its 64 B `EpochChunkIndex64` is a separate row
/// (1,600 B per resident) and can be rebuilt from the episodes.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct ResidentMemory1536 {
    pub working_turns: [u32; 16],
    pub episodes: [TemplateEpisode8; 128],
    pub reflections: [u64; 32],
    pub actor_palette: [u32; 24],
    pub venue_palette: [u16; 12],
    pub inline_escape: [u64; 7],
    pub _zero: [u8; 8],
    /// Next slot is `cursor & 127`; 0..=127 while filling, then 128..=255.
    pub cursor: u32,
    pub day_base: u32,
}

/// W3: 64-citizen x 64-rumor bit-parallel SI-spread chunk (1,088 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct GossipChunkSoA64 {
    pub known_mask: [u64; 64],
    pub spreading_mask: [u64; 64],
    pub active_spreader_lanes: u64,
    pub epoch_rev: u32,
    pub district_id: u16,
    pub _pad: [u8; 50],
}

/// W3: Abelian Q16.16 Log-Disbelief Subjective Logic cell (16 B exact).
/// Bit `i` of `witness_mask` means that row `i` of the recipient's counted set for this root is in
/// use. The sum does not depend on arrival order, and a repeat of a counted witness adds nothing.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbelianBelief16 {
    pub log_disbelief_q16: u32,
    pub hop_and_flags: u16,
    pub root_slot: u16,
    pub witness_mask: u64,
}

/// W3: Epoch-tagged per-citizen rumor header (4 B exact). The memory lasts one visit: another
/// district's epoch clears it, also after coming back. It only saves work. Before a heard rumor adds
/// evidence, the exact belief record of (recipient, root) is read, and a counted witness adds nothing.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CitizenRumor4 {
    pub district_epoch: u16,
    pub heard_mask: u16,
}

/// W4: 64-citizen catch-up chunk header (64 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct CatchUpChunkHeader64 {
    pub last_eval_sec: u64,
    pub next_crossing_sec: u64,
    pub active_lane_mask: u64,
    pub dirty_rate_mask: u64,
    pub mode_and_realm: u32,
    pub wheel_next: u16,
    pub wheel_prev: u16,
    pub lut_id: u16,
    pub crossing_hint: u8,
    pub _pad: [u8; 21],
}

/// W4: Dedicated Pool 3 active need residual entry (7 B exact; fixes CitizenCold12 0 unused bits).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveNeedResidual7 {
    pub rem: [u8; 7],
}

/// W4: Bisectable cohort flow run descriptor (24 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CohortFlowRun24 {
    pub first_id: u32,
    pub len: u32,
    pub next_due_sec: u64,
    pub exc_mask_idx: u16,
    pub rate_profile: u16,
    pub flags: u32,
}

const _: () = assert!(size_of::<CurveLut16>() == 64);
const _: () = assert!(align_of::<CurveLut16>() == 64);
const _: () = assert!(size_of::<ActorPolicyHot64>() == 64);
const _: () = assert!(align_of::<ActorPolicyHot64>() == 64);
const _: () = assert!(size_of::<Cg6StackScratch256>() == 256);
const _: () = assert!(size_of::<State128>() == 16);
const _: () = assert!(size_of::<DyadDelta16>() == 16);
const _: () = assert!(size_of::<EpochChunkIndex64>() == 64);
const _: () = assert!(size_of::<SfdbDecayLutV2>() == 384);
const _: () = assert!(size_of::<TemplateEpisode8>() == 8);
const _: () = assert!(size_of::<ResidentMemory1536>() == 1536);
const _: () = assert!(size_of::<GossipChunkSoA64>() == 1088);
const _: () = assert!(size_of::<AbelianBelief16>() == 16);
const _: () = assert!(size_of::<CitizenRumor4>() == 4);
const _: () = assert!(size_of::<CatchUpChunkHeader64>() == 64);
const _: () = assert!(size_of::<ActiveNeedResidual7>() == 7);
const _: () = assert!(size_of::<CohortFlowRun24>() == 24);

// ============================================================================
// Compile-Time Exact Pure-Integer ROM Tables (ZERO libm, ZERO FMA)
// ============================================================================

/// Exact Log-Shift Half-Life Barrett LUT (384 B ROM):
/// F_SUB[i] = round(65536 * 2^(-i/32)), M_SUB_48[i] = ceil(2^48 / F_SUB[i]).
pub const SFDB_DECAY_LUT_V2: SfdbDecayLutV2 = SfdbDecayLutV2 {
    f_sub: [
        65536, 64132, 62757, 61413, 60097, 58809, 57549, 56316,
        55109, 53928, 52773, 51642, 50535, 49452, 48393, 47356,
        46341, 45348, 44376, 43425, 42495, 41584, 40693, 39821,
        38968, 38133, 37316, 36516, 35734, 34968, 34219, 33486,
    ],
    m_sub_48: [
        4294967296, 4388994211, 4485156664, 4583312601,
        4683677667, 4786256810, 4891048962, 4998135108,
        5107604506, 5219458848, 5333692925, 5450504952,
        5569901588, 5691882568, 5816439914, 5943808107,
        6073994448, 6206998693, 6342955127, 6481864749,
        6623719890, 6768828798, 6917036756, 7068505983,
        7223233852, 7381401325, 7543010417, 7708264233,
        7876951271, 8049501737, 8225692648, 8405750962,
    ],
};

/// Exact Q16.16 -log2(1 - k/128) ROM LUT (512 B) for Abelian Subjective Logic.
pub const NEG_LOG2_DISBELIEF_LUT: [u32; 128] = [
         0,    742,   1489,   2242,   3002,   3767,   4539,   5317,
      6102,   6893,   7691,   8496,   9307,  10126,  10952,  11785,
     12625,  13473,  14329,  15192,  16064,  16943,  17831,  18727,
     19632,  20546,  21468,  22399,  23340,  24290,  25250,  26220,
     27200,  28190,  29190,  30202,  31224,  32257,  33302,  34358,
     35427,  36507,  37600,  38706,  39825,  40957,  42103,  43264,
     44438,  45627,  46832,  48052,  49288,  50540,  51809,  53096,
     54400,  55722,  57063,  58424,  59804,  61205,  62627,  64070,
     65536,  67025,  68538,  70075,  71638,  73227,  74843,  76488,
     78161,  79865,  81600,  83367,  85168,  87004,  88876,  90786,
     92736,  94726,  96760,  98838, 100963, 103136, 105361, 107639,
    109974, 112368, 114824, 117345, 119936, 122599, 125340, 128163,
    131072, 134074, 137174, 140379, 143697, 147136, 150704, 154412,
    158272, 162296, 166499, 170897, 175510, 180360, 185472, 190876,
    196608, 202710, 209233, 216240, 223808, 232035, 241046, 251008,
    262144, 274769, 289344, 306582, 327680, 354880, 393216, 458752,
];

/// Exact 33-point Q16.16 logistic Hermite table (198 B ROM: 33*4 + 33*2) on [0, 12], spacing 3/8.
pub const HERMITE_P: [u32; 33] = [
    8388608, 9943296, 11394728, 12665372, 13716624, 14546446, 15177517, 15643971,
    15981542, 16222125, 16391720, 16510351, 16592886, 16650091, 16689637, 16716925,
    16735732, 16748683, 16757595, 16763726, 16767942, 16770841, 16772834, 16774204,
    16775146, 16775793, 16776238, 16776544, 16776754, 16776898, 16776998, 16777066,
    16777113,
];

pub const HERMITE_M: [u16; 33] = [
    6144, 5933, 5355, 4547, 3665, 2833, 2120, 1548,
    1110,  786,  552,  385,  267,  185,  128,   88,
      61,   42,   29,   20,   14,    9,    6,    4,
       3,    2,    1,    1,    1,    0,    0,    0,
       0,
];

/// Verified 0-error 27 * 2^47 reciprocal multiplier: ceil(2^36 / 27).
pub const HERMITE_M27: u64 = 0x97B4_25EE;

// ============================================================================
// W1: D21 Cognition — IAUS Q1.15 + CG6 256 B stack + SF4 Radix + [u64;2] GOAP
// ============================================================================

const W1_ACTORS: usize = 256;
const W1_ACTIONS: usize = 16;
const W1_CONSID: usize = 6;
const W1_SENSORS: usize = 32;
const W1_TICKS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy)]
struct NaiveActionAos64 {
    curve_kind: [u8; 6],
    sensor_idx: [u8; 6],
    params: [f32; 6],
    last_score: f32,
    weight: f32,
    pad: [u32; 5],
}

const _: () = assert!(size_of::<NaiveActionAos64>() == 64);

#[inline(always)]
fn eval_naive_curve_f32(kind: u8, x: f32, p: f32) -> f32 {
    // Pure rational/polynomial curves (ZERO libm calls, ZERO FMA).
    match kind & 3 {
        0 => {
            let xx = x * x;
            let num = xx * p;
            let den = xx + 0.125;
            (num / den).clamp(0.0, 1.0)
        }
        1 => {
            let inv = 1.0 - x;
            let q = inv * inv;
            (q * p).clamp(0.0, 1.0)
        }
        2 => {
            let t = x * (1.0 - x);
            (4.0 * t * p).clamp(0.0, 1.0)
        }
        _ => {
            let x2 = x * x;
            let x3 = x2 * x;
            (x3 / (x3 + 0.0625 * p + 0.05)).clamp(0.0, 1.0)
        }
    }
}

fn build_curve_lut16(kind: u8, param_q15: u16) -> CurveLut16 {
    let p = (param_q15 as f32) / 32768.0;
    let mut knots = [0i16; 17];
    for i in 0..=16 {
        let x = (i as f32) / 16.0;
        let y = eval_naive_curve_f32(kind, x, p);
        let q = (y * 32768.0 + 0.5) as i32;
        knots[i] = q.clamp(0, 32767) as i16;
    }
    let mut base = [0i16; 16];
    let mut delta = [0i16; 16];
    for i in 0..16 {
        base[i] = knots[i];
        delta[i] = knots[i + 1] - knots[i];
    }
    CurveLut16 { base, delta }
}

/// Rounded Q1.15 16-segment lookup with symmetric +1024 rounding (fixes negative-slope bias).
#[inline(always)]
pub fn eval_curve_lut16(curve: &CurveLut16, x: u16) -> u16 {
    let xc = x.min(32_768);
    let idx = ((xc >> 11) as usize).min(15);
    let frac = (xc as i32) - ((idx as i32) << 11);
    let y = (curve.base[idx] as i32) + (((curve.delta[idx] as i32) * frac + 1024) >> 11);
    y.clamp(0, 32_768) as u16
}

/// Exact integer IAUS compensation: s + (1 - s) * (1 - 1/C) * s in Q1.15.
#[inline(always)]
pub fn iaus_compensate_q15(s: u16, c_count: u32) -> u16 {
    if c_count <= 1 || s == 0 {
        return s;
    }
    let s64 = s as u64;
    let inv_s = 32_768u64 - s64;
    let mod_q15 = ((c_count as u64 - 1) * 32_768) / (c_count as u64);
    let make_up = (inv_s * mod_q15) >> 15;
    let delta = (make_up * s64) >> 15;
    (s64 + delta).min(32_768) as u16
}

/// Precompute strictly-safe monotone inverse floor table for C=6 compensation.
/// For t < 32768, comp(s, 6) >= t implies s >= table[t >> 7]. Handle 32768 separately.
fn build_inv_comp_floor_c6() -> [u16; 256] {
    let mut tbl = [0u16; 256];
    let mut s = 0u32;
    for b in 0..256usize {
        let thresh = (b as u32) << 7;
        while s <= 32_768 && (iaus_compensate_q15(s as u16, 6) as u32) < thresh {
            s += 1;
        }
        tbl[b] = s.min(32_768) as u16;
    }
    tbl
}

#[derive(Clone, Copy)]
struct ActionDefV2 {
    curve_idx: [u8; W1_CONSID],
    sensor_idx: [u8; W1_CONSID],
}

/// Unpruned exact Q1.15 oracle for verifying zero false prunes across multi-tick partial updates.
fn iaus_eval_actor_oracle(
    sensors: &[u16; W1_SENSORS],
    actions: &[ActionDefV2; W1_ACTIONS],
    luts: &[CurveLut16; 16],
) -> (u8, u16) {
    let mut best_act = 0u8;
    let mut best_score = 0u16;
    for a in 0..W1_ACTIONS {
        let mut prod = 32_768u32;
        for c in 0..W1_CONSID {
            let cv = eval_curve_lut16(
                &luts[actions[a].curve_idx[c] as usize],
                sensors[actions[a].sensor_idx[c] as usize],
            ) as u32;
            prod = (prod * cv) >> 15;
        }
        let comp = iaus_compensate_q15(prod as u16, W1_CONSID as u32);
        if comp > best_score {
            best_score = comp;
            best_act = a as u8;
        }
    }
    (best_act, best_score)
}

/// Pruned exact Q1.15 IAUS evaluation with incumbent-first monotone-inverted branch-and-bound
/// and exact `pruned_mask` + `pruned_ceiling` recovery when an incumbent drops on partial-dirty ticks.
#[inline(always)]
fn iaus_eval_actor_v2(
    actor: &mut ActorPolicyHot64,
    sensors: &[u16; W1_SENSORS],
    actions: &[ActionDefV2; W1_ACTIONS],
    luts: &[CurveLut16; 16],
    cue_to_actions: &[u16; W1_SENSORS],
    inv_comp_floor: &[u16; 256],
    force_all: bool,
) -> (u8, u16, u64) {
    let pending = actor.dirty_channels_pending;
    if pending == 0 && !force_all {
        return (
            actor.winning_action,
            actor.action_scores[actor.winning_action as usize],
            0,
        );
    }

    let mut dirty_act_mask: u16 = if force_all {
        0xFFFF
    } else {
        let mut m = 0u16;
        let mut p = pending;
        while p != 0 && m != u16::MAX {
            let bit = p.trailing_zeros() as usize;
            p &= p - 1;
            m |= cue_to_actions[bit];
        }
        m
    };

    // Always evaluate previous winner first (if dirty) to seed strong incumbent for branch-and-bound.
    let prev = (actor.winning_action as usize) & 15;
    let mut work = 0u64;
    if (dirty_act_mask & (1u16 << prev)) != 0 {
        let mut prod = 32_768u32;
        for c in 0..W1_CONSID {
            let cv = eval_curve_lut16(
                &luts[actions[prev].curve_idx[c] as usize],
                sensors[actions[prev].sensor_idx[c] as usize],
            ) as u32;
            work += 1;
            prod = (prod * cv) >> 15;
            if prod == 0 {
                break;
            }
        }
        actor.action_scores[prev] = iaus_compensate_q15(prod as u16, W1_CONSID as u32);
        actor.pruned_mask &= !(1u16 << prev);
        dirty_act_mask &= !(1u16 << prev);
    }

    // Best known score across clean AND unpruned actions + updated previous winner.
    let mut best_act = 0u8;
    let mut best_score = 0u16;
    let unpruned_clean = !(dirty_act_mask | actor.pruned_mask);
    let mut ucm = unpruned_clean;
    while ucm != 0 {
        let a = ucm.trailing_zeros() as usize;
        ucm &= ucm - 1;
        let sc = actor.action_scores[a];
        if sc > best_score {
            best_score = sc;
            best_act = a as u8;
        }
    }

    // A clean, pruned action can recover only if its compensated prefix can beat the
    // new exact incumbent (or tie it with a lower index). Dirty actions always run.
    if actor.pruned_mask != 0 && best_score <= actor.pruned_ceiling {
        let mut clean = actor.pruned_mask & !dirty_act_mask;
        let mut ceiling = 0;
        while clean != 0 {
            let i = clean.trailing_zeros() as usize;
            clean &= clean - 1;
            let upper = actor.action_scores[i];
            if upper > best_score || (upper == best_score && (i as u8) < best_act) {
                dirty_act_mask |= 1 << i;
            } else {
                ceiling = ceiling.max(upper);
            }
        }
        actor.pruned_ceiling = ceiling;
    }

    // Evaluate remaining dirty actions with monotone-inverted compensation branch-and-bound.
    let mut m = dirty_act_mask;
    while m != 0 {
        let a = m.trailing_zeros() as usize;
        m &= m - 1;
        // Lower action index wins on tie: need >= best_score if a < best_act, else > best_score.
        let needed_comp = if (a as u8) < best_act {
            best_score
        } else {
            best_score.saturating_add(1).min(32_768)
        };
        let min_raw = if needed_comp == 32_768 {
            32_768 // comp(32767, 6) == 32767. Keep this endpoint out of the 512 B ROM.
        } else {
            inv_comp_floor[(needed_comp >> 7) as usize] as u32
        };

        let mut prod = 32_768u32;
        let mut pruned = false;
        for c in 0..W1_CONSID {
            let cv = eval_curve_lut16(
                &luts[actions[a].curve_idx[c] as usize],
                sensors[actions[a].sensor_idx[c] as usize],
            ) as u32;
            work += 1;
            prod = (prod * cv) >> 15;
            if prod == 0 {
                break; // an exact zero remains zero through every remaining factor
            }
            if prod < min_raw && c + 1 < W1_CONSID {
                pruned = true;
                break;
            }
        }
        // Each remaining Q15 factor is <= 1. Compensation is monotone on the integer
        // grid, so the score at a partial product is a safe upper bound.
        let comp = iaus_compensate_q15(prod as u16, W1_CONSID as u32);
        actor.action_scores[a] = comp;
        if pruned {
            actor.pruned_mask |= 1u16 << a;
            actor.pruned_ceiling = actor.pruned_ceiling.max(comp);
        } else {
            actor.pruned_mask &= !(1u16 << a);
            if comp > best_score || (comp == best_score && (a as u8) < best_act) {
                best_score = comp;
                best_act = a as u8;
            }
        }
    }

    if actor.pruned_mask == 0 {
        actor.pruned_ceiling = 0;
    }
    actor.winning_action = best_act;
    actor.dirty_channels_pending = 0;
    (best_act, best_score, work)
}

// --- W1B: Safe-Rust CG6 v3-MonarchL1 (128->64->64->32, 3,088 B <= 3,200 B trunk, 256 B stack) ---

struct Cg6TrunkV2 {
    // Full 128-input Monarch block-diagonal L1: 8 blocks x (16 in -> 8 out) = 1,024 B
    w1_blocks: [[[i8; 16]; 8]; 8],
    // Sparse 2:4 Monarch L2: 64 out x 16 active taps = 1,024 B + 16 B tap offsets
    w2_vals: [[i8; 16]; 64],
    w2_idx: [u8; 16],
    // Compact WHT-paired L3 head: 32 out x 32 folded taps = 1,024 B
    w3_head: [[i8; 32]; 32],
}

const _: () = assert!(size_of::<Cg6TrunkV2>() <= 3200);

#[inline(always)]
pub fn cg6_clamp_obs(v: i8) -> i8 {
    v.clamp(-31, 31)
}

/// Exact i64 scalar oracle for 128-input CG6 (used for 0-ULP verification).
fn cg6_eval_single_i64_oracle(trunk: &Cg6TrunkV2, raw_obs: &[i8; 128]) -> [i16; 32] {
    let mut obs = [0i64; 128];
    for i in 0..128 {
        obs[i] = cg6_clamp_obs(raw_obs[i]) as i64;
    }
    let mut h1 = [0i64; 64];
    for blk in 0..8 {
        let in_base = blk * 16;
        let out_base = blk * 8;
        for o in 0..8 {
            let mut acc = 0i64;
            for k in 0..16 {
                acc += obs[in_base + k] * (trunk.w1_blocks[blk][o][k] as i64);
            }
            h1[out_base + o] = (acc >> 5).clamp(0, 127);
        }
    }
    let mut h2 = [0i64; 64];
    for o in 0..64 {
        let mut acc = 0i64;
        for t in 0..16 {
            let idx = (trunk.w2_idx[t] as usize + o) & 63;
            acc += h1[idx] * (trunk.w2_vals[o][t] as i64);
        }
        h2[o] = (acc >> 6).clamp(0, 127);
    }
    let mut logits = [0i16; 32];
    for o in 0..32 {
        let mut acc = 0i64;
        for k in 0..32 {
            // Pairwise WHT sum/diff fold across all 64 h2 channels.
            let v = if (o & 1) == 0 {
                h2[k] + h2[k + 32]
            } else {
                h2[k] - h2[k + 32]
            };
            acc += v * (trunk.w3_head[o][k] as i64);
        }
        logits[o] = (acc >> 4).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
    }
    logits
}

/// Safe-Rust 128-input CG6 packet evaluator that works inside one Cg6StackScratch256.
fn cg6_eval_packet_v2(
    trunk: &Cg6TrunkV2,
    obs_packet: &[[i8; 128]; 64],
    out_logits: &mut [[i16; 32]; 64],
) -> u64 {
    let mut scratch = Cg6StackScratch256 {
        rep_table: [0u8; 64],
        scatter: [0u8; 64],
        h1: [0i8; 64],
        h2: [0i8; 64],
    };

    // Pass 1: exact ascending-order deduplication into rep_table / scatter (128 B).
    let mut unique_count = 0usize;
    for a in 0..64 {
        let mut found = None;
        for u in 0..unique_count {
            let rep = scratch.rep_table[u] as usize;
            if obs_packet[a] == obs_packet[rep] {
                found = Some(u as u8);
                break;
            }
        }
        if let Some(u_idx) = found {
            scratch.scatter[a] = u_idx;
        } else {
            let u_idx = unique_count as u8;
            scratch.rep_table[unique_count] = a as u8;
            scratch.scatter[a] = u_idx;
            unique_count += 1;
        }
    }

    // Pass 2: compute each unique representative in the h1 and h2 halves of the scratch.
    let mut macs = 0u64;
    for u in 0..unique_count {
        let rep = scratch.rep_table[u] as usize;
        let raw = &obs_packet[rep];
        // L1: consumes all 128 clamped inputs (8 blocks x 16->8) into h1[64].
        for blk in 0..8 {
            let in_base = blk * 16;
            let out_base = blk * 8;
            for o in 0..8 {
                let mut acc = 0i32;
                for k in 0..16 {
                    let cl = cg6_clamp_obs(raw[in_base + k]) as i32;
                    acc += cl * (trunk.w1_blocks[blk][o][k] as i32);
                }
                scratch.h1[out_base + o] = (acc >> 5).clamp(0, 127) as i8;
            }
        }
        macs += 8 * 8 * 16;

        // L2 into h2[64] (64 B).
        for o in 0..64 {
            let mut acc = 0i32;
            for t in 0..16 {
                let idx = (trunk.w2_idx[t] as usize + o) & 63;
                acc += (scratch.h1[idx] as i32) * (trunk.w2_vals[o][t] as i32);
            }
            scratch.h2[o] = (acc >> 6).clamp(0, 127) as i8;
        }
        macs += 64 * 16;

        // L3 WHT-paired head directly to representative output slot.
        for o in 0..32 {
            let mut acc = 0i32;
            if (o & 1) == 0 {
                for k in 0..32 {
                    let v = (scratch.h2[k] as i32) + (scratch.h2[k + 32] as i32);
                    acc += v * (trunk.w3_head[o][k] as i32);
                }
            } else {
                for k in 0..32 {
                    let v = (scratch.h2[k] as i32) - (scratch.h2[k + 32] as i32);
                    acc += v * (trunk.w3_head[o][k] as i32);
                }
            }
            out_logits[rep][o] = (acc >> 4).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        }
        macs += 32 * 32;
    }

    // Pass 3: scatter unique outputs to all 64 slots.
    for a in 0..64 {
        let rep = scratch.rep_table[scratch.scatter[a] as usize] as usize;
        if a != rep {
            out_logits[a] = out_logits[rep];
        }
    }
    macs
}

// --- W1C: Zero-Pre-Sort SF4 Radix Arbitration (with Exact Wide-Span / Wide-ActorId Fallback) ---

#[derive(Clone, Copy, Debug)]
struct Sf4Candidate {
    prio: u8,
    fifo_ticket: u64,
    actor_id: u64,
    prod: u8,
    seq: u8,
    slot: u16,
}

/// Reference order for SF4: ranks tickets and actors first, then sorts the rank tuples. It is only
/// used to check the output; the timed baseline is one sort of the full tuple.
fn sf4_sort_naive(cands: &[Sf4Candidate], out_slots: &mut Vec<u16>) -> u64 {
    let mut comps = 0u64;
    let mut tickets: Vec<u64> = cands.iter().map(|c| c.fifo_ticket).collect();
    tickets.sort_unstable_by(|a, b| {
        comps += 1;
        a.cmp(b)
    });
    tickets.dedup();

    let mut actors: Vec<u64> = cands.iter().map(|c| c.actor_id).collect();
    actors.sort_unstable_by(|a, b| {
        comps += 1;
        a.cmp(b)
    });
    actors.dedup();

    let mut ranked: Vec<(u8, usize, usize, u8, u8, u16)> = Vec::with_capacity(cands.len());
    for c in cands {
        let fr = tickets
            .binary_search_by(|probe| {
                comps += 1;
                probe.cmp(&c.fifo_ticket)
            })
            .unwrap_or(0);
        let ar = actors
            .binary_search_by(|probe| {
                comps += 1;
                probe.cmp(&c.actor_id)
            })
            .unwrap_or(0);
        ranked.push((c.prio, fr, ar, c.prod, c.seq, c.slot));
    }
    ranked.sort_unstable_by(|a, b| {
        comps += 1;
        a.cmp(b)
    });
    out_slots.clear();
    for r in ranked {
        out_slots.push(r.5);
    }
    comps
}

/// Ticketed, actor-bound subset of D21 SF4. The caller validates the proposal bindings
/// and reserves at most 1,024 unique slots. The actor table is only a speed hint.
/// A direct slot collision, a stale rank or a noncanonical gather takes the entire
/// phase through the original tuple, including the full actor ID and final slot.
fn sf4_sort_v2(
    cands: &[Sf4Candidate],
    actor_id_table: &[u64; 256],
    actor_rank_table: &[u16; 256],
    min_live_ticket: u64,
    buf_a: &mut [(u32, u16); 1024],
    buf_b: &mut [(u32, u16); 1024],
    out_slots: &mut [u16; 1024],
) -> (usize, u64) {
    let n = cands.len();
    assert!(n <= out_slots.len());
    if n == 0 {
        return (0, 0);
    }

    // Before publishing any priority bucket, certify the live rank order. Borrow the
    // still-empty output for rank -> table slot and buffer B for the prepacked keys.
    let mut work = 0;
    let mut prio_counts = [0usize; 8];
    let by_rank = &mut out_slots[..512];
    by_rank.fill(u16::MAX);
    let mut packable = cands.iter().enumerate().all(|(i, c)| {
        work += 1;
        let h = (c.actor_id & 255) as usize;
        let rank = actor_rank_table[h] as usize;
        let Some(td) = c.fifo_ticket.checked_sub(min_live_ticket) else { return false };
        if td >= 1024 || c.prod >= 16 || c.prio >= 8 || c.slot >= 1024
            || (i > 0 && cands[i - 1].slot >= c.slot)
            || actor_id_table[h] != c.actor_id || rank >= by_rank.len()
            || (by_rank[rank] != u16::MAX && by_rank[rank] != h as u16)
        {
            return false;
        }
        by_rank[rank] = h as u16;
        prio_counts[c.prio as usize] += 1;
        let key = ((td as u32) << 21) | ((rank as u32) << 12) | ((c.prod as u32) << 8) | c.seq as u32;
        buf_b[i] = (key, i as u16);
        true
    });
    if packable {
        let mut previous = None;
        for &h in by_rank.iter() {
            work += 1;
            if h != u16::MAX {
                let id = actor_id_table[h as usize];
                if previous.is_some_and(|p| p >= id) {
                    packable = false;
                    break;
                }
                previous = Some(id);
            }
        }
    }
    if !packable {
        for (i, slot) in out_slots[..n].iter_mut().enumerate() {
            *slot = i as u16;
        }
        out_slots[..n].sort_unstable_by_key(|&i| {
            work += 1;
            let c = cands[i as usize];
            (c.prio, c.fifo_ticket, c.actor_id, c.prod, c.seq, c.slot)
        });
        for slot in &mut out_slots[..n] {
            *slot = cands[*slot as usize].slot;
        }
        return (n, work + 2 * n as u64);
    }
    let mut prio_offs = [0usize; 8];
    let mut sum = 0usize;
    for p in 0..8 {
        prio_offs[p] = sum;
        sum += prio_counts[p];
    }

    let mut cursors = prio_offs;
    let mut prio_sorted = [true; 8];
    let mut prio_last = [0u32; 8];
    work += 2 * n as u64; // bucket scatter and final output
    for (idx, c) in cands.iter().enumerate() {
        let p = c.prio as usize;
        let pos = cursors[p];
        cursors[p] = pos + 1;
        let key = buf_b[idx].0;
        if pos > prio_offs[p] && key < prio_last[p] {
            prio_sorted[p] = false;
        }
        prio_last[p] = key;
        buf_a[pos] = buf_b[idx];
    }

    let mut hist = [0u16; 256];
    for p in 0..8 {
        let start = prio_offs[p];
        let len = prio_counts[p];
        let end = start + len;
        if len <= 1 {
            if len == 1 {
                out_slots[start] = cands[buf_a[start].1 as usize].slot;
            }
            continue;
        }

        if prio_sorted[p] {
            for i in start..end {
                out_slots[i] = cands[buf_a[i].1 as usize].slot;
            }
            continue;
        }

        // Constant-byte-skipping 4-pass 8-bit LSD radix sort (true O(K), 0 allocs!).
        work += len as u64;
        let first_key = buf_a[start].0;
        let mut diff_mask = 0u32;
        for i in (start + 1)..end {
            diff_mask |= buf_a[i].0 ^ first_key;
        }

        let mut in_a = true;
        for pass in 0..4u32 {
            let shift = pass * 8;
            if ((diff_mask >> shift) & 0xFF) == 0 {
                continue;
            }
            hist.fill(0);
            if in_a {
                for i in start..end {
                    hist[((buf_a[i].0 >> shift) & 0xFF) as usize] += 1;
                }
                let mut acc = start as u16;
                for h in hist.iter_mut() {
                    let c = *h;
                    *h = acc;
                    acc += c;
                }
                for i in start..end {
                    let b = ((buf_a[i].0 >> shift) & 0xFF) as usize;
                    let dst = hist[b] as usize;
                    buf_b[dst] = buf_a[i];
                    hist[b] = (dst + 1) as u16;
                }
            } else {
                for i in start..end {
                    hist[((buf_b[i].0 >> shift) & 0xFF) as usize] += 1;
                }
                let mut acc = start as u16;
                for h in hist.iter_mut() {
                    let c = *h;
                    *h = acc;
                    acc += c;
                }
                for i in start..end {
                    let b = ((buf_b[i].0 >> shift) & 0xFF) as usize;
                    let dst = hist[b] as usize;
                    buf_a[dst] = buf_b[i];
                    hist[b] = (dst + 1) as u16;
                }
            }
            work += 2 * len as u64; // count keys, then scatter
            in_a = !in_a;
        }

        let src = if in_a { &buf_a[start..end] } else { &buf_b[start..end] };
        for i in 0..len {
            out_slots[start + i] = cands[src[i].1 as usize].slot;
        }
    }
    (n, work)
}

// --- W1D: Bounded [u64; 2] Bit-Vector GOAP Repair Planner ---

#[derive(Clone, Copy)]
struct GoapOp128 {
    pre_pos: State128,
    pre_neg: State128,
    eff_add: State128,
    eff_del: State128,
    cost: u16,
    id: u16,
}

#[inline(always)]
fn state_satisfies(s: State128, goal_pos: State128, goal_neg: State128) -> bool {
    ((s.0[0] & goal_pos.0[0]) == goal_pos.0[0])
        && ((s.0[1] & goal_pos.0[1]) == goal_pos.0[1])
        && ((s.0[0] & goal_neg.0[0]) == 0)
        && ((s.0[1] & goal_neg.0[1]) == 0)
}

#[inline(always)]
fn apply_op(s: State128, op: &GoapOp128) -> State128 {
    State128([
        (s.0[0] | op.eff_add.0[0]) & !op.eff_del.0[0],
        (s.0[1] | op.eff_add.0[1]) & !op.eff_del.0[1],
    ])
}

/// A plan of at most four operators, in order, with its total cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GoapPlan {
    cost: u32,
    len: u8,
    op_ids: [u16; GOAP_MAX_DEPTH],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GoapOutcome {
    /// The cheapest plan within the depth limit.
    Plan(GoapPlan),
    /// No plan exists within the depth limit.
    NoPlan,
    /// The bounded search could not decide. The caller keeps its current plan or searches again
    /// with more room; it must not read this as "no plan".
    Truncated,
}

const GOAP_MAX_DEPTH: usize = 4;
const GOAP_RING: usize = 32;
const GOAP_CLOSED: usize = 32;
const GOAP_EXPANSIONS: usize = 32;

/// Reference planner: open list and hash map without bounds, uniform cost. Visited states are keyed
/// by (state, depth), because a cheaper but deeper duplicate can lack the steps to finish.
/// Returns the cheapest cost, the work and the bytes its two containers grew to.
fn goap_plan_naive_hashmap(
    start: State128,
    goal_pos: State128,
    goal_neg: State128,
    ops: &[GoapOp128],
) -> (Option<u32>, u64, usize) {
    let mut best_g: HashMap<(State128, u8), u32> = HashMap::new();
    let mut open: Vec<(u32, u8, u16, State128)> = Vec::new();
    best_g.insert((start, 0), 0);
    open.push((0, 0, 0, start));
    let mut work = 1u64;
    let mut best_goal: Option<u32> = None;

    while !open.is_empty() {
        let mut best_i = 0usize;
        for i in 1..open.len() {
            if (open[i].0, open[i].1, open[i].2) < (open[best_i].0, open[best_i].1, open[best_i].2) {
                best_i = i;
            }
        }
        let (cost, depth, _op_id, st) = open.swap_remove(best_i);
        if state_satisfies(st, goal_pos, goal_neg) {
            best_goal = Some(cost);
            break;
        }
        if depth as usize >= GOAP_MAX_DEPTH {
            continue;
        }
        for op in ops {
            work += 1;
            if state_satisfies(st, op.pre_pos, op.pre_neg) {
                let ns = apply_op(st, op);
                let nc = cost + op.cost as u32;
                let better = best_g.get(&(ns, depth + 1)).map_or(true, |&prev| nc < prev);
                if better {
                    best_g.insert((ns, depth + 1), nc);
                    open.push((nc, depth + 1, op.id, ns));
                }
            }
        }
    }
    let bytes = open.capacity() * size_of::<(u32, u8, u16, State128)>()
        + best_g.capacity() * size_of::<((State128, u8), u32)>();
    (best_goal, work, bytes)
}

#[derive(Clone, Copy)]
struct GoapNode {
    state: State128,
    g_cost: u32,
    f_cost: u32,
    depth: u8,
    used: bool,
    path: [u8; GOAP_MAX_DEPTH], // indices into `ops`; the first `depth` are set
}

/// Best known cost of a state at a depth. The depth sits in what was padding of the 32 B entry.
#[derive(Clone, Copy)]
struct GoapClosed {
    state: State128,
    g_cost: u32,
    depth: u8,
    path: [u8; GOAP_MAX_DEPTH],
}

/// Stack memory of one `goap_plan_v2` search: node ring plus closed set.
const GOAP_SCRATCH_BYTES: usize = GOAP_RING * size_of::<GoapNode>() + GOAP_CLOSED * size_of::<GoapClosed>();
const _: () = assert!(GOAP_SCRATCH_BYTES == 2_048);

/// Zero-alloc bounded [u64; 2] bit-vector GOAP planner (A*, 32-node stack ring, max depth 4).
/// The heuristic never exceeds the true rest cost: one more operator costs at least `min_cost`, and
/// `missing` goal bits cost at least `missing` times the best cost per goal bit of any operator.
/// A plan is returned only when no node dropped from the ring could have led to a cheaper one.
/// The relevance filter propagates both positive and negative literals backward from the goal.
fn goap_plan_v2(
    start: State128,
    goal_pos: State128,
    goal_neg: State128,
    ops: &[GoapOp128],
) -> (GoapOutcome, u64) {
    assert!(ops.len() <= 256);
    let path_before = |a: &[u8; 4], b: &[u8; 4], depth: u8| {
        let ids = |i: &u8| ops[*i as usize].id;
        a[..depth as usize].iter().map(ids).lt(b[..depth as usize].iter().map(ids))
    };
    let goal_bits = |on: State128, off: State128| {
        (on.0[0] & goal_pos.0[0]).count_ones()
            + (on.0[1] & goal_pos.0[1]).count_ones()
            + (off.0[0] & goal_neg.0[0]).count_ones()
            + (off.0[1] & goal_neg.0[1]).count_ones()
    };
    let min_cost = ops.iter().map(|o| o.cost).min().unwrap_or(0) as u32;
    // Best (cost, goal bits) pair by cost per bit, compared without division.
    let mut ratio: Option<(u32, u32)> = None;
    for op in ops {
        let bits = goal_bits(op.eff_add, op.eff_del);
        let cost = op.cost as u32;
        if bits != 0 && ratio.is_none_or(|(c, b)| cost * b < c * bits) {
            ratio = Some((cost, bits));
        }
    }
    let h_of = |st: State128| -> u32 {
        let missing = goal_bits(State128([!st.0[0], !st.0[1]]), st);
        match ratio {
            _ if missing == 0 => 0,
            Some((cost, bits)) => min_cost.max((missing * cost).div_ceil(bits)),
            None => 0,
        }
    };
    let mut work = 1 + 2 * ops.len() as u64; // min cost and ratio scans
    if ratio.is_none() && !state_satisfies(start, goal_pos, goal_neg) {
        return (GoapOutcome::NoPlan, work); // no operator touches the goal
    }

    let mut ring = [GoapNode {
        state: start,
        g_cost: 0,
        f_cost: h_of(start),
        depth: 0,
        used: false,
        path: [0; GOAP_MAX_DEPTH],
    }; GOAP_RING];
    ring[0].used = true;
    let mut closed = [GoapClosed { state: start, g_cost: 0, depth: 0, path: [0; 4] }; GOAP_CLOSED];
    let mut closed_len = 1usize;

    let mut dropped_f: Option<u32> = None;

    let mut rel_pos0 = goal_pos.0[0];
    let mut rel_pos1 = goal_pos.0[1];
    let mut rel_neg0 = goal_neg.0[0];
    let mut rel_neg1 = goal_neg.0[1];
    // A shortest optimal plan has no removable operator. Every effect it needs either
    // establishes a goal literal or supports a later precondition. At depth four the first
    // step has at most three such successors. In-place propagation can only add extra bits.
    for _ in 1..GOAP_MAX_DEPTH {
        let before = (rel_pos0, rel_pos1, rel_neg0, rel_neg1);
        for op in ops {
            work += 1;
            if (op.eff_add.0[0] & rel_pos0) | (op.eff_add.0[1] & rel_pos1)
                | (op.eff_del.0[0] & rel_neg0) | (op.eff_del.0[1] & rel_neg1) != 0
            {
                rel_pos0 |= op.pre_pos.0[0];
                rel_pos1 |= op.pre_pos.0[1];
                rel_neg0 |= op.pre_neg.0[0];
                rel_neg1 |= op.pre_neg.0[1];
            }
        }
        if before == (rel_pos0, rel_pos1, rel_neg0, rel_neg1) { break; }
    }

    for expansion in 0..=GOAP_EXPANSIONS {
        let mut best_i: Option<usize> = None;
        for i in 0..GOAP_RING {
            let key = |n: &GoapNode| (n.f_cost, n.depth);
            if ring[i].used && best_i.is_none_or(|bi| {
                key(&ring[i]) < key(&ring[bi]) || (key(&ring[i]) == key(&ring[bi])
                    && path_before(&ring[i].path, &ring[bi].path, ring[i].depth))
            }) {
                best_i = Some(i);
            }
        }
        let Some(idx) = best_i else {
            let end = if dropped_f.is_some() { GoapOutcome::Truncated } else { GoapOutcome::NoPlan };
            return (end, work);
        };
        let node = ring[idx];
        ring[idx].used = false;

        if dropped_f.is_some_and(|f| f <= node.f_cost) {
            return (GoapOutcome::Truncated, work); // a dropped path could win, even by a tie
        }
        if state_satisfies(node.state, goal_pos, goal_neg) {
            let mut op_ids = [0u16; GOAP_MAX_DEPTH];
            for (id, &o) in op_ids.iter_mut().zip(&node.path[..node.depth as usize]) {
                *id = ops[o as usize].id;
            }
            return (GoapOutcome::Plan(GoapPlan { cost: node.g_cost, len: node.depth, op_ids }), work);
        }
        if expansion == GOAP_EXPANSIONS {
            break; // may accept a completed plan after 32 expansions, never expand a 33rd
        }

        for (op_idx, op) in ops.iter().enumerate() {
            work += 1;
            if !state_satisfies(node.state, op.pre_pos, op.pre_neg) {
                continue;
            }
            let ns = apply_op(node.state, op);
            let advances = ((ns.0[0] & !node.state.0[0] & rel_pos0)
                | (ns.0[1] & !node.state.0[1] & rel_pos1)
                | (!ns.0[0] & node.state.0[0] & rel_neg0)
                | (!ns.0[1] & node.state.0[1] & rel_neg1))
                != 0;
            if !advances {
                continue;
            }
            // Four 16-bit costs and even 256 * 65535 heuristic units fit in u32.
            let nc = node.g_cost + op.cost as u32;
            let nd = node.depth + 1;
            if nd as usize == GOAP_MAX_DEPTH && !state_satisfies(ns, goal_pos, goal_neg) {
                continue;
            }
            let mut path = node.path;
            path[node.depth as usize] = op_idx as u8;

            // Equal depth and cost can still improve the canonical operator-ID path.
            if closed[..closed_len].iter().any(|c| c.state == ns && c.depth <= nd && c.g_cost <= nc
                && (c.depth < nd || c.g_cost < nc || !path_before(&path, &c.path, nd))) {
                continue;
            }
            let nf = nc + h_of(ns);
            let successor = GoapNode { state: ns, g_cost: nc, f_cost: nf, depth: nd, used: true, path };
            if let Some(c) = closed[..closed_len].iter_mut().find(|c| c.state == ns && c.depth == nd) {
                c.g_cost = nc;
                c.path = path;
                // An earlier route to this same subproblem may still be open. Replace
                // it in place so a cost or tie improvement never spends two expansions.
                if let Some(open) = ring.iter_mut().find(|n| n.used && n.state == ns && n.depth == nd) {
                    *open = successor;
                    continue;
                }
            } else if closed_len < GOAP_CLOSED {
                closed[closed_len] = GoapClosed { state: ns, g_cost: nc, depth: nd, path };
                closed_len += 1;
            } // A full closed set costs repeated work, never a wrong answer.

            let mut dst = None;
            let mut worst_i = 0usize;
            for i in 0..GOAP_RING {
                if !ring[i].used {
                    dst = Some(i);
                    break;
                }
                if ring[i].f_cost >= ring[worst_i].f_cost {
                    worst_i = i;
                }
            }
            let dst = match dst {
                Some(i) => i,
                None => {
                    // The ring is full: the node with the largest `f` is dropped, and remembered.
                    let worst_f = ring[worst_i].f_cost;
                    let lost = worst_f.max(nf);
                    dropped_f = Some(dropped_f.map_or(lost, |f| f.min(lost)));
                    if nf >= worst_f {
                        continue;
                    }
                    worst_i
                }
            };
            ring[dst] = successor;
        }
    }
    (GoapOutcome::Truncated, work) // expansion limit
}

fn build_w1_goap_ops() -> [GoapOp128; 16] {
    // 16 survival/repair operators over 128-bit state:
    // Bit 0: has_wood, 1: has_coin, 2: at_market, 3: has_food, 4: has_torch,
    // 5: bridge_fixed, 6: warm, 7: fed, 8: sheltered, 9: has_tool,
    // 10: blocked/cursed (negative precondition / goal_neg test!), 11..15: distractors.
    let mut ops = [GoapOp128 {
        pre_pos: State128([0, 0]),
        pre_neg: State128([0, 0]),
        eff_add: State128([0, 0]),
        eff_del: State128([0, 0]),
        cost: 10,
        id: 0,
    }; 16];
    let defs: [(u64, u64, u64, u64, u16); 16] = [
        (0, 0, 1 << 0, 0, 3),                        // chop_wood -> has_wood
        (0, 0, 1 << 2, 0, 2),                        // walk_market -> at_market
        (1 << 2, 0, 1 << 1, 0, 4),                   // work_shift -> has_coin
        ((1 << 1) | (1 << 2), 0, 1 << 3, 1 << 1, 2), // buy_food -> has_food
        (1 << 3, 0, 1 << 7, 1 << 3, 1),              // eat_food -> fed
        (1 << 0, 0, 1 << 4, 0, 2),                   // craft_torch -> has_torch
        (1 << 4, 0, 1 << 6, 0, 1),                   // light_fire -> warm
        ((1 << 0) | (1 << 9), 1 << 10, 1 << 5, 0, 3),// repair_bridge (requires !blocked) -> bridge_fixed
        (1 << 2, 0, 1 << 9, 0, 3),                   // borrow_tool -> has_tool
        (1 << 5, 0, 1 << 8, 0, 2),                   // cross_shelter -> sheltered
        (1 << 9, 0, 0, 1 << 10, 2),                  // clear_rubble (eff_del bit 10!)
        (0, 0, 1 << 11, 0, 5),                       // distractor 1
        (1 << 11, 0, 1 << 12, 0, 5),                 // distractor 2
        (1 << 12, 0, 1 << 13, 0, 5),                 // distractor 3
        (0, 0, 1 << 14, 0, 6),                       // distractor 4
        (1 << 14, 0, 1 << 15, 0, 6),                 // distractor 5
    ];
    for (i, &(pp, pn, ea, ed, cost)) in defs.iter().enumerate() {
        ops[i] = GoapOp128 {
            pre_pos: State128([pp, 0]),
            pre_neg: State128([pn, 0]),
            eff_add: State128([ea, 0]),
            eff_del: State128([ed, 0]),
            cost,
            id: i as u16,
        };
    }
    ops
}

/// Mixes a whole timed output into a kernel digest, in order.
fn mix_all(acc: u64, values: impl Iterator<Item = u64>) -> u64 {
    values.fold(acc, mix_u64)
}

pub fn bench_w1() -> KernelReport {
    let mut rng = SplitMix64::new(0xD210_0001_2026_0001);

    // Build 16 CurveLut16 ROM entries & matching f32 naive AoS table.
    let mut luts = [CurveLut16 { base: [0; 16], delta: [0; 16] }; 16];
    let mut curve_params = [0u16; 16];
    for i in 0..16 {
        let p = 18_000 + (rng.next_u32() % 14_000) as u16;
        curve_params[i] = p;
        luts[i] = build_curve_lut16((i & 3) as u8, p);
    }

    // 16 actions each depend on 6 real sensors out of 32 (so mutating sensor s affects exact actions in cue_to_actions[s]!).
    let mut action_defs = [ActionDefV2 {
        curve_idx: [0; W1_CONSID],
        sensor_idx: [0; W1_CONSID],
    }; W1_ACTIONS];
    let mut cue_to_actions = [0u16; W1_SENSORS];
    for a in 0..W1_ACTIONS {
        for c in 0..W1_CONSID {
            // Sensors 0..15 shared across ~3 actions; sensors 16..31 specialized to 1..2 actions.
            let s_idx = if c < 4 {
                ((a + c * 4) & 15) as u8
            } else {
                (16 + ((a + (c - 4) * 7) & 15)) as u8
            };
            let c_idx = ((a + c * 3) & 15) as u8;
            action_defs[a].sensor_idx[c] = s_idx;
            action_defs[a].curve_idx[c] = c_idx;
            cue_to_actions[s_idx as usize] |= 1u16 << a;
        }
    }

    let mut naive_aos = vec![
        NaiveActionAos64 {
            curve_kind: [0; 6],
            sensor_idx: [0; 6],
            params: [0.0; 6],
            last_score: 0.0,
            weight: 1.0,
            pad: [0; 5],
        };
        W1_ACTIONS
    ];
    for a in 0..W1_ACTIONS {
        let dst = &mut naive_aos[a];
        for c in 0..W1_CONSID {
            let c_idx = action_defs[a].curve_idx[c] as usize;
            dst.curve_kind[c] = (c_idx & 3) as u8;
            dst.sensor_idx[c] = action_defs[a].sensor_idx[c];
            dst.params[c] = (curve_params[c_idx] as f32) / 32768.0;
        }
    }

    // Generate initial 32-sensor matrix + REAL sensor mutations across all 16 ticks (affecting sensors 0..31!).
    let mut sensors_q15_init = [[0u16; W1_SENSORS]; W1_ACTORS];
    let mut sensors_f32_init = [[0.0f32; W1_SENSORS]; W1_ACTORS];
    for a in 0..W1_ACTORS {
        for s in 0..W1_SENSORS {
            let v = (rng.next_u32() & 0x7FFF) as u16;
            sensors_q15_init[a][s] = v;
            sensors_f32_init[a][s] = (v as f32) / 32768.0;
        }
    }
    // Per tick, ~12% of actors mutate one real sensor in 0..31 (and its exact cue bit is set).
    let mut tick_muts: Vec<Vec<(usize, usize, u16)>> = Vec::with_capacity(W1_TICKS);
    for _t in 0..W1_TICKS {
        let mut muts = Vec::new();
        for a in 0..W1_ACTORS {
            if (rng.next_u32() & 7) == 0 {
                let s = (rng.next_u32() & 31) as usize;
                let nv = (rng.next_u32() & 0x7FFF) as u16;
                muts.push((a, s, nv));
            }
        }
        tick_muts.push(muts);
    }
    let inv_comp_floor = build_inv_comp_floor_c6();

    // CG6 setup: 128-input MonarchL1 on both sides (<= 3,200 B trunk, 256 B stack).
    // The recorded inputs come after 14,336 draws of a network that is no longer compared.
    for _ in 0..128 * 64 + 64 * 64 + 64 * 32 {
        rng.next_u32();
    }
    let mut trunk = Cg6TrunkV2 {
        w1_blocks: [[[0i8; 16]; 8]; 8],
        w2_vals: [[0i8; 16]; 64],
        w2_idx: [0u8; 16],
        w3_head: [[0i8; 32]; 32],
    };
    for blk in 0..8 {
        for o in 0..8 {
            for k in 0..16 {
                trunk.w1_blocks[blk][o][k] = ((rng.next_u32() & 31) as i32 - 16) as i8;
            }
        }
    }
    for t in 0..16 {
        trunk.w2_idx[t] = ((t * 4 + 1) & 63) as u8;
    }
    for o in 0..64 {
        for t in 0..16 {
            trunk.w2_vals[o][t] = ((rng.next_u32() & 31) as i32 - 16) as i8;
        }
    }
    for o in 0..32 {
        for k in 0..32 {
            trunk.w3_head[o][k] = ((rng.next_u32() & 31) as i32 - 16) as i8;
        }
    }
    // 64-actor packet with 128 inputs each (12 unique quantized archetype obs + unclamped -128/+127 edges).
    let mut obs_unique = [[0i8; 128]; 12];
    for u in 0..12 {
        for k in 0..128 {
            obs_unique[u][k] = ((rng.next_u32() % 63) as i32 - 31) as i8;
        }
    }
    obs_unique[0][0] = -128;
    obs_unique[0][127] = 127;
    let mut obs_packet = [[0i8; 128]; 64];
    for a in 0..64 {
        obs_packet[a] = obs_unique[a % 12];
    }

    // SF4 setup: 1,024 candidates with verified direct actor_id_table + monotonic actor_rank_table.
    let mut actor_ids = [0u64; 256];
    let mut actor_id_table = [u64::MAX; 256];
    let mut actor_rank_table = [0u16; 256];
    for i in 0..256 {
        let id = 10_000 + (i as u64) * 17;
        actor_ids[i] = id;
        let h = (id & 255) as usize;
        actor_id_table[h] = id;
        actor_rank_table[h] = i as u16;
    }
    let min_live_ticket = 500_000u64;
    let mut sf4_cands = Vec::with_capacity(1024);
    for slot in 0..1024u16 {
        let prio = (rng.next_u32() & 7) as u8;
        let fifo_ticket = min_live_ticket + (rng.next_u32() & 511) as u64;
        let actor_id = actor_ids[(rng.next_u32() & 255) as usize];
        let prod = (rng.next_u32() & 15) as u8;
        let seq = (rng.next_u32() & 255) as u8;
        sf4_cands.push(Sf4Candidate {
            prio,
            fifo_ticket,
            actor_id,
            prod,
            seq,
            slot,
        });
    }
    for k in 0..4u8 {
        sf4_cands[k as usize].prio = 2;
        sf4_cands[k as usize].fifo_ticket = min_live_ticket + 42;
        sf4_cands[k as usize].actor_id = actor_ids[7];
        sf4_cands[k as usize].prod = 3 - k;
        sf4_cands[k as usize].seq = 10 + k;
    }

    let goap_ops = build_w1_goap_ops();
    let goap_goals = [
        (State128([0, 0]), State128([(1 << 7), 0]), State128([0, 0])),         // fed (depth 4)
        (State128([0, 0]), State128([(1 << 6), 0]), State128([0, 0])),         // warm (depth 3)
        (State128([1 << 2, 0]), State128([(1 << 8), 0]), State128([0, 0])),    // at_market -> sheltered (depth 4)
        (State128([(1 << 2) | (1 << 10), 0]), State128([0, 0]), State128([1 << 10, 0])), // clear_rubble via eff_del!
    ];

    // --- Verify Exact Invariants First ---
    // 1. Multi-tick partial-dirty IAUS exact parity vs unpruned Q1.15 oracle (incl. pruned recovery!).
    let mut actors_init = [ActorPolicyHot64 {
        dirty_channels_pending: 0xFFFF_FFFF,
        ws1_venue_dirty_bit: 0,
        action_scores: [0; 16],
        winning_action: 0,
        cadence_phase: 0,
        pruned_mask: 0,
        reflex_epoch: 0,
        ambient_wake_epoch: 0,
        need_due_mask: 0,
        actor_rank: 0,
        pruned_ceiling: 0,
        _pad: [0; 4],
    }; W1_ACTORS];
    let mut iaus_ok = true;
    for a in 0..W1_ACTORS {
        actors_init[a].cadence_phase = (a & 1) as u8;
        let (act_v2, sc_v2, _) = iaus_eval_actor_v2(
            &mut actors_init[a],
            &sensors_q15_init[a],
            &action_defs,
            &luts,
            &cue_to_actions,
            &inv_comp_floor,
            true,
        );
        let (act_ref, sc_ref) = iaus_eval_actor_oracle(&sensors_q15_init[a], &action_defs, &luts);
        if act_v2 != act_ref || sc_v2 != sc_ref {
            iaus_ok = false;
        }
    }
    // Replay all 16 partial-dirty ticks and verify 0 divergences on EVERY woken actor!
    let mut actors_chk = actors_init;
    let mut sens_chk = sensors_q15_init;
    for t in 0..W1_TICKS {
        for &(a, s, nv) in &tick_muts[t] {
            sens_chk[a][s] = nv;
            actors_chk[a].dirty_channels_pending |= 1u32 << s;
        }
        let parity = (t & 1) as u8;
        for a in 0..W1_ACTORS {
            if actors_chk[a].cadence_phase == parity && actors_chk[a].dirty_channels_pending != 0 {
                let (act_v2, sc_v2, _) = iaus_eval_actor_v2(
                    &mut actors_chk[a],
                    &sens_chk[a],
                    &action_defs,
                    &luts,
                    &cue_to_actions,
                    &inv_comp_floor,
                    false,
                );
                let (act_ref, sc_ref) = iaus_eval_actor_oracle(&sens_chk[a], &action_defs, &luts);
                if act_v2 != act_ref || sc_v2 != sc_ref {
                    iaus_ok = false;
                }
            }
        }
    }

    // 2. CG6 128-input 0-ULP parity vs i64 oracle (including obs[0]=-128 & obs[127]=127 clamp).
    let mut cg6_out_v2 = [[0i16; 32]; 64];
    cg6_eval_packet_v2(&trunk, &obs_packet, &mut cg6_out_v2);
    let mut cg6_ok = size_of::<Cg6StackScratch256>() == 256;
    for a in 0..64 {
        if cg6_out_v2[a] != cg6_eval_single_i64_oracle(&trunk, &obs_packet[a]) {
            cg6_ok = false;
        }
    }

    // 3. SF4 100% exact sort parity vs naive full-tuple sort.
    let mut sf4_naive_out = Vec::with_capacity(1024);
    sf4_sort_naive(&sf4_cands, &mut sf4_naive_out);
    let mut sf4_buf_a = [(0u32, 0u16); 1024];
    let mut sf4_buf_b = [(0u32, 0u16); 1024];
    let mut sf4_v2_out = [0u16; 1024];
    sf4_sort_v2(
        &sf4_cands,
        &actor_id_table,
        &actor_rank_table,
        min_live_ticket,
        &mut sf4_buf_a,
        &mut sf4_buf_b,
        &mut sf4_v2_out,
    );
    let mut sf4_ok = sf4_naive_out.as_slice() == &sf4_v2_out[..1024];

    // 4. GOAP optimal cost parity (including eff_del negative goal!).
    let mut goap_ok = true;
    let mut goap_naive_bytes = 0usize;
    for &(st, gp, gn) in &goap_goals {
        let (c_ref, _, bytes) = goap_plan_naive_hashmap(st, gp, gn, &goap_ops);
        goap_naive_bytes = goap_naive_bytes.max(bytes);
        match goap_plan_v2(st, gp, gn, &goap_ops).0 {
            GoapOutcome::Plan(p) if Some(p.cost) == c_ref => {}
            _ => goap_ok = false,
        }
    }

    // The checks after the timed runs must not read what the checks above left behind.
    cg6_out_v2 = [[0; 32]; 64];
    sf4_v2_out = [0; 1024];

    // --- Timed Benchmarks (ZERO heap allocs inside v2 loop, clean state reset per iter!) ---
    let mut base_work = 0u64;
    let mut sf4_tmp_naive = Vec::with_capacity(1024);
    let mut sens_f32_run = sensors_f32_init;
    let (baseline_us, _) = measure_us(2, 4, || {
        sens_f32_run = sensors_f32_init;
        let mut acc = 0x101u64;
        let mut w = 0u64;
        let mut dirty = [false; W1_ACTORS];
        for t in 0..W1_TICKS {
            for &(a, s, nv) in &tick_muts[t] {
                sens_f32_run[a][s] = (nv as f32) / 32768.0;
                dirty[a] = true;
            }
            for actor in 0..W1_ACTORS {
                if !dirty[actor] || (actor & 1) != (t & 1) { continue; }
                dirty[actor] = false;
                let mut best_a = 0u32;
                let mut best_s = -1.0f32;
                for a in 0..W1_ACTIONS {
                    let row = &naive_aos[a];
                    let mut prod = 1.0f32;
                    for c in 0..W1_CONSID {
                        let xv = sens_f32_run[actor][row.sensor_idx[c] as usize];
                        let cv = eval_naive_curve_f32(row.curve_kind[c], xv, row.params[c]);
                        prod = prod * cv;
                        w += 1;
                    }
                    let inv = 1.0 - prod;
                    let mod_f = 5.0 / 6.0;
                    let comp = prod + (inv * mod_f) * prod;
                    if comp > best_s {
                        best_s = comp;
                        best_a = a as u32;
                    }
                }
                acc = mix_u64(acc, best_a as u64);
            }
        }
        // 1B: the same quantized CG6 network, one actor at a time (3,072 MACs each).
        for obs in &obs_packet {
            let out = cg6_eval_single_i64_oracle(&trunk, obs);
            acc = mix_u64(acc, out[0] as u16 as u64);
            w += 3_072;
        }
        // 1C: One comparison sort of the full SF4 tuple, with every comparison counted.
        let mut idx: Vec<u16> = (0..1024u16).collect();
        idx.sort_unstable_by(|&x, &y| { w += 1; let (a, b) = (&sf4_cands[x as usize], &sf4_cands[y as usize]); (a.prio, a.fifo_ticket, a.actor_id, a.prod, a.seq, a.slot).cmp(&(b.prio, b.fifo_ticket, b.actor_id, b.prod, b.seq, b.slot)) });
        sf4_tmp_naive.clear(); sf4_tmp_naive.extend(idx.iter().map(|&i| sf4_cands[i as usize].slot));
        acc = mix_u64(acc, sf4_tmp_naive[0] as u64);
        // 1D: Naive HashMap GOAP (4 queries).
        for &(st, gp, gn) in &goap_goals {
            let (c, gw, _) = goap_plan_naive_hashmap(st, gp, gn, &goap_ops);
            w += gw;
            acc = mix_u64(acc, c.unwrap_or(0) as u64);
        }
        base_work = w;
        black_box_u64(acc)
    });

    let mut actors_v2 = actors_init;
    let mut sens_q15_run = sensors_q15_init;
    let mut v2_work = 0u64;
    let (v2_us, v2_digest) = measure_us(2, 4, || {
        actors_v2 = actors_init;
        sens_q15_run = sensors_q15_init;
        let mut acc = 0xD210_0001u64;
        let mut w = 0u64;
        for t in 0..W1_TICKS {
            for &(a, s, nv) in &tick_muts[t] {
                sens_q15_run[a][s] = nv;
                actors_v2[a].dirty_channels_pending |= 1u32 << s;
            }
            let parity = (t & 1) as u8;
            for a in 0..W1_ACTORS {
                if actors_v2[a].cadence_phase == parity && actors_v2[a].dirty_channels_pending != 0 {
                    let (act, sc, cw) = iaus_eval_actor_v2(
                        &mut actors_v2[a],
                        &sens_q15_run[a],
                        &action_defs,
                        &luts,
                        &cue_to_actions,
                        &inv_comp_floor,
                        false,
                    );
                    w += cw;
                    acc = mix_u64(acc, ((act as u64) << 16) | (sc as u64));
                }
            }
        }
        // 1B: Safe-Rust 128-input CG6 MonarchL1 packet.
        w += cg6_eval_packet_v2(&trunk, &obs_packet, &mut cg6_out_v2);
        acc = mix_u64(acc, cg6_out_v2[0][0] as u16 as u64);
        // 1C: Zero-Pre-Sort SF4 radix sort.
        let (_, sw) = sf4_sort_v2(
            &sf4_cands,
            &actor_id_table,
            &actor_rank_table,
            min_live_ticket,
            &mut sf4_buf_a,
            &mut sf4_buf_b,
            &mut sf4_v2_out,
        );
        w += sw;
        acc = mix_u64(acc, sf4_v2_out[0] as u64);
        // 1D: Bounded [u64; 2] bit-vector GOAP.
        for &(st, gp, gn) in &goap_goals {
            let (out, gw) = goap_plan_v2(st, gp, gn, &goap_ops);
            w += gw;
            if let GoapOutcome::Plan(p) = out {
                acc = mix_u64(acc, p.cost as u64);
                let ids = p.op_ids.iter().fold(p.len as u64, |a, &id| (a << 12) | id as u64);
                acc = mix_u64(acc, ids);
            }
        }
        v2_work = w;
        black_box_u64(acc)
    });

    // All 64 x 32 network outputs and all 1,024 sorted slots of the last timed call.
    cg6_ok &= (0..64).all(|a| cg6_out_v2[a] == cg6_eval_single_i64_oracle(&trunk, &obs_packet[a]));
    sf4_ok &= sf4_tmp_naive[..] == sf4_v2_out[..];
    let mut out_digest = mix_all(v2_digest, cg6_out_v2.iter().flatten().map(|&v| v as u16 as u64));
    out_digest = mix_all(out_digest, sf4_v2_out.iter().map(|&s| s as u64));

    let baseline_bytes = (size_of_val(&naive_aos[..])
        + size_of_val(&sens_f32_run)
        + size_of::<[bool; W1_ACTORS]>() // consumed cue flags
        + size_of_val(&trunk)
        + size_of::<[i64; 128 + 64 + 64]>() // scalar observation and hidden layers
        + size_of::<[i16; 32]>() // one result
        + 2 * size_of_val(&sf4_tmp_naive[..]) // SF4 index and slot lists
        + goap_naive_bytes) as u64;
    let v2_bytes = (size_of_val(&actors_v2)
        + size_of_val(&sens_q15_run)
        + size_of_val(&action_defs)
        + size_of_val(&luts)
        + size_of_val(&cue_to_actions)
        + size_of_val(&inv_comp_floor)
        + size_of_val(&trunk)
        + size_of::<Cg6StackScratch256>()
        + size_of_val(&cg6_out_v2)
        + size_of_val(&actor_id_table)
        + size_of_val(&actor_rank_table)
        + size_of_val(&sf4_buf_a)
        + size_of_val(&sf4_buf_b)
        + size_of_val(&sf4_v2_out)
        + 3 * size_of::<[usize; 8]>() + size_of::<[bool; 8]>() + size_of::<[u32; 8]>() // priority scratch
        + size_of::<[u16; 256]>() // radix histogram
        + GOAP_SCRATCH_BYTES) as u64;

    let invariant_ok = iaus_ok && cg6_ok && sf4_ok && goap_ok;
    KernelReport {
        id: "W1",
        name: "cog_iaus_policy_goap_v2",
        subsystem: "D21",
        baseline_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(baseline_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: mix_u64(
            out_digest,
            fnv1a64(&[iaus_ok as u8, cg6_ok as u8, sf4_ok as u8, goap_ok as u8]),
        ),
        invariant_ok,
        notes: format!(
            "IAUS-multitick={} CG6(128in,256B,clamp)={} SF4-radix={} GOAP-128={}",
            iaus_ok, cg6_ok, sf4_ok, goap_ok
        ),
    }
}

// ============================================================================
// W2: D23 Social — Factored CiF + 384B Log-Shift Barrett + Page-CSR + 28-bit signature
// ============================================================================

/// Exact Log-Shift Half-Life Q16 decay factor covering 1s..100yr (ZERO overflow, ZERO sign flip).
#[inline(always)]
pub fn sfdb_decay_factor_q16(dt: u64, rate_q24: u32) -> u32 {
    // Wide elapsed steps can need 72 bits. Clamp before any narrowing.
    let steps = (u128::from(dt) * u128::from(rate_q24)) >> 24;
    let halvings = (steps >> 5).min(17) as u32;
    if halvings >= 17 {
        return 0;
    }
    let f = SFDB_DECAY_LUT_V2.f_sub[(steps & 31) as usize];
    if halvings == 0 {
        f
    } else {
        let half = 1u32 << (halvings - 1);
        let rem = f & ((1u32 << halvings) - 1);
        let q = f >> halvings;
        if rem > half || (rem == half && (q & 1) == 1) {
            q + 1
        } else {
            q
        }
    }
}

/// Exact symmetric-magnitude round-to-nearest-even i16 decay (0 sign flips, handles f=49,152 & 65,536).
#[inline(always)]
pub fn sfdb_decay_i16_exact(x: i16, f_q16: u32) -> i16 {
    if f_q16 >= 65_536 {
        return x;
    }
    if f_q16 == 0 || x == 0 {
        return 0;
    }
    let neg = x < 0;
    let abs_x = x.unsigned_abs() as u64;
    let prod = abs_x * (f_q16 as u64);
    let q = prod >> 16;
    let rem = prod & 0xFFFF;
    let mag = if rem > 32_768 || (rem == 32_768 && (q & 1) == 1) {
        q + 1
    } else {
        q
    };
    if neg {
        -(mag as i32) as i16
    } else {
        (mag as i32).min(i16::MAX as i32) as i16
    }
}

/// Exact 48-bit Barrett floor division `v / f_sub[sub]` (0 off-by-1 across ALL u32 v, fixing AVX2 u32 bug).
#[inline(always)]
pub fn sfdb_barrett48_div_sub(v: u64, sub: usize) -> u64 {
    ((u128::from(v) * u128::from(SFDB_DECAY_LUT_V2.m_sub_48[sub & 31])) >> 48) as u64
}

/// Exact threshold cut: smallest `|x| >= 0` such that `|decay(x, dt, rate)| >= thresh`. One integer
/// division per query; the scan that follows has none.
pub fn sfdb_barrett_threshold_cut(thresh: u16, dt: u64, rate_q24: u32) -> i32 {
    if thresh == 0 {
        return 0;
    }
    let f_eff = sfdb_decay_factor_q16(dt, rate_q24);
    if f_eff == 0 {
        return i32::MAX;
    }
    let min_prod = ((thresh as u64) << 16) - 32_768 + ((thresh as u64) & 1);
    let cut = min_prod.div_ceil(f_eff as u64);
    if cut <= 32_768 { cut as i32 } else { i32::MAX }
}

// --- W2A: Unary/Dyadic Factored CiF + 64-Slot Bystander Context-Dedup Cache ---

#[derive(Clone, Copy)]
struct CifRule {
    req_mask: u64,
    forbid_mask: u64,
    weights: [i8; 8],
}

/// The 64 context bits of a pair: initiator 0..24, target 24..48, dyad 48..64.
#[inline(always)]
fn cif_full_ctx(init_ctx: u32, targ_ctx: u32, dyad_ctx: u16) -> u64 {
    (init_ctx as u64 & 0xFF_FFFF) | ((targ_ctx as u64 & 0xFF_FFFF) << 24) | ((dyad_ctx as u64) << 48)
}

#[inline(always)]
fn cif_fires(r: &CifRule, full: u64) -> bool {
    (full & r.req_mask) == r.req_mask && (full & r.forbid_mask) == 0
}

/// Evaluate all 64 CiF rules directly (scalar oracle).
fn cif_eval_pair_oracle(rules: &[CifRule; 64], init_ctx: u32, targ_ctx: u32, dyad_ctx: u16) -> [i16; 8] {
    cif_sum_rules(rules, u64::MAX, cif_full_ctx(init_ctx, targ_ctx, dyad_ctx))
}

/// Sum of the weights of the rules in `mask` that fire under `full`.
#[inline(always)]
fn cif_sum_rules(rules: &[CifRule; 64], mut mask: u64, full: u64) -> [i16; 8] {
    let mut acc = [0i16; 8];
    while mask != 0 {
        let r = &rules[mask.trailing_zeros() as usize];
        mask &= mask - 1;
        if cif_fires(r, full) {
            for c in 0..8 {
                acc[c] += r.weights[c] as i16;
            }
        }
    }
    acc
}

/// First rule index that a `DyadDelta16` mask bit can name.
const CIF_DYAD_BASE: usize = 36;

/// The sum of |weight| over the dyadic rules of `column` does not fit the `i8` accumulator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DyadWeightsTooWide {
    column: usize,
    sum: u32,
}

/// A rule table with its load-time split. A rule whose masks read one context group is summed once
/// per initiator, per target, or in the pair's `DyadDelta16`. A rule that reads two groups (a
/// jealous initiator with a committed target) belongs to no partial sum: it is evaluated for every
/// pair. So is a dyadic rule below index 36, which has no mask bit.
struct CifPack {
    rules: [CifRule; 64],
    init_rules: u64,
    targ_rules: u64,
    dyad_rules: u64,
    mixed_rules: u64,
    dyad_dep_by_bit: [u32; 16],
    matches: [[u64; 4]; 12],
}

impl CifPack {
    fn load(rules: [CifRule; 64]) -> Result<Self, DyadWeightsTooWide> {
        let mut p = Self {
            rules,
            init_rules: 0,
            targ_rules: 0,
            dyad_rules: 0,
            mixed_rules: 0,
            dyad_dep_by_bit: [0; 16],
            matches: [[0; 4]; 12],
        };
        for (i, r) in rules.iter().enumerate() {
            let reads = r.req_mask | r.forbid_mask;
            let group = if reads >> 24 == 0 {
                &mut p.init_rules
            } else if reads & !0xFFFF_FF00_0000 == 0 {
                &mut p.targ_rules
            } else if reads << 16 == 0 && i >= CIF_DYAD_BASE {
                for (b, dep) in p.dyad_dep_by_bit.iter_mut().enumerate() {
                    *dep |= (((reads >> (48 + b)) & 1) as u32) << (i - CIF_DYAD_BASE);
                }
                &mut p.dyad_rules
            } else {
                &mut p.mixed_rules
            };
            *group |= 1 << i;
        }
        // Compile all three single-group predicates into 384 B. Rule
        // ordinals keep the groups disjoint. Mixed rules still run in full.
        for (n, table) in p.matches.iter_mut().enumerate() {
            let repeated = |v: u64| (v | (v << 24) | (v << 48)) << (2 * n);
            let mask = repeated(3);
            for (k, entry) in table.iter_mut().enumerate() {
                let local = repeated(k as u64);
                for (i, r) in rules.iter().enumerate() {
                    if r.req_mask & mask & !local == 0 && r.forbid_mask & local == 0 {
                        *entry |= 1 << i;
                    }
                }
            }
        }
        // Any subset of the dyadic weights then fits in i8, so plain addition is exact in any order.
        for column in 0..8 {
            let abs = |(i, r): (usize, &CifRule)| (p.dyad_rules >> i & 1) as u32 * r.weights[column].unsigned_abs() as u32;
            let sum: u32 = rules.iter().enumerate().map(abs).sum();
            if sum > 127 {
                return Err(DyadWeightsTooWide { column, sum });
            }
        }
        Ok(p)
    }

    /// All active rules of a single group at once. Each table entry tests
    /// the same two local context bits for every rule of that group.
    #[inline(always)]
    fn active<const N: usize>(&self, context: u32, group: u64) -> u64 {
        let mut active = group;
        for i in 0..N {
            active &= self.matches[i][((context >> (i * 2)) & 3) as usize];
        }
        active
    }

    #[inline(always)]
    fn unary(&self, context: u32, group: u64) -> ([i16; 8], u64) {
        let mut active = self.active::<12>(context, group);
        let work = 12 + active.count_ones() as u64;
        let mut acc = [0i16; 8];
        while active != 0 {
            let r = &self.rules[active.trailing_zeros() as usize];
            active &= active - 1;
            // Every subset of 64 i8 weights sums into [-8192, 8128].
            for c in 0..8 {
                acc[c] = (acc[c] as i32 + r.weights[c] as i32) as i16;
            }
        }
        (acc, work)
    }

    /// Full evaluation of the dyadic rules: (active mask, accumulator).
    #[inline(always)]
    fn eval_dyad(&self, dyad_ctx: u16) -> (u32, [i8; 8]) {
        let mut acc = [0i8; 8];
        let mut m = self.active::<8>(dyad_ctx as u32, self.dyad_rules);
        let active = (m >> CIF_DYAD_BASE) as u32;
        while m != 0 {
            let i = m.trailing_zeros() as usize;
            m &= m - 1;
            for c in 0..8 {
                // The per-column magnitude check in load proves this fits.
                acc[c] = (acc[c] as i16 + self.rules[i].weights[c] as i16) as i8;
            }
        }
        (active, acc)
    }

    /// Moves a pinned pair to `new_ctx` by re-testing the rules that read a changed bit.
    /// Returns the number of rules tested.
    #[inline(always)]
    fn update_dyad(&self, d: &mut DyadDelta16, new_ctx: u16) -> u64 {
        let mut delta = d.target_and_ctx as u16 ^ new_ctx;
        let mut m = 0u32;
        while delta != 0 {
            m |= self.dyad_dep_by_bit[delta.trailing_zeros() as usize];
            delta &= delta - 1;
        }
        let tested = m.count_ones() as u64;
        let full = (new_ctx as u64) << 48;
        while m != 0 {
            let bit = m & m.wrapping_neg();
            let r = &self.rules[CIF_DYAD_BASE + m.trailing_zeros() as usize];
            m ^= bit;
            let was = d.active_dyad_mask & bit != 0;
            let now = cif_fires(r, full);
            if was != now {
                d.active_dyad_mask ^= bit;
                for c in 0..8 {
                    if now {
                        d.dyad_acc[c] += r.weights[c];
                    } else {
                        d.dyad_acc[c] -= r.weights[c];
                    }
                }
            }
        }
        d.target_and_ctx = (d.target_and_ctx & 0xFFFF_0000) | new_ctx as u32;
        tested
    }
}

#[derive(Clone, Copy)]
struct BystanderDedupSlot {
    ctx: u16,
    valid: u8,
    _pad: u8,
    acc: [i8; 8],
}

/// Simulate legacy 64-row LRU windowed pool over 256 rotating actors (proving 0.0% steady hit rate!).
pub fn legacy_windowed_pool_hit_rate_pct(num_actors: usize, pool_rows: usize, ticks: usize) -> f64 {
    let mut lru_owner = vec![usize::MAX; pool_rows];
    let mut lru_age = vec![0u64; pool_rows];
    let mut clock = 1u64;
    let mut steady_hits = 0u64;
    let mut steady_total = 0u64;
    let per_tick = (num_actors + 14) / 15;
    for t in 0..ticks {
        for k in 0..per_tick {
            let actor = (t * per_tick + k) % num_actors;
            let hit = lru_owner.iter().position(|&o| o == actor);
            if t >= 15 {
                steady_total += 1;
                if hit.is_some() {
                    steady_hits += 1;
                }
            }
            if let Some(slot) = hit {
                lru_age[slot] = clock;
            } else {
                let mut victim = 0usize;
                for i in 1..pool_rows {
                    if lru_age[i] < lru_age[victim] {
                        victim = i;
                    }
                }
                lru_owner[victim] = actor;
                lru_age[victim] = clock;
            }
            clock += 1;
        }
    }
    if steady_total == 0 {
        0.0
    } else {
        (steady_hits as f64) * 100.0 / (steady_total as f64)
    }
}

// --- W2C: 256-citizen pages of variable-length tie codes, delta buckets, 256 B spill pages ---

const CSR_PAGES: usize = 64;
const CSR_PAGE_CITS: usize = 256;
const CSR_PAGE_CAP: usize = 1440;
const CSR_BUCKET_CAP: usize = 32;
const CSR_SPILL_SLOTS: usize = 64; // 64 x 256 B spill pages = 16 KiB shared spill slab
const CSR_SPILL_RECS: usize = 64;
const CSR_ROW_MAX: usize = 255; // a row length is one byte
const CSR_TARGET_BITS: u32 = 17;
const CSR_DISTRICTS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ColdTieEdge {
    src: u32,
    dst: u32,
    code: u8, // 0..64
}

/// Every spill page the edit needs is in use. Nothing was changed: the caller runs the journal and
/// weak-tie eviction path of D23, then repeats the edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpillFull;

/// A page image, delta bucket or spill pool that this store cannot have written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BadTiePage;

/// Row index of 32 citizens (34 B): start of the first row, then one length per row.
#[repr(C)]
#[derive(Clone, Copy)]
struct SubBlock34 {
    base: u16,
    len: [u8; 32],
}

const _: () = assert!(size_of::<[SubBlock34; 8]>() == 272);

/// Exact tie record inside one page (delta buckets and spill pages): `local:8 | dst:17 | code:6`.
/// Ascending order of the values is (local, dst) order.
#[inline(always)]
fn tie_rec(local: usize, dst: u32, code: u8) -> u32 {
    (local as u32) << 23 | dst << 6 | code as u32
}
#[inline(always)]
fn rec_local(r: u32) -> usize {
    ((r >> 23) & 0xFF) as usize
}
#[inline(always)]
fn rec_dst(r: u32) -> u32 {
    (r >> 6) & ((1 << CSR_TARGET_BITS) - 1)
}
#[inline(always)]
fn rec_code(r: u32) -> u8 {
    (r & 63) as u8
}

/// The two bases a row's Mode 0 ties count from: its home and work district (a missing workplace
/// repeats the home). They are frozen with the page; a move re-encodes the row under the new pair.
type RowAnchors = [u32; 2];

/// Shortest inline code of a tie as (bytes, length). The first byte alone gives the mode:
///   `0ccccc a o` `oooooooo`              Mode 0, 2 B: code < 32, anchor `a`, 9-bit offset
///   `10 cc oooo`                         Mode 2, 1 B: code < 4, `oooo` = offset from `src` + 8,
///                                        offset -7..=7 without 0 (`oooo` 0 and 8 are invalid)
///   `11 ccccc t` `tttttttt` `tttttttt`   Mode 1, 3 B: code < 32, 17-bit target
/// `None` for codes 32..=63, which only the exact record holds.
#[inline(always)]
fn encode_tie(src: u32, dst: u32, code: u8, anchors: RowAnchors) -> Option<([u8; 3], usize)> {
    let c = code as u32;
    let off4 = dst.wrapping_sub(src).wrapping_add(8);
    if off4 < 16 && off4 & 7 != 0 && c < 4 {
        return Some(([(0x80 | c << 4 | off4) as u8, 0, 0], 1));
    }
    if c >= 32 {
        return None;
    }
    for (a, &base) in anchors.iter().enumerate() {
        let off = dst.wrapping_sub(base);
        if off < 512 {
            let v = c << 10 | (a as u32) << 9 | off;
            return Some(([(v >> 8) as u8, v as u8, 0], 2));
        }
    }
    let v = 0b11 << 22 | c << CSR_TARGET_BITS | dst;
    Some(([(v >> 16) as u8, (v >> 8) as u8, v as u8], 3))
}

/// Decodes the tie at the front of `b`: (target, code, length). The row must come from `encode_tie`
/// or have passed `PageCsrV2::check_load`.
#[inline(always)]
fn decode_tie(src: u32, b: &[u8], anchors: RowAnchors) -> (u32, u8, usize) {
    let b0 = b[0] as u32;
    match b0 >> 6 {
        0b10 => ((src + (b0 & 15)).wrapping_sub(8), ((b0 >> 4) & 3) as u8, 1),
        0b11 => {
            let v = b0 << 16 | (b[1] as u32) << 8 | b[2] as u32;
            (v & ((1 << CSR_TARGET_BITS) - 1), ((v >> CSR_TARGET_BITS) & 31) as u8, 3)
        }
        _ => {
            let v = b0 << 8 | b[1] as u32;
            (anchors[(v >> 9 & 1) as usize] + (v & 511), (v >> 10) as u8, 2)
        }
    }
}

/// Stack memory of one compaction: page image, its index, the sorted deltas and their old sizes.
const CSR_SCRATCH_BYTES: usize = CSR_PAGE_CAP + 272 + 4 * CSR_BUCKET_CAP + CSR_BUCKET_CAP;
const _: () = assert!(CSR_SCRATCH_BYTES == 1_872 && CSR_SCRATCH_BYTES <= 2_048);

/// Marks a sorted delta that found no inline room.
const REC_SPILLS: u32 = 1 << 31;

#[derive(Clone)]
struct PageCsrV2 {
    payloads: Vec<[u8; CSR_PAGE_CAP]>,
    index: Vec<[SubBlock34; 8]>,
    deltas: Vec<[u32; CSR_BUCKET_CAP]>,
    delta_lens: Vec<u8>,
    /// Exact records of a page in chained 256 B pages. Every page of a chain but its head is full.
    spill_pages: Vec<[u32; CSR_SPILL_RECS]>,
    spill_next: Vec<u16>, // u16::MAX = end; also links the free pages
    page_spill_head: Vec<u16>,
    page_spill_count: Vec<u16>,
    spill_free_head: u16,
    spill_free: usize,
    district_base: [u32; CSR_DISTRICTS],
    home_work: Vec<[u8; 2]>,
}

impl PageCsrV2 {
    fn bytes(&self) -> usize {
        size_of_val(&self.payloads[..])
            + size_of_val(&self.index[..])
            + size_of_val(&self.deltas[..])
            + size_of_val(&self.delta_lens[..])
            + size_of_val(&self.spill_pages[..])
            + size_of_val(&self.spill_next[..])
            + size_of_val(&self.page_spill_head[..])
            + size_of_val(&self.page_spill_count[..])
            + size_of_val(&self.district_base)
            + size_of_val(&self.home_work[..])
    }

    /// `home_work[c]` holds the home and work district of citizen `c`, 256 citizens per page.
    fn new(spill_slots: usize, district_base: [u32; CSR_DISTRICTS], home_work: Vec<[u8; 2]>) -> Self {
        assert!(home_work.len() % CSR_PAGE_CITS == 0 && home_work.len() <= 1 << CSR_TARGET_BITS);
        assert!((1..u16::MAX as usize).contains(&spill_slots));
        let pages = home_work.len() / CSR_PAGE_CITS;
        let mut csr = Self {
            payloads: vec![[0u8; CSR_PAGE_CAP]; pages],
            index: vec![[SubBlock34 { base: 0, len: [0; 32] }; 8]; pages],
            deltas: vec![[0; CSR_BUCKET_CAP]; pages],
            delta_lens: vec![0u8; pages],
            spill_pages: vec![[0; CSR_SPILL_RECS]; spill_slots],
            spill_next: vec![u16::MAX; spill_slots],
            page_spill_head: vec![u16::MAX; pages],
            page_spill_count: vec![0; pages],
            spill_free_head: u16::MAX,
            spill_free: 0,
            district_base,
            home_work,
        };
        csr.free_all_spill_pages();
        csr
    }

    fn free_all_spill_pages(&mut self) {
        let n = self.spill_pages.len();
        for (i, next) in self.spill_next.iter_mut().enumerate() {
            *next = if i + 1 < n { (i + 1) as u16 } else { u16::MAX };
        }
        self.spill_free_head = 0;
        self.spill_free = n;
    }

    /// Empties the pages in `pages`, which must be the only ones with spilled ties.
    fn clear_pages_for_bench(&mut self, pages: std::ops::Range<usize>) {
        for p in pages {
            self.index[p] = [SubBlock34 { base: 0, len: [0; 32] }; 8];
            self.delta_lens[p] = 0;
            self.page_spill_head[p] = u16::MAX;
            self.page_spill_count[p] = 0;
        }
        self.free_all_spill_pages();
    }

    #[inline(always)]
    fn anchors(&self, src: u32) -> RowAnchors {
        self.home_work[src as usize].map(|d| self.district_base[d as usize])
    }

    /// Start and length of a row: one base plus at most 31 byte lengths.
    #[inline(always)]
    fn row(&self, page: usize, local: usize) -> (usize, usize) {
        let sb = &self.index[page][local >> 5];
        let before: usize = sb.len[..local & 31].iter().map(|&l| l as usize).sum();
        (sb.base as usize + before, sb.len[local & 31] as usize)
    }

    /// Inline bytes used in a page.
    fn page_len(&self, page: usize) -> usize {
        let (start, len) = self.row(page, CSR_PAGE_CITS - 1);
        start + len
    }

    /// Load check of the whole store, once and before anything decodes it: the inline rows of every page,
    /// the delta buckets, and the spill pool. Each spill page is in exactly one chain or in the free list, so
    /// no link is followed twice. Bytes past the used part of a page, a bucket or a chain are never read.
    fn check_load(&self) -> Result<(), BadTiePage> {
        let (pages, slots) = (self.payloads.len(), self.spill_pages.len());
        let citizens = self.home_work.len();
        let page_columns =
            [self.index.len(), self.deltas.len(), self.delta_lens.len(), self.page_spill_head.len(), self.page_spill_count.len()];
        if page_columns != [pages; 5]
            || citizens != pages * CSR_PAGE_CITS
            || citizens > 1 << CSR_TARGET_BITS
            || self.spill_next.len() != slots
            || !(1..u16::MAX as usize).contains(&slots)
            || self.district_base.iter().any(|&b| b as usize >= citizens)
        {
            return Err(BadTiePage);
        }
        let mut seen = vec![false; slots];
        // Follows `cur` over exactly `len` unseen spill pages up to the end mark.
        let mut chain = |mut cur: u16, len: usize| -> Result<Vec<usize>, BadTiePage> {
            let mut visited = Vec::new();
            while cur != u16::MAX {
                let si = cur as usize;
                if visited.len() == len || si >= slots || std::mem::replace(&mut seen[si], true) {
                    return Err(BadTiePage);
                }
                visited.push(si);
                cur = self.spill_next[si];
            }
            if visited.len() == len { Ok(visited) } else { Err(BadTiePage) }
        };
        let mut used = chain(self.spill_free_head, self.spill_free)?.len();
        // An exact record has bit 31 clear and names a citizen.
        let exact = |r: u32| r >> 31 == 0 && (rec_dst(r) as usize) < citizens;
        // A key without its code, once per tie.
        let unique = |keys: &mut Vec<u32>| {
            keys.sort_unstable();
            keys.windows(2).all(|w| w[0] != w[1])
        };
        for page in 0..pages {
            self.check_page(page)?;
            let count = self.page_spill_count[page] as usize;
            let spilled = chain(self.page_spill_head[page], count.div_ceil(CSR_SPILL_RECS))?;
            used += spilled.len();
            let bucket = self.deltas[page].get(..self.delta_lens[page] as usize).ok_or(BadTiePage)?;
            if !bucket.iter().all(|&r| exact(r)) || !unique(&mut bucket.iter().map(|r| r >> 6).collect()) {
                return Err(BadTiePage);
            }
            if spilled.is_empty() {
                continue;
            }
            // A tie is inline or spilled, never both and never twice.
            let mut keys = Vec::new();
            let mut n = Self::spill_head_len(count);
            for si in spilled {
                let recs = &self.spill_pages[si][..n];
                if !recs.iter().all(|&r| exact(r)) {
                    return Err(BadTiePage);
                }
                keys.extend(recs.iter().map(|r| r >> 6));
                n = CSR_SPILL_RECS;
            }
            for local in 0..CSR_PAGE_CITS {
                let src = (page * CSR_PAGE_CITS + local) as u32;
                let (mut p, len) = self.row(page, local);
                let end = p + len;
                while p < end {
                    let (dst, code, n) = decode_tie(src, &self.payloads[page][p..end], self.anchors(src));
                    keys.push(tie_rec(local, dst, code) >> 6);
                    p += n;
                }
            }
            if !unique(&mut keys) {
                return Err(BadTiePage);
            }
        }
        if used == slots { Ok(()) } else { Err(BadTiePage) }
    }

    /// The part of `check_load` for the inline rows of one page: the rows follow each other inside the
    /// page, no code is cut off, each code is the one that `encode_tie` writes, and the targets of a row
    /// are citizens in strictly ascending order.
    fn check_page(&self, page: usize) -> Result<(), BadTiePage> {
        let mut p = 0usize;
        for local in 0..CSR_PAGE_CITS {
            let (start, len) = self.row(page, local);
            let end = start + len;
            if start != p || end > CSR_PAGE_CAP {
                return Err(BadTiePage);
            }
            let src = (page * CSR_PAGE_CITS + local) as u32;
            let anchors = self.anchors(src);
            let mut min_dst = 0u32;
            while p < end {
                let b0 = self.payloads[page][p];
                let size = [2, 2, 1, 3][(b0 >> 6) as usize];
                if size > end - p || (size == 1 && b0 & 7 == 0) {
                    return Err(BadTiePage);
                }
                let (dst, code, n) = decode_tie(src, &self.payloads[page][p..end], anchors);
                if dst < min_dst || dst as usize >= self.home_work.len() {
                    return Err(BadTiePage);
                }
                let shortest = encode_tie(src, dst, code, anchors);
                if !shortest.is_some_and(|(bytes, len)| len == n && bytes[..n] == self.payloads[page][p..p + n]) {
                    return Err(BadTiePage);
                }
                min_dst = dst + 1;
                p += n;
            }
        }
        Ok(())
    }

    /// Adds or updates one tie. A full bucket compacts its page first. The work is one unit for each
    /// key compared and one for the record written, plus the compaction. Both ends must be citizens of
    /// the store, as `check_load` asks.
    #[inline(always)]
    fn insert_delta(&mut self, edge: ColdTieEdge) -> Result<u64, SpillFull> {
        let citizens = self.home_work.len();
        assert!((edge.src as usize) < citizens && (edge.dst as usize) < citizens && edge.code < 64);
        let page = (edge.src as usize) >> 8;
        let rec = tie_rec(edge.src as usize & 255, edge.dst, edge.code);
        let len = self.delta_lens[page] as usize;
        // Overwrite a pending delta of the same (src, dst).
        for i in 0..len {
            if self.deltas[page][i] >> 6 == rec >> 6 {
                self.deltas[page][i] = rec;
                return Ok((i + 2) as u64);
            }
        }
        let mut work = len as u64 + 1;
        let mut at = len;
        if len == CSR_BUCKET_CAP {
            work += self.compact_page(page)?;
            at = 0;
        }
        self.deltas[page][at] = rec;
        self.delta_lens[page] = (at + 1) as u8;
        Ok(work)
    }

    /// Records in the head page of a chain that holds `count` records.
    #[inline(always)]
    fn spill_head_len(count: usize) -> usize {
        if count == 0 { 0 } else { (count - 1) % CSR_SPILL_RECS + 1 }
    }

    /// Spill page and slot of the record of (local, dst), if the page has one.
    fn find_spill(&self, page: usize, key: u32) -> Option<(usize, usize)> {
        let mut cur = self.page_spill_head[page];
        let mut n = Self::spill_head_len(self.page_spill_count[page] as usize);
        while cur != u16::MAX {
            let si = cur as usize;
            if let Some(at) = self.spill_pages[si][..n].iter().position(|r| r >> 6 == key >> 6) {
                return Some((si, at));
            }
            (cur, n) = (self.spill_next[si], CSR_SPILL_RECS);
        }
        None
    }

    /// Appends one exact record. The only error is an exhausted pool, and then nothing changed.
    fn append_spill_edge(&mut self, page: usize, rec: u32) -> Result<(), SpillFull> {
        let used = Self::spill_head_len(self.page_spill_count[page] as usize) % CSR_SPILL_RECS;
        if used == 0 {
            let si = self.spill_free_head;
            if si == u16::MAX {
                return Err(SpillFull);
            }
            self.spill_free_head = self.spill_next[si as usize];
            self.spill_free -= 1;
            self.spill_next[si as usize] = self.page_spill_head[page];
            self.page_spill_head[page] = si;
        }
        self.spill_pages[self.page_spill_head[page] as usize][used] = rec;
        self.page_spill_count[page] += 1;
        Ok(())
    }

    /// Removes one record: the last record of the head page fills the hole. An emptied head page
    /// goes back to the free list.
    fn remove_spill_edge(&mut self, page: usize, (si, at): (usize, usize)) {
        let head = self.page_spill_head[page] as usize;
        let last = Self::spill_head_len(self.page_spill_count[page] as usize) - 1;
        self.spill_pages[si][at] = self.spill_pages[head][last];
        self.page_spill_count[page] -= 1;
        if last == 0 {
            self.page_spill_head[page] = self.spill_next[head];
            self.spill_next[head] = self.spill_free_head;
            self.spill_free_head = head as u16;
            self.spill_free += 1;
        }
    }

    /// Folds the delta bucket of one page into its rows, inside `CSR_SCRATCH_BYTES` of stack.
    /// Ties without a delta keep their place. A delta tie goes inline when its page and its row
    /// have room beside them, else it becomes an exact spill record. The page and the spill pool
    /// change only after both are known to fit.
    fn compact_page(&mut self, page: usize) -> Result<u64, SpillFull> {
        let dlen = self.delta_lens[page] as usize;
        if dlen == 0 {
            return Ok(0);
        }
        let mut sorted = self.deltas[page];
        let sorted = &mut sorted[..dlen];
        sorted.sort_unstable();
        let page_base = (page << 8) as u32;

        // Bytes that each delta's old inline code gives back, and the spill records it replaces.
        let mut old_size = [0u8; CSR_BUCKET_CAP];
        let mut page_room = CSR_PAGE_CAP - self.page_len(page);
        let mut spilled = self.page_spill_count[page] as usize;
        for (rec, old) in sorted.iter().zip(&mut old_size) {
            let src = page_base + rec_local(*rec) as u32;
            let anchors = self.anchors(src);
            let (mut p, len) = self.row(page, rec_local(*rec));
            let end = p + len;
            while p < end {
                let (dst, _, n) = decode_tie(src, &self.payloads[page][p..end], anchors);
                if dst == rec_dst(*rec) {
                    *old = n as u8;
                    break;
                }
                p += n;
            }
            page_room += *old as usize;
            spilled -= self.find_spill(page, *rec).is_some() as usize;
        }

        let mut image = [0u8; CSR_PAGE_CAP];
        let mut index = [SubBlock34 { base: 0, len: [0; 32] }; 8];
        let mut wpos = 0usize;
        let mut rpos = 0usize;
        let mut d = 0usize;
        for local in 0..CSR_PAGE_CITS {
            if local & 31 == 0 {
                index[local >> 5].base = wpos as u16;
            }
            let row_start = wpos;
            let row_end = rpos + self.index[page][local >> 5].len[local & 31] as usize;
            let old_row = &self.payloads[page][..row_end];
            let d_end = d + sorted[d..].iter().take_while(|r| rec_local(**r) == local).count();
            if d == d_end {
                image[wpos..wpos + row_end - rpos].copy_from_slice(&old_row[rpos..]);
                wpos += row_end - rpos;
            } else {
                // Merge the row and its deltas in ascending target order.
                let src = page_base + local as u32;
                let anchors = self.anchors(src);
                let given_back: usize = old_size[d..d_end].iter().map(|&n| n as usize).sum();
                let mut row_room = CSR_ROW_MAX - (row_end - rpos - given_back);
                while rpos < row_end || d < d_end {
                    let old = (rpos < row_end).then(|| decode_tie(src, &old_row[rpos..], anchors));
                    let delta_dst = if d < d_end { rec_dst(sorted[d]) } else { u32::MAX };
                    if let Some((dst, _, n)) = old {
                        if dst < delta_dst {
                            image[wpos..wpos + n].copy_from_slice(&old_row[rpos..rpos + n]);
                            wpos += n;
                            rpos += n;
                            continue;
                        }
                        rpos += if dst == delta_dst { n } else { 0 };
                    }
                    match encode_tie(src, delta_dst, rec_code(sorted[d]), anchors) {
                        Some((bytes, n)) if n <= page_room.min(row_room) => {
                            image[wpos..wpos + n].copy_from_slice(&bytes[..n]);
                            wpos += n;
                            page_room -= n;
                            row_room -= n;
                        }
                        _ => {
                            sorted[d] |= REC_SPILLS;
                            spilled += 1;
                        }
                    }
                    d += 1;
                }
            }
            rpos = row_end;
            index[local >> 5].len[local & 31] = (wpos - row_start) as u8;
        }

        let pages_before = (self.page_spill_count[page] as usize).div_ceil(CSR_SPILL_RECS);
        if spilled.div_ceil(CSR_SPILL_RECS) > pages_before + self.spill_free {
            return Err(SpillFull);
        }
        // Commit. Removals come first, so the appends below find the room counted above.
        let mut work = wpos as u64;
        for rec in sorted.iter() {
            if let Some(at) = self.find_spill(page, rec & !REC_SPILLS) {
                self.remove_spill_edge(page, at);
                work += 1;
            }
        }
        for rec in sorted.iter().filter(|r| **r & REC_SPILLS != 0) {
            self.append_spill_edge(page, rec & !REC_SPILLS)?;
            work += 1;
        }
        self.payloads[page][..wpos].copy_from_slice(&image[..wpos]);
        self.index[page] = index;
        self.delta_lens[page] = 0;
        Ok(work)
    }

    /// All ties of `src` in ascending target order: inline codes, spill records, pending deltas.
    fn decode_citizen(&self, src: u32, out: &mut Vec<(u32, u8)>) {
        out.clear();
        let page = (src as usize) >> 8;
        let local = (src as usize) & 255;
        let anchors = self.anchors(src);
        let (mut p, len) = self.row(page, local);
        let end = p + len;
        while p < end {
            let (dst, code, n) = decode_tie(src, &self.payloads[page][p..end], anchors);
            out.push((dst, code));
            p += n;
        }
        let mut cur = self.page_spill_head[page];
        let mut n = Self::spill_head_len(self.page_spill_count[page] as usize);
        while cur != u16::MAX {
            let recs = &self.spill_pages[cur as usize][..n];
            out.extend(recs.iter().filter(|r| rec_local(**r) == local).map(|&r| (rec_dst(r), rec_code(r))));
            (cur, n) = (self.spill_next[cur as usize], CSR_SPILL_RECS);
        }
        for &r in &self.deltas[page][..self.delta_lens[page] as usize] {
            if rec_local(r) == local {
                match out.iter_mut().find(|x| x.0 == rec_dst(r)) {
                    Some(slot) => slot.1 = rec_code(r),
                    None => out.push((rec_dst(r), rec_code(r))),
                }
            }
        }
        out.sort_unstable();
    }
}

/// District table for `citizens` in equal blocks: every citizen lives in the district of its block
/// and works in one that a multiplier picks. Every 16th citizen has no workplace.
fn csr_district_model(citizens: usize) -> ([u32; CSR_DISTRICTS], Vec<[u8; 2]>) {
    let block = citizens.div_ceil(CSR_DISTRICTS).max(256);
    let districts = citizens.div_ceil(block);
    let base = std::array::from_fn(|d| ((d % districts) * block) as u32);
    let home_work = (0..citizens)
        .map(|c| {
            let home = c / block;
            let work = if c % 16 == 0 { home } else { (c * 37 + 11) % districts };
            [home as u8, work as u8]
        })
        .collect();
    (base, home_work)
}

// --- W2D: resident episodes, a 28-bit signature per episode and a per-chunk index ---

const EP_SIG_BITS: u32 = 28;
const EP_SIG_MASK: u32 = (1 << EP_SIG_BITS) - 1;

#[derive(Clone, Copy)]
struct EpisodeIn {
    template: u16, // 0..1024
    actor: u8,     // actor_palette slot 0..24, 24 + inline_escape slot 0..7, or 31 for none
    venue: u8,     // venue_palette slot, 0..12, or 15 for none
    imp: u8,       // 0..64
    valence: i8,   // -4..=3
    sig: u32,      // low 28 bits
}

#[inline(always)]
fn pack_episode8(e: EpisodeIn, rel_day: u8) -> TemplateEpisode8 {
    debug_assert!(e.template < 1_024 && e.actor < 32 && (e.venue < 12 || e.venue == 15) && e.imp < 64);
    let val_u = (e.valence.clamp(-4, 3) + 4) as u64;
    TemplateEpisode8(
        e.template as u64
            | (e.actor as u64) << 10
            | (e.venue as u64) << 15
            | (e.imp as u64) << 19
            | val_u << 25
            | (rel_day as u64) << 28
            | ((e.sig & EP_SIG_MASK) as u64) << 36,
    )
}

#[inline(always)]
fn ep8_tag(e: TemplateEpisode8) -> u8 {
    ((e.0 >> 6) & 15) as u8
}
#[inline(always)]
fn ep8_actor(e: TemplateEpisode8) -> u8 {
    ((e.0 >> 10) & 31) as u8
}
#[inline(always)]
fn ep8_imp(e: TemplateEpisode8) -> u8 {
    ((e.0 >> 19) & 63) as u8
}
#[inline(always)]
fn ep8_valence(e: TemplateEpisode8) -> i8 {
    (((e.0 >> 25) & 7) as i8) - 4
}
#[inline(always)]
fn ep8_day(e: TemplateEpisode8) -> u8 {
    ((e.0 >> 28) & 255) as u8
}
#[inline(always)]
fn ep8_sig(e: TemplateEpisode8) -> u32 {
    (e.0 >> 36) as u32
}

/// B = importance and valence terms before recency and signature similarity.
#[inline(always)]
fn ep8_base(e: TemplateEpisode8) -> i32 {
    16 * ep8_imp(e) as i32 + 4 * (ep8_valence(e) as i32 + 4)
}

impl EpochChunkIndex64 {
    const EMPTY: Self = Self {
        chunk_tag_mask: [0; 8],
        chunk_actor_sig: [0; 8],
        chunk_max_imp: [0; 8],
        chunk_top_slot: [0; 8],
        chunk_valence_hi: [-4; 8],
        chunk_min_day: [255; 8],
    };

    fn add(&mut self, slot: usize, episodes: &[TemplateEpisode8; 128]) {
        let e = episodes[slot];
        let c = slot >> 4;
        self.chunk_tag_mask[c] |= 1u16 << ep8_tag(e);
        self.chunk_actor_sig[c] |= 1u16 << (ep8_actor(e) & 15);
        self.chunk_max_imp[c] = self.chunk_max_imp[c].max(ep8_imp(e));
        // Appends and rebuilds visit physical slots in ascending order. Strict
        // comparisons preserve the lower slot for every tie.
        let local = (slot & 15) as u8;
        let mut pair = self.chunk_top_slot[c];
        let base = episodes[(c << 4) + (pair & 15) as usize];
        let dated = episodes[(c << 4) + (pair >> 4) as usize];
        if ep8_base(e) > ep8_base(base) {
            pair = (pair & 0xf0) | local;
        }
        if ep8_base(e) + ep8_day(e) as i32 > ep8_base(dated) + ep8_day(dated) as i32 {
            pair = (pair & 15) | (local << 4);
        }
        self.chunk_top_slot[c] = pair;
        self.chunk_valence_hi[c] = self.chunk_valence_hi[c].max(ep8_valence(e));
        self.chunk_min_day[c] = self.chunk_min_day[c].min(ep8_day(e));
    }
}

impl ResidentMemory1536 {
    fn new() -> Self {
        Self {
            working_turns: [0; 16],
            episodes: [TemplateEpisode8(0); 128],
            reflections: [0; 32],
            actor_palette: [0; 24],
            venue_palette: [0; 12],
            inline_escape: [0; 7],
            _zero: [0; 8],
            cursor: 0,
            day_base: 0,
        }
    }

    #[inline(always)]
    fn live(&self) -> usize {
        (self.cursor as usize).min(128)
    }

    /// Check only the packed episode ring. Palette lifetime and identity are
    /// resolved by the owner. Never use saved pruning certificates as authority.
    fn checked_episode_index(&self, saved_day: u32) -> Option<EpochChunkIndex64> {
        if self.cursor > 255 || self._zero != [0; 8] || self.day_base > saved_day
            || self.episodes[self.live()..].iter().any(|e| e.0 != 0)
        {
            return None;
        }
        let mut idx = EpochChunkIndex64::EMPTY;
        for (s, &e) in self.episodes[..self.live()].iter().enumerate() {
            if matches!((e.0 >> 15) & 15, 12..=14) || ep8_day(e) as u32 > saved_day - self.day_base {
                return None;
            }
            idx.add(s, &self.episodes);
        }
        Some(idx)
    }

    /// For t = cur_day - day_base and all d <= t, the maximum of
    /// B + max(0, 255 + d - t) is max(max B, max(B+d) + 255 - t).
    /// Earlier query dates still give a safe upper bound. At t >= 510
    /// even d = 255 is stale. The smaller physical slot wins a tie.
    fn chunk_best(&self, c: usize, pair: u8, t: u32) -> (i32, usize) {
        let a = (c << 4) + (pair & 15) as usize;
        let b = (c << 4) + (pair >> 4) as usize;
        let flat = ep8_base(self.episodes[a]);
        let e = self.episodes[b];
        let dated = ep8_base(e) + ep8_day(e) as i32 + 255 - t.min(510) as i32;
        if dated > flat || (dated == flat && b < a) { (dated, b) } else { (flat, a) }
    }

    /// Moves `day_base` so that `day` fits in 8 bits. Days that leave the window become 0, and
    /// every later query sees them as 255 or more days old, which is what the score uses.
    fn rebase_days(&mut self, idx: &mut EpochChunkIndex64, day: u32) {
        if self.cursor == 0 {
            self.day_base = day;
        }
        let shift = day.saturating_sub(self.day_base).saturating_sub(255);
        if shift == 0 {
            return;
        }
        self.day_base += shift;
        let live = self.live();
        for e in &mut self.episodes[..live] {
            let d = (ep8_day(*e) as u32).saturating_sub(shift) as u64;
            e.0 = (e.0 & !(255u64 << 28)) | (d << 28);
        }
        for c in 0..live.div_ceil(16) {
            idx.chunk_min_day[c] = (idx.chunk_min_day[c] as u32).saturating_sub(shift) as u8;
            // max(B + max(0, d - shift)) = max(max B, max(B + d) - shift).
            // The new winner must be one of the old two. Compare their rebased
            // values at t = 255, which makes the recency term exactly d.
            let pair = idx.chunk_top_slot[c];
            let (_, winner) = self.chunk_best(c, pair, 255);
            idx.chunk_top_slot[c] = (pair & 15) | ((winner as u8 & 15) << 4);
        }
    }

    fn push_episode(&mut self, idx: &mut EpochChunkIndex64, ep: EpisodeIn, day: u32) -> Option<()> {
        if self.cursor > 255 || day < self.day_base || ep.template >= 1024 || ep.actor >= 32
            || !(ep.venue < 12 || ep.venue == 15) || ep.imp >= 64 || !(-4..=3).contains(&ep.valence)
        {
            return None;
        }
        self.rebase_days(idx, day);
        let slot = (self.cursor & 127) as usize;
        let wrapping = self.cursor >= 128;
        let row = pack_episode8(ep, day.saturating_sub(self.day_base) as u8);
        self.episodes[slot] = row;
        self.cursor = if self.cursor == 255 { 128 } else { self.cursor + 1 };
        if wrapping {
            // An episode was evicted: rebuild its 16-episode chunk so no stale bit survives.
            self.rebuild_chunk(idx, slot >> 4);
        } else {
            idx.add(slot, &self.episodes);
        }
        Some(())
    }

    fn rebuild_chunk(&self, idx: &mut EpochChunkIndex64, c: usize) {
        idx.chunk_tag_mask[c] = 0;
        idx.chunk_actor_sig[c] = 0;
        idx.chunk_max_imp[c] = 0;
        idx.chunk_top_slot[c] = 0;
        idx.chunk_valence_hi[c] = -4;
        idx.chunk_min_day[c] = 255;
        for slot in (c << 4)..((c + 1) << 4).min(self.live()) {
            idx.add(slot, &self.episodes);
        }
    }

    #[inline(always)]
    fn score_slot(&self, slot: usize, req_tag_mask: u16, req_actor_mask: u32, q_sig: u32, cur_day: u32) -> i32 {
        let e = self.episodes[slot];
        if (req_tag_mask >> ep8_tag(e)) & 1 == 0 || (req_actor_mask >> ep8_actor(e)) & 1 == 0 {
            return -1;
        }
        let sim = (EP_SIG_BITS - ((q_sig & EP_SIG_MASK) ^ ep8_sig(e)).count_ones()) as i32;
        let age = cur_day.saturating_sub(self.day_base).saturating_sub(ep8_day(e) as u32).min(255) as i32;
        sim * 18 + ep8_imp(e) as i32 * 16 + (255 - age) + (ep8_valence(e) as i32 + 4) * 4
    }

    fn recall_top1_v2(
        &self,
        idx: &EpochChunkIndex64,
        req_tag_mask: u16,
        req_actor_mask: u32,
        q_sig: u32,
        cur_day: u32,
    ) -> (i32, usize, u64) {
        let (score, slot, scanned, _) = self.recall_counted(idx, req_tag_mask, req_actor_mask, q_sig, cur_day);
        (score, slot, scanned)
    }

    fn recall_counted(
        &self,
        idx: &EpochChunkIndex64,
        req_tag_mask: u16,
        req_actor_mask: u32,
        q_sig: u32,
        cur_day: u32,
    ) -> (i32, usize, u64, u64) {
        let mut best_sc = -1i32;
        let mut best_slot = 0usize;
        let mut scanned = 0u64;
        let mut probes = 0;
        let actor_sig = (req_actor_mask | req_actor_mask >> 16) as u16;
        let live = self.live();
        let t = cur_day.saturating_sub(self.day_base);
        for c in 0..live.div_ceil(16) {
            probes += 1;
            if (idx.chunk_tag_mask[c] & req_tag_mask) == 0 || (idx.chunk_actor_sig[c] & actor_sig) == 0 {
                continue;
            }
            let max_possible = 28 * 18 + idx.chunk_max_imp[c] as i32 * 16 + 255
                + (idx.chunk_valence_hi[c] as i32 + 4) * 4;
            if max_possible <= best_sc {
                continue;
            }
            probes += 2;
            let (partial, seed) = self.chunk_best(c, idx.chunk_top_slot[c], t);
            let bound = 28 * 18 + partial;
            if bound <= best_sc {
                continue;
            }
            // A matching signature at the earliest maximizer certifies this
            // whole chunk. Otherwise inspect every other surviving physical slot.
            scanned += 1;
            let first = self.score_slot(seed, req_tag_mask, req_actor_mask, q_sig, cur_day);
            if first > best_sc {
                best_sc = first;
                best_slot = seed;
                if first == bound { continue; }
            }
            for s in (c << 4)..((c + 1) << 4).min(live) {
                if s == seed { continue; }
                scanned += 1;
                let sc = self.score_slot(s, req_tag_mask, req_actor_mask, q_sig, cur_day);
                if sc > best_sc || (sc == best_sc && s < best_slot) {
                    best_sc = sc;
                    best_slot = s;
                }
            }
        }
        (best_sc, best_slot, scanned, probes)
    }

    fn recall_top1_oracle(&self, req_tag_mask: u16, req_actor_mask: u32, q_sig: u32, cur_day: u32) -> (i32, usize) {
        let mut best = (-1i32, 0usize);
        for s in 0..self.live() {
            let sc = self.score_slot(s, req_tag_mask, req_actor_mask, q_sig, cur_day);
            if sc > best.0 {
                best = (sc, s);
            }
        }
        best
    }
}

/// Transpose a cohort of at most 32 same-cut queries. A physical row is eligible
/// for exactly by_tag[tag] & by_actor[actor], including escape and none slots.
/// This is per request, never saved or trusted across a change of the inputs.
struct RecallBatch32 {
    by_tag: [u32; 16],
    by_actor: [u32; 32],
    signature: [u32; 32],
}

impl RecallBatch32 {
    /// One visit per query and per set bit. Callers can use scalar recall for
    /// short batches or broad masks where the chunk envelope is more selective.
    fn prepare<T>(rows: &[T], unpack: impl Fn(&T) -> (u16, u32, u32)) -> Option<(Self, u64)> {
        if rows.len() > 32 { return None; }
        let mut batch = Self { by_tag: [0; 16], by_actor: [0; 32], signature: [0; 32] };
        let mut work = 48 + rows.len() as u64; // clear tag and actor masks, read queries
        for (q, row) in rows.iter().enumerate() {
            let (mut tags, mut actors, sig) = unpack(row);
            batch.signature[q] = sig & EP_SIG_MASK;
            work += tags.count_ones() as u64 + actors.count_ones() as u64;
            while tags != 0 {
                batch.by_tag[tags.trailing_zeros() as usize] |= 1 << q;
                tags &= tags - 1;
            }
            while actors != 0 {
                batch.by_actor[actors.trailing_zeros() as usize] |= 1 << q;
                actors &= actors - 1;
            }
        }
        Some((batch, work))
    }

    /// One pass over the live ring. Every selected pair gets the exact 28-bit
    /// score. The higher key wins, including lower physical slots at a tie.
    fn recall(&self, mem: &ResidentMemory1536, cur_day: u32, best: &mut [u32; 32]) -> u64 {
        best.fill(0);
        let t = cur_day.saturating_sub(mem.day_base);
        let mut work = best.len() as u64 + mem.live() as u64; // clear answers and visit live rows
        for (slot, &e) in mem.episodes[..mem.live()].iter().enumerate() {
            let mut hits = self.by_tag[ep8_tag(e) as usize] & self.by_actor[ep8_actor(e) as usize];
            if hits == 0 { continue; }
            let age = t.saturating_sub(ep8_day(e) as u32).min(255);
            let partial = ep8_base(e) as u32 + 255 - age;
            work += hits.count_ones() as u64;
            while hits != 0 {
                let q = hits.trailing_zeros() as usize;
                hits &= hits - 1;
                let sim = EP_SIG_BITS - (self.signature[q] ^ ep8_sig(e)).count_ones();
                let rank = ((partial + sim * 18 + 1) << 7) | (127 - slot as u32);
                best[q] = best[q].max(rank);
            }
        }
        work
    }

    fn answer(rank: u32) -> (i32, usize) {
        if rank == 0 { return (-1, 0); }
        ((rank >> 7) as i32 - 1, 127 - (rank & 127) as usize)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NaiveEpisode160 {
    emb: [f32; 32],
    tag_mask: u16,
    actor_mask: u16,
    imp: f32,
    valence: f32,
    day: u32,
    pad: [u32; 4],
}

const _: () = assert!(size_of::<NaiveEpisode160>() == 160);

#[repr(C)]
#[derive(Clone, Copy)]
struct NaiveHotTie24 {
    target: u32,
    axis: i16,
    secondary: [i16; 4],
    last_sec: u64,
}

const _: () = assert!(size_of::<NaiveHotTie24>() == 24);

/// Entries of the W2 baseline overlay: the same delta capacity as the page buckets of v2.
const OVERLAY_CAP: usize = CSR_PAGES * CSR_BUCKET_CAP;

/// Baseline: adds or updates one tie in a global overlay sorted by (src, dst). An entry is
/// `src:32 | dst:26 | code:6`. It takes 8 B: the whole source id, a 17-bit target and the code need 37 bits.
/// The work is one unit for each key compared, each live entry moved and the entry written.
fn sorted_overlay_insert(overlay: &mut [u64], live: &mut usize, e: ColdTieEdge) -> u64 {
    let rec = (e.src as u64) << 32 | (e.dst as u64) << 6 | e.code as u64;
    let mut work = 1u64;
    let (mut lo, mut hi) = (0usize, *live);
    while lo < hi {
        let mid = (lo + hi) / 2;
        work += 1;
        match (overlay[mid] >> 6).cmp(&(rec >> 6)) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                overlay[mid] = rec;
                return work;
            }
        }
    }
    overlay.copy_within(lo..*live, lo + 1);
    work += (*live - lo) as u64;
    overlay[lo] = rec;
    *live += 1;
    work
}

/// Mixes the eight volition channels of one pair into `acc`.
#[inline(always)]
fn mix_channels(acc: u64, total: &[i16; 8]) -> u64 {
    let half = |h: usize| (0..4).fold(0u64, |v, c| v | (total[h * 4 + c] as u16 as u64) << (16 * c));
    mix_u64(mix_u64(acc, half(0)), half(1))
}

pub fn bench_w2() -> KernelReport {
    let mut rng = SplitMix64::new(0xD230_0002_2026_0002);

    // --- 2A: CiF setup (64 rules: 0..20 init unary, 20..35 targ unary, 35 mixed, 36..64 dyadic) ---
    let mut rules = [CifRule {
        req_mask: 0,
        forbid_mask: 0,
        weights: [0; 8],
    }; 64];
    for r in 0..64 {
        let (req, forb) = if r < 20 {
            let b0 = r % 24;
            let b1 = (r * 3 + 5) % 24;
            ((1u64 << b0) | (1u64 << b1), 1u64 << ((r + 7) % 24))
        } else if r < 36 {
            let b0 = 24 + ((r - 20) % 24);
            let b1 = 24 + (((r - 20) * 5 + 3) % 24);
            ((1u64 << b0) | (1u64 << b1), 1u64 << (24 + ((r + 11) % 24)))
        } else {
            let d = r - 36;
            let b0 = d & 15;
            let b1 = (d * 3 + 1) & 15;
            let f0 = (d * 5 + 7) & 15;
            (
                (1u64 << (48 + b0)) | (1u64 << (48 + b1)),
                1u64 << (48 + f0),
            )
        };
        let mut w = [0i8; 8];
        for c in 0..8 {
            w[c] = ((rng.next_u32() % 7) as i32 - 3) as i8;
        }
        rules[r] = CifRule {
            req_mask: req,
            forbid_mask: forb,
            weights: w,
        };
    }
    // Rule 35 reads all three groups, like a jealous initiator with a committed target.
    rules[35].req_mask = 1 << 3 | 1 << (24 + 5);
    rules[35].forbid_mask = 1 << (48 + 2);
    let cif = CifPack::load(rules).expect("the W2 dyadic weights fit in i8");
    assert!(cif.mixed_rules == 1 << 35 && cif.dyad_rules == u64::MAX << CIF_DYAD_BASE);

    let mut init_ctx = [0u32; 256];
    let mut targ_ctx = [0u32; 256];
    for a in 0..256 {
        init_ctx[a] = rng.next_u32() & 0xFF_FFFF;
        targ_ctx[a] = rng.next_u32() & 0xFF_FFFF;
    }

    // 256 actors x 8 permanent pinned DyadDelta16 pairs (32,768 B exact -> 0% Belady thrash!)
    // PLUS 60 x 8 bystander pairs (slots 8..16 = 960 total pairs/tick via 64-slot scratch dedup!).
    let mut dyad_pool = vec![
        DyadDelta16 {
            target_and_ctx: 0,
            active_dyad_mask: 0,
            dyad_acc: [0; 8],
        };
        256 * 8
    ];
    let mut cur_dyad_ctx = vec![0u16; 256 * 8];
    for a in 0..256 {
        for slot in 0..8 {
            let target = ((a + slot * 19 + 1) & 255) as u32;
            let dctx = (rng.next_u32() & 0xFFFF) as u16;
            let (active, acc) = cif.eval_dyad(dctx);
            dyad_pool[a * 8 + slot] = DyadDelta16 {
                target_and_ctx: (target << 16) | (dctx as u32),
                active_dyad_mask: active,
                dyad_acc: acc,
            };
            // ~25% of pinned pairs flip 1 dyadic context bit on the current tick.
            let flip = if (rng.next_u32() & 3) == 0 {
                1u16 << (rng.next_u32() & 15)
            } else {
                0
            };
            cur_dyad_ctx[a * 8 + slot] = dctx ^ flip;
        }
    }
    // Bystander Stage-A slots 8..16 for 60 active initiators (480 pairs hitting 64-slot dedup cache).
    let mut bystander_pairs = [(0usize, 0u16); 60 * 8];
    let mut bystander_archetypes = [0u16; 24];
    for k in 0..24 {
        bystander_archetypes[k] = (rng.next_u32() & 0xFFFF) as u16;
    }
    for i in 0..60 {
        for s in 0..8 {
            let target = (i + (s + 8) * 19 + 1) & 255;
            let dctx = bystander_archetypes[(i * 3 + s) % 24];
            bystander_pairs[i * 8 + s] = (target, dctx);
        }
    }

    // Verify 0-ULP CiF parity across ALL 60 x 16 = 960 pairs & 0% Belady thrash vs legacy 0.0% pool!
    let legacy_hit_pct = legacy_windowed_pool_hit_rate_pct(256, 64, 45);
    let mut cif_ok = legacy_hit_pct == 0.0;
    let mut targ_acc_cache = [[0i16; 8]; 256];
    for t in 0..256 {
        targ_acc_cache[t] = cif.unary(targ_ctx[t], cif.targ_rules).0;
    }
    let mut dyad_check = dyad_pool.clone();
    for i in 0..60 {
        let init = cif.unary(init_ctx[i], cif.init_rules).0;
        for q in 0..16 {
            // Slots 0..8 are pinned pairs, 8..16 bystanders (full dyadic evaluation).
            let (target, dctx, d_acc) = if q < 8 {
                let d = &mut dyad_check[i * 8 + q];
                let dctx = cur_dyad_ctx[i * 8 + q];
                cif.update_dyad(d, dctx);
                ((d.target_and_ctx >> 16) as usize, dctx, d.dyad_acc)
            } else {
                let (target, dctx) = bystander_pairs[i * 8 + q - 8];
                (target, dctx, cif.eval_dyad(dctx).1)
            };
            let mixed = cif_sum_rules(&cif.rules, cif.mixed_rules, cif_full_ctx(init_ctx[i], targ_ctx[target], dctx));
            let mut total = [0i16; 8];
            for c in 0..8 {
                total[c] = init[c] + targ_acc_cache[target][c] + d_acc[c] as i16 + mixed[c];
            }
            cif_ok &= total == cif_eval_pair_oracle(&cif.rules, init_ctx[i], targ_ctx[target], dctx);
        }
    }

    // --- 2B: Log-Shift Barrett SFDB decay setup (4,096 ties, 64 chunks of 64 with chunk max-abs skip!) ---
    let mut naive_ties = Vec::with_capacity(4096);
    let mut col_axis = vec![0i16; 4096];
    let mut col_chunk_max = [0u16; 64];
    for i in 0..4096 {
        let ch = i >> 6;
        // Realistic social distribution: ~15% of chunks have strong ties above threshold, rest weak acquaintances!
        let ax = if (ch & 7) == 0 {
            ((rng.next_u32() & 0xFFFF) as u16) as i16
        } else {
            ((rng.next_u32() % 600) as i32 - 300) as i16
        };
        naive_ties.push(NaiveHotTie24 {
            target: rng.next_u32() & 0xFFFF,
            axis: ax,
            secondary: [0; 4],
            last_sec: 1_000,
        });
        col_axis[i] = ax;
        let abs_v = ax.unsigned_abs();
        if abs_v > col_chunk_max[ch] {
            col_chunk_max[ch] = abs_v;
        }
    }

    let mut barrett_ok = sfdb_decay_i16_exact(20_000, 49_152) == 15_000
        && sfdb_decay_i16_exact(-20_000, 49_152) == -15_000;
    let f40y = sfdb_decay_factor_q16(40 * 365 * 86_400, 1);
    if f40y == 0 || f40y >= 65_536 {
        barrett_ok = false;
    }
    let test_dt = 86_400u64;
    let test_rate = 1_500u32;
    let test_thresh = 500u16;
    let cut = sfdb_barrett_threshold_cut(test_thresh, test_dt, test_rate);
    let f_test = sfdb_decay_factor_q16(test_dt, test_rate);
    let mut exact_above_cnt = 0u64;
    for &x in &col_axis {
        let exact_ge = sfdb_decay_i16_exact(x, f_test).unsigned_abs() >= test_thresh;
        let fast_ge = (x.unsigned_abs() as i32) >= cut;
        if exact_ge != fast_ge {
            barrett_ok = false;
        }
        if exact_ge {
            exact_above_cnt += 1;
        }
    }
    // Verify chunk-max skip produces exact count parity!
    let mut fast_above_cnt = 0u64;
    for ch in 0..64 {
        if (col_chunk_max[ch] as i32) < cut {
            continue;
        }
        let base = ch << 6;
        for i in 0..64 {
            if (col_axis[base + i].unsigned_abs() as i32) >= cut {
                fast_above_cnt += 1;
            }
        }
    }
    if fast_above_cnt != exact_above_cnt {
        barrett_ok = false;
    }

    // --- 2C: Page-CSR setup (16,384 citizens, 64 pages, 256 inserts including updates) ---
    let mut csr_edges = Vec::with_capacity(256);
    for i in 0..256usize {
        // Concentrate benchmark batch on pages 0..4 so all touched pages compact cleanly.
        let src = if i < 32 {
            ((i & 3) * 256 + ((i * 7) & 255)) as u32
        } else {
            ((i * 53) & 16_383) as u32
        };
        let dst = if (i & 1) == 0 {
            let off = ((i % 7) + 1) as u32;
            (src + off) & 16_383
        } else {
            rng.next_u32() & 16_383
        };
        csr_edges.push(ColdTieEdge {
            src,
            dst,
            code: (i & 3) as u8,
        });
    }
    let (district_base, home_work) = csr_district_model(CSR_PAGES * CSR_PAGE_CITS);
    let mut csr_chk = PageCsrV2::new(CSR_SPILL_SLOTS, district_base, home_work.clone());
    let mut ref_adj: HashMap<u32, HashMap<u32, u8>> = HashMap::new();
    for &e in &csr_edges {
        csr_chk.insert_delta(e).expect("the W2 ties fit");
        ref_adj.entry(e.src).or_default().insert(e.dst, e.code);
    }
    for p in 0..CSR_PAGES {
        csr_chk.compact_page(p).expect("the W2 ties fit");
    }
    let mut csr_ok = csr_chk.check_load().is_ok();
    let mut dec_buf = Vec::new();
    for (&src, map) in &ref_adj {
        let mut expected: Vec<(u32, u8)> = map.iter().map(|(&d, &c)| (d, c)).collect();
        expected.sort_unstable();
        csr_chk.decode_citizen(src, &mut dec_buf);
        if dec_buf != expected {
            csr_ok = false;
        }
    }

    // --- 2D: resident memory (32 NPCs x 128 episodes x 32 queries) ---
    const MEM_NPCS: usize = 32;
    let mut mem_v2: Vec<ResidentMemory1536> = (0..MEM_NPCS).map(|_| ResidentMemory1536::new()).collect();
    let mut mem_idx = vec![EpochChunkIndex64::EMPTY; MEM_NPCS];
    let mut mem_naive = vec![
        NaiveEpisode160 {
            emb: [0.0; 32],
            tag_mask: 0,
            actor_mask: 0,
            imp: 0.0,
            valence: 0.0,
            day: 0,
            pad: [0; 4],
        };
        MEM_NPCS * 128
    ];
    for n in 0..MEM_NPCS {
        for s in 0..128 {
            let chunk = s >> 4;
            let tag = ((chunk * 2 + (rng.next_u32() as usize & 1)) & 15) as u8;
            let actor = ((chunk * 2 + (rng.next_u32() as usize & 1)) & 15) as u8;
            let imp = (rng.next_u32() & 63) as u8;
            let val = ((rng.next_u32() & 7) as i8) - 4;
            let day = (s & 255) as u8;
            let sig = rng.next_u64();
            let ep = EpisodeIn {
                template: (tag as u16) << 6 | (s as u16 & 63),
                actor,
                venue: (s % 12) as u8,
                imp,
                valence: val,
                sig: sig as u32,
            };
            mem_v2[n].push_episode(&mut mem_idx[n], ep, day as u32).unwrap();
            let dst = &mut mem_naive[n * 128 + s];
            dst.tag_mask = 1u16 << tag;
            dst.actor_mask = 1u16 << actor;
            dst.imp = imp as f32;
            dst.valence = val as f32;
            dst.day = day as u32;
            for k in 0..32 {
                dst.emb[k] = if ((sig >> k) & 1) != 0 { 1.0 } else { -1.0 };
            }
        }
    }
    let mut mem_queries = [(0u16, 0u16, 0u64, [0.0f32; 32]); 32];
    for q in 0..32 {
        let t = (q & 15) as u8;
        let a = (q & 15) as u8;
        let qsig = rng.next_u64();
        let mut qemb = [0.0f32; 32];
        for k in 0..32 {
            qemb[k] = if ((qsig >> k) & 1) != 0 { 1.0 } else { -1.0 };
        }
        mem_queries[q] = (1u16 << t, 1u16 << a, qsig, qemb);
    }
    let mut mem_ok = true;
    let queries = |&(tm, am, sig, _): &(u16, u16, u64, [f32; 32])| (tm, am as u32, sig as u32);
    let (batch, _) = RecallBatch32::prepare(&mem_queries, queries).unwrap();
    let mut ranks = [0u32; 32];
    for n in 0..MEM_NPCS {
        mem_ok &= mem_v2[n].checked_episode_index(128) == Some(mem_idx[n]);
        batch.recall(&mem_v2[n], 128, &mut ranks);
        for (&(tm, am, qsig, _), &rank) in mem_queries.iter().zip(&ranks) {
            let (s_v2, slot_v2, _) = mem_v2[n].recall_top1_v2(&mem_idx[n], tm, am as u32, qsig as u32, 128);
            let (s_ref, slot_ref) = mem_v2[n].recall_top1_oracle(tm, am as u32, qsig as u32, 128);
            mem_ok &= RecallBatch32::answer(rank) == (s_ref, slot_ref);
            if s_v2 != s_ref || (s_v2 >= 0 && slot_v2 != slot_ref) {
                mem_ok = false;
            }
        }
    }

    // --- Timed Benchmarks (clean state reset on EVERY timed iteration!) ---
    let mut base_work = 0u64;
    let mut naive_overlay = vec![0u64; OVERLAY_CAP];
    let mut naive_live = 0usize;
    let mut naive_csr_flat = vec![0u8; CSR_PAGES * CSR_PAGE_CAP];
    let (baseline_us, _) = measure_us(2, 4, || {
        // Reset, as in the v2 arm.
        naive_live = 0;
        naive_csr_flat.fill(0);
        let mut acc = 0x202u64;
        let mut w = 0u64;
        // 2A: Dense CiF: the same 60 x 16 = 960 pairs, all 64 rules each.
        for i in 0..60 {
            let ic = init_ctx[i] as u64;
            for q in 0..16 {
                let (t, dc) = if q < 8 { ((dyad_pool[i * 8 + q].target_and_ctx >> 16) as usize, cur_dyad_ctx[i * 8 + q]) } else { bystander_pairs[i * 8 + q - 8] };
                let full = ic | ((targ_ctx[t] as u64) << 24) | ((dc as u64) << 48);
                let mut total = [0i16; 8];
                for r in &cif.rules {
                    if cif_fires(r, full) {
                        for (sum, &weight) in total.iter_mut().zip(&r.weights) {
                            *sum += weight as i16;
                        }
                    }
                    w += 1;
                }
                acc = mix_channels(acc, &total);
            }
        }
        // 2B: Naive AoS HotSfdb decay with integer division (4,096 ties).
        let mut above = 0u64;
        for tie in &naive_ties {
            let mag = (tie.axis.unsigned_abs() as u64) * (f_test as u64);
            let dec = (mag + 32_768) / 65_536;
            if dec >= test_thresh as u64 {
                above += 1;
            }
            w += 1;
        }
        acc = mix_u64(acc, above);
        // 2C: The same 32 ties into one global sorted overlay + monolithic CSR copy.
        for &e in &csr_edges[..32] {
            w += sorted_overlay_insert(&mut naive_overlay, &mut naive_live, e);
        }
        for b in naive_csr_flat.iter_mut() {
            *b = b.wrapping_add(1);
        }
        w += naive_csr_flat.len() as u64;
        acc = mix_u64(acc, naive_csr_flat[0] as u64);
        // 2D: Naive AoS f32 linear episodic recall scan (32 NPCs x 32 queries x 128 eps).
        for n in 0..MEM_NPCS {
            let base = n * 128;
            for &(tm, am, _, ref qemb) in &mem_queries {
                let mut best = -1.0f32;
                for s in 0..128 {
                    let ep = &mem_naive[base + s];
                    w += 1;
                    if (ep.tag_mask & tm) != 0 && (ep.actor_mask & am) != 0 {
                        let mut dot = 0.0f32;
                        for k in 0..32 {
                            let prod = ep.emb[k] * qemb[k];
                            dot = dot + prod;
                        }
                        let sc = dot + ep.imp * 16.0;
                        if sc > best {
                            best = sc;
                        }
                    }
                }
                acc = mix_u64(acc, best.to_bits() as u64);
            }
        }
        base_work = w;
        black_box_u64(acc)
    });

    let mut dyad_run = dyad_pool.clone();
    let mut dedup_run = [BystanderDedupSlot {
        ctx: 0,
        valid: 0,
        _pad: 0,
        acc: [0; 8],
    }; 64];
    let mut csr_run = PageCsrV2::new(CSR_SPILL_SLOTS, district_base, home_work);
    let mut v2_work = 0u64;
    let (v2_us, v2_digest) = measure_us(2, 4, || {
        // Reset, so that every round does the same dyad updates and page compactions.
        dyad_run[..60 * 8].copy_from_slice(&dyad_pool[..60 * 8]);
        for s in &mut dedup_run {
            s.valid = 0;
        }
        csr_run.clear_pages_for_bench(0..4);

        let mut acc = 0xD230_0002u64;
        let mut w = 0u64;
        // 2A: Unary/Dyadic factored CiF across all 60 x 16 = 960 pairs (8 pinned + 8 bystander).
        for t in 0..256 {
            let (sum, work) = cif.unary(targ_ctx[t], cif.targ_rules);
            targ_acc_cache[t] = sum;
            w += work;
        }
        for i in 0..60 {
            // The initiator does not recur after its own candidate group.
            let (init, work) = cif.unary(init_ctx[i], cif.init_rules);
            w += work;
            for q in 0..16 {
                // Slots 0..8: pinned DyadDelta16 updates. Slots 8..16: 64-slot context dedup cache.
                let (target, dctx, d_acc) = if q < 8 {
                    let d = &mut dyad_run[i * 8 + q];
                    let dctx = cur_dyad_ctx[i * 8 + q];
                    w += 1 + cif.update_dyad(d, dctx);
                    ((d.target_and_ctx >> 16) as usize, dctx, d.dyad_acc)
                } else {
                    let (target, dctx) = bystander_pairs[i * 8 + q - 8];
                    let slot = &mut dedup_run[((dctx as u32).wrapping_mul(0x9E37_79B9) >> 26) as usize];
                    if slot.valid == 0 || slot.ctx != dctx {
                        let (active, acc) = cif.eval_dyad(dctx);
                        *slot = BystanderDedupSlot { ctx: dctx, valid: 1, _pad: 0, acc };
                        w += 1 + 8 + active.count_ones() as u64;
                    } else {
                        w += 1;
                    }
                    (target, dctx, slot.acc)
                };
                let full = cif_full_ctx(init_ctx[i], targ_ctx[target], dctx);
                let mixed = cif_sum_rules(&cif.rules, cif.mixed_rules, full);
                w += cif.mixed_rules.count_ones() as u64;
                let total: [i16; 8] = std::array::from_fn(|c| {
                    // The four groups partition the same 64 i8 weights.
                    (init[c] as i32 + targ_acc_cache[target][c] as i32
                        + d_acc[c] as i32 + mixed[c] as i32) as i16
                });
                acc = mix_channels(acc, &total);
            }
        }
        // 2B: One threshold cut per query, then a chunk-max skip scan without division.
        let cut_v2 = sfdb_barrett_threshold_cut(test_thresh, test_dt, test_rate);
        let mut above = 0u64;
        for ch in 0..64 {
            w += 1;
            if (col_chunk_max[ch] as i32) < cut_v2 {
                continue;
            }
            let base = ch << 6;
            for i in 0..64 {
                w += 1;
                if (col_axis[base + i].unsigned_abs() as i32) >= cut_v2 {
                    above += 1;
                }
            }
        }
        acc = mix_u64(acc, above);
        // 2C: Page-bucketed delta inserts, then one compaction of each of the 4 dirty pages.
        for &e in &csr_edges[..32] {
            w += csr_run.insert_delta(e).expect("the W2 ties fit");
        }
        for p in 0..4 {
            w += csr_run.compact_page(p).expect("the W2 ties fit");
            acc = mix_u64(acc, fnv1a64(&csr_run.payloads[p][..csr_run.page_len(p)]));
        }
        // 2D: Same day for every query. Include transposition in every timed call.
        let (batch, setup) = RecallBatch32::prepare(std::hint::black_box(&mem_queries), queries).unwrap();
        w += setup;
        for mem in &mem_v2 {
            w += batch.recall(mem, 128, &mut ranks);
            for &rank in &ranks {
                let (sc, slot) = RecallBatch32::answer(rank);
                acc = mix_u64(acc, ((sc as u32) as u64) ^ (slot as u64));
            }
        }
        v2_work = w;
        black_box_u64(acc)
    });

    // Both arms hold the same 32 ties at the end of a timed call.
    csr_ok &= csr_run.check_load().is_ok();
    let mut overlay_ties = naive_overlay[..naive_live].iter();
    for src in 0..4 * CSR_PAGE_CITS as u32 {
        csr_run.decode_citizen(src, &mut dec_buf);
        for &(dst, code) in &dec_buf {
            csr_ok &= overlay_ties.next() == Some(&((src as u64) << 32 | (dst as u64) << 6 | code as u64));
        }
    }
    csr_ok &= overlay_ties.next().is_none();

    let baseline_bytes = (size_of_val(&dyad_pool[..])
        + size_of_val(&naive_ties[..])
        + size_of_val(&naive_overlay[..])
        + size_of_val(&naive_csr_flat[..])
        + size_of_val(&mem_naive[..])) as u64;
    let v2_bytes = (256 * 8 * size_of::<DyadDelta16>()) as u64
        + (64 * size_of::<BystanderDedupSlot>()) as u64 // 64-slot bystander scratch dedup
        + (size_of::<[i16; 8]>() + size_of_val(&targ_acc_cache)) as u64 // one initiator + all targets
        + (4096 * 2 + 4096 * 2 + 128) as u64 // columnar axis + Origin16 + chunk max
        + size_of::<SfdbDecayLutV2>() as u64
        + csr_run.bytes() as u64
        + CSR_SCRATCH_BYTES as u64
        + (size_of::<CifPack>() - size_of_val(&cif.rules)) as u64 // split, dependencies and predicates
        + size_of::<RecallBatch32>() as u64 + size_of_val(&ranks) as u64
        + (MEM_NPCS * (size_of::<ResidentMemory1536>() + size_of::<EpochChunkIndex64>())) as u64;

    let invariant_ok = cif_ok && barrett_ok && csr_ok && mem_ok;
    KernelReport {
        id: "W2",
        name: "social_cif_sfdb_memory_v2",
        subsystem: "D23",
        baseline_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(baseline_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: mix_u64(
            v2_digest,
            fnv1a64(&[cif_ok as u8, barrett_ok as u8, csr_ok as u8, mem_ok as u8]),
        ),
        invariant_ok,
        notes: format!(
            "CiF-960(legacy={:.1}%hit)={} Barrett48={} PageCSR(17b)={} Mem1536={}",
            legacy_hit_pct, cif_ok, barrett_ok, csr_ok, mem_ok
        ),
    }
}

// ============================================================================
// W3: D23/D31 Gossip — Venue-Batched ICDP + 64-Rumor SI Spread + Abelian Log-Disbelief
// ============================================================================

/// One counted witness of a (recipient, root) pair (8 B): its exact key inside the root's proof
/// table and the log-disbelief it added. Rows of clear mask bits are stale.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WitnessRow8 {
    pub key: u32,
    pub delta_q16: u32,
}

const _: () = assert!(size_of::<WitnessRow8>() == 8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeliefError {
    CountedSetFull,
    BadCountedSet,
    BadProof,
    WrongRoot,
    ConflictingProof,
    Unordered,
}

/// The D23 direct owner's immutable 16-byte header followed by the exact semantic key.
/// Origin, authorization, expiry and recipient filtering are the owner's responsibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WitnessProof<'a> {
    key: &'a [u8],
    revision: u64,
    support_q15: u16,
}

impl<'a> WitnessProof<'a> {
    pub fn decode(raw: &'a [u8], max_key_bytes: usize) -> Result<Self, BeliefError> {
        let h = raw.get(..16).ok_or(BeliefError::BadProof)?;
        let revision = u64::from_le_bytes(h[..8].try_into().unwrap());
        let len = u32::from_le_bytes(h[8..12].try_into().unwrap()) as usize;
        let support_q15 = u16::from_le_bytes([h[12], h[13]]);
        if revision == 0 || len == 0 || len > max_key_bytes || len != raw.len() - 16
            || support_q15 > 32_767 || h[14..] != [0, 0]
        {
            return Err(BeliefError::BadProof);
        }
        Ok(Self { key: &raw[16..], revision, support_q15 })
    }

    /// The prototype's 128 support bins. Compare full proofs before quantizing to this grid.
    fn support_idx(self) -> u8 {
        (self.support_q15 >> 8) as u8
    }
}

/// Borrow the authorized, live direct proofs of one recipient and full root at one cut.
/// Indices refer only to this immutable table. A new revision, revocation or change of scope
/// requires rebuilding affected projections from the owner before publication.
pub struct ProofCut<'a> {
    root_slot: u16,
    proofs: &'a [WitnessProof<'a>],
    unverified_player_claim: bool,
}

/// The active table has 512/1024 entries. Its fact slots come from a separate
/// 4096/8192-entry arena. A lookup must check both indices and the full generation.
#[derive(Clone, Copy)]
pub struct RootBinding {
    pub table_slot: u16,
    pub fact_slot: u16,
    pub gen35: u64,
}

/// A short-lived update and read lease. Only a checked owner rebuild can create
/// this view. Neither a new proof table nor a new claim cap can be spliced into it.
pub struct CurrentBelief<'b, 'a> {
    cut: &'b ProofCut<'a>,
    cell: &'b mut AbelianBelief16,
    rows: &'b mut [WitnessRow8],
}

impl CurrentBelief<'_, '_> {
    pub fn corroborate(&mut self, index: u32, offered: WitnessProof<'_>) -> Result<bool, BeliefError> {
        let Some(bin) = self.cut.resolve(index, offered)? else { return Ok(false) };
        abelian_corroborate(self.cell, self.rows, index, bin as usize)
    }

    pub fn withdraw(&mut self, index: u32) -> Result<bool, BeliefError> {
        abelian_withdraw(self.cell, self.rows, index)
    }

    pub fn project_q15(&self) -> u16 {
        belief_q15(self.cell.log_disbelief_q16 as u64, self.cut.unverified_player_claim)
    }
}

impl<'a> ProofCut<'a> {
    pub fn checked(
        roots: &'a [u64], root: RootBinding, proofs: &'a [WitnessProof<'a>], unverified_player_claim: bool,
    ) -> Result<Self, BeliefError> {
        if !is_descendant_valid(roots, root) {
            return Err(BeliefError::WrongRoot);
        }
        if proofs.len() > u32::MAX as usize || proofs.windows(2).any(|p| p[0].key >= p[1].key) {
            return Err(BeliefError::BadProof);
        }
        Ok(Self { root_slot: root.table_slot, proofs, unverified_player_claim })
    }

    /// A relay cannot install or increase a revision. Stale deliveries do no work, and
    /// conflicting deliveries fail even when both Q15 supports map to the same LUT bin.
    fn resolve(&self, index: u32, offered: WitnessProof<'_>) -> Result<Option<u8>, BeliefError> {
        let current = self.proofs.get(index as usize).ok_or(BeliefError::BadProof)?;
        if current.key != offered.key || offered.revision > current.revision {
            return Err(BeliefError::BadProof);
        }
        if offered.revision < current.revision {
            return Ok(None);
        }
        if current.support_q15 != offered.support_q15 {
            return Err(BeliefError::ConflictingProof);
        }
        Ok(Some(current.support_idx()))
    }

    pub fn bind<'b>(
        &'b self, cell: &'b mut AbelianBelief16, rows: &'b mut [WitnessRow8], keys: &[u32],
    ) -> Result<CurrentBelief<'b, 'a>, BeliefError> {
        self.rebuild(cell, rows, keys)?;
        Ok(CurrentBelief { cut: self, cell, rows })
    }

    /// Stream the staged, key-ordered proof list for a full set, including a 65th witness.
    /// One accumulator and one preceding key suffice. No copy, sort or per-record scratch.
    fn fold_ordered<'p>(
        &self, offers: impl IntoIterator<Item = (u32, WitnessProof<'p>)>,
    ) -> Result<u64, BeliefError> {
        let mut sum = 0u64;
        let mut last = None;
        for (key, proof) in offers {
            let Some(bin) = self.resolve(key, proof)? else { continue };
            if last.is_some_and(|prev| prev > key) {
                return Err(BeliefError::Unordered);
            }
            if last != Some(key) {
                // At most 2^32 distinct indices, each contributing at most 7 * 2^16.
                sum += NEG_LOG2_DISBELIEF_LUT[bin as usize] as u64;
                last = Some(key);
            }
        }
        Ok(sum)
    }

    pub fn project_ordered<'p>(
        &self, offers: impl IntoIterator<Item = (u32, WitnessProof<'p>)>,
    ) -> Result<u16, BeliefError> {
        Ok(belief_q15(self.fold_ordered(offers)?, self.unverified_player_claim))
    }

    /// Rebuild an owner's selected set after a withdrawal, revision or scope change.
    /// Keys refer to this cut, never to an old table. Check the whole cut before any write.
    fn rebuild(
        &self, b: &mut AbelianBelief16, rows: &mut [WitnessRow8], keys: &[u32],
    ) -> Result<(), BeliefError> {
        if b.root_slot != self.root_slot { return Err(BeliefError::WrongRoot); }
        if rows.len() > 64 { return Err(BeliefError::BadCountedSet); }
        if keys.len() > rows.len() { return Err(BeliefError::CountedSetFull); }
        if keys.windows(2).any(|p| p[0] >= p[1]) { return Err(BeliefError::Unordered); }
        if keys.last().is_some_and(|&key| key as usize >= self.proofs.len()) {
            return Err(BeliefError::BadProof);
        }
        let mut sum = 0u32;
        for (row, &key) in rows.iter_mut().zip(keys) {
            let bin = self.proofs[key as usize].support_idx();
            let delta_q16 = NEG_LOG2_DISBELIEF_LUT[bin as usize];
            sum += delta_q16; // at most 64 * 7 * 65,536
            *row = WitnessRow8 { key, delta_q16 };
        }
        rows[keys.len()..].fill(WitnessRow8::default());
        b.log_disbelief_q16 = sum;
        b.witness_mask = if keys.len() == 64 { u64::MAX } else { (1 << keys.len()) - 1 };
        Ok(())
    }

    /// Load fence. Check each occupied little-endian row against the expected exact membership
    /// and its current proof, including zero-support members. Clear ordinals are stale by design.
    pub fn check_saved_rows(&self, b: &AbelianBelief16, raw: &[u8], keys: &[u32]) -> bool {
        let n = raw.len() / 8;
        if raw.len() % 8 != 0 || n > 64 || self.root_slot != b.root_slot
            || (n < 64 && b.witness_mask >> n != 0) || keys.len() != b.witness_mask.count_ones() as usize
            || keys.windows(2).any(|p| p[0] >= p[1])
        {
            return false;
        }
        let mut seen = 0u64;
        let mut sum = 0u32;
        let mut live = b.witness_mask;
        while live != 0 {
            let offset = live.trailing_zeros() as usize * 8;
            let key = u32::from_le_bytes(raw[offset..offset + 4].try_into().unwrap());
            let delta = u32::from_le_bytes(raw[offset + 4..offset + 8].try_into().unwrap());
            let Ok(i) = keys.binary_search(&key) else { return false };
            let Some(proof) = self.proofs.get(key as usize) else { return false };
            if seen >> i & 1 != 0 || delta != NEG_LOG2_DISBELIEF_LUT[proof.support_idx() as usize] {
                return false;
            }
            seen |= 1 << i;
            sum += delta;
            live &= live - 1;
        }
        sum == b.log_disbelief_q16
    }
}

#[inline(always)]
fn ordinal_mask(b: &AbelianBelief16, rows: &[WitnessRow8]) -> Result<u64, BeliefError> {
    let mask = match rows.len() {
        0..=63 => (1u64 << rows.len()) - 1,
        64 => u64::MAX,
        _ => return Err(BeliefError::BadCountedSet),
    };
    if b.witness_mask & !mask != 0 { return Err(BeliefError::BadCountedSet); }
    Ok(mask)
}

#[inline(always)]
fn find_witness(b: &AbelianBelief16, rows: &[WitnessRow8], key: u32) -> Option<usize> {
    let mut m = b.witness_mask;
    while m != 0 {
        let ordinal = m.trailing_zeros() as usize;
        if rows[ordinal].key == key {
            return Some(ordinal);
        }
        m &= m - 1;
    }
    None
}

/// Internal kernel for prevalidated contributions. Deliveries enter through ProofCut.
#[inline(always)]
fn abelian_corroborate(
    b: &mut AbelianBelief16,
    rows: &mut [WitnessRow8],
    key: u32,
    support_idx: usize,
) -> Result<bool, BeliefError> {
    let mask = ordinal_mask(b, rows)?;
    let &delta_q16 = NEG_LOG2_DISBELIEF_LUT.get(support_idx).ok_or(BeliefError::BadProof)?;
    if let Some(i) = find_witness(b, rows, key) {
        return if rows[i].delta_q16 == delta_q16 { Ok(false) } else { Err(BeliefError::ConflictingProof) };
    }
    let free = !b.witness_mask & mask;
    if free == 0 {
        return Err(BeliefError::CountedSetFull);
    }
    let sum = b.log_disbelief_q16.checked_add(delta_q16).ok_or(BeliefError::BadCountedSet)?;
    let ordinal = free.trailing_zeros() as usize;
    rows[ordinal] = WitnessRow8 { key, delta_q16 };
    b.witness_mask |= 1 << ordinal;
    b.log_disbelief_q16 = sum;
    Ok(true)
}

/// Takes back exactly what the witness added and frees its row. False when it is not counted.
#[inline(always)]
fn abelian_withdraw(b: &mut AbelianBelief16, rows: &[WitnessRow8], key: u32) -> Result<bool, BeliefError> {
    ordinal_mask(b, rows)?;
    let Some(i) = find_witness(b, rows, key) else { return Ok(false) };
    let sum = b.log_disbelief_q16.checked_sub(rows[i].delta_q16).ok_or(BeliefError::BadCountedSet)?;
    b.witness_mask &= !(1 << i);
    b.log_disbelief_q16 = sum;
    Ok(true)
}

/// Unverified player claims stay strictly below 0.5. The accumulator remains uncapped.
#[inline(always)]
pub fn read_log_disbelief(b: &AbelianBelief16, player_claim: bool) -> u32 {
    if player_claim { b.log_disbelief_q16.min(65_535) } else { b.log_disbelief_q16 }
}

/// Nearest Q15 projection of 1 - 2^(-x). Apply the strict ceiling *after* rounding too:
/// 65,535 in log space rounds back up to 16,384 in Q15. Works for either fold width.
/// Evaluate exp(-t) on [0, ln(2)) in Q62 with a 14th-order nested Taylor series.
/// Remainder in Q15 < 1.03e-10. Each inner error contracts by at least ln(2);
/// Q62 input and intermediate truncation together contribute < 1e-12 Q15 units.
pub fn belief_q15(log_q16: u64, player_claim: bool) -> u16 {
    const ONE: u64 = 1 << 62;
    const LN_2: u64 = 3_196_577_161_300_663_915;
    let whole = log_q16 >> 16;
    let cap = if player_claim { 16_383 } else { 32_767 };
    if whole >= 16 || (player_claim && whole >= 1) {
        return cap;
    }
    let t = ((log_q16 & 0xFFFF) as u128 * LN_2 as u128) >> 16;
    let mut y = ONE;
    for k in (1..=14u64).rev() {
        y = ONE - (((y as u128 * t) >> 62) as u64 / k);
    }
    let shift = 47 + whole;
    let disbelief = (y + (1u64 << (shift - 1))) >> shift;
    (32_768 - disbelief as u16).min(cap)
}

/// Full u64 RootFactEpochTable entry: [revoked:1 | zero:15 | gen:35 | slot:13].
#[inline(always)]
pub fn pack_root_epoch(revoked: bool, gen35: u64, slot13: u16) -> Option<u64> {
    if gen35 == 0 || gen35 >= 1u64 << 35 || slot13 >= 1 << 13 {
        return None;
    }
    Some(((revoked as u64) << 63) | (gen35 << 13) | slot13 as u64)
}

/// Takes an unpacked 10-bit root table index. Reject flags or a truncated identity.
#[inline(always)]
pub fn is_descendant_valid(root_table: &[u64], root: RootBinding) -> bool {
    if root.table_slot >= 1024 { return false; }
    let Some(expected) = pack_root_epoch(false, root.gen35, root.fact_slot) else { return false };
    root_table.get(root.table_slot as usize) == Some(&expected)
}

/// Heard during this visit? Entering another district clears the mask (see `CitizenRumor4`). Four of the 64
/// rumors share a bit of `heard_mask`, so a set bit counts only if `known`, the citizen's `known_mask`, has the rumor.
#[inline(always)]
pub fn citizen_has_heard_in_district(r: &mut CitizenRumor4, cur_district_epoch: u16, rumor_bit: u8, known: u64) -> bool {
    if rumor_bit >= 64 { return false; }
    if r.district_epoch != cur_district_epoch {
        r.district_epoch = cur_district_epoch;
        r.heard_mask = 0;
        return false;
    }
    (r.heard_mask & (1u16 << (rumor_bit & 15))) != 0 && (known >> rumor_bit) & 1 != 0
}

#[inline(always)]
pub fn citizen_mark_heard_in_district(r: &mut CitizenRumor4, cur_district_epoch: u16, rumor_bit: u8) {
    if rumor_bit >= 64 { return; }
    if r.district_epoch != cur_district_epoch {
        r.district_epoch = cur_district_epoch;
        r.heard_mask = 0;
    }
    r.heard_mask |= 1u16 << (rumor_bit & 15);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NaiveProofList {
    witnesses: [(u32, u16); 7],
    count: u8,
    pad: [u8; 7],
}

const _: () = assert!(size_of::<NaiveProofList>() == 64);

/// Comparison sort and Q15 fold. Returns the belief and the counted comparisons and folds.
fn naive_q15_refold(list: &mut NaiveProofList) -> (u16, u64) {
    let n = list.count as usize;
    let mut ops = 0u64;
    list.witnesses[..n].sort_unstable_by(|a, b| {
        ops += 1;
        a.0.cmp(&b.0)
    });
    let mut disbelief = 32_768u32;
    for i in 0..n {
        let s = list.witnesses[i].1 as u32;
        disbelief = (disbelief * (32_768 - s)) >> 15;
        ops += 1;
    }
    ((32_768 - disbelief) as u16, ops)
}

/// Synchronous SI reach only. The owner certifies a block of identical, authorized
/// all-to-all pulses with no intermediate observation, membership change, intervening
/// disclosure or revocation. Never coalesce proof deliveries or speaking callbacks.
/// Return the number of materialized rounds and lane visits, including validation.
fn stable_gossip_reach<const V: usize, const M: usize>(
    chunks: &mut [GossipChunkSoA64; 4],
    venues: &[[usize; M]; V],
    ticks: u8,
) -> Option<(u8, u64)> {
    if ticks == 0 { return Some((0, 0)); }
    let mut work = 0;
    let mut disjoint = true;
    let mut seen = [0u64; 4];
    for members in venues {
        let mut local = [0u64; 4];
        for &u in members {
            let chunk = chunks.get(u >> 6)?;
            let lane = u & 63;
            let bit = 1 << lane;
            let spread = chunk.spreading_mask[lane];
            if local[u >> 6] & bit != 0 || spread & !chunk.known_mask[lane] != 0
                || (chunk.active_spreader_lanes & bit != 0) != (spread != 0)
            {
                return None;
            }
            disjoint &= seen[u >> 6] & bit == 0;
            seen[u >> 6] |= bit;
            local[u >> 6] |= bit;
            work += 1;
        }
    }

    let mut source = [0u64; V];
    for round in 1..=ticks {
        // Read every source before the first write. An actor present in two venues
        // may relay new information only on the next pulse.
        for (entry, members) in source.iter_mut().zip(venues) {
            *entry = 0;
            for &u in members {
                *entry |= chunks[u >> 6].spreading_mask[u & 63];
                work += 1;
            }
        }
        let mut changed = false;
        for (&spread, members) in source.iter().zip(venues) {
            if spread == 0 { continue; }
            for &u in members {
                work += 1;
                let chunk = &mut chunks[u >> 6];
                let lane = u & 63;
                let novel = spread & !chunk.known_mask[lane];
                if novel != 0 {
                    chunk.known_mask[lane] |= novel;
                    chunk.spreading_mask[lane] |= novel;
                    chunk.active_spreader_lanes |= 1 << lane;
                    changed = true;
                }
            }
        }
        // On a disjoint clique, the union of spreading bits is invariant, and every
        // member knows that union after one pulse. Overlap requires a fixed point.
        if disjoint || !changed { return Some((round, work)); }
    }
    Some((ticks, work))
}

pub fn bench_w3() -> KernelReport {
    let mut rng = SplitMix64::new(0xD310_0003_2026_0003);

    const ACTORS: usize = 256;
    const VENUES: usize = 16;
    const RUMORS: usize = 64;
    const TICKS: usize = 8;
    const BELIEF_CELLS: usize = ACTORS * RUMORS;

    let mut venue_members = [[0usize; 16]; VENUES];
    for v in 0..VENUES {
        for k in 0..16 {
            venue_members[v][k] = v * 16 + k;
        }
    }

    let mut chunks_init = [GossipChunkSoA64 {
        known_mask: [0; 64],
        spreading_mask: [0; 64],
        active_spreader_lanes: 0,
        epoch_rev: 1,
        district_id: 0,
        _pad: [0; 50],
    }; 4];
    for c in 0..4 {
        chunks_init[c].district_id = c as u16;
    }
    for s in 0..32usize {
        let actor = (s * 8 + (rng.next_u32() as usize & 7)) & 255;
        let rmask = (1u64 << (s & 63)) | (1u64 << ((s * 7 + 3) & 63));
        chunks_init[actor >> 6].known_mask[actor & 63] |= rmask;
        chunks_init[actor >> 6].spreading_mask[actor & 63] |= rmask;
        chunks_init[actor >> 6].active_spreader_lanes |= 1u64 << (actor & 63);
    }

    let mut dense_known_init = vec![[false; RUMORS]; ACTORS];
    let mut dense_spread_init = vec![[false; RUMORS]; ACTORS];
    for a in 0..ACTORS {
        let km = chunks_init[a >> 6].known_mask[a & 63];
        let sm = chunks_init[a >> 6].spreading_mask[a & 63];
        for r in 0..RUMORS {
            dense_known_init[a][r] = ((km >> r) & 1) != 0;
            dense_spread_init[a][r] = ((sm >> r) & 1) != 0;
        }
    }

    // --- Verify Exact Invariants ---
    let mut dk_ref = dense_known_init.clone();
    let mut ds_ref = dense_spread_init.clone();
    for _t in 0..TICKS {
        let prev_s = ds_ref.clone();
        for r in 0..RUMORS {
            for v in 0..VENUES {
                for &u in &venue_members[v] {
                    if !prev_s[u][r] {
                        continue;
                    }
                    for &w_actor in &venue_members[v] {
                        if u != w_actor && !dk_ref[w_actor][r] {
                            dk_ref[w_actor][r] = true;
                            ds_ref[w_actor][r] = true;
                        }
                    }
                }
            }
        }
    }
    let mut chunks_chk = chunks_init;
    let checked = stable_gossip_reach(&mut chunks_chk, &venue_members, TICKS as u8);
    let mut si_ok = matches!(checked, Some((1, _)));
    for a in 0..ACTORS {
        let km = chunks_chk[a >> 6].known_mask[a & 63];
        for r in 0..RUMORS {
            if (((km >> r) & 1) != 0) != dk_ref[a][r] {
                si_ok = false;
            }
        }
    }

    let fold = |witnesses: &[(u32, usize)]| {
        let mut rows = [WitnessRow8::default(); 7];
        let mut b = AbelianBelief16 { log_disbelief_q16: 0, hop_and_flags: 0, root_slot: 5, witness_mask: 0 };
        for &(key, support_idx) in witnesses {
            abelian_corroborate(&mut b, &mut rows, key, support_idx).expect("at most 7 witnesses");
        }
        (b, rows)
    };
    let (wa, wb, wc) = ((3u32, 40usize), (11, 75), (29, 98));
    let b_abc = fold(&[wa, wb, wc]).0;
    let zero_woozle_ok = fold(&[wa, wb, wc, wa, wb]).0 == b_abc;
    let perm_ok = b_abc == fold(&[wc, wa, wb]).0 && b_abc == fold(&[wb, wc, wa]).0;

    let (mut b_wd, rows_wd) = fold(&[wa, wb]);
    let withdraw_ok = abelian_withdraw(&mut b_wd, &rows_wd, wb.0).unwrap() && b_wd == fold(&[wa]).0;

    let mut root_table = vec![0u64; 1024];
    let gen35 = 0x5_4321_9876u64;
    let root = RootBinding { table_slot: 42, fact_slot: 42, gen35 };
    root_table[42] = pack_root_epoch(false, gen35, 42).unwrap();
    let mut desc_valid_before = true;
    for _ in 0..4096 {
        if !is_descendant_valid(&root_table, root) {
            desc_valid_before = false;
        }
    }
    root_table[42] |= 1u64 << 63;
    let mut desc_revoked_after = true;
    for _ in 0..4096 {
        if is_descendant_valid(&root_table, root) {
            desc_revoked_after = false;
        }
    }
    let mut cr = CitizenRumor4 { district_epoch: 10, heard_mask: 0 };
    citizen_mark_heard_in_district(&mut cr, 10, 5);
    let dist_ok = citizen_has_heard_in_district(&mut cr, 10, 5, 1 << 5)
        && !citizen_has_heard_in_district(&mut cr, 11, 5, 1 << 5);

    let mut proof_events = [(0usize, 0u32, 0usize); 256];
    for i in 0..256 {
        proof_events[i] = ((i * 59) % BELIEF_CELLS, (i * 7 + 1) as u32 & 63, 20 + (i % 90));
    }

    // --- Timed Benchmarks ---
    let mut naive_proofs = vec![
        NaiveProofList {
            witnesses: [(0, 0); 7],
            count: 0,
            pad: [0; 7],
        };
        BELIEF_CELLS
    ];
    let mut naive_desc = vec![(42u16, true); 4096];
    let mut dk_run = dense_known_init.clone();
    let mut ds_run = dense_spread_init.clone();
    let mut ds_prev = dense_spread_init.clone();
    let mut base_work = 0u64;
    let (baseline_us, _) = measure_us(2, 4, || {
        naive_desc.fill((42, true));
        dk_run.copy_from_slice(&dense_known_init);
        ds_run.copy_from_slice(&dense_spread_init);
        let mut acc = 0x303u64;
        let mut w = 0u64;
        for _t in 0..TICKS {
            ds_prev.copy_from_slice(&ds_run);
            for r in 0..RUMORS {
                for v in 0..VENUES {
                    for &u in &venue_members[v] {
                        w += 1;
                        if !ds_prev[u][r] {
                            continue;
                        }
                        for &wa in &venue_members[v] {
                            w += 1;
                            if u != wa && !dk_run[wa][r] {
                                dk_run[wa][r] = true;
                                ds_run[wa][r] = true;
                            }
                        }
                    }
                }
            }
        }
        // Proof sort and Q15 fold.
        for &(cell, wid, sidx) in &proof_events {
            let p = &mut naive_proofs[cell];
            p.count = 0;
            for k in 0..5u32 {
                let id = (wid + k * 13) & 63;
                p.witnesses[k as usize] = (id, ((sidx as u16 + k as u16 * 5) & 127) * 256);
                p.count += 1;
            }
            let (b, ops) = naive_q15_refold(p);
            w += ops;
            acc = mix_u64(acc, b as u64);
        }
        for d in naive_desc.iter_mut() {
            if d.0 == 42 {
                d.1 = false;
            }
            w += 1;
        }
        acc = mix_u64(acc, dk_run[255][0] as u64);
        base_work = w;
        black_box_u64(acc)
    });

    let mut chunks_run = chunks_init;
    let mut beliefs_v2 = vec![
        AbelianBelief16 {
            log_disbelief_q16: 0,
            hop_and_flags: 0,
            root_slot: 0,
            witness_mask: 0,
        };
        BELIEF_CELLS
    ];
    let mut witness_rows = vec![[WitnessRow8::default(); 7]; BELIEF_CELLS];
    let mut root_tbl_run = vec![0u64; 1024];
    root_tbl_run[42] = pack_root_epoch(false, gen35, 42).unwrap();
    let mut v2_work = 0u64;
    let (v2_us, v2_digest) = measure_us(2, 4, || {
        chunks_run = chunks_init;
        let mut acc = 0xD310_0003u64;
        let mut w = 0u64;
        root_tbl_run[42] = pack_root_epoch(false, gen35, 42).unwrap();
        w += stable_gossip_reach(&mut chunks_run, &venue_members, TICKS as u8)
            .expect("valid repeated reach block").1;
        for &(cell, wid, sidx) in &proof_events {
            let b = &mut beliefs_v2[cell];
            b.witness_mask = 0;
            b.log_disbelief_q16 = 0;
            for k in 0..5u32 {
                let (key, support_idx) = ((wid + k * 13) & 63, (sidx + k as usize * 5) & 127);
                // A new key is compared with every counted one, and then folded in.
                w += b.witness_mask.count_ones() as u64 + 1;
                let new = abelian_corroborate(b, &mut witness_rows[cell], key, support_idx).expect("5 of 7 rows");
                assert!(new, "the 5 keys of an event differ");
            }
            acc = mix_u64(acc, b.log_disbelief_q16 as u64);
        }
        root_tbl_run[42] |= 1u64 << 63;
        w += 1;
        acc = mix_u64(acc, chunks_run[3].known_mask[63]);
        v2_work = w;
        black_box_u64(acc)
    });

    // Every actor of the last timed call knows and spreads the same rumors in both arms.
    let row_mask = |row: &[bool; RUMORS]| row.iter().enumerate().fold(0u64, |m, (r, &set)| m | (set as u64) << r);
    let mut out_digest = v2_digest;
    for a in 0..ACTORS {
        let (known, spreading) = (chunks_run[a >> 6].known_mask[a & 63], chunks_run[a >> 6].spreading_mask[a & 63]);
        si_ok &= known == row_mask(&dk_run[a]) && spreading == row_mask(&ds_run[a]);
        out_digest = mix_u64(mix_u64(out_digest, known), spreading);
    }
    desc_revoked_after &= !is_descendant_valid(&root_tbl_run, root) && naive_desc.iter().all(|d| !d.1);

    // Both arms hold the same 16,384 belief cells with room for 7 witnesses each.
    let baseline_bytes = (size_of_val(&naive_proofs[..])
        + size_of_val(&dk_run[..])
        + size_of_val(&ds_run[..])
        + size_of_val(&ds_prev[..])
        + size_of_val(&naive_desc[..])) as u64;
    let v2_bytes = (size_of_val(&beliefs_v2[..])
        + size_of_val(&witness_rows[..])
        + size_of_val(&chunks_run)
        + size_of::<[u64; VENUES]>() + 2 * size_of::<[u64; 4]>() // source unions, member masks
        + ACTORS * size_of::<CitizenRumor4>()
        + size_of_val(&NEG_LOG2_DISBELIEF_LUT)
        + size_of_val(&root_tbl_run[..])) as u64;

    let invariant_ok =
        si_ok && zero_woozle_ok && perm_ok && withdraw_ok && desc_valid_before && desc_revoked_after && dist_ok;
    KernelReport {
        id: "W3",
        name: "gossip_icdp_si_v2",
        subsystem: "D23/D31",
        baseline_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(baseline_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: mix_u64(
            out_digest,
            fnv1a64(&[
                si_ok as u8,
                zero_woozle_ok as u8,
                perm_ok as u8,
                withdraw_ok as u8,
                dist_ok as u8,
            ]),
        ),
        invariant_ok,
        notes: format!(
            "SI={} ZeroWoozle={} AbelianPerm={} Withdraw={} O1Revoke4096={} DistAlias0={}",
            si_ok,
            zero_woozle_ok,
            perm_ok,
            withdraw_ok,
            desc_valid_before && desc_revoked_after,
            dist_ok
        ),
    }
}

// ============================================================================
// W4: D24/D25 Governor Wheel + CatchUpMonoid64 + ActiveNeedResidualPool + Hermite
// ============================================================================

/// Exact i128 division Hermite oracle (D24:L161).
pub fn hermite_logistic_q16_exact(x: i32) -> u32 {
    const D: i128 = 24_576;
    const DEN: i128 = 256 * D * D * D;
    const HALF: i128 = DEN >> 1;
    let abs_x = (x as i64).unsigned_abs();
    if abs_x >= 12 * 65_536 {
        return if x < 0 { 0 } else { 65_536 };
    }
    let seg = (abs_x / 24_576) as usize;
    let t = (abs_x - (seg as u64) * 24_576) as i128;
    let dt = D - t;
    let t2 = t * t;
    let dt2 = dt * dt;
    let p0 = HERMITE_P[seg] as i128;
    let p1 = HERMITE_P[seg + 1] as i128;
    let m0 = (HERMITE_M[seg] as i128) * 256;
    let m1 = (HERMITE_M[seg + 1] as i128) * 256;
    let num = p0 * (dt2 * (D + 2 * t))
        + m0 * (t * dt2)
        + p1 * (t2 * (3 * D - 2 * t))
        + m1 * (t2 * (t - D));
    let pos = ((num + HALF) / DEN) as u32;
    if x < 0 { 65_536 - pos } else { pos }
}

/// Verified 0-error zero-__divti3 Q16.16 Hermite using 27 * 2^47 reciprocal M_27 = 0x97B4_25EE.
#[inline(always)]
pub fn hermite_logistic_q16_fast(x: i32) -> u32 {
    const D: i128 = 24_576;
    let abs_x = (x as i64).unsigned_abs();
    if abs_x >= 12 * 65_536 {
        return if x < 0 { 0 } else { 65_536 };
    }
    let seg = (((abs_x >> 13) * 0x5555_5556u64) >> 32) as usize;
    let t = (abs_x - (seg as u64) * 24_576) as i128;
    let dt = D - t;
    let t2 = t * t;
    let dt2 = dt * dt;
    let p0 = HERMITE_P[seg] as i128;
    let p1 = HERMITE_P[seg + 1] as i128;
    let m0 = (HERMITE_M[seg] as i128) << 8;
    let m1 = (HERMITE_M[seg + 1] as i128) << 8;
    let num = p0 * (dt2 * (D + 2 * t))
        + m0 * (t * dt2)
        + p1 * (t2 * (3 * D - 2 * t))
        + m1 * (t2 * (t - D));
    let q0 = ((num + (27i128 << 46)) >> 47) as u64;
    let pos = ((q0 * HERMITE_M27) >> 36) as u32;
    if x < 0 { 65_536 - pos } else { pos }
}

/// One clock of the governor (D25): L0 holds the units of the current 64-unit block, L1 holds
/// later blocks. Both only nominate kernels; `kernel_min` decides whether a kernel is due.
#[derive(Clone, Copy)]
struct Wheel2 {
    l0: [u64; 64],
    l1: [u64; 64],
}

impl Wheel2 {
    const EMPTY: Self = Self { l0: [0; 64], l1: [0; 64] };

    #[inline(always)]
    fn nominate(&mut self, k: usize, now: u64, due: u64) {
        if due >> 6 == now >> 6 {
            self.l0[(due & 63) as usize] |= 1 << k;
        } else {
            self.l1[((due >> 6) & 63) as usize] |= 1 << k;
        }
    }

    /// Kernels that may be due at `now`. Call it once for every unit; after a jump scan the minima.
    #[inline(always)]
    fn nominees(&mut self, now: u64) -> u64 {
        std::mem::take(&mut self.l0[(now & 63) as usize]) | self.l1[((now >> 6) & 63) as usize]
    }

    #[inline(always)]
    fn retire(&mut self, k: usize, due: u64) {
        self.l0[(due & 63) as usize] &= !(1 << k);
        self.l1[((due >> 6) & 63) as usize] &= !(1 << k);
    }
}

#[repr(C, align(64))]
struct GovDirV2 {
    due_mask: u64,
    active_kernel_mask: u64,
    next_global_cross_u128: u128,
    /// 0 = tick clock, 1 = global calendar second. W4 drives the calendar wheel.
    wheels: [Wheel2; 2],
    last_sec: u64,
    kernel_min_sec: [u64; 40],
    kernel_causal_barrier_sec: [u64; 40],
    kernel_last_local_sec: [u64; 40],
    kernel_state: [i64; 40],
    kernel_rate: [i64; 40],
}

const _: () = assert!(size_of::<GovDirV2>() == 3_712);

// D25 calendar U, distinct from the actor subtick scale.
const UNITS_PER_SECOND: u128 = 60 * 65_536;

impl GovDirV2 {
    fn new() -> Self {
        Self {
            due_mask: 0,
            active_kernel_mask: (1u64 << 40) - 1,
            next_global_cross_u128: u128::MAX,
            wheels: [Wheel2::EMPTY; 2],
            last_sec: u64::MAX,
            kernel_min_sec: [u64::MAX; 40],
            kernel_causal_barrier_sec: [u64::MAX; 40],
            kernel_last_local_sec: [0; 40],
            kernel_state: [0; 40],
            kernel_rate: [0; 40],
        }
    }

    #[inline(always)]
    fn schedule(&mut self, k: usize, now_sec: u64, due_sec: u64) {
        // Replacing an overdue registration must remove its urgent bit.
        self.due_mask &= !(1u64 << k);
        self.wheels[1].retire(k, self.kernel_min_sec[k]);
        self.kernel_min_sec[k] = due_sec;
        if due_sec == u64::MAX { return; } // dormant sentinel
        if due_sec <= now_sec {
            self.due_mask |= 1u64 << k; // overdue registration
        } else {
            self.wheels[1].nominate(k, now_sec, due_sec);
        }
        let cross_u128 = u128::from(due_sec) * UNITS_PER_SECOND;
        if cross_u128 < self.next_global_cross_u128 {
            self.next_global_cross_u128 = cross_u128;
        }
    }

    /// Complete a linear segment under the old rate through its
    /// barrier. An already pending effect drains at the opening instant.
    /// Range-check both segments before publishing the new state.
    #[inline(always)]
    fn step_analytical_guarded(&mut self, k: usize, start_sec: u64, steps: u64) -> Option<(u64, u64)> {
        let target = start_sec.checked_add(steps)?;
        let barrier = self.kernel_causal_barrier_sec[k];
        let hit = barrier != u64::MAX && barrier <= target;
        let first = if hit { barrier.saturating_sub(start_sec) } else { steps };
        let integrate = |state: i64, rate: i64, len: u64| {
            i64::try_from(i128::from(state) + i128::from(rate) * i128::from(len)).ok()
        };
        let rate = self.kernel_rate[k];
        let mid = integrate(self.kernel_state[k], rate, first)?;
        let next_rate = if hit { (rate / 2).max(1) } else { rate };
        let state = integrate(mid, next_rate, steps - first)?;
        self.kernel_state[k] = state;
        if hit {
            self.kernel_rate[k] = next_rate;
            self.kernel_causal_barrier_sec[k] = u64::MAX;
        }
        Some((u64::from(first != 0) + u64::from(steps != first), u64::from(hit)))
    }

    fn tick_v2(&mut self, now_sec: u64, now_u128: u128, now_local_sec: u64) -> u64 {
        if now_u128 < self.next_global_cross_u128 && self.due_mask == 0 {
            return 1;
        }
        let mut work = 1u64;
        // The sentinel skips units in which nothing is due, so only a step inside one block can
        // use the nominations; any longer step checks all minima.
        let nominees = self.wheels[1].nominees(now_sec);
        let stepped = self.last_sec.checked_add(1) == Some(now_sec);
        let nominated = if stepped { nominees | self.due_mask } else { u64::MAX };
        let mut am = self.active_kernel_mask & nominated;
        work += u64::from(am.count_ones());
        self.last_sec = now_sec;
        let mut mask = 0u64;
        while am != 0 {
            let k = am.trailing_zeros() as usize;
            am &= am - 1;
            if self.kernel_min_sec[k] != u64::MAX && self.kernel_min_sec[k] <= now_sec {
                mask |= 1u64 << k;
            }
        }
        self.due_mask = 0;

        let mut m = mask;
        while m != 0 {
            let k = m.trailing_zeros() as usize;
            m &= m - 1;
            let last = self.kernel_last_local_sec[k];
            let dt = now_local_sec.checked_sub(last).expect("monotone local clock");
            let (ops, _) = self.step_analytical_guarded(k, last, dt).expect("funded analytical range");
            self.kernel_last_local_sec[k] = now_local_sec;
            work += ops;
            let period = 16 + ((k as u64) & 15) * 4;
            self.schedule(k, now_sec, now_sec.saturating_add(period));
        }
        let mut next_min = u64::MAX;
        let mut am = self.active_kernel_mask;
        work += u64::from(am.count_ones());
        while am != 0 {
            let k = am.trailing_zeros() as usize;
            am &= am - 1;
            next_min = next_min.min(self.kernel_min_sec[k]);
        }
        self.next_global_cross_u128 = if next_min == u64::MAX { u128::MAX } else { u128::from(next_min) * UNITS_PER_SECOND };
        work
    }
}

const ONE_X: u32 = 65_536;
const MAX_FLOW: u32 = 30 * ONE_X;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowError {
    MandatoryOverload,
    UnorderedCuts,
}

/// An indivisible set of WK0, WS1 and ring charges funded at the first
/// integral U containing its occurrence. A cut at zero includes urgent work.
/// The caller must project the complete immutable prefix, including fanout,
/// fallback and all mandatory continuations. No dispatch takes place here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowCut {
    pub at_u: u32,
    pub cost: [u32; 3],
}

/// Exact for a nonnegative separable linear tariff plus an ordered stream
/// of additional whole charges. Non-monotone producers need a separate
/// projection. This is a funding boundary, never an order for side effects.
pub fn admit_flow(
    requested: u32,
    linear: [u32; 3],
    mut remaining: [u32; 3],
    cuts: &[FlowCut],
) -> Result<u32, FlowError> {
    if cuts.windows(2).any(|w| w[0].at_u > w[1].at_u) {
        return Err(FlowError::UnorderedCuts);
    }
    // ceil(c * flow / 2^16) <= room iff c * flow <= room * 2^16.
    // The numerator fits u48. Do not narrow the quotient before capping.
    let limit = |r: [u32; 3], top: u32| {
        let mut bound = u64::from(top);
        for i in 0..3 {
            if linear[i] != 0 {
                bound = bound.min((u64::from(r[i]) << 16) / u64::from(linear[i]));
            }
        }
        bound as u32
    };
    let mut top = limit(remaining, requested.clamp(ONE_X, MAX_FLOW));
    for cut in cuts {
        if cut.at_u > top { break; }
        let fits = (0..3).all(|i| cut.cost[i] <= remaining[i]);
        if fits {
            for i in 0..3 { remaining[i] -= cut.cost[i]; }
            let next = limit(remaining, top);
            if next >= cut.at_u {
                top = next;
                continue;
            }
        }
        // Before this occurrence the old tariff still applies. The exact
        // predecessor is affordable, even if several cuts share a boundary.
        top = cut.at_u.saturating_sub(1);
        break;
    }
    if top < ONE_X { Err(FlowError::MandatoryOverload) } else { Ok(top) }
}

pub fn joint_activity_flow_q16(
    req_flow_q16: u32,
    wk0_cost_at_1x: u32,
    wk0_cap: u32,
    ws1_cost_at_1x: u32,
    ws1_cap: u32,
    ring_cost_at_1x: u32,
    ring_cap: u32,
) -> Result<u32, FlowError> {
    admit_flow(req_flow_q16, [wk0_cost_at_1x, ws1_cost_at_1x, ring_cost_at_1x],
        [wk0_cap, ws1_cap, ring_cap], &[])
}

/// Most exclusions one split takes. More of them go to a mask descriptor.
const COHORT_SPLIT_MAX: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CohortSplitError {
    /// The run still points at an exclusion mask, whose citizens are not in the list.
    HasMask,
    /// The list is empty, longer than three, not ascending, or leaves the run.
    BadExclusions,
    InvalidInterval,
    TicketOverflow,
}

/// Cuts a run at its `h` excluded citizens (1..=3, ascending) into at most `h + 1` runs without a
/// mask. The first run reuses the old descriptor, so at most `h` spare ones are needed.
pub fn split_cohort_run(
    run: CohortFlowRun24,
    excluded: &[u32],
) -> Result<([Option<CohortFlowRun24>; COHORT_SPLIT_MAX + 1], u32), CohortSplitError> {
    if run.exc_mask_idx != u16::MAX {
        return Err(CohortSplitError::HasMask);
    }
    let end = run.first_id as u64 + run.len as u64;
    if run.first_id == 0 || !(1..=1024).contains(&run.len) || end > u64::from(u32::MAX)
        || (run.first_id < 0x8000_0000 && end > 0x8000_0000)
        || (run.first_id >= 0x8000_0000 && run.first_id >> 15 != (end - 1) as u32 >> 15)
    {
        return Err(CohortSplitError::InvalidInterval);
    }
    if !(1..=COHORT_SPLIT_MAX).contains(&excluded.len())
        || excluded.windows(2).any(|w| w[0] >= w[1])
        || excluded[0] < run.first_id
        || excluded[excluded.len() - 1] as u64 >= end
    {
        return Err(CohortSplitError::BadExclusions);
    }
    let mut parts = [None; COHORT_SPLIT_MAX + 1];
    let mut runs = 0usize;
    let mut from = run.first_id as u64;
    for hole in excluded.iter().map(|&id| id as u64).chain([end]) {
        if hole > from {
            parts[runs] = Some(CohortFlowRun24 { first_id: from as u32, len: (hole - from) as u32, ..run });
            runs += 1;
        }
        from = hole + 1;
    }
    Ok((parts, runs as u32))
}

/// Carry the full issue order separately from the 24-byte range descriptor.
/// Reserve the entire original interval, including excluded individual tickets.
pub fn split_ticketed_run(
    run: CohortFlowRun24,
    first_ticket: u64,
    excluded: &[u32],
) -> Result<[Option<(CohortFlowRun24, u64)>; 4], CohortSplitError> {
    let (parts, _) = split_cohort_run(run, excluded)?;
    first_ticket.checked_add(u64::from(run.len - 1)).ok_or(CohortSplitError::TicketOverflow)?;
    Ok(parts.map(|part| part.map(|r| (r, first_ticket + u64::from(r.first_id - run.first_id)))))
}

/// Closed-form exact threshold crossing time `t_hit = now + ceil((q - thresh) / rate)`.
#[inline(always)]
pub fn compute_t_hit_sec(now_sec: u64, need_q8: u16, thresh_q8: u16, decay_rate_q8_per_sec: u16) -> u64 {
    if need_q8 <= thresh_q8 {
        return now_sec;
    }
    if decay_rate_q8_per_sec == 0 {
        return u64::MAX;
    }
    let gap = (need_q8 - thresh_q8) as u64;
    let r = decay_rate_q8_per_sec as u64;
    now_sec.saturating_add((gap + r - 1) / r)
}

/// Track 7 needs of D21, one byte each, in the order of `NeedKind` in the script API.
const NEED_LANES: [&str; 7] = ["hunger", "energy", "hygiene", "social", "comfort", "fun", "safety"];

#[repr(C)]
#[derive(Clone, Copy)]
struct NaiveCitizenAos40 {
    next_due_sec: u64,
    last_eval_sec: u64,
    id: u32,
    decay_rate: u16,
    thresh: u8,
    needs: [u8; NEED_LANES.len()],
    residuals: [u8; NEED_LANES.len()],
}

const _: () = assert!(size_of::<NaiveCitizenAos40>() == 40);

/// A due delta of 65,535 s or more. It says nothing about when the citizen is due.
const DUE_FAR: u16 = u16::MAX;

/// 400 blocks of 64 citizens with u16 due times relative to the block's anchor second
/// (`headers[b].last_eval_sec`). Each block keeps its exact u64 minimum, and a block is encoded anew
/// from the exact due times before its anchor is 65,535 s old.
#[repr(C, align(64))]
struct BlockMinWheel400 {
    block_min_due_sec: [u64; 400],
    headers: [CatchUpChunkHeader64; 400],
    citizen_due_delta_s: [u16; 400 * 64],
    l1_due_mask: [u64; 7],
}

impl BlockMinWheel400 {
    fn new(anchor: u64) -> Box<Self> {
        let header = CatchUpChunkHeader64 {
            last_eval_sec: anchor,
            next_crossing_sec: u64::MAX,
            active_lane_mask: u64::MAX,
            dirty_rate_mask: 0,
            mode_and_realm: 0,
            wheel_next: 0,
            wheel_prev: 0,
            lut_id: 0,
            crossing_hint: 0,
            _pad: [0; 21],
        };
        Box::new(Self {
            block_min_due_sec: [u64::MAX; 400],
            headers: [header; 400],
            citizen_due_delta_s: [DUE_FAR; 400 * 64],
            l1_due_mask: [0; 7],
        })
    }

    /// Encodes block `b` relative to `now` from the exact due times of its citizens.
    fn encode_block(&mut self, b: usize, now: u64, due_of: impl Fn(usize) -> u64) {
        let mut blk_min = u64::MAX;
        for idx in b * 64..b * 64 + 64 {
            let due = due_of(idx);
            self.citizen_due_delta_s[idx] = if due == u64::MAX { DUE_FAR }
                else { due.saturating_sub(now).min(DUE_FAR as u64) as u16 };
            blk_min = blk_min.min(due);
        }
        self.headers[b].last_eval_sec = now;
        self.headers[b].next_crossing_sec = blk_min;
        self.block_min_due_sec[b] = blk_min;
        let bit = 1u64 << (b & 63);
        let word = &mut self.l1_due_mask[b >> 6];
        if blk_min == u64::MAX { *word &= !bit; } else { *word |= bit; }
    }

    /// Encodes every block whose anchor is 65,535 s old, so that far entries become exact in time.
    fn refresh_anchors(&mut self, now: u64, due_of: impl Fn(usize) -> u64) {
        for b in 0..400 {
            if now - self.headers[b].last_eval_sec >= DUE_FAR as u64 {
                self.encode_block(b, now, &due_of);
            }
        }
    }

    /// Checks the blocks whose `block_min_due_sec <= now`, then each citizen's exact due time.
    /// A far entry is not due: `refresh_anchors` runs before one can be.
    #[inline(always)]
    fn visit_due(&self, now: u64, mut visit: impl FnMut(usize)) -> (u64, u64) {
        let mut due_cnt = 0u64;
        let mut work = 0u64;
        for word in 0..7usize {
            let mut m = self.l1_due_mask[word];
            work += 1;
            while m != 0 {
                let bit = m.trailing_zeros() as usize;
                m &= m - 1;
                let blk = (word << 6) + bit;
                work += 1;
                if blk < 400 && self.block_min_due_sec[blk] <= now {
                    let anchor = self.headers[blk].last_eval_sec;
                    assert!(now - anchor < DUE_FAR as u64, "refresh this block before dispatch");
                    let base = blk << 6;
                    for l in 0..64 {
                        work += 1;
                        let delta = self.citizen_due_delta_s[base + l];
                        if delta != DUE_FAR && anchor + delta as u64 <= now {
                            due_cnt += 1;
                            visit(base + l);
                        }
                    }
                }
            }
        }
        (due_cnt, work)
    }

    /// Fund a frozen ownership window before any writes. The sorted
    /// one-based u16 MC owner column also serves as the compact worklist.
    /// No modulo slot aliases. A changed schedule requires a new binding.
    fn reserve(&self, through: u64) -> Option<(DueWindow<'_>, u64)> {
        let mut owners = [0u16; 512];
        let mut free = owners.iter_mut();
        let (n, work) = self.visit_due(through, |idx| {
            if let Some(slot) = free.next() { *slot = (idx + 1) as u16; }
        });
        if n > owners.len() as u64 { return None; }
        Some((DueWindow { wheel: self, through, owners, len: n as usize }, work))
    }
}

/// A single immutable fixture window. Bind residuals in this exact owner
/// order at activation, never reinterpret old slots after a membership edit.
struct DueWindow<'a> {
    wheel: &'a BlockMinWheel400,
    through: u64,
    owners: [u16; 512],
    len: usize,
}

impl DueWindow<'_> {
    /// Fixed schedule and owners, no observation of intermediate residuals.
    /// Each owner contributes a suffix of ones to the per-second counts.
    /// Count suffix starts, prefix-sum once and apply the exact u8 carry
    /// per owner in one addition. Validate all anchors before any writes.
    fn carry_frozen<const N: usize>(
        &self, start: u64, pool: &mut [ActiveNeedResidual7; 512],
    ) -> Option<([u16; N], u64)> {
        let last = start.checked_add(u64::try_from(N.checked_sub(1)?).ok()?)?;
        if last > self.through { return None; }
        let mut counts = [0u16; N];
        let due = |owner: u16| {
            let i = usize::from(owner - 1);
            let anchor = self.wheel.headers[i >> 6].last_eval_sec;
            (anchor, anchor + u64::from(self.wheel.citizen_due_delta_s[i]))
        };
        for &owner in &self.owners[..self.len] {
            let (anchor, first) = due(owner);
            if anchor > start { return None; }
            if first <= last { counts[first.saturating_sub(start) as usize] += 1; }
        }
        for i in 1..N { counts[i] += counts[i - 1]; }
        for (&owner, slot) in self.owners[..self.len].iter().zip(pool) {
            let first = due(owner).1.max(start);
            if first <= last { slot.rem[0] = slot.rem[0].wrapping_add((last - first + 1) as u8); }
        }
        Some((counts, (2 * self.len + N) as u64))
    }

    fn carry(&self, now: u64, pool: &mut [ActiveNeedResidual7; 512]) -> (u64, u64) {
        assert!(now <= self.through);
        let mut count = 0;
        for (&owner, slot) in self.owners[..self.len].iter().zip(pool) {
            let i = usize::from(owner - 1);
            let anchor = self.wheel.headers[i >> 6].last_eval_sec;
            if anchor + u64::from(self.wheel.citizen_due_delta_s[i]) <= now {
                count += 1;
                slot.rem[0] = slot.rem[0].wrapping_add(1);
            }
        }
        (count, self.len as u64)
    }
}

pub fn bench_w4() -> KernelReport {
    let mut rng = SplitMix64::new(0xD240_0004_2026_0004);
    const BLOCKS: usize = 400;
    const CITIZENS: usize = BLOCKS * 64;

    // --- 4A: Verify Governor causal-barrier-guarded analytical jump vs tick-by-tick scalar oracle ---
    let mut gov_v2 = GovDirV2::new();
    let start_sec = 4_500_000_000u64; // > u32::MAX (proving ZERO 2.27-yr u32 wrap!)
    let mut scalar_state = [0i64; 40];
    let mut scalar_rate = [0i64; 40];
    let mut scalar_barrier = [u64::MAX; 40];
    for k in 0..40 {
        let rate = 10 + (k as i64) * 3;
        let bar = if k % 5 == 0 { start_sec + 42 } else { u64::MAX };
        gov_v2.kernel_rate[k] = rate;
        gov_v2.kernel_causal_barrier_sec[k] = bar;
        scalar_rate[k] = rate;
        scalar_barrier[k] = bar;
    }
    let mut gov_ok = true;
    for k in 0..40 {
        gov_v2.step_analytical_guarded(k, start_sec, 183).unwrap();
        for s in 0..183u64 {
            scalar_state[k] = scalar_state[k].wrapping_add(scalar_rate[k]);
            if start_sec + s + 1 == scalar_barrier[k] {
                scalar_rate[k] = (scalar_rate[k] / 2).max(1);
                scalar_barrier[k] = u64::MAX;
            }
        }
        if gov_v2.kernel_state[k] != scalar_state[k] || gov_v2.kernel_rate[k] != scalar_rate[k] {
            gov_ok = false;
        }
    }
    let flow_hi = joint_activity_flow_q16(30 * 65_536, 12, 48, 8, 64, 16, 64);
    let flow_1x = joint_activity_flow_q16(65_536, 48, 48, 64, 64, 64, 64);
    if flow_hi != Ok(4 * 65_536) || flow_1x != Ok(65_536) {
        gov_ok = false;
    }

    // --- 4B: BlockMinWheel with a different due time per citizen ---
    let mut naive_cits = vec![
        NaiveCitizenAos40 {
            next_due_sec: 0,
            last_eval_sec: start_sec,
            id: 0,
            decay_rate: 2,
            thresh: 40,
            needs: [200; 7],
            residuals: [0; 7],
        };
        CITIZENS
    ];
    let mut wheel = BlockMinWheel400::new(start_sec);
    for b in 0..BLOCKS {
        for l in 0..64 {
            let idx = b * 64 + l;
            // In every 64th block a third of the citizens is due within the 16 measured seconds.
            let delta_s: u16 = if (b % 64) == 0 && (l % 3) == 0 {
                ((b / 64 + l) % 16) as u16
            } else {
                3_600 + (rng.next_u32() as u16 & 4095)
            };
            let sched_due = start_sec + (delta_s as u64);
            let t_hit = compute_t_hit_sec(start_sec, 200u16 << 8, 40u16 << 8, 2);
            naive_cits[idx].id = (idx + 1) as u32;
            naive_cits[idx].next_due_sec = sched_due.min(t_hit);
        }
        wheel.encode_block(b, start_sec, |i| naive_cits[i].next_due_sec);
    }

    let mut residual_pool = [ActiveNeedResidual7 { rem: [0; 7] }; 512];
    for i in 0..512 {
        for c in 0..7 {
            residual_pool[i].rem[c] = ((i + c * 17) & 255) as u8;
        }
    }

    // The wheel counts the same due citizens as a scan of all 25,600, every second.
    let mut wheel_ok = true;
    let mut tmp_res = residual_pool;
    let (funded, _) = wheel.reserve(start_sec + 15).expect("fixture fits 512 owners");
    for t in 0..16u64 {
        let now = start_sec + t;
        let naive_due = naive_cits.iter().filter(|c| c.next_due_sec <= now).count() as u64;
        let (v2_due, _) = funded.carry(now, &mut tmp_res);
        if naive_due != v2_due {
            wheel_ok = false;
        }
    }

    // The same schedule 70,000 s later starts out as far entries.
    let far_due = |i: usize| naive_cits[i].next_due_sec + 70_000;
    let mut far_wheel = BlockMinWheel400::new(start_sec);
    for b in 0..BLOCKS {
        far_wheel.encode_block(b, start_sec, far_due);
    }
    for t in [65_534, 65_535, 70_007, 75_000] {
        let now = start_sec + t;
        far_wheel.refresh_anchors(now, far_due);
        let want = (0..CITIZENS).filter(|&i| far_due(i) <= now).count() as u64;
        wheel_ok &= far_wheel.visit_due(now, |_| {}).0 == want;
    }

    let run65 = CohortFlowRun24 {
        first_id: 64 * 1024,
        len: 1024,
        next_due_sec: start_sec + 600,
        exc_mask_idx: u16::MAX,
        rate_profile: 3,
        flags: 0,
    };
    let holes = [100, 511, 900].map(|i| run65.first_id + i);
    let (parts, split_runs) = split_cohort_run(run65, &holes).expect("three holes inside the run");
    let cohort_ok = split_runs == 4 && parts.map(|p| p.map_or(0, |r| r.len)) == [100, 410, 388, 123];

    let mut hermite_inputs = [0i32; 2048];
    let mut hermite_ok = true;
    for i in 0..2048 {
        let x = ((i as i32) - 1024) * 768;
        hermite_inputs[i] = x;
        if hermite_logistic_q16_fast(x) != hermite_logistic_q16_exact(x) {
            hermite_ok = false;
        }
    }

    // Timed arms start from the same state and include the same owner,
    // deadline, residual and Hermite outputs. The scalar scan uses the
    // residual field in its own 40-byte row, independent of window indexing.
    let mut base_work = 0u64;
    let mut base_states = [0i64; 40];
    let mut base_due = [start_sec; 40];
    let (baseline_us, baseline_digest) = measure_us(2, 4, || {
        base_states.fill(0);
        base_due.fill(start_sec);
        let mut acc = 0xD240_0004u64;
        let mut w = 0u64;
        for t in 0..16u64 {
            for k in 0..40 {
                w += 1;
                if base_due[k] <= start_sec + t {
                    base_states[k] += 183 * (13 + k as i64);
                    base_due[k] = start_sec + t + 16 + (k as u64 % 16) * 4;
                }
            }
        }
        for k in 0..40 {
            acc = mix_u64(mix_u64(acc, base_states[k] as u64), base_due[k]);
        }
        for t in 0..16u64 {
            let now = start_sec + t;
            let mut due_cnt = 0u64;
            let mut owner = 0usize;
            for c in &mut naive_cits {
                w += 1;
                if t == 0 && c.next_due_sec <= start_sec + 15 {
                    c.residuals = residual_pool[owner].rem;
                    owner += 1;
                }
                if c.next_due_sec <= now {
                    due_cnt += 1;
                    c.residuals[0] = c.residuals[0].wrapping_add(1);
                }
            }
            acc = mix_u64(acc, due_cnt);
        }
        for &x in &hermite_inputs {
            let y = hermite_logistic_q16_exact(x);
            w += 1;
            acc = mix_u64(acc, y as u64);
        }
        base_work = w;
        black_box_u64(acc)
    });

    let mut v2_work = 0u64;
    let mut gov_run = GovDirV2::new();
    let mut residual_run = residual_pool;
    let (v2_us, v2_digest) = measure_us(2, 4, || {
        // Every call starts from the same directory and residual pool.
        gov_run = GovDirV2::new();
        residual_run = residual_pool;
        let mut acc = 0xD240_0004u64;
        let mut w = 0u64;
        gov_run.next_global_cross_u128 = u128::from(start_sec) * UNITS_PER_SECOND;
        for k in 0..40 {
            gov_run.kernel_rate[k] = 13 + k as i64;
            gov_run.kernel_causal_barrier_sec[k] = u64::MAX;
            gov_run.kernel_last_local_sec[k] = start_sec;
            gov_run.schedule(k, start_sec, start_sec);
        }
        for t in 0..16u64 {
            let now = start_sec + t;
            w += gov_run.tick_v2(now, u128::from(now) * UNITS_PER_SECOND, start_sec + (t + 1) * 183);
        }
        for k in 0..40 {
            acc = mix_u64(mix_u64(acc, gov_run.kernel_state[k] as u64), gov_run.kernel_min_sec[k]);
        }
        let (window, preflight) = wheel.reserve(start_sec + 15).expect("admitted window");
        w += preflight;
        let (counts, bw) = window.carry_frozen::<16>(start_sec, &mut residual_run)
            .expect("frozen deadline window");
        w += bw;
        for n in counts { acc = mix_u64(acc, u64::from(n)); }
        for &x in &hermite_inputs {
            let y = hermite_logistic_q16_fast(x);
            w += 1;
            acc = mix_u64(acc, y as u64);
        }
        v2_work = w;
        black_box_u64(acc)
    });

    // All 40 kernels made one jump of 183 local seconds, are due again one period later, and every
    // citizen due in one of the 16 seconds has carried one unit for it.
    wheel_ok &= baseline_digest == v2_digest && residual_run == tmp_res;
    let mut out_digest = v2_digest;
    let mut n = 0;
    for c in &naive_cits {
        if c.next_due_sec <= start_sec + 15 {
            wheel_ok &= c.id == u32::from(funded.owners[n]) && c.residuals == residual_run[n].rem;
            out_digest = mix_u64(mix_u64(out_digest, u64::from(funded.owners[n])), fnv1a64(&residual_run[n].rem));
            n += 1;
        }
    }
    wheel_ok &= n == funded.len && residual_run[n..] == residual_pool[n..];
    for k in 0..40 {
        let (state, due) = (gov_run.kernel_state[k], gov_run.kernel_min_sec[k]);
        gov_ok &= state == base_states[k] && due == base_due[k];
    }

    // The baseline's kernel jumps read no table. Both arms read the Hermite tables.
    let hermite_tables = (size_of_val(&HERMITE_P) + size_of_val(&HERMITE_M)) as u64;
    let baseline_bytes = (size_of_val(&naive_cits[..]) + size_of_val(&base_due)
        + size_of_val(&base_states)) as u64 + hermite_tables;
    let v2_bytes = size_of::<BlockMinWheel400>() as u64
        + (CITIZENS * (4 + 2 + 1 + 7)) as u64 // id, decay, threshold, needs
        + size_of_val(&residual_pool) as u64 + size_of_val(&funded) as u64
        + size_of::<[u16; 16]>() as u64
        + size_of::<GovDirV2>() as u64
        + hermite_tables;

    let invariant_ok = gov_ok && wheel_ok && cohort_ok && hermite_ok;
    KernelReport {
        id: "W4",
        name: "governor_catchup_wheel_v2",
        subsystem: "D24/D25",
        baseline_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(baseline_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: mix_u64(
            out_digest,
            fnv1a64(&[gov_ok as u8, wheel_ok as u8, cohort_ok as u8, hermite_ok as u8]),
        ),
        invariant_ok,
        notes: format!(
            "Gov2Wheel+Barrier={} WheelExactDue={} Split(runs={})={} HermiteM27(0err)={} owners={}/512",
            gov_ok, wheel_ok, split_runs, cohort_ok, hermite_ok, n
        ),
    }
}

// ============================================================================
// Public Submodule Entry Point
// ============================================================================

pub fn run_all() -> Vec<KernelReport> {
    vec![bench_w1(), bench_w2(), bench_w3(), bench_w4()]
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_w1_to_w4_abi_struct_sizes_and_alignments() {
        assert_eq!(size_of::<CurveLut16>(), 64);
        assert_eq!(align_of::<CurveLut16>(), 64);
        assert_eq!(size_of::<ActorPolicyHot64>(), 64);
        assert_eq!(align_of::<ActorPolicyHot64>(), 64);
        assert_eq!(size_of::<Cg6StackScratch256>(), 256);
        assert_eq!(size_of::<State128>(), 16);
        assert_eq!(size_of::<DyadDelta16>(), 16);
        assert_eq!(size_of::<EpochChunkIndex64>(), 64);
        assert_eq!(size_of::<SfdbDecayLutV2>(), 384);
        assert_eq!(size_of::<TemplateEpisode8>(), 8);
        assert_eq!(size_of::<ResidentMemory1536>(), 1536);
        assert_eq!(size_of::<GossipChunkSoA64>(), 1088);
        assert_eq!(size_of::<AbelianBelief16>(), 16);
        assert_eq!(size_of::<CitizenRumor4>(), 4);
        assert_eq!(size_of::<CatchUpChunkHeader64>(), 64);
        assert_eq!(size_of::<ActiveNeedResidual7>(), 7);
        assert_eq!(size_of::<CohortFlowRun24>(), 24);
    }

    #[test]
    fn test_w1_iaus_multitick_partial_dirty_pruned_recovery_and_rounding() {
        // Symmetric +1024 rounding on negative slope (BUG-CS-23).
        let neg_curve = CurveLut16 { base: [32_000; 16], delta: [-2048; 16] };
        assert_eq!(eval_curve_lut16(&neg_curve, 1024), 30_976);
        let pos_curve = CurveLut16 { base: [10_000; 16], delta: [2048; 16] };
        assert_eq!(eval_curve_lut16(&pos_curve, 1) - 10_000, 1);

        // Multi-tick partial-dirty oracle parity: explicitly drops winner's sensor so a previously
        // pruned action MUST recover and become the new winner!
        let mut luts = [CurveLut16 { base: [0; 16], delta: [0; 16] }; 16];
        for i in 0..16 {
            luts[i] = build_curve_lut16((i & 3) as u8, 28_000);
        }
        let mut defs = [ActionDefV2 { curve_idx: [0; 6], sensor_idx: [0; 6] }; 16];
        let mut cue_map = [0u16; W1_SENSORS];
        for a in 0..16 {
            for c in 0..6 {
                // Action `a` owns dedicated sensor `a` + shared sensor `16 + c`
                let s = if c == 0 { a as u8 } else { (16 + ((a + c) & 15)) as u8 };
                defs[a].sensor_idx[c] = s;
                defs[a].curve_idx[c] = 0; // Increasing quadratic curve
                cue_map[s as usize] |= 1u16 << a;
            }
        }
        let inv_tbl = build_inv_comp_floor_c6();
        let mut sens = [24_000u16; W1_SENSORS];
        sens[0] = 32_000; // Action 0 wins initially with high score, pruning other actions!
        sens[5] = 28_000; // Action 5 is second-best (will be pruned against action 0 if lower early!)
        let mut hot = ActorPolicyHot64 {
            dirty_channels_pending: 0xFFFF_FFFF,
            ws1_venue_dirty_bit: 0,
            action_scores: [0; 16],
            winning_action: 0,
            cadence_phase: 0,
            pruned_mask: 0,
            reflex_epoch: 0,
            ambient_wake_epoch: 0,
            need_due_mask: 0,
            actor_rank: 0,
            pruned_ceiling: 0,
            _pad: [0; 4],
        };
        let (a0, s0, _) = iaus_eval_actor_v2(&mut hot, &sens, &defs, &luts, &cue_map, &inv_tbl, true);
        assert_eq!((a0, s0), iaus_eval_actor_oracle(&sens, &defs, &luts));
        assert_eq!(a0, 0);

        // Now drop ONLY sensor 0 (only action 0 is dirty; actions 1..15 are clean, including pruned ones!).
        sens[0] = 100;
        hot.dirty_channels_pending |= 1u32 << 0;
        let (a1, s1, _) = iaus_eval_actor_v2(&mut hot, &sens, &defs, &luts, &cue_map, &inv_tbl, false);
        assert_eq!((a1, s1), iaus_eval_actor_oracle(&sens, &defs, &luts));
        assert_eq!(a1, 5); // Previously pruned action 5 cleanly recovered and won!

        // Random multi-tick fuzzing across 64 actors x 20 partial-dirty ticks -> 0 divergences!
        let mut rng = SplitMix64::new(0x5555_AAAA);
        for _ in 0..64 {
            for s in 0..W1_SENSORS {
                sens[s] = (rng.next_u32() & 0x7FFF) as u16;
            }
            hot.dirty_channels_pending = 0xFFFF_FFFF;
            hot.pruned_mask = 0;
            hot.pruned_ceiling = 0;
            let (av, sv, _) = iaus_eval_actor_v2(&mut hot, &sens, &defs, &luts, &cue_map, &inv_tbl, true);
            assert_eq!((av, sv), iaus_eval_actor_oracle(&sens, &defs, &luts));
            for _t in 0..20 {
                let s_mut = (rng.next_u32() & 31) as usize;
                sens[s_mut] = (rng.next_u32() & 0x7FFF) as u16;
                hot.dirty_channels_pending |= 1u32 << s_mut;
                let (av, sv, _) = iaus_eval_actor_v2(&mut hot, &sens, &defs, &luts, &cue_map, &inv_tbl, false);
                assert_eq!((av, sv), iaus_eval_actor_oracle(&sens, &defs, &luts));
            }
        }
    }

    #[test]
    fn test_w1_iaus_prefix_certificates_cover_the_whole_integer_grid() {
        let inv = build_inv_comp_floor_c6();
        let mut previous = 0;
        for raw in 0..=32_768 {
            let score = iaus_compensate_q15(raw, 6);
            assert!(score >= previous);
            assert_eq!(score == 32_768, raw == 32_768);
            if score < 32_768 {
                assert!(inv[(score >> 7) as usize] <= raw);
            }
            previous = score;
        }
        let mut identity = CurveLut16 {
            base: std::array::from_fn(|i| (i * 2048) as i16),
            delta: [2048; 16],
        };
        identity.delta[15] = 2047; // max cooked knot 32767
        let luts = [identity; 16];
        let defs = std::array::from_fn(|i| ActionDefV2 {
            curve_idx: [0; 6], sensor_idx: [i as u8, 31, 31, 31, 31, 31],
        });
        let mut cue = [0u16; 32];
        for (i, mask) in cue[..16].iter_mut().enumerate() { *mask = 1 << i; }
        cue[31] = u16::MAX;
        let mut hot = ActorPolicyHot64 {
            dirty_channels_pending: u32::MAX, ws1_venue_dirty_bit: 0, action_scores: [0; 16],
            winning_action: 0, cadence_phase: 0, pruned_mask: 0, reflex_epoch: 0,
            ambient_wake_epoch: 0, need_due_mask: 0, actor_rank: 0, pruned_ceiling: 0, _pad: [0; 4],
        };
        let mut sensors = [100; 32];
        sensors[5] = 20_000;
        sensors[31] = 32_768;
        // Fifteen initial losers. A small decline wakes none, a larger one wakes
        // just #5, then #0 recovers the tie. Four irrelevant cues do no curve work.
        for (value, pending, winner, work) in [
            (32_000, u32::MAX, 0, 21), (30_000, 1, 0, 6), (18_000, 1, 5, 12),
            (20_000, 1, 0, 6), (20_000, 15 << 16, 0, 0),
        ] {
            sensors[0] = value;
            hot.dirty_channels_pending = pending;
            let (a, sc, n) = iaus_eval_actor_v2(&mut hot, &sensors, &defs, &luts, &cue, &inv, false);
            assert_eq!((a, sc), iaus_eval_actor_oracle(&sensors, &defs, &luts));
            assert_eq!((a, n), (winner, work));
            assert_eq!(hot.pruned_mask & (1 << a), 0);
            assert!((0..16).all(|i| hot.pruned_mask & (1 << i) == 0
                || hot.action_scores[i] <= hot.pruned_ceiling));
        }
    }

    #[test]
    fn test_w1_cg6_128_input_obs_clamp_and_zero_ulp_oracle_parity() {
        assert_eq!(cg6_clamp_obs(-128), -31);
        assert_eq!(cg6_clamp_obs(-32), -31);
        assert_eq!(cg6_clamp_obs(127), 31);
        assert_eq!(cg6_clamp_obs(15), 15);

        let mut rng = SplitMix64::new(0xC606_BEEF);
        let mut trunk = Cg6TrunkV2 {
            w1_blocks: [[[0i8; 16]; 8]; 8],
            w2_vals: [[0i8; 16]; 64],
            w2_idx: [0u8; 16],
            w3_head: [[0i8; 32]; 32],
        };
        for blk in 0..8 {
            for o in 0..8 {
                for k in 0..16 {
                    trunk.w1_blocks[blk][o][k] = ((rng.next_u32() & 31) as i32 - 16) as i8;
                }
            }
        }
        for t in 0..16 {
            trunk.w2_idx[t] = (t * 3) as u8;
        }
        for o in 0..64 {
            for t in 0..16 {
                trunk.w2_vals[o][t] = ((rng.next_u32() & 31) as i32 - 16) as i8;
            }
        }
        for o in 0..32 {
            for k in 0..32 {
                trunk.w3_head[o][k] = ((rng.next_u32() & 31) as i32 - 16) as i8;
            }
        }
        let mut pkt = [[0i8; 128]; 64];
        for a in 0..64 {
            for k in 0..128 {
                pkt[a][k] = if a == 0 {
                    -128
                } else if a == 1 {
                    127
                } else {
                    (((a % 7) * 5 + k) as i32 - 64) as i8
                };
            }
        }
        let mut out = [[0i16; 32]; 64];
        cg6_eval_packet_v2(&trunk, &pkt, &mut out);
        for a in 0..64 {
            assert_eq!(out[a], cg6_eval_single_i64_oracle(&trunk, &pkt[a]));
        }
    }

    #[test]
    fn test_w1_sf4_radix_ties_wide_span_and_mod256_actor_fallback() {
        let mut id_tbl = [u64::MAX; 256];
        let mut rank_tbl = [0u16; 256];
        for i in 0..256u32 {
            id_tbl[i as usize] = i as u64;
            rank_tbl[i as usize] = i as u16;
        }
        // 1. 5 candidates sharing IDENTICAL (prio, fifo_ticket, actor_id) -> tests tie_ord:1 fix!
        let mut cands = Vec::new();
        for slot in 0..5u16 {
            cands.push(Sf4Candidate {
                prio: 1,
                fifo_ticket: 1_000,
                actor_id: 42,
                prod: (4 - slot) as u8,
                seq: (slot * 7) as u8,
                slot,
            });
        }
        // 2. Wide ticket span (>= 1024) + mod-256 colliding actor_ids (42 vs 42+256 vs 42+512) -> exact fallback!
        cands.push(Sf4Candidate { prio: 2, fifo_ticket: 1_000 + 5_000, actor_id: 42 + 512, prod: 1, seq: 1, slot: 5 });
        cands.push(Sf4Candidate { prio: 2, fifo_ticket: 1_000 + 2_000, actor_id: 42 + 256, prod: 1, seq: 1, slot: 6 });
        cands.push(Sf4Candidate { prio: 2, fifo_ticket: 1_000 + 2_000, actor_id: 42, prod: 1, seq: 1, slot: 7 });
        cands.push(Sf4Candidate { prio: 2, fifo_ticket: 1_000 + 9_999, actor_id: 42 + 256, prod: 0, seq: 0, slot: 8 });

        // 3. Equal up to `prod`, one value past the 4-bit key field: 16 must not read as 0.
        cands.push(Sf4Candidate { prio: 3, fifo_ticket: 1_000, actor_id: 7, prod: 16, seq: 0, slot: 9 });
        cands.push(Sf4Candidate { prio: 3, fifo_ticket: 1_000, actor_id: 7, prod: 1, seq: 0, slot: 10 });

        let mut naive_out = Vec::new();
        sf4_sort_naive(&cands, &mut naive_out);
        assert_eq!(naive_out[9..], [10, 9]);
        let mut ba = [(0u32, 0u16); 1024];
        let mut bb = [(0u32, 0u16); 1024];
        let mut v2_out = [0u16; 1024];
        let (n, _) = sf4_sort_v2(&cands, &id_tbl, &rank_tbl, 1_000, &mut ba, &mut bb, &mut v2_out);
        assert_eq!(n, cands.len());
        assert_eq!(naive_out.as_slice(), &v2_out[..n]);
    }

    #[test]
    fn test_w1_sf4_full_ids_and_untrusted_rank_or_gather_order() {
        let mut ids = [u64::MAX; 256];
        ids[2] = 2;
        ids[1] = (1 << 32) | 1;
        let mut ranks = [0; 256];
        ranks[1] = 1;
        let mut phase: [Sf4Candidate; 8] = std::array::from_fn(|i| Sf4Candidate {
            prio: 0, fifo_ticket: u64::MAX, actor_id: ids[1 + i % 2], prod: 3, seq: 7,
            slot: i as u16,
        });
        let (mut a, mut b, mut out) = ([(0, 0); 1024], [(0, 0); 1024], [0; 1024]);
        for (r1, r2, rotate) in [(1, 0, 0), (1, 1, 0), (0, 1, 0), (512, 1, 0), (1, 0, 3)] {
            ranks[1] = r1;
            ranks[2] = r2;
            phase.rotate_left(rotate);
            let (n, _) = sf4_sort_v2(&phase, &ids, &ranks, u64::MAX, &mut a, &mut b, &mut out);
            assert_eq!(out[..n], [1, 3, 5, 7, 0, 2, 4, 6]);
        }
    }

    #[test]
    fn test_w1_goap_eff_del_negative_goal_and_pre_neg_parity() {
        let ops = build_w1_goap_ops();
        // Positive depth-4 goal: fed
        let (c_ref, ..) = goap_plan_naive_hashmap(State128([0, 0]), State128([1 << 7, 0]), State128([0, 0]), &ops);
        let v2_cost = |s: State128, gp: State128, gn: State128| match goap_plan_v2(s, gp, gn, &ops).0 {
            GoapOutcome::Plan(p) => Some(p.cost),
            _ => None,
        };
        let c_v2 = v2_cost(State128([0, 0]), State128([1 << 7, 0]), State128([0, 0]));
        assert_eq!(c_ref, Some(9));
        assert_eq!(c_v2, c_ref);

        // Negative goal (`goal_neg = bit 10` cleared ONLY via `eff_del` in `clear_rubble`)!
        let start_blocked = State128([(1 << 2) | (1 << 10), 0]);
        let (n_ref, ..) = goap_plan_naive_hashmap(start_blocked, State128([0, 0]), State128([1 << 10, 0]), &ops);
        let n_v2 = v2_cost(start_blocked, State128([0, 0]), State128([1 << 10, 0]));
        assert_eq!(n_ref, Some(5)); // borrow_tool(3) + clear_rubble(2) = 5
        assert_eq!(n_v2, n_ref);

        // Positive goal requiring `pre_neg` cleared via `eff_del` first (`repair_bridge` requires !bit 10)!
        let start_rubble_wood = State128([(1 << 0) | (1 << 2) | (1 << 10), 0]);
        let (b_ref, ..) = goap_plan_naive_hashmap(start_rubble_wood, State128([1 << 5, 0]), State128([0, 0]), &ops);
        let b_v2 = v2_cost(start_rubble_wood, State128([1 << 5, 0]), State128([0, 0]));
        assert_eq!(b_ref, Some(8)); // borrow_tool(3) + clear_rubble(2) + repair_bridge(3) = 8
        assert_eq!(b_v2, b_ref);
    }

    #[test]
    fn test_w1_goap_matches_the_exhaustive_depth_4_search() {
        // 12 facts, 16 operators with several effects each. The oracle keeps the cheapest cost of
        // every state per depth, so it covers all 16^4 operator sequences.
        // Frozen from this suite before the signed-cone and canonical tie changes.
        // Bit k is set iff the old 32-expansion search truncated case k. A lower
        // aggregate count alone could conceal a regression on a previously solved case.
        const OLD_TRUNCATED: [u64; 63] = [
            0x0010000200600040, 0x0010100100044000, 0x0310400004040005, 0x0100004010070430,
            0x4011410000080000, 0x0040101140014000, 0x0000110051100000, 0x0400000405100440,
            0x0040404000004005, 0x1001010044200094, 0x0010000510004214, 0x0010401010400000,
            0x0401101000000108, 0x4400410000050001, 0x1415000010681001, 0x0141050004100000,
            0x4010500001000400, 0x044a004000100400, 0x0004040000202054, 0x0110010000100444,
            0x2001000011004054, 0x0004040000044000, 0x0401040100501071, 0x4040005100100010,
            0xa500010511010103, 0x5000051050001500, 0x0101040180410010, 0x1141504050000040,
            0x0100441004150100, 0x4414040510001404, 0x1044012100040100, 0x0010840110301011,
            0x4010050008440000, 0x00014000145c0015, 0x0500000000404414, 0x0000001400011080,
            0x0040040445100000, 0x4014100080400440, 0x8050000140054800, 0x0003000001004405,
            0x4544544510051001, 0x1001041800004900, 0x0000051510011541, 0x00016010410144d8,
            0x0402205144141540, 0xd0104000111001d0, 0x4441009045404511, 0x004c000010005110,
            0x0000044105054001, 0x1000010040100100, 0x2405500104000500, 0x0001840440000011,
            0x0000414400200105, 0x0100004001000400, 0x400000401c514150, 0x000200011010001c,
            0x0004401001010005, 0x0011140400054200, 0x1100019440440500, 0x0524100500050100,
            0x00005e0100014000, 0x4018e04440010010, 0x0000000004400201,
        ];
        assert_eq!(OLD_TRUNCATED.iter().map(|m| m.count_ones()).sum::<u32>(), 529);
        let mut rng = SplitMix64::new(0x4A11_0012);
        let (mut solved, mut none, mut truncated) = (0u32, 0u32, 0u32);
        for case in 0..4_000 {
            let mut bits = |n: u32| (0..n).fold(0u64, |m, _| m | 1u64 << (rng.next_u32() % 12));
            let ops: Vec<GoapOp128> = (0..16u16)
                .map(|id| {
                    let (pre_pos, add, del) = (bits(1 + case % 2), bits(3), bits(1));
                    GoapOp128 {
                        pre_pos: State128([pre_pos, 0]),
                        pre_neg: State128([bits(1) & !pre_pos, 0]),
                        eff_add: State128([add, 0]),
                        eff_del: State128([del & !add, 0]),
                        cost: 1 + (bits(4) % 9) as u16,
                        id: 100 + id,
                    }
                })
                .collect();
            let start = State128([bits(4), 0]);
            let gp = State128([bits(3), 0]);
            let gn = State128([bits(1) & !gp.0[0], 0]);
            let mut layer = HashMap::from([(start, (0u32, [0u16; GOAP_MAX_DEPTH]))]);
            let mut want = None;
            for depth in 0..=GOAP_MAX_DEPTH {
                let goal = layer.iter().filter(|(s, _)| state_satisfies(**s, gp, gn))
                    .map(|(_, &(cost, path))| (cost, depth as u8, path)).min();
                want = [want, goal].into_iter().flatten().min();
                if depth == GOAP_MAX_DEPTH {
                    break;
                }
                let mut deeper = HashMap::new();
                for (&s, &(c, path)) in &layer {
                    for op in ops.iter().filter(|o| state_satisfies(s, o.pre_pos, o.pre_neg)) {
                        let mut next = path;
                        next[depth] = op.id;
                        let candidate = (c + op.cost as u32, next);
                        let best = deeper.entry(apply_op(s, op)).or_insert(candidate);
                        *best = (*best).min(candidate);
                    }
                }
                layer = deeper;
            }
            assert_eq!(goap_plan_naive_hashmap(start, gp, gn, &ops).0, want.map(|p| p.0), "reference, case {case}");
            match goap_plan_v2(start, gp, gn, &ops).0 {
                GoapOutcome::Plan(p) => {
                    assert_eq!(Some((p.cost, p.len, p.op_ids)), want, "case {case}");
                    // The returned operators are legal in order, reach the goal and cost the same.
                    let (mut s, mut cost) = (start, 0);
                    for &id in &p.op_ids[..p.len as usize] {
                        let op = &ops[id as usize - 100];
                        assert!(state_satisfies(s, op.pre_pos, op.pre_neg));
                        s = apply_op(s, op);
                        cost += op.cost as u32;
                    }
                    assert!(state_satisfies(s, gp, gn) && cost == p.cost);
                    solved += 1;
                }
                GoapOutcome::NoPlan => {
                    assert_eq!(want, None, "case {case}");
                    none += 1;
                }
                GoapOutcome::Truncated => {
                    assert_ne!(OLD_TRUNCATED[case as usize / 64] >> (case % 64) & 1, 0, "case {case}");
                    truncated += 1;
                }
            }
        }
        println!("solved {solved}, no plan {none}, truncated {truncated}");
        assert!(solved >= 1_790 && none >= 1_996 && truncated <= 214);
    }

    #[test]
    fn test_w1_goap_large_costs_disconnected_actions_and_canonical_ties() {
        let zero = State128([0, 0]);
        let goal = State128([0, 1 << 63]);
        let op = |id, pre, add, cost| GoapOp128 {
            pre_pos: State128([0, pre]), pre_neg: zero, eff_add: State128([0, add]),
            eff_del: zero, cost, id,
        };
        let mut ops = vec![
            op(1, 0, 1, 40_000), op(2, 1, 1 << 63, 40_000),
            op(9, 0, 2, 35_000), op(8, 2, 1 << 63, 35_000),
            op(7, 0, 2, 35_000), op(6, 2, 1 << 63, 35_000),
        ];
        let plan = GoapPlan { cost: 70_000, len: 2, op_ids: [7, 6, 0, 0] };
        for i in 0..6 {
            ops.rotate_left(i);
            assert_eq!(goap_plan_v2(zero, goal, zero, &ops).0, GoapOutcome::Plan(plan));
        }
        // Over 32 dirt-cheap states, each a precondition of a disconnected operator.
        // The old union of all preconditions flooded the ring before either route.
        for i in 0..40 {
            ops.push(op(100 + i, 0, 4 << i, 0));
            ops.push(op(200 + i, 4 << i, 1 << 50, 0));
        }
        assert_eq!(goap_plan_v2(zero, goal, zero, &ops).0, GoapOutcome::Plan(plan));
        let chain = [op(4, 0, 1, u16::MAX), op(3, 1, 2, u16::MAX), op(2, 2, 4, u16::MAX),
            op(1, 4, 1 << 63, u16::MAX)];
        let max_plan = GoapPlan { cost: 262_140, len: 4, op_ids: [4, 3, 2, 1] };
        assert_eq!(goap_plan_v2(zero, goal, zero, &chain).0, GoapOutcome::Plan(max_plan));
    }

    #[test]
    fn test_w1_goap_heuristic_with_multi_bit_operators_and_a_full_ring() {
        let op = |id: u16, pre: u64, add: u64, cost: u16| GoapOp128 {
            pre_pos: State128([pre, 0]),
            pre_neg: State128([0, 0]),
            eff_add: State128([add, 0]),
            eff_del: State128([0, 0]),
            cost,
            id,
        };
        let zero = State128([0, 0]);
        // One operator of cost 3 sets all four goal bits. Counting the missing bits (4) would put
        // it behind the single-bit route.
        let ops = [op(0, 0, 0b0011, 2), op(1, 0, 0b1100, 2), op(2, 0, 0b1111, 3)];
        let plan = GoapPlan { cost: 3, len: 1, op_ids: [2, 0, 0, 0] };
        assert_eq!(goap_plan_v2(zero, State128([0b1111, 0]), zero, &ops).0, GoapOutcome::Plan(plan));
        // 40 equal operators fill the ring; the one that leads on comes last.
        let mut wide: Vec<GoapOp128> = (0..40).map(|i| op(i, 0, 1 << i, 1)).collect();
        wide.push(op(40, (1 << 40) - 1, 1 << 50, 1));
        assert_eq!(goap_plan_v2(zero, State128([1 << 50, 0]), zero, &wide).0, GoapOutcome::Truncated);
        // An already satisfied goal is an empty plan, an unreachable one is no plan.
        let empty = GoapPlan { cost: 0, len: 0, op_ids: [0; 4] };
        assert_eq!(goap_plan_v2(zero, zero, zero, &ops).0, GoapOutcome::Plan(empty));
        assert_eq!(goap_plan_v2(zero, State128([1 << 60, 0]), zero, &ops).0, GoapOutcome::NoPlan);
    }

    #[test]
    fn test_w2_cif_windowed_pool_thrash_vs_dyad_delta16_pinned() {
        assert_eq!(legacy_windowed_pool_hit_rate_pct(256, 64, 60), 0.0);
        assert_eq!(32_768 / size_of::<DyadDelta16>(), 256 * 8);
    }

    /// 64 rules with random weights in -3..=3; `mask_of(i)` gives (required, forbidden).
    fn cif_rules(rng: &mut SplitMix64, mask_of: impl Fn(usize, &mut SplitMix64) -> (u64, u64)) -> [CifRule; 64] {
        std::array::from_fn(|i| {
            let (req_mask, forbid_mask) = mask_of(i, rng);
            CifRule { req_mask, forbid_mask, weights: std::array::from_fn(|_| (rng.next_u32() % 7) as i8 - 3) }
        })
    }

    #[test]
    fn test_w2_cif_partial_sums_match_the_oracle_with_mixed_group_rules() {
        let mut rng = SplitMix64::new(0xD11_013);
        for round in 0..40 {
            // Two required bits and one forbidden bit anywhere, or inside one group.
            let rules = cif_rules(&mut rng, |i, rng| {
                let (lo, n) = if i % 4 == 0 { (0, 64) } else { [(0, 24), (24, 24), (48, 16)][i % 3] };
                let mut bit = || 1u64 << (lo + rng.next_u32() % n);
                (bit() | bit(), bit())
            });
            let p = CifPack::load(rules).unwrap();
            assert_eq!(p.init_rules | p.targ_rules | p.dyad_rules | p.mixed_rules, u64::MAX);
            assert!(p.mixed_rules.count_ones() >= 8);
            let (_, acc) = p.eval_dyad(0);
            let mut pinned = DyadDelta16 { target_and_ctx: 7 << 16, active_dyad_mask: p.eval_dyad(0).0, dyad_acc: acc };
            for _ in 0..200 {
                let (ic, tc) = (rng.next_u32() & 0xFF_FFFF, rng.next_u32() & 0xFF_FFFF);
                let dc = rng.next_u32() as u16;
                p.update_dyad(&mut pinned, dc);
                assert_eq!(p.eval_dyad(dc), (pinned.active_dyad_mask, pinned.dyad_acc));
                assert_eq!(pinned.target_and_ctx, 7 << 16 | dc as u32);
                let parts = [
                    cif_sum_rules(&p.rules, p.init_rules, cif_full_ctx(ic, 0, 0)),
                    cif_sum_rules(&p.rules, p.targ_rules, cif_full_ctx(0, tc, 0)),
                    pinned.dyad_acc.map(i16::from),
                    cif_sum_rules(&p.rules, p.mixed_rules, cif_full_ctx(ic, tc, dc)),
                ];
                assert_eq!(p.unary(ic, p.init_rules).0, parts[0]);
                assert_eq!(p.unary(tc, p.targ_rules).0, parts[1]);
                let total: [i16; 8] = std::array::from_fn(|c| parts.iter().map(|x| x[c]).sum());
                assert_eq!(total, cif_eval_pair_oracle(&p.rules, ic, tc, dc), "round {round}");
            }
        }
    }

    #[test]
    fn test_w2_cif_load_refuses_dyadic_weights_past_i8() {
        let dyad = |w: i8| CifRule { req_mask: 1 << 50, forbid_mask: 0, weights: [0, 0, 0, w, 0, 0, 0, 0] };
        let mut rules = [CifRule { req_mask: 1, forbid_mask: 0, weights: [127; 8] }; 64];
        (rules[36], rules[50], rules[63]) = (dyad(100), dyad(20), dyad(7));
        let p = CifPack::load(rules).unwrap();
        assert_eq!(p.eval_dyad(1 << 2).1[3], 127);
        // Mixed signs count by magnitude: +100 and -28 could meet as 100 or as -28.
        rules[63] = dyad(-8);
        let too_wide = Err(DyadWeightsTooWide { column: 3, sum: 128 });
        assert_eq!(CifPack::load(rules).map(|_| ()), too_wide);
    }

    #[test]
    fn test_w2_single_group_masks_match_full_predicates_at_signed_extremes() {
        let mut rules = [CifRule { req_mask: 0, forbid_mask: 0, weights: [i8::MIN; 8] }; 64];
        let all = CifPack::load(rules).unwrap();
        assert_eq!(all.unary(0, all.init_rules).0, [-8192; 8]);
        for (i, r) in rules.iter_mut().enumerate() {
            let bit = 1u64 << i;
            r.req_mask = bit;
            r.forbid_mask = if i % 5 == 0 { bit } else { 0 }; // contradictory predicate
            r.weights = if i >= 48 { [-7; 8] } else { [127; 8] };
        }
        let pack = CifPack::load(rules).unwrap();
        for ctx in [0, 1, u64::MAX, 0xA5A5_CCCC_DEAD_BEEF].into_iter().chain((0..64).map(|i| 1u64 << i)) {
            let mut want = 0u64;
            for (i, r) in rules.iter().enumerate() {
                if cif_fires(r, ctx) { want |= 1 << i; }
            }
            let ic = ctx as u32;
            let tc = (ctx >> 24) as u32;
            let dc = (ctx >> 48) as u16;
            let got = pack.active::<12>(ic, pack.init_rules)
                | pack.active::<12>(tc, pack.targ_rules)
                | ((pack.eval_dyad(dc).0 as u64) << CIF_DYAD_BASE);
            assert_eq!(got, want);
            assert_eq!(pack.unary(ic, pack.init_rules).0, cif_sum_rules(&rules, pack.init_rules, ctx));
            assert_eq!(pack.unary(tc, pack.targ_rules).0, cif_sum_rules(&rules, pack.targ_rules, ctx));
        }
    }

    #[test]
    fn test_w2_decay_wide_elapsed_steps_never_wrap_back_to_fresh() {
        // The full product after shifting may still be 72 bits wide.
        for k in 1..=7 {
            let dt = 1u64 << (64 - k);
            let rate = 1u32 << (24 + k);
            assert_eq!(sfdb_decay_factor_q16(dt, rate), 0);
            assert_eq!(sfdb_barrett_threshold_cut(1, dt, rate), i32::MAX);
        }
        assert_eq!(sfdb_decay_factor_q16(u64::MAX, u32::MAX), 0);
        assert_eq!(sfdb_decay_factor_q16(u64::MAX, 0), 65_536);
    }

    #[test]
    fn test_w2_transposed_recall_matches_every_answer_through_wrap_and_rebase() {
        let (mut mem, mut idx) = (ResidentMemory1536::new(), EpochChunkIndex64::EMPTY);
        let mut rng = SplitMix64::new(0xB47C_0230);
        let mut ranks = [u32::MAX; 32];
        let mut day = 0;
        for step in 0..=512 {
            if step > 0 {
                day += if step % 43 == 0 { 600 } else { rng.next_u32() & 15 };
                let ep = EpisodeIn {
                    template: rng.next_u32() as u16 & 1023,
                    actor: rng.next_u32() as u8 & 31,
                    venue: 15,
                    imp: rng.next_u32() as u8 & 63,
                    valence: (rng.next_u32() & 7) as i8 - 4,
                    sig: rng.next_u32(),
                };
                mem.push_episode(&mut idx, ep, day).unwrap();
            }
            let queries: [(u16, u32, u32); 32] = std::array::from_fn(|q| match q {
                0 => (0, 0, 0),
                1 => (u16::MAX, u32::MAX, u32::MAX),
                31 => (1 << 15, 1 << 31, rng.next_u32()),
                _ => (rng.next_u32() as u16, rng.next_u32(), rng.next_u32()),
            });
            let (batch, _) = RecallBatch32::prepare(&queries, |&query| query).unwrap();
            for when in [0, day, u32::MAX] {
                batch.recall(&mem, when, &mut ranks);
                for (&(tags, actors, sig), &rank) in queries.iter().zip(&ranks) {
                    assert_eq!(RecallBatch32::answer(rank), mem.recall_top1_oracle(tags, actors, sig, when));
                }
            }
        }
        // Zero is a valid score. The miss sentinel and physical ties remain distinct.
        let ep = EpisodeIn { template: 0, actor: 31, venue: 15, imp: 0, valence: -4, sig: 0 };
        for _ in 0..128 {
            mem.push_episode(&mut idx, ep, day).unwrap();
        }
        assert!(RecallBatch32::prepare(&[(); 33], |_| (0, 0, 0)).is_none());
        let (batch, _) = RecallBatch32::prepare(&[(); 32], |_| (1, 1 << 31, u32::MAX)).unwrap();
        batch.recall(&mem, u32::MAX, &mut ranks);
        assert!(ranks.iter().all(|&r| RecallBatch32::answer(r) == (0, 0)));
        let (short, _) = RecallBatch32::prepare(&[(); 7], |_| (1, 1 << 31, u32::MAX)).unwrap();
        short.recall(&mem, u32::MAX, &mut ranks);
        assert!(ranks[..7].iter().all(|&r| RecallBatch32::answer(r) == (0, 0)));
        assert_eq!(ranks[7..], [0; 25]);
    }

    #[test]
    fn test_w2_same_query_outputs_timing() {
        // Unclustered resident rings, independent sparse masks and a shared
        // day. Both arms return every (score, slot) in the same order.
        let mut rng = SplitMix64::new(0xDA23_B47C);
        let mut residents = [ResidentMemory1536::new(); 32];
        let mut indexes = [EpochChunkIndex64::EMPTY; 32];
        for (mem, idx) in residents.iter_mut().zip(&mut indexes) {
            for day in 0..128 {
                let ep = EpisodeIn {
                    template: rng.next_u32() as u16 & 1023,
                    actor: rng.next_u32() as u8 & 31,
                    venue: 15,
                    imp: rng.next_u32() as u8 & 63,
                    valence: (rng.next_u32() & 7) as i8 - 4,
                    sig: rng.next_u32(),
                };
                mem.push_episode(idx, ep, day).unwrap();
            }
        }
        let queries: [(u16, u32, u32); 32] = std::array::from_fn(|_| {
            let tags = (1 << (rng.next_u32() & 15)) | (1 << (rng.next_u32() & 15));
            let actors = (1 << (rng.next_u32() & 31)) | (1 << (rng.next_u32() & 31));
            (tags, actors, rng.next_u32())
        });
        let (mut expected, mut got) = ([[(0, 0); 32]; 32], [[(0, 0); 32]; 32]);
        let (scalar_us, sw) = measure_us(2, 5, || {
            let mut work = 0;
            for ((mem, idx), out) in residents.iter().zip(&indexes).zip(&mut expected) {
                for (&(tags, actors, sig), answer) in queries.iter().zip(out) {
                    let (score, slot, scanned, probes) = mem.recall_counted(idx, tags, actors, sig, 128);
                    *answer = (score, slot);
                    work += scanned + probes;
                }
            }
            std::hint::black_box(&expected);
            black_box_u64(work)
        });
        let (batch_us, bw) = measure_us(2, 5, || {
            let (batch, mut work) = RecallBatch32::prepare(std::hint::black_box(&queries), |&row| row).unwrap();
            let mut ranks = [0; 32];
            for (mem, out) in residents.iter().zip(&mut got) {
                work += batch.recall(mem, 128, &mut ranks);
                for (&rank, answer) in ranks.iter().zip(out) {
                    *answer = RecallBatch32::answer(rank);
                }
            }
            std::hint::black_box(&got);
            black_box_u64(work)
        });
        assert_eq!(expected, got);
        eprintln!("W2 same 1024 answers, work {sw}->{bw}, us {scalar_us:.3}->{batch_us:.3}");
    }

    #[test]
    fn test_w2_log_shift_barrett_exhaustive_all_65536_i16_and_40yr() {
        assert_eq!(sfdb_decay_i16_exact(16_384, 49_152), 12_288);
        assert_eq!(sfdb_decay_i16_exact(-16_384, 49_152), -12_288);

        let m49152 = ((1u64 << 48) + 49_152 - 1) / 49_152;
        assert_eq!(((147_455u128 * m49152 as u128) >> 48) as u64, 147_455 / 49_152);
        let m36864 = ((1u64 << 48) + 36_864 - 1) / 36_864;
        assert_eq!(((221_183u128 * m36864 as u128) >> 48) as u64, 221_183 / 36_864);

        for sub in 0..32 {
            let f = SFDB_DECAY_LUT_V2.f_sub[sub] as u64;
            for &v in &[147_455u64, 221_183, 1_000_000, 2_147_483_647] {
                assert_eq!(sfdb_barrett48_div_sub(v, sub), v / f);
            }
        }

        let f_1s = sfdb_decay_factor_q16(1, 32 << 24);
        assert_eq!(f_1s, 32_768);
        let f_40yr = sfdb_decay_factor_q16(40 * 365 * 86_400, 1);
        let f_100yr = sfdb_decay_factor_q16(100 * 365 * 86_400, 1);
        assert!(f_40yr > 10_000 && f_40yr < 65_536);
        assert!(f_100yr > 1_000 && f_100yr < f_40yr);

        for &(dt, rate, thresh) in &[
            (0u64, 1000u32, 100u16),
            (1, 32 << 24, 500),
            (3_600, 50_000, 1234),
            (86_400, 2_000, 777),
            (40 * 365 * 86_400, 1, 300),
        ] {
            let f_eff = sfdb_decay_factor_q16(dt, rate);
            let cut = sfdb_barrett_threshold_cut(thresh, dt, rate);
            for raw in i16::MIN..=i16::MAX {
                let exact = sfdb_decay_i16_exact(raw, f_eff).unsigned_abs() >= thresh;
                let fast = (raw.unsigned_abs() as i32) >= cut;
                assert_eq!(exact, fast, "mismatch at x={} dt={} rate={}", raw, dt, rate);
            }
        }
    }

    #[test]
    fn test_w2_threshold_cut_is_exact_for_every_decay_factor() {
        // steps = 141: factor 3,091, and only |i16::MIN| still reaches 1,546.
        assert_eq!(sfdb_decay_factor_q16(141, 1 << 24), 3_091);
        assert_eq!(sfdb_barrett_threshold_cut(1_546, 141, 1 << 24), 32_768);
        // The vectors of test_m7_bonds.py: rounding to even gives 31,378, and 206 rather than 205.
        assert_eq!(sfdb_decay_factor_q16(34, 1 << 24), 31_378);
        assert_eq!(sfdb_barrett_threshold_cut(215, 34, 1 << 24), 449);
        assert_eq!(sfdb_decay_factor_q16(44, 1 << 24), 25_268);
        assert_eq!(round_even_q16(533 * 25_268), 206);
        // One step per second reaches all 32 table rows at all 17 halvings, then zero.
        for steps in 0..=17 * 32u64 {
            let f = sfdb_decay_factor_q16(steps, 1 << 24) as u64;
            let decayed = |mag: u64| if f == 65_536 { mag } else { round_even_q16(mag * f) };
            for thresh in [0u16, 1, 2, 3, 77, 500, 1_546, 12_345, 32_767] {
                let (mut lo, mut hi) = (0u64, 32_769u64); // decay is monotone in |x|
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if decayed(mid) >= thresh as u64 { hi = mid } else { lo = mid + 1 }
                }
                let want = if lo == 32_769 { i32::MAX } else { lo as i32 };
                assert_eq!(sfdb_barrett_threshold_cut(thresh, steps, 1 << 24), want, "{steps} {thresh}");
            }
        }
    }

    /// Nearest integer to `v / 65536`, ties to even.
    fn round_even_q16(v: u64) -> u64 {
        let (q, rem) = (v >> 16, v & 0xFFFF);
        q + (rem > 32_768 || (rem == 32_768 && q & 1 == 1)) as u64
    }

    fn csr_for(citizens: usize, spill_slots: usize) -> PageCsrV2 {
        let (district_base, home_work) = csr_district_model(citizens);
        PageCsrV2::new(spill_slots, district_base, home_work)
    }

    /// The store equals the map, its free list is exact, and every chain page but the head is full.
    fn check_csr(csr: &PageCsrV2, oracle: &HashMap<u32, HashMap<u32, u8>>) {
        let mut dec = Vec::new();
        for (&src, map) in oracle {
            let mut expected: Vec<(u32, u8)> = map.iter().map(|(&d, &c)| (d, c)).collect();
            expected.sort_unstable();
            csr.decode_citizen(src, &mut dec);
            assert_eq!(dec, expected, "citizen {src}");
        }
        let used: usize = csr.page_spill_count.iter().map(|&n| (n as usize).div_ceil(CSR_SPILL_RECS)).sum();
        assert_eq!(used + csr.spill_free, csr.spill_pages.len());
        assert_eq!(csr.check_load(), Ok(()));
    }

    #[test]
    fn test_w2_both_overlays_count_compared_keys_moved_entries_and_the_write() {
        let edge = |src, dst, code| ColdTieEdge { src, dst, code };
        // Sorted overlay: binary search over the live entries, then a shift of the entries behind.
        let mut overlay = [0u64; 8];
        let mut live = 0;
        let mut add = |e| sorted_overlay_insert(&mut overlay, &mut live, e);
        assert_eq!(add(edge(5, 9, 1)), 1);
        assert_eq!(add(edge(7, 1, 2)), 1 + 1); // one key compared, none moved
        assert_eq!(add(edge(5, 3, 0)), 1 + 2 + 2); // compared with (7, 1) and (5, 9), both moved
        assert_eq!(add(edge(5, 9, 3)), 1 + 1); // an update finds the middle entry and moves none
        let ties: Vec<_> = overlay[..live].iter().map(|&r| (r >> 32, r >> 6 & 0x3FF_FFFF, r & 63)).collect();
        assert_eq!(ties, [(5, 3, 0), (5, 9, 3), (7, 1, 2)]);

        // Page bucket of v2: every pending key is compared, none moved.
        let mut csr = csr_for(1_024, 8);
        assert_eq!(csr.insert_delta(edge(5, 9, 1)), Ok(1));
        assert_eq!(csr.insert_delta(edge(7, 1, 2)), Ok(1 + 1));
        assert_eq!(csr.insert_delta(edge(5, 3, 0)), Ok(1 + 2));
        assert_eq!(csr.insert_delta(edge(5, 9, 3)), Ok(1 + 1));
    }

    #[test]
    fn test_w2_tie_codes_are_prefix_free_and_round_trip() {
        // Every code with near, district, other-district and full-width targets.
        let anchors = [65_536, 131_072 - 512];
        let src = 65_536 + 100;
        let mut seen = [0usize; 4];
        for code in 0..64u8 {
            for dst in (src - 20..=src + 20).chain([0, 1, 65_535, 65_536, 66_047, 66_048, 130_559, 130_560, 131_071]) {
                let Some((bytes, n)) = encode_tie(src, dst, code, anchors) else {
                    assert!(code >= 32);
                    continue;
                };
                assert!(code < 32);
                // Garbage after the code does not change what is read.
                let mut b = [0xA5u8; 4];
                b[..n].copy_from_slice(&bytes[..n]);
                assert_eq!(decode_tie(src, &b, anchors), (dst, code, n));
                assert_eq!(n, [2, 2, 1, 3][(bytes[0] >> 6) as usize]);
                seen[n] += 1;
            }
        }
        assert_eq!(seen[1], 4 * 14); // offsets -7..=7 without 0
        assert!(seen[2] > 0 && seen[3] > 0);
        // One offset under two bases names two targets.
        let off7 = [0x00, 0x07];
        assert_eq!((decode_tie(9, &off7, [0, 512]).0, decode_tie(9, &off7, [512, 0]).0), (7, 519));
    }

    #[test]
    fn test_w2_mode2_stores_offset_plus_8_and_the_load_check_refuses_0_and_8() {
        let anchors = [0, 512];
        assert_eq!(encode_tie(10, 11, 1, anchors), Some(([0x99, 0, 0], 1)));
        assert_eq!(encode_tie(10, 3, 0, anchors), Some(([0x81, 0, 0], 1)));
        assert_eq!(encode_tie(10, 17, 3, anchors), Some(([0xBF, 0, 0], 1)));
        for dst in [2, 10, 18] {
            assert_eq!(encode_tie(10, dst, 1, anchors).unwrap().1, 2, "offset {}", dst as i32 - 10);
        }

        let mut csr = csr_for(1_024, 8);
        csr.insert_delta(ColdTieEdge { src: 10, dst: 17, code: 2 }).unwrap();
        csr.compact_page(0).unwrap();
        assert_eq!((csr.page_len(0), csr.payloads[0][0]), (1, 0xAF));
        let mut dec = Vec::new();
        for off4 in 0..16u8 {
            csr.payloads[0][0] = 0xA0 | off4;
            if off4 & 7 == 0 {
                assert_eq!(csr.check_page(0), Err(BadTiePage), "stored {off4}");
            } else {
                assert_eq!(csr.check_page(0), Ok(()), "stored {off4}");
                csr.decode_citizen(10, &mut dec);
                assert_eq!(dec, vec![(2 + off4 as u32, 2)]);
            }
        }
        // A cut-off 2 B or 3 B code is refused too.
        for tag in [0x00u8, 0xC0] {
            csr.payloads[0][0] = tag;
            assert_eq!(csr.check_page(0), Err(BadTiePage));
        }
        // So are targets before the first citizen, past the last one, and out of order.
        let page_with = |src: u32, page: usize, bytes: &[u8]| {
            let mut csr = csr_for(1_024, 8);
            let (block, at) = ((src as usize & 255) >> 5, src as usize & 31);
            csr.index[page][block].len[at] = bytes.len() as u8;
            for later in &mut csr.index[page][block + 1..] {
                later.base = bytes.len() as u16;
            }
            csr.payloads[page][..bytes.len()].copy_from_slice(bytes);
            csr.check_page(page)
        };
        assert_eq!(page_with(3, 0, &[0x85]), Ok(())); // target 0
        assert_eq!(page_with(3, 0, &[0x84]), Err(BadTiePage));
        assert_eq!(page_with(1_022, 3, &[0x89]), Ok(())); // target 1,023
        assert_eq!(page_with(1_022, 3, &[0x8A]), Err(BadTiePage));
        assert_eq!(page_with(10, 0, &[0x89, 0x8A]), Ok(()));
        assert_eq!(page_with(10, 0, &[0x8A, 0x89]), Err(BadTiePage));
        assert_eq!(page_with(10, 0, &[0x89, 0x89]), Err(BadTiePage));
    }

    #[test]
    fn test_w2_load_check_refuses_a_longer_code_of_a_tie() {
        // One tie 0 -> 1 with code 0 and home base 0: Mode 2 is the only valid form.
        let with_row = |bytes: &[u8]| {
            let mut csr = csr_for(1_024, 8);
            csr.index[0][0].len[0] = bytes.len() as u8;
            for later in &mut csr.index[0][1..] {
                later.base = bytes.len() as u16;
            }
            csr.payloads[0][..bytes.len()].copy_from_slice(bytes);
            (decode_tie(0, bytes, csr.anchors(0)), csr.check_load())
        };
        assert_eq!(with_row(&[0x89]), ((1, 0, 1), Ok(())));
        assert_eq!(with_row(&[0x00, 0x01]), ((1, 0, 2), Err(BadTiePage)));
        assert_eq!(with_row(&[0xC0, 0x00, 0x01]), ((1, 0, 3), Err(BadTiePage)));
        // Target 20 is in Mode 0 range of the home (anchor 0), which is also the workplace here.
        assert_eq!(with_row(&[0x00, 0x14]), ((20, 0, 2), Ok(())));
        assert_eq!(with_row(&[0x02, 0x14]), ((20, 0, 2), Err(BadTiePage)));
        assert_eq!(with_row(&[0xC0, 0x00, 0x14]), ((20, 0, 3), Err(BadTiePage)));
    }

    #[test]
    fn test_w2_insert_takes_the_last_citizen_as_a_target_and_no_later_one() {
        let mut csr = csr_for(1_024, 8);
        csr.insert_delta(ColdTieEdge { src: 0, dst: 1_023, code: 1 }).unwrap();
        assert_eq!(csr.check_load(), Ok(()));
        for (src, dst) in [(0, 1_024), (0, (1 << CSR_TARGET_BITS) - 1), (0, u32::MAX), (1_024, 0)] {
            let mut late = csr.clone();
            let insert = std::panic::AssertUnwindSafe(|| late.insert_delta(ColdTieEdge { src, dst, code: 1 }));
            assert!(std::panic::catch_unwind(insert).is_err(), "{src} to {dst}");
            assert_eq!(late.check_load(), Ok(()));
        }
    }

    #[test]
    fn test_w2_load_check_walks_the_spill_pool_and_the_deltas_once() {
        // Page 0 spills 150 ties (three pages), page 1 spills 70 (two), three pages are free.
        let mut good = csr_for(1_024, 8);
        for k in 0..150u32 {
            good.insert_delta(ColdTieEdge { src: 1 + k % 3, dst: 300 + k, code: 40 }).unwrap();
        }
        for k in 0..70u32 {
            good.insert_delta(ColdTieEdge { src: 256, dst: 300 + k, code: 41 }).unwrap();
        }
        good.compact_page(0).unwrap();
        good.compact_page(1).unwrap();
        good.insert_delta(ColdTieEdge { src: 1, dst: 5, code: 2 }).unwrap();
        good.compact_page(0).unwrap(); // one inline tie
        good.insert_delta(ColdTieEdge { src: 1, dst: 300, code: 7 }).unwrap(); // an update of a spilled tie
        good.insert_delta(ColdTieEdge { src: 2, dst: 9, code: 7 }).unwrap();
        assert_eq!((&good.page_spill_count[..], good.spill_free), (&[150, 70, 0, 0][..], 3));
        assert_eq!(good.check_load(), Ok(()));

        let head = good.page_spill_head[0] as usize;
        let second = good.spill_next[head] as usize;
        let third = good.spill_next[second] as usize;
        let other = good.page_spill_head[1];
        let free = good.spill_free_head;
        let refused = |what: &str, edit: &dyn Fn(&mut PageCsrV2)| {
            let mut bad = good.clone();
            edit(&mut bad);
            assert_eq!(bad.check_load(), Err(BadTiePage), "{what}");
        };
        refused("self link", &|c| c.spill_next[head] = head as u16);
        refused("two-page cycle", &|c| c.spill_next[second] = head as u16);
        refused("page of another chain", &|c| c.spill_next[third] = other);
        refused("two chains with one tail", &|c| c.spill_next[other as usize] = third as u16);
        refused("chain into the free list", &|c| c.spill_next[third] = free);
        refused("link = slots", &|c| c.spill_next[head] = 8);
        refused("head = slots", &|c| c.page_spill_head[0] = 8);
        refused("cut chain", &|c| c.spill_next[head] = u16::MAX);
        refused("no head", &|c| c.page_spill_head[1] = u16::MAX);
        refused("head without records", &|c| c.page_spill_count[1] = 0);
        refused("one page of records more", &|c| c.page_spill_count[0] = 193);
        refused("largest count", &|c| c.page_spill_count[0] = u16::MAX);
        refused("free list cycle", &|c| c.spill_next[free as usize] = free);
        refused("free head = slots", &|c| c.spill_free_head = 8);
        refused("free count + 1", &|c| c.spill_free += 1);
        refused("lost page", &|c| {
            c.spill_free_head = c.spill_next[free as usize];
            c.spill_free -= 1;
        });
        refused("33 deltas", &|c| c.delta_lens[0] = 33);
        refused("255 deltas", &|c| c.delta_lens[3] = 255);
        refused("repeated delta", &|c| c.deltas[0][1] = c.deltas[0][0]);
        refused("delta with bit 31", &|c| c.deltas[0][0] |= REC_SPILLS);
        refused("delta target past the last citizen", &|c| c.deltas[0][0] = tie_rec(1, 1_024, 7));
        refused("repeated record", &|c| c.spill_pages[third][0] = c.spill_pages[third][1]);
        refused("record of an inline tie", &|c| c.spill_pages[third][0] = tie_rec(1, 5, 40));
        refused("record with bit 31", &|c| c.spill_pages[head][0] |= REC_SPILLS);
        refused("record target past the last citizen", &|c| c.spill_pages[head][0] = tie_rec(1, 1_024, 40));
        refused("district past the last citizen", &|c| c.district_base[0] = u32::MAX);
        refused("short column", &|c| c.spill_next.truncate(7));

        // Every single-bit flip of the pool columns is refused or leaves a store that decodes.
        let mut ties = Vec::new();
        for bit in 0..16 * 8 {
            let mut links = good.clone();
            links.spill_next[bit >> 4] ^= 1 << (bit & 15);
            assert_eq!(links.check_load(), Err(BadTiePage), "link bit {bit}");
        }
        for bit in 0..16 * 4 {
            let mut counts = good.clone();
            counts.page_spill_count[bit >> 4] ^= 1 << (bit & 15);
            if counts.check_load().is_ok() {
                (0..512).for_each(|src| counts.decode_citizen(src, &mut ties));
            }
        }
    }

    #[test]
    fn test_w2_page_csr_dedup_updates_mode2_cliques_and_256b_spill_overflow() {
        let mut csr = csr_for(CSR_PAGES * CSR_PAGE_CITS, CSR_SPILL_SLOTS);
        let mut oracle: HashMap<u32, HashMap<u32, u8>> = HashMap::new();

        // 1. An update after a compaction replaces the tie.
        csr.insert_delta(ColdTieEdge { src: 10, dst: 12, code: 1 }).unwrap();
        csr.compact_page(0).unwrap();
        csr.insert_delta(ColdTieEdge { src: 10, dst: 12, code: 3 }).unwrap();
        csr.compact_page(0).unwrap();
        assert_eq!(csr.page_len(0), 1);
        // The same tie with a 5-bit and then a 6-bit code: 2 B in the district, then a spill record.
        csr.insert_delta(ColdTieEdge { src: 10, dst: 12, code: 31 }).unwrap();
        csr.compact_page(0).unwrap();
        assert_eq!((csr.page_len(0), csr.page_spill_count[0]), (2, 0));
        csr.insert_delta(ColdTieEdge { src: 10, dst: 12, code: 63 }).unwrap();
        csr.compact_page(0).unwrap();
        assert_eq!((csr.page_len(0), csr.page_spill_count[0]), (0, 1));
        let mut dec = Vec::new();
        csr.decode_citizen(10, &mut dec);
        assert_eq!(dec, vec![(12, 63)]);
        // Back to a short code: the record is removed and its page is free again.
        csr.insert_delta(ColdTieEdge { src: 10, dst: 12, code: 0 }).unwrap();
        csr.compact_page(0).unwrap();
        assert_eq!((csr.page_len(0), csr.spill_free), (1, CSR_SPILL_SLOTS));

        // 2. 600 far ties (1,800 B of 3 B codes) in page 1: the page fills, the rest spills.
        for k in 0..600u32 {
            let e = ColdTieEdge { src: 256 + (k % 200), dst: 8_000 + k, code: (k % 32) as u8 };
            csr.insert_delta(e).unwrap();
            oracle.entry(e.src).or_default().insert(e.dst, e.code);
        }
        csr.compact_page(1).unwrap();
        assert!(csr.page_len(1) > CSR_PAGE_CAP - 3 && csr.page_spill_count[1] > 64);
        check_csr(&csr, &oracle);
    }

    #[test]
    fn test_w2_page_csr_row_past_255_bytes_spills() {
        let mut csr = csr_for(1_024, 8);
        let mut oracle: HashMap<u32, HashMap<u32, u8>> = HashMap::new();
        for k in 0..200u32 {
            csr.insert_delta(ColdTieEdge { src: 5, dst: 800 + k, code: 9 }).unwrap();
            oracle.entry(5).or_default().insert(800 + k, 9);
        }
        csr.compact_page(0).unwrap();
        assert!(csr.row(0, 5).1 >= 253 && csr.page_spill_count[0] > 0);
        check_csr(&csr, &oracle);
    }

    #[test]
    fn test_w2_page_csr_random_edits_with_a_full_spill_pool() {
        // Dense edits on few pages with a small pool. A refused edit must change nothing, and the
        // store must keep matching the map before and after every refusal.
        let mut rng = SplitMix64::new(0x4A11_0004);
        let (mut refused, mut freed) = (0u32, 0u32);
        for spill_slots in [1usize, 2, 9] {
            let mut csr = csr_for(1_024, spill_slots);
            let mut oracle: HashMap<u32, HashMap<u32, u8>> = HashMap::new();
            for step in 0..30_000u32 {
                let src = rng.next_u32() % 60 * 9;
                let near = rng.next_u32() % 3 == 0;
                let dst = if near { src + rng.next_u32() % 8 } else { rng.next_u32() % 8 * 125 };
                // Codes above 31 come in phases, so records spill and come back. With short codes
                // only, every page holds all its possible ties inline.
                let wide = step % 10_000 >= 5_000 && rng.next_u32() % 4 == 0;
                let e = ColdTieEdge { src, dst, code: (rng.next_u32() % 32) as u8 + 32 * wide as u8 };
                let free_before = csr.spill_free;
                match csr.insert_delta(e) {
                    Ok(_) => {
                        oracle.entry(src).or_default().insert(dst, e.code);
                    }
                    Err(SpillFull) => {
                        refused += 1;
                        assert_eq!(csr.delta_lens[src as usize >> 8] as usize, CSR_BUCKET_CAP);
                        // Stand-in for the eviction path: short codes for the pending ties fit.
                        let page = src as usize >> 8;
                        for r in csr.deltas[page] {
                            let s = (page << 8 | rec_local(r)) as u32;
                            csr.insert_delta(ColdTieEdge { src: s, dst: rec_dst(r), code: rec_code(r) & 31 }).unwrap();
                            oracle.get_mut(&s).unwrap().insert(rec_dst(r), rec_code(r) & 31);
                        }
                    }
                }
                freed += (csr.spill_free > free_before) as u32;
                if step % 997 == 0 {
                    check_csr(&csr, &oracle);
                }
            }
            check_csr(&csr, &oracle);
        }
        println!("refused {refused}, pages freed {freed}");
        assert!(refused > 0 && freed > 0);
    }

    #[test]
    fn test_w2_page_csr_391_pages_with_17_bit_ids() {
        const CITIZENS: usize = 391 * CSR_PAGE_CITS; // 100,096: the Desktop population
        let mut csr = csr_for(CITIZENS, 112);
        assert_eq!(size_of_val(&csr.index[..]), 391 * 272);
        let mut rng = SplitMix64::new(0x4A11_0055);
        let mut oracle: HashMap<u32, HashMap<u32, u8>> = HashMap::new();
        for i in 0..60_000u32 {
            let src = rng.next_u32() % CITIZENS as u32;
            let dst = match i % 3 {
                0 => (src + rng.next_u32() % 8).min(CITIZENS as u32 - 1),
                1 => (csr.anchors(src)[(i & 1) as usize] + rng.next_u32() % 391).min(CITIZENS as u32 - 1),
                _ => rng.next_u32() % CITIZENS as u32,
            };
            let e = ColdTieEdge { src, dst, code: (rng.next_u32() % 32) as u8 };
            csr.insert_delta(e).unwrap();
            oracle.entry(src).or_default().insert(dst, e.code);
        }
        for p in 0..391 {
            csr.compact_page(p).unwrap();
        }
        assert!(oracle.keys().any(|&s| s > 65_535) && oracle.values().any(|m| m.keys().any(|&d| d > 65_535)));
        check_csr(&csr, &oracle);
    }

    #[test]
    fn test_w2_resident_memory1536_exact_wraparound_slots_0_to_14_and_100k_zero_saturation() {
        let ep = |tag: u8, actor: u8, imp: u8, sig: u32| EpisodeIn {
            template: (tag as u16) << 6,
            actor,
            venue: 15,
            imp,
            valence: 0,
            sig,
        };
        let (mut mem, mut idx) = (ResidentMemory1536::new(), EpochChunkIndex64::EMPTY);
        for s in 0..128u32 {
            mem.push_episode(&mut idx, ep(if s < 16 { 9 } else { 2 }, 1, 20, s), s).unwrap();
        }
        assert_eq!(idx.chunk_tag_mask[0], 1u16 << 9);
        // Overwrite chunk 0. Slot 15 keeps tag 9 until it is replaced, then the bit goes at once.
        for s in 0..15u32 {
            mem.push_episode(&mut idx, ep(4, 1, 25, s), 128 + s).unwrap();
            assert_eq!(idx.chunk_tag_mask[0], (1u16 << 4) | (1u16 << 9));
        }
        mem.push_episode(&mut idx, ep(4, 1, 25, 15), 143).unwrap();
        assert_eq!(idx.chunk_tag_mask[0], 1u16 << 4);

        // 100,000 pushes: the index stays exact and the cursor never leaves 128..=255.
        for t in 0..100_000u32 {
            let (tag, actor) = if t < 99_872 { ((t & 15) as u8, (t % 24) as u8) } else { (3, 21) };
            mem.push_episode(&mut idx, ep(tag, actor, (t & 63) as u8, t.wrapping_mul(0x9E37_79B9)), 200 + t / 100).unwrap();
        }
        assert!((128..=255).contains(&mem.cursor));
        assert_eq!(mem.recall_top1_v2(&idx, 1 << 7, 1 << 21, 0x1234, 1_200), (-1, 0, 0));
        let (sc, slot, _) = mem.recall_top1_v2(&idx, 1 << 3, 1 << 21, 99_999, 1_200);
        assert_eq!((sc, slot), mem.recall_top1_oracle(1 << 3, 1 << 21, 99_999, 1_200));
        assert!(sc >= 0);
        // Actor 5 shares index bit 5 with actor 21 but is not returned for it.
        let miss = mem.recall_top1_v2(&idx, 1 << 3, 1 << 5, 99_999, 1_200);
        assert_eq!((miss.0, miss.2), (-1, 128));
    }

    #[test]
    fn test_w2_episode_actor_index_keeps_escape_slots_and_none_apart() {
        // 0..24 palette, 24..31 inline_escape, 31 none. Actor `a` shares the chunk bit of `a - 16`.
        let ep = |actor: u8, sig: u32| EpisodeIn { template: 1_023, actor, venue: 15, imp: 63, valence: 3, sig };
        let (mut mem, mut idx) = (ResidentMemory1536::new(), EpochChunkIndex64::EMPTY);
        let mut push = |mem: &mut ResidentMemory1536, actor: u8| mem.push_episode(&mut idx, ep(actor, actor as u32), 7).unwrap();
        for actor in 0..24 {
            push(&mut mem, actor);
        }
        for actor in 24..32u8 {
            assert_eq!(ep8_actor(pack_episode8(ep(actor, EP_SIG_MASK), 255)), actor);
            assert_eq!(mem.recall_top1_v2(&idx_of(&mem), 1 << 15, 1 << actor, 0, 7).0, -1, "only actor {} is stored", actor - 16);
        }
        for actor in 24..32 {
            push(&mut mem, actor);
        }
        assert_eq!(idx.chunk_actor_sig[..2], idx_of(&mem).chunk_actor_sig[..2]);
        for actor in 0..32u32 {
            let (score, slot, _) = mem.recall_top1_v2(&idx, 1 << 15, 1 << actor, actor, 7);
            assert_eq!((slot, ep8_actor(mem.episodes[slot])), (actor as usize, actor as u8));
            assert_eq!(score, 28 * 18 + 63 * 16 + 255 + 7 * 4);
        }
    }

    /// The index rebuilt from the episodes, as after a load or a change of an actor index.
    fn idx_of(mem: &ResidentMemory1536) -> EpochChunkIndex64 {
        let mut idx = EpochChunkIndex64::EMPTY;
        for c in 0..mem.live().div_ceil(16) {
            mem.rebuild_chunk(&mut idx, c);
        }
        idx
    }

    #[test]
    fn test_w2_episode_envelope_shrinks_a_dense_recall_without_changing_ties() {
        let (mut mem, mut idx) = (ResidentMemory1536::new(), EpochChunkIndex64::EMPTY);
        let ep = EpisodeIn { template: 0, actor: 0, venue: 15, imp: 40, valence: -4, sig: 0 };
        for _ in 0..128 {
            mem.push_episode(&mut idx, ep, 100).unwrap();
        }
        // All masks and importance maxima hit. The old bound forced 128 scores.
        // The first exact signature now closes all eight chunks, including ties.
        let want = (28 * 18 + 40 * 16, 0);
        assert_eq!(mem.recall_top1_oracle(1, 1, 0, 400), want);
        assert_eq!(mem.recall_counted(&idx, 1, 1, 0, 400), (want.0, want.1, 1, 24));
        // A later slot has the best B+d but loses one signature bit. It ties
        // the first slot at t=18, and loses by slot. The seed must not win.
        mem.push_episode(&mut idx, ep, 100).unwrap();
        mem.push_episode(&mut idx, EpisodeIn { sig: 1, ..ep }, 118).unwrap();
        assert_eq!(idx.chunk_top_slot[0], 0x10);
        assert_eq!(mem.recall_top1_v2(&idx, 1, 1, 0, 118).1, 0);
        assert_eq!(mem.recall_top1_v2(&idx, 1, 1, 1, 118).1, 1);
    }

    #[test]
    fn test_w2_episode_envelope_vs_unpacked_absolute_day_oracle() {
        let (mut mem, mut idx) = (ResidentMemory1536::new(), EpochChunkIndex64::EMPTY);
        let mut rng = SplitMix64::new(0x55b2_f441);
        let mut raw = [None; 128];
        let mut day = 123;
        for step in 0..2048 {
            day += match step % 139 { 0 => 1000, 1 => 255, _ => rng.next_u32() & 7 };
            let ep = EpisodeIn {
                template: rng.next_u32() as u16 & 1023,
                actor: rng.next_u32() as u8 & 31, venue: 15,
                imp: rng.next_u32() as u8 & 63, valence: (rng.next_u32() & 7) as i8 - 4,
                sig: rng.next_u32() & EP_SIG_MASK,
            };
            raw[step & 127] = Some((ep, day));
            mem.push_episode(&mut idx, ep, day).unwrap();
            assert_eq!(mem.checked_episode_index(day), Some(idx));
            for (tags, actors, sig, query_day) in [
                (u16::MAX, u32::MAX, ep.sig, day),
                (rng.next_u32() as u16, rng.next_u32(), rng.next_u32() & EP_SIG_MASK, day + 117),
                (1 << (ep.template >> 6), 1 << (ep.actor ^ 16), ep.sig, day + 255),
                (u16::MAX, u32::MAX, ep.sig, u32::MAX),
            ] {
                let mut expected = (-1, 0);
                for (s, &row) in raw.iter().enumerate() {
                    let Some((e, d)) = row else { continue };
                    if tags & (1 << (e.template >> 6)) == 0 || actors & (1 << e.actor) == 0 { continue; }
                    let score = 18 * (28 - (sig ^ e.sig).count_ones() as i32)
                        + 16 * e.imp as i32 + 4 * (e.valence as i32 + 4)
                        + 255 - (query_day - d).min(255) as i32;
                    if score > expected.0 { expected = (score, s); }
                }
                let (score, slot, scanned) = mem.recall_top1_v2(&idx, tags, actors, sig, query_day);
                assert_eq!((score, slot), expected, "write {step}, query day {query_day}");
                assert!(scanned <= mem.live() as u64);
            }
        }
    }

    #[test]
    fn test_w2_episode_load_and_invalid_push_are_checked_before_use() {
        let (mut mem, mut idx) = (ResidentMemory1536::new(), EpochChunkIndex64::EMPTY);
        let ep = EpisodeIn { template: 0, actor: 31, venue: 15, imp: 0, valence: -4, sig: 0 };
        mem.push_episode(&mut idx, ep, 100).unwrap();
        for bad in [EpisodeIn { template: 1024, ..ep }, EpisodeIn { actor: 32, ..ep },
            EpisodeIn { venue: 14, ..ep }, EpisodeIn { valence: 4, ..ep }, EpisodeIn { imp: 64, ..ep }]
        {
            assert!(mem.push_episode(&mut idx, bad, u32::MAX).is_none());
            assert_eq!((mem.cursor, mem.day_base), (1, 100));
            assert_eq!(mem.checked_episode_index(100), Some(idx));
        }
        assert!(mem.push_episode(&mut idx, ep, 99).is_none());
        for i in 0..5 {
            let mut bad = mem;
            match i {
                0 => bad.cursor = 256,
                1 => bad._zero[7] = 1,
                2 => bad.episodes[1].0 = 1,
                3 => bad.episodes[0].0 ^= 1 << 15, // venue 14
                _ => { bad.day_base = u32::MAX; bad.episodes[0].0 |= 1 << 28; }
            }
            assert!(bad.checked_episode_index(u32::MAX).is_none());
        }
    }

    #[test]
    fn test_w2_recall_skips_empty_slots_and_ages_past_255_days() {
        let ep = EpisodeIn { template: 0, actor: 0, venue: 15, imp: 0, valence: -4, sig: 0 };
        let (mut mem, mut idx) = (ResidentMemory1536::new(), EpochChunkIndex64::EMPTY);
        mem.push_episode(&mut idx, ep, 1_000).unwrap();
        // Slots 1..16 are zero and would match tag 0, actor 0 with a better signature.
        let (_, slot, scanned) = mem.recall_top1_v2(&idx, 1, 1, EP_SIG_MASK, 1_201);
        assert_eq!((slot, scanned), (0, 1));
        let score = |m: &ResidentMemory1536, day| m.score_slot(0, 1, 1, 0, day);
        assert_eq!(score(&mem, 1_000), 28 * 18 + 255);
        assert_eq!(score(&mem, 1_254), 28 * 18 + 1);
        for day in [1_255u32, 1_256, 1_257, 2_000, 13_240] {
            assert_eq!(score(&mem, day), 28 * 18);
        }
        // Later pushes move the base. Every score still equals 255 - min(true age, 255).
        let mut days = vec![1_000u32];
        for d in [1_100u32, 1_255, 1_256, 1_300, 1_900, 2_100, 2_354, 2_355, 13_240] {
            mem.push_episode(&mut idx, ep, d).unwrap();
            days.push(d);
            for cur in [d, d + 1, d + 200, d + 254, d + 255, d + 256, d + 1_000] {
                for (s, &past) in days.iter().enumerate() {
                    let want = 28 * 18 + 255 - (cur - past).min(255) as i32;
                    assert_eq!(mem.score_slot(s, 1, 1, 0, cur), want, "slot {s} day {cur}");
                }
            }
        }
        assert_eq!(mem.day_base, 13_240 - 255);
    }

    fn root_binding(slot: u16, gen35: u64) -> RootBinding {
        RootBinding { table_slot: slot, fact_slot: slot, gen35 }
    }

    #[test]
    fn test_w3_repeated_pulses_preserve_synchronous_overlap_and_preflight_failure() {
        let mut initial = [GossipChunkSoA64 {
            known_mask: [0; 64], spreading_mask: [0; 64], active_spreader_lanes: 0,
            epoch_rev: 1, district_id: 0, _pad: [0; 50],
        }; 4];
        initial[0].known_mask[0] = u64::MAX;
        initial[0].spreading_mask[0] = 1 << 63;
        initial[0].active_spreader_lanes = 1;
        let chain = [[0, 64], [64, 129], [129, 255]];
        let reversed = [chain[2], chain[1], chain[0]];
        for ticks in [0, 1, 2, 3, 4, 255] {
            for venues in [&chain, &reversed] {
                let mut chunks = initial;
                let (rounds, _) = stable_gossip_reach(&mut chunks, venues, ticks).unwrap();
                assert_eq!(rounds, ticks.min(4));
                for (step, actor) in [0, 64, 129, 255].into_iter().enumerate() {
                    let expected = if step <= ticks as usize { 1 << 63 } else { 0 };
                    let chunk = &chunks[actor >> 6];
                    assert_eq!(chunk.spreading_mask[actor & 63], expected);
                    assert_eq!(chunk.known_mask[actor & 63], if actor == 0 { u64::MAX } else { expected });
                }
            }
        }
        let mut chunks = initial;
        assert_eq!(stable_gossip_reach(&mut chunks, &[[0, 64], [129, 255]], 255), Some((1, 10)));
        for bad in [[129, 129], [129, 256]] {
            let mut chunks = initial;
            assert!(stable_gossip_reach(&mut chunks, &[[0, 64], bad], 1).is_none());
            assert_eq!(chunks[1].known_mask, [0; 64]);
        }
        initial[0].known_mask[0] = 0;
        assert!(stable_gossip_reach(&mut initial, &chain, 1).is_none());
    }

    #[test]
    fn test_w3_abelian_subjective_logic_zero_woozle_permutations_withdraw_and_revoke() {
        let wits = [(2u32, 31usize), (17u32, 64usize), (45u32, 111usize)];
        let perms = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
        let empty = AbelianBelief16 { log_disbelief_q16: 0, hop_and_flags: 0, root_slot: 9, witness_mask: 0 };
        let fold = |order: &[usize]| {
            let (mut b, mut rows) = (empty, [WitnessRow8::default(); 64]);
            for &i in order {
                assert_eq!(abelian_corroborate(&mut b, &mut rows, wits[i].0, wits[i].1), Ok(true));
            }
            let once = b;
            for &i in order {
                assert_eq!(abelian_corroborate(&mut b, &mut rows, wits[i].0, wits[i].1), Ok(false));
            }
            assert_eq!(b, once);
            (b, rows)
        };
        let all = fold(&perms[0]).0;
        for p in &perms[1..] {
            assert_eq!(fold(p).0, all);
        }
        // Withdrawing in any order leaves the sum of the others.
        for [x, y, z] in perms {
            let (mut b, rows) = fold(&[0, 1, 2]);
            assert!(abelian_withdraw(&mut b, &rows, wits[x].0).unwrap() && !abelian_withdraw(&mut b, &rows, wits[x].0).unwrap());
            assert_eq!(b.log_disbelief_q16, fold(&[y, z]).0.log_disbelief_q16);
            assert!(abelian_withdraw(&mut b, &rows, wits[y].0).unwrap() && abelian_withdraw(&mut b, &rows, wits[z].0).unwrap());
            assert_eq!(b, empty);
        }

        let mut tbl = vec![0u64; 1024];
        let gen_old = 100u64;
        let gen_aliased_16 = gen_old + 65_536;
        tbl[7] = pack_root_epoch(false, gen_aliased_16, 7).unwrap();
        assert!(!is_descendant_valid(&tbl, root_binding(7, gen_old)));
        assert!(is_descendant_valid(&tbl, root_binding(7, gen_aliased_16)));
        tbl[7] |= 1u64 << 63;
        assert!(!is_descendant_valid(&tbl, root_binding(7, gen_aliased_16)));

        let mut cr = CitizenRumor4 { district_epoch: 1, heard_mask: 0 };
        citizen_mark_heard_in_district(&mut cr, 1, 9);
        assert!(citizen_has_heard_in_district(&mut cr, 1, 9, 1 << 9));
        for other in [25, 41, 57] {
            assert!(!citizen_has_heard_in_district(&mut cr, 1, other, 1 << 9)); // same bit, another rumor
        }
        assert!(!citizen_has_heard_in_district(&mut cr, 2, 9, 1 << 9));
        assert!(!citizen_has_heard_in_district(&mut cr, 1, 9, 1 << 9)); // back home: a new visit
    }

    #[test]
    fn test_w3_witnesses_keep_their_own_ordinal_and_the_65th_uses_the_exact_fold() {
        let mut b = AbelianBelief16 { log_disbelief_q16: 0, hop_and_flags: 0, root_slot: 9, witness_mask: 0 };
        let mut rows = [WitnessRow8::default(); 64];
        // Keys 1 and 65 share their low six bits. Both count, and withdrawing one keeps the other.
        assert_eq!(abelian_corroborate(&mut b, &mut rows, 1, 64), Ok(true));
        assert_eq!(abelian_corroborate(&mut b, &mut rows, 65, 96), Ok(true));
        let (half, three_quarters) = (NEG_LOG2_DISBELIEF_LUT[64], NEG_LOG2_DISBELIEF_LUT[96]);
        assert_eq!((b.witness_mask, b.log_disbelief_q16), (3, half + three_quarters));
        assert!(abelian_withdraw(&mut b, &rows, 1).unwrap());
        assert_eq!((b.witness_mask, b.log_disbelief_q16), (2, three_quarters));
        // The freed ordinal goes to the next witness.
        assert_eq!(abelian_corroborate(&mut b, &mut rows, 129, 10), Ok(true));
        assert_eq!((b.witness_mask, rows[0].key), (3, 129));

        // Fill the set. The 65th witness changes nothing here, and the exact fold counts it.
        let mut proofs = vec![(65u32, 96u8), (129, 10)];
        for i in 0..62u32 {
            let (key, support_idx) = (1_000 + i * 64, (i * 2) as u8);
            assert_eq!(abelian_corroborate(&mut b, &mut rows, key, support_idx as usize), Ok(true));
            proofs.push((key, support_idx));
        }
        let ordered_sum = |proofs: &mut Vec<(u32, u8)>| {
            proofs.sort_unstable();
            let mut unique = proofs.clone();
            unique.dedup();
            let keys: Vec<_> = unique.iter().map(|&(key, _)| key.to_be_bytes()).collect();
            let direct: Vec<_> = unique.iter().zip(&keys).map(|(&(_, bin), key)| {
                WitnessProof { revision: 1, key, support_q15: (bin as u16) << 8 }
            }).collect();
            let offers: Vec<_> = proofs.iter().map(|p| {
                let i = unique.binary_search(p).unwrap();
                (i as u32, direct[i])
            }).collect();
            let roots = [pack_root_epoch(false, 1, 0).unwrap()];
            ProofCut::checked(&roots, root_binding(0, 1), &direct, false).unwrap().fold_ordered(offers.iter().copied()).unwrap()
        };
        assert_eq!(ordered_sum(&mut proofs), b.log_disbelief_q16 as u64);
        let full = b;
        assert_eq!(abelian_corroborate(&mut b, &mut rows, 7, 64), Err(BeliefError::CountedSetFull));
        assert_eq!(abelian_corroborate(&mut b, &mut rows, 65, 96), Ok(false));
        assert_eq!((b, b.witness_mask), (full, u64::MAX));
        proofs.extend([(7, 64), (65, 96)]);
        assert_eq!(ordered_sum(&mut proofs), (full.log_disbelief_q16 + half) as u64);
        // The player-claim cap is a view: withdrawals still subtract from the full sum.
        assert_eq!((read_log_disbelief(&b, true), read_log_disbelief(&b, false)), (65_535, full.log_disbelief_q16));
        assert!(abelian_withdraw(&mut b, &rows, 65).unwrap());
        assert_eq!(b.log_disbelief_q16, full.log_disbelief_q16 - three_quarters);
    }

    #[test]
    fn test_w3_root_table_of_512_entries_and_misplaced_entries() {
        let mut tbl = vec![0u64; 512];
        tbl[88] = pack_root_epoch(false, 5, 88).unwrap();
        assert!(is_descendant_valid(&tbl, root_binding(88, 5)));
        assert!(!is_descendant_valid(&tbl, root_binding(600, 5))); // past the ML table, and 600 - 512 = 88
        tbl[89] = tbl[88];
        assert!(!is_descendant_valid(&tbl, root_binding(89, 5))); // the entry names slot 88
        assert!(!is_descendant_valid(&tbl, root_binding(0, 0))); // empty head
        for high in 10..16 {
            assert!(!is_descendant_valid(&tbl, root_binding(88 | (1 << high), 5)));
        }
        for reserved in 48..63 {
            tbl[88] = pack_root_epoch(false, 5, 88).unwrap() | (1 << reserved);
            assert!(!is_descendant_valid(&tbl, root_binding(88, 5)));
        }
        assert_eq!(pack_root_epoch(false, 0, 0), None);
        assert_eq!(pack_root_epoch(false, 1 << 35, 1), None);
        assert_eq!(pack_root_epoch(false, 1, 8192), None);
        assert_eq!(pack_root_epoch(false, (1 << 35) - 1, 8191), Some((1 << 48) - 1));
        let mut r = CitizenRumor4 { district_epoch: 1, heard_mask: 1 };
        citizen_mark_heard_in_district(&mut r, 2, 64);
        assert!(!citizen_has_heard_in_district(&mut r, 1, 64, 1));
        assert_eq!(r, CitizenRumor4 { district_epoch: 1, heard_mask: 1 });
    }

    #[test]
    fn test_w3_projection_binds_the_current_fact_revision_and_recipient() {
        let root = RootBinding { table_slot: 1, fact_slot: 8191, gen35: 91 };
        let mut roots = [0, pack_root_epoch(false, 91, 8191).unwrap()];
        let first = WitnessProof { key: b"A", revision: 1, support_q15: 24_576 };
        let second = WitnessProof { key: b"B", revision: 1, support_q15: 16_384 };
        let direct = [first, second];
        let (mut b, mut rows) = (
            AbelianBelief16 { log_disbelief_q16: 0, root_slot: 1, hop_and_flags: 0, witness_mask: 0 },
            [WitnessRow8::default(); 2],
        );
        assert!(ProofCut::checked(&roots, root_binding(1, 91), &direct, true).is_err());
        let claim = ProofCut::checked(&roots, root, &direct, true).unwrap();
        let mut current = claim.bind(&mut b, &mut rows, &[0]).unwrap();
        assert_eq!(current.project_q15(), 16_383);
        assert_eq!(current.corroborate(1, second), Ok(true));
        assert_eq!(current.project_q15(), claim.project_ordered([(0, first), (1, second)]).unwrap());
        assert_eq!(current.withdraw(0), Ok(true));
        assert_eq!(current.project_q15(), 16_383); // exact half still capped
        // A narrower recipient sees only A. Its authority changes to revision 2.
        // The previous owner's B row must not survive, even when its ordinal fits.
        let revised = [WitnessProof { revision: 2, support_q15: 8192, ..first }];
        let narrow = ProofCut::checked(&roots, root, &revised, false).unwrap();
        let mut current = narrow.bind(&mut b, &mut rows, &[0]).unwrap();
        assert_eq!(current.corroborate(0, first), Ok(false)); // stale relay
        assert_eq!(current.corroborate(1, second), Err(BeliefError::BadProof));
        assert_eq!(current.project_q15(), 8192);
        assert_eq!(narrow.project_ordered([(0, first), (0, revised[0])]), Ok(8192));
        assert_eq!(b.witness_mask, 1);
        assert_eq!(rows[1], WitnessRow8::default());
        roots[1] |= 1 << 63;
        assert!(ProofCut::checked(&roots, root, &revised, false).is_err());
        roots[1] = pack_root_epoch(false, 92, 8191).unwrap();
        assert!(ProofCut::checked(&roots, root, &revised, false).is_err());
        let fresh = ProofCut::checked(&roots, RootBinding { gen35: 92, ..root }, &[], false).unwrap();
        assert_eq!(fresh.bind(&mut b, &mut rows, &[]).unwrap().project_q15(), 0);
        assert_eq!(rows, [WitnessRow8::default(); 2]);
    }

    #[test]
    fn test_w3_issued_proof_conflicts_and_exact_rows() {
        // Positive revision 2, full key length 2 and Q15 half, all little-endian.
        let raw = [2, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 64, 0, 0, 65, 66];
        let proof = WitnessProof::decode(&raw, 2).unwrap();
        assert_eq!((proof.key, proof.revision, proof.support_q15), (&b"AB"[..], 2, 16_384));
        for end in 0..raw.len() {
            assert!(WitnessProof::decode(&raw[..end], 2).is_err());
        }
        for (byte, value) in [(0, 0), (8, 0), (8, 1), (11, 255), (13, 128), (14, 1), (15, 1)] {
            let mut bad = raw;
            bad[byte] = value;
            assert!(WitnessProof::decode(&bad, usize::MAX).is_err());
        }
        assert!(WitnessProof::decode(&raw, 1).is_err());
        let roots = [pack_root_epoch(false, 1, 0).unwrap()];
        let other = WitnessProof { key: b"B", support_q15: 24_576, ..proof };
        let direct = [proof, other];
        for bad in [[proof, proof], [other, proof]] {
            assert!(ProofCut::checked(&roots, root_binding(0, 1), &bad, false).is_err());
        }
        assert!(ProofCut::checked(&roots, root_binding(0, 2), &direct, false).is_err());
        let cut = ProofCut::checked(&roots, root_binding(0, 1), &direct, false).unwrap();
        let empty = AbelianBelief16 { log_disbelief_q16: 0, hop_and_flags: 0, root_slot: 0, witness_mask: 0 };
        for bad in [
            WitnessProof { support_q15: 16_385, ..proof }, // same LUT bin
            WitnessProof { support_q15: 1, ..proof },
            WitnessProof { revision: 3, ..proof },
            other,
        ] {
            for order in [[proof, bad], [bad, proof]] {
                let (mut b, mut rows) = (empty, [WitnessRow8::default(); 2]);
                let mut current = cut.bind(&mut b, &mut rows, &[]).unwrap();
                for p in order {
                    let before = (*current.cell, current.rows.to_vec());
                    let result = current.corroborate(0, p);
                    if p != proof {
                        assert!(result.is_err());
                        assert_eq!((*current.cell, current.rows.to_vec()), before);
                    }
                }
                assert_eq!(b.log_disbelief_q16, 65_536);
                assert!(cut.fold_ordered([(0, order[0]), (0, order[1])]).is_err());
            }
        }
        let stale = WitnessProof { revision: 1, support_q15: 1, ..proof };
        let (mut b, mut rows) = (empty, [WitnessRow8::default(); 2]);
        let offers = [(0, stale), (0, proof), (0, proof), (1, other)];
        let mut current = cut.bind(&mut b, &mut rows, &[]).unwrap();
        for (i, (key, p)) in offers.iter().copied().enumerate() {
            assert_eq!(current.corroborate(key, p), Ok(i == 1 || i == 3));
        }
        assert_eq!(cut.fold_ordered(offers.iter().copied()), Ok(b.log_disbelief_q16 as u64));
        assert_eq!(cut.fold_ordered([(1, other), (0, proof)]), Err(BeliefError::Unordered));
        let bytes = [0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 2, 0];
        assert!(cut.check_saved_rows(&b, &bytes, &[0, 1]));
        for end in 0..bytes.len() {
            assert!(!cut.check_saved_rows(&b, &bytes[..end], &[0, 1]));
        }
        let mut bad = bytes;
        bad.swap(6, 14); // same total, live set and mask, swapped contributions
        assert!(!cut.check_saved_rows(&b, &bad, &[0, 1]));
        assert!(!cut.check_saved_rows(&b, &bytes, &[1, 1]));
        let before = (b, rows);
        assert_eq!(abelian_corroborate(&mut b, &mut rows, 0, 63), Err(BeliefError::ConflictingProof));
        assert_eq!(abelian_corroborate(&mut b, &mut rows, 1, 128), Err(BeliefError::BadProof));
        assert_eq!(abelian_withdraw(&mut b, &rows[..1], 0), Err(BeliefError::BadCountedSet));
        assert_eq!((b, rows), before);
        b.log_disbelief_q16 = 0;
        assert_eq!(abelian_withdraw(&mut b, &rows, 0), Err(BeliefError::BadCountedSet));
        assert_eq!(b.witness_mask, 3);
    }

    #[test]
    fn test_w3_ordered_fold_exceeds_u32_without_saturation_or_echo() {
        let keys: Vec<_> = (0..10_000u32).map(u32::to_be_bytes).collect();
        let direct: Vec<_> = keys.iter().map(|k| WitnessProof { key: k, revision: 1, support_q15: 32_767 }).collect();
        let roots = [pack_root_epoch(false, 1, 0).unwrap()];
        let cut = ProofCut::checked(&roots, root_binding(0, 1), &direct, false).unwrap();
        let duplicated: Vec<_> = direct.iter().enumerate().flat_map(|(i, &p)| [(i as u32, p); 3]).collect();
        assert_eq!(cut.fold_ordered(duplicated.iter().copied()), Ok(4_587_520_000));
        let mut b = AbelianBelief16 { log_disbelief_q16: 0, hop_and_flags: 0, root_slot: 0, witness_mask: 0 };
        let mut rows = [WitnessRow8::default(); 64];
        let mut ids: Vec<_> = (0..65).collect();
        let before = (b, rows);
        assert_eq!(cut.rebuild(&mut b, &mut rows, &ids), Err(BeliefError::CountedSetFull));
        assert_eq!((b, rows), before);
        ids.remove(13);
        cut.rebuild(&mut b, &mut rows, &ids).unwrap();
        assert_eq!(b.witness_mask, u64::MAX);
        assert_eq!(b.log_disbelief_q16 as u64, cut.fold_ordered(duplicated[..64 * 3].iter().copied()).unwrap());
        assert!(!abelian_withdraw(&mut b, &rows, 13).unwrap());
        assert!(abelian_withdraw(&mut b, &rows, 64).unwrap());
        let before = (b, rows);
        ids[63] = u32::MAX;
        assert_eq!(cut.rebuild(&mut b, &mut rows, &ids), Err(BeliefError::BadProof));
        assert_eq!((b, rows), before);
    }

    #[test]
    fn test_w3_player_claim_after_every_q15_rounding_boundary() {
        // Independent Decimal(precision=50) reference over 2^20 inputs. Start v=1,
        // emit min(32767, round(32768*(1-v))) as LE16, advance v *= 2^(-1/65536).
        // The closest rounding boundary is 1.84e-7 Q15 units away, at x=139941.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for log in 0..(16 * 65_536) {
            let q = belief_q15(log, false);
            assert_eq!(belief_q15(log, true), q.min(16_383));
            for byte in q.to_le_bytes() {
                hash = (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        assert_eq!(hash, 0x8002_d896_2deb_284e);
        for log in [65_535, 65_536, 65_537, u64::MAX] {
            assert_eq!(belief_q15(log, true), 16_383);
        }
        assert_eq!(belief_q15(65_535, false), 16_384);
        assert_eq!(belief_q15(u64::MAX, false), 32_767);
    }

    #[test]
    fn test_w4_governor_causal_barrier_and_u64_40yr_no_wrap() {
        let mut gov = GovDirV2::new();
        let t_40yr = 10_000_000_000u64;
        gov.kernel_rate[0] = 20;
        gov.kernel_causal_barrier_sec[0] = t_40yr + 77;
        let (ops, hits) = gov.step_analytical_guarded(0, t_40yr, 183).unwrap();
        assert_eq!(ops, 2);
        assert_eq!(hits, 1);
        assert_eq!(gov.kernel_state[0], 77 * 20 + 106 * 10);
        assert_eq!(gov.kernel_rate[0], 10);

        assert_eq!(joint_activity_flow_q16(65_536, 999, 48, 999, 64, 999, 64), Err(FlowError::MandatoryOverload));
        assert_eq!(joint_activity_flow_q16(30 * 65_536, 6, 48, 16, 64, 8, 64), Ok(4 * 65_536));
    }

    #[test]
    fn w4_opening_and_final_barriers_and_overflow_are_exact() {
        for barrier in [9, 10, 11, 14, 15, u64::MAX] {
            for steps in [0, 1, 4] {
                let mut g = GovDirV2::new();
                g.kernel_rate[0] = 20;
                g.kernel_causal_barrier_sec[0] = barrier;
                let (_, hits) = g.step_analytical_guarded(0, 10, steps).unwrap();
                let want = (10..10 + steps).map(|t| if t < barrier { 20 } else { 10 }).sum::<i64>();
                assert_eq!(g.kernel_state[0], want);
                assert_eq!(hits, u64::from(barrier <= 10 + steps));
                assert_eq!(g.kernel_rate[0], if hits == 1 { 10 } else { 20 });
            }
        }
        let mut g = GovDirV2::new();
        g.kernel_state[0] = i64::MAX - 20;
        g.kernel_rate[0] = 20;
        g.kernel_causal_barrier_sec[0] = 11;
        assert_eq!(g.step_analytical_guarded(0, 10, 2), None); // second segment
        assert_eq!(g.step_analytical_guarded(0, u64::MAX, 1), None);
        assert_eq!((g.kernel_state[0], g.kernel_rate[0], g.kernel_causal_barrier_sec[0]), (i64::MAX - 20, 20, 11));
        assert_eq!(g.step_analytical_guarded(0, 10, 1), Some((1, 1)));
        assert_eq!(g.kernel_state[0], i64::MAX);
    }

    #[test]
    fn w4_frozen_suffix_counts_match_every_second_and_byte() {
        let mut rng = SplitMix64::new(0x4_5107);
        for active in [0, 1, 127, 511, 512] {
            let mut wheel = BlockMinWheel400::new(100);
            let dates: [u64; 512] = std::array::from_fn(|_| 95 + rng.next_u64() % 300);
            for b in 0..8 {
                wheel.encode_block(b, 100, |i| if i < active { dates[i] } else { u64::MAX });
            }
            let (window, _) = wheel.reserve(400).unwrap();
            let mut fast = [ActiveNeedResidual7 { rem: [251; 7] }; 512];
            let mut slow = fast;
            let (counts, visits) = window.carry_frozen::<270>(100, &mut fast).unwrap();
            assert_eq!(visits, 2 * window.len as u64 + 270);
            for (offset, n) in counts.into_iter().enumerate() {
                let now = 100 + offset as u64;
                let exact = dates[..active].iter().filter(|&&t| t <= now).count() as u16;
                assert_eq!(n, exact);
                assert_eq!(window.carry(now, &mut slow).0, u64::from(exact));
            }
            assert_eq!(fast, slow);
            assert_eq!(window.carry_frozen::<32>(370, &mut fast), None);
            if window.len > 0 { assert_eq!(window.carry_frozen::<32>(99, &mut fast), None); }
            assert_eq!(fast, slow);
        }
        // Never turn a dormant sentinel into a finite delta near u64::MAX.
        let mut wheel = BlockMinWheel400::new(u64::MAX - 10);
        wheel.encode_block(0, u64::MAX - 10, |i| if i == 0 { u64::MAX - 1 } else { u64::MAX });
        assert_eq!(wheel.reserve(u64::MAX).unwrap().0.len, 1);
    }

    #[test]
    fn w4_admission_inverse_matches_exact_wide_prefix_search() {
        // Separately evaluate every resource by wide ceil multiplication,
        // including discontinuities. This oracle assumes no quotient formula.
        let reference = |request: u32, rate: [u32; 3], cap: [u32; 3], cuts: &[FlowCut]| {
            let fits = |f: u32| (0..3).all(|i| {
                let fixed: u128 = cuts.iter().filter(|c| c.at_u <= f).map(|c| u128::from(c.cost[i])).sum();
                fixed + (u128::from(rate[i]) * u128::from(f) + 65_535) / 65_536 <= u128::from(cap[i])
            });
            if !fits(ONE_X) { return Err(FlowError::MandatoryOverload); }
            let (mut lo, mut hi) = (ONE_X, request.clamp(ONE_X, MAX_FLOW));
            while lo < hi {
                let mid = (lo + hi + 1) / 2;
                if fits(mid) { lo = mid; } else { hi = mid - 1; }
            }
            Ok(lo)
        };
        let mut rng = SplitMix64::new(0x4_a11c);
        for t in 0..4096 {
            let rate = std::array::from_fn(|_| if t % 5 == 0 { rng.next_u32() } else { rng.next_u32() % 12 });
            let cap = if t % 5 == 0 { [u32::MAX; 3] } else { [56, 96, 256] };
            let mut cuts = [FlowCut { at_u: 0, cost: [0; 3] }; 8];
            for c in &mut cuts {
                c.at_u = rng.next_u32() % (MAX_FLOW + 1);
                c.cost = std::array::from_fn(|_| rng.next_u32() % 30);
            }
            cuts.sort_unstable_by_key(|c| c.at_u);
            let req = if t % 11 == 0 { u32::MAX } else { rng.next_u32() % (MAX_FLOW + 1) };
            assert_eq!(admit_flow(req, rate, cap, &cuts), reference(req, rate, cap, &cuts));
        }
        assert_eq!(admit_flow(u32::MAX, [u32::MAX; 3], [u32::MAX; 3], &[]), Ok(ONE_X));
        assert_eq!(admit_flow(u32::MAX, [0; 3], [0; 3], &[]), Ok(MAX_FLOW));
        assert_eq!(admit_flow(0, [1; 3], [1; 3], &[]), Ok(ONE_X));
    }

    #[test]
    fn w4_whole_charges_straddle_mandatory_floor() {
        for i in 0..3 {
            let caps = [48, 48, 64];
            let mut first = FlowCut { at_u: ONE_X + 1, cost: [0; 3] };
            first.cost[i] = caps[i];
            let mut second = first;
            second.cost[i] = 1;
            assert_eq!(admit_flow(MAX_FLOW, [0; 3], caps, &[first, second]), Ok(ONE_X));
            first.at_u = ONE_X;
            assert_eq!(admit_flow(MAX_FLOW, [0; 3], caps, &[second, first]), Err(FlowError::UnorderedCuts));
            second.at_u = ONE_X;
            assert_eq!(admit_flow(MAX_FLOW, [0; 3], caps, &[first, second]), Err(FlowError::MandatoryOverload));
        }
        // Eight aligned 365x realms each owe seven crossings at 1x.
        let cut = FlowCut { at_u: ONE_X, cost: [8 * 7, 0, 0] };
        assert_eq!(admit_flow(ONE_X, [1, 0, 0], [56, 96, 256], &[cut]), Err(FlowError::MandatoryOverload));
    }

    #[test]
    fn w4_replaced_urgent_deadline_does_not_fire_early() {
        let mut gov = GovDirV2::new();
        gov.kernel_rate[2] = 10;
        gov.schedule(2, 10, 9);
        gov.schedule(2, 10, 4108);
        assert_eq!(gov.due_mask, 0);
        gov.due_mask |= 1 << 2; // poison a nomination separately
        for now in [10u64, 11, 12, 4107] {
            gov.tick_v2(now, u128::from(now) * UNITS_PER_SECOND, now);
            assert_eq!(gov.kernel_state[2], 0);
            assert_eq!(gov.kernel_min_sec[2], 4108);
        }
        gov.tick_v2(4108, 4108 * UNITS_PER_SECOND, 4108);
        assert_eq!(gov.kernel_state[2], 41_080);
        gov.schedule(2, 4108, u64::MAX);
        gov.tick_v2(4199, 4199 * UNITS_PER_SECOND, 4199);
        assert_eq!(gov.kernel_state[2], 41_080);
        assert_eq!(compute_t_hit_sec(42, 100, 100, 0), 42);
        assert_eq!(compute_t_hit_sec(42, 99, 100, 0), 42);
        assert_eq!(compute_t_hit_sec(42, 101, 100, 0), u64::MAX);
    }

    #[test]
    fn w4_residual_owner_binding_is_injective_and_funded() {
        let mut wheel = BlockMinWheel400::new(100);
        for b in 0..400 {
            wheel.encode_block(b, 100, |i| if i < 511 || i == 512 { 105 } else { 106 });
        }
        let (window, _) = wheel.reserve(105).unwrap();
        assert_eq!(window.len, 512);
        assert_eq!((window.owners[0], window.owners[511]), (1, 513));
        assert!(window.owners.windows(2).all(|w| w[0] < w[1]));
        let mut pool = [ActiveNeedResidual7 { rem: [0; 7] }; 512];
        assert_eq!(window.carry(104, &mut pool).0, 0);
        assert_eq!(window.carry(105, &mut pool).0, 512);
        assert!(pool.iter().all(|r| r.rem[0] == 1));
        assert!(wheel.reserve(106).is_none());
        assert_eq!(wheel.visit_due(106, |_| {}).0, 25_600);
        // A newly encoded block must be nominated without manual mask edits.
        wheel.encode_block(399, 100, |_| 101);
        assert_eq!(wheel.visit_due(101, |_| {}).0, 64);
        wheel.encode_block(399, 100, |_| u64::MAX);
        assert_eq!(wheel.visit_due(101, |_| {}).0, 0);
    }

    #[test]
    fn w4_cohort_ranges_and_issued_tickets_never_wrap() {
        let run = CohortFlowRun24 {
            first_id: 5, len: 16, next_due_sec: 100, exc_mask_idx: u16::MAX,
            rate_profile: 1, flags: 0,
        };
        for (first_id, len) in [(0, 1), (1, 0), (1, 1025), (0x7fff_ffff, 2),
            (0x8000_7fff, 2), (u32::MAX - 1, 3)]
        {
            assert_eq!(split_cohort_run(CohortFlowRun24 {first_id, len, ..run}, &[first_id]),
                Err(CohortSplitError::InvalidInterval));
        }
        let base = (1u64 << 32) - 2;
        let out = split_ticketed_run(run, base, &[6, 9, 10]).unwrap();
        let tickets = out.map(|opt| opt.map(|(r, t)| (r.first_id, t)));
        assert_eq!(tickets, [Some((5, base)), Some((7, base + 2)), Some((11, base + 6)), None]);
        assert_eq!(split_ticketed_run(run, u64::MAX - 14, &[6]), Err(CohortSplitError::TicketOverflow));
    }

    #[test]
    fn test_w4_wheels_nominate_every_due_kernel_over_steps_jumps_and_block_edges() {
        let mut rng = SplitMix64::new(0x40);
        let mut gov = GovDirV2::new();
        let mut now = 4_090u64;
        let mut fired = [0u64; 40];
        for k in 0..40 {
            gov.kernel_rate[k] = 1;
            gov.kernel_last_local_sec[k] = now;
            // Dues just past each edge: 64 s, 4,096 s and one revolution further.
            let due = now + [1, 5, 6, 7, 63, 64, 65, 4_095, 4_096, 4_097, 8_200][k % 11];
            gov.schedule(k, now, due);
        }
        let mut model = gov.kernel_min_sec;
        for step in 0..20_000 {
            now += if step % 50 == 49 { 1 + rng.next_u64() % 9_000 } else { 1 };
            gov.tick_v2(now, u128::from(now) * UNITS_PER_SECOND, now);
            for k in 0..40 {
                if model[k] <= now {
                    fired[k] += 1;
                    model[k] = now + 16 + (k as u64 & 15) * 4;
                }
            }
            assert_eq!(gov.kernel_min_sec, model, "at {now}");
            assert_eq!(gov.next_global_cross_u128, u128::from(*model.iter().min().unwrap()) * UNITS_PER_SECOND);
        }
        assert!(fired.iter().all(|&f| f > 200));
        // Every kernel integrated exactly the time up to its last service.
        for k in 0..40 {
            assert_eq!(gov.kernel_state[k] as u64, gov.kernel_last_local_sec[k] - 4_090);
        }
    }

    #[test]
    fn test_w4_cohort_split_at_up_to_three_exclusions_and_t_hit() {
        let run = CohortFlowRun24 {
            first_id: 10_000,
            len: 1_024,
            next_due_sec: 50_000,
            exc_mask_idx: u16::MAX,
            rate_profile: 1,
            flags: 0,
        };
        let ids = |parts: [Option<CohortFlowRun24>; 4]| -> Vec<(u32, u32)> {
            parts.iter().flatten().map(|r| (r.first_id, r.len)).collect()
        };
        let (parts, runs) = split_cohort_run(run, &[10_300]).unwrap();
        assert_eq!((runs, ids(parts)), (2, vec![(10_000, 300), (10_301, 723)]));
        // Three separate holes leave four runs, with every field but the range unchanged.
        let (parts, runs) = split_cohort_run(run, &[10_001, 10_300, 11_000]).unwrap();
        assert_eq!((runs, ids(parts)), (4, vec![(10_000, 1), (10_002, 298), (10_301, 699), (11_001, 23)]));
        assert!(parts.iter().flatten().all(|r| CohortFlowRun24 { first_id: 10_000, len: 1_024, ..*r } == run));
        // Holes at both ends and side by side leave fewer.
        let (parts, runs) = split_cohort_run(run, &[10_000, 10_001, 11_023]).unwrap();
        assert_eq!((runs, ids(parts)), (1, vec![(10_002, 1_021)]));
        let last = CohortFlowRun24 { first_id: u32::MAX, len: 1, ..run };
        assert_eq!(split_cohort_run(last, &[u32::MAX]), Err(CohortSplitError::InvalidInterval));
        let final_legal = CohortFlowRun24 { first_id: u32::MAX - 1, ..last };
        assert_eq!(split_cohort_run(final_legal, &[u32::MAX - 1]).unwrap().1, 0);

        let masked = CohortFlowRun24 { exc_mask_idx: 0, ..run };
        assert_eq!(split_cohort_run(masked, &[10_300]), Err(CohortSplitError::HasMask));
        for bad in [&[][..], &[9_999], &[11_024], &[10_002, 10_001], &[10_001, 10_001], &[10_001, 10_003, 10_005, 10_007]] {
            assert_eq!(split_cohort_run(run, bad), Err(CohortSplitError::BadExclusions));
        }

        let t_hit = compute_t_hit_sec(1_000, 100 << 8, 20 << 8, 16 << 8);
        assert_eq!(t_hit, 1_005);
    }

    #[test]
    fn test_w4_block_min_wheel_heterogeneous_citizen_due_parity() {
        let base = 5_000_000_000u64;
        let mut wheel = BlockMinWheel400::new(base);
        // Set ONLY 7 specific citizens in block 3 to be due at t = 1..=7 (NOT all 64!).
        for l in 0..7usize {
            wheel.citizen_due_delta_s[3 * 64 + l * 5] = (l + 1) as u16;
        }
        wheel.block_min_due_sec[3] = base + 1;
        wheel.l1_due_mask[0] = 1u64 << 3;
        let mut res = [ActiveNeedResidual7 { rem: [0; 7] }; 512];
        let (window, _) = wheel.reserve(base + 10).unwrap();
        for t in 0..=10u64 {
            let (cnt, _) = window.carry(base + t, &mut res);
            assert_eq!(cnt, t.min(7));
        }
    }

    #[test]
    fn test_w4_due_times_past_65535_seconds_are_never_early_or_missed() {
        let start = 5_000_000_000u64;
        let edges = [1, 65_533, 65_534, 65_535, 65_536, 65_537, 131_069, 131_070, 131_071, 200_000, 5_000_000];
        let due: Vec<u64> = (0..400 * 64).map(|i| start + edges[i % edges.len()] + (i as u64 / 64) % 3).collect();
        let mut wheel = BlockMinWheel400::new(start);
        for b in 0..400 {
            wheel.encode_block(b, start, |i| due[i]);
        }
        wheel.l1_due_mask = [u64::MAX; 7];
        let mut times: Vec<u64> = edges.iter().flat_map(|e| e - 1..e + 4).chain((0..260_000).step_by(9_973)).collect();
        times.sort_unstable();
        for t in times {
            let now = start + t;
            wheel.refresh_anchors(now, |i| due[i]);
            let want = due.iter().filter(|d| **d <= now).count() as u64;
            assert_eq!(wheel.visit_due(now, |_| {}).0, want, "at {t}");
        }
    }

    #[test]
    fn test_w4_hermite_27x2p47_exhaustive_all_786432_points_zero_errors() {
        for x in 0..(12 * 65_536) {
            let exact = hermite_logistic_q16_exact(x);
            let fast = hermite_logistic_q16_fast(x);
            assert_eq!(fast, exact, "Hermite M_27 mismatch at x={}", x);
        }
        for &x in &[i32::MIN, -1_000_000, -786_432, -786_431, -24_576, -1, 0, 1, 786_432, i32::MAX] {
            assert_eq!(hermite_logistic_q16_fast(x), hermite_logistic_q16_exact(x));
        }
    }

    #[test]
    fn test_run_all_w1_to_w4_invariants() {
        let reports = run_all();
        assert_eq!(reports.len(), 4);
        for r in &reports {
            assert!(r.invariant_ok, "{} failed invariant: {}", r.id, r.notes);
        }
    }
}

