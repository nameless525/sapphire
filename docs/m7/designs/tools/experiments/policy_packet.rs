#![forbid(unsafe_code)]
//! D21 feed-forward packet on pinned, normalized snapshots (`CG6 v3-MonarchL1`).
//! rustc --edition=2021 -O policy_packet.rs -o /tmp/policy-packet
//! No flags verifies the differential. --bench adds paired CPU trials.
//! Pure safe Rust (`#![forbid(unsafe_code)]`), `384 B` of anchor scratch
//! (`PacketScratch384`), an ingress `obs.clamp(-31, 31)` guard, and one-pass exact input
//! deduplication through a 32-entry direct table. The measured ARM64 frame is 560 B (`sub sp`):
//! anchors, the 64 B hidden row, the 32 B direct table and temporaries. Another 128 B holds
//! saved registers. Both figures exclude the frames of its callees.
use std::{hint::black_box, mem::size_of, time::Instant};

type Obs = [i8; 128];
type Hidden = [i8; 64];
type Logits = [i16; 32];

// Folded bias and scale include signed FiLM steps. Each column of codes
// addresses 32 outputs in its own half (L1/L2) or the entire logit head.
struct Layer<const G: usize, const N: usize> {
    codes: [[u8; 32]; G],
    bias: [i16; N],
    scale: [i16; N],
}

struct Model {
    first: Layer<32, 64>,
    second: Layer<16, 64>,
    head: Layer<16, 32>,
    rank: [u8; 192],
    shift: u8,
}

#[inline(always)]
fn nibble(x: u8, i: usize) -> i8 {
    ((x << (4 - 4 * (i & 1))) as i8) >> 4
}

#[inline(always)]
fn clamp_obs(obs: &Obs) -> Obs {
    obs.map(|v| v.clamp(-31, 31))
}

fn check_layer<const G: usize, const N: usize>(layer: &Layer<G, N>, extra: i32) -> bool {
    // 2 nonzeros per quartet, including the all-connected 64-input head.
    let bound = 62 * (G * 32 / N) as i32 + extra;
    layer.codes.iter().flatten().all(|&c| c < 32 || c == 128)
        && layer.scale.iter().all(|&s| s >= 0)
        && layer
            .bias
            .iter()
            .all(|&b| i32::from(b).abs() <= 14000 && i32::from(b).abs() + bound <= 16384)
}

impl Model {
    fn valid(&self) -> bool {
        self.shift <= 30
            && (0..384).all(|i| nibble(self.rank[i / 2], i) != -8)
            && check_layer(&self.first, 0)
            && check_layer(&self.second, 0)
            && check_layer(&self.head, rounded(388864, self.shift))
    }
}

#[inline(always)]
fn rounded(x: i32, shift: u8) -> i32 {
    if shift == 0 {
        x
    } else {
        ((i64::from(x) + (1i64 << (shift - 1))) >> shift) as i32
    }
}

// Scalar oracle uses explicit signed weights, multiplication, Euclidean division,
// and ingress observation clamping to `[-31, 31]`.
fn reference(model: &Model, raw_obs: &Obs) -> Logits {
    let obs = clamp_obs(raw_obs);
    fn project<const G: usize, const N: usize>(
        l: &Layer<G, N>,
        input: &[i8],
        out: usize,
        mut acc: i64,
    ) -> i64 {
        let groups = G * 32 / N;
        for k in out / 32 * groups..(out / 32 + 1) * groups {
            let code = l.codes[k][out % 32];
            if code == 128 {
                continue;
            }
            let sign = if code < 16 { 1 } else { -1 };
            let low = code as usize % 16;
            let x = &input[k * 4..];
            if low < 4 {
                acc += sign * i64::from(x[low]);
            } else {
                let (a, b) = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)][(low - 4) / 2];
                acc += sign * (i64::from(x[a]) + (1 - 2 * (low as i64 % 2)) * i64::from(x[b]));
            }
        }
        ((acc + i64::from(l.bias[out])) * i64::from(l.scale[out]) + 16384).div_euclid(32768)
    }
    fn hidden<const G: usize>(l: &Layer<G, 64>, input: &[i8]) -> Hidden {
        let row: [i64; 64] = std::array::from_fn(|j| project(l, input, j, 0).clamp(-31, 31));
        std::array::from_fn(|j| {
            let a = row[j % 32];
            let b = row[32 + j % 32];
            (if j < 32 { a + b } else { a - b }).div_euclid(2) as i8
        })
    }
    let h = hidden(&model.second, &hidden(&model.first, &obs));
    let rank = |i: usize| {
        let digit = i64::from((model.rank[i / 2] >> (4 * (i % 2))) & 15);
        if digit > 7 {
            digit - 16
        } else {
            digit
        }
    };
    std::array::from_fn(|j| {
        let mut sum = 0;
        for r in 0..4 {
            for k in 0..64 {
                sum += rank(256 + j * 4 + r) * rank(r * 64 + k) * i64::from(h[k]);
            }
        }
        let divisor = 1i64 << model.shift;
        project(&model.head, &h, j, (sum + divisor / 2).div_euclid(divisor)) as i16
    })
}

#[inline(always)]
fn clamped_quartet(x: &[i8], off: usize) -> [i8; 4] {
    [
        x[off].clamp(-31, 31),
        x[off + 1].clamp(-31, 31),
        x[off + 2].clamp(-31, 31),
        x[off + 3].clamp(-31, 31),
    ]
}

#[inline(always)]
fn clamped_obs_eq(a: &Obs, b: &Obs) -> bool {
    if a == b {
        return true;
    }
    for k in 0..32 {
        let off = 4 * k;
        if a[off..off + 4] != b[off..off + 4] && clamped_quartet(a, off) != clamped_quartet(b, off) {
            return false;
        }
    }
    true
}

#[inline(always)]
fn clamped_obs_diff_mask(x: &Obs, base: &Obs) -> u32 {
    if x == base {
        return 0;
    }
    let mut changed = 0u32;
    for k in 0..32 {
        let off = 4 * k;
        if x[off..off + 4] != base[off..off + 4] && clamped_quartet(x, off) != clamped_quartet(base, off)
        {
            changed |= 1u32 << k;
        }
    }
    changed
}

#[inline(always)]
fn fill_table([a, b, c, d]: [i8; 4], t: &mut [i8; 32]) {
    // Inputs are clamped observations in [-31, 31] or diffs in [-62, 62],
    // so pairwise sums/diffs stay strictly within [-124, 124] (never overflowing i8).
    debug_assert!(
        (-62..=62).contains(&a)
            && (-62..=62).contains(&b)
            && (-62..=62).contains(&c)
            && (-62..=62).contains(&d)
    );
    let pos = [
        a,
        b,
        c,
        d,
        a + b,
        a - b,
        a + c,
        a - c,
        a + d,
        a - d,
        b + c,
        b - c,
        b + d,
        b - d,
        c + d,
        c - d,
    ];
    for i in 0..16 {
        t[i] = pos[i];
        t[16 + i] = -pos[i];
    }
}

#[inline(always)]
fn table(q: [i8; 4]) -> [i8; 32] {
    let mut t = [0i8; 32];
    fill_table(q, &mut t);
    t
}

/// Branchless, bounds-check-free group accumulation: valid codes `0..=31` have sign bit 0
/// (`mask = 0xFF`), while skip code `128` (`0x80`) has sign bit 1 (`mask = 0x00`).
#[inline(always)]
fn add_group(row: &mut [i16; 32], t: [i8; 32], codes: &[u8; 32]) {
    for i in 0..32 {
        let code = codes[i];
        let mask = !((code as i8) >> 7);
        let val = t[(code & 31) as usize] & mask;
        row[i] += i16::from(val);
    }
}

#[inline(always)]
fn add_group_ref(row: &mut [i16; 32], t: &[i8; 32], codes: &[u8; 32]) {
    for i in 0..32 {
        let code = codes[i];
        let mask = !((code as i8) >> 7);
        let val = t[(code & 31) as usize] & mask;
        row[i] += i16::from(val);
    }
}

#[inline(always)]
fn quantize_half0(raw0: &[i16; 32], scale0: &[i16], out_lo: &mut [i8]) {
    // `|raw| <= 16384` and `0 <= scale <= 32767` -> `|raw * scale| <= 536,854,528`,
    // fitting cleanly in `i32` with >4x headroom (exact Euclidean rounding `(x + 16384) >> 15`).
    for j in 0..32 {
        out_lo[j] = ((i32::from(raw0[j]) * i32::from(scale0[j]) + 16384) >> 15).clamp(-31, 31) as i8;
    }
}

#[inline(always)]
fn fold_half1_inplace(raw1: &[i16; 32], scale1: &[i16], h: &mut Hidden) {
    for j in 0..32 {
        let a = h[j];
        let b = ((i32::from(raw1[j]) * i32::from(scale1[j]) + 16384) >> 15).clamp(-31, 31) as i8;
        h[j] = (a + b) >> 1;
        h[j + 32] = (a - b) >> 1;
    }
}

#[inline(never)]
fn eval_layer_clamped<const G: usize>(
    l: &Layer<G, 64>,
    raw_x: &[i8],
    tmp: &mut [i16; 32],
    mut out_raw: Option<&mut [i16; 64]>,
    out_h: &mut Hidden,
) {
    let groups_per_half = G / 2;
    let mut t = [0i8; 32];
    tmp.copy_from_slice(&l.bias[..32]);
    for k in 0..groups_per_half {
        fill_table(clamped_quartet(raw_x, 4 * k), &mut t);
        add_group_ref(tmp, &t, &l.codes[k]);
    }
    if let Some(ref mut raw) = out_raw {
        raw[..32].copy_from_slice(tmp);
    }
    quantize_half0(tmp, &l.scale[..32], &mut out_h[..32]);

    tmp.copy_from_slice(&l.bias[32..]);
    for k in groups_per_half..G {
        fill_table(clamped_quartet(raw_x, 4 * k), &mut t);
        add_group_ref(tmp, &t, &l.codes[k]);
    }
    if let Some(raw) = out_raw {
        raw[32..].copy_from_slice(tmp);
    }
    fold_half1_inplace(tmp, &l.scale[32..], out_h);
}

#[inline(never)]
fn eval_layer_inrange<const G: usize>(
    l: &Layer<G, 64>,
    x: &[i8],
    tmp: &mut [i16; 32],
    mut out_raw: Option<&mut [i16; 64]>,
    out_h: &mut Hidden,
) {
    let groups_per_half = G / 2;
    let mut t = [0i8; 32];
    tmp.copy_from_slice(&l.bias[..32]);
    for k in 0..groups_per_half {
        let off = 4 * k;
        fill_table([x[off], x[off + 1], x[off + 2], x[off + 3]], &mut t);
        add_group_ref(tmp, &t, &l.codes[k]);
    }
    if let Some(ref mut raw) = out_raw {
        raw[..32].copy_from_slice(tmp);
    }
    quantize_half0(tmp, &l.scale[..32], &mut out_h[..32]);

    tmp.copy_from_slice(&l.bias[32..]);
    for k in groups_per_half..G {
        let off = 4 * k;
        fill_table([x[off], x[off + 1], x[off + 2], x[off + 3]], &mut t);
        add_group_ref(tmp, &t, &l.codes[k]);
    }
    if let Some(raw) = out_raw {
        raw[32..].copy_from_slice(tmp);
    }
    fold_half1_inplace(tmp, &l.scale[32..], out_h);
}

#[inline(never)]
fn eval_layer_inrange_inplace<const G: usize>(
    l: &Layer<G, 64>,
    h: &mut Hidden,
    tmp: &mut [i16; 32],
) {
    let groups_per_half = G / 2;
    let mut t = [0i8; 32];
    tmp.copy_from_slice(&l.bias[..32]);
    for k in 0..groups_per_half {
        let off = 4 * k;
        fill_table([h[off], h[off + 1], h[off + 2], h[off + 3]], &mut t);
        add_group_ref(tmp, &t, &l.codes[k]);
    }
    quantize_half0(tmp, &l.scale[..32], &mut h[..32]);

    tmp.copy_from_slice(&l.bias[32..]);
    for k in groups_per_half..G {
        let off = 4 * k;
        fill_table([h[off], h[off + 1], h[off + 2], h[off + 3]], &mut t);
        add_group_ref(tmp, &t, &l.codes[k]);
    }
    fold_half1_inplace(tmp, &l.scale[32..], h);
}

#[inline(never)]
fn patch_layer_clamped<const G: usize>(
    l: &Layer<G, 64>,
    raw_x: &[i8],
    raw_base: &[i8],
    anchor_raw: &[i16; 64],
    changes: u32,
    tmp: &mut [i16; 32],
    out_h: &mut Hidden,
) {
    let groups_per_half = G / 2;
    let half_mask = (1u32 << groups_per_half) - 1;
    let mut t = [0i8; 32];

    let mut ch0 = changes & half_mask;
    if ch0.count_ones() as usize > groups_per_half / 2 {
        tmp.copy_from_slice(&l.bias[..32]);
        for k in 0..groups_per_half {
            fill_table(clamped_quartet(raw_x, 4 * k), &mut t);
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    } else {
        tmp.copy_from_slice(&anchor_raw[..32]);
        while ch0 != 0 {
            let k = ch0.trailing_zeros() as usize;
            ch0 &= ch0 - 1;
            let qx = clamped_quartet(raw_x, 4 * k);
            let qb = clamped_quartet(raw_base, 4 * k);
            fill_table([qx[0] - qb[0], qx[1] - qb[1], qx[2] - qb[2], qx[3] - qb[3]], &mut t);
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    }
    quantize_half0(tmp, &l.scale[..32], &mut out_h[..32]);

    let mut ch1 = changes >> groups_per_half;
    if ch1.count_ones() as usize > groups_per_half / 2 {
        tmp.copy_from_slice(&l.bias[32..]);
        for k in groups_per_half..G {
            fill_table(clamped_quartet(raw_x, 4 * k), &mut t);
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    } else {
        tmp.copy_from_slice(&anchor_raw[32..]);
        while ch1 != 0 {
            let k = groups_per_half + ch1.trailing_zeros() as usize;
            ch1 &= ch1 - 1;
            let qx = clamped_quartet(raw_x, 4 * k);
            let qb = clamped_quartet(raw_base, 4 * k);
            fill_table([qx[0] - qb[0], qx[1] - qb[1], qx[2] - qb[2], qx[3] - qb[3]], &mut t);
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    }
    fold_half1_inplace(tmp, &l.scale[32..], out_h);
}

#[inline(never)]
fn patch_layer_inrange_inplace<const G: usize>(
    l: &Layer<G, 64>,
    h: &mut Hidden,
    base: &Hidden,
    anchor_raw: &[i16; 64],
    changes: u32,
    tmp: &mut [i16; 32],
) {
    let groups_per_half = G / 2;
    let half_mask = (1u32 << groups_per_half) - 1;
    let mut t = [0i8; 32];

    let mut ch0 = changes & half_mask;
    if ch0.count_ones() as usize > groups_per_half / 2 {
        tmp.copy_from_slice(&l.bias[..32]);
        for k in 0..groups_per_half {
            let off = 4 * k;
            fill_table([h[off], h[off + 1], h[off + 2], h[off + 3]], &mut t);
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    } else {
        tmp.copy_from_slice(&anchor_raw[..32]);
        while ch0 != 0 {
            let k = ch0.trailing_zeros() as usize;
            ch0 &= ch0 - 1;
            let off = 4 * k;
            fill_table(
                [
                    h[off] - base[off],
                    h[off + 1] - base[off + 1],
                    h[off + 2] - base[off + 2],
                    h[off + 3] - base[off + 3],
                ],
                &mut t,
            );
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    }
    quantize_half0(tmp, &l.scale[..32], &mut h[..32]);

    let mut ch1 = changes >> groups_per_half;
    if ch1.count_ones() as usize > groups_per_half / 2 {
        tmp.copy_from_slice(&l.bias[32..]);
        for k in groups_per_half..G {
            let off = 4 * k;
            fill_table([h[off], h[off + 1], h[off + 2], h[off + 3]], &mut t);
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    } else {
        tmp.copy_from_slice(&anchor_raw[32..]);
        while ch1 != 0 {
            let k = groups_per_half + ch1.trailing_zeros() as usize;
            ch1 &= ch1 - 1;
            let off = 4 * k;
            fill_table(
                [
                    h[off] - base[off],
                    h[off + 1] - base[off + 1],
                    h[off + 2] - base[off + 2],
                    h[off + 3] - base[off + 3],
                ],
                &mut t,
            );
            add_group_ref(tmp, &t, &l.codes[k]);
        }
    }
    fold_half1_inplace(tmp, &l.scale[32..], h);
}

fn full<const G: usize, const N: usize>(l: &Layer<G, N>, x: &[i8]) -> [i16; N] {
    let mut raw = l.bias;
    let groups_per_half = G * 32 / N;
    for (k, codes) in l.codes.iter().enumerate() {
        let start = (k / groups_per_half) * 32;
        let q = [x[4 * k], x[4 * k + 1], x[4 * k + 2], x[4 * k + 3]];
        let lut = table(q);
        add_group(
            (&mut raw[start..start + 32]).try_into().unwrap(),
            lut,
            codes,
        );
    }
    raw
}

fn hidden(raw: &[i16; 64], scale: &[i16; 64]) -> Hidden {
    let mut result = [0i8; 64];
    for j in 0..32 {
        let a = rounded(i32::from(raw[j]) * i32::from(scale[j]), 15).clamp(-31, 31) as i8;
        let b = rounded(i32::from(raw[j + 32]) * i32::from(scale[j + 32]), 15).clamp(-31, 31) as i8;
        result[j] = (a + b) >> 1;
        result[j + 32] = (a - b) >> 1;
    }
    result
}

/// Zero-stack-unpacking LoRA head evaluation reading packed 4-bit nibble pairs directly
/// from `model.rank` and writing final logits directly into `dst` (0 B logit stack copy).
#[inline(never)]
fn logits_direct_into(model: &Model, x: &Hidden, dst: &mut Logits) {
    let mut low = [0i32; 4];
    for r in 0..4 {
        let mut sum = 0i32;
        let rbase = r * 32;
        for k in 0..32 {
            let b = model.rank[rbase + k];
            let lo = ((b << 4) as i8) >> 4;
            let hi = (b as i8) >> 4;
            sum += i32::from(lo) * i32::from(x[2 * k]) + i32::from(hi) * i32::from(x[2 * k + 1]);
        }
        low[r] = sum;
    }
    *dst = model.head.bias;
    let mut t = [0i8; 32];
    for (k, codes) in model.head.codes.iter().enumerate() {
        let off = 4 * k;
        fill_table([x[off], x[off + 1], x[off + 2], x[off + 3]], &mut t);
        add_group_ref(dst, &t, codes);
    }
    for j in 0..32 {
        let b0 = model.rank[128 + j * 2];
        let b1 = model.rank[128 + j * 2 + 1];
        let r0 = ((b0 << 4) as i8) >> 4;
        let r1 = (b0 as i8) >> 4;
        let r2 = ((b1 << 4) as i8) >> 4;
        let r3 = (b1 as i8) >> 4;
        let dot = low[0] * i32::from(r0)
            + low[1] * i32::from(r1)
            + low[2] * i32::from(r2)
            + low[3] * i32::from(r3);
        let value = i32::from(dst[j]) + rounded(dot, model.shift);
        dst[j] = ((value * i32::from(model.head.scale[j]) + 16384) >> 15) as i16;
    }
}

#[inline(always)]
fn differences<const G: usize>(x: &[i8], base: &[i8]) -> u32 {
    let mut changed = 0u32;
    for k in 0..G {
        let off = 4 * k;
        if x[off..off + 4] != base[off..off + 4] {
            changed |= 1u32 << k;
        }
    }
    changed
}

fn corrected<const G: usize>(
    layer: &Layer<G, 64>,
    x: &[i8],
    base: &[i8],
    raw: &[i16; 64],
    mut changed: u32,
) -> Hidden {
    if changed.count_ones() as usize > G / 4 {
        return hidden(&full(layer, x), &layer.scale);
    }
    let mut patched = *raw;
    let half = G / 2;
    while changed != 0 {
        let k = changed.trailing_zeros() as usize;
        changed &= changed - 1;
        let off = 4 * k;
        let diff = [
            x[off] - base[off],
            x[off + 1] - base[off + 1],
            x[off + 2] - base[off + 2],
            x[off + 3] - base[off + 3],
        ];
        let start = (k / half) * 32;
        add_group(
            (&mut patched[start..start + 32]).try_into().unwrap(),
            table(diff),
            &layer.codes[k],
        );
    }
    hidden(&patched, &layer.scale)
}

#[inline(always)]
fn argmax_legal(scores: &Logits, mut legal: u32) -> Option<u8> {
    let mut best_idx: Option<usize> = None;
    while legal != 0 {
        let i = legal.trailing_zeros() as usize;
        legal &= legal - 1;
        if best_idx.map_or(true, |j| scores[i] > scores[j]) {
            best_idx = Some(i);
        }
    }
    best_idx.map(|i| i as u8)
}

struct Actor {
    obs: Obs,
    bucket: u8, // caller's existing hash, deliberately hostile in some trials
    legal: u32, // private, not a network input
    wake: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Output {
    scores: Logits,
    choice: Option<u8>,
}

/// The `384 B` of anchor scratch in `packet::<true>()`. The measured ARM64 frame is 560 B, so
/// compare whole frames, not this struct, with another version's stack use.
/// Both L1 and L2 delta anchors fit inside `384 B` while actor `i` reuses `out[i].scores` (`64 B`)
/// as its half-layer `i16` accumulator with zero `obs0`/`xi` copies on stack.
#[repr(C)]
struct PacketScratch384 {
    anchor_first: [i16; 64],  // 128 B
    anchor_second: [i16; 64], // 128 B
    anchor_h1: Hidden,        //  64 B
    anchor_h2: Hidden,        //  64 B
}
const _: () = assert!(size_of::<PacketScratch384>() == 384);

impl PacketScratch384 {
    #[inline(always)]
    fn new() -> Self {
        Self {
            anchor_first: [0i16; 64],
            anchor_second: [0i16; 64],
            anchor_h1: [0i8; 64],
            anchor_h2: [0i8; 64],
        }
    }
}

struct Anchor {
    first: [i16; 64],
    h1: Hidden,
    second: [i16; 64],
    h2: Hidden,
}

fn anchor(model: &Model, raw_obs: &Obs) -> Anchor {
    let x = clamp_obs(raw_obs);
    let first = full(&model.first, &x);
    let h1 = hidden(&first, &model.first.scale);
    let second = full(&model.second, &h1);
    let h2 = hidden(&second, &model.second.scale);
    Anchor {
        first,
        h1,
        second,
        h2,
    }
}

#[inline(never)]
fn eval_plain(model: &Model, actors: &[Actor], out: &mut [Output]) {
    let mut h: Hidden = [0i8; 64];
    for (actor, result) in actors.iter().zip(out.iter_mut()) {
        eval_layer_clamped(&model.first, &actor.obs, &mut result.scores, None, &mut h);
        eval_layer_inrange_inplace(&model.second, &mut h, &mut result.scores);
        logits_direct_into(model, &h, &mut result.scores);
    }
}

// A single invocation binds one immutable model, adapter and snapshot.
// The anchors take `384 B` (`PacketScratch384`) of a 560 B ARM64 frame, with full L1 + L2 delta patching,
// on-the-fly ingress `obs.clamp(-31, 31)` (zero `128 B` `obs0`/`xi` copies), and O(1) dedup.
fn packet<const PATCH: bool>(model: &Model, actors: &[Actor], out: &mut [Output]) {
    assert!(actors.len() <= 64 && actors.len() == out.len());
    let n = actors.len();
    if n == 0 {
        return;
    }

    if !PATCH || n < 4 {
        eval_plain(model, actors, out);
    } else {
        let mut s = PacketScratch384::new();
        let mut work_h: Hidden = [0i8; 64];
        let mut direct: [u8; 32] = [255u8; 32];

        // Compute anchor 0 directly into `s` using `out[0].scores` as temporary half buffer.
        eval_layer_clamped(
            &model.first,
            &actors[0].obs,
            &mut out[0].scores,
            Some(&mut s.anchor_first),
            &mut s.anchor_h1,
        );
        eval_layer_inrange(
            &model.second,
            &s.anchor_h1,
            &mut out[0].scores,
            Some(&mut s.anchor_second),
            &mut s.anchor_h2,
        );
        logits_direct_into(model, &s.anchor_h2, &mut out[0].scores);
        direct[(actors[0].bucket & 31) as usize] = 0;

        for i in 1..n {
            // Fast 1-pass exact dedup against anchor 0 or last occupant of `bucket & 31`.
            let changes = clamped_obs_diff_mask(&actors[i].obs, &actors[0].obs);
            if changes == 0 {
                out[i].scores = out[0].scores;
                continue;
            }
            let b = (actors[i].bucket & 31) as usize;
            let prev = direct[b];
            if prev != 255 && prev != 0 && clamped_obs_eq(&actors[i].obs, &actors[prev as usize].obs)
            {
                out[i].scores = out[prev as usize].scores;
                continue;
            }
            direct[b] = i as u8;

            // L1 delta patch per 32-output half using `out[i].scores` as 64 B scratch.
            patch_layer_clamped(
                &model.first,
                &actors[i].obs,
                &actors[0].obs,
                &s.anchor_first,
                changes,
                &mut out[i].scores,
                &mut work_h,
            );

            let h1_changes = differences::<16>(&work_h, &s.anchor_h1);
            if h1_changes == 0 {
                out[i].scores = out[0].scores;
                continue;
            }

            // L2 delta patch per 32-output half, folding `h2` in-place inside `work_h`!
            patch_layer_inrange_inplace(
                &model.second,
                &mut work_h,
                &s.anchor_h1,
                &s.anchor_second,
                h1_changes,
                &mut out[i].scores,
            );

            if work_h == s.anchor_h2 {
                out[i].scores = out[0].scores;
            } else {
                logits_direct_into(model, &work_h, &mut out[i].scores);
            }
        }
    }

    for (result, actor) in out.iter_mut().zip(actors) {
        result.choice = if actor.wake {
            None
        } else {
            argmax_legal(&result.scores, actor.legal)
        };
    }
}

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        let mut n = self.0;
        n ^= n << 13;
        n ^= n >> 17;
        n ^= n << 5;
        self.0 = n;
        n
    }
    fn observation(&mut self) -> Obs {
        std::array::from_fn(|_| ((self.next() as i8) >> 2).clamp(-31, 31))
    }
    fn layer<const G: usize, const N: usize>(&mut self, scale: u32) -> Layer<G, N> {
        Layer {
            codes: std::array::from_fn(|_| {
                std::array::from_fn(|_| match self.next() % 33 {
                    32 => 128,
                    x => x as u8,
                })
            }),
            bias: std::array::from_fn(|_| (self.next() % 255) as i16 - 127),
            scale: std::array::from_fn(|_| (self.next() % scale) as i16),
        }
    }
    fn model(&mut self, scale: u32) -> Model {
        let mut digit = || ((self.next() % 15) as i8 - 7) as u8 & 15;
        let rank = std::array::from_fn(|_| digit() | (digit() << 4));
        Model {
            first: self.layer(scale),
            second: self.layer(scale),
            head: self.layer(32768),
            rank,
            shift: 9,
        }
    }
}

fn fixture(rng: &mut Rng, n: usize, edits: usize, aliases: bool) -> Vec<Actor> {
    let base = rng.observation();
    (0..n)
        .map(|i| {
            let mut obs = base;
            if i != 0 && edits == 128 {
                obs = rng.observation();
            } else if i != 0 {
                for step in 0..edits {
                    let idx = (i * 41 + step * 23) % 128;
                    obs[idx] += if obs[idx] > 0 { -1 } else { 1 };
                }
            }
            Actor {
                obs,
                bucket: if aliases { 0 } else { rng.next() as u8 },
                legal: if i == 3 { 0 } else { rng.next() },
                wake: i % 13 == 0,
            }
        })
        .collect()
}

fn verify(model: &Model, actors: &[Actor]) {
    assert!(model.valid());
    let mut plain = vec![Output::default(); actors.len()];
    let mut patched = plain.clone();
    packet::<false>(model, actors, &mut plain);
    packet::<true>(model, actors, &mut patched);
    assert_eq!(plain, patched);
    for (row, result) in actors.iter().zip(plain) {
        let scores = reference(model, &row.obs);
        let choice = (0..32)
            .filter(|i| !row.wake && (row.legal >> i) & 1 != 0)
            .max_by_key(|&i| (scores[i], -(i as i32)));
        assert_eq!(
            result,
            Output {
                scores,
                choice: choice.map(|i| i as u8)
            }
        );
    }
}

fn qualify() {
    // Anchor scratch only. This does not bound the frame, which measured 560 B on ARM64.
    assert_eq!(size_of::<PacketScratch384>(), 384);
    // Exhaustive signed-pair vpxor(0x80) bias-shift identity for x86-64 maddubs parity.
    for a in -62i8..=62i8 {
        for b in -7i8..=7i8 {
            let biased_u8 = (a as u8) ^ 0x80u8;
            let exact = i32::from(a) * i32::from(b);
            let via_bias = i32::from(biased_u8) * i32::from(b) - 128 * i32::from(b);
            assert_eq!(exact, via_bias);
        }
    }
    assert_eq!(rounded(i32::MAX, 30), 2);
    assert_eq!(rounded(i32::MIN, 30), -2);
    let mut rng = Rng(271828);
    let mut model = rng.model(32768);
    for c in 0..=255 {
        model.first.codes[0][0] = c;
        assert_eq!(model.valid(), c < 32 || c == 128);
    }
    model.first.codes[0][0] = 0;
    model.first.scale[0] = -1;
    assert!(!model.valid());
    model.first.scale[0] = 0;
    model.head.bias[0] = -14000;
    assert!(model.valid());
    model.shift = 8;
    assert!(!model.valid());
    model.shift = 9;
    model.rank[0] = 0x8f;
    assert!(!model.valid());

    // Signed pair sums can reach 124 per changed group.
    for s in [-62i8, 62] {
        for n in 0..16 {
            let raw = [s, -s, s, -s];
            let lut = table(raw);
            let mut result = [0i16; 32];
            add_group(&mut result, lut, &std::array::from_fn(|k| k as u8));
            add_group(&mut result, lut, &[128; 32]);
            assert_eq!(result[n], -result[16 + n]);
            assert_eq!(
                result[n],
                i16::from(
                    [
                        s,
                        -s,
                        s,
                        -s,
                        0,
                        2 * s,
                        2 * s,
                        0,
                        0,
                        2 * s,
                        0,
                        -2 * s,
                        -2 * s,
                        0,
                        0,
                        2 * s
                    ][n]
                )
            );
        }
    }

    // Ingress observation clamp negative control (BUG-CS-06: unclamped -128/-32/+127 must not overflow).
    model.rank.fill(0x77);
    model.head.bias.fill(-14000);
    model.first.bias.fill(14000);
    model.first.scale.fill(32767);
    model.second.bias.fill(-1);
    model.second.scale.fill(16384);
    model.second.codes.fill([128; 32]);
    model.head.scale.fill(32767);
    {
        let unclamped = vec![
            Actor { obs: [-128; 128], bucket: 0, legal: u32::MAX, wake: false },
            Actor { obs: [-32; 128], bucket: 0, legal: u32::MAX, wake: false },
            Actor { obs: [127; 128], bucket: 0, legal: u32::MAX, wake: false },
            Actor { obs: [127; 128], bucket: 0, legal: u32::MAX, wake: false },
        ];
        verify(&model, &unclamped);
        let mut out_u = vec![Output::default(); 4];
        packet::<true>(&model, &unclamped, &mut out_u);
        assert_eq!(out_u[0].scores, reference(&model, &[-31; 128]));
        assert_eq!(out_u[1].scores, reference(&model, &[-31; 128]));
        assert_eq!(out_u[2].scores, reference(&model, &[31; 128]));
        assert_eq!(out_u[3].scores, out_u[2].scores);
    }

    let mut extremes = fixture(&mut rng, 64, 0, true);
    for (i, row) in extremes.iter_mut().enumerate() {
        row.obs.fill(-31);
        if i > 0 {
            row.obs[2 * i..2 * i + 2].fill(31);
        }
    }
    verify(&model, &extremes);
    assert_eq!(rounded(-16384, 15), 0);
    assert_eq!(rounded(-49152, 15), -1);
    for round in 0..64 {
        let mut model = rng.model([128, 1024, 8192, 32768][round % 4]);
        if round % 9 == 0 {
            model.head.scale = [0; 32];
        }
        let mut actors = fixture(
            &mut rng,
            [0, 1, 8, 9, 24, 31, 63, 64][round / 8],
            [0, 1, 2, 4, 10, 25, 127, 128][round % 8],
            round % 3 == 0,
        );
        if actors.len() >= 24 {
            let mut extreme = actors[0].obs;
            extreme[124..].fill(-31);
            actors[0].obs = extreme;
            actors[1].obs = extreme;
            actors[1].obs[124..].fill(31);
            actors[2].obs = extreme;
            actors[2].bucket = actors[0].bucket;
            // Hostile bucket collision where actors[4] == actors[3] != actors[0]
            actors[4].obs = actors[3].obs;
            actors[3].bucket = actors[0].bucket;
            actors[4].bucket = actors[0].bucket;
        }
        verify(&model, &actors);
        model.head.bias[10] += 1;
        actors.reverse();
        verify(&model, &actors);
    }
}

// Separate accounting replay, independent of clock and optimizer. All
// non-anchor observations differ, so the direct map cannot help here.
fn counted() {
    for (n, edits, scale, expected) in [(24, 1, 2048, 23), (64, 1, 8192, 39), (64, 4, 32768, 3)] {
        let mut rng = Rng(314159);
        let model = rng.model(scale);
        let rows = fixture(&mut rng, n, edits, false);
        let head = anchor(&model, &rows[0].obs);
        let mut hits = 0;
        for (i, row) in rows.iter().enumerate().skip(1) {
            assert!(rows[..i].iter().all(|r| r.obs != row.obs));
            let baseline = anchor(&model, &row.obs);
            let m = differences::<32>(&row.obs, &rows[0].obs);
            assert_eq!(m.count_ones() as usize, edits);
            let h1 = corrected(&model.first, &row.obs, &rows[0].obs, &head.first, m);
            assert_eq!(h1, baseline.h1);
            let h2 = corrected(
                &model.second,
                &h1,
                &head.h1,
                &head.second,
                differences::<16>(&h1, &head.h1),
            );
            assert_eq!(h2, baseline.h2);
            hits += usize::from(h2 == head.h2);
        }
        assert_eq!(hits, expected);
        verify(&model, &rows);
    }
}

fn bench() {
    for (n, edits, scale) in [
        (24, 1, 2048),
        (64, 1, 2048),
        (64, 4, 2048),
        (64, 1, 8192),
        (64, 1, 32768),
        (64, 0, 2048),
        (64, 96, 2048),
        (64, 128, 2048),
        (64, 4, 32768),
        (8, 1, 2048),
        (24, 128, 2048),
        (8, 128, 2048),
        (64, 1001, 2048),
    ] {
        let mut rng = Rng(314159);
        let model = rng.model(scale);
        let base_edits = if edits == 1001 { 1 } else { edits };
        let mut actors = fixture(&mut rng, n, base_edits, false);
        if edits == 1001 {
            actors[1].obs = rng.observation();
        }
        if edits == 96 {
            let base = actors[0].obs;
            for row in &mut actors[1..] {
                row.obs[32..].copy_from_slice(&rng.observation()[32..]);
                row.obs[..32].copy_from_slice(&base[..32]);
            }
        }
        if edits == 0 {
            for row in &mut actors {
                row.bucket = 0;
            }
        }
        verify(&model, &actors);
        let first = anchor(&model, &actors[0].obs);
        let hits = actors
            .iter()
            .skip(1)
            .filter(|row| anchor(&model, &row.obs).h2 == first.h2)
            .count();
        let mut out = vec![Output::default(); n];
        let mut times = [[0u128; 11]; 2];
        for i in 0..11 {
            for path in [i % 2, 1 - i % 2] {
                let start = Instant::now();
                for _ in 0..400 {
                    let args = (black_box(&model), black_box(&actors));
                    if path == 0 {
                        packet::<false>(args.0, args.1, &mut out);
                    } else {
                        packet::<true>(args.0, args.1, &mut out);
                    }
                    black_box(&out);
                }
                times[path][i] = start.elapsed().as_nanos() / 400;
            }
        }
        for t in &mut times {
            t.sort_unstable();
        }
        println!(
            "{n} actors {edits} edits scale<{scale} {hits} suffix matches, {} -> {} ns",
            times[0][5], times[1][5]
        );
    }
}

fn main() {
    qualify();
    counted();
    println!("integer packet differential passed");
    if std::env::args().any(|s| s == "--bench") {
        bench();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_scratch_is_exact_384_bytes_and_qualifies() {
        assert_eq!(size_of::<PacketScratch384>(), 384);
        qualify();
        counted();
    }
}
