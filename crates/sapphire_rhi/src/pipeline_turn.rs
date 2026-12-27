//! The turn at a pipeline, where the device's driver makes broken ones when several threads create them at once
//! ([`GpuCaps::one_pipeline_at_a_time`]).
//!
//! Turns go first come, first served. A mutex would let the thread that ends a turn take the next one too, and a
//! frame that builds a pipeline, or the save an app makes as it leaves the screen, could then wait for a whole
//! load; here it waits for one creation per thread that asked before it.
//!
//! **Order of locks.** A turn comes before any other lock a creation may take, so nothing asks for one while it
//! holds such a lock: a creation can lose the device, whose handler takes the pipeline cache's key. No thread asks
//! for a second turn while it has one.

use std::sync::{Condvar, Mutex, PoisonError};

use crate::GpuCaps;

/// The process's turns, not a device's, since the driver is the process's.
static TURNS: Turns = Turns { line: Mutex::new(Line { given: 0, ended: 0 }), ended: Condvar::new() };

struct Turns {
    line: Mutex<Line>,
    /// Wakes whoever waits as a turn ends: a thread a core at most, so all of them.
    ended: Condvar,
}

struct Line {
    /// Turns asked for so far. Each is the number of turns asked for before it.
    given: u64,
    /// Turns that have ended.
    ended: u64,
}

/// A turn at the driver's pipelines, over once it drops ([`GpuCaps::pipeline_turn`]).
#[derive(Debug)]
#[must_use = "the turn is over once this drops"]
pub struct PipelineTurn(());

impl PipelineTurn {
    /// Waits for this thread's turn, whatever the device.
    pub fn wait() -> Self {
        let mut line = TURNS.line.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = line.given;
        line.given += 1;
        drop(TURNS.ended.wait_while(line, |line| line.ended != turn).unwrap_or_else(PoisonError::into_inner));
        Self(())
    }
}

impl Drop for PipelineTurn {
    fn drop(&mut self) {
        TURNS.line.lock().unwrap_or_else(PoisonError::into_inner).ended += 1;
        TURNS.ended.notify_all();
    }
}

impl GpuCaps {
    /// Waits for this thread's turn at the driver's pipelines, where it can't have two threads at them: held while
    /// one is created, and while the pipeline cache's bytes are read. `None`, at once, on every other device.
    pub fn pipeline_turn(&self) -> Option<PipelineTurn> {
        self.one_pipeline_at_a_time.then(PipelineTurn::wait)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use super::*;

    /// Threads get their turns in the order they asked, one at a time, and a turn that ends in a panic is over.
    #[test]
    fn turns_come_in_the_order_they_were_asked_for() {
        let order = Mutex::new(Vec::new());
        let asked = || TURNS.line.lock().unwrap().given;
        let first = PipelineTurn::wait();
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (order, before) = (&order, asked());
                scope.spawn(move || {
                    let _turn = PipelineTurn::wait();
                    order.lock().unwrap().push(thread);
                    // Long enough for one that didn't wait to come in between.
                    std::thread::sleep(Duration::from_millis(5));
                    order.lock().unwrap().push(thread);
                });
                while asked() == before {
                    std::thread::yield_now();
                }
            }
            assert!(order.lock().unwrap().is_empty(), "the first turn isn't over");
            drop(first);
        });
        assert_eq!(order.into_inner().unwrap(), [0, 0, 1, 1, 2, 2, 3, 3]);

        let panicked = std::panic::catch_unwind(|| {
            let _turn = PipelineTurn::wait();
            panic!("a creation that failed");
        });
        assert!(panicked.is_err());
        drop(PipelineTurn::wait());
    }
}
