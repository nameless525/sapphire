#![forbid(unsafe_code)]
//! Sapphire M7 — ProcGenCore v2 12-Kernel Safe-Rust Benchmark, ABI & Determinism Suite.
//!
//! Standalone zero-external-crate Rust (`std` only, `#![forbid(unsafe_code)]`).
//! Compiles offline in one invocation with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/procgen_core_v2.rs
//! (adding `-C target-feature=-fma` on x86_64).
//!
//! Implements all 12 bit-deterministic Procedural Graphics & PCG kernels (`P1`..`P12`)
//! across 2 submodules:
//!   procgen_v2/proc_gfx.rs  P1..P6   (D17 VX1/VX4, KernelMath, Stage.{define,mesh,material,render})
//!   procgen_v2/proc_pcg.rs  P7..P12  (D15 BI8/BI9/BI3a, D28 BS2, D29 PL4, D36 BT2, Stage.mesh)
//! See procgen_v2/README.md for the additional P8, P9 and P10 cook experiments.
//!
//! CLI flags:
//!   --text (default)     Human-readable scorecard table
//!   --json               Machine-readable JSON report
//!   --kernel <P1..P12>   Run a single kernel by id or name; the others do not run (alias: --gate)
//!   --check-abi          Verify compile-time and runtime ABI layout invariants
//!   --ford-history       JSON, static ford edits checked against fresh P8 solves
//!   --hydrology-edits    JSON, paired edit traces including cold start and fallback
//!   --scatter-cold       JSON, paired cold P9 cooks and independent dart control
//!   --scatter-closure    JSON, paired P9 mask, conflict closure and pack timings
//!   --wfc-supports       JSON, paired P10 supports and 1,000 seeded wire checks

#[path = "procgen_v2/proc_gfx.rs"]
pub mod proc_gfx;
#[path = "procgen_v2/proc_pcg.rs"]
pub mod proc_pcg;

use std::env;
use std::mem::{align_of, offset_of, size_of};
use std::process;
use std::time::Instant;

// ---------------------------------------------------------------------------
// Shared Benchmark Report, Constants & Deterministic Helpers (Contract P1..P12)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
pub const MASTER_SEED: u64 = 0x5A99_410E_0007_0007;
#[allow(dead_code)]
pub const Q16_ONE: i32 = 65_536;
#[allow(dead_code)]
pub const Q16_INV_SQRT2: i32 = 46_341;

#[derive(Clone, Debug)]
pub struct KernelResult {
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

/// Alias matching prior Pillar core_v2 harnesses (`KernelReport` == `KernelResult`).
#[allow(dead_code)]
pub type KernelReport = KernelResult;

// ---------------------------------------------------------------------------
// Shared POD Vertex & Pure-Integer Quantization Helpers (P1 & P12 Shared ABI)
// ---------------------------------------------------------------------------

/// `16 B` (`4 × u32`) `G2 @0` `storage<u32>` vertex-pulled format shared by `P1` and `P12`.
///
/// Exact little-endian word layout:
///   word0 (0..4):  `pos_u16[0] | (pos_u16[1] << 16)`
///   word1 (4..8):  `pos_u16[2] | (oct_nrm << 16)`
///   word2 (8..12): `uv_u16[0]  | (uv_u16[1] << 16)`
///   word3 (12..16): `rgba8`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoreVertexMl16 {
    pub pos_u16: [u16; 3],
    pub oct_nrm: u16,
    pub uv_u16: [u16; 2],
    pub rgba8: u32,
}

const _: () = assert!(size_of::<CoreVertexMl16>() == 16);
const _: () = assert!(align_of::<CoreVertexMl16>() == 4);
const _: () = assert!(offset_of!(CoreVertexMl16, pos_u16) == 0);
const _: () = assert!(offset_of!(CoreVertexMl16, oct_nrm) == 6);
const _: () = assert!(offset_of!(CoreVertexMl16, uv_u16) == 8);
const _: () = assert!(offset_of!(CoreVertexMl16, rgba8) == 12);

#[allow(dead_code)]
impl CoreVertexMl16 {
    #[inline]
    pub const fn pack(
        pos_u16: [u16; 3],
        oct_nrm: u16,
        uv_u16: [u16; 2],
        rgba8: u32,
    ) -> Self {
        Self {
            pos_u16,
            oct_nrm,
            uv_u16,
            rgba8,
        }
    }

    #[inline]
    pub const fn to_words_u32(self) -> [u32; 4] {
        [
            (self.pos_u16[0] as u32) | ((self.pos_u16[1] as u32) << 16),
            (self.pos_u16[2] as u32) | ((self.oct_nrm as u32) << 16),
            (self.uv_u16[0] as u32) | ((self.uv_u16[1] as u32) << 16),
            self.rgba8,
        ]
    }

    #[inline]
    pub const fn from_words_u32(w: [u32; 4]) -> Self {
        Self {
            pos_u16: [w[0] as u16, (w[0] >> 16) as u16, w[1] as u16],
            oct_nrm: (w[1] >> 16) as u16,
            uv_u16: [w[2] as u16, (w[2] >> 16) as u16],
            rgba8: w[3],
        }
    }

    #[inline]
    pub const fn to_le_bytes(self) -> [u8; 16] {
        let w = self.to_words_u32();
        let b0 = w[0].to_le_bytes();
        let b1 = w[1].to_le_bytes();
        let b2 = w[2].to_le_bytes();
        let b3 = w[3].to_le_bytes();
        [
            b0[0], b0[1], b0[2], b0[3], b1[0], b1[1], b1[2], b1[3], b2[0], b2[1], b2[2], b2[3],
            b3[0], b3[1], b3[2], b3[3],
        ]
    }
}

/// Pure-integer branchless-fold octahedral normal encoder (`i8 × 2` packed into `u16`).
/// Accepts any signed normal scale (e.g., Q16.16 or Q15). Degenerate `(0, 0, 0)` maps
/// deterministically to `(0, 0)` (`+Z`) with zero `NaN` or panic.
#[allow(dead_code)]
#[inline]
pub fn oct16_encode_q16(nx: i32, ny: i32, nz: i32) -> u16 {
    let x = nx as i64;
    let y = ny as i64;
    let z = nz as i64;
    let l1 = x.abs() + y.abs() + z.abs();
    if l1 == 0 {
        return 0;
    }
    let mut px = (x << 16) / l1;
    let mut py = (y << 16) / l1;
    if z < 0 {
        let sx = if px >= 0 { 1i64 } else { -1i64 };
        let sy = if py >= 0 { 1i64 } else { -1i64 };
        let fx = (65_536 - py.abs()) * sx;
        let fy = (65_536 - px.abs()) * sy;
        px = fx;
        py = fy;
    }
    let rx = if px >= 0 { 32_768 } else { -32_768 };
    let ry = if py >= 0 { 32_768 } else { -32_768 };
    let qx = ((px * 127 + rx) / 65_536).clamp(-127, 127) as i8;
    let qy = ((py * 127 + ry) / 65_536).clamp(-127, 127) as i8;
    (qx as u8 as u16) | ((qy as u8 as u16) << 8)
}

/// Pure-integer octahedral normal decoder returning a Q16.16 unit vector (`0` `libm`, `0` FMA).
#[allow(dead_code)]
#[inline]
pub fn oct16_decode_q16(oct: u16) -> [i32; 3] {
    let ox = (oct as u8) as i8 as i64;
    let oy = ((oct >> 8) as u8) as i8 as i64;
    let mut px = (ox << 16) / 127;
    let mut py = (oy << 16) / 127;
    let pz = 65_536 - px.abs() - py.abs();
    if pz < 0 {
        let sx = if px >= 0 { 1i64 } else { -1i64 };
        let sy = if py >= 0 { 1i64 } else { -1i64 };
        let fx = (65_536 - py.abs()) * sx;
        let fy = (65_536 - px.abs()) * sy;
        px = fx;
        py = fy;
    }
    let len2 = (px * px + py * py + pz * pz) as u64;
    let len = det_isqrt_u64(len2).max(1) as i64;
    [
        ((px << 16) / len) as i32,
        ((py << 16) / len) as i32,
        ((pz << 16) / len) as i32,
    ]
}

/// Pure-integer bit-exact IEEE-754 binary32 -> binary16 round-to-nearest-even (`0` `libm`, `0` FMA).
#[allow(dead_code)]
#[inline]
pub fn f32_to_f16_bits(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;

    if exp == 255 {
        if mant != 0 {
            let payload = ((mant >> 13) as u16).max(1);
            return sign | 0x7E00 | payload;
        }
        return sign | 0x7C00;
    }

    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7C00;
    }
    if unbiased >= -14 {
        let rem = mant & 0x1FFF;
        let mut m10 = mant >> 13;
        if rem > 0x1000 || (rem == 0x1000 && (m10 & 1) != 0) {
            m10 += 1;
        }
        let mut e16 = (unbiased + 15) as u32;
        if m10 >= 0x400 {
            m10 = 0;
            e16 += 1;
            if e16 >= 31 {
                return sign | 0x7C00;
            }
        }
        return sign | ((e16 << 10) as u16) | (m10 as u16);
    }
    if unbiased >= -25 {
        let full = mant | 0x0080_0000;
        let shift = (-14 - unbiased + 13) as u32;
        let half = 1u32 << (shift - 1);
        let mask = (1u32 << shift) - 1;
        let rem = full & mask;
        let mut m10 = full >> shift;
        if rem > half || (rem == half && (m10 & 1) != 0) {
            m10 += 1;
        }
        return sign | (m10 as u16);
    }
    sign
}

/// Pure-integer bit-exact IEEE-754 binary16 -> binary32 decode (`0` `libm`, `0` FMA).
#[allow(dead_code)]
#[inline]
pub fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let mant = (bits & 0x03FF) as u32;
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let mut m = mant;
        let mut e = 127u32 - 14;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03FF;
        return f32::from_bits(sign | (e << 23) | (m << 13));
    }
    if exp == 31 {
        if mant == 0 {
            return f32::from_bits(sign | 0x7F80_0000);
        }
        return f32::from_bits(sign | 0x7FC0_0000 | (mant << 13));
    }
    f32::from_bits(sign | ((exp + 112) << 23) | (mant << 13))
}

// ---------------------------------------------------------------------------
// Deterministic PRNG, Counter-Based Philox4x32-10, Hashing & Integer Math
// ---------------------------------------------------------------------------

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

/// Official Salmon et al. (SC'11) counter-based `Philox4x32-10` bijective PRNG.
/// Produces 4 independent `u32` lanes per invocation (`0` sequential state, `W=1..8` invariant).
#[allow(dead_code)]
#[inline]
pub fn philox4x32_10(mut ctr: [u32; 4], mut key: [u32; 2]) -> [u32; 4] {
    const M0: u32 = 0xD251_1F53;
    const M1: u32 = 0xCD9E_8D57;
    const W0: u32 = 0x9E37_79B9;
    const W1: u32 = 0xBB67_AE85;

    let mut round = 0u32;
    while round < 10 {
        let p0 = u64::from(M0).wrapping_mul(u64::from(ctr[0]));
        let p1 = u64::from(M1).wrapping_mul(u64::from(ctr[2]));
        let lo0 = p0 as u32;
        let hi0 = (p0 >> 32) as u32;
        let lo1 = p1 as u32;
        let hi1 = (p1 >> 32) as u32;
        ctr = [hi1 ^ ctr[1] ^ key[0], lo1, hi0 ^ ctr[3] ^ key[1], lo0];
        round += 1;
        if round < 10 {
            key[0] = key[0].wrapping_add(W0);
            key[1] = key[1].wrapping_add(W1);
        }
    }
    ctr
}

/// Streaming FNV-1a 64-bit hasher for deterministic state digests.
#[derive(Clone, Copy, Debug)]
pub struct Fnv1a64(pub u64);

#[allow(dead_code)]
impl Fnv1a64 {
    pub const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    pub const PRIME: u64 = 0x0000_0100_0000_01b3;

    #[inline]
    pub const fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    #[inline]
    pub fn write_u8(&mut self, b: u8) {
        self.0 ^= u64::from(b);
        self.0 = self.0.wrapping_mul(Self::PRIME);
    }

    #[inline]
    pub fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u8(b);
        }
    }

    #[inline]
    pub fn write_u16(&mut self, v: u16) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_i32(&mut self, v: i32) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_i64(&mut self, v: i64) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_u32_slice(&mut self, slice: &[u32]) {
        for &v in slice {
            self.write_u32(v);
        }
    }

    #[inline]
    pub fn write_u64_slice(&mut self, slice: &[u64]) {
        for &v in slice {
            self.write_u64(v);
        }
    }

    #[inline]
    pub const fn finish(self) -> u64 {
        self.0
    }
}

impl Default for Fnv1a64 {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_bytes(bytes);
    h.finish()
}

#[allow(dead_code)]
#[inline]
pub fn fnv1a64_bytes(bytes: &[u8]) -> u64 {
    fnv1a64(bytes)
}

#[allow(dead_code)]
#[inline]
pub fn fnv1a64_u32_slice(slice: &[u32]) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_u32_slice(slice);
    h.finish()
}

#[allow(dead_code)]
#[inline]
pub fn fnv1a64_u64_slice(slice: &[u64]) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_u64_slice(slice);
    h.finish()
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

/// Exact C2 quintic Hermite fade `t^3 * (t * (6t - 15) + 10)` in Q16.16 (`[0, 65536]`).
#[allow(dead_code)]
#[inline]
pub fn fade_q16(t: i32) -> i32 {
    let t = t.clamp(0, Q16_ONE) as i64;
    let t2 = (t * t) >> 16;
    let t3 = (t2 * t) >> 16;
    let poly = (((6 * t - 15 * 65_536) * t) >> 16) + 10 * 65_536;
    ((t3 * poly) >> 16) as i32
}

/// Exact derivative `30 * t^2 * (t - 1)^2` of quintic Hermite fade in Q16.16
/// (input `[0, 65536]`, output `[0, 122880]`, truncated).
#[allow(dead_code)]
#[inline]
pub fn fade_deriv_q16(t: i32) -> i32 {
    let t = t.clamp(0, Q16_ONE) as i64;
    let u = t - 65_536;
    let t2 = (t * t) >> 16;
    let u2 = (u * u) >> 16;
    ((30 * t2 * u2) >> 16) as i32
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

#[allow(dead_code)]
#[inline]
pub fn morton2_encode(x: u16, y: u16) -> u32 {
    part1by1(x) | (part1by1(y) << 1)
}

#[allow(dead_code)]
#[inline]
pub fn morton2_decode(m: u32) -> (u16, u16) {
    (compact1by1(m), compact1by1(m >> 1))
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
// Orchestration, Pass Criteria & Serialization
// ---------------------------------------------------------------------------

/// Owner target for the CPU, work and memory cuts. It sets the label and nothing else.
pub const SAVINGS_TARGET_PCT: f64 = 70.0;

/// What each kernel is compared with. "m6: <what>" is an M6 code path and "standard: <name>" is a fair
/// standard algorithm that bills the same things. "uncached" repeats work that an engine keeps, and
/// "synthetic" is any other comparison: the two arms do different work or count by different rules.
/// No saving against the last two may be published.
pub const BASELINES: [(&str, &str); 12] = [
    ("P1", "standard: full vertex refresh, bounds refit"),
    ("P2", "standard: full mip rebuild"),
    ("P3", "standard: one pass per field"),
    ("P4", "standard: each node once per texel"),
    ("P5", "standard: module cache keyed by source text"),
    ("P6", "standard: shader looked up by name per draw"),
    ("P7", "standard: dense double-buffered erosion"),
    ("P8", "standard: heap priority flood with a flat queue"),
    ("P9", "standard: grid dart throwing"),
    ("P10", "standard: AC-3 WFC on arrays with grid snapshots"),
    ("P11", "standard: full zone rebuild after each edit"),
    ("P12", "standard: shared-ring mesh, full precision"),
];

/// Expected digest of each kernel. Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every kernel.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("P1", 0xc09694702b51ade9),
    ("P2", 0x8a0126c7b70183cb),
    ("P3", 0x725ae31d827d7e70),
    ("P4", 0x903f1cdc500b91a9),
    ("P5", 0xb57ebdacaf922e17),
    ("P6", 0x78e27f72bcdc2680),
    ("P7", 0xe2ec53e9112fff46),
    ("P8", 0x9019a96b3646e081),
    ("P9", 0x61fbc8041c485344),
    ("P10", 0xe2b172b4ea9bc353),
    ("P11", 0xbee4b2ecb6df8dec),
    ("P12", 0x2699b9950a12d17e),
];
/// Expected `[baseline_work, v2_work, baseline_bytes, v2_bytes]` of each kernel.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("P1", [25553, 4668, 293664, 214240]),
    ("P2", [44357, 5073, 447860, 149108]),
    ("P3", [135168, 10496, 163840, 36864]),
    ("P4", [393216, 373248, 131552, 75408]),
    ("P5", [49386, 22810, 44752, 37584]),
    ("P6", [6632, 4256, 25856, 25600]),
    ("P7", [786432, 127584, 413696, 157824]),
    ("P8", [469772, 467496, 425984, 149780]),
    ("P9", [28555, 145350, 56320, 182440]),
    ("P10", [8979053, 738134, 225696, 22832]),
    ("P11", [609612, 18404, 22016, 20010]),
    ("P12", [203252, 81284, 661184, 299040]),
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

pub fn kernel_label(r: &KernelResult) -> &'static str {
    savings_label(baseline(r.id), &[r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct])
}

fn correct_against(r: &KernelResult, digests: &[(&str, u64)], counts: &[(&str, [u64; 4])]) -> bool {
    r.invariant_ok
        && pin_ok(digests, r.id, r.digest)
        && pin_ok(counts, r.id, [r.baseline_work, r.v2_work, r.baseline_bytes, r.v2_bytes])
}

/// Correctness only: the invariants hold and the digest and the counts equal their pins. The other
/// term, one digest in every timing round, is asserted by `same_round_digest` while the rounds run.
pub fn correct_ok(r: &KernelResult) -> bool {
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

pub fn compute_combined_digest(reports: &[KernelResult]) -> u64 {
    let mut acc: u64 = MASTER_SEED;
    for r in reports {
        acc = mix_u64(acc, fnv1a64(r.id.as_bytes()));
        acc = mix_u64(acc, fnv1a64(r.name.as_bytes()));
        acc = mix_u64(acc, r.digest);
        acc = mix_u64(acc, u64::from(r.invariant_ok));
    }
    acc
}

/// Runs the kernels whose id or name is `want`, or all 12.
pub fn run_kernels(want: Option<&str>) -> (Vec<KernelResult>, u64) {
    let reports: Vec<KernelResult> = proc_gfx::KERNELS
        .iter()
        .chain(&proc_pcg::KERNELS)
        .filter(|(id, name, _)| want.is_none_or(|w| id.eq_ignore_ascii_case(w) || name.eq_ignore_ascii_case(w)))
        .map(|(_, _, run)| run())
        .collect();
    let digest = compute_combined_digest(&reports);
    (reports, digest)
}

pub fn check_root_abi() {
    assert_eq!(size_of::<SplitMix64>(), 8);
    assert_eq!(size_of::<Fnv1a64>(), 8);
    assert_eq!(size_of::<CoreVertexMl16>(), 16);
    assert_eq!(align_of::<CoreVertexMl16>(), 4);
    assert_eq!(offset_of!(CoreVertexMl16, pos_u16), 0);
    assert_eq!(offset_of!(CoreVertexMl16, oct_nrm), 6);
    assert_eq!(offset_of!(CoreVertexMl16, uv_u16), 8);
    assert_eq!(offset_of!(CoreVertexMl16, rgba8), 12);
    assert!(size_of::<KernelResult>() >= 96);
    proc_gfx::check_abi_layouts();
    proc_pcg::check_abi_layouts();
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

fn print_json(reports: &[KernelResult], combined_digest: u64, all_passed: bool) {
    println!("{{");
    println!("  \"suite\": \"procgen_core_v2\",");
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

fn print_table(reports: &[KernelResult], combined_digest: u64, all_passed: bool) {
    println!("Sapphire M7 ProcGenCore v2 — 12-Kernel Safe-Rust Benchmark & Determinism Suite");
    println!(
        "{:<4} {:<36} {:<16} {:>9} {:>9} {:>7} {:>7} {:>7} {:>4} {:>18}  {}",
        "ID", "Kernel", "Subsys", "Base us", "v2 us", "CPU%", "Work%", "Mem%", "Inv", "Digest", "Savings (baseline)"
    );
    println!("{}", "-".repeat(128));
    let mut pass_cnt = 0usize;
    for r in reports {
        let ok = correct_ok(r);
        if ok {
            pass_cnt += 1;
        }
        println!(
            "{:<4} {:<36} {:<16} {:>9.2} {:>9.2} {:>6.2}% {:>6.2}% {:>6.2}% {:>4} 0x{:016x}  {} ({})",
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
    println!("{}", "-".repeat(128));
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
    if args == ["--ford-history"] {
        proc_pcg::hydrology::ford_history();
        return;
    }
    if args == ["--hydrology-edits"] {
        proc_pcg::hydrology::benchmark();
        return;
    }
    if args == ["--scatter-cold"] {
        proc_pcg::scatter_cold::benchmark();
        return;
    }
    if args == ["--scatter-closure"] {
        proc_pcg::scatter::benchmark();
        return;
    }
    if args == ["--wfc-supports"] {
        proc_pcg::wfc::benchmark();
        return;
    }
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
                    eprintln!("error: {} requires a kernel ID (e.g. P1..P12)", args[i]);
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
        println!("ProcGenCore v2 ABI layout check: OK");
        return;
    }

    let (reports, combined_digest) = run_kernels(filter_kernel.as_deref());
    if let (Some(want), true) = (&filter_kernel, reports.is_empty()) {
        eprintln!("error: unknown kernel '{want}'");
        process::exit(2);
    }

    let expected_count_ok = filter_kernel.is_some() || reports.len() == 12;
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
    fn root_philox4x32_10_official_sc11_kat_vectors() {
        // Salmon et al. (SC'11) / Random123 canonical Philox4x32-10 Known-Answer Tests.
        assert_eq!(
            philox4x32_10([0, 0, 0, 0], [0, 0]),
            [0x6627_e8d5, 0xe169_c58d, 0xbc57_ac4c, 0x9b00_dbd8]
        );
        assert_eq!(
            philox4x32_10([0xFFFF_FFFF; 4], [0xFFFF_FFFF; 2]),
            [0x408f_276d, 0x41c8_3b0e, 0xa20b_c7c6, 0x6d54_51fd]
        );
        assert_eq!(
            philox4x32_10(
                [0x243f_6a88, 0x85a3_08d3, 0x1319_8a2e, 0x0370_7344],
                [0xa409_3822, 0x299f_31d0]
            ),
            [0xd16c_fe09, 0x94fd_cceb, 0x5001_e420, 0x2412_6ea1]
        );
    }

    #[test]
    fn root_splitmix64_fnv1a64_and_mix_u64_vectors() {
        let mut a = SplitMix64::new(MASTER_SEED);
        let mut b = SplitMix64::new(MASTER_SEED);
        for _ in 0..16 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64_bytes(b"foobar"), 0x8594_4171_f739_67e8);
        let u32_data = [0x1122_3344u32, 0x5566_7788u32];
        let mut h = Fnv1a64::new();
        h.write_u32(u32_data[0]);
        h.write_u32(u32_data[1]);
        assert_eq!(fnv1a64_u32_slice(&u32_data), h.finish());
        let u64_data = [0x0123_4567_89ab_cdefu64, 0xfedc_ba98_7654_3210u64];
        let mut h2 = Fnv1a64::new();
        h2.write_u64_slice(&u64_data);
        assert_eq!(fnv1a64_u64_slice(&u64_data), h2.finish());
        assert_ne!(mix_u64(0x1234_5678, 1), mix_u64(0x1234_5678, 2));
    }

    #[test]
    fn root_blake3_256_official_kat_and_domain_separation() {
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
    fn root_det_isqrt_fade_and_morton_invariants() {
        for &(x, want) in &[
            (0u64, 0u64),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 2),
            (15, 3),
            (16, 4),
            (1_000_000, 1_000),
            (u64::MAX, 4_294_967_295),
        ] {
            assert_eq!(det_isqrt_u64(x), want);
        }
        assert_eq!(fade_q16(0), 0);
        assert_eq!(fade_q16(32_768), 32_768);
        assert_eq!(fade_q16(65_536), 65_536);
        assert_eq!(fade_deriv_q16(0), 0);
        assert_eq!(fade_deriv_q16(32_768), 122_880);
        assert_eq!(fade_deriv_q16(65_536), 0);
        let mut prev = -1;
        for step in 0..=64 {
            let f = fade_q16(step * 1024);
            assert!(f >= prev, "fade_q16 non-monotonic at step {step}");
            prev = f;
        }
        for &(x, y) in &[(0u16, 0u16), (1, 0), (0, 1), (37, 91), (65_535, 65_535)] {
            assert_eq!(morton2_decode(morton2_encode(x, y)), (x, y));
        }
    }

    #[test]
    fn root_core_vertex_ml16_oct16_and_f16_exactness() {
        // CoreVertexMl16 word-pull roundtrip.
        let v = CoreVertexMl16::pack([1234, 5678, 9012], 0x7F81, [32768, 65535], 0xDEAD_BEEF);
        let w = v.to_words_u32();
        assert_eq!(CoreVertexMl16::from_words_u32(w), v);
        assert_eq!(v.to_le_bytes().len(), 16);

        // Degenerate zero normal -> deterministic +Z (0, 0).
        assert_eq!(oct16_encode_q16(0, 0, 0), 0);
        assert_eq!(oct16_decode_q16(0), [0, 0, 65_536]);

        // Octahedral encode/decode accuracy across all 8 octants (dot >= 0.998).
        let dirs: &[[i32; 3]] = &[
            [65_536, 0, 0],
            [-65_536, 0, 0],
            [0, 65_536, 0],
            [0, -65_536, 0],
            [0, 0, 65_536],
            [0, 0, -65_536],
            [37_837, 37_837, 37_837],
            [-37_837, 37_837, -37_837],
            [26_214, -52_428, -28_000],
        ];
        for &d in dirs {
            let len = det_isqrt_u64(
                (d[0] as i64 * d[0] as i64
                    + d[1] as i64 * d[1] as i64
                    + d[2] as i64 * d[2] as i64) as u64,
            ) as i64;
            let ux = ((d[0] as i64) << 16) / len;
            let uy = ((d[1] as i64) << 16) / len;
            let uz = ((d[2] as i64) << 16) / len;
            let enc = oct16_encode_q16(d[0], d[1], d[2]);
            let dec = oct16_decode_q16(enc);
            let dot = (ux * dec[0] as i64 + uy * dec[1] as i64 + uz * dec[2] as i64) >> 16;
            assert!(dot >= 65_200, "oct16 dot {dot} < 65200 for {d:?} -> {dec:?}");
        }

        // IEEE-754 binary16 known bit patterns & roundtrips.
        assert_eq!(f32_to_f16_bits(0.0), 0x0000);
        assert_eq!(f32_to_f16_bits(-0.0), 0x8000);
        assert_eq!(f32_to_f16_bits(1.0), 0x3C00);
        assert_eq!(f32_to_f16_bits(-2.0), 0xC000);
        assert_eq!(f32_to_f16_bits(65_504.0), 0x7BFF);
        assert_eq!(f32_to_f16_bits(100_000.0), 0x7C00);
        assert_eq!(f32_to_f16_bits(f32::INFINITY), 0x7C00);
        assert_eq!(f32_to_f16_bits(f32::NEG_INFINITY), 0xFC00);
        assert_ne!(f32_to_f16_bits(f32::NAN) & 0x03FF, 0);
        assert_eq!(f16_bits_to_f32(0x3C00), 1.0);
        assert_eq!(f16_bits_to_f32(0xC000), -2.0);
        assert_eq!(f16_bits_to_f32(0x0001), 5.960_464_5e-8);
        assert_eq!(f32_to_f16_bits(f16_bits_to_f32(0x0001)), 0x0001);
        assert_eq!(f32_to_f16_bits(f16_bits_to_f32(0x03FF)), 0x03FF);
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
        let mut r = KernelResult {
            id: "P1",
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
        let (digests, counts) = ([("P1", 0xD1)], [("P1", [10, 9, 8, 7])]);
        assert!(correct_against(&r, &[], &[]) && correct_against(&r, &digests, &counts));
        (r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct) = (99.0, 99.0, 99.0);
        assert!(correct_against(&r, &digests, &counts));
        assert!(!correct_against(&r, &[("P1", 0xD2)], &counts), "wrong digest");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&r, &digests, &wrong), "wrong count {i}");
        }
        assert!(!correct_against(&r, &[("P2", 0xD1)], &counts), "kernel without a pin");
        r.invariant_ok = false;
        assert!(!correct_against(&r, &digests, &counts));
    }

    #[test]
    fn root_every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("P{}", i + 1));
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
    fn root_the_kernel_filter_runs_one_kernel() {
        let table = proc_gfx::KERNELS.iter().chain(&proc_pcg::KERNELS);
        for (i, (id, name, _)) in table.enumerate() {
            assert_eq!(*id, format!("P{}", i + 1));
            // P2 and P4 stand for all: the entry point must be the one that the table names.
            if [2, 4].contains(&(i + 1)) {
                for want in [id.to_lowercase(), name.to_uppercase()] {
                    let (reports, _) = run_kernels(Some(&want));
                    assert_eq!(reports.len(), 1);
                    assert_eq!((reports[0].id, reports[0].name), (*id, *name));
                }
            }
        }
        assert!(run_kernels(Some("P99")).0.is_empty());
    }

    #[test]
    fn root_all_12_kernels_correct_and_bit_deterministic() {
        let (r1, dig1) = run_kernels(None);
        let (r2, dig2) = run_kernels(None);
        assert_eq!(r1.len(), 12, "expected 12 kernels P1..P12, got {}", r1.len());
        assert_eq!(r2.len(), 12);
        assert_eq!(dig1, dig2, "combined digest mismatch across repeated runs");

        for (idx, (a, b)) in r1.iter().zip(r2.iter()).enumerate() {
            let expected_id = format!("P{}", idx + 1);
            assert_eq!(a.id, expected_id, "kernel order mismatch at index {idx}");
            let table = if idx < 6 { &proc_gfx::KERNELS } else { &proc_pcg::KERNELS };
            assert_eq!((a.id, a.name), (table[idx % 6].0, table[idx % 6].1));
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
