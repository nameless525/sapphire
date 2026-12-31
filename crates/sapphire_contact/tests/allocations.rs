//! A group decides its ticks without allocating once it's made: accepting, refusing, letting go and starting
//! over, with every list as full as it gets.
//! Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;

use sapphire_body::{AnchorId, EffectorMap};
use sapphire_contact::{
    Batch, Contact, ContactEnd, ContactFlags, ContactId, ContactKind, ContactLoad, ContactSet, ContactSpec,
    Draft, Endpoint, GroupClock, GroupKey, LeftOut, MemberKey, Motion, ProbeDir, Request, SupportMode,
    loaded_supports,
};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

const GROUP: GroupKey = GroupKey { run: 1, slot: 0, generation: 1 };

fn member(slot: u16) -> MemberKey {
    MemberKey::new(slot as u8, 1).expect("a slot")
}

/// Support number `place` of 96, twelve to a member, by a part of its own.
fn support(place: u16, number: u16, generation: u32, reach: f32) -> Request {
    let anchor = AnchorId::new((place % 12) as u8 + 10).expect("an anchor");
    let spec = ContactSpec {
        id: ContactId::new(number).expect("a number"),
        generation,
        a: ContactEnd::Anchor { member: member(place / 12), anchor },
        b: ContactEnd::World { dir: ProbeDir::Down, reach },
        kind: ContactKind::Support,
        effector_end: Some(Endpoint::A),
        support_modes: [SupportMode::Grounded, SupportMode::Free],
        gap: 0.0,
        tolerance: 0.01,
        slide: 0.0,
        weight: ContactLoad::FULL,
        priority: (place % 3) as u8,
        flags: ContactFlags::LOAD_BEARING,
        breaks: None,
    };
    Request {
        contact: Contact::new(spec).expect("a contact"),
        motion: Motion::Ramp { ticks: 9 },
        let_go_ticks: 9,
        make_way_ticks: 9,
    }
}

#[test]
fn a_group_allocates_only_when_it_is_made() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let body = EffectorMap::new(&[]).expect("a body");
    let mut clock = GroupClock::start(GROUP);
    let mut set = ContactSet::new(clock);
    let mut draft = Draft::new();
    // Twenty ticks each: 96 contacts from the game, and as many from the scene and the engine that want the same
    // places and lose them. The next round's numbers are new. Every other one takes over what's in force, and
    // the rest reach further, so what's in force lets go first.
    let rounds: Vec<[Vec<Request>; 3]> = (0..12)
        .map(|round: u16| {
            let list = |source: u16| {
                let first = 96 * ((source + round) % 5);
                let reach = f32::from(1 + round / 2);
                (0..96).rev().map(|place| support(place, first + place, u32::from(round), reach)).collect()
            };
            [0, 1, 2].map(list)
        })
        .collect();

    let ((loaded, full, waited), counts) = alloc::count_in_scope(|| {
        for slot in 0..8 {
            set.bind_member(member(slot), body.clone()).expect("a free place");
        }
        let (mut loaded, mut full, mut waited) = (0, 0, 0);
        for round in &rounds {
            let batch = Batch { runtime: &round[0], authored: &round[1], automatic: &round[2] };
            for _ in 0..5 {
                let interval = clock.advance(&[2 * u64::from(GroupClock::SUBTICKS); 3]).expect("four ticks");
                for tick in interval.ticks() {
                    drop(set.propose(tick, &batch, &mut draft).expect("taken"));
                    let proposal = set.propose(tick, &batch, &mut draft).expect("taken");
                    full += usize::from(proposal.rows().len() == 96);
                    waited += proposal.left_out().iter().filter(|(_, why)| *why == LeftOut::Waiting).count();
                    proposal.commit();
                    loaded += loaded_supports(set.rows(), member(0), |_| true);
                }
                clock = interval.end();
            }
            set.release(set.rows()[0].key(), 3).expect("in force");
            set.end(set.rows()[95].key()).expect("in force");
        }
        for slot in 0..8 {
            set.unbind_member(member(slot)).expect("a member");
        }
        (loaded, full, waited)
    });
    assert!(loaded > 0 && full > 0 && waited > 0, "{loaded} loaded, {full} full, {waited} waited");
    assert_eq!(counts.allocations, 0, "deciding a tick allocated");
}
