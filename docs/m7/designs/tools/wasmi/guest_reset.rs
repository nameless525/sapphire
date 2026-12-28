#![deny(unsafe_code)] // only the allocation counter in src/meter.rs may use it
//! Fixed import-free Wasmi fixtures, no external modules. Build with verify.py --guest-reset.
//! Compare complete 64-call traces plus a retirement drain. No time claim for registration.
//! guest_state.rs checks in Wasmi that a reset guest equals a fresh one (verify.py --guest-state).
//! Also supports standalone pure-std unit testing and benchmarking via:
//!   rustc --edition=2021 -O --test --cfg standalone_reset_test designs/tools/wasmi/guest_reset.rs
#![cfg_attr(standalone_reset_test, allow(dead_code))]

#[cfg(not(standalone_reset_test))]
#[allow(unsafe_code)]
#[path = "src/meter.rs"]
mod meter;

#[cfg(not(standalone_reset_test))]
mod guest_state;

#[cfg(not(standalone_reset_test))]
use std::{hint::black_box, time::Instant};
#[cfg(not(standalone_reset_test))]
use wasmi::{CompilationMode, Config, Engine, Linker, Memory, Module, Store, TrapCode, TypedFunc};

// Canonical 1,152 B WorldHostAbi window (`0x1000..0x1480`):
//   0..0x1000: no guest access. Stage-A lowering traps every load and store that touches it.
//   HOT:    0x1000..0x1080 (GuestCallHeader128: 36 B of fields, 92 B reserved)
//   EVENTS: 0x1040..0x1080 (reserved header bytes that carry this fixture's test events; a mod reads events through abi_read_view)
//   BOARD:  0x1080..0x1180 (256 B ModBlackboardWindow)
//   OUTPUT: 0x1180..0x1480 (768 B outbound command ring, unconditionally zeroed on every route)
//   SCRATCH: 0x1480..mem_len (mutable guest scratch / cooked .data)
const HOT: usize = 0x1000;
const EVENTS: usize = 0x1040;
const BOARD: usize = 0x1080;
const OUTPUT: usize = 0x1180;
const SCRATCH: usize = 0x1480;
const STRIPE_BYTES: usize = 512;
const LINE_BYTES: usize = 64;
const MAX_SPANS: usize = 16; // SmallSpanPlan<16> with adjacent-64 B-line coalescing (D25, CoW Wasm Reset, item 3)
/// Multi-word dirty stripe & line bitmaps covering up to 4 MiB linear memory (`8,192` 512 B stripes / `65,536` 64 B lines).
const MAX_GUEST_MEM: usize = 4 * 1024 * 1024;
const STRIPE_WORDS: usize = (MAX_GUEST_MEM / STRIPE_BYTES + 63) / 64; // 128 u64 words = 1024 B
const LINE_WORDS_4M: usize = (MAX_GUEST_MEM / LINE_BYTES + 63) / 64; // 1024 u64 words = 8192 B
const LINE_SUM_4M: usize = (LINE_WORDS_4M + 63) / 64; // 16 u64 words = 128 B
const LINE_WORDS_ML: usize = (320 * 1024 / LINE_BYTES + 63) / 64; // 80 u64 words = 640 B (320 KiB ML)
const LINE_SUM_ML: usize = (LINE_WORDS_ML + 63) / 64; // 2 u64 words = 16 B (656 B total bitmap+summary)
const FUEL: u64 = 900;
const COUNT: usize = 64;
const REPEATS: usize = 64;
const SAMPLES: usize = 31;
type Snapshot = [u8; BOARD - HOT];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Full,
    Prior,
    Combined,
    Spans,
    Lines,
}
const ROUTES: [Route; 5] = [
    Route::Full,
    Route::Prior,
    Route::Combined,
    Route::Spans,
    Route::Lines,
];

/// The Stage-A rule for a guest load or store of `len` bytes: true when it must trap. An access that
/// starts at 0x1000 or later cannot reach the null page, so the start address decides.
fn touches_null_page(addr: usize, len: usize) -> bool {
    len != 0 && addr < HOT
}

/// Multi-word dirty 512 B stripe tracker for guests up to 4 MiB.
/// Shifts stay below the word width, also when the top bit of a word is set.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DirtyStripes {
    words: [u64; STRIPE_WORDS],
    used_words: usize,
    mem_len: usize,
}

impl DirtyStripes {
    fn new(mem_len: usize) -> Self {
        let scratch_len = mem_len.saturating_sub(SCRATCH);
        let stripe_count = (scratch_len + STRIPE_BYTES - 1) / STRIPE_BYTES;
        let used_words = (stripe_count + 63) / 64;
        assert!(used_words <= STRIPE_WORDS, "guest exceeds 4 MiB stripe tracker");
        Self {
            words: [0u64; STRIPE_WORDS],
            used_words,
            mem_len,
        }
    }

    fn from_sites(sites: &[usize], mem_len: usize) -> Self {
        let mut ds = Self::new(mem_len);
        for &addr in sites {
            ds.mark_range(addr, 4);
        }
        ds
    }

    fn mark_range(&mut self, addr: usize, len: usize) {
        if len == 0 {
            return;
        }
        assert!(!touches_null_page(addr, len), "store below 0x1000 must trap");
        let end = addr.checked_add(len).expect("dirty range overflow");
        assert!(end <= self.mem_len, "dirty range exceeds guest linear memory");
        if end <= SCRATCH {
            return;
        }
        let lo_addr = addr.max(SCRATCH);
        let first = (lo_addr - SCRATCH) / STRIPE_BYTES;
        let last = (end - 1 - SCRATCH) / STRIPE_BYTES;
        for stripe in first..=last {
            let word = stripe / 64;
            let bit = stripe % 64;
            assert!(word < self.used_words, "dirty stripe out of bounds");
            self.words[word] |= 1u64 << bit;
        }
    }

    fn restore_from(&self, mem: &mut [u8], baseline: &[u8]) -> usize {
        let mut restored = 0usize;
        for (word_idx, &raw_bits) in self.words[..self.used_words].iter().enumerate() {
            let mut bits = raw_bits;
            while bits != 0 {
                let lo = bits.trailing_zeros();
                let run = (bits >> lo).trailing_ones();
                let hi = lo + run;
                let s0 = word_idx * 64 + lo as usize;
                let s1 = word_idx * 64 + hi as usize;
                let byte_lo = SCRATCH + s0 * STRIPE_BYTES;
                let byte_hi = (SCRATCH + s1 * STRIPE_BYTES).min(mem.len());
                if byte_lo < byte_hi {
                    restore_slice_from_baseline(mem, baseline, byte_lo, byte_hi);
                    restored += byte_hi - byte_lo;
                }
                // Safe against hi == 64 (no shift-by-width UB or infinite loop).
                bits &= u64::MAX.checked_shl(hi).unwrap_or(0);
            }
        }
        restored
    }
}

/// Zero-heap-alloc const-generic 2-level stack 64 B dirty-line tracker.
/// Supports branchless 2-line-safe `mark_store_le16(addr, width)` covering unaligned scalar & `v128.store`
/// (width `1..=16 B`) straddling 64 B cache-line boundaries, plus `mark_range` for bulk ops.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DirtyLines<const W: usize = LINE_WORDS_4M, const S: usize = LINE_SUM_4M> {
    summary: [u64; S],
    words: [u64; W],
    used_words: usize,
    used_summary: usize,
    mem_len: usize,
}

impl<const W: usize, const S: usize> DirtyLines<W, S> {
    fn new(mem_len: usize) -> Self {
        let scratch_len = mem_len.saturating_sub(SCRATCH);
        let lines = (scratch_len + LINE_BYTES - 1) / LINE_BYTES;
        let used_words = (lines + 63) / 64;
        let used_summary = (used_words + 63) / 64;
        assert!(used_words <= W && used_summary <= S, "guest exceeds DirtyLines<W, S> capacity");
        Self {
            summary: [0u64; S],
            words: [0u64; W],
            used_words,
            used_summary,
            mem_len,
        }
    }

    #[inline(always)]
    fn mark_line(&mut self, line: usize) {
        let w = line >> 6;
        assert!(w < self.used_words, "dirty line out of bounds");
        self.words[w] |= 1u64 << (line & 63);
        self.summary[w >> 6] |= 1u64 << (w & 63);
    }

    /// Branchless 2-line-safe write barrier for all scalar & SIMD (`v128.store`) widths `1..=16 B`.
    /// A store that touches `0..0x1000` traps and marks nothing. A store that ends in
    /// `[0x1000, 0x1480)` is legal and not tracked: the host copies `HOT` and `BOARD` on every entry,
    /// and `OUTPUT` is always cleared. A store that straddles `OUTPUT`/`SCRATCH` (e.g. `0x1478 + 16`)
    /// marks both the `lo` and `hi` lines.
    #[inline(always)]
    fn mark_store_le16(&mut self, addr: usize, width: usize) {
        assert!((1..=16).contains(&width), "scalar/SIMD store width must be 1..=16 B");
        assert!(!touches_null_page(addr, width), "store below 0x1000 must trap");
        let end = addr.checked_add(width).expect("dirty store address overflow");
        assert!(end <= self.mem_len, "dirty store exceeds guest linear memory");
        if end <= SCRATCH {
            return;
        }
        let lo_addr = addr.max(SCRATCH);
        let lo = (lo_addr - SCRATCH) >> 6;
        let hi = (end - 1 - SCRATCH) >> 6;
        self.mark_line(lo);
        self.mark_line(hi);
    }

    /// Bulk range marker for `memory.copy` / `memory.fill` (`len >= 0`).
    fn mark_range(&mut self, addr: usize, len: usize) {
        if len == 0 {
            assert!(addr <= self.mem_len, "dirty range exceeds guest linear memory");
            return;
        }
        assert!(!touches_null_page(addr, len), "store below 0x1000 must trap");
        let end = addr.checked_add(len).expect("dirty range overflow");
        assert!(end <= self.mem_len, "dirty range exceeds guest linear memory");
        if end <= SCRATCH {
            return;
        }
        let lo_addr = addr.max(SCRATCH);
        let first = (lo_addr - SCRATCH) >> 6;
        let last = (end - 1 - SCRATCH) >> 6;
        for line in first..=last {
            self.mark_line(line);
        }
    }

    fn from_sites(sites: &[usize], mem_len: usize) -> Self {
        let mut dl = Self::new(mem_len);
        for &addr in sites {
            dl.mark_store_le16(addr, 4);
        }
        dl
    }

    fn restore_from(&self, mem: &mut [u8], baseline: &[u8]) -> usize {
        let mut restored = 0usize;
        for (sum_idx, &raw_sum) in self.summary[..self.used_summary].iter().enumerate() {
            let mut sbits = raw_sum;
            while sbits != 0 {
                let sbit = sbits.trailing_zeros() as usize;
                sbits &= sbits - 1;
                let word_idx = sum_idx * 64 + sbit;
                let mut bits = self.words[word_idx];
                while bits != 0 {
                    let lo = bits.trailing_zeros();
                    let run = (bits >> lo).trailing_ones();
                    let hi = lo + run;
                    let l0 = word_idx * 64 + lo as usize;
                    let l1 = word_idx * 64 + hi as usize;
                    let byte_lo = SCRATCH + l0 * LINE_BYTES;
                    let byte_hi = (SCRATCH + l1 * LINE_BYTES).min(mem.len());
                    if byte_lo < byte_hi {
                        restore_slice_from_baseline(mem, baseline, byte_lo, byte_hi);
                        restored += byte_hi - byte_lo;
                    }
                    bits &= u64::MAX.checked_shl(hi).unwrap_or(0);
                }
            }
        }
        restored
    }

    /// The warm reset: restore every marked line, then clear the marks.
    fn drain_into(&mut self, mem: &mut [u8], baseline: &[u8]) -> usize {
        let restored = self.restore_from(mem, baseline);
        self.words[..self.used_words].fill(0);
        self.summary[..self.used_summary].fill(0);
        restored
    }
}

/// Widened `u32` SmallSpanPlan supporting guests > 64 KiB with explicit `MAX_SPANS`
/// overflow fallback to `PlanKind::Full` (eliminates u16 truncation and OOB `spans[8]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlanKind {
    Spans,
    Full,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SmallSpanPlan {
    /// False until a complete reset has run since registration or poisoning.
    warm: bool,
    count: u32,
    kind: PlanKind,
    spans: [(u32, u32); MAX_SPANS],
}

impl SmallSpanPlan {
    fn new(sites: &[usize], size: usize) -> Self {
        let mut plan = SmallSpanPlan {
            warm: false,
            count: 0,
            kind: PlanKind::Spans,
            spans: [(0, 0); MAX_SPANS],
        };
        // Zero-heap-alloc stack insertion & coalescing (supports arbitrary unsorted sites).
        for &addr in sites {
            let end = addr.checked_add(4).expect("store address overflow");
            assert!(addr >= SCRATCH && end <= size, "store site outside guest scratch");
            let addr32 = u32::try_from(addr).expect("guest address exceeds u32");
            let addr64 = addr as u64;
            let end64 = end as u64;
            let n = plan.count as usize;
            let mut pos = n;
            for i in 0..n {
                if addr32 < plan.spans[i].0 {
                    pos = i;
                    break;
                }
            }
            let merge_prev = pos > 0 && {
                let (ps, pl) = plan.spans[pos - 1];
                addr64 <= (ps as u64) + (pl as u64) + (LINE_BYTES as u64)
            };
            if merge_prev {
                let (ps, pl) = &mut plan.spans[pos - 1];
                let new_end = end64.max((*ps as u64) + (*pl as u64));
                *pl = u32::try_from(new_end - (*ps as u64)).expect("span length exceeds u32");
            } else {
                let merge_next = pos < n && {
                    let (ns, _) = plan.spans[pos];
                    (ns as u64) <= end64 + (LINE_BYTES as u64)
                };
                if merge_next {
                    let (ns, nl) = &mut plan.spans[pos];
                    let new_end = end64.max((*ns as u64) + (*nl as u64));
                    *ns = addr32;
                    *nl = u32::try_from(new_end - addr64).expect("span length exceeds u32");
                } else {
                    if n >= MAX_SPANS {
                        plan.kind = PlanKind::Full;
                        plan.count = 0;
                        return plan;
                    }
                    for j in (pos..n).rev() {
                        plan.spans[j + 1] = plan.spans[j];
                    }
                    plan.spans[pos] = (addr32, 4);
                    plan.count += 1;
                }
            }
            let mut k = 0usize;
            while k + 1 < plan.count as usize {
                let (s0, l0) = plan.spans[k];
                let (s1, l1) = plan.spans[k + 1];
                if (s1 as u64) <= (s0 as u64) + (l0 as u64) + (LINE_BYTES as u64) {
                    let new_end = ((s0 as u64) + (l0 as u64)).max((s1 as u64) + (l1 as u64));
                    plan.spans[k].1 = u32::try_from(new_end - (s0 as u64)).expect("span length exceeds u32");
                    let cnt = plan.count as usize;
                    for j in (k + 1)..(cnt - 1) {
                        plan.spans[j] = plan.spans[j + 1];
                    }
                    plan.count -= 1;
                } else {
                    k += 1;
                }
            }
        }
        plan
    }
}

#[inline]
fn restore_slice_from_baseline(mem: &mut [u8], baseline: &[u8], lo: usize, hi: usize) {
    debug_assert!(lo >= SCRATCH && hi <= mem.len() && hi - SCRATCH <= baseline.len());
    mem[lo..hi].copy_from_slice(&baseline[lo - SCRATCH..hi - SCRATCH]);
}

#[cfg(test)]
/// Safe legacy-u128 stripe restorer kept for direct regression testing of bit 127 (`hi == 128`).
fn restore_stripes_u128_safe(mem: &mut [u8], baseline: &[u8], mut bits: u128) -> usize {
    let mut restored = 0usize;
    while bits != 0 {
        let lo = bits.trailing_zeros();
        let hi = lo + (bits >> lo).trailing_ones();
        let byte_lo = SCRATCH + lo as usize * STRIPE_BYTES;
        let byte_hi = (SCRATCH + hi as usize * STRIPE_BYTES).min(mem.len());
        if byte_lo < byte_hi {
            restore_slice_from_baseline(mem, baseline, byte_lo, byte_hi);
            restored += byte_hi - byte_lo;
        }
        bits &= u128::MAX.checked_shl(hi).unwrap_or(0);
    }
    restored
}

/// Pure memory reset kernel shared by the Wasmi runtime and standalone tests.
/// Every route copies the whole header `[HOT..BOARD)` and zeroes the 768 B command
/// ring `[OUTPUT..SCRATCH)`, so a guest byte written there, also before a trap, never reaches the next
/// tick or another peer. The routes differ in how they restore `[SCRATCH..mem.len())` from the
/// immutable cooked `.data` `baseline`. Prior and Combined now restore the same stripes: they
/// differed only in how much of the header they copied.
/// Full, and the first reset of any route, also zeroes `[0..HOT)`: a second guard behind the trap.
/// Returns total bytes written/restored in this reset call.
fn reset_memory<const W: usize, const S: usize>(
    mem: &mut [u8],
    baseline: &[u8],
    plan: &mut SmallSpanPlan,
    stripes: &DirtyStripes,
    lines: &DirtyLines<W, S>,
    route: Route,
    input: &Snapshot,
) -> usize {
    let warm = std::mem::replace(&mut plan.warm, true);
    mem[HOT..BOARD].copy_from_slice(input);
    mem[OUTPUT..SCRATCH].fill(0);
    let window = (BOARD - HOT) + (SCRATCH - OUTPUT);
    let restore_all = |mem: &mut [u8]| {
        let end = mem.len();
        restore_slice_from_baseline(mem, baseline, SCRATCH, end);
        end - SCRATCH
    };
    window
        + match route {
            _ if !warm || route == Route::Full => {
                mem[..HOT].fill(0);
                HOT + restore_all(mem)
            }
            Route::Prior | Route::Combined | Route::Full => stripes.restore_from(mem, baseline),
            Route::Lines => lines.restore_from(mem, baseline),
            Route::Spans if plan.kind == PlanKind::Full => restore_all(mem),
            Route::Spans => {
                let mut restored = 0;
                for &(start, length) in &plan.spans[..plan.count as usize] {
                    let (lo, length) = (start as usize, length as usize);
                    restore_slice_from_baseline(mem, baseline, lo, lo + length);
                    restored += length;
                }
                restored
            }
        }
}

// The generated benchmark has fixed stores only. No imported calls, data
// segments, mutable globals, linear stack, external inputs or copied commands.
fn leb(bytes: &mut Vec<u8>, mut x: usize) {
    while x >= 128 {
        bytes.push((x & 127) as u8 | 128);
        x >>= 7;
    }
    bytes.push(x as u8);
}

fn section(m: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
    m.push(tag);
    leb(m, bytes.len());
    m.extend_from_slice(bytes);
}

fn fixture(size: usize, addresses: &[usize]) -> Vec<u8> {
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    section(&mut m, 1, &[1, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]);
    section(&mut m, 3, &[1, 0]);
    // Custom page sizes admit only log2 0 (1 B) and 16 (64 KiB). Multiples of 64 KiB use the standard
    // page; any other size is `min = max = size` one-byte pages. 4 KiB is never a Wasm page size.
    assert!(size > 0 && size <= MAX_GUEST_MEM);
    let custom = size % 65536 != 0;
    let pages = if custom { size } else { size / 65536 };
    let mut limits = vec![1, if custom { 9 } else { 1 }];
    leb(&mut limits, pages);
    leb(&mut limits, pages);
    if custom {
        limits.push(0); // page_size_log2
    }
    section(&mut m, 5, &limits);
    section(
        &mut m,
        7,
        b"\x02\x06memory\x02\x00\x13sapphire_tick_batch\x00\x00",
    );
    let mut body = vec![0];
    for &address in std::iter::once(&BOARD).chain(addresses) {
        body.extend([0x41, 0, 0x20, 1, 0x36, 0]); // i32.store snap_rev
        leb(&mut body, address);
    }
    // A synthetic nonzero event word requests an unreachable trap *after* all stores.
    body.extend([0x41, 0, 0x2d, 0]);
    leb(&mut body, EVENTS);
    body.extend([0x04, 0x40, 0, 0x0b, 0x41, 0, 0x0b]);
    let mut code = vec![1];
    leb(&mut code, body.len());
    code.extend(body);
    section(&mut m, 10, &code);
    m
}

#[cfg(not(standalone_reset_test))]
struct Guest {
    memory: Memory,
    call: TypedFunc<(i32, i32), i32>,
    store: Store<()>,
    plan: SmallSpanPlan,
    stripes: DirtyStripes,
    lines: DirtyLines,
    /// Immutable cooked `.data` baseline for `[SCRATCH..mem_len)`.
    baseline: Vec<u8>,
}

#[cfg(not(standalone_reset_test))]
impl Guest {
    fn new(engine: &Engine, size: usize, sites: &[usize]) -> Self {
        let plan = SmallSpanPlan::new(sites, size);
        let module = Module::new(engine, &fixture(size, sites)[..]).unwrap();
        let mut store = Store::new(engine, ());
        let instance = Linker::new(engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        assert_eq!(memory.data_size(&store), size);
        let call = instance
            .get_typed_func(&store, "sapphire_tick_batch")
            .unwrap();
        let baseline = if size > SCRATCH {
            memory.data(&store)[SCRATCH..size].to_vec()
        } else {
            Vec::new()
        };
        let stripes = DirtyStripes::from_sites(sites, size);
        let lines = DirtyLines::from_sites(sites, size);
        Self {
            memory,
            call,
            store,
            plan,
            stripes,
            lines,
            baseline,
        }
    }

    fn reset(&mut self, route: Route, input: &Snapshot) {
        let mem = self.memory.data_mut(&mut self.store);
        reset_memory(
            mem,
            &self.baseline,
            &mut self.plan,
            &self.stripes,
            &self.lines,
            route,
            input,
        );
    }

    fn invoke(&mut self, row: &Row) -> (bool, u64) {
        let board: [u8; 256] = self.memory.data(&self.store)[BOARD..OUTPUT]
            .try_into()
            .unwrap();
        self.store.set_fuel(FUEL).unwrap();
        let trapped = match self
            .call
            .call(&mut self.store, (i32::from(row.live != 0), row.tick as i32))
        {
            Ok(n) => {
                assert_eq!(n, 0);
                false
            }
            Err(e) => {
                assert_eq!(e.as_trap_code(), Some(TrapCode::UnreachableCodeReached));
                true
            }
        };
        let fuel = FUEL - self.store.get_fuel().unwrap();
        self.store.set_fuel(0).unwrap();
        let mem = self.memory.data_mut(&mut self.store);
        assert_eq!(&mem[BOARD..BOARD + 4], &(row.tick as u32).to_le_bytes());
        assert_eq!(mem[OUTPUT..SCRATCH], [0; SCRATCH - OUTPUT]);
        if row.cancel || trapped {
            mem[BOARD..OUTPUT].copy_from_slice(&board);
        }
        (trapped, fuel)
    }

    fn poison(&mut self) {
        let mem = self.memory.data_mut(&mut self.store);
        mem.fill(0xa5);
        mem[BOARD..OUTPUT].fill(0);
        self.plan.warm = false;
    }
}

#[cfg(not(standalone_reset_test))]
struct Row {
    tick: u64,
    live: usize,
    input: Snapshot,
    cancel: bool,
    trap: bool,
}

#[cfg(not(standalone_reset_test))]
fn rows(faults: bool) -> Vec<Row> {
    (0..=COUNT)
        .map(|i| {
            let tick = u32::MAX as u64 - 7 + i as u64;
            let live = if i == COUNT {
                0
            } else if faults {
                [BOARD - EVENTS, 0, 19, 32][i % 4]
            } else {
                32
            };
            let trap = faults && i % 8 == 0 && i != COUNT;
            let mut input = [0; BOARD - HOT];
            input[..8].copy_from_slice(&tick.to_le_bytes());
            input[8..16].copy_from_slice(&(tick + 5).to_le_bytes());
            input[28..32].copy_from_slice(&(tick as u32).to_le_bytes());
            let ev_off = EVENTS - HOT;
            input[ev_off..ev_off + live].fill(i as u8);
            input[ev_off] = trap as u8;
            Row {
                tick,
                live,
                input,
                cancel: faults && i % 8 == 6,
                trap,
            }
        })
        .collect()
}

#[cfg(not(standalone_reset_test))]
fn compare(guests: &mut [Guest; ROUTES.len()], trace: &[Row], faults: bool) {
    for g in &mut *guests {
        g.poison();
    }
    for (i, row) in trace.iter().enumerate() {
        let mut outcomes = [(false, 0); ROUTES.len()];
        for (j, g) in guests.iter_mut().enumerate() {
            if faults && i == 31 {
                g.poison();
            }
            g.reset(ROUTES[j], &row.input);
            let mem = g.memory.data(&g.store);
            assert_eq!(mem[HOT..BOARD], row.input);
            assert!(mem[OUTPUT..SCRATCH].iter().all(|b| *b == 0));
            if mem.len() > SCRATCH {
                assert_eq!(&mem[SCRATCH..], g.baseline.as_slice());
            }
            if i != COUNT {
                outcomes[j] = g.invoke(row);
                assert_eq!(outcomes[j].0, row.trap);
            }
        }
        for index in 1..ROUTES.len() {
            assert_eq!(outcomes[0], outcomes[index]);
            assert_eq!(
                guests[0].memory.data(&guests[0].store),
                guests[index].memory.data(&guests[index].store)
            );
        }
    }
}

#[cfg(not(standalone_reset_test))]
#[inline(never)]
fn timed(g: &mut Guest, route: Route, trace: &[Row]) -> u128 {
    let start = Instant::now();
    for _ in 0..REPEATS {
        g.plan.warm = false;
        for (i, row) in trace.iter().enumerate() {
            g.reset(route, &row.input);
            if i != COUNT {
                black_box(g.invoke(row));
            }
        }
        black_box(g.memory.data(&g.store));
    }
    start.elapsed().as_nanos()
}

#[cfg(not(standalone_reset_test))]
fn run(engine: &Engine, name: &str, size: usize, sites: &[usize]) {
    let mut guests = std::array::from_fn(|_| Guest::new(engine, size, sites));
    let clean = rows(false);
    let faults = rows(true);
    compare(&mut guests, &clean, false);
    compare(&mut guests, &faults, true);
    let routes = ROUTES;
    let mut samples = [[0u128; SAMPLES]; ROUTES.len()];
    let initial = meter::begin();
    for trial in 0..=SAMPLES {
        for j in 0..ROUTES.len() {
            let index = (trial + j) % ROUTES.len();
            let time = timed(&mut guests[index], routes[index], &clean);
            if trial != 0 {
                samples[index][trial - 1] = time;
            }
        }
    }
    let delta = meter::sample().since(initial);
    assert_eq!((delta.requests, delta.deallocs, delta.live), (0, 0, 0));
    for (route, sample) in routes.iter().zip(&mut samples) {
        sample.sort_unstable();
        let ns = |i: usize| sample[i].div_ceil((REPEATS * COUNT) as u128);
        println!("{name} {route:?} median={} p95={} ns/entry", ns(15), ns(29));
    }
}

#[cfg(not(standalone_reset_test))]
fn config() -> Config {
    let mut cfg = Config::default();
    cfg.compilation_mode(CompilationMode::Eager)
        .consume_fuel(true)
        .allow_start_fn(false)
        .wasm_multi_memory(false)
        .wasm_custom_page_sizes(true)
        .wasm_simd(true)
        .wasm_relaxed_simd(false)
        .wasm_multi_value(true)
        .set_max_recursion_depth(64)
        .set_max_cached_stacks(1)
        .set_min_stack_height(32768)
        .set_max_stack_height(32768);
    cfg
}

#[cfg(not(standalone_reset_test))]
fn main() {
    let engine = Engine::new(&config());
    // `--state` checks what a guest can keep across a reset (guest_state.rs) and times nothing.
    if std::env::args().nth(1).as_deref() == Some("--state") {
        return guest_state::run(&engine);
    }
    run(&engine, "abi", 12288, &[]);
    run(
        &engine,
        "four",
        65536,
        &[SCRATCH + 511, 65532, 45055, 25008],
    );
    run(
        &engine,
        "scrambled",
        65536,
        &[65532, 43000, 13500, 27100, 24000, 17000, 32000, 49991],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;
    use std::time::Instant;

    fn make_cooked_baseline(mem_len: usize) -> Vec<u8> {
        let n = mem_len.saturating_sub(SCRATCH);
        (0..n).map(|i| ((i * 73 + 0x5a) & 0xff) as u8).collect()
    }

    #[test]
    fn bit127_and_bit63_high_bit_no_shift_ub_or_infinite_loop() {
        // Covers the exact P0 bug: stripe 127 sets bit 127 => hi == 128 on u128,
        // and stripe 63 / 127 sets bit 63 => hi == 64 on u64.
        let mem_len = SCRATCH + 128 * STRIPE_BYTES; // 70,784 B: stripe 127 is the last one
        let baseline = make_cooked_baseline(mem_len);
        let mut mem = vec![0u8; mem_len];
        mem[SCRATCH..].copy_from_slice(&baseline);

        // Mutate stripe 127 (the last of this guest) and stripe 63.
        let s63 = SCRATCH + 63 * STRIPE_BYTES;
        let s127 = SCRATCH + 127 * STRIPE_BYTES;
        mem[s63..s63 + 4].fill(0xee);
        mem[s127..s127 + 4].fill(0xdd);

        let bits: u128 = (1u128 << 63) | (1u128 << 127);
        let bytes = restore_stripes_u128_safe(&mut mem, &baseline, bits);
        assert_eq!(bytes, 2 * STRIPE_BYTES);
        assert_eq!(&mem[SCRATCH..], baseline.as_slice());

        // Also test multi-word DirtyStripes at bit 63, bit 127, and bit 8181 (the top stripe of 4 MiB).
        let mut mem4m = vec![0u8; MAX_GUEST_MEM];
        let base4m = make_cooked_baseline(MAX_GUEST_MEM);
        mem4m[SCRATCH..].copy_from_slice(&base4m);
        let top_addr = MAX_GUEST_MEM - 4;
        assert_eq!((top_addr - SCRATCH) / STRIPE_BYTES, 8181);
        let ds = DirtyStripes::from_sites(&[s63, s127, top_addr], MAX_GUEST_MEM);
        mem4m[s63..s63 + 4].fill(0x11);
        mem4m[s127..s127 + 4].fill(0x22);
        mem4m[top_addr..top_addr + 4].fill(0x33);
        let restored = ds.restore_from(&mut mem4m, &base4m);
        let tail_stripe_len = (MAX_GUEST_MEM - SCRATCH) % STRIPE_BYTES;
        let expected_top_len = if tail_stripe_len == 0 { STRIPE_BYTES } else { tail_stripe_len };
        assert_eq!(restored, 2 * STRIPE_BYTES + expected_top_len);
        assert_eq!(&mem4m[SCRATCH..], base4m.as_slice());
    }

    #[test]
    fn guest_over_64kib_u32_spans_no_u16_truncation() {
        // 256 KiB guest with stores well above 64 KiB (`0x10000`).
        let size = 256 * 1024;
        let sites = [SCRATCH + 16, 65536, 131072 + 12, 262140];
        let mut plan = SmallSpanPlan::new(&sites, size);
        assert_eq!(plan.kind, PlanKind::Spans);
        assert_eq!(plan.count, 4);
        assert_eq!(plan.spans[1], (65536, 4));
        assert_eq!(plan.spans[2], (131084, 4));
        assert_eq!(plan.spans[3], (262140, 4));

        let baseline = make_cooked_baseline(size);
        let mut mem = vec![0u8; size];
        let stripes = DirtyStripes::from_sites(&sites, size);
        let lines: DirtyLines = DirtyLines::from_sites(&sites, size);
        let input: Snapshot = [0x42; BOARD - HOT];

        // Initial cold reset restores full cooked .data baseline.
        reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, Route::Spans, &input);
        assert_eq!(&mem[SCRATCH..], baseline.as_slice());

        // Mutate the >64 KiB sites, then run warm Spans reset and verify exact .data restoration.
        for &a in &sites {
            mem[a..a + 4].fill(0xff);
        }
        let copied = reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, Route::Spans, &input);
        assert_eq!(&mem[SCRATCH..], baseline.as_slice());
        assert!(copied <= 1024, "expected tiny warm span + 768B OUTPUT copy, got {copied} B");
    }

    #[test]
    fn more_than_sixteen_spans_falls_back_to_full_without_oob_panic() {
        let size = 128 * 1024;
        // 12 disjoint store sites fit cleanly inside SmallSpanPlan<16>.
        let sites12: Vec<usize> = (0..12).map(|i| SCRATCH + i * 2048).collect();
        let plan12 = SmallSpanPlan::new(&sites12, size);
        assert_eq!(plan12.kind, PlanKind::Spans);
        assert_eq!(plan12.count, 12);

        // 17 disjoint store sites > MAX_SPANS (16) fall back cleanly to PlanKind::Full.
        let sites: Vec<usize> = (0..17).map(|i| SCRATCH + i * 2048).collect();
        let mut plan = SmallSpanPlan::new(&sites, size);
        assert_eq!(plan.kind, PlanKind::Full);
        assert_eq!(plan.count, 0);

        let baseline = make_cooked_baseline(size);
        let mut mem = vec![0u8; size];
        let stripes = DirtyStripes::from_sites(&sites, size);
        let lines: DirtyLines = DirtyLines::from_sites(&sites, size);
        let input: Snapshot = [0x19; BOARD - HOT];

        reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, Route::Spans, &input);
        for &a in &sites {
            mem[a..a + 4].fill(0x00);
        }
        // Must cleanly fall back to full baseline restore with zero panic and exact .data parity.
        reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, Route::Spans, &input);
        assert_eq!(&mem[SCRATCH..], baseline.as_slice());
    }

    #[test]
    fn warm_resets_zero_dirty_output_commands_across_all_routes() {
        // Regression test: guest writes dirty command bytes into OUTPUT 0x1180..0x1480
        // on tick t; warm reset on tick t+1 MUST zero them across EVERY Route.
        let size = 64 * 1024;
        let sites = [SCRATCH + 16, SCRATCH + 1024];
        let baseline = make_cooked_baseline(size);
        let input: Snapshot = [0x55; BOARD - HOT];
        let stripes = DirtyStripes::from_sites(&sites, size);
        let lines: DirtyLines = DirtyLines::from_sites(&sites, size);

        for &route in &ROUTES {
            let mut mem = vec![0xa5u8; size];
            let mut plan = SmallSpanPlan::new(&sites, size);
            // Cold reset
            reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
            assert!(mem[OUTPUT..SCRATCH].iter().all(|&b| b == 0));

            // Simulate guest emitting 256 bytes of ABI commands into OUTPUT on tick t
            mem[OUTPUT..OUTPUT + 256].fill(0xfe);
            mem[SCRATCH + 16..SCRATCH + 20].fill(0xde);

            // Warm reset on tick t+1 must zero OUTPUT and restore SCRATCH across all 5 routes!
            reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
            assert!(
                mem[OUTPUT..SCRATCH].iter().all(|&b| b == 0),
                "stale OUTPUT command leak on route {route:?}"
            );
            assert_eq!(&mem[SCRATCH..], baseline.as_slice());
        }
    }

    #[test]
    fn nonzero_data_segment_preserved_and_bytes_copied_per_route() {
        // 320 KiB ML sandbox linear memory (5 pages) with non-zero cooked `.data` segment.
        let size = 320 * 1024;
        let sites = [SCRATCH + 511, 65532, 131072, 262144, 327676];
        let baseline = make_cooked_baseline(size);
        let input: Snapshot = [0x33; BOARD - HOT];
        let stripes = DirtyStripes::from_sites(&sites, size);
        let lines: DirtyLines = DirtyLines::from_sites(&sites, size);

        let mut bytes_per_route = [0usize; ROUTES.len()];
        let mut ns_per_route = [0u128; ROUTES.len()];
        const ITERS: usize = 2000;

        for (idx, &route) in ROUTES.iter().enumerate() {
            let mut mem = vec![0xa5u8; size];
            let mut plan = SmallSpanPlan::new(&sites, size);
            // Cold reset establishes baseline.
            reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
            assert_eq!(&mem[SCRATCH..], baseline.as_slice());
            assert!(mem[OUTPUT..SCRATCH].iter().all(|&b| b == 0));

            let t0 = Instant::now();
            let mut copied = 0usize;
            for _ in 0..ITERS {
                for &a in &sites {
                    mem[a..a + 4].fill(0xde);
                }
                copied = reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
                black_box(&mem);
            }
            ns_per_route[idx] = t0.elapsed().as_nanos() / ITERS as u128;
            bytes_per_route[idx] = copied;

            // Exact parity check: cooked .data untouched & mutated sites restored to baseline.
            assert_eq!(mem[HOT..BOARD], input);
            assert!(mem[OUTPUT..SCRATCH].iter().all(|&b| b == 0));
            assert_eq!(&mem[SCRATCH..], baseline.as_slice());
        }

        // Window 896 B, then: the rest of the guest without its blackboard; 5 whole stripes and the
        // 384 B last one; 5 spans of 4 B; 6 lines. Times are printed only: they decide nothing.
        assert_eq!(bytes_per_route, [size - 256, 3_840, 3_840, 916, 1_280]);
        println!("320 KiB reset, fixed stores: route=bytes/ns, against the whole-guest restore (Full)");
        for (idx, route) in ROUTES.iter().enumerate() {
            println!("  {route:?}={}/{}", bytes_per_route[idx], ns_per_route[idx]);
        }
    }

    #[test]
    fn a_drain_restores_every_marked_line_once() {
        let size = 320 * 1024;
        let baseline = make_cooked_baseline(size);
        let mut mem = vec![0u8; size];
        mem[SCRATCH..].copy_from_slice(&baseline);
        let mut lines: DirtyLines<LINE_WORDS_ML, LINE_SUM_ML> = DirtyLines::new(size);
        lines.mark_store_le16(SCRATCH + 60, 16);
        lines.mark_store_le16(size - 1, 1);
        mem[SCRATCH + 60..SCRATCH + 76].fill(0);
        mem[size - 1] ^= 1;
        assert_eq!(lines.drain_into(&mut mem, &baseline), 3 * LINE_BYTES);
        assert_eq!(&mem[SCRATCH..], baseline.as_slice());
        assert_eq!(lines, DirtyLines::new(size));
        assert_eq!(lines.drain_into(&mut mem, &baseline), 0);
    }

    #[test]
    fn guest_bytes_in_the_header_window_never_survive_a_reset() {
        let size = 64 * 1024;
        let baseline = make_cooked_baseline(size);
        let stripes = DirtyStripes::new(size);
        let lines: DirtyLines = DirtyLines::new(size);
        let input: Snapshot = [0; BOARD - HOT];
        for &route in &ROUTES {
            let mut mem = vec![0xa5u8; size];
            let mut plan = SmallSpanPlan::new(&[], size);
            reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
            for addr in HOT..BOARD {
                mem[addr] = 0xee;
                reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
                assert_eq!(mem[HOT..BOARD], input, "byte {addr:#x} survived route {route:?}");
            }
        }
    }

    #[test]
    fn guest_access_below_0x1000_traps() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let size = 64 * 1024;
        // 0xFFC + 8 straddles the edge; the first and last bytes of the page are 0 and 0xFFF
        for (addr, width) in [(0usize, 1usize), (0x800, 4), (0xFFC, 8), (0xFFF, 1), (0xFF8, 16)] {
            assert!(touches_null_page(addr, width));
            let mut stripes = DirtyStripes::new(size);
            let mut lines: DirtyLines = DirtyLines::new(size);
            assert!(catch_unwind(AssertUnwindSafe(|| lines.mark_store_le16(addr, width))).is_err());
            assert!(catch_unwind(AssertUnwindSafe(|| lines.mark_range(addr, width))).is_err());
            assert!(catch_unwind(AssertUnwindSafe(|| stripes.mark_range(addr, width))).is_err());
        }
        assert!(!touches_null_page(0x1000, 16) && !touches_null_page(0, 0));
        let mut lines: DirtyLines = DirtyLines::new(size);
        lines.mark_store_le16(HOT, 16);
        lines.mark_range(0, 0); // an empty memory.fill touches nothing
        lines.mark_range(size, 0);
        assert!(catch_unwind(AssertUnwindSafe(|| lines.mark_range(size + 1, 0))).is_err());
        assert_eq!(lines, DirtyLines::new(size));
    }

    #[test]
    fn full_and_first_resets_zero_the_null_page() {
        let size = 64 * 1024;
        let baseline = make_cooked_baseline(size);
        let stripes = DirtyStripes::new(size);
        let lines: DirtyLines = DirtyLines::new(size);
        let input: Snapshot = [1; BOARD - HOT];
        for &route in &ROUTES {
            let mut mem = vec![0xa5u8; size];
            let mut plan = SmallSpanPlan::new(&[], size);
            reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
            assert!(mem[..HOT].iter().all(|&b| b == 0), "first reset, route {route:?}");
        }
        let mut mem = vec![0xa5u8; size];
        let mut plan = SmallSpanPlan::new(&[], size);
        plan.warm = true;
        reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, Route::Full, &input);
        assert!(mem[..HOT].iter().all(|&b| b == 0));
    }

    #[test]
    fn guest_memory_uses_only_valid_wasm_page_sizes() {
        fn read(bytes: &[u8], at: &mut usize) -> usize {
            let (mut value, mut shift) = (0, 0);
            loop {
                let b = bytes[*at];
                *at += 1;
                value |= ((b & 127) as usize) << shift;
                shift += 7;
                if b < 128 {
                    return value;
                }
            }
        }
        for size in [4096, 12288, 32768, 65536, 70784, 320 * 1024, MAX_GUEST_MEM] {
            let module = fixture(size, &[]);
            let mut at = 8;
            while module[at] != 5 {
                at += 1;
                let len = read(&module, &mut at);
                at += len;
            }
            at += 1;
            let end = read(&module, &mut at) + at;
            assert_eq!(module[at], 1, "one memory");
            let custom = module[at + 1] == 9;
            assert!(custom || module[at + 1] == 1, "flags: min and max, with or without a page size");
            at += 2;
            let (min, max) = (read(&module, &mut at), read(&module, &mut at));
            let log2 = if custom { read(&module, &mut at) } else { 16 };
            assert_eq!(at, end);
            assert_eq!(log2, if size % 65536 == 0 { 16 } else { 0 });
            assert_eq!((min << log2, max), (size, min));
        }
        // The bytes that the stock probe loads
        let twelve = fixture(12288, &[]);
        assert!(twelve.windows(9).any(|w| w == [5, 7, 1, 9, 0x80, 0x60, 0x80, 0x60, 0]));
    }

    #[test]
    #[should_panic(expected = "exceeds guest linear memory")]
    fn dirty_stripes_rejects_oob_within_final_word_padding() {
        // 64 KiB guest has (65536 - 5248) / 512 = 117.75, so 118 stripes in 2 u64 words (128 bits).
        // The last stripe is cut to 384 B, and address 65536 is just past it: the word has room, memory not.
        let mut ds = DirtyStripes::new(65536);
        ds.mark_range(65536, 4);
    }

    #[test]
    fn small_span_plan_handles_4gib_boundary_without_u32_overflow() {
        let size = 1usize << 32; // 4 GiB max Memory32 extent
        let plan = SmallSpanPlan::new(&[size - 8, size - 4], size);
        assert_eq!(plan.kind, PlanKind::Spans);
        assert_eq!(plan.count, 1);
        assert_eq!(plan.spans[0], ((size - 8) as u32, 8));
    }

    #[test]
    fn abi_window_is_1152b_and_unaligned_v128_store_marks_both_64b_lines() {
        assert_eq!(HOT, 0x1000);
        assert_eq!(BOARD, 0x1080);
        assert_eq!(OUTPUT, 0x1180);
        assert_eq!(SCRATCH, 0x1480);
        assert_eq!(SCRATCH - HOT, 1152);
        assert_eq!(SCRATCH - OUTPUT, 768);
        assert_eq!(LINE_WORDS_ML * 8 + LINE_SUM_ML * 8, 656);

        // Unaligned 16-byte `v128.store` at `SCRATCH + 60` (`0x14BC`) straddles 64 B lines 0 and 1!
        let size = 320 * 1024;
        let v128_addr = SCRATCH + 60;
        let baseline = make_cooked_baseline(size);
        let mut mem = vec![0u8; size];
        mem[SCRATCH..].copy_from_slice(&baseline);

        let mut lines: DirtyLines<LINE_WORDS_ML, LINE_SUM_ML> = DirtyLines::new(size);
        lines.mark_store_le16(v128_addr, 16);
        mem[v128_addr..v128_addr + 16].fill(0xfe);

        let restored = lines.restore_from(&mut mem, &baseline);
        assert_eq!(restored, 2 * LINE_BYTES, "both straddled 64 B lines must be restored");
        assert_eq!(&mem[SCRATCH..], baseline.as_slice());

        // Store straddling OUTPUT/SCRATCH boundary (`0x1478`, width `16` -> `0x1478..0x1488`):
        // must NOT panic and must restore SCRATCH[0..64] + zero OUTPUT on warm reset!
        let straddle_addr = SCRATCH - 8; // 0x1478
        assert_eq!(straddle_addr, 0x1478);
        let mut lines_straddle: DirtyLines<LINE_WORDS_ML, LINE_SUM_ML> = DirtyLines::new(size);
        let mut stripes_straddle = DirtyStripes::new(size);
        lines_straddle.mark_store_le16(straddle_addr, 16);
        lines_straddle.mark_range(OUTPUT, 16); // strictly inside OUTPUT -> safe no-op
        stripes_straddle.mark_range(straddle_addr, 16);
        stripes_straddle.mark_range(OUTPUT, 16); // strictly inside OUTPUT -> safe no-op

        let input: Snapshot = [0x44; BOARD - HOT];
        let mut plan = SmallSpanPlan::new(&[], size);
        mem[straddle_addr..straddle_addr + 16].fill(0xee);
        reset_memory(
            &mut mem,
            &baseline,
            &mut plan,
            &stripes_straddle,
            &lines_straddle,
            Route::Lines,
            &input,
        );
        assert!(mem[OUTPUT..SCRATCH].iter().all(|&b| b == 0), "OUTPUT half must be zeroed");
        assert_eq!(&mem[SCRATCH..], baseline.as_slice(), "SCRATCH half of 0x1478+16 store must be restored");

        mem[straddle_addr..straddle_addr + 16].fill(0xdd);
        reset_memory(
            &mut mem,
            &baseline,
            &mut plan,
            &stripes_straddle,
            &lines_straddle,
            Route::Prior,
            &input,
        );
        assert!(mem[OUTPUT..SCRATCH].iter().all(|&b| b == 0));
        assert_eq!(&mem[SCRATCH..], baseline.as_slice());
    }

    #[test]
    fn trap_time_direct_output_write_unconditionally_zeroed_on_all_routes() {
        // The guest writes directly to OUTPUT [0x1180..0x1480) and traps without calling abi_emit_batch.
        let size = 64 * 1024;
        let sites = [SCRATCH + 16];
        let baseline = make_cooked_baseline(size);
        let input: Snapshot = [0x77; BOARD - HOT];
        let stripes = DirtyStripes::from_sites(&sites, size);
        let lines: DirtyLines<LINE_WORDS_ML, LINE_SUM_ML> = DirtyLines::from_sites(&sites, size);

        for &route in &ROUTES {
            let mut mem = vec![0xa5u8; size];
            let mut plan = SmallSpanPlan::new(&sites, size);
            reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);

            // Simulate a trap-time direct write across the entire 768 B OUTPUT window
            mem[OUTPUT..SCRATCH].fill(0xee);
            reset_memory(&mut mem, &baseline, &mut plan, &stripes, &lines, route, &input);
            assert!(
                mem[OUTPUT..SCRATCH].iter().all(|&b| b == 0),
                "trap-time OUTPUT bytes leaked on route {route:?}"
            );
        }
    }
}
