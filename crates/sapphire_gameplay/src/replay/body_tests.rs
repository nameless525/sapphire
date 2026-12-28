//! Body compatibility with project scenarios, published replays and arena restarts.

#[path = "../../../sapphire_simulation/tests/support/body.rs"]
mod fixtures;

use std::path::Path;

use sapphire_body_pose::{FootSettings, LookSettings};
use sapphire_core::{Name, alloc};
use sapphire_math::Vec3;

use self::fixtures::{
    HUMANOID, assert_no_fixed_allocations, humanoid_assets, test_assets, test_assets_with_joint, test_options,
};
use super::{
    ARCHITECTURE, ChecksumFile, LiveMoves, Player, Replay, SCENARIOS, checksums_file_name, find_scenario,
};
use crate::body::{BodyProfile, BodyProfileOptions, BodyTuning};
use crate::{
    ActorId, ActorSpawn, OverheadShadowResult, OverheadShadowShape, ShadowCapsule, ShadowEndpoint, SimConfig,
    Simulation, Stick, TickActions,
};

/// `melee`'s first two fighters, on its floor, as humanoid bodies looking at each other, on a fight started
/// on `tuning` as a game's document starts one: its `tables_hash`, and both bodies' receipts after each
/// of `ticks` steps.
fn humanoid_fight(tuning: BodyTuning, ticks: u32) -> (u64, Vec<[u64; 2]>) {
    let scenario = find_scenario(&SCENARIOS, "melee").unwrap();
    let mut live = LiveMoves::default();
    live.set_bodies(tuning);
    let (mut sim, cast) = live.start(scenario, scenario.config).unwrap();
    let pair = [cast[0], cast[1]];
    for (index, actor) in pair.into_iter().enumerate() {
        let options = BodyProfileOptions {
            tuning: sim.body_tuning(),
            // Its soles 4 cm over its root, as a capsule's round foot leaves them on a slope (sim.md), so the
            // feet have ground to reach for and the hips somewhere to go.
            floor: 0.04,
            contact_joints: &["hips"],
            look_height: 1.5,
            look_weight: 1.0,
            ..test_options(1.0)
        };
        let profile = BodyProfile::bind_named(humanoid_assets(), &HUMANOID, Vec3::Y * 0.05, options).unwrap();
        sim.attach_body(actor, Some(pair[1 - index]), profile).unwrap();
    }
    let receipts = (0..ticks)
        .map(|_| {
            sim.step(&TickActions::NEUTRAL);
            pair.map(|actor| sim.body_receipt(actor).expect("published").2)
        })
        .collect();
    (sim.tables_hash(), receipts)
}

/// The fixture numbers [`FootSettings::default`] and [`LookSettings::default`], which the bodies ran on
/// until M3 S3b gave the simulation a table.
fn fixture_tuning() -> BodyTuning {
    BodyTuning { feet: FootSettings::default(), look: LookSettings::default() }
}

/// Taking the table from a document moved no body: the shipped one poses every tick of a fight as the
/// numbers the bodies ran on before did. This holds the document to those numbers, so a deliberate retune of
/// `default_body.ron` ends this test, and moves every replay's hash as well.
#[test]
fn the_shipped_table_poses_the_bodies_as_the_numbers_they_ran_on_before() {
    let (shipped_hash, shipped) = humanoid_fight(*BodyTuning::shipped(), 90);
    let (fixture_hash, fixture) = humanoid_fight(fixture_tuning(), 90);
    assert_eq!(shipped, fixture);
    assert_eq!(shipped_hash, fixture_hash);
}

/// A game's own feet or look reach its bodies, and its replays' hash, so a file recorded on other numbers
/// refuses rather than plays on.
#[test]
fn a_foot_or_look_number_moves_the_tables_hash_and_the_bodies() {
    let (hash, receipts) = humanoid_fight(*BodyTuning::shipped(), 90);
    type Edit = fn(&mut BodyTuning);
    let edits: [(&str, Edit); 2] = [
        // Less than the 4 cm its feet reach down for.
        ("feet.max_drop", |tuning| tuning.feet.max_drop = 0.02),
        // Each turns more than this to the other.
        ("look.yaw_limit", |tuning| tuning.look.yaw_limit = 0.2),
    ];
    for (name, edit) in edits {
        let mut tuning = *BodyTuning::shipped();
        edit(&mut tuning);
        let (edited_hash, edited) = humanoid_fight(tuning, 90);
        assert_ne!(edited_hash, hash, "{name}");
        for body in 0..2 {
            assert!(receipts.iter().zip(&edited).any(|(a, b)| a[body] != b[body]), "{name}: body {body}");
        }
    }
}

#[test]
fn teleports_and_zone_arrivals_cut_the_body_before_another_step() {
    let scenario = find_scenario(&SCENARIOS, "zone-trip").unwrap();
    let (mut sim, cast) = scenario.start(scenario.config).unwrap();
    let actor = cast[0];
    sim.attach_body(actor, None, BodyProfile::bind(test_assets(), test_options(1.0)).unwrap()).unwrap();
    let mut sample = sim.body_sample_buffer(actor).unwrap();
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.read_body(actor, 1.0, &mut sample));
    sim.teleport(actor, crate::Place { position: Vec3::X * 8.0, yaw: 0.0 }).unwrap();
    for arrival in [false, true] {
        if arrival {
            sim.enter_zone(crate::replay::HUB_FROM_GROUND, actor).unwrap();
        }
        assert!(!sim.read_body(actor, 1.0, &mut sample));
        sim.step(&TickActions::NEUTRAL);
        assert!(sim.read_body(actor, 0.5, &mut sample));
        let span = sample.span().unwrap();
        assert_eq!(span.before, span.after);
        assert_eq!(sample.root().translation, sim.actor(actor).unwrap().position);
    }
}

fn melee_sweep() -> (Player, Player, ChecksumFile) {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays");
    let bytes = std::fs::read(directory.join("melee-sweep.sreplay")).unwrap();
    let text = std::fs::read_to_string(directory.join(checksums_file_name(ARCHITECTURE))).unwrap();
    let recorded = ChecksumFile::parse(&text).unwrap();
    let replay = Replay::decode(&bytes).unwrap();
    let baseline = Player::new(replay.clone(), &SCENARIOS).unwrap();
    let observed = Player::new(replay, &SCENARIOS).unwrap();
    (baseline, observed, recorded)
}

#[test]
fn enabled_read_only_body_pair_preserves_melee_sweep_replay() {
    let (mut legacy, mut attached, recorded) = melee_sweep();
    assert!(alloc::is_installed());
    let actors: [ActorId; 2] = attached.cast()[..2].try_into().unwrap();
    for (index, actor) in actors.into_iter().enumerate() {
        let profile = BodyProfile::bind(test_assets(), test_options(1.0)).unwrap();
        attached.simulation_mut().attach_body(actor, Some(actors[1 - index]), profile).unwrap();
    }
    assert_eq!(legacy.simulation().checksum(), attached.simulation().checksum_without_body());
    while legacy.step() {
        assert!(attached.step());
        let tick = legacy.simulation().tick();
        assert_eq!(
            legacy.simulation().checksum(),
            attached.simulation().checksum_without_body(),
            "ordinary gameplay differs at melee-sweep step {tick}",
        );
        if tick == 1 {
            assert!(actors.into_iter().all(|actor| attached.simulation().body_receipt(actor).is_some()));
        }
        assert_no_fixed_allocations(attached.simulation(), "body");
    }
    assert!(!attached.step());
    assert_eq!(legacy.simulation().tick(), 1200);
    assert_eq!(recorded.get("melee-sweep").unwrap().first_difference(&legacy.finish().trail), None);
}

#[test]
fn attaching_the_shadow_preserves_the_frozen_melee_sweep_schedule() {
    let (mut baseline, mut shadowed, recorded) = melee_sweep();
    let actors: [ActorId; 2] = shadowed.cast()[..2].try_into().unwrap();
    assert!(alloc::is_installed());
    bind_test_shadow(shadowed.simulation_mut(), actors);
    while baseline.step() {
        assert!(shadowed.step());
        let sim = shadowed.simulation();
        assert_eq!(sim.overhead_shadow(), Some(OverheadShadowResult::Inactive));
        assert_eq!(
            baseline.simulation().checksum(),
            sim.checksum_without_body(),
            "ordinary gameplay differs at melee-sweep step {}",
            sim.tick(),
        );
        assert_no_fixed_allocations(sim, "attached shadow");
    }
    assert!(!shadowed.step());
    assert_eq!(baseline.simulation().tick(), 1200);
    assert_eq!(recorded.get("melee-sweep").unwrap().first_difference(&baseline.finish().trail), None);
}

fn bind_test_shadow(sim: &mut Simulation, actors: [ActorId; 2]) {
    for (index, name) in ["root", "handslot.r"].into_iter().enumerate() {
        let options = BodyProfileOptions { contact_joints: &[name], ..test_options(1.0) };
        let profile = BodyProfile::bind(test_assets_with_joint(name), options).unwrap();
        sim.attach_body(actors[index], Some(actors[1 - index]), profile).unwrap();
    }
    let point = |local| ShadowEndpoint { joint: 0, name: Name::new("root"), local };
    let shape = OverheadShadowShape {
        socket: 0,
        bracket: crate::OverheadShadowBracket::Strict,
        warrior_scale: 1.0,
        heroine_scale: 1.0,
        steel_vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
        steel_triangles: vec![[0, 1, 2]],
        anatomy: vec![ShadowCapsule { ends: [point(Vec3::ZERO), point(Vec3::Y)], radius: 0.1 }],
    };
    assert!(sim.attach_overhead_shadow(actors[1], actors[0], shape));
}

#[test]
fn restarting_clears_the_previous_overhead_result_before_tick_one() {
    let mut arena = crate::replay::PreparedFight::new(false)
        .unwrap()
        .start_resettable_with_setup(Default::default(), &LiveMoves::default(), |sim, cast| {
            bind_test_shadow(sim, cast[..2].try_into().unwrap());
            assert!(sim.force_move(cast[1], Name::new("overhead")));
            Ok(())
        })
        .unwrap();
    let idle = Some(OverheadShadowResult::Inactive);
    for _ in 0..80 {
        arena.step(&TickActions::NEUTRAL);
        if arena.overhead_shadow() != idle {
            break;
        }
    }
    assert_ne!(arena.overhead_shadow(), idle);
    arena.restart().unwrap();
    assert_eq!(arena.overhead_shadow(), idle);
}

#[test]
fn active_overhead_shadow_has_no_fixed_step_allocations() {
    let scenario = find_scenario(&SCENARIOS, "arena-fight").unwrap();
    let (mut baseline, baseline_cast) = scenario.start(scenario.config).unwrap();
    let (mut shadowed, cast) = scenario.start(scenario.config).unwrap();
    assert_eq!(baseline_cast, cast);
    let actors = cast[..2].try_into().unwrap();
    assert!(alloc::is_installed());
    bind_test_shadow(&mut shadowed, actors);
    for sim in [&mut baseline, &mut shadowed] {
        assert!(sim.force_move(actors[1], Name::new("overhead")));
    }

    let mut queried = 0;
    for tick in 1..=80 {
        baseline.step(&TickActions::NEUTRAL);
        shadowed.step(&TickActions::NEUTRAL);
        assert_eq!(
            baseline.checksum(),
            shadowed.checksum_without_body(),
            "ordinary gameplay differs at overhead step {tick}",
        );
        assert_no_fixed_allocations(&shadowed, "active overhead shadow");
        queried += usize::from(matches!(
            shadowed.overhead_shadow(),
            Some(OverheadShadowResult::Separated { probes: 1.. } | OverheadShadowResult::Witness { .. }),
        ));
    }
    assert!(queried > 0, "the fixture never reached a real overhead geometry query");
}

#[test]
fn forming_a_party_cuts_a_benched_body_even_when_it_swaps_in_next_step() {
    let mut sim = Simulation::new(SimConfig::default());
    let moves = sapphire_moves::MoveSetDocument::parse(
        r#"(type: "sapphire::moves::MoveSetDocument", version: 1, data: (
            intents: [(name: "swap", button: Swap, buffer: 12, priority: 4)],
            moves: [(name: "swap_in", startup: 1, active: 1, recovery: 1)],
        ))"#,
    )
    .unwrap()
    .compile()
    .unwrap();
    let moves = Some(sim.add_move_set(moves));
    let lead = sim.spawn(ActorSpawn { position: -3.0 * Vec3::X, moves, ..ActorSpawn::default() }).unwrap();
    let actor = sim.spawn(ActorSpawn { position: 2.0 * Vec3::X, moves, ..ActorSpawn::default() }).unwrap();
    sim.attach_body(actor, None, BodyProfile::bind(test_assets(), test_options(1.0)).unwrap()).unwrap();
    let mut sample = sim.body_sample_buffer(actor).unwrap();
    for _ in 0..2 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert!(sim.read_body(actor, 1.0, &mut sample));
    assert_eq!(sample.root().translation, 2.0 * Vec3::X);

    sim.form_party(&[lead, actor], crate::replay::PARTY_TUNING).unwrap();
    assert!(sim.actor(actor).unwrap().off_field);
    assert!(!sim.read_body(actor, 1.0, &mut sample));
    let mut actions = TickActions::NEUTRAL;
    actions.set(lead, crate::ActorActions { buttons: crate::Buttons::SWAP, stick: Stick::CENTER }).unwrap();
    sim.step(&actions);
    assert_eq!(sim.party().active(), Some(actor));
    assert!(sim.read_body(actor, 0.25, &mut sample));
    let span = sample.span().unwrap();
    assert_eq!(span.before, span.after);
    assert_eq!(span.after.generation, 1);
    assert_eq!(sample.root().translation, -3.0 * Vec3::X);
}
