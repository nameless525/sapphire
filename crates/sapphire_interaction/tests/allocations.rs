//! Once a group is made, its members are in and a frame has gone by, a frame allocates nothing: posing, taking and
//! letting go, waiting, and reading what happened.
//! Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::f32::consts::PI;

use sapphire_contact::Source;
use sapphire_contact_solver::{Scratch, Solution};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_interaction::{Caps, Group, GroupEvent, GroupSize, Groups, Kept, Torn, What, Who, Work};

mod common;
use common::*;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

#[test]
fn nothing_allocates_after_the_first_frame() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.2, -0.5, 0.0)]);
    let (group, members) = stage.together(&[0, 1, 2]);
    let hands = handshake([members[0], members[1]]);
    let shoulder = grip(2, (members[2], "palm_l"), (members[0], "shoulder_top_l"), 0);
    let actors = stage.actors.clone();
    // The third can't be read at first, and so waits.
    let unread = unreadable();
    let Stage { groups, work, .. } = &mut stage;
    let mut frame = |groups: &mut Groups, is_read: bool| {
        let (mut met, mut ended) = (0, 0);
        groups.settle(|_, _| ());
        for group in groups.groups() {
            for (member, actor) in members.iter().zip(&actors) {
                let clip = if actor.who.number == 2 && !is_read { &unread } else { &actor.clip };
                group.pose(*member, actor.root, Some((clip, actor.stands)), TICK);
            }
            group.solve(work);
            assert!(group.drawn(members[0]).is_some() && group.is_drawn_anew());
        }
        groups.close();
        for event in groups.events() {
            met += usize::from(matches!(event.what, What::Met(_)));
            ended += usize::from(matches!(event.what, What::Ended(..)));
        }
        (met, ended)
    };
    frame(groups, false);
    let ((met, ended), counts) = alloc::count_in_scope(|| {
        let mut all = (0, 0);
        for tick in 0..300 {
            match tick {
                0 => groups.want(group, Source::Authored, &[hands, shoulder]).expect("a list"),
                200 => groups.want(group, Source::Authored, &[shoulder]).expect("a list"),
                _ => {}
            }
            let (met, ended) = frame(groups, tick >= 20);
            all = (all.0 + met, all.1 + ended);
        }
        all
    });
    assert_eq!((met, ended), (2, 1), "both were met, and the hands let go");
    assert_eq!(counts.allocations, 0, "a frame allocated");
    // Somebody who leaves may cost one.
    groups.tear(actors[0].who, Torn::Fell);
}

/// What `docs/m7/designs/m7-capacity.md` counts for the largest group of a phone and of a desktop: the solver's part, this
/// crate's lists, and the region that both share with nothing else that lasts, on the tier that has the least.
#[test]
fn the_work_for_a_group_is_as_large_as_planned() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    for (size, solver, lists, region) in
        [(GroupSize::Four, 170_976, 27_520, 232 * 1024), (GroupSize::Six, 212_756, 28_352, 288 * 1024)]
    {
        let (work, used) = alloc::count_in_scope(|| Work::new(size));
        let made = used.bytes as usize;
        // The plan counts what the solver's part has beside its lists too, and not what says where this crate's are.
        let beside = size_of::<Scratch>() + size_of::<Solution>();
        assert_eq!(made + beside, solver + lists, "{size:?}");
        assert!(made + size_of_val(&work) < region, "{size:?}");
    }
}
