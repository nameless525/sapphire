//! A panic, a task's or the scope closure's or `join`'s `a`, surfaces only once every task has finished (M6 Z1d):
//! none outlives the frame it borrows from, which the counter on that frame shows. On a pool of one worker, as CI's
//! runners have, with the calling thread running tasks too as it waits. The pools are the process's, so this is a
//! test binary of its own.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use sapphire_jobs::{JobConfig, join, scope, scope_each};

#[test]
fn a_panic_surfaces_once_every_task_has_finished_on_one_worker() {
    let system = sapphire_jobs::init(JobConfig { compute_threads: Some(1), ..JobConfig::default() });
    assert_eq!(system.compute_pool().thread_num(), 1);
    let slow = |finished: &AtomicU32| {
        std::thread::sleep(Duration::from_millis(30));
        finished.fetch_add(1, Ordering::SeqCst);
    };
    let message = |payload: Box<dyn Any + Send>| *payload.downcast::<&str>().expect("a message");
    // A task's.
    let finished = AtomicU32::new(0);
    let raised = catch_unwind(AssertUnwindSafe(|| {
        scope::<_, ()>(|s| {
            s.spawn(|| panic!("a task's"));
            for _ in 0..8 {
                s.spawn(|| slow(&finished));
            }
        });
    }));
    assert_eq!(finished.load(Ordering::SeqCst), 8, "every other task finished first");
    assert_eq!(message(raised.expect_err("re-raised")), "a task's");
    // A task's, where tasks return nothing, and where they return what they made.
    let finished = AtomicU32::new(0);
    let raised = catch_unwind(AssertUnwindSafe(|| {
        scope_each(|s| {
            s.spawn(|| panic!("a task's"));
            for _ in 0..8 {
                s.spawn(|| slow(&finished));
            }
        });
    }));
    assert_eq!(finished.load(Ordering::SeqCst), 8, "every other task finished first");
    assert_eq!(message(raised.expect_err("re-raised")), "a task's");
    let finished = AtomicU32::new(0);
    let raised = catch_unwind(AssertUnwindSafe(|| {
        scope(|s| {
            s.spawn(|| -> Vec<u8> { panic!("a task's") });
            for _ in 0..8 {
                s.spawn(|| {
                    slow(&finished);
                    vec![1]
                });
            }
        })
    }));
    assert_eq!(finished.load(Ordering::SeqCst), 8, "every other task finished first");
    assert_eq!(message(raised.expect_err("re-raised")), "a task's");
    // The scope closure's, after it spawned.
    let finished = AtomicU32::new(0);
    let raised = catch_unwind(AssertUnwindSafe(|| {
        scope::<_, ()>(|s| {
            for _ in 0..8 {
                s.spawn(|| slow(&finished));
            }
            panic!("the closure's");
        });
    }));
    assert_eq!(finished.load(Ordering::SeqCst), 8, "every task finished first");
    assert_eq!(message(raised.expect_err("re-raised")), "the closure's");
    // `join`'s `a`, with `b` still running.
    let finished = AtomicU32::new(0);
    let raised = catch_unwind(AssertUnwindSafe(|| join(|| panic!("a's"), || slow(&finished))));
    assert_eq!(finished.load(Ordering::SeqCst), 1, "`b` finished first");
    assert_eq!(message(raised.expect_err("re-raised")), "a's");
}
