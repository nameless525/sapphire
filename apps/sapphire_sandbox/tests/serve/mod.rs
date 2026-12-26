//! Graceful shutdown for offscreen live-link tests on every desktop host.

use std::path::Path;
use std::process::Child;
use std::thread;
use std::time::Duration;

use sapphire_time::Stopwatch;

/// Close the parent pipe so the sandbox finishes its frame and writes any recording.
/// Always reap a stuck process, including when an edit assertion already failed.
pub fn stop(child: &mut Child, log: &Path) {
    drop(child.stdin.take());
    let started = Stopwatch::start();
    let failure = loop {
        if thread::panicking() || started.elapsed() >= Duration::from_secs(60) {
            break "the sandbox did not stop on stdin EOF".to_owned();
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return,
            Ok(Some(status)) => break format!("the sandbox exited with {status}"),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(error) => break format!("cannot wait for the sandbox: {error}"),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    if !thread::panicking() {
        panic!("{failure}\n{}", std::fs::read_to_string(log).unwrap_or_default());
    }
}
