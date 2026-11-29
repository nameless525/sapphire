//! `init` configures process-global pools, so it gets its own test binary with one test.

use bevy_tasks::{AsyncComputeTaskPool, ComputeTaskPool, TaskPool, block_on};
use sapphire_jobs::{JobConfig, ThreadStarts};
use sapphire_platform::{WorkerKind, start_worker, thread_class, worker_classes};

fn worker_name(pool: &TaskPool) -> String {
    // A detached `spawn` runs only on the pool's own threads, never on the caller.
    block_on(pool.spawn(async { std::thread::current().name().map(str::to_owned) }))
        .expect("pool threads are named")
}

#[test]
fn init_configures_once_and_then_returns_the_same_system() {
    let config =
        JobConfig { compute_threads: Some(3), async_compute_threads: Some(2), warm_up_threads: None };
    // As the apps start them (M6 J3).
    let starts = ThreadStarts {
        compute: Some(|| start_worker(WorkerKind::Frame)),
        async_compute: Some(|| start_worker(WorkerKind::Io)),
        warm_up: Some(|| start_worker(WorkerKind::Compile)),
    };
    let first = sapphire_jobs::init_with_starts(config, starts);
    assert_eq!(first.config(), config);
    assert_eq!(first.compute_pool().thread_num(), 3);
    assert_eq!(first.async_compute_pool().thread_num(), 2);

    // Every worker ran its pool's hook once before `init` returned.
    let started = worker_classes();
    let kinds = [
        (first.compute_pool(), WorkerKind::Frame),
        (first.async_compute_pool(), WorkerKind::Io),
        (first.warm_up_pool(), WorkerKind::Compile),
    ];
    for (pool, kind) in kinds {
        assert_eq!(started.of(kind).0 as usize, pool.thread_num(), "{kind:?}'s workers started: {started}");
    }
    // A job on each pool runs at its kind's class where the OS has classes (macOS and iOS); elsewhere none
    // takes.
    for (pool, kind) in kinds {
        match block_on(pool.spawn(async { thread_class() })) {
            Some(class) => {
                assert_eq!(class, kind.class(), "{kind:?}");
                assert_eq!(started.of(kind).1, started.of(kind).0, "{kind:?}: {started}");
            }
            None => assert_eq!(started.of(kind).1, 0, "{kind:?}: {started}"),
        }
    }

    // The engine pools are bevy's globals, which bevy_ecs will use too.
    assert!(std::ptr::eq(first.compute_pool(), &**ComputeTaskPool::get()));
    assert!(std::ptr::eq(first.async_compute_pool(), &**AsyncComputeTaskPool::get()));
    assert!(worker_name(first.compute_pool()).starts_with("sapphire-worker ("));
    assert!(worker_name(first.async_compute_pool()).starts_with("sapphire-async ("));
    // The warm-up pool is sized like the compute pool, and is none of bevy's.
    assert_eq!(first.warm_up_pool().thread_num(), 3);
    assert!(worker_name(first.warm_up_pool()).starts_with("sapphire-warm-up ("));

    // A second init with another config returns the running system unchanged, its workers started once.
    let second = sapphire_jobs::init_with_starts(
        JobConfig { compute_threads: Some(7), async_compute_threads: None, warm_up_threads: None },
        starts,
    );
    assert!(std::ptr::eq(first, second));
    assert_eq!(second.config(), config);
    assert_eq!(second.compute_pool().thread_num(), 3);
    assert!(std::ptr::eq(first, sapphire_jobs::system()));
    assert_eq!(worker_classes(), started);

    // And the job APIs run on it.
    let (a, b) = sapphire_jobs::join(|| 1, || 2);
    assert_eq!(a + b, 3);
}
