//! Once a group is made and its members are in, a frame allocates nothing: posing, taking and letting go, waiting, leaving,
//! giving way to a blow, being told what stands around, and reading what happened and what was done.
//! Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::f32::consts::PI;
use std::sync::Arc;

use sapphire_body::{Blow, Frame};
use sapphire_contact::Source;
use sapphire_contact_solver::{Scratch, Solution, Start};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_interaction::{
    Caps, Group, GroupCounts, GroupEvent, GroupSize, Groups, Hold, HoldContact, HoldEvent, HoldKey, HoldNews,
    Kept, NoHold, Obstacle, Solid, Torn, What, Who, Work,
};
use sapphire_math::{Quat, Vec3};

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
    let shoulder = grip((2, "palm_l"), (0, "shoulder_top_l"), 0);
    let holds = [shoulder, handshake()].map(|contact| stage.hold(&[contact]));
    // The last wants a hand of each, so that it has to wait and comes back.
    let waits = stage.hold_by(Source::Automatic, &[grip((0, "palm_r"), (1, "sternum"), 0)]).expect("a hold");
    let actors = stage.actors.clone();
    // The third can't be read at first, and so waits.
    let unread = unreadable();
    let Stage { groups, work, .. } = &mut stage;
    // A full list, which is another in every frame.
    let mut around = [Obstacle {
        shape: Solid::Capsule { half: 1.0, radius: 0.1 },
        at: Frame { translation: Vec3::new(-1.0, 1.0, 0.0), rotation: Quat::IDENTITY },
        key: 0,
    }; GroupSize::MOST_AROUND];
    (0..).zip(&mut around).for_each(|(key, post)| post.key = key);
    let mut frame = |groups: &mut Groups, is_read: bool| {
        let (mut begun, mut opened) = (0, 0);
        around[3].at.translation.z += 0.001;
        groups.settle(TICK, |_, _| ());
        for group in groups.groups() {
            for actor in &actors {
                let (member, _) = group.members().find(|(_, who)| *who == actor.who).expect("they're in");
                let clip = if actor.who.number == 2 && !is_read { &unread } else { &actor.clip };
                group.pose(member, actor.root, Some((clip, actor.stands)), TICK);
            }
            group.stand_among(&around);
            group.solve(work);
            let (first, _) = group.members().next().expect("somebody");
            assert!(group.drawn(first).is_some() && group.is_drawn_anew());
        }
        let counts = groups.take_counts([&mut *work]);
        assert!(
            counts.ticks == 1
                && counts.obstacles == around.len() as u32
                && counts.ticks_without_room + counts.ticks_refused == 0
        );
        groups.close();
        for event in groups.hold_events() {
            begun += usize::from(event.what == HoldNews::Begun);
            opened += usize::from(event.what == HoldNews::Opened);
        }
        (begun, opened)
    };
    let solver = sapphire_physics::dynamics::solver_allocations();
    let ((begun, opened), counts) = alloc::count_in_scope(|| {
        let mut all = (0, 0);
        for tick in 0..300 {
            // Two at once, and again once they're home.
            if tick == 50 || tick == 150 {
                let blow = Blow { velocity: Vec3::X * 3.0, ..Blow::default() };
                assert!(actors[..2].iter().all(|actor| groups.strike(actor.who, blow)));
            }
            if tick == 100 {
                assert!(groups.let_go(holds[1]));
            }
            let (begun, opened) = frame(groups, tick >= 20);
            all = (all.0 + begun, all.1 + opened);
        }
        groups.tear(actors[0].who, Torn::Fell);
        groups.settle(TICK, |_, _| ());
        all
    });
    assert!(!stage.groups.let_go(waits), "it ended with the first of its people");
    assert_eq!((begun, opened), (3, 0), "all were held, and the last once the hands had let go");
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
    // The next rows, what's asked for of each source and kept for others, and what's left out.
    let deciding = 87_552;
    for (size, solver, lists, region) in
        [(GroupSize::Four, 167_660, 27_520, 232 * 1024), (GroupSize::Six, 210_148, 28_352, 288 * 1024)]
    {
        let (work, used) = alloc::count_in_scope(|| Work::new(size));
        let made = used.bytes as usize;
        // The plan counts what the solver's part has beside its lists too, and not what says where this crate's are.
        let beside = size_of::<Scratch>() + size_of::<Solution>();
        assert_eq!(made + beside, solver + lists + deciding, "{size:?}");
        assert!(made - deciding + size_of_val(&work) < region, "{size:?}");
    }
}

/// What the same page says a group keeps between two frames at most: its members' starts of 1,008 bytes, their poses
/// without a push and with one, what's in force and noted, what stands around, and as many holds as it takes, of all its
/// members and with a contact each.
#[test]
fn a_group_keeps_as_much_as_planned() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    assert_eq!(size_of::<Start>(), 1008);
    let body = Arc::new(people::person(1.0));
    for (size, keeps) in [(GroupSize::Four, 157_240), (GroupSize::Six, 158_776)] {
        let everybody: Vec<_> = (0..size.members() as u64).map(|number| (who(number), &body)).collect();
        let hold = Hold::new(everybody.len(), vec![handshake()]).expect("a hold");
        let mut groups = Groups::new(1, Caps { groups: 1, all_members: 6, size, responses: 0 });
        let (holds, used) = alloc::count_in_scope(|| {
            (0..1000).take_while(|_| groups.hold(&hold, &everybody, Source::Authored).is_ok()).count()
        });
        assert_eq!((holds, used.bytes as usize + size_of::<Group>()), (96, keeps), "{size:?}");
    }
}
