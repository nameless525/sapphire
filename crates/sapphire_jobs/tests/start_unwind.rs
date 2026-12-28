//! Worker initialization is global, so exercise the failed scheduling hints in a separate process.

#![cfg(panic = "unwind")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use sapphire_jobs::{JobConfig, ThreadStarts, init_with_starts};

static CALLS: AtomicUsize = AtomicUsize::new(0);

fn failed_hint() {
    CALLS.fetch_add(1, Ordering::Relaxed);
    panic!("unavailable scheduling hint");
}

#[test]
fn a_panicking_start_hook_leaves_each_worker_running() {
    let config =
        JobConfig { compute_threads: Some(1), async_compute_threads: Some(1), warm_up_threads: Some(1) };
    let starts = ThreadStarts {
        compute: Some(failed_hint),
        async_compute: Some(failed_hint),
        warm_up: Some(failed_hint),
    };
    let system = init_with_starts(config, starts);
    assert!(std::ptr::eq(system, init_with_starts(config, starts)));
    assert_eq!(CALLS.load(Ordering::Relaxed), 3);
    for pool in [system.compute_pool(), system.async_compute_pool(), system.warm_up_pool()] {
        let (tx, rx) = mpsc::channel();
        pool.spawn(async move { tx.send(()).expect("waiting") }).detach();
        rx.recv_timeout(Duration::from_secs(5)).expect("a worker ran the task");
    }
}
