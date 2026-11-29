//! A fight's enemies falling as ragdolls (M6 A11), with no GPU: the tier's cap held and what's past it
//! refused and counted, the fixed bodies never falling, and a zone trip standing every ragdoll up on the
//! new zone's ground.

use sapphire_anim::Clip;
use sapphire_anim::ragdoll::{BodyShape, JointLimit, RagdollBody, RagdollJoint};
use sapphire_gameplay::TickActions;
use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
use sapphire_math::{Quat, Vec3};
use sapphire_stage::ragdolls::{RagdollDriver, RagdollSlots};

use super::scene_tests::{GRAPH_CLIP, Staged, clip, fighting};
use super::*;

/// `count` ragdolls of the test skeleton's hips and spine, two bodies each, gathering from `world`.
fn test_falls(
    pose: &sapphire_anim::CharacterPose,
    world: &Arc<PhysicsWorld>,
    count: usize,
) -> Vec<RagdollDriver> {
    let profile = sapphire_anim::RagdollProfile {
        bodies: vec![
            RagdollBody {
                joint: 0,
                shape: BodyShape::Box { half_extents: Vec3::new(0.15, 0.1, 0.1) },
                mass: 9.0,
                offset: Vec3::ZERO,
                turn: Quat::IDENTITY,
            },
            RagdollBody {
                joint: 1,
                shape: BodyShape::Capsule { half_height: 0.1, radius: 0.1 },
                mass: 7.0,
                offset: Vec3::new(0.0, 0.2, 0.0),
                turn: Quat::IDENTITY,
            },
        ],
        joints: vec![RagdollJoint {
            parent: 0,
            child: 1,
            anchor_in_parent: Vec3::new(0.0, 0.4, 0.0),
            anchor_in_child: Vec3::new(0.0, -0.2, 0.0),
            axis_in_parent: Vec3::Y,
            axis_in_child: Vec3::Y,
            reference_in_parent: Vec3::Z,
            reference_in_child: Vec3::Z,
            limit: JointLimit::ConeTwist { swing: 0.5, twist_min: -0.4, twist_max: 0.4 },
        }],
    };
    (0..count)
        .map(|_| RagdollDriver::new(&profile, pose, Arc::clone(world)).expect("a valid ragdoll"))
        .collect()
}

/// The warriors' falls stocked on `scene`, the arena's ground under them.
pub(super) fn stock(scene: &mut Staged) {
    let arena = scene.show.arena.as_ref().expect("built");
    let ground = arena.ground();
    let pose = scene.world().get::<GraphDriver>(arena.entity(1)).expect("posed").player.pose().clone();
    scene.show.falls.stock(0, test_falls(&pose, &ground, falls::PER_KIND), None);
}

/// `scenario`'s fight, its falls stocked, after its first step.
fn crowd(table: &ClipTable<'_>, scenario: &str) -> (Staged, Simulation, Vec<sapphire_gameplay::ActorId>) {
    let (mut scene, _, _) = fighting(table);
    let scenario = find_scenario(&SCENARIOS, scenario).expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
    sim.step(&TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    stock(&mut scene);
    (scene, sim, cast)
}

/// The pool holds the most any tier does.
#[test]
fn a_kinds_falls_hold_the_highest_tiers_cap() {
    use sapphire_stage::ragdolls::ragdoll_cap;
    let most = TierId::ALL.into_iter().map(ragdoll_cap).max().expect("tiers");
    assert_eq!(falls::PER_KIND, most as usize);
}

/// A burst of defeats in a crowd on each tier drops as many ragdolls as the tier's cap and refuses and
/// counts the rest, once; the drops step, each still falling or lying as it fell after, and give their
/// slots back when the fight starts over.
#[test]
fn a_burst_drops_the_tiers_cap_and_refuses_the_rest() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    for tier in TierId::ALL {
        let (mut scene, mut sim, cast) = crowd(&table, "crowd-15");
        scene.scene.set_motion_tier(tier);
        let cap = sapphire_stage::ragdolls::ragdoll_cap(tier);
        let arena = scene.show.arena.as_ref().expect("built");
        let enemies = (1..arena.fighter_count())
            .filter(|&index| matches!(arena.kind(index), FighterKind::Enemy(_)))
            .count() as u32;
        assert!(enemies > 4, "{enemies} enemies");
        scene.show.set_defeat_burst(&[3]);
        let (mut dropped, mut refused, mut stepped) = (0, 0, 0);
        for tick in 0..60 {
            sim.step(&TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
            scene.animate_fighters(&table, &table, 1.0);
            let stats = scene.anim_stats();
            dropped = dropped.max(stats.ragdolls);
            refused += stats.ragdolls_refused;
            stepped += u32::from(stats.ragdolls_stepped > 0);
            assert!(stats.ragdolls <= cap, "{tier:?} at tick {tick}: {stats:?}");
            assert_eq!(stats.ragdolls_lost, 0, "{tier:?} at tick {tick}");
        }
        assert_eq!((dropped, refused), (cap, enemies - cap), "{tier:?}");
        assert!(stepped > 0, "{tier:?}: no drop stepped");
        // However long the drops take to come to rest, each is held or lies as it fell.
        let arena = scene.show.arena.as_ref().expect("built");
        let down = (1..arena.fighter_count())
            .filter(|&index| scene.show.falls.holds(arena.entity(index)) || arena.lies(index))
            .count();
        assert_eq!(down as u32, cap, "{tier:?}: they lie there");

        // Starting over stands everyone anew: the slots go back, and the burst comes again.
        let scenario = find_scenario(&SCENARIOS, "crowd-15").expect("listed");
        let (mut again, cast) = scenario.start(scenario.config).expect("it starts");
        again.step(&TickActions::NEUTRAL);
        scene.follow_simulation(&again, &cast);
        scene.animate_fighters(&table, &table, 1.0);
        assert_eq!(scene.anim_stats().ragdolls, 0, "{tier:?}: given back on a restart");
    }
}

/// Neither of the simulation's own pair falls, whatever asks: they show the body the fixed step solved.
/// The same warrior falls once it is posed by its graph.
#[test]
fn a_fixed_body_never_falls() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = crowd(&table, crate::arena::FIGHT_SCENARIO);
    let mut slots = RagdollSlots::new(4);
    let Staged { show, .. } = &mut scene;
    let arena = show.arena.as_deref_mut().expect("built");
    let warrior = arena.entity(1);
    show.falls.ask_all(arena, [true, true], (true, 1.0, 0.0), &mut slots);
    assert_eq!(slots.held(), 0);
    assert!(!show.falls.holds(warrior));
    show.falls.ask_all(arena, [false, false], (true, 1.0, 0.0), &mut slots);
    assert_eq!(slots.held(), 1);
    assert!(show.falls.holds(warrior));
}

/// A zone trip stands every ragdoll up, its slot given back, and has each gather its ground from the new
/// zone's world from then on.
#[test]
fn a_zone_trip_stands_every_ragdoll_on_the_new_ground() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = crowd(&table, crate::arena::FIGHT_SCENARIO);
    let mut slots = RagdollSlots::new(4);
    let Staged { show, .. } = &mut scene;
    let arena = show.arena.as_deref_mut().expect("built");
    show.falls.ask_all(arena, [false, false], (true, 1.0, 0.0), &mut slots);
    assert_eq!(slots.held(), 1);
    let zone = Arc::new(PhysicsWorld::new(Vec::new(), 0).expect("an empty world"));
    show.falls.arrive(&mut slots, &zone);
    assert_eq!(slots.held(), 0);
    assert_eq!(show.falls.held().count(), 0);
    assert_eq!(show.falls.worlds().filter(|world| Arc::ptr_eq(world, &zone)).count(), falls::PER_KIND);
}

/// On Mobile-Low, whose cap is one: the first fall comes to rest, gives its slot back and lies as it fell,
/// its pose held and its graph not run, and a later burst's fall then takes the slot; the frames from the
/// first burst to the second fall's, rest included, allocate nothing.
#[test]
fn a_fall_come_to_rest_lies_there_and_frees_its_slot_for_the_next() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = crowd(&table, "crowd-15");
    scene.scene.set_motion_tier(TierId::MobileLow);
    scene.scene.set_anim_jobs(false);
    scene.show.set_defeat_burst(&[3, 400]);
    scene.animate_fighters(&table, &table, 1.0);
    let (mut rested, mut most) = (0, 0);
    // Who held the slot first and second, and whether it was free between them.
    let (mut first, mut second, mut freed) = (None, None, false);
    let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
        for tick in 0..520 {
            sim.step(&TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
            scene.animate_fighters(&table, &table, 1.0);
            let stats = scene.anim_stats();
            rested += stats.ragdolls_rested;
            most = most.max(stats.ragdolls);
            assert_eq!(stats.ragdolls_lost, 0, "at tick {tick}");
            let arena = scene.show.arena.as_ref().expect("built");
            let holder =
                (1..arena.fighter_count()).find(|&index| scene.show.falls.holds(arena.entity(index)));
            match (holder, first) {
                (Some(index), None) => first = Some(index),
                (Some(index), Some(was)) if index != was && second.is_none() => {
                    second = Some((index, freed, arena.followed_tick()));
                }
                (None, Some(_)) => freed = true,
                _ => {}
            }
        }
    });
    assert_eq!(most, 1, "the cap");
    assert!(rested >= 1, "no fall came to rest");
    let first = first.expect("the first burst's fall");
    let (second, after_free, at) = second.expect("the second burst's fall");
    assert!(after_free, "the second fall took the slot the first gave back");
    assert!(at.is_some_and(|tick| tick >= 400), "the second burst's, at tick 400 or later: {at:?}");
    let arena = scene.show.arena.as_ref().expect("built");
    assert!(arena.lies(first), "the first lies as it fell");
    assert!(arena.lies(second) || scene.show.falls.holds(arena.entity(second)));
    let lies = first;
    // Lying, its pose is the ragdoll's last: a frame more writes nothing to it.
    let entity = arena.entity(lies);
    let pose = |scene: &Staged| {
        scene.world().get::<GraphDriver>(entity).expect("posed").player.pose().model().to_vec()
    };
    let before = pose(&scene);
    sim.step(&TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(before, pose(&scene), "a body lying as it fell holds its pose");
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }
}

/// A new version of a kind stands its fighters lying as they fell up to their graph's defeat end: the pose
/// they lay in is the old version's, so they no longer lie, though they stay fallen.
#[test]
fn a_kinds_new_version_stands_its_lying_fighters_up() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = crowd(&table, "crowd-15");
    let arena = scene.show.arena.as_deref_mut().expect("built");
    let FighterKind::Enemy(kind) = arena.kind(1) else { panic!("an enemy") };
    assert!(arena.take_fall(1, true).is_some());
    arena.lie_down(1);
    arena.stand_kind_up(kind);
    assert!(!arena.lies(1) && arena.has_fallen(1));
    assert!(arena.is_cut(1), "it plays its defeat end from a cut");
}
