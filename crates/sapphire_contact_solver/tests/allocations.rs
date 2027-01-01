//! A solve allocates nothing, whatever it's asked, once its room is made.
//! Installs `CountingAllocator` as this test binary's global allocator.

#![expect(clippy::print_stderr, reason = "how much room each group takes is the figure owed")]

use std::alloc::System;

use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};

mod common;
use common::*;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

#[test]
fn a_solve_allocates_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let cases = cases();
    let tight = Room {
        members: 8,
        goals: 46,
        rows: 150,
        numbers: 3000,
        obstacles: 2,
        pairs: 400,
        work: Room::SIX.work,
    };
    for room in [Room::EIGHT, tight] {
        let (mut scratch, mut out) = (Scratch::new(room), Solution::new(room));
        for (name, _, scene) in &cases {
            for iterations in [8, 200] {
                scene.problem(iterations, |problem| {
                    let (report, made) = alloc::count_in_scope(|| solve(problem, &mut scratch, &mut out));
                    assert_eq!(made.allocations, 0, "{name}: {report:?}");
                    assert!(report.is_ok(), "{name}: {report:?}");
                });
            }
        }
    }
}

#[test]
fn a_tick_that_goes_on_allocates_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut bench = Bench::new();
    for (name, iterations, scene) in cases() {
        let mut now = scene.clone();
        for tick in 0..4 {
            now = Scene { starts: now.starts, ..playing(&scene, tick) };
            let mut starts = now.starts.clone();
            starts.resize(now.targets.len(), None);
            now.problem(iterations, |problem| {
                let (report, made) = alloc::count_in_scope(|| {
                    let report = solve(problem, &mut bench.scratch, &mut bench.out);
                    for (member, start) in starts.iter_mut().enumerate() {
                        *start = Some(bench.scratch.start(member));
                    }
                    report
                });
                assert_eq!(made.allocations, 0, "{name}: {report:?}");
            });
            now.starts = starts;
        }
    }
    let start = size_of::<Start>();
    eprintln!("a start: {start} bytes");
    assert!(start <= 1024, "a start is {start} bytes");
}

/// A group that shrinks may move to a smaller room, with starts that were made in the larger.
#[test]
fn a_start_from_a_larger_room_allocates_nothing() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut scene = heap(&mut Dice(3), 3, 0.2, 0.3);
    Bench::new().tick(&mut scene, 4);
    scene.goals.clear();
    let small =
        Room { members: 3, goals: 1, rows: 4, numbers: 100, obstacles: 1, pairs: 300, work: Room::SIX.work };
    let (mut scratch, mut out) = (Scratch::new(small), Solution::new(small));
    scene.problem(4, |problem| {
        let (report, made) = alloc::count_in_scope(|| solve(problem, &mut scratch, &mut out));
        assert!(report.is_ok(), "{report:?}");
        assert_eq!(made.allocations, 0, "{report:?}");
    });
}

/// As full as a room gets: each contact more that still fits, up to the first that doesn't.
#[test]
fn a_full_room_allocates_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    for room in [Room::FOUR, Room::SIX, Room::EIGHT] {
        let (mut scratch, mut out) = (Scratch::new(room), Solution::new(room));
        for count in 0..=40 {
            many_faced(count).problem(8, |problem| {
                let (report, made) = alloc::count_in_scope(|| solve(problem, &mut scratch, &mut out));
                assert_eq!(made.allocations, 0, "{count}: {report:?}");
            });
        }
    }
}

/// The room for eight is 222 KiB, the one for six 171 and the one for four 125, the answer's in it. The first ones were
/// smaller by 26, 34 and 6 KiB, and left out limits and pairs of close groups that people can stand in.
#[test]
fn a_room_is_as_small_as_was_planned() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    for (room, most) in [(Room::EIGHT, 223), (Room::SIX, 172), (Room::FOUR, 126)] {
        let (_made, used) = alloc::count_in_scope(|| (Scratch::new(room), Solution::new(room)));
        eprintln!("{} members: {} KiB", room.members, used.bytes.div_ceil(1024));
        assert!(used.bytes <= most * 1024, "{} members: {} bytes", room.members, used.bytes);
    }
    let two_have_left = [Room { members: 6, ..Room::FOUR }, Room { members: 8, goals: 120, ..Room::SIX }];
    let odd = Room { members: 3, goals: 7, rows: 31, numbers: 211, obstacles: 5, pairs: 13, work: 1 };
    for room in [Room::EIGHT, Room::SIX, Room::FOUR, odd].into_iter().chain(two_have_left) {
        let (_made, used) = alloc::count_in_scope(|| (Scratch::new(room), Solution::new(room)));
        let own = size_of::<Scratch>() + size_of::<Solution>();
        assert_eq!(room.bytes(), own + used.bytes as usize, "{room:?}");
    }
    let place = Room { members: 5, ..Room::FOUR }.bytes() - Room::FOUR.bytes();
    let goal = Room { goals: 41, ..Room::FOUR }.bytes() - Room::FOUR.bytes();
    assert!(place <= 11_470 && goal <= 224, "a place costs {place} bytes and a goal {goal}");
}
