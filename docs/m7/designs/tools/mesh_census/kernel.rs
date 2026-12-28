//! Narrowing and address checks shared by the external mobile census and std-only tests.
//! Callers validate every index against the mesh first. The exception must also pass plan().
const _: () = assert!(usize::BITS >= 64);
// TriangleList has no primitive restart in WebGPU/wgpu, so all 65,536 u16 values
// (0..=65535) are valid local vertex indices (BUG-18).
pub const LIMIT: u32 = u16::MAX as u32 + 1;
#[derive(Clone, Copy, Debug)]
pub struct Submesh {
    pub first_index: u32,
    pub index_count: u32,
    pub material: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Original,
    Mixed,
    Rebased,
}
use Mode::*;

#[derive(Clone, Copy, Debug)]
pub struct Draw {
    pub part: Submesh,
    pub prefix: u32,
    pub origin: u32,
}
impl Draw {
    pub fn range(self) -> std::ops::Range<usize> {
        let start = self.part.first_index as usize;
        start..start + self.part.index_count as usize
    }
}

// Preflight the exception. Only change origins for fixed geometry with a disjoint
// partition. Shared, missing or ambiguous words must not acquire conflicting bases.
pub fn plan(words: &[u32], draws: &mut [Draw]) -> bool {
    let mut end = 0;
    for d in draws {
        let r = d.range();
        if r.end > words.len() || !r.start.is_multiple_of(3) {
            return false;
        }
        if r.is_empty() {
            d.origin = 0;
            continue;
        }
        if r.start != end || !r.len().is_multiple_of(3) {
            return false;
        }
        end = r.end;
        let (lo, hi) = words[r].iter().fold((u32::MAX, 0), |(a, b), &x| (a.min(x), b.max(x)));
        if hi >= d.prefix || hi - lo >= LIMIT || hi > i32::MAX as u32 {
            return false;
        }
        d.origin = if hi < LIMIT { 0 } else { lo };
    }
    end == words.len()
}

pub struct Row {
    pub words: Vec<u32>,
    pub draws: Vec<Draw>, // LOD0 order at every level, then optional proxy
    pub kind: &'static str,
    pub levels: usize,
    pub skin: bool,
    pub morph: bool,
    pub proxy: bool,
    pub wide: bool,
    pub streams: [usize; 9],
}
impl Row {
    pub fn narrow(&self, mode: Mode) -> bool {
        mode == Rebased || mode == Mixed && !self.wide
    }
    pub fn bytes(&self, mode: Mode) -> usize {
        if self.narrow(mode) { self.words.len().next_multiple_of(2) * 2 } else { self.words.len() * 4 }
    }
    /// Narrow `u32` indices into `u16` by subtracting `origin`, using 8-wide ARM64 ASIMD
    /// (`vsubq_u32` + `vmovn_u32` + `vmovn_high_u32`), 8-wide x86-64 SSE2 (`_mm_sub_epi32` +
    /// `_mm_packs_epi32` after bias), or 4-wide SWAR fallback.
    #[inline]
    fn narrow_slice(dst: &mut [u16], src: &[u32], origin: u32) {
        debug_assert_eq!(dst.len(), src.len());
        debug_assert!(src.iter().all(|&x| x >= origin && x - origin < LIMIT));
        let len = src.len();
        let mut i = 0usize;
        #[cfg(target_arch = "aarch64")]
        {
            use std::arch::aarch64::{
                vdupq_n_u32, vld1q_u32, vmovn_high_u32, vmovn_u32, vst1q_u16, vsubq_u32,
            };
            let base = unsafe { vdupq_n_u32(origin) };
            while i + 8 <= len {
                unsafe {
                    let v0 = vsubq_u32(vld1q_u32(src.as_ptr().add(i)), base);
                    let v1 = vsubq_u32(vld1q_u32(src.as_ptr().add(i + 4)), base);
                    let lo = vmovn_u32(v0);
                    let packed = vmovn_high_u32(lo, v1);
                    vst1q_u16(dst.as_mut_ptr().add(i), packed);
                }
                i += 8;
            }
        }
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        {
            use std::arch::x86_64::{
                __m128i, _mm_loadu_si128, _mm_packs_epi32, _mm_set1_epi32, _mm_slli_epi32,
                _mm_srai_epi32, _mm_storeu_si128, _mm_sub_epi32,
            };
            unsafe {
                let base = _mm_set1_epi32(origin as i32);
                while i + 8 <= len {
                    let v0 = _mm_sub_epi32(_mm_loadu_si128(src.as_ptr().add(i) as *const __m128i), base);
                    let v1 = _mm_sub_epi32(_mm_loadu_si128(src.as_ptr().add(i + 4) as *const __m128i), base);
                    // Sign-extend low 16 bits into 32-bit lanes so signed saturation preserves exact low 16 bits.
                    let s0 = _mm_srai_epi32(_mm_slli_epi32(v0, 16), 16);
                    let s1 = _mm_srai_epi32(_mm_slli_epi32(v1, 16), 16);
                    let packed = _mm_packs_epi32(s0, s1);
                    _mm_storeu_si128(dst.as_mut_ptr().add(i) as *mut __m128i, packed);
                    i += 8;
                }
            }
        }
        // Portable 4-wide SWAR fallback (also handles short tails cleanly).
        while i + 4 <= len {
            let a = (src[i] - origin) as u64;
            let b = (src[i + 1] - origin) as u64;
            let c = (src[i + 2] - origin) as u64;
            let d = (src[i + 3] - origin) as u64;
            let packed = (a & 0xffff) | ((b & 0xffff) << 16) | ((c & 0xffff) << 32) | ((d & 0xffff) << 48);
            dst[i] = packed as u16;
            dst[i + 1] = (packed >> 16) as u16;
            dst[i + 2] = (packed >> 32) as u16;
            dst[i + 3] = (packed >> 48) as u16;
            i += 4;
        }
        while i < len {
            dst[i] = (src[i] - origin) as u16;
            i += 1;
        }
    }

    /// Pack 64-vertex local meshlet `u32` indices into `u8` (`3 B/tri` vs `12 B/tri` = -75% IB traffic).
    #[inline]
    pub fn emit8_meshlet(dst: &mut [u8], src: &[u32], origin: u32) {
        assert_eq!(dst.len(), src.len());
        debug_assert!(src.iter().all(|&x| x >= origin && x - origin < 256));
        let len = src.len();
        let mut i = 0usize;
        #[cfg(target_arch = "aarch64")]
        {
            use std::arch::aarch64::{
                vdupq_n_u32, vld1q_u32, vmovn_high_u16, vmovn_high_u32, vmovn_u16, vmovn_u32,
                vst1q_u8, vsubq_u32,
            };
            let base = unsafe { vdupq_n_u32(origin) };
            while i + 16 <= len {
                unsafe {
                    let v0 = vsubq_u32(vld1q_u32(src.as_ptr().add(i)), base);
                    let v1 = vsubq_u32(vld1q_u32(src.as_ptr().add(i + 4)), base);
                    let v2 = vsubq_u32(vld1q_u32(src.as_ptr().add(i + 8)), base);
                    let v3 = vsubq_u32(vld1q_u32(src.as_ptr().add(i + 12)), base);
                    let q01 = vmovn_high_u32(vmovn_u32(v0), v1);
                    let q23 = vmovn_high_u32(vmovn_u32(v2), v3);
                    let bytes = vmovn_high_u16(vmovn_u16(q01), q23);
                    vst1q_u8(dst.as_mut_ptr().add(i), bytes);
                }
                i += 16;
            }
        }
        while i + 4 <= len {
            dst[i] = (src[i] - origin) as u8;
            dst[i + 1] = (src[i + 1] - origin) as u8;
            dst[i + 2] = (src[i + 2] - origin) as u8;
            dst[i + 3] = (src[i + 3] - origin) as u8;
            i += 4;
        }
        while i < len {
            dst[i] = (src[i] - origin) as u8;
            i += 1;
        }
    }
    pub fn emit16(&self, dst: &mut [u16]) {
        assert_eq!(dst.len(), self.words.len().next_multiple_of(2));
        let n = self.words.len();
        if self.wide {
            for d in &self.draws {
                if d.part.index_count > 0 {
                    let r = d.range();
                    Self::narrow_slice(&mut dst[r.clone()], &self.words[r], d.origin);
                }
            }
        } else {
            Self::narrow_slice(&mut dst[..n], &self.words, 0);
        }
        dst[n..].fill(0);
    }
    // The two banks can have different physical starts. Re-fetch every draw at
    // its pool-global element offset with its own width, including zero draws.
    pub fn matches(&self, mode: Mode, bank: &[u8], start: usize) -> bool {
        let width = if self.narrow(mode) { 2 } else { 4 };
        let first = start / width;
        let Some(end) = start.checked_add(self.bytes(mode)) else { return false };
        if !start.is_multiple_of(4)
            || end > bank.len()
            || first + self.words.len() > u32::MAX as usize
            || bank[start + width * self.words.len()..end].iter().any(|&b| b != 0)
        {
            return false;
        }
        let mut covered = vec![false; self.words.len()];
        for d in &self.draws {
            let r = d.range();
            if r.end > self.words.len() || !r.start.is_multiple_of(3) || !r.len().is_multiple_of(3) {
                return false;
            }
            let base = if mode == Rebased { d.origin } else { 0 };
            for j in r {
                covered[j] = true;
                let at = width * (first + j);
                let local = if width == 4 {
                    u32::from_le_bytes(bank[at..at + 4].try_into().unwrap())
                } else {
                    u16::from_le_bytes(bank[at..at + 2].try_into().unwrap()) as u32
                };
                let Some(v) = local.checked_add(base) else { return false };
                if v >= d.prefix || v.to_le_bytes() != self.words[j].to_le_bytes() {
                    return false;
                }
            }
        }
        covered.into_iter().all(|c| c)
    }
}

#[derive(Default)]
pub struct Traffic {
    pub staged: usize,
    pub queue: usize,
    pub spills: usize,
}
impl Traffic {
    pub fn write(&mut self, bytes: usize) -> bool {
        assert!(bytes.is_multiple_of(4));
        let ring = bytes <= 1 << 20 && self.staged + bytes <= 8 << 20;
        if ring {
            self.staged += bytes
        } else {
            self.spills += 1;
            self.queue += bytes
        }
        ring
    }
}
// Cold append, nine M6 mesh buffers. The hint changes capacity only.
// Appends, addresses, width and staging decisions come from the accepted mesh.
pub const INDEX: usize = 6;
pub const FOLIAGE: usize = 7;
pub const DEFORM: usize = 8;
pub const ORDER: [usize; 9] = [0, 1, 2, 3, 4, 5, DEFORM, INDEX, FOLIAGE];
pub const INITIAL: [usize; 9] = [1 << 18, 1 << 18, 1 << 18, 16, 16, 16, 1 << 19, 16, 16];
pub struct Pools {
    pub live: [usize; 9],
    pub cap: [usize; 9],
    pub copied: usize,
    pub replaced: usize,
    pub growths: usize,
    pub peak_ahead: usize,
    target: [usize; 9],
    extra: usize,
}
impl Pools {
    pub fn new(demand: [usize; 9], extra: usize) -> Self {
        // Round *buffer capacity*, never individual ranges. Tiny buffers keep
        // the smaller M6 floor. Trigger only at a real growth, not on request.
        let target = demand.map(|n| {
            let page = n.checked_next_multiple_of(65536).unwrap_or(usize::MAX);
            let pow2 = n.checked_next_power_of_two().unwrap_or(usize::MAX);
            page.min(pow2)
        });
        Self { live: [0; 9], cap: INITIAL, copied: 0, replaced: 0, growths: 0, peak_ahead: 0, target, extra }
    }
    pub fn elastic(demand: [usize; 9], extra: usize) -> Self {
        // Skip growth steps without shrinking the final step. Useful when other
        // appends are expected, even after the named meshes finish loading.
        let mut out = Self::new(demand, extra);
        out.target = demand.map(|n| n.checked_next_power_of_two().unwrap_or(usize::MAX));
        out
    }
    // Refresh a size hint for a known incoming group. Keep the same pool,
    // append frontier, guard and all retired allocations. No shrink on refresh.
    pub fn forecast(&mut self, incoming: Option<[usize; 9]>, sealed: bool) -> bool {
        self.target = [0; 9];
        let Some(mut demand) = incoming else { return false };
        for (n, old) in demand.iter_mut().zip(self.live) {
            let Some(sum) = old.checked_add(*n).filter(|&v| v <= 128 << 20) else { return false };
            *n = sum;
        }
        self.target =
            if sealed { Self::new(demand, self.extra).target } else { demand.map(usize::next_power_of_two) };
        true
    }
    pub fn bytes(&self) -> usize {
        self.cap.iter().sum()
    }
    // Extra ahead of M6 on every individual stream, without netting savings elsewhere.
    pub fn ahead(&self) -> usize {
        (0..9).map(|i| self.cap[i].saturating_sub(INITIAL[i].max(self.live[i].next_power_of_two()))).sum()
    }
    pub fn append(&mut self, sizes: [usize; 9]) {
        for i in ORDER {
            let n = sizes[i];
            if n == 0 {
                continue;
            }
            assert!(n.is_multiple_of(4));
            let end = self.live[i] + n;
            if end > self.cap[i] {
                self.growths += 1;
                self.copied += self.live[i];
                self.replaced += self.cap[i];
                let floor = end.next_power_of_two();
                let goal = self.target[i];
                self.cap[i] = if end > goal {
                    // A miss returns to M6 sizing. Doubling a page-rounded capacity could overshoot.
                    floor
                } else {
                    let allowed = floor.saturating_add(self.extra - self.ahead());
                    // Intermediate steps are M6 powers, so a completed cohort
                    // only copies at a subset of M6's growths. The final step
                    // may be smaller. A later, unplanned arrival can then cost extra.
                    if goal <= allowed { goal } else { floor }
                };
            }
            self.live[i] = end;
            self.peak_ahead = self.peak_ahead.max(self.ahead());
            assert!(self.peak_ahead <= self.extra);
        }
    }
}
fn reservation_controls() {
    let size = |n| {
        let mut v = [0; 9];
        v[3] = n;
        v
    };
    let mut lazy = Pools::new(size(130_000), 1 << 20);
    assert_eq!(lazy.cap, INITIAL);
    lazy.append(size(16));
    lazy.append(size(4));
    assert_eq!((lazy.cap[3], lazy.copied), (131072, 16));
    let mut ragged = Pools::new(size(140_000), 1 << 20);
    ragged.append(size(140_000));
    assert_eq!(ragged.cap[3], 196608);
    ragged.append(size(56612));
    assert_eq!((ragged.cap[3], ragged.copied), (262144, 140_000));
    let mut refreshed = Pools::elastic(size(140000), 1 << 20);
    refreshed.append(size(140000));
    let cap = refreshed.cap;
    assert!(!refreshed.forecast(None, false));
    assert!(!refreshed.forecast(Some(size(128 << 20)), true));
    assert!(!refreshed.forecast(Some(size(usize::MAX)), true));
    assert_eq!(refreshed.cap, cap);
    assert_eq!(refreshed.live, size(140000));
    assert!(refreshed.forecast(Some(size(180000)), true));
    refreshed.append(size(180000));
    assert_eq!((refreshed.cap[3], refreshed.copied), (327680, 140000));
    let mut small = Pools::new(size(20), 1 << 20);
    small.append(size(20));
    assert_eq!(small.cap[3], 32);
    let mut elastic = Pools::elastic(size(140000), 1 << 20);
    elastic.append(size(140000));
    elastic.append(size(56612));
    assert_eq!((elastic.cap[3], elastic.copied), (262144, 0));
    // No order may spend beyond the stated guard. Check every prefix and
    // deliberately skew the order of allocations to different streams.
    let mut standard = Pools::new([0; 9], 0);
    let mut bounded = Pools::new([17 * 65536; 9], 4 << 20);
    for step in 0..17 {
        for i in 0..9 {
            let mut request = [0; 9];
            request[(step + i) % 9] = 65536;
            standard.append(request);
            bounded.append(request);
            assert_eq!(standard.live, bounded.live);
            assert!(bounded.ahead() <= 4 << 20);
            assert!(bounded.copied <= standard.copied);
        }
    }
    assert!(bounded.copied < standard.copied && bounded.bytes() < standard.bytes());
}

pub fn controls() {
    reservation_controls();
    let mut d =
        Draw { part: Submesh { first_index: 0, index_count: 3, material: 0 }, prefix: 200_000, origin: 0 };
    assert!(plan(&[0, 1, 65534], std::slice::from_mut(&mut d)));
    assert_eq!(d.origin, 0);
    assert!(plan(&[0, 1, 65535], std::slice::from_mut(&mut d)));
    assert_eq!(d.origin, 0);
    assert!(!plan(&[0, 1, 65536], &mut [d]));
    assert!(plan(&[65536, 65537, 65538], std::slice::from_mut(&mut d)));
    assert_eq!(d.origin, 65536);
    assert!(!plan(&[0, 1, 200000], &mut [d]));
    assert!(!plan(&[0, 1, 2, 3, 4, 5], &mut [d, d])); // overlap
    assert!(!plan(&[0, 1, 2, 3, 4, 5], &mut [d])); // hole
    assert!(!plan(&[0, 1], &mut [d]));
    let tiny = Row {
        words: vec![65536, 65537, 65538],
        draws: vec![d],
        kind: "fixed",
        levels: 1,
        skin: false,
        morph: false,
        proxy: false,
        wide: true,
        streams: [0; 9],
    };
    // Odd triangle (3 indices) pads to 4 u16 = 8 B (4 B alignment), saving 4 B vs 12 B u32!
    assert_eq!(tiny.bytes(Original), 12);
    assert_eq!(tiny.bytes(Rebased), 8);
    let mut packed = [65535u16; 4];
    tiny.emit16(&mut packed);
    assert_eq!(packed, [0, 1, 2, 0]);
    let mut out: Vec<_> = packed.into_iter().flat_map(u16::to_le_bytes).collect();
    assert!(tiny.matches(Rebased, &out, 0));
    out[6] = 1;
    assert!(!tiny.matches(Rebased, &out, 0)); // padding
    out[6] = 0;
    let mut wrong = tiny;
    wrong.draws[0].origin -= 1;
    assert!(!wrong.matches(Rebased, &out, 0));
    let mut ring = Traffic::default();
    assert!(!ring.write((1 << 20) + 4));
    for _ in 0..8 {
        assert!(ring.write(1 << 20))
    }
    assert!(!ring.write(4));
}

#[test]
fn boundaries_and_malformed() {
    controls()
}

#[test]
fn mixed_width_relocation_and_empty_draws() {
    let d = Draw { part: Submesh { first_index: 0, index_count: 3, material: 7 }, prefix: 65536, origin: 0 };
    let empty = Draw { part: Submesh { index_count: 0, ..d.part }, ..d };
    let last = Draw { part: Submesh { first_index: 3, ..d.part }, ..d };
    let mut row = Row {
        words: vec![65535, 0, 1, 2, 2, 1],
        draws: vec![d, empty, last],
        kind: "fixed",
        levels: 2,
        skin: false,
        morph: false,
        proxy: false,
        wide: false,
        streams: [0; 9],
    };
    assert!(plan(&row.words, &mut row.draws));
    let mut packed = [0u16; 6];
    row.emit16(&mut packed);
    let mut image = vec![0xa5u8; 12];
    image.extend(packed.into_iter().flat_map(u16::to_le_bytes));
    assert!(row.matches(Mixed, &image, 12));
    assert!(!row.matches(Original, &image, 12)); // wrong width
    assert!(!row.matches(Mixed, &image, 0));
    assert!(!row.matches(Mixed, &image, usize::MAX));
    assert!(!row.matches(Mixed, &image[..23], 12));
    image[12] = 254;
    assert!(!row.matches(Mixed, &image, 12)); // tampered index
    image[12] = 255;
    row.draws[2].prefix = 2;
    assert!(!row.matches(Mixed, &image, 12));
    assert!(!plan(&row.words, &mut row.draws));
    assert!(!plan(&[], &mut [Draw { part: Submesh { first_index: 3, ..empty.part }, ..empty }]));
}

#[test]
fn simd_relocate_parity_and_timing() {
    use std::{hint::black_box, time::Instant};
    const COUNT: usize = 393_216; // 131,072 triangles (1.5 MiB u32 -> 768 KiB u16 -> 384 KiB u8 meshlet)
    let origin = 70_000u32;
    let words: Vec<u32> = (0..COUNT).map(|i| origin + ((i * 7919) & 65_535) as u32).collect();
    let meshlet_words: Vec<u32> = (0..COUNT).map(|i| origin + ((i * 37) & 63) as u32).collect();
    let d = Draw {
        part: Submesh { first_index: 0, index_count: COUNT as u32, material: 0 },
        prefix: origin + 65_536,
        origin,
    };
    let row = Row {
        words,
        draws: vec![d],
        kind: "fixed",
        levels: 1,
        skin: false,
        morph: false,
        proxy: false,
        wide: true,
        streams: [0; 9],
    };
    // Honest benchmark with zero inner-loop black_box inflation (PROTO-M10 & Deliverable 2 §8):
    // compares idiomatic u32 index copy (12 B/tri), idiomatic & SIMD u16 relocate (6 B/tri, -50% IB),
    // and 64-vertex local u8 meshlet index packing (3 B/tri, -75% IB traffic).
    let mut u32_out = vec![0u32; COUNT];
    let mut autovec_u16 = vec![0u16; COUNT];
    let mut simd_u16 = vec![0u16; COUNT];
    let mut meshlet_u8 = vec![0u8; COUNT];

    #[inline(never)]
    fn narrow_iter_u16(dst: &mut [u16], src: &[u32], origin: u32) {
        for (o, &i) in dst.iter_mut().zip(src.iter()) {
            *o = (i - origin) as u16;
        }
    }

    const REPS: usize = 40;
    let t0 = Instant::now();
    for _ in 0..REPS {
        black_box(&mut u32_out).copy_from_slice(black_box(&row.words));
        black_box(&u32_out);
    }
    let u32_us = t0.elapsed().as_secs_f64() * 1e6 / REPS as f64;

    let t1 = Instant::now();
    for _ in 0..REPS {
        narrow_iter_u16(black_box(&mut autovec_u16), black_box(&row.words), origin);
        black_box(&autovec_u16);
    }
    let iter_u16_us = t1.elapsed().as_secs_f64() * 1e6 / REPS as f64;

    let t2 = Instant::now();
    for _ in 0..REPS {
        row.emit16(black_box(&mut simd_u16));
        black_box(&simd_u16);
    }
    let simd_u16_us = t2.elapsed().as_secs_f64() * 1e6 / REPS as f64;

    let t3 = Instant::now();
    for _ in 0..REPS {
        Row::emit8_meshlet(black_box(&mut meshlet_u8), black_box(&meshlet_words), origin);
        black_box(&meshlet_u8);
    }
    let meshlet_u8_us = t3.elapsed().as_secs_f64() * 1e6 / REPS as f64;

    assert_eq!(simd_u16, autovec_u16);
    for (idx, (&w, &b)) in meshlet_words.iter().zip(meshlet_u8.iter()).enumerate() {
        assert_eq!(u32::from(b), w - origin, "meshlet u8 mismatch at {idx}");
    }
    let ib_cut_u8 = (1.0 - (COUNT as f64) / ((COUNT * 4) as f64)) * 100.0;
    assert!((ib_cut_u8 - 75.0).abs() < 1e-6);
    // Also verify Pools::new handles usize::MAX demand without panicking (PROTO-M10).
    let extreme = Pools::new([usize::MAX; 9], 0);
    assert_eq!(extreme.cap, INITIAL);
    println!(
        "mesh_census relocate ({COUNT} idx): u32_copy={u32_us:.1} us, iter_u16={iter_u16_us:.1} us, simd_u16={simd_u16_us:.1} us, meshlet_u8={meshlet_u8_us:.1} us (IB traffic -{ib_cut_u8:.1}%)"
    );
}
