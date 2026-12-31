//! A fight's enemies falling as ragdolls (M6 A11), with no GPU: the tier's cap held and what's past it
//! refused and counted, the fixed bodies never falling, and a zone trip standing every ragdoll up on the
//! new zone's ground.

use sapphire_anim::ragdoll::{BodyShape, JointLimit, RagdollBody, RagdollJoint};
use sapphire_anim::{Clip, GraphProgram, PackedRotation, VectorRange};
use sapphire_gameplay::TickActions;
use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
use sapphire_math::{Quat, Vec3};
use sapphire_moves::Weight;
use sapphire_stage::ragdolls::{RagdollSlots, ragdoll_cap};

use super::scene_tests::{GRAPH_CLIP, Staged, clip, driver_of, fighting, fighting_on};
use super::*;

/// Ragdolls of the test skeleton's hips and spine, two bodies each.
fn test_mold(pose: sapphire_anim::CharacterPose) -> falls::Mold {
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
    falls::Mold { profile, limits: BodyLimits::default(), pose }
}

/// The warriors' falls stocked on `scene`, as many as its tier holds, with the arena's ground under everyone.
pub(super) fn stock(scene: &mut Staged) {
    let arena = scene.show.arena.as_ref().expect("built");
    let pose = scene.world().get::<GraphDriver>(arena.entity(1)).expect("posed").pose_to_fit().clone();
    scene.show.falls.hold(ragdoll_cap(scene.scene.motion_tier()) as usize);
    scene.show.falls.stock(0, Some(test_mold(pose)), None).expect("a valid ragdoll");
}

/// `scenario`'s fight on Desktop-High, its falls stocked, after its first step.
fn crowd(table: &ClipTable<'_>, scenario: &str) -> (Staged, Simulation, Vec<sapphire_gameplay::ActorId>) {
    crowd_on(TierId::DesktopHigh, table, scenario)
}

/// [`crowd`] on `tier`.
fn crowd_on(
    tier: TierId,
    table: &ClipTable<'_>,
    scenario: &str,
) -> (Staged, Simulation, Vec<sapphire_gameplay::ActorId>) {
    let (mut scene, _, _) = fighting(table);
    scene.scene.set_motion_tier(tier);
    let scenario = find_scenario(&SCENARIOS, scenario).expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
    sim.step(&TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    stock(&mut scene);
    (scene, sim, cast)
}

/// How many falls `scene` keeps for the warriors, and how many a burst of defeats drops and refuses.
fn burst(scene: &mut Staged, sim: &mut Simulation, cast: &[sapphire_gameplay::ActorId]) -> (usize, u32, u32) {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    scene.show.set_defeat_burst(&[sim.tick() + 1]);
    step(scene, sim, cast, &table);
    let stats = scene.anim_stats();
    (scene.show.falls.made(), stats.ragdolls, stats.ragdolls_refused)
}

/// Each kind has as many falls as the tier holds. A change to a tier that holds more makes the rest as it's heard, from
/// the ground the others gather from, and the next burst drops the new cap; one to a tier that holds fewer keeps them.
#[test]
fn a_tiers_change_makes_the_falls_it_lacks_and_keeps_the_rest() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    for (from, to) in TierId::ALL.into_iter().flat_map(|from| TierId::ALL.map(|to| (from, to))) {
        let (mut scene, mut sim, cast) = crowd_on(from, &table, "crowd-15");
        let (had, has) = (ragdoll_cap(from) as usize, ragdoll_cap(to));
        assert_eq!(scene.show.falls.made(), had, "{from:?}");

        scene.scene.set_motion_tier(to);
        scene.show.tier_changed(&mut scene.scene, to, StreamSettings::DESKTOP);
        let arena = scene.show.arena.as_ref().expect("built");
        let enemies = arena.fighter_count() as u32 - 1;
        let kept = had.max(has as usize);
        assert_eq!(burst(&mut scene, &mut sim, &cast), (kept, has, enemies - has), "{from:?} to {to:?}");
    }
}

/// With too few worlds left for all of a kind's falls (they're a process's to share), it has those that could be made,
/// after a change of tier and after a new version of the kind, and the next change makes the rest. In a process of its own,
/// as it takes every world from the tests beside it.
#[test]
fn a_kind_keeps_the_falls_there_is_room_for() {
    const ALONE: &str = "FALLS_TEST_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let output = std::process::Command::new(std::env::current_exe().expect("this test's path"))
            .args(["--exact", "fight::falls_tests::a_kind_keeps_the_falls_there_is_room_for", "--nocapture"])
            .env(ALONE, "1")
            .output()
            .expect("it runs");
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && said.contains("1 passed"), "{said}{output:?}");
        return;
    }
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = crowd_on(TierId::MobileLow, &table, "crowd-15");
    let arena = scene.show.arena.as_ref().expect("built");
    let pose = scene.world().get::<GraphDriver>(arena.entity(1)).expect("posed").pose_to_fit().clone();
    let mold = || Some(test_mold(pose.clone()));

    // Every world there is, then two given back.
    let mut others = Vec::new();
    loop {
        let mut one = falls::Falls::default();
        one.hold(1);
        if one.stock(0, mold(), None).is_err() {
            break;
        }
        others.push(one);
    }
    let falls = &mut scene.show.falls;
    others.truncate(others.len() - 2);
    falls.hold(4);
    assert_eq!(falls.made(), 3, "one, and the two there was room for");
    assert!(falls.stock(0, mold(), None).is_err());
    assert_eq!(falls.made(), 3, "a new version's");
    falls.arrive(&mut RagdollSlots::new(4));
    others.clear();
    falls.hold(4);
    assert_eq!(falls.made(), 4, "the rest");
}

/// A cap raised with nothing told of it, so with fewer falls than slots: a fall and a powered reaction with none free are
/// refused and counted, and keep no slot.
#[test]
fn a_fall_with_none_free_is_refused_though_the_cap_has_room() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let raised = || {
        let (mut scene, sim, cast) = crowd_on(TierId::MobileLow, &table, "nav-patrol");
        scene.scene.ragdoll_slots_mut().set_cap(4);
        (scene, sim, cast)
    };
    let (mut scene, mut sim, cast) = raised();
    let enemies = scene.show.arena.as_ref().expect("built").fighter_count() as u32 - 1;
    assert!(enemies >= 2, "{enemies}");
    assert_eq!(burst(&mut scene, &mut sim, &cast), (1, 1, enemies - 1));
    assert_eq!(scene.scene.ragdoll_slots_mut().held(), 1);

    let (mut scene, mut sim, cast) = raised();
    let forced = force_heavies(&scene, &mut sim);
    assert!(forced >= 2, "{forced}");
    step(&mut scene, &mut sim, &cast, &table);
    let stats = scene.anim_stats();
    assert_eq!((stats.ragdolls_powered_refused, stats.ragdolls_refused), (forced - 1, forced - 1));
    assert_eq!(scene.scene.ragdoll_slots_mut().held(), 1);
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
        let (mut scene, mut sim, cast) = crowd_on(tier, &table, "crowd-15");
        let cap = ragdoll_cap(tier);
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
            assert_eq!(stats.burst_starts, if sim.tick() == 3 { cap } else { 0 });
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

/// A fight that starts over has its bursts to come, though its first frame is no earlier in it than the last run's last.
#[test]
fn a_burst_comes_again_in_a_run_drawn_no_earlier_than_the_last() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = crowd(&table, "crowd-15");
    scene.show.set_defeat_burst(&[2]);
    step(&mut scene, &mut sim, &cast, &table);
    let first = scene.anim_stats().burst_starts;
    assert!(first > 0);
    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(scene.anim_stats().burst_starts, 0, "once a run");

    let scenario = find_scenario(&SCENARIOS, "crowd-15").expect("listed");
    let (mut again, cast) = scenario.start(scenario.config).expect("it starts");
    again.step(&TickActions::NEUTRAL);
    again.step(&TickActions::NEUTRAL);
    assert_eq!(again.tick(), sim.tick());
    scene.follow_simulation(&again, &cast);
    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(scene.anim_stats().burst_starts, first, "the next run's");
}

/// The blow that fells a warrior is heard before the frame that draws its step lists anyone, so its fall is asked for
/// on that frame, thrown by that blow.
#[test]
fn a_felled_warrior_falls_on_its_steps_frame_from_the_blow_that_felled_it() {
    use sapphire_gameplay::replay::find_script;
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = crowd(&table, crate::arena::FIGHT_SCENARIO);
    let script = find_script("fight-back").expect("listed");
    let felled = (0..4000).find_map(|_| {
        let actions = script.actions(sim.tick(), &cast);
        sim.step(&actions);
        scene.follow_simulation(&sim, &cast);
        sim.actor(cast[1]).filter(|warrior| warrior.fighter.is_defeated())
    });
    let felled = felled.expect("the script beats it");
    let arena = scene.show.arena.as_ref().expect("built");
    let warrior = arena.entity(1);
    let now = sapphire_stage::anim_graph::time_ticks(felled.clock_now);
    assert_eq!(arena.hits(1)[0].map(|hit| hit.tick), Some(now), "the step's own blow, and heard already");
    assert!(!scene.show.falls.holds(warrior));
    scene.animate_fighters(&table, &table, 1.0);
    assert!(scene.show.falls.holds(warrior), "on the step's own frame");
}

/// The frame's list says who falls and who was just stood somewhere, before anyone is posed: whoever holds them has to
/// let go by then.
#[test]
fn whoever_falls_or_was_stood_somewhere_is_listed_so() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = crowd(&table, "crowd-15");
    let listed = |scene: &mut Staged| {
        let Staged { scene, show, .. } = scene;
        let mut list = List::default();
        show.list_fighters(scene, &mut list, (&table, std::slice::from_ref(&table)), 1.0, None);
        let arena = show.arena.as_ref().expect("built");
        let of = |index| list.of(arena.entity(index)).map(|listed| (listed.falls, listed.cut));
        (1..arena.fighter_count()).map(|index| of(index).expect("listed")).collect::<Vec<_>>()
    };
    // How many fall, and how many were stood somewhere.
    let count = |list: Vec<(bool, bool)>| {
        (list.iter().filter(|line| line.0).count(), list.iter().filter(|line| line.1).count())
    };
    scene.scene.set_anim_levels_on(false);
    assert_eq!(count(listed(&mut scene)), (0, 14), "they've all just come");
    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(count(listed(&mut scene)), (0, 0), "their graphs have heard of it");
    scene.show.set_defeat_burst(&[sim.tick() + 1]);
    sim.step(&TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    assert_eq!(count(listed(&mut scene)).0, ragdoll_cap(TierId::DesktopHigh) as usize);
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
    show.falls.ask_all(arena, [true, true], (true, 1.0), &mut slots);
    assert_eq!(slots.held(), 0);
    assert!(!show.falls.holds(warrior));
    show.falls.ask_all(arena, [false, false], (true, 1.0), &mut slots);
    assert_eq!(slots.held(), 1);
    assert!(show.falls.holds(warrior));
}

/// A fallen warrior's blade goes with its hand, which its ragdoll moves while its graph waits.
#[test]
fn a_fallen_warriors_blade_stays_in_its_hand() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = crowd(&table, crate::arena::FIGHT_SCENARIO);
    scene.show.set_defeat_burst(&[3]);
    let arena = scene.show.arena.as_ref().expect("built");
    let warrior = arena.entity(1);
    let hand = arena.blade_hand(1).expect("it holds one");
    let blade = scene.show.warriors[0].blade.expect("it holds one");
    let (mut fell, mut last) = (0, None);
    for tick in 0..30 {
        step(&mut scene, &mut sim, &cast, &table);
        let _ = scene.frame_packet(1.0, Some((64, 36)));
        let frame = scene.finished().expect("posed");
        let held = frame.joint(scene.world(), warrior, hand).expect("posed");
        let at = frame.root_of(warrior).expect("listed") * held;
        let drawn = scene.world().get::<RenderTransform>(blade).expect("drawn").0;
        assert!(drawn.abs_diff_eq(at, 1e-5), "tick {tick}: {drawn} for {at}");
        if frame.outcome(warrior).ragdoll_wrote {
            fell += u32::from(last.replace(held).is_some_and(|last: Mat4| !last.abs_diff_eq(held, 1e-4)));
        }
        scene.end_frame();
    }
    assert!(fell > 5, "its hand moved on {fell} frames of the fall");
}

/// A zone trip stands every ragdoll up, its slot given back.
#[test]
fn a_zone_trip_stands_every_ragdoll_up() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = crowd(&table, crate::arena::FIGHT_SCENARIO);
    let mut slots = RagdollSlots::new(4);
    let Staged { show, .. } = &mut scene;
    let arena = show.arena.as_deref_mut().expect("built");
    show.falls.ask_all(arena, [false, false], (true, 1.0), &mut slots);
    assert_eq!(slots.held(), 1);
    show.falls.arrive(&mut slots);
    assert_eq!(slots.held(), 0);
    assert_eq!(show.falls.held().count(), 0);
    assert_eq!(show.falls.made(), 4);
}

/// On Mobile-Low, whose cap is one: the first fall comes to rest, gives its slot back and lies as it fell,
/// its pose held and its graph not run, and a later burst's fall then takes the slot; the frames from the
/// first burst to the second fall's, rest included, allocate nothing.
#[test]
fn a_fall_come_to_rest_lies_there_and_frees_its_slot_for_the_next() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = crowd_on(TierId::MobileLow, &table, "crowd-15");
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
    let pose = |scene: &Staged| scene.graph_drawn(entity).expect("posed").pose().model().to_vec();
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

/// Every enemy `scene` stands made to play its set's `heavy` reaction (M6 A12): how many do.
pub(super) fn force_heavies(scene: &Staged, sim: &mut Simulation) -> u32 {
    let arena = scene.show.arena.as_ref().expect("built");
    (1..arena.fighter_count()).map(|index| u32::from(force_heavy(scene, sim, index))).sum()
}

/// The enemy at `index` made to play its set's `heavy` reaction (M6 A12): whether it does.
fn force_heavy(scene: &Staged, sim: &mut Simulation, index: usize) -> bool {
    let arena = scene.show.arena.as_ref().expect("built");
    let Some(id) = arena.actor_of(index) else { return false };
    let Some(set) = sim.actor(id).and_then(|actor| actor.moves.set) else { return false };
    let library = sim.move_library();
    let heavy = library.current(set).and_then(|set| set.fighter()?.reactions.flinch(Weight::Heavy));
    heavy.is_some_and(|heavy| sim.force_move(id, heavy))
}

/// A frame of `scene` after a step of `sim`.
fn step(
    scene: &mut Staged,
    sim: &mut Simulation,
    cast: &[sapphire_gameplay::ActorId],
    table: &ClipTable<'_>,
) {
    sim.step(&TickActions::NEUTRAL);
    scene.follow_simulation(sim, cast);
    scene.animate_fighters(table, table, 1.0);
}

/// A heavy-hit reaction on each tier (M6 A12): the warrior's is held powered, once a playing, and hands its
/// pose and its slot back before its move ends; a later playing starts one again; with no room it is
/// refused and counted; off, none is asked.
#[test]
fn a_heavy_reaction_is_held_powered_and_handed_back() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    for tier in TierId::ALL {
        let (mut scene, mut sim, cast) = crowd_on(tier, &table, crate::arena::FIGHT_SCENARIO);
        let forced = force_heavies(&scene, &mut sim);
        assert!(forced > 0, "{tier:?}: no heavy");
        let (mut most, mut started, mut refused, mut held_for) = (0, 0, 0, 0);
        let (mut late, mut forced_back) = (0, 0);
        for tick in 0..150 {
            step(&mut scene, &mut sim, &cast, &table);
            let stats = scene.anim_stats();
            let cap = ragdoll_cap(tier);
            assert!(
                stats.ragdolls <= cap && stats.ragdolls_powered <= stats.ragdolls,
                "{tier:?} {tick}: {stats:?}"
            );
            assert_eq!(stats.ragdolls_lost, 0, "{tier:?} at tick {tick}");
            most = most.max(stats.ragdolls_powered);
            held_for += stats.ragdolls_powered;
            started += stats.ragdolls_powered_started;
            refused += stats.ragdolls_powered_refused;
            late += stats.ragdolls_powered_late;
            forced_back += stats.ragdolls_powered_forced;
        }
        assert_eq!((most, started, refused), (forced, forced, 0), "{tier:?}");
        assert_eq!(scene.anim_stats().ragdolls, 0, "{tier:?}: handed back");
        assert!(held_for > 8, "{tier:?}: held {held_for} frames");
        eprintln!("{tier:?}: {started} powered for {held_for} frames, {late} late, {forced_back} forced");
        // Back on its pose within its count, and handed back before its move ends.
        assert_eq!((late, forced_back), (0, 0), "{tier:?}: none late, none forced");

        // Another playing asks again.
        assert_eq!(force_heavies(&scene, &mut sim), forced);
        let mut again = 0;
        for _ in 0..4 {
            step(&mut scene, &mut sim, &cast, &table);
            again += scene.anim_stats().ragdolls_powered_started;
        }
        assert_eq!(again, forced, "{tier:?}: a new playing starts again");
    }

    // No room: refused and counted, within the ragdolls refused.
    let (mut scene, mut sim, cast) = crowd(&table, crate::arena::FIGHT_SCENARIO);
    scene.scene.ragdoll_slots_mut().set_cap(0);
    let forced = force_heavies(&scene, &mut sim);
    let (mut refused, mut powered_refused) = (0, 0);
    for _ in 0..4 {
        step(&mut scene, &mut sim, &cast, &table);
        let stats = scene.anim_stats();
        assert_eq!(stats.ragdolls, 0);
        refused += stats.ragdolls_refused;
        powered_refused += stats.ragdolls_powered_refused;
    }
    assert_eq!((refused, powered_refused), (forced, forced), "once a playing");

    // Off, the graph plays them alone.
    let (mut scene, mut sim, cast) = crowd(&table, crate::arena::FIGHT_SCENARIO);
    scene.show.set_powered_reactions(false);
    force_heavies(&scene, &mut sim);
    for _ in 0..30 {
        step(&mut scene, &mut sim, &cast, &table);
        let stats = scene.anim_stats();
        assert_eq!((stats.ragdolls, stats.ragdolls_powered_refused), (0, 0), "{stats:?}");
    }
}

/// A defeat while powered falls from where the body reels, its slot kept and the reaction counted forced
/// (M6 A12). A defeat's fall taking another fighter's powered slot is
/// `a_defeats_fall_takes_another_fighters_powered_slot`'s.
#[test]
fn a_defeat_falls_from_a_powered_reaction_and_takes_its_slot() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = crowd_on(TierId::MobileLow, &table, crate::arena::FIGHT_SCENARIO);
    force_heavies(&scene, &mut sim);
    for _ in 0..3 {
        step(&mut scene, &mut sim, &cast, &table);
    }
    assert_eq!(scene.anim_stats().ragdolls_powered, 1, "the cap of one is powered");
    scene.show.set_defeat_burst(&[sim.tick() + 1]);
    let (mut forced, mut falls) = (0, 0);
    for _ in 0..3 {
        step(&mut scene, &mut sim, &cast, &table);
        let stats = scene.anim_stats();
        forced += stats.ragdolls_powered_forced;
        falls = falls.max(stats.ragdolls - stats.ragdolls_powered);
        assert!(stats.ragdolls <= 1, "{stats:?}");
    }
    assert_eq!((forced, falls), (1, 1), "the reaction fell");
}

/// What enemy `index` draws: its pose's locals, to the bit.
fn pose_bits(scene: &Staged, index: usize) -> Vec<[u32; 10]> {
    let arena = scene.show.arena.as_ref().expect("built");
    let player = scene.graph_drawn(arena.entity(index)).expect("posed");
    player
        .pose()
        .locals()
        .iter()
        .map(|local| {
            let [tx, ty, tz] = local.translation.to_array().map(f32::to_bits);
            let [rx, ry, rz, rw] = local.rotation.to_array().map(f32::to_bits);
            let [sx, sy, sz] = local.scale.to_array().map(f32::to_bits);
            [tx, ty, tz, rx, ry, rz, rw, sx, sy, sz]
        })
        .collect()
}

/// A knockdown's `recover` starts on the simulation's tick (M6 A12): the warrior knocked down with its
/// reaction powered, and the same fight with powered reactions off (A8's path), step for step. `recover`
/// forced at 58 (where `rise` first cancels into it), the drives long done, and at 30, two ticks past the
/// landing with the drives still pulling it back (handed back that frame, counted forced): on the frame its
/// move starts, the warrior's pose is the off run's to the bit. Left lying, its pose is the off run's from
/// the frame it is handed back, within the count from its landing.
#[test]
fn a_knockdowns_recover_shows_the_graphs_pose_on_its_tick() {
    use sapphire_core::Name;
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let reactions = sapphire_anim::RagdollReactions::shipped();
    let knockdown = Name::new("knockdown");
    for rise in [Some(58), Some(30), None] {
        let (mut on, mut sim, cast) = crowd(&table, crate::arena::FIGHT_SCENARIO);
        let (mut off, _, _) = crowd(&table, crate::arena::FIGHT_SCENARIO);
        off.show.set_powered_reactions(false);
        let warrior = {
            let arena = on.show.arena.as_ref().expect("built");
            (1..arena.fighter_count()).find(|&index| force_heavy(&on, &mut sim, index)).expect("a warrior")
        };
        let id = on.show.arena.as_ref().expect("built").actor_of(warrior).expect("an actor");
        let (mut recovered, mut handed_back, mut forced, mut landing) = (None, None, 0, None);
        for tick in 0..120 {
            sim.step(&TickActions::NEUTRAL);
            for scene in [&mut on, &mut off] {
                scene.follow_simulation(&sim, &cast);
                scene.animate_fighters(&table, &table, 1.0);
            }
            let stats = on.anim_stats();
            forced += stats.ragdolls_powered_forced;
            assert_eq!(stats.ragdolls_powered_late, 0, "{rise:?} at tick {tick}: late");
            let current = sim.actor(id).and_then(|actor| actor.moves.current);
            let at =
                current.map_or(0.0, |current| sapphire_stage::anim_graph::duration_ticks(current.elapsed));
            let name = current.map(|current| current.name);
            if handed_back.is_none() && stats.ragdolls_powered == 0 {
                handed_back = Some((tick, at));
            }
            if name == Some(knockdown) {
                if at >= 28.0 {
                    landing = landing.or(Some(tick));
                }
                if handed_back.is_some() {
                    let (on, off) = (pose_bits(&on, warrior), pose_bits(&off, warrior));
                    assert!(on == off, "{rise:?}: handed back, the off run's pose at tick {tick}");
                }
                if rise.is_some_and(|rise| at >= f64::from(rise)) {
                    sim.force_move(id, Name::new("recover"));
                }
            } else if recovered.is_none() && rise.is_some() {
                assert_eq!(name, Some(Name::new("recover")), "{rise:?}");
                assert_eq!(stats.ragdolls_powered, 0, "{rise:?}: handed back on recover's tick");
                let (on, off) = (pose_bits(&on, warrior), pose_bits(&off, warrior));
                assert!(on == off, "{rise:?}: recover's first frame is the graph's pose");
                recovered = Some(tick);
            }
        }
        let (tick, at) = handed_back.expect("handed back");
        eprintln!(
            "recover at {rise:?}: handed back at tick {tick}, {at} into its move; landed at tick {landing:?}"
        );
        match rise {
            Some(30) => assert_eq!(forced, 1, "drives still pulling at 30: handed back forced"),
            _ => {
                assert_eq!(forced, 0, "{rise:?}: back on its own");
                let count = reactions.from_landing.count + reactions.hand_back;
                assert!(
                    at <= 28.0 + f64::from(count),
                    "{rise:?}: handed back at {at}, past the landing's count"
                );
            }
        }
        assert!(rise.is_none() || recovered.is_some(), "{rise:?}: never recovered");
    }
}

/// A defeat's fall takes another fighter's powered reaction's slot when the cap is full (M6 A12): the patrol's
/// warriors on each tier, all but the first knocked down, as many held powered as the cap allows; then a burst
/// of defeats. On Mobile-Low (a cap of one) the first's fall takes the reeling second's slot; on every tier
/// the burst ends with its cap of falls and no powered reaction, every one held counted forced.
#[test]
fn a_defeats_fall_takes_another_fighters_powered_slot() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    for tier in TierId::ALL {
        let cap = ragdoll_cap(tier);
        let (mut scene, mut sim, cast) = crowd_on(tier, &table, "nav-patrol");
        let enemies = scene.show.arena.as_ref().expect("built").fighter_count() - 1;
        let knocked = (2..=enemies).filter(|&index| force_heavy(&scene, &mut sim, index)).count() as u32;
        assert!(knocked >= 1 && enemies >= 2, "{tier:?}: {knocked} of {enemies} knocked down");
        for _ in 0..3 {
            step(&mut scene, &mut sim, &cast, &table);
        }
        let powered = scene.anim_stats().ragdolls_powered;
        assert_eq!(powered, knocked.min(cap), "{tier:?}: as many powered as the cap holds");
        scene.show.set_defeat_burst(&[sim.tick() + 1]);
        let (mut forced, mut falls) = (0, 0);
        for _ in 0..3 {
            step(&mut scene, &mut sim, &cast, &table);
            let stats = scene.anim_stats();
            assert!(stats.ragdolls <= cap, "{tier:?}: {stats:?}");
            forced += stats.ragdolls_powered_forced;
            falls = falls.max(stats.ragdolls - stats.ragdolls_powered);
        }
        let falling = (enemies as u32).min(cap);
        assert_eq!((falls, forced), (falling, powered), "{tier:?}: falls and reactions forced");
        assert_eq!(scene.anim_stats().ragdolls_powered, 0, "{tier:?}");
    }
}

/// The clip a blow cuts to in [`thrown_graph`], and the pose it holds: hips back and spine bent, well off standing.
const THROWN_CLIP: AssetId = AssetId::from_bytes([6; 16]);

fn thrown_clip() -> Clip {
    let mut clip = clip();
    clip.name = "thrown".into();
    let bent = PackedRotation::encode(Quat::from_rotation_x(-0.6).to_array());
    clip.rotation_keys[0] = bent;
    clip.rotation_keys[1] = bent;
    let hips = [0.0, 0.8, -0.3];
    let range = VectorRange::enclosing([hips, [0.0; 3]]);
    clip.translations[0].range = range;
    clip.vector_keys[0] = range.encode(hips);
    clip.vector_keys[1] = range.encode(hips);
    clip
}

/// A graph standing on the test's clip that cuts to `thrown` for a heavy blow, over 2 ticks.
fn thrown_graph() -> GraphProgram {
    let mut graph = sapphire_anim::AnimGraph::from_document(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [
                (name: "turn", source: "15af86bb-67b3-4208-bc54-1618aabf450b"),
                (name: "thrown", source: "5b0e7d2c-8a14-4f39-b6c1-2e9d3f7a4c58"),
            ],
            locomotion: (
                start: "ground",
                states: [(name: "ground", plays: Clip(clip: "turn", looping: true))],
            ),
            combat: (decay: 2, exit: 5, moves: [
                (move: "stagger_heavy", clip: "thrown"),
                (move: "knockdown", clip: "thrown"),
            ]),
        ))"#,
    )
    .expect("a good document");
    graph.resolve(|clip| if clip.name == "thrown" { THROWN_CLIP } else { GRAPH_CLIP });
    graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles")
}

/// The rates a throw must agree at, in ticks a frame: 15, 30, 60 and 144 frames a second, and one whose frames are of
/// every length.
const RATES: [&[f64]; 5] = [&[4.0], &[2.0], &[1.0], &[60.0 / 144.0], &[0.4, 1.3, 2.1, 0.7, 3.2]];

/// Where the first enemy's ragdoll has its bodies on the frame it starts and a little after, drawn with frames of
/// `lengths` in turn. A heavy blow strikes it, which fells it if `falls`: then a little after is six ticks into the
/// fall. If it only reels, its hips stay with its graph's, so it's eight ticks after the blow, whenever it was drawn.
fn sets_off(lengths: &[f64], falls: bool) -> (Vec<Vec3>, Vec<Vec3>) {
    const STRUCK: u32 = 21;
    let (standing, thrown) =
        (clip().to_cooked().expect("cooked"), thrown_clip().to_cooked().expect("cooked"));
    let clips = [(GRAPH_CLIP, &standing), (THROWN_CLIP, &thrown)];
    let table =
        ClipTable::new(0, clips.map(|(id, clip)| (id, Some(Clip::read(clip).expect("valid")))).into_iter());
    let graph = thrown_graph();
    let (mut scene, mut sim, cast) = fighting_on(
        driver_of(&table, &graph).with_right_hand(1),
        driver_of(&table, &graph),
        crate::arena::FIGHT_SCENARIO,
    );
    scene.scene.set_motion_tier(TierId::DesktopHigh);
    sim.step(&TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    stock(&mut scene);
    let (mut at, mut steps, mut first) = (0.0_f64, 1, None);
    let mut before: Option<(f64, Vec<Vec3>)> = None;
    for length in lengths.iter().cycle() {
        at += length;
        while f64::from(steps) < at.floor() + 1.0 {
            steps += 1;
            if steps == STRUCK {
                if falls {
                    scene.show.set_defeat_burst(&[sim.tick() + 1]);
                }
                assert!(force_heavies(&scene, &mut sim) > 0);
            }
            sim.step(&TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
        }
        assert!(steps < 90, "nobody's ragdoll started");
        scene.animate_fighters(&table, &table, at.fract() as f32);
        let Some((_, fall)) = scene.show.falls.held().next().filter(|(_, fall)| fall.is_active()) else {
            continue;
        };
        assert_eq!(fall.is_powered(), !falls);
        let bodies: Vec<Vec3> = fall.ragdoll().bodies().map(|(place, _)| place).collect();
        let (from, _) = first.get_or_insert_with(|| (at, bodies.clone()));
        let end = if falls { *from + 6.0 } else { f64::from(STRUCK) + 7.0 };
        if at >= end - 1e-6 {
            // Part of the way there from the frame before, for frames that don't end on it.
            let (then, was) = before.expect("a frame before");
            let share = ((end - then) / (at - then)) as f32;
            let places = was.iter().zip(&bodies).map(|(was, is)| was.lerp(*is, share)).collect();
            return (first.expect("it started").1, places);
        }
        before = Some((at, bodies));
    }
    unreachable!("the lengths go round")
}

/// A fight's enemy that falls, or reels on a powered ragdoll, sets off as fast at any frame rate, though the blow cuts
/// its graph to another pose on the frame it starts on: its bodies move as they did before the blow, not as far as that
/// clip put them in one frame.
#[test]
fn a_fighters_ragdoll_sets_off_as_fast_at_any_frame_rate() {
    for falls in [true, false] {
        let went = RATES.map(|lengths| sets_off(lengths, falls));
        let (even_start, even) = &went[2];
        for (lengths, (start, places)) in RATES.iter().zip(&went) {
            for (body, place) in places.iter().enumerate() {
                let far = even[body] - even_start[body];
                let off = if falls { *place - start[body] - far } else { *place - even[body] };
                let off = off.length() / far.length();
                assert!(off < 0.05, "falls {falls}, frames of {lengths:?} ticks: body {body} is {off} off");
            }
        }
    }
}
