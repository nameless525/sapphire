//! What the state checksum sees of hit queries: every field of everything they keep.

use sapphire_core::Name;
use sapphire_math::Vec3;
use sapphire_moves::{BakedPath, PathSample};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_time::SimDuration;

use super::*;
use crate::props::{PropDesc, PropMaker};
use crate::simulation::{SimConfig, Simulation};
use crate::{ActorTransform, Faction, HurtboxId, OwnerStep, VolumeSweep};

fn actor(raw: u32) -> ActorId {
    ActorId::from_raw(raw).unwrap()
}

/// Gives a world a prop with its middle at `x`, 1 m up, half a metre across, and says whose it is.
fn add_crate(world: &mut PhysicsWorld, x: f32) -> Props {
    let mut props = Props::default();
    let desc = PropDesc::new(Shape::Box { half_extents: Vec3::splat(0.25) }, Vec3::new(x, 1.0, 0.0), 10.0);
    PropMaker::new(0).add(None, (world, &mut props), None, &desc).unwrap();
    props
}

/// A query holding a record, a stopped volume, an event, a dodged swing and a hit on a prop: its target at x = 1, a
/// dodger at x = 1.5, the prop between them, a wall at x = 2.
fn busy_query() -> HitQuery {
    let wall = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(0.1, 2.0, 2.0) }),
        pose: Pose::at(Vec3::new(2.0, 1.0, 0.0)),
        memberships: Group::World.mask(),
    };
    let mut world = PhysicsWorld::new(vec![wall], 4).unwrap();
    let props = add_crate(&mut world, 1.2);
    let local = PathSample { translation: [1.0, 1.0, 0.0], ..PathSample::IDENTITY };
    let target = HurtboxId::new(actor(2), 1).unwrap();
    target
        .set(&mut world, Some(Shape::Sphere { radius: 0.2 }), ActorTransform::default(), local, Faction::NONE)
        .unwrap();
    let dodging = PathSample { translation: [1.5, 1.0, 0.0], ..PathSample::IDENTITY };
    let volume = Some((Shape::Sphere { radius: 0.2 }, dodging));
    set_dodge_volume(&mut world, actor(3), volume, ActorTransform::default(), Faction::NONE).unwrap();

    let samples = [0.0, 4.0].map(|x| PathSample { translation: [x, 1.0, 0.0], ..PathSample::IDENTITY });
    let path = BakedPath::new(Name::new("blade"), samples.to_vec());
    let root = ActorTransform::default();
    let mut hits = HitQuery::new();
    hits.sweep_excluding(
        (&world, &props),
        &VolumeSweep {
            attacker: actor(1),
            faction: Faction::NONE,
            instance: 7,
            volume: 3,
            group: Name::new("swing"),
            rearm: &[],
            shape: Shape::Sphere { radius: 0.1 },
            path: &path,
            blocked_by: Group::World.mask(),
            dodgeable: true,
            owner: OwnerStep {
                delta: SimDuration::from_ticks(1),
                reading: SimDuration::from_ticks(1),
                root_before: root,
                root_after: root,
            },
            from: SimDuration::ZERO,
            to: SimDuration::from_ticks(1),
        },
        None,
        false,
    );
    hits.finish_step();
    assert_eq!(hits.events.len(), 1);
    assert_eq!(hits.records.entries.len(), 1);
    assert_eq!(hits.stopped.entries.len(), 1);
    assert_eq!(hits.dodged.len(), 1);
    assert_eq!((hits.knocked.entries.len(), hits.prop_hits.len()), (1, 1));
    hits
}

fn state_hash(hits: &HitQuery) -> u64 {
    let mut hasher = StateHasher::new();
    hits.write_canonical(&mut hasher);
    hasher.finish()
}

#[test]
fn every_field_of_a_querys_state_moves_the_hash() {
    let base = state_hash(&busy_query());
    assert_eq!(state_hash(&busy_query()), base, "the same state hashes alike");

    type Edit = fn(&mut HitQuery);
    let edits: &[(&str, Edit)] = &[
        ("a record's attacker", |h| h.records.entries[0].attacker = actor(9)),
        ("a record's instance", |h| h.records.entries[0].instance += 1),
        ("a record's group", |h| h.records.entries[0].key.0 = Name::new("x")),
        ("a record's target", |h| h.records.entries[0].key.1 = actor(9)),
        ("a record's volley", |h| h.records.entries[0].volley += 1),
        ("the record count", |h| h.records.entries.clear()),
        ("a stop's attacker", |h| h.stopped.entries[0].attacker = actor(9)),
        ("a stop's instance", |h| h.stopped.entries[0].instance += 1),
        ("a stop's group", |h| h.stopped.entries[0].key.0 = Name::new("x")),
        ("a stop's path", |h| h.stopped.entries[0].key.1 = Name::new("x")),
        ("a stop's volley", |h| h.stopped.entries[0].volley += 1),
        ("the stop count", |h| h.stopped.entries.clear()),
        ("an event's attacker", |h| h.events[0].attacker = actor(9)),
        ("an event's instance", |h| h.events[0].instance += 1),
        ("an event's target", |h| h.events[0].target = actor(9)),
        ("an event's hurtbox", |h| h.events[0].hurtbox += 1),
        ("an event's group", |h| h.events[0].group = Name::new("x")),
        ("an event's volley", |h| h.events[0].volley += 1),
        ("an event's volume", |h| h.events[0].volume += 1),
        ("an event's point", |h| h.events[0].point.z += 0.25),
        ("an event's normal", |h| h.events[0].normal.y += 0.25),
        ("an event's time", |h| h.events[0].at = SimDuration::from_subticks(1)),
        ("an event's travel", |h| h.events[0].travel += 0.25),
        ("the event count", |h| h.events.clear()),
        ("a contact held over", |h| {
            let event = h.events[0];
            h.contacts.push(event);
        }),
        ("the dodged count", |h| h.dodged.clear()),
        ("a dodger", |h| h.dodged[0].dodger = actor(9)),
        ("a dodged attacker", |h| h.dodged[0].attacker = actor(9)),
        ("a dodged instance", |h| h.dodged[0].instance += 1),
        ("a dodged volley", |h| h.dodged[0].volley += 1),
        ("a dodged group", |h| h.dodged[0].group = Name::new("x")),
        ("a dodged volume", |h| h.dodged[0].volume += 1),
        ("a dodged time", |h| h.dodged[0].at = SimDuration::from_subticks(1)),
        ("a dodged travel", |h| h.dodged[0].travel += 0.25),
        ("a swing held over", |h| {
            let swing = h.dodged[0];
            h.swings.push(swing);
        }),
        ("a knock's attacker", |h| h.knocked.entries[0].attacker = actor(9)),
        ("a knock's instance", |h| h.knocked.entries[0].instance += 1),
        ("a knock's group", |h| h.knocked.entries[0].key.0 = Name::new("x")),
        ("a knock's prop", |h| h.knocked.entries[0].key.1 = PropId::for_tests(9, 0)),
        ("a knock's volley", |h| h.knocked.entries[0].volley += 1),
        ("the knock count", |h| h.knocked.entries.clear()),
        ("a prop hit's attacker", |h| h.prop_hits[0].attacker = actor(9)),
        ("a prop hit's instance", |h| h.prop_hits[0].instance += 1),
        ("a prop hit's prop", |h| h.prop_hits[0].prop = PropId::for_tests(9, 0)),
        ("a prop hit's group", |h| h.prop_hits[0].group = Name::new("x")),
        ("a prop hit's volley", |h| h.prop_hits[0].volley += 1),
        ("a prop hit's volume", |h| h.prop_hits[0].volume += 1),
        ("a prop hit's point", |h| h.prop_hits[0].point.z += 0.25),
        ("a prop hit's travel", |h| h.prop_hits[0].travel += 0.25),
        ("the prop hit count", |h| h.prop_hits.clear()),
        ("a touch of a prop held over", |h| {
            let hit = h.prop_hits[0];
            h.prop_contacts.push(hit);
        }),
    ];
    for (what, edit) in edits {
        let mut hits = busy_query();
        edit(&mut hits);
        assert_ne!(state_hash(&hits), base, "{what} isn't in the checksum");
    }
}

/// Only what can change a later result is state: a counter never reads back.
#[test]
fn counters_are_not_state() {
    let base = state_hash(&busy_query());
    let mut hits = busy_query();
    hits.stats.sweeps += 1;
    assert_eq!(state_hash(&hits), base);
}

#[test]
fn the_simulations_checksum_holds_the_query() {
    let mut sim = Simulation::new(SimConfig::default());
    let empty = sim.checksum();
    *sim.ecs_mut().world_mut().resource_mut::<HitQuery>() = busy_query();
    let busy = sim.checksum();
    assert_ne!(busy, empty, "a simulation's checksum reads its hit queries");
    sim.ecs_mut().world_mut().resource_mut::<HitQuery>().records.entries[0].volley += 1;
    assert_ne!(sim.checksum(), busy, "all the way down");
}

#[test]
fn a_book_stays_sorted_and_refuses_when_full() {
    let mut book = Book::<u16>::with_capacity(3);
    assert!(book.write(actor(2), 1, 5, 0));
    assert!(book.write(actor(1), 9, 7, 0));
    assert!(book.write(actor(2), 1, 3, 0));
    let sorted: Vec<_> = book.entries.iter().map(|e| (e.attacker.raw(), e.instance, e.key)).collect();
    assert_eq!(sorted, [(1, 9, 7), (2, 1, 3), (2, 1, 5)]);

    assert!(!book.write(actor(3), 1, 1, 0), "no room");
    assert_eq!(book.entries.len(), 3);
    assert!(book.write(actor(2), 1, 3, 4), "what's already there has room");
    assert!(book.write(actor(2), 1, 3, 2), "an earlier volley");
    assert_eq!(book.volley_of(actor(2), 1, 3), Some(4), "keeps the later one");
    assert_eq!(book.volley_of(actor(2), 2, 3), None);

    // Retiring takes this attacker's earlier instances, and no one else's or any later.
    let mut book = Book::<u16>::with_capacity(8);
    for (attacker, instance) in [(1, 1), (1, 2), (2, 1), (2, 2), (2, 3), (3, 1)] {
        assert!(book.write(actor(attacker), instance, 0, 0));
    }
    book.retire(actor(2), 3);
    let left: Vec<_> = book.entries.iter().map(|e| (e.attacker.raw(), e.instance)).collect();
    assert_eq!(left, [(1, 1), (1, 2), (2, 3), (3, 1)]);
    book.retire(actor(2), 3);
    assert_eq!(book.entries.len(), 4, "already done");
}

/// A step's reading is the running move's, for that move's volumes. A volume left from a move cut off
/// this step gets its own end, and doesn't read the time of the move that replaced it.
#[test]
fn only_the_running_moves_volumes_read_the_clock() {
    let mut sim = Simulation::new(SimConfig::default());
    let moves = sim.add_move_set(crate::fixtures::slice().compile().unwrap());
    let id = sim.spawn(crate::ActorSpawn { moves: Some(moves), ..crate::ActorSpawn::default() }).unwrap();
    sim.step(&crate::TickActions::NEUTRAL);
    let entity = sim.world().resource::<crate::ActorTable>().entity(id).unwrap();
    sim.ecs_mut().world_mut().get_mut::<crate::MoveRunner>(entity).unwrap().force(Name::new("light_1"));
    for _ in 0..6 {
        sim.step(&crate::TickActions::NEUTRAL);
    }

    let current = sim.actor(id).unwrap().moves.current.unwrap();
    assert!(current.elapsed > SimDuration::from_ticks(3), "{:?}", current.elapsed);
    let volume = |serial| crate::ActiveVolume {
        at: current.at,
        serial,
        started_at: sapphire_time::SimTime::ZERO,
        hitbox: 0,
        name: Name::new("swing"),
        path: Name::new("blade"),
        shape: sapphire_moves::Shape::Sphere { radius: 0.1 },
        from: SimDuration::from_ticks(1),
        to: SimDuration::from_ticks(2),
        start: PathSample::IDENTITY,
        end: PathSample::IDENTITY,
    };

    let runner = *sim.world().get::<crate::MoveRunner>(entity).unwrap();
    assert_eq!(published::move_reading(&runner, &volume(current.serial)), current.elapsed);
    assert_eq!(published::move_reading(&runner, &volume(current.serial - 1)), SimDuration::from_ticks(2));

    // And with nothing left running.
    let idle = crate::MoveRunner::default();
    assert_eq!(published::move_reading(&idle, &volume(current.serial)), SimDuration::from_ticks(2));
}

/// A swing a fired perfect dodge can't write down stays unspent, and says so. A swing already on record
/// needs no room of its own, so a full ledger still takes its next volley.
#[test]
fn a_full_ledger_leaves_a_dodged_swing_unspent() {
    let mut hits = HitQuery::new();
    for target in 0..MAX_HIT_RECORDS as u32 {
        assert!(hits.records.write(actor(1), 1, (Name::new("swing"), actor(target + 2)), 0));
    }
    let swing = DodgedSwing {
        dodger: actor(1000),
        attacker: actor(1),
        instance: 1,
        group: Name::new("swing"),
        volley: 0,
        volume: 0,
        at: SimDuration::ZERO,
        travel: 0.0,
    };
    hits.spend_swing(&swing);
    assert_eq!(hits.stats().swings_unspent, 1);
    assert_eq!(hits.record_count(), MAX_HIT_RECORDS);

    hits.spend_swing(&DodgedSwing { dodger: actor(2), volley: 1, ..swing });
    assert_eq!(hits.stats().swings_unspent, 1);
    assert_eq!(hits.records.volley_of(actor(1), 1, (Name::new("swing"), actor(2))), Some(1));
}

/// One moved to another place in the reach of a swing that has landed on it isn't hit by it again. What
/// a swing that's over did to it goes, as what its own swings did does.
#[test]
fn a_teleport_doesnt_open_one_to_a_swing_that_has_landed() {
    let mut sim = Simulation::new(SimConfig::default());
    let moves = Some(sim.add_move_set(crate::fixtures::slice().compile().unwrap()));
    let attacker = sim.spawn(crate::ActorSpawn { moves, ..crate::ActorSpawn::default() }).unwrap();
    let position = Vec3::new(0.0, 0.0, 1.2);
    let target = sim.spawn(crate::ActorSpawn { moves, position, ..crate::ActorSpawn::default() }).unwrap();
    sim.step(&crate::TickActions::NEUTRAL);
    assert!(sim.force_move(attacker, Name::new("light_1")));
    while sim.hits().events().is_empty() {
        sim.step(&crate::TickActions::NEUTRAL);
        assert!(sim.tick() < 60, "it never landed");
    }
    let events = sim.hits().stats().events;
    let place = crate::Place { position, yaw: 0.0 };
    sim.teleport(target, place).unwrap();
    for _ in 0..40 {
        sim.step(&crate::TickActions::NEUTRAL);
    }
    assert_eq!(sim.hits().stats().events, events);

    assert!(sim.actor(attacker).unwrap().moves.current.is_none(), "the swing's over");
    assert_eq!(sim.hits().record_count(), 1);
    sim.teleport(target, place).unwrap();
    assert_eq!(sim.hits().record_count(), 0, "and has nothing left to land");
}

/// A touch just short of a re-arm belongs to the volley it came in, however near it rounds, so the target is
/// there to be hit again as the group re-arms. A replay file from before exact timing keeps its old answer, the
/// one hit in the volley after.
#[test]
fn a_touch_just_before_a_rearm_comes_before_it() {
    let mut world = PhysicsWorld::new(Vec::new(), 4).unwrap();
    // Reached 3.999 m into a sweep of 4: a quarter of a sub-tick from its end.
    let local = PathSample { translation: [4.299, 1.0, 0.0], ..PathSample::IDENTITY };
    let target = HurtboxId::new(actor(2), 1).unwrap();
    target
        .set(&mut world, Some(Shape::Sphere { radius: 0.2 }), ActorTransform::default(), local, Faction::NONE)
        .unwrap();
    let samples = [0.0, 4.0, 4.0].map(|x| PathSample { translation: [x, 1.0, 0.0], ..PathSample::IDENTITY });
    let path = BakedPath::new(Name::new("blade"), samples.to_vec());
    let root = ActorTransform::default();
    for (legacy, expected) in [(false, vec![(0, 999), (1, 1000)]), (true, vec![(1, 1000)])] {
        let mut hits = HitQuery::new();
        let mut volleys = Vec::new();
        for tick in 1..=2 {
            let (from, to) = (SimDuration::from_ticks(tick - 1), SimDuration::from_ticks(tick));
            let volume = VolumeSweep {
                attacker: actor(1),
                faction: Faction::NONE,
                instance: 1,
                volume: 0,
                group: Name::new("swing"),
                rearm: &[1],
                shape: Shape::Sphere { radius: 0.1 },
                path: &path,
                blocked_by: GroupMask::NONE,
                dodgeable: true,
                owner: OwnerStep {
                    delta: SimDuration::from_ticks(1),
                    reading: to,
                    root_before: root,
                    root_after: root,
                },
                from,
                to,
            };
            hits.sweep_excluding((&world, &Props::default()), &volume, None, legacy);
            hits.finish_step();
            volleys.extend(hits.events().iter().map(|event| (event.volley, event.at.as_subticks())));
        }
        assert_eq!(volleys, expected, "legacy: {legacy}");
    }
}

/// Of two volumes of a group that meet a prop in a step, the one that went the shorter way there gets the credit, whichever
/// is swept first. One without an attack meets nobody's crates.
#[test]
fn a_prop_is_hit_by_the_nearest_volume_that_does_something() {
    let mut world = PhysicsWorld::new(Vec::new(), 4).unwrap();
    let props = add_crate(&mut world, 2.0);
    let path = |from: f32| {
        let samples = [from, 4.0].map(|x| PathSample { translation: [x, 1.0, 0.0], ..PathSample::IDENTITY });
        BakedPath::new(Name::new("blade"), samples.to_vec())
    };
    let (far, near) = (path(0.0), path(1.0));
    let hit_by = |paths: [&BakedPath; 2], dodgeable: bool| {
        let mut hits = HitQuery::new();
        for (volume, path) in (0..).zip(paths) {
            hits.sweep_excluding(
                (&world, &props),
                &VolumeSweep {
                    attacker: actor(1),
                    faction: Faction::NONE,
                    instance: 7,
                    volume,
                    group: Name::new("swing"),
                    rearm: &[],
                    shape: Shape::Sphere { radius: 0.1 },
                    path,
                    blocked_by: GroupMask::NONE,
                    dodgeable,
                    owner: OwnerStep {
                        delta: SimDuration::from_ticks(1),
                        reading: SimDuration::from_ticks(1),
                        root_before: ActorTransform::default(),
                        root_after: ActorTransform::default(),
                    },
                    from: SimDuration::ZERO,
                    to: SimDuration::from_ticks(1),
                },
                None,
                false,
            );
        }
        hits.finish_step();
        hits.prop_hits().iter().map(|hit| (hit.volume, (hit.travel * 100.0).round())).collect::<Vec<_>>()
    };
    // The crate's side is at 1.75, and the ball meets it with its middle at 1.65.
    assert_eq!(hit_by([&far, &near], true), [(1, 65.0)]);
    assert_eq!(hit_by([&near, &far], true), [(0, 65.0)]);
    assert_eq!(hit_by([&far, &near], false), []);
}

/// A prop's number is state, and how many the simulation had made before it isn't, in a restart least of all.
#[test]
fn how_many_props_were_made_before_isnt_in_the_checksum() {
    let base = state_hash(&busy_query());
    let mut later = busy_query();
    later.knocked.entries[0].key.1 = PropId::for_tests(0, 12);
    later.prop_hits[0].prop = PropId::for_tests(0, 12);
    assert_eq!(state_hash(&later), base);
}
