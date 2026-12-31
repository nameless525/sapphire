//! Once a group is made and its members are in, a frame allocates nothing: posing, taking and letting go, waiting, leaving,
//! giving way to a blow, and reading what happened.
//! Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::f32::consts::PI;

use sapphire_body::Blow;
use sapphire_contact::Source;
use sapphire_contact_solver::{Scratch, Solution, Start};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_interaction::{Caps, Group, GroupEvent, GroupSize, Groups, Kept, Torn, What, Who, Work};

mod common;
use common::*;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

#[test]
fn no_frame_allocates() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.2, -0.5, 0.0)]);
    stage.groups = Groups::new(7, Caps { responses: 1, ..CAPS });
    let (group, members) = stage.together(&[0, 1, 2]);
    let hands = handshake([members[0], members[1]]);
    let shoulder = grip(2, (members[2], "palm_l"), (members[0], "shoulder_top_l"), 0);
    let actors = stage.actors.clone();
    // The third can't be read at first, and so waits.
    let unread = unreadable();
    let Stage { groups, work, .. } = &mut stage;
    let mut frame = |groups: &mut Groups, is_read: bool| {
        let (mut met, mut ended) = (0, 0);
        groups.settle(TICK, |_, _| ());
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
    let solver = sapphire_physics::dynamics::solver_allocations();
    let ((met, ended), counts) = alloc::count_in_scope(|| {
        let mut all = (0, 0);
        for tick in 0..300 {
            match tick {
                0 => groups.want(group, Source::Authored, &[hands, shoulder]).expect("a list"),
                200 => groups.want(group, Source::Authored, &[shoulder]).expect("a list"),
                // Two at once, and again once they're home.
                50 | 150 => {
                    let blow = Blow { velocity: sapphire_math::Vec3::X * 3.0, ..Blow::default() };
                    assert!(actors[..2].iter().all(|actor| groups.strike(actor.who, blow)));
                }
                _ => {}
            }
            let (met, ended) = frame(groups, tick >= 20);
            all = (all.0 + met, all.1 + ended);
        }
        groups.tear(actors[0].who, Torn::Fell);
        groups.settle(TICK, |_, _| ());
        all
    });
    assert_eq!((met, ended), (2, 1), "both were met, and the hands let go");
    assert_eq!(counts.allocations, 0, "a frame allocated");
    assert_eq!(sapphire_physics::dynamics::solver_allocations(), solver, "and so did the solver of blows");
}

/// What `docs/m7/designs/m7-capacity.md` counts for the largest group of a phone and of a desktop: the solver's part, this
/// crate's lists, and the region that both share with nothing else that lasts, on the tier that has the least. What deciding
/// the ticks takes lies elsewhere, and is as much on every tier.
#[test]
fn the_work_for_a_group_is_as_large_as_planned() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    // The next rows, what's wanted of each source, and what's left out.
    let deciding = 78_720;
    for (size, solver, lists, region) in
        [(GroupSize::Four, 165_600, 27_720, 232 * 1024), (GroupSize::Six, 206_028, 28_552, 288 * 1024)]
    {
        let (work, used) = alloc::count_in_scope(|| Work::new(size));
        let made = used.bytes as usize;
        // The plan counts what the solver's part has beside its lists too, and not what says where this crate's are.
        let beside = size_of::<Scratch>() + size_of::<Solution>();
        assert_eq!(made + beside, solver + lists + deciding, "{size:?}");
        assert!(made - deciding + size_of_val(&work) < region, "{size:?}");
    }
}

/// What the same page says a group keeps between two frames, on every tier: its members' starts of 1,008 bytes, their poses
/// without a push and with one, and what's wanted, in force and noted.
#[test]
fn a_group_keeps_as_much_as_planned() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    assert_eq!(size_of::<Start>(), 1008);
    for size in [GroupSize::Four, GroupSize::Six] {
        let mut groups = Groups::new(1, Caps { groups: 1, all_members: 6, size, responses: 0 });
        let (_, used) = alloc::count_in_scope(|| groups.create_group().expect("a place"));
        let made = used.bytes as usize + size_of::<Group>();
        assert_eq!(made, 152_624, "{size:?}");
    }
}
