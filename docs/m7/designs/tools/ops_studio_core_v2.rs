#![forbid(unsafe_code)]
//! Sapphire M7 — OpsStudioCore v2 18-Kernel SOTA Safe-Rust Benchmark, ABI & Determinism Suite.
//!
//! Standalone zero-external-crate Rust (`std` only, `#![forbid(unsafe_code)]`).
//! Compiles offline in one invocation with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/ops_studio_core_v2.rs
//! (adding `-C target-feature=-fma` on x86_64).
//!
//! Implements all 18 bit-deterministic UX, Audio, Studio, Co-op, Live-Ops, Debug, AI-MCP,
//! and Accessibility kernels (`O1`..`O18`) across 4 submodules:
//!   ops_studio_v2/ui_loc.rs           O1..O5   (D19 UX1/UX2/UX3a/UX4/UX6/UX8/UX11/UX12)
//!   ops_studio_v2/audio_dsp.rs        O6..O9   (D19 UX5/UX12, D11, D28 BS3, D41 ST8, D43 PX2)
//!   ops_studio_v2/studio_coop_ops.rs  O10..O14 (D20 ED1/ED2a/ED3a/ED3b/ED6, D40 NW1/NW2/NW4/NW5, D41 ST2)
//!   ops_studio_v2/debug_ai_a11y.rs    O15..O18 (D41 ED4/ED7/ST1/ST7/ST8/UX13, D19 UX4)
//!
//! CLI flags:
//!   --text (default)     Human-readable scorecard table
//!   --json               Machine-readable JSON report
//!   --kernel <O1..O18>   Report a single kernel; all 18 still run (alias: --gate <O1..O18>)
//!   --check-abi          Verify compile-time and runtime ABI layout invariants

#[path = "ops_studio_v2/ui_loc.rs"]
pub mod ui_loc;
#[path = "ops_studio_v2/audio_dsp.rs"]
pub mod audio_dsp;
#[path = "ops_studio_v2/studio_coop_ops.rs"]
pub mod studio_coop_ops;
#[path = "ops_studio_v2/debug_ai_a11y.rs"]
pub mod debug_ai_a11y;

use std::env;
use std::process;
use std::time::Instant;

// ---------------------------------------------------------------------------
// Shared Benchmark Report, Constants & Deterministic Helpers (Contract O1..O18)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
pub const MASTER_SEED: u64 = 0x5A99_410E_0007_0005;

#[derive(Clone, Debug)]
pub struct KernelReport {
    pub id: &'static str,
    pub name: &'static str,
    pub subsystem: &'static str,
    pub baseline_us: f64,
    pub v2_us: f64,
    pub cpu_reduction_pct: f64,
    pub baseline_work: u64,
    pub v2_work: u64,
    pub work_reduction_pct: f64,
    pub baseline_bytes: u64,
    pub v2_bytes: u64,
    pub mem_reduction_pct: f64,
    pub digest: u64,
    pub invariant_ok: bool,
    pub notes: String,
}

#[derive(Clone, Copy, Debug)]
pub struct SplitMix64(pub u64);

#[allow(dead_code)]
impl SplitMix64 {
    #[inline]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    #[inline]
    pub fn f32_01(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    #[inline]
    pub fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32_01()
    }
}

#[inline]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[inline]
pub fn mix_u64(mut acc: u64, v: u64) -> u64 {
    acc ^= v
        .wrapping_add(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(acc << 6)
        .wrapping_add(acc >> 2);
    acc = (acc ^ (acc >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    acc = (acc ^ (acc >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    acc ^ (acc >> 31)
}

#[inline(never)]
pub fn black_box_u64(x: u64) -> u64 {
    std::hint::black_box(x)
}

/// Runs `warmup` warmup calls followed by 5 timing rounds (each executing `iters` calls)
/// and returns `(median_us_per_iter, last_return_value)`. Every round must return the same digest.
#[allow(dead_code)]
pub fn measure_us<F: FnMut() -> u64>(warmup: usize, iters: usize, mut f: F) -> (f64, u64) {
    let iters = if iters == 0 { 1 } else { iters };
    let mut last = 0u64;
    for _ in 0..warmup {
        last = black_box_u64(f());
    }
    let mut rounds = [0.0f64; 5];
    let mut seen = None;
    for slot in &mut rounds {
        let t0 = Instant::now();
        let mut acc = 0u64;
        for _ in 0..iters {
            acc = black_box_u64(f());
        }
        let elapsed_ns = t0.elapsed().as_nanos() as f64;
        *slot = (elapsed_ns / (iters as f64)) * 1e-3;
        last = acc;
        same_round_digest(&mut seen, acc);
    }
    rounds.sort_by(|a, b| a.total_cmp(b));
    let med = rounds[2];
    let clamped = if med < 1e-4 { 1e-4 } else { med };
    (clamped, last)
}

/// Paired interleaved AB/BA median timer (5 rounds, warmup before timing).
/// Returns `(baseline_median_us, v2_median_us, base_ret, v2_ret)`. Every round of an arm must return the same digest.
#[allow(dead_code)]
pub fn measure_pair_us<B, V>(
    warmup: usize,
    iters: usize,
    mut base_fn: B,
    mut v2_fn: V,
) -> (f64, f64, u64, u64)
where
    B: FnMut() -> u64,
    V: FnMut() -> u64,
{
    let iters = if iters == 0 { 1 } else { iters };
    let mut base_last = 0u64;
    let mut v2_last = 0u64;
    for _ in 0..warmup {
        base_last = black_box_u64(base_fn());
        v2_last = black_box_u64(v2_fn());
    }
    let mut base_rounds = [0.0f64; 5];
    let mut v2_rounds = [0.0f64; 5];
    let (mut base_seen, mut v2_seen) = (None, None);
    for r in 0..5 {
        if (r & 1) == 0 {
            let t0 = Instant::now();
            let mut acc = 0u64;
            for _ in 0..iters {
                acc = black_box_u64(base_fn());
            }
            base_rounds[r] = (t0.elapsed().as_nanos() as f64 / (iters as f64)) * 1e-3;
            base_last = acc;

            let t1 = Instant::now();
            let mut acc2 = 0u64;
            for _ in 0..iters {
                acc2 = black_box_u64(v2_fn());
            }
            v2_rounds[r] = (t1.elapsed().as_nanos() as f64 / (iters as f64)) * 1e-3;
            v2_last = acc2;
        } else {
            let t1 = Instant::now();
            let mut acc2 = 0u64;
            for _ in 0..iters {
                acc2 = black_box_u64(v2_fn());
            }
            v2_rounds[r] = (t1.elapsed().as_nanos() as f64 / (iters as f64)) * 1e-3;
            v2_last = acc2;

            let t0 = Instant::now();
            let mut acc = 0u64;
            for _ in 0..iters {
                acc = black_box_u64(base_fn());
            }
            base_rounds[r] = (t0.elapsed().as_nanos() as f64 / (iters as f64)) * 1e-3;
            base_last = acc;
        }
        same_round_digest(&mut base_seen, base_last);
        same_round_digest(&mut v2_seen, v2_last);
    }
    base_rounds.sort_by(|a, b| a.total_cmp(b));
    v2_rounds.sort_by(|a, b| a.total_cmp(b));
    let b_med = if base_rounds[2] < 1e-4 {
        1e-4
    } else {
        base_rounds[2]
    };
    let v_med = if v2_rounds[2] < 1e-4 {
        1e-4
    } else {
        v2_rounds[2]
    };
    (b_med, v_med, base_last, v2_last)
}

#[inline]
pub fn reduction_pct(base: f64, opt: f64) -> f64 {
    if base <= 0.0 {
        0.0
    } else {
        ((base - opt) / base) * 100.0
    }
}

/// Bit-exact pure-integer floor square root (`floor(sqrt(x))`) with zero `libm` dependency.
#[allow(dead_code)]
#[inline]
pub fn det_isqrt_u64(x: u64) -> u64 {
    if x < 2 {
        return x;
    }
    let shift = ((64 - x.leading_zeros()) + 1) >> 1;
    let mut r: u64 = 1u64 << shift;
    loop {
        let next = (r + x / r) >> 1;
        if next >= r {
            return r;
        }
        r = next;
    }
}

// ---------------------------------------------------------------------------
// Standalone Pure-Rust Zero-Unsafe Zero-Crate BLAKE3-256 (Official Spec)
// ---------------------------------------------------------------------------

const BLAKE3_IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

const BLAKE3_MSG_PERM: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];

const BLAKE3_CHUNK_LEN: usize = 1024;
const BLAKE3_BLOCK_LEN: usize = 64;
const BLAKE3_FLAG_CHUNK_START: u32 = 1 << 0;
const BLAKE3_FLAG_CHUNK_END: u32 = 1 << 1;
const BLAKE3_FLAG_PARENT: u32 = 1 << 2;
const BLAKE3_FLAG_ROOT: u32 = 1 << 3;

#[inline]
fn b3_g(state: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, mx: u32, my: u32) {
    state[a] = state[a].wrapping_add(state[b]).wrapping_add(mx);
    state[d] = (state[d] ^ state[a]).rotate_right(16);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_right(12);
    state[a] = state[a].wrapping_add(state[b]).wrapping_add(my);
    state[d] = (state[d] ^ state[a]).rotate_right(8);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_right(7);
}

#[inline]
fn b3_round(state: &mut [u32; 16], m: &[u32; 16]) {
    b3_g(state, 0, 4, 8, 12, m[0], m[1]);
    b3_g(state, 1, 5, 9, 13, m[2], m[3]);
    b3_g(state, 2, 6, 10, 14, m[4], m[5]);
    b3_g(state, 3, 7, 11, 15, m[6], m[7]);
    b3_g(state, 0, 5, 10, 15, m[8], m[9]);
    b3_g(state, 1, 6, 11, 12, m[10], m[11]);
    b3_g(state, 2, 7, 8, 13, m[12], m[13]);
    b3_g(state, 3, 4, 9, 14, m[14], m[15]);
}

#[inline]
fn b3_permute(m: &mut [u32; 16]) {
    let mut permuted = [0u32; 16];
    let mut i = 0usize;
    while i < 16 {
        permuted[i] = m[BLAKE3_MSG_PERM[i]];
        i += 1;
    }
    *m = permuted;
}

fn b3_compress(
    cv: &[u32; 8],
    block_words: &[u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
) -> [u32; 16] {
    let mut state = [
        cv[0],
        cv[1],
        cv[2],
        cv[3],
        cv[4],
        cv[5],
        cv[6],
        cv[7],
        BLAKE3_IV[0],
        BLAKE3_IV[1],
        BLAKE3_IV[2],
        BLAKE3_IV[3],
        counter as u32,
        (counter >> 32) as u32,
        block_len,
        flags,
    ];
    let mut m = *block_words;
    b3_round(&mut state, &m);
    b3_permute(&mut m);
    b3_round(&mut state, &m);
    b3_permute(&mut m);
    b3_round(&mut state, &m);
    b3_permute(&mut m);
    b3_round(&mut state, &m);
    b3_permute(&mut m);
    b3_round(&mut state, &m);
    b3_permute(&mut m);
    b3_round(&mut state, &m);
    b3_permute(&mut m);
    b3_round(&mut state, &m);
    let mut i = 0usize;
    while i < 8 {
        state[i] ^= state[i + 8];
        state[i + 8] ^= cv[i];
        i += 1;
    }
    state
}

#[inline]
fn b3_first_8_words(out: [u32; 16]) -> [u32; 8] {
    [
        out[0], out[1], out[2], out[3], out[4], out[5], out[6], out[7],
    ]
}

#[inline]
fn b3_words_from_le_bytes(block: &[u8; 64]) -> [u32; 16] {
    let mut words = [0u32; 16];
    let mut i = 0usize;
    while i < 16 {
        let base = i * 4;
        words[i] = u32::from_le_bytes([
            block[base],
            block[base + 1],
            block[base + 2],
            block[base + 3],
        ]);
        i += 1;
    }
    words
}

#[derive(Clone, Copy)]
struct Blake3Output {
    input_chaining_value: [u32; 8],
    block_words: [u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
}

impl Blake3Output {
    #[inline]
    fn chaining_value(&self) -> [u32; 8] {
        b3_first_8_words(b3_compress(
            &self.input_chaining_value,
            &self.block_words,
            self.counter,
            self.block_len,
            self.flags,
        ))
    }

    fn root_digest_32(&self) -> [u8; 32] {
        let words = b3_compress(
            &self.input_chaining_value,
            &self.block_words,
            0,
            self.block_len,
            self.flags | BLAKE3_FLAG_ROOT,
        );
        let mut out = [0u8; 32];
        let mut i = 0usize;
        while i < 8 {
            let le = words[i].to_le_bytes();
            let base = i * 4;
            out[base] = le[0];
            out[base + 1] = le[1];
            out[base + 2] = le[2];
            out[base + 3] = le[3];
            i += 1;
        }
        out
    }
}

struct Blake3ChunkState {
    chaining_value: [u32; 8],
    chunk_counter: u64,
    block: [u8; BLAKE3_BLOCK_LEN],
    block_len: u8,
    blocks_compressed: u8,
    flags: u32,
}

impl Blake3ChunkState {
    fn new(key_words: [u32; 8], chunk_counter: u64, flags: u32) -> Self {
        Self {
            chaining_value: key_words,
            chunk_counter,
            block: [0u8; BLAKE3_BLOCK_LEN],
            block_len: 0,
            blocks_compressed: 0,
            flags,
        }
    }

    #[inline]
    fn len(&self) -> usize {
        BLAKE3_BLOCK_LEN * (self.blocks_compressed as usize) + (self.block_len as usize)
    }

    #[inline]
    fn start_flag(&self) -> u32 {
        if self.blocks_compressed == 0 {
            BLAKE3_FLAG_CHUNK_START
        } else {
            0
        }
    }

    fn update(&mut self, mut input: &[u8]) {
        while !input.is_empty() {
            if (self.block_len as usize) == BLAKE3_BLOCK_LEN {
                let block_words = b3_words_from_le_bytes(&self.block);
                self.chaining_value = b3_first_8_words(b3_compress(
                    &self.chaining_value,
                    &block_words,
                    self.chunk_counter,
                    BLAKE3_BLOCK_LEN as u32,
                    self.flags | self.start_flag(),
                ));
                self.blocks_compressed += 1;
                self.block = [0u8; BLAKE3_BLOCK_LEN];
                self.block_len = 0;
            }
            let want = BLAKE3_BLOCK_LEN - (self.block_len as usize);
            let take = if want < input.len() { want } else { input.len() };
            let start = self.block_len as usize;
            self.block[start..start + take].copy_from_slice(&input[..take]);
            self.block_len += take as u8;
            input = &input[take..];
        }
    }

    fn output(&self) -> Blake3Output {
        Blake3Output {
            input_chaining_value: self.chaining_value,
            block_words: b3_words_from_le_bytes(&self.block),
            counter: self.chunk_counter,
            block_len: u32::from(self.block_len),
            flags: self.flags | self.start_flag() | BLAKE3_FLAG_CHUNK_END,
        }
    }
}

fn b3_parent_output(
    left_cv: [u32; 8],
    right_cv: [u32; 8],
    key_words: [u32; 8],
    flags: u32,
) -> Blake3Output {
    let mut block_words = [0u32; 16];
    let mut i = 0usize;
    while i < 8 {
        block_words[i] = left_cv[i];
        block_words[i + 8] = right_cv[i];
        i += 1;
    }
    Blake3Output {
        input_chaining_value: key_words,
        block_words,
        counter: 0,
        block_len: BLAKE3_BLOCK_LEN as u32,
        flags: BLAKE3_FLAG_PARENT | flags,
    }
}

struct Blake3Hasher {
    chunk_state: Blake3ChunkState,
    key_words: [u32; 8],
    cv_stack: [[u32; 8]; 54],
    cv_stack_len: usize,
    flags: u32,
}

impl Blake3Hasher {
    fn new() -> Self {
        Self {
            chunk_state: Blake3ChunkState::new(BLAKE3_IV, 0, 0),
            key_words: BLAKE3_IV,
            cv_stack: [[0u32; 8]; 54],
            cv_stack_len: 0,
            flags: 0,
        }
    }

    fn push_stack(&mut self, cv: [u32; 8]) {
        self.cv_stack[self.cv_stack_len] = cv;
        self.cv_stack_len += 1;
    }

    fn pop_stack(&mut self) -> [u32; 8] {
        self.cv_stack_len -= 1;
        self.cv_stack[self.cv_stack_len]
    }

    fn add_chunk_chaining_value(&mut self, mut new_cv: [u32; 8], mut total_chunks: u64) {
        while (total_chunks & 1) == 0 {
            let left = self.pop_stack();
            new_cv = b3_parent_output(left, new_cv, self.key_words, self.flags).chaining_value();
            total_chunks >>= 1;
        }
        self.push_stack(new_cv);
    }

    fn update(&mut self, mut input: &[u8]) {
        while !input.is_empty() {
            if self.chunk_state.len() == BLAKE3_CHUNK_LEN {
                let chunk_cv = self.chunk_state.output().chaining_value();
                let total_chunks = self.chunk_state.chunk_counter + 1;
                self.add_chunk_chaining_value(chunk_cv, total_chunks);
                self.chunk_state = Blake3ChunkState::new(self.key_words, total_chunks, self.flags);
            }
            let want = BLAKE3_CHUNK_LEN - self.chunk_state.len();
            let take = if want < input.len() { want } else { input.len() };
            self.chunk_state.update(&input[..take]);
            input = &input[take..];
        }
    }

    fn finalize(&self) -> [u8; 32] {
        let mut output = self.chunk_state.output();
        let mut remaining = self.cv_stack_len;
        while remaining > 0 {
            remaining -= 1;
            output = b3_parent_output(
                self.cv_stack[remaining],
                output.chaining_value(),
                self.key_words,
                self.flags,
            );
        }
        output.root_digest_32()
    }
}

/// Standalone zero-crate, zero-unsafe, pure-integer BLAKE3-256 (official IV & 7-round G).
#[allow(dead_code)]
pub fn blake3_256(data: &[u8]) -> [u8; 32] {
    let mut h = Blake3Hasher::new();
    h.update(data);
    h.finalize()
}

/// Domain-separated 64-bit truncated BLAKE3 hash (little-endian first 8 bytes).
#[allow(dead_code)]
pub fn blake3_hash64(domain: u32, data: &[u8]) -> u64 {
    let mut h = Blake3Hasher::new();
    h.update(&domain.to_le_bytes());
    h.update(data);
    let d = h.finalize();
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

/// Domain-separated 256-bit BLAKE3 digest with length-prefixed framing.
#[allow(dead_code)]
pub fn blake3_domain_256(domain: &[u8], data: &[u8]) -> [u8; 32] {
    let mut h = Blake3Hasher::new();
    h.update(&(domain.len() as u32).to_le_bytes());
    h.update(domain);
    h.update(&(data.len() as u64).to_le_bytes());
    h.update(data);
    h.finalize()
}

/// Domain-separated multi-part 256-bit BLAKE3 digest with length-prefixed parts.
#[allow(dead_code)]
pub fn blake3_merge_256(domain: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Blake3Hasher::new();
    h.update(&(domain.len() as u32).to_le_bytes());
    h.update(domain);
    h.update(&(parts.len() as u32).to_le_bytes());
    for part in parts {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    h.finalize()
}

// ---------------------------------------------------------------------------
// Zero-libm, Zero-FMA Deterministic Math Module (`crate::det_math`)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
pub mod det_math {
    /// Canonicalize `-0.0` to `+0.0`.
    #[inline]
    pub fn canon_f32(x: f32) -> f32 {
        if x == 0.0 {
            0.0
        } else {
            x
        }
    }

    /// Deterministic floor to `i32` without `libm` `floor`/`floorf` (for `|x| < 2^30`).
    #[inline]
    pub fn det_floor_i32(x: f64) -> i32 {
        let i = x as i32;
        if (i as f64) > x {
            i - 1
        } else {
            i
        }
    }

    /// Deterministic round-to-nearest (ties away from zero) to `i32` without `libm`.
    #[inline]
    pub fn det_round_i32(x: f64) -> i32 {
        if x >= 0.0 {
            (x + 0.5) as i32
        } else {
            (x - 0.5) as i32
        }
    }

    /// Deterministic pure-IEEE Newton-Raphson square root (`< 0.5 ULP`, `0` `libm`, `0` FMA).
    #[inline]
    pub fn det_sqrt_f32(x: f32) -> f32 {
        if x <= 0.0 {
            return 0.0;
        }
        if !x.is_finite() {
            return x;
        }
        let xd = x as f64;
        let seed_bits = (xd.to_bits() >> 1).wrapping_add(0x1FF8_0000_0000_0000);
        let mut y = f64::from_bits(seed_bits);
        y = 0.5 * (y + xd / y);
        y = 0.5 * (y + xd / y);
        y = 0.5 * (y + xd / y);
        y = 0.5 * (y + xd / y);
        y = 0.5 * (y + xd / y);
        canon_f32(y as f32)
    }

    /// Deterministic `exp(x)` for `x <= 0.0` (`x <= -87.0 -> 0.0`, `x >= 0.0 -> 1.0`).
    /// Cody-Waite base-2 reduction via `det_floor_i32` + degree-10 Horner on `[0, ln 2)` in `f64`
    /// + exact exponent bit synthesis (`< 0.5 ULP`, `0` `libm`, `0` FMA).
    #[inline]
    pub fn det_exp_neg_f32(x: f32) -> f32 {
        if x >= 0.0 {
            return 1.0;
        }
        if x <= -87.0 {
            return 0.0;
        }
        const INV_LN2: f64 = 1.442_695_040_888_963_4;
        const LN2_HI: f64 = 0.693_147_180_369_123_8;
        const LN2_LO: f64 = 1.908_214_929_270_587_7e-10;
        let xd = x as f64;
        let k = det_floor_i32(xd * INV_LN2);
        let kf = k as f64;
        let r = (xd - kf * LN2_HI) - kf * LN2_LO;
        let mut p = 1.0 / 3_628_800.0;
        p = p * r + (1.0 / 362_880.0);
        p = p * r + (1.0 / 40_320.0);
        p = p * r + (1.0 / 5_040.0);
        p = p * r + (1.0 / 720.0);
        p = p * r + (1.0 / 120.0);
        p = p * r + (1.0 / 24.0);
        p = p * r + (1.0 / 6.0);
        p = p * r + 0.5;
        p = p * r + 1.0;
        p = p * r + 1.0;
        let exp_bits = ((1023i64 + (k as i64)) as u64) << 52;
        let scale = f64::from_bits(exp_bits);
        canon_f32((p * scale) as f32)
    }

    /// Deterministic `(sin(x), cos(x))` via Cody-Waite quarter-period reduction + degree-11/10
    /// Horner minimax on `[-pi/4, pi/4]` (`< 1.0 ULP`, `0` `libm`, `0` FMA).
    #[inline]
    pub fn det_sin_cos_f32(x: f32) -> (f32, f32) {
        const TWO_OVER_PI: f64 = 0.636_619_772_367_581_4;
        const PI_OVER_2_HI: f64 = 1.570_796_326_734_125_6;
        const PI_OVER_2_LO: f64 = 6.077_100_506_506_192e-11;
        let xd = x as f64;
        let q = det_round_i32(xd * TWO_OVER_PI);
        let qf = q as f64;
        let r = (xd - qf * PI_OVER_2_HI) - qf * PI_OVER_2_LO;
        let r2 = r * r;

        let mut sp = -1.0 / 39_916_800.0;
        sp = sp * r2 + (1.0 / 362_880.0);
        sp = sp * r2 - (1.0 / 5_040.0);
        sp = sp * r2 + (1.0 / 120.0);
        sp = sp * r2 - (1.0 / 6.0);
        sp = sp * r2 + 1.0;
        let s = r * sp;

        let mut cp = -1.0 / 3_628_800.0;
        cp = cp * r2 + (1.0 / 40_320.0);
        cp = cp * r2 - (1.0 / 720.0);
        cp = cp * r2 + (1.0 / 24.0);
        cp = cp * r2 - 0.5;
        let c = cp * r2 + 1.0;

        let (sout, cout) = match q & 3 {
            0 => (s, c),
            1 => (c, -s),
            2 => (-s, -c),
            _ => (-c, s),
        };
        (canon_f32(sout as f32), canon_f32(cout as f32))
    }

    /// Deterministic `tan(x)` clamped to `[0.0, 1.48]` via `det_sin_cos_f32`.
    #[inline]
    pub fn det_tan_half_pi_f32(x: f32) -> f32 {
        let clamped = if x < 0.0 {
            0.0
        } else if x > 1.48 {
            1.48
        } else {
            x
        };
        let (s, c) = det_sin_cos_f32(clamped);
        canon_f32(s / c)
    }

    /// Deterministic Padé `[3/2]` approximation of `tanh(x)` clamped to `[-3.0, 3.0]`.
    #[inline]
    pub fn det_tanh_pade_f32(x: f32) -> f32 {
        let c = if x < -3.0 {
            -3.0
        } else if x > 3.0 {
            3.0
        } else {
            x
        };
        let x2 = c * c;
        canon_f32((c * (27.0 + x2)) / (27.0 + 9.0 * x2))
    }

    /// Precomputed 64-sample raised-cosine fade-out table: `0.5 * (1 + cos(pi * i / 64))`.
    pub const COS_FADE_64: [f32; 64] = [
        1.00000000, 0.99939773, 0.99759236, 0.99458825,
        0.99039264, 0.98501563, 0.97847017, 0.97077203,
        0.96193977, 0.95199465, 0.94096063, 0.92886431,
        0.91573481, 0.90160377, 0.88650523, 0.87047556,
        0.85355339, 0.83577948, 0.81719664, 0.79784965,
        0.77778512, 0.75705137, 0.73569837, 0.71377755,
        0.69134172, 0.66844493, 0.64514234, 0.62149009,
        0.59754516, 0.57336524, 0.54900857, 0.52453384,
        0.50000000, 0.47546616, 0.45099143, 0.42663476,
        0.40245484, 0.37850991, 0.35485766, 0.33155507,
        0.30865828, 0.28622245, 0.26430163, 0.24294863,
        0.22221488, 0.20215035, 0.18280336, 0.16422052,
        0.14644661, 0.12952444, 0.11349477, 0.09839623,
        0.08426519, 0.07113569, 0.05903937, 0.04800535,
        0.03806023, 0.02922797, 0.02152983, 0.01498437,
        0.00960736, 0.00541175, 0.00240764, 0.00060227,
    ];

    #[inline]
    pub fn det_cos_fade_64(idx: usize) -> f32 {
        if idx < 64 {
            COS_FADE_64[idx]
        } else {
            0.0
        }
    }

    /// Exact IEC 61966-2-1 sRGB-to-linear LUT quantized to `0..=65535` (512 B `.rodata`, `0` `powf`).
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

    #[inline]
    pub fn srgb8_to_lin_q16(v: u8) -> u16 {
        SRGB_TO_LIN_Q16[v as usize]
    }

    #[inline]
    fn part1by1(v: u16) -> u32 {
        let mut x = v as u32;
        x = (x | (x << 8)) & 0x00FF_00FF;
        x = (x | (x << 4)) & 0x0F0F_0F0F;
        x = (x | (x << 2)) & 0x3333_3333;
        x = (x | (x << 1)) & 0x5555_5555;
        x
    }

    #[inline]
    fn compact1by1(mut x: u32) -> u16 {
        x &= 0x5555_5555;
        x = (x | (x >> 1)) & 0x3333_3333;
        x = (x | (x >> 2)) & 0x0F0F_0F0F;
        x = (x | (x >> 4)) & 0x00FF_00FF;
        x = (x | (x >> 8)) & 0x0000_FFFF;
        x as u16
    }

    #[inline]
    pub fn morton2_encode(x: u16, y: u16) -> u32 {
        part1by1(x) | (part1by1(y) << 1)
    }

    #[inline]
    pub fn morton2_decode(m: u32) -> (u16, u16) {
        (compact1by1(m), compact1by1(m >> 1))
    }
}

// ---------------------------------------------------------------------------
// Orchestration, Pass Criteria & Serialization
// ---------------------------------------------------------------------------

/// Owner target for the CPU, work and memory cuts. It sets the label and nothing else.
pub const SAVINGS_TARGET_PCT: f64 = 70.0;

/// What each kernel is compared with. "m6: <what>" is an M6 code path and "standard: <name>" is a fair
/// standard algorithm that bills the same things. "uncached" repeats work that an engine keeps, and
/// "synthetic" is any other comparison: the two arms do different work or count by different rules.
/// No saving against the last two may be published.
pub const BASELINES: [(&str, &str); 18] = [
    ("O1", "m6: dirty layout and measure cache, full quad list"),
    ("O2", "standard: step every spring, scan the row heights"),
    ("O3", "m6: page bands, one scissor draw a clip"),
    ("O4", "standard: scan every node, Tarjan, atan2"),
    ("O5", "m6: parsed parts into a scratch string, shape cache"),
    ("O6", "standard: command heap, full voice scan, M6 limiter"),
    ("O7", "standard: active voices, HRIR each, f32 dense FDN"),
    ("O8", "standard: 16-row table rebuilt every tick"),
    ("O9", "standard: hash map and sort, f32 ring"),
    ("O10", "standard: M6 dirty-cone recook, incremental 4-ary tree"),
    ("O11", "synthetic"),
    ("O12", "standard: one replay a drain, rANS and two parity rows"),
    ("O13", "standard: one shared hash pass, one 2 MiB staging buffer"),
    ("O14", "m6: block dedup, matched immutable digest reuse"),
    ("O15", "synthetic"),
    ("O16", "standard: M6 checksum trail, replay from tick 0, plain ddmin"),
    ("O17", "synthetic"),
    ("O18", "synthetic"),
];

/// Expected digest of each kernel. Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every kernel.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("O1", 0x6862d1694e97e81f),
    ("O2", 0x7bc74431e36c4c35),
    ("O3", 0xf825e073dcbc0f74),
    ("O4", 0xcce99410b783f371),
    ("O5", 0x7bdc83a009c08558),
    ("O6", 0x12d2f36ae0d69b0c),
    ("O7", 0x9527c8fbadc80fc6),
    ("O8", 0x00f2619a448a462a),
    ("O9", 0xd34ce79239be9c86),
    ("O10", 0x8227c181586d357f),
    ("O11", 0xe7e647b8536f3b29),
    ("O12", 0xe012089e82c8a0be),
    ("O13", 0xb1eac7bee048f33e),
    ("O14", 0xa32c3e4fe6910308),
    ("O15", 0xef67baed6845b672),
    ("O16", 0xdebed362145363e8),
    ("O17", 0xcc6859aa6faebe10),
    ("O18", 0xe5db56d1081fe305),
];
/// Expected `[baseline_work, v2_work, baseline_bytes, v2_bytes]` of each kernel.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("O1", [162010, 44298, 352644, 435084]),
    ("O2", [1545054, 4502, 208768, 234364]),
    ("O3", [208, 3, 75776, 68040]),
    ("O4", [2111148, 114096, 20040, 21354]),
    ("O5", [592623, 397358, 12411, 11652]),
    ("O6", [124488, 46899, 128504, 133888]),
    ("O7", [3411968, 2192224, 81048, 44348]),
    ("O8", [45888, 22540, 2304, 2544]),
    ("O9", [58409, 52258, 75608, 38480]),
    ("O10", [212, 192, 206496, 171592]),
    ("O11", [489592, 9255, 2272256, 2157672]),
    ("O12", [128405, 113945, 17508, 15936]),
    ("O13", [404019, 197706, 2171200, 211920]),
    ("O14", [394672, 471866, 131760, 72192]),
    ("O15", [14336, 14424, 451112, 79680]),
    ("O16", [17853, 630, 29192, 39232]),
    ("O17", [59954, 3618, 321864, 30432]),
    ("O18", [815880, 244000, 1234812, 83096]),
];

pub fn baseline(id: &str) -> &'static str {
    BASELINES.iter().find(|b| b.0 == id).expect("every kernel names its baseline").1
}

/// `cuts` holds the CPU, work and memory cuts that exist for the kernel.
pub fn savings_label(baseline: &str, cuts: &[f64]) -> &'static str {
    if !baseline.starts_with("m6: ") && !baseline.starts_with("standard: ") {
        "no fair baseline"
    } else if cuts.iter().all(|cut| *cut >= SAVINGS_TARGET_PCT) {
        "meets target"
    } else {
        "below target"
    }
}

fn pin_ok<T: PartialEq>(pins: &[(&str, T)], id: &str, got: T) -> bool {
    pins.is_empty() || pins.iter().any(|(pinned_id, want)| *pinned_id == id && *want == got)
}

pub fn kernel_label(r: &KernelReport) -> &'static str {
    savings_label(baseline(r.id), &[r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct])
}

fn correct_against(r: &KernelReport, digests: &[(&str, u64)], counts: &[(&str, [u64; 4])]) -> bool {
    r.invariant_ok
        && pin_ok(digests, r.id, r.digest)
        && pin_ok(counts, r.id, [r.baseline_work, r.v2_work, r.baseline_bytes, r.v2_bytes])
}

/// Correctness only: the invariants hold and the digest and the counts equal their pins. The other
/// term, one digest in every timing round, is asserted by `same_round_digest` while the rounds run.
pub fn correct_ok(r: &KernelReport) -> bool {
    correct_against(r, PINNED_DIGEST, PINNED_COUNTS)
}

/// One timed arm must return the same digest in every round.
fn same_round_digest(seen: &mut Option<u64>, got: u64) {
    let first = *seen.get_or_insert(got);
    assert!(first == got, "a timing round returned digest 0x{got:016x}, the first one 0x{first:016x}");
}

/// A failed assert is a correctness failure, so the process ends with 1 and not with Rust's 101.
fn exit_1_on_panic() {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("correctness failure: {info}");
        std::process::exit(1);
    }));
}

pub fn compute_combined_digest(reports: &[KernelReport]) -> u64 {
    let mut acc: u64 = MASTER_SEED;
    for r in reports {
        acc = mix_u64(acc, fnv1a64(r.id.as_bytes()));
        acc = mix_u64(acc, fnv1a64(r.name.as_bytes()));
        acc = mix_u64(acc, r.digest);
        acc = mix_u64(acc, u64::from(r.invariant_ok));
    }
    acc
}

pub fn run_all_kernels() -> (Vec<KernelReport>, u64) {
    let mut reports = Vec::with_capacity(18);
    reports.extend(ui_loc::run_all());
    reports.extend(audio_dsp::run_all());
    reports.extend(studio_coop_ops::run_all());
    reports.extend(debug_ai_a11y::run_all());
    let digest = compute_combined_digest(&reports);
    (reports, digest)
}

pub fn check_root_abi() {
    assert_eq!(std::mem::size_of::<SplitMix64>(), 8);
    assert_eq!(std::mem::size_of_val(&det_math::SRGB_TO_LIN_Q16), 512);
    assert_eq!(std::mem::size_of_val(&det_math::COS_FADE_64), 256);
    assert!(std::mem::size_of::<KernelReport>() >= 96);
    ui_loc::check_abi_layouts();
    audio_dsp::check_abi_layouts();
    studio_coop_ops::check_abi_layouts();
    debug_ai_a11y::check_abi_layouts();
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn format_json_f64(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.4}")
    } else {
        "0.0".to_string()
    }
}

fn print_json(reports: &[KernelReport], combined_digest: u64, all_passed: bool) {
    println!("{{");
    println!("  \"suite\": \"ops_studio_core_v2\",");
    println!("  \"schema_version\": 1,");
    println!("  \"all_passed\": {},", if all_passed { "true" } else { "false" });
    println!("  \"overall_state_digest\": \"0x{combined_digest:016x}\",");
    println!("  \"state_digest\": \"0x{combined_digest:016x}\",");
    println!("  \"kernel_count\": {},", reports.len());
    println!("  \"savings_target_pct\": {SAVINGS_TARGET_PCT:.1},");
    println!("  \"kernels\": [");
    for (idx, r) in reports.iter().enumerate() {
        let passed = correct_ok(r);
        let comma = if idx + 1 < reports.len() { "," } else { "" };
        println!("    {{");
        println!("      \"id\": \"{}\",", json_escape(r.id));
        println!("      \"name\": \"{}\",", json_escape(r.name));
        println!("      \"subsystem\": \"{}\",", json_escape(r.subsystem));
        println!("      \"passed\": {},", if passed { "true" } else { "false" });
        println!("      \"invariant_ok\": {},", if r.invariant_ok { "true" } else { "false" });
        println!("      \"baseline_us\": {},", format_json_f64(r.baseline_us));
        println!("      \"v2_us\": {},", format_json_f64(r.v2_us));
        println!("      \"cpu_reduction_pct\": {},", format_json_f64(r.cpu_reduction_pct));
        println!("      \"baseline_work\": {},", r.baseline_work);
        println!("      \"v2_work\": {},", r.v2_work);
        println!("      \"work_reduction_pct\": {},", format_json_f64(r.work_reduction_pct));
        println!("      \"baseline_bytes\": {},", r.baseline_bytes);
        println!("      \"v2_bytes\": {},", r.v2_bytes);
        println!("      \"mem_reduction_pct\": {},", format_json_f64(r.mem_reduction_pct));
        println!("      \"baseline\": \"{}\",", json_escape(baseline(r.id)));
        println!("      \"savings\": \"{}\",", kernel_label(r));
        println!("      \"digest\": \"0x{:016x}\",", r.digest);
        println!("      \"notes\": \"{}\"", json_escape(&r.notes));
        println!("    }}{comma}");
    }
    println!("  ]");
    println!("}}");
}

fn short_subsys(s: &str) -> &str {
    let token = s.split_whitespace().next().unwrap_or(s);
    if token.len() <= 16 {
        token
    } else {
        &token[..16]
    }
}

fn print_table(reports: &[KernelReport], combined_digest: u64, all_passed: bool) {
    println!("Sapphire M7 OpsStudioCore v2 — 18-Kernel Safe-Rust Benchmark & Determinism Suite");
    println!(
        "{:<4} {:<35} {:<16} {:>9} {:>9} {:>7} {:>7} {:>7} {:>4} {:>18}  {}",
        "ID", "Kernel", "Subsys", "Base us", "v2 us", "CPU%", "Work%", "Mem%", "Inv", "Digest", "Savings (baseline)"
    );
    println!("{}", "-".repeat(127));
    let mut pass_cnt = 0usize;
    for r in reports {
        let ok = correct_ok(r);
        if ok {
            pass_cnt += 1;
        }
        println!(
            "{:<4} {:<35} {:<16} {:>9.2} {:>9.2} {:>6.2}% {:>6.2}% {:>6.2}% {:>4} 0x{:016x}  {} ({})",
            r.id,
            r.name,
            short_subsys(r.subsystem),
            r.baseline_us,
            r.v2_us,
            r.cpu_reduction_pct,
            r.work_reduction_pct,
            r.mem_reduction_pct,
            if r.invariant_ok { "OK" } else { "FAIL" },
            r.digest,
            kernel_label(r),
            baseline(r.id),
        );
    }
    println!("{}", "-".repeat(127));
    println!(
        "Summary: {}/{} kernels correct | overall_state_digest=0x{:016x} | status={}",
        pass_cnt,
        reports.len(),
        combined_digest,
        if all_passed { "PASS" } else { "FAIL" }
    );
}

fn main() {
    exit_1_on_panic();
    let args: Vec<String> = env::args().skip(1).collect();
    let mut json_mode = false;
    let mut check_abi_only = false;
    let mut filter_kernel: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "--text" => json_mode = false,
            "--check-abi" => check_abi_only = true,
            "--kernel" | "--gate" => {
                if i + 1 >= args.len() {
                    eprintln!("error: {} requires a kernel ID (e.g. O1..O18)", args[i]);
                    process::exit(2);
                }
                i += 1;
                filter_kernel = Some(args[i].clone());
            }
            other => {
                eprintln!("unknown argument: {other}");
                process::exit(2);
            }
        }
        i += 1;
    }

    if check_abi_only {
        check_root_abi();
        println!("OpsStudioCore v2 ABI layout check: OK");
        return;
    }

    let (mut reports, mut combined_digest) = run_all_kernels();
    if let Some(ref want) = filter_kernel {
        reports.retain(|r| r.id.eq_ignore_ascii_case(want) || r.name.eq_ignore_ascii_case(want));
        if reports.is_empty() {
            eprintln!("error: unknown kernel '{want}'");
            process::exit(2);
        }
        combined_digest = compute_combined_digest(&reports);
    }

    let expected_count_ok = filter_kernel.is_some() || reports.len() == 18;
    let all_passed = expected_count_ok && reports.iter().all(correct_ok);

    if json_mode {
        print_json(&reports, combined_digest, all_passed);
    } else {
        print_table(&reports, combined_digest, all_passed);
    }

    if !all_passed {
        process::exit(1);
    }
}

#[cfg(test)]
mod root_tests {
    use super::*;

    fn to_hex(bytes: &[u8; 32]) -> String {
        let mut s = String::with_capacity(64);
        for &b in bytes {
            use std::fmt::Write;
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    #[test]
    fn root_splitmix64_determinism_and_float_ranges() {
        let mut a = SplitMix64::new(MASTER_SEED);
        let mut b = SplitMix64::new(MASTER_SEED);
        let mut seen = [0u64; 16];
        for i in 0..16 {
            let va = a.next_u64();
            let vb = b.next_u64();
            assert_eq!(va, vb);
            seen[i] = va;
        }
        for i in 0..16 {
            for j in (i + 1)..16 {
                assert_ne!(seen[i], seen[j]);
            }
        }
        let mut c = SplitMix64::new(42);
        let mut d = SplitMix64::new(42);
        assert_eq!(c.next_u32(), (d.next_u64() >> 32) as u32);
        for _ in 0..64 {
            let u = c.f32_01();
            assert!((0.0..1.0).contains(&u), "f32_01 out of [0,1): {u}");
            let r = c.f32_range(-5.0, 12.0);
            assert!((-5.0..=12.0).contains(&r), "f32_range out of bounds: {r}");
        }
    }

    #[test]
    fn root_fnv1a64_and_mix_u64_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
        let m1 = mix_u64(0x1234_5678, 1);
        let m2 = mix_u64(0x1234_5678, 2);
        assert_ne!(m1, m2);
        assert_eq!(mix_u64(0x1234_5678, 1), m1);
    }

    #[test]
    fn root_blake3_256_official_kat_and_domain_separation() {
        // Official BLAKE3 test vectors (empty, 1-byte [0], "abc", 64-byte, 1025-byte multi-chunk).
        assert_eq!(
            to_hex(&blake3_256(b"")),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
        assert_eq!(
            to_hex(&blake3_256(&[0u8])),
            "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213"
        );
        assert_eq!(
            to_hex(&blake3_256(b"abc")),
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
        );
        let seq64: Vec<u8> = (0..64usize).map(|i| (i % 251) as u8).collect();
        assert_eq!(
            to_hex(&blake3_256(&seq64)),
            "4eed7141ea4a5cd4b788606bd23f46e212af9cacebacdc7d1f4c6dc7f2511b98"
        );
        let seq1025: Vec<u8> = (0..1025usize).map(|i| (i % 251) as u8).collect();
        assert_eq!(
            to_hex(&blake3_256(&seq1025)),
            "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444"
        );
        // Domain separation & multi-part framing invariants.
        assert_ne!(blake3_hash64(1, b"sapphire"), blake3_hash64(2, b"sapphire"));
        assert_ne!(
            blake3_domain_256(b"domA", b"payload"),
            blake3_domain_256(b"domB", b"payload")
        );
        assert_ne!(
            blake3_merge_256(b"m", &[b"ab", b"c"]),
            blake3_merge_256(b"m", &[b"a", b"bc"])
        );
    }

    #[test]
    fn root_det_isqrt_u64_exact_boundaries() {
        let cases: &[(u64, u64)] = &[
            (0, 0),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 2),
            (15, 3),
            (16, 4),
            (17, 4),
            (1_000_000, 1_000),
            (u64::MAX, 4_294_967_295),
        ];
        for &(x, want) in cases {
            let got = det_isqrt_u64(x);
            assert_eq!(got, want, "det_isqrt_u64({x}) = {got}, expected {want}");
        }
    }

    #[test]
    fn root_det_math_zero_libm_accuracy_and_morton() {
        use det_math::*;
        assert_eq!(canon_f32(-0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(det_floor_i32(3.9), 3);
        assert_eq!(det_floor_i32(-3.1), -4);
        assert_eq!(det_floor_i32(-3.0), -3);
        assert_eq!(det_round_i32(2.5), 3);
        assert_eq!(det_round_i32(-2.5), -3);

        for &v in &[0.0f32, 1.0, 2.0, 9.0, 0.25, 1e-12, 1e-38, 123_456.75] {
            let s = det_sqrt_f32(v);
            if v > 0.0 {
                let rel = ((s as f64) * (s as f64) - (v as f64)).abs() / (v as f64);
                assert!(rel < 1e-6, "det_sqrt_f32({v})={s} rel err {rel}");
            } else {
                assert_eq!(s, 0.0);
            }
        }

        assert_eq!(det_exp_neg_f32(0.0), 1.0);
        assert_eq!(det_exp_neg_f32(-90.0), 0.0);
        let e1 = det_exp_neg_f32(-1.0);
        assert!((e1 - 0.367_879_45).abs() < 1e-6, "exp(-1) = {e1}");
        let e5 = det_exp_neg_f32(-5.0);
        assert!((e5 - 0.006_737_947).abs() < 1e-7, "exp(-5) = {e5}");

        for step in -24..=24 {
            let angle = (step as f32) * 0.3125;
            let (s, c) = det_sin_cos_f32(angle);
            let norm = (s as f64) * (s as f64) + (c as f64) * (c as f64);
            assert!((norm - 1.0).abs() < 2e-6, "sin^2+cos^2={norm} at {angle}");
        }
        let (s_half_pi, c_half_pi) = det_sin_cos_f32(std::f32::consts::FRAC_PI_2);
        assert!((s_half_pi - 1.0).abs() < 1e-6);
        assert!(c_half_pi.abs() < 1e-6);

        assert!((det_tan_half_pi_f32(std::f32::consts::FRAC_PI_4) - 1.0).abs() < 1e-6);
        assert!((det_tanh_pade_f32(0.0)).abs() < 1e-7);
        assert!((det_tanh_pade_f32(1.0) - 0.777_777_8).abs() < 1e-5);
        assert!((det_cos_fade_64(0) - 1.0).abs() < 1e-6);
        assert!((det_cos_fade_64(32) - 0.5).abs() < 1e-6);
        assert_eq!(det_cos_fade_64(64), 0.0);

        assert_eq!(srgb8_to_lin_q16(0), 0);
        assert_eq!(srgb8_to_lin_q16(255), 65_535);
        assert!(srgb8_to_lin_q16(128) > 13_000 && srgb8_to_lin_q16(128) < 15_000);

        for &(x, y) in &[(0u16, 0u16), (1, 0), (0, 1), (37, 91), (65_535, 65_535)] {
            let m = morton2_encode(x, y);
            assert_eq!(morton2_decode(m), (x, y));
        }
    }

    #[test]
    fn root_reduction_pct_json_escape_and_abi() {
        check_root_abi();
        assert_eq!(reduction_pct(0.0, 10.0), 0.0);
        assert_eq!(reduction_pct(100.0, 25.0), 75.0);
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }

    #[test]
    fn root_savings_only_set_the_label() {
        for fair in ["m6: x", "standard: x"] {
            assert_eq!(savings_label(fair, &[70.0, 70.0, 70.0]), "meets target");
            for cuts in [[69.9, 99.0, 99.0], [99.0, 69.9, 99.0], [99.0, 99.0, 69.9]] {
                assert_eq!(savings_label(fair, &cuts), "below target");
            }
            assert_eq!(savings_label(fair, &[99.0]), "meets target"); // a cut that does not exist is left out
        }
        for unfair in ["synthetic", "uncached"] {
            assert_eq!(savings_label(unfair, &[99.0, 99.0, 99.0]), "no fair baseline");
        }
    }

    #[test]
    fn root_correct_ok_reads_the_invariant_and_the_pins_only() {
        let mut r = KernelReport {
            id: "O1",
            name: "x",
            subsystem: "x",
            baseline_us: 2.0,
            v2_us: 1.9,
            cpu_reduction_pct: 5.0,
            baseline_work: 10,
            v2_work: 9,
            work_reduction_pct: 10.0,
            baseline_bytes: 8,
            v2_bytes: 7,
            mem_reduction_pct: 12.5,
            digest: 0xD1,
            invariant_ok: true,
            notes: String::new(),
        };
        let (digests, counts) = ([("O1", 0xD1)], [("O1", [10, 9, 8, 7])]);
        assert!(correct_against(&r, &[], &[]) && correct_against(&r, &digests, &counts));
        (r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct) = (99.0, 99.0, 99.0);
        assert!(correct_against(&r, &digests, &counts));
        assert!(!correct_against(&r, &[("O1", 0xD2)], &counts), "wrong digest");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&r, &digests, &wrong), "wrong count {i}");
        }
        assert!(!correct_against(&r, &[("O2", 0xD1)], &counts), "kernel without a pin");
        r.invariant_ok = false;
        assert!(!correct_against(&r, &digests, &counts));
    }

    #[test]
    fn root_every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("O{}", i + 1));
            let what = name.strip_prefix("m6: ").or_else(|| name.strip_prefix("standard: "));
            assert!(what.is_some_and(|w| !w.is_empty()) || matches!(*name, "uncached" | "synthetic"), "{id} {name}");
        }
    }

    #[test]
    #[should_panic(expected = "a timing round returned digest")]
    fn root_a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        measure_us(0, 1, || {
            calls += 1;
            calls
        });
    }

    #[test]
    fn root_all_18_kernels_correct_and_bit_deterministic() {
        let (r1, dig1) = run_all_kernels();
        let (r2, dig2) = run_all_kernels();
        assert_eq!(r1.len(), 18, "expected 18 kernels O1..O18, got {}", r1.len());
        assert_eq!(r2.len(), 18);
        assert_eq!(dig1, dig2, "combined digest mismatch across repeated runs");

        for (idx, (a, b)) in r1.iter().zip(r2.iter()).enumerate() {
            let expected_id = format!("O{}", idx + 1);
            assert_eq!(a.id, expected_id, "kernel order mismatch at index {idx}");
            assert_eq!(a.digest, b.digest, "{} non-deterministic digest", a.id);
            assert!(correct_ok(a), "{} is not correct ({})", a.id, a.notes);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
        }
    }
}
