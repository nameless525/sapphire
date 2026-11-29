//! Workers started with no hooks keep the class a plain thread starts with: what an app that gives the pools
//! none has, and the sandbox's `--worker-class off` (M6 J3). The pools are the process's, so this is a test
//! binary of its own.

use bevy_tasks::block_on;
use sapphire_jobs::JobConfig;
use sapphire_platform::{WorkerClasses, thread_class, worker_classes};

#[test]
fn workers_given_no_start_run_as_a_plain_thread() {
    let plain = std::thread::spawn(thread_class).join().unwrap();
    let system = sapphire_jobs::init(JobConfig {
        compute_threads: Some(2),
        async_compute_threads: Some(1),
        warm_up_threads: Some(1),
    });
    for pool in [system.compute_pool(), system.async_compute_pool(), system.warm_up_pool()] {
        assert_eq!(block_on(pool.spawn(async { thread_class() })), plain);
    }
    assert_eq!(worker_classes(), WorkerClasses::default(), "no worker started through the platform");
}
