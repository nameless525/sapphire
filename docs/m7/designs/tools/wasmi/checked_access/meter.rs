//! Counts the bytes that are requested from the global allocator. A block that grows is counted as a new block beside
//! the old one, as in a slab that has to copy it. Linear memories are counted apart: Wasmi asks for them zeroed, with
//! alignment 1 and the exact size of the memory, which `linear_sizes` announces.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static HIGH: AtomicUsize = AtomicUsize::new(0);
static LINEAR: AtomicUsize = AtomicUsize::new(0);
/// Highest sum of both.
static ALL: AtomicUsize = AtomicUsize::new(0);
static ROUNDED: AtomicUsize = AtomicUsize::new(0);
static SIZES: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];

struct Meter;
#[global_allocator]
static METER: Meter = Meter;

/// Addresses of the live linear memories.
static AT: [AtomicUsize; 64] = [const { AtomicUsize::new(0) }; 64];
fn linear(l: Layout) -> bool { l.align() == 1 && l.size() != 0 && SIZES.iter().any(|s| s.load(Relaxed) == l.size()) }
fn change(from: usize, to: usize) -> bool { AT.iter().any(|a| a.compare_exchange(from, to, Relaxed, Relaxed).is_ok()) }
fn high() {
    let live = LIVE.load(Relaxed);
    HIGH.fetch_max(live, Relaxed);
    ALL.fetch_max(live + LINEAR.load(Relaxed), Relaxed);
}
fn add(n: usize) { LIVE.fetch_add(n, Relaxed); ROUNDED.fetch_add(n.next_multiple_of(16), Relaxed); high(); }
fn sub(n: usize) { LIVE.fetch_sub(n, Relaxed); ROUNDED.fetch_sub(n.next_multiple_of(16), Relaxed); }

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { add(l.size()); unsafe { System.alloc(l) } }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if linear(l) && change(0, p as usize) { LINEAR.fetch_add(l.size(), Relaxed); high(); } else { add(l.size()); }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if change(p as usize, 0) { LINEAR.fetch_sub(l.size(), Relaxed); } else { sub(l.size()); }
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { if change(p as usize, 0) { LINEAR.fetch_sub(l.size(), Relaxed); add(l.size()); } add(n); sub(l.size()); unsafe { System.realloc(p, l, n) } }
}

/// Live bytes, their peak, linear memory, the peak of the sum, and live bytes with each block rounded up to 16 B.
#[derive(Clone, Copy, Debug)]
pub struct Reading { pub live: i64, pub peak: i64, pub linear: i64, pub all: i64, pub rounded: i64 }

/// Sizes of the linear memories from here on. All old ones must be gone.
pub fn linear_sizes(sizes: &[usize]) {
    assert!(LINEAR.load(Relaxed) == 0 && sizes.len() <= SIZES.len());
    for (k, s) in SIZES.iter().enumerate() { s.store(sizes.get(k).copied().unwrap_or(0), Relaxed); }
}
pub fn now() -> Reading {
    let read = |x: &AtomicUsize| x.load(Relaxed) as i64;
    Reading { live: read(&LIVE), peak: read(&HIGH), linear: read(&LINEAR), all: read(&ALL), rounded: read(&ROUNDED) }
}
/// Starts a new peak at the present bytes.
pub fn begin() -> Reading {
    HIGH.store(LIVE.load(Relaxed), Relaxed);
    ALL.store(LIVE.load(Relaxed) + LINEAR.load(Relaxed), Relaxed);
    now()
}
impl Reading {
    pub fn since(self, b: Reading) -> Reading {
        Reading { live: self.live - b.live, peak: self.peak - b.live, linear: self.linear - b.linear,
                  all: self.all - b.live - b.linear, rounded: self.rounded - b.rounded }
    }
}
