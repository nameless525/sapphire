//! Once a response is made, no tick allocates: blows, bodies that come and go, hands that take hold and let go, hitstop, a cut,
//! and reading what's drawn.
//! Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::sync::Arc;

use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};

mod common;
use common::*;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

#[test]
fn nothing_allocates_after_new() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    // What the test itself needs is made before.
    let swing: Arc<[Pose]> = (0..60).map(|tick| swinging(1.0, 1.0, tick as f32 / 60.0)).collect();
    let clip = |swing: Arc<[Pose]>| move |seconds: f32| swing[(seconds * 60.0).round() as usize % 60];
    let actors = (0..4).map(|slot| Actor::new(slot, 1.0, clip(Arc::clone(&swing))));
    let alone = Stage::new(actors.collect());
    // Six of whom five hold the one in the middle.
    let held = Stage::of(&people::five_hold_one());
    for stage in [alone, held] {
        allocates_nothing(stage);
    }
}

fn allocates_nothing(mut stage: Stage) {
    let ties = stage.ties.clone();
    let mut away = Vec::with_capacity(1);
    stage.ticks.reserve(400);
    stage.offs.reserve(400);
    let solver = sapphire_physics::dynamics::solver_allocations();
    let (_, counts) = alloc::count_in_scope(|| {
        for frame in 0..300_usize {
            if frame % 40 == 10 {
                stage.actors[frame % 3].blow = Some(blow(frame % 3, frame % 2));
            }
            stage.actors[1].is_frozen = frame % 50 < 8;
            if frame % 40 == 14 {
                stage.ties.truncate(2);
            }
            if frame % 40 == 20 {
                stage.ties.clear();
                stage.ties.extend_from_slice(&ties);
            }
            // The last one is off and back while the others recoil.
            if frame % 80 == 16 {
                away.extend(stage.actors.pop());
            }
            if frame % 80 == 22 {
                stage.actors.extend(away.pop());
            }
            if frame == 130 {
                stage.clock = stage.clock.cut().expect("a number");
            }
            stage.frame(TICK);
        }
    });
    assert_eq!(counts.allocations, 0, "a tick allocated");
    assert_eq!(sapphire_physics::dynamics::solver_allocations(), solver, "and so did Jolt");
}
