//! Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::hint::black_box;
use std::sync::Mutex;

use std::sync::atomic::{AtomicBool, Ordering};

use sapphire_core::alloc::{self, AllocScope, CountingAllocator, PER_THREAD_COUNTS};

// These two scenarios observe/reset process-wide counters, unlike AllocScope.
static PROCESS_STATS: Mutex<()> = Mutex::new(());

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

#[test]
fn is_installed() {
    assert!(alloc::is_installed());
}

#[test]
fn counts_allocations_on_this_thread() {
    // Elsewhere the counts are the whole process's, the other tests' allocations included.
    if !PER_THREAD_COUNTS {
        return;
    }
    let (vec, counts) = alloc::count_in_scope(|| black_box(Vec::<u8>::with_capacity(100)));
    assert_eq!(counts.allocations, 1);
    assert_eq!(counts.bytes, 100);
    drop(vec);

    let (_, counts) = alloc::count_in_scope(|| black_box(black_box(2) + black_box(3)));
    assert_eq!(counts.allocations, 0);
    assert_eq!(counts.bytes, 0);
}

#[test]
fn growth_counts_reallocations() {
    let mut vec = Vec::<u64>::with_capacity(1);
    let scope = AllocScope::begin();
    for i in 0..1000 {
        vec.push(black_box(i));
    }
    let counts = scope.counts();
    assert!(counts.allocations >= 5, "{counts:?}");
    assert!(counts.bytes >= 1000 * 8, "{counts:?}");
}

#[test]
fn other_threads_are_not_counted() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let go = AtomicBool::new(false);
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        // Spawn before the scope begins: spawning itself allocates on this thread.
        let worker = s.spawn(|| {
            while !go.load(Ordering::Acquire) {
                std::hint::spin_loop();
            }
            let vec = black_box(vec![0u8; 4096]);
            done.store(true, Ordering::Release);
            vec.len()
        });
        let scope = AllocScope::begin();
        go.store(true, Ordering::Release);
        while !done.load(Ordering::Acquire) {
            std::hint::spin_loop();
        }
        assert_eq!(scope.counts().allocations, 0);
        assert_eq!(worker.join().expect("worker"), 4096);
    });
}

#[test]
fn process_stats_add_up_across_threads() {
    let _guard = PROCESS_STATS.lock().expect("process stats test guard");
    // Each thread counts on a shard of its own, so this frees on another shard than it allocated.
    const SIZE: usize = 1 << 24;
    let before = alloc::stats();
    let block = black_box(vec![0u8; SIZE]);
    let during = alloc::stats();
    std::thread::spawn(move || drop(block)).join().expect("thread");
    let after = alloc::stats();
    // Other tests allocate concurrently, but nowhere near this.
    assert!(during.live_bytes >= before.live_bytes + SIZE / 2, "{before:?} {during:?}");
    assert!(after.live_bytes + SIZE / 2 <= during.live_bytes, "{during:?} {after:?}");
    assert!(after.total_bytes >= during.total_bytes, "{during:?} {after:?}");
}

#[test]
fn process_stats_track_live_and_peak() {
    let _guard = PROCESS_STATS.lock().expect("process stats test guard");
    let before = alloc::stats();
    let block = black_box(vec![0u8; 1 << 20]);
    let during = alloc::stats();
    assert!(during.total_allocations > before.total_allocations);
    assert!(during.total_bytes >= before.total_bytes + (1 << 20));
    assert!(during.peak_live_bytes >= 1 << 20);
    drop(block);
    assert!(alloc::stats().peak_live_bytes >= 1 << 20, "the peak remembers the block");
    alloc::reset_peak();
    // Other tests allocate concurrently, but nowhere near the megabyte just freed.
    assert!(alloc::stats().peak_live_bytes < during.peak_live_bytes);
}
