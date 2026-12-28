//! Single-threaded process-wide Rust allocator counters. Requested sizes only.
//! Realloc counts as one request and a net size change. No tracking of internal
//! allocator copies, rounding, fragmentation, native stack, mmap or OS behavior.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static HIGH: AtomicUsize = AtomicUsize::new(0);
static DEALLOCS: AtomicUsize = AtomicUsize::new(0);
static REQUESTS: AtomicUsize = AtomicUsize::new(0);

struct Counter;
#[global_allocator]
static ALLOCATOR: Counter = Counter;

fn record(p: *mut u8, old: usize, new: usize) -> *mut u8 {
    if !p.is_null() {
        REQUESTS.fetch_add(1, Relaxed);
        LIVE.fetch_sub(old, Relaxed);
        let before = LIVE.fetch_add(new, Relaxed);
        HIGH.fetch_max(before.wrapping_add(new), Relaxed);
    }
    p
}

// SAFETY: Forward all allocator calls unchanged to System, never inspect
// contents, and perform allocation-free, non-panicking accounting.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: caller supplies a valid nonzero layout, forwarded unchanged.
        record(unsafe { System.alloc(layout) }, 0, layout.size())
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: same layout contract as alloc, System performs zeroing.
        record(unsafe { System.alloc_zeroed(layout) }, 0, layout.size())
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        // SAFETY: all paths allocate via System, caller supplies the original layout.
        unsafe { System.dealloc(p, layout) };
        DEALLOCS.fetch_add(1, Relaxed);
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        record(
            // SAFETY: System owns p, caller upholds realloc size and layout requirements.
            unsafe { System.realloc(p, layout, new) },
            layout.size(),
            new,
        )
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Reading {
    pub live: usize,
    pub peak: usize,
    pub requests: usize,
    pub deallocs: usize,
}

pub fn sample() -> Reading {
    Reading {
        live: LIVE.load(Relaxed),
        peak: HIGH.load(Relaxed),
        requests: REQUESTS.load(Relaxed),
        deallocs: DEALLOCS.load(Relaxed),
    }
}

pub fn begin() -> Reading {
    HIGH.store(LIVE.load(Relaxed), Relaxed);
    sample()
}

impl Reading {
    pub fn since(self, baseline: Self) -> Self {
        Self {
            live: self.live - baseline.live,
            peak: self.peak - baseline.live,
            requests: self.requests - baseline.requests,
            deallocs: self.deallocs - baseline.deallocs,
        }
    }
}
