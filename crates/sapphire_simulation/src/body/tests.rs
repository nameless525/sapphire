#[path = "../../tests/support/body.rs"]
mod fixtures;

use sapphire_assets::CpuResident;
use sapphire_assets::clip::{Clip, DEFAULT_RATE};
use sapphire_assets::graph::v2::{AnimGraph, Target};
use sapphire_assets::rig::{CharacterRig, HumanBone};
use sapphire_core::Name;
use sapphire_core::alloc::{self, AllocScope};

use self::fixtures::{
    HUMANOID, assert_no_fixed_allocations, humanoid_assets, id, test_assets, test_assets_with_joint,
    test_graph, test_options,
};
use super::*;
use crate::checksum::legacy_state;
use crate::{
    ActorSpawn, ActorTransform, CombatSet, OverheadBindError, OverheadShadowShape, ShadowCapsule,
    ShadowEndpoint, SimConfig, Simulation, TickActions,
};

fn with_body(scale: f32) -> (Simulation, ActorId) {
    let mut sim = Simulation::new(SimConfig::default());
    let actor = sim.spawn(ActorSpawn::default()).unwrap();
    sim.attach_body(actor, None, BodyProfile::bind(test_assets(), test_options(scale)).unwrap()).unwrap();
    (sim, actor)
}

#[test]
fn fixed_body_profile_binds_exact_cooked_ids_and_policy() {
    let profile = BodyProfile::bind(test_assets(), test_options(1.0)).unwrap();
    let same = BodyProfile::bind(test_assets(), test_options(1.0)).unwrap();
    let changed = BodyProfile::bind(test_assets(), test_options(1.1)).unwrap();
    assert_eq!(profile.fingerprint(), same.fingerprint());
    assert_ne!(profile.fingerprint(), changed.fingerprint());
    let mut wrong = test_assets();
    wrong.graph.clips[0].0 = id(4);
    assert!(matches!(BodyProfile::bind(wrong, test_options(1.0)), Err(BodyBindError::Clips)));
    let mut wrong = test_assets();
    wrong.graph.skeleton_id = id(4);
    assert!(matches!(BodyProfile::bind(wrong, test_options(1.0)), Err(BodyBindError::ClipSkeleton(_))));
}

/// A fixed body binds a program compiled for the fixed step, as the cook writes every graph, and refuses
/// one compiled for presentation as an error, never a panic (M6 A5c).
#[test]
fn fixed_body_refuses_a_program_compiled_for_presentation() {
    let graph = test_graph();
    let mut assets = test_assets();
    assets.graph.graph = CpuResident::from_cooked(graph.compile().unwrap().to_cooked().unwrap()).unwrap();
    assert!(matches!(
        BodyProfile::bind(assets, test_options(1.0)),
        Err(BodyBindError::GraphBind(sapphire_body_pose::GraphBindError::PresentationProgram))
    ));
}

/// A graph's eyes are presentation's alone (M6 A22): a body binds a graph with eyes though its rig has
/// no look-at, named or cooked, and they leave its fingerprint, which a change to what the fixed step
/// plays still moves.
#[test]
fn the_eyes_bind_nothing_in_the_fixed_step_and_leave_the_fingerprint() {
    let with = |change: &dyn Fn(&mut AnimGraph)| {
        let mut graph = test_graph();
        change(&mut graph);
        let mut assets = test_assets();
        assets.graph.graph =
            CpuResident::from_cooked(graph.compile_for(Target::Simulation).unwrap().to_cooked().unwrap())
                .unwrap();
        assets
    };
    let eyes = |graph: &mut AnimGraph| {
        graph.eyes = Some(sapphire_assets::graph::Eyes {
            reach: [12.0, 6.0],
            hold: [30, 150],
            speed: 6.0,
            blink_chance: 0.0,
        });
    };
    let plain = BodyProfile::bind(with(&|_| {}), test_options(1.0)).unwrap();
    let eyed = BodyProfile::bind(with(&eyes), test_options(1.0)).expect("no look-at, and it binds");
    assert_eq!(plain.fingerprint(), eyed.fingerprint());
    let options = BodyProfileOptions { grounded_gather: false, ..test_options(0.8) };
    BodyProfile::bind_named(with(&eyes).graph, &[(HumanBone::Hips, 0)], Vec3::Y, options)
        .expect("a named body binds a graph with eyes");
    let held = |graph: &mut AnimGraph| {
        graph.machines[0].states[0].plays =
            sapphire_assets::graph::v2::Motion::Clip { clip: "idle".to_owned(), looping: false, sync: None };
    };
    let held = BodyProfile::bind(with(&held), test_options(1.0)).unwrap();
    assert_ne!(plain.fingerprint(), held.fingerprint(), "a state that plays otherwise moves it");
}

#[test]
fn fixed_body_blinks_change_the_published_eyelids_but_neither_endpoint_checksum() {
    use sapphire_assets::graph::Blink;
    use sapphire_assets::rig::{Expression, ExpressionOverride, ExpressionPreset, MorphTargetWeight};

    let run = |close, base| {
        let mut graph = test_graph();
        graph.blink = Some(Blink { expression: "blink".into(), every: [30, 30], close, hold: 1, open: 2 });
        let mut assets = test_assets();
        assets.graph.graph =
            CpuResident::from_cooked(graph.compile_for(Target::Simulation).unwrap().to_cooked().unwrap())
                .unwrap();
        let rig = CharacterRig {
            joint_count: 1,
            morph_target_count: 1,
            expressions: vec![Expression {
                name: "blink".into(),
                preset: Some(ExpressionPreset::Blink),
                binary: false,
                override_blink: ExpressionOverride::None,
                override_look_at: ExpressionOverride::None,
                override_mouth: ExpressionOverride::None,
                morph_targets: vec![MorphTargetWeight { target: 0, weight: 1.0 }],
                material_colors: vec![],
                texture_transforms: vec![],
            }],
            ..Default::default()
        };
        assets.rig = CpuResident::from_cooked(rig.to_cooked().unwrap()).unwrap();
        let options = BodyProfileOptions { morphs: &[("eyelid".into(), base)], ..test_options(1.0) };
        let profile = BodyProfile::bind(assets, options).unwrap();
        let fingerprint = profile.fingerprint();
        let mut sim = Simulation::new(SimConfig::default());
        let actor = sim.spawn(ActorSpawn::default()).unwrap();
        sim.attach_body(actor, None, profile).unwrap();
        let entity = sim.world().resource::<ActorTable>().entity(actor).unwrap();
        let mut sample = sim.body_sample_buffer(actor).unwrap();
        let mut checksums = Vec::new();
        let mut eyelids = Vec::new();
        for tick in 0..75 {
            if tick == 1 {
                sim.ecs_mut().world_mut().get_mut::<EntityClock>(entity).unwrap().0.apply_hitstop(2);
            }
            if tick == 34 {
                sim.cut_body(actor);
            }
            sim.step(&TickActions::NEUTRAL);
            assert!(sim.read_body(actor, 0.5, &mut sample));
            checksums.push(sim.checksum());
            eyelids.push(sample.morphs().1[0]);
        }
        ((fingerprint, sim.tables_hash(), checksums), eyelids)
    };
    let (fast, first) = run(2, 0.1);
    let (slow, second) = run(4, 0.1);
    assert_ne!(first, second);
    assert_eq!(fast, slow);
    assert_ne!(fast.0, run(2, 0.2).0.0);
}

/// A graph's fit is presentation's alone (M6 A7): a body binds a graph with one, its lean too (M6 A7b), though
/// its rig has no legs to fit or spine to lean, named or cooked, and it leaves the body's fingerprint.
#[test]
fn the_fit_binds_nothing_in_the_fixed_step_and_leaves_the_fingerprint() {
    let with = |fit: bool| {
        let mut graph = test_graph();
        graph.fit = fit.then_some(sapphire_assets::graph::Fit {
            stride: [0.5, 2.5],
            orient: 35.0,
            lean: Some(sapphire_assets::graph::FitLean { accel: 1.5, turn: 4.0, most: 12.0 }),
        });
        let program = graph.compile_for(Target::Simulation).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(program.fit.is_some(), fit, "the document's fit is the program's");
        let mut assets = test_assets();
        assets.graph.graph = CpuResident::from_cooked(program.to_cooked().unwrap()).unwrap();
        assets
    };
    let plain = BodyProfile::bind(with(false), test_options(1.0)).unwrap();
    let fitted = BodyProfile::bind(with(true), test_options(1.0)).expect("no legs, and it binds");
    assert_eq!(plain.fingerprint(), fitted.fingerprint());
    let options = BodyProfileOptions { grounded_gather: false, ..test_options(0.8) };
    BodyProfile::bind_named(with(true).graph, &[(HumanBone::Hips, 0)], Vec3::Y, options)
        .expect("a named body binds a graph with a fit");
}

/// A graph's events are presentation's alone (M6 A6): a body binds a graph with footsteps and a clip's own
/// event, and they leave its fingerprint, its program sending none.
#[test]
fn the_events_bind_nothing_in_the_fixed_step_and_leave_the_fingerprint() {
    use sapphire_assets::graph::v2::{Contact, EventSource, Foot, FootContact, GraphEvent};
    let with = |events: bool| {
        let mut graph = test_graph();
        if events {
            let event = |name: &str, from| GraphEvent { name: name.to_owned(), from, min_weight: 0.5 };
            graph.events = vec![
                event(
                    "footstep_left",
                    EventSource::Foot(FootContact { foot: Foot::Left, contact: Contact::Down }),
                ),
                event(
                    "footstep_right",
                    EventSource::Foot(FootContact { foot: Foot::Right, contact: Contact::Down }),
                ),
                event("swish", EventSource::Clip("swish".to_owned())),
            ];
        }
        let program = graph.compile_for(Target::Simulation).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            program.events.len(),
            if events { 3 } else { 0 },
            "the document's events are the program's"
        );
        let mut assets = test_assets();
        assets.graph.graph = CpuResident::from_cooked(program.to_cooked().unwrap()).unwrap();
        assets
    };
    let plain = BodyProfile::bind(with(false), test_options(1.0)).unwrap();
    let stepping = BodyProfile::bind(with(true), test_options(1.0)).expect("it binds");
    assert_eq!(plain.fingerprint(), stepping.fingerprint());
    let options = BodyProfileOptions { grounded_gather: false, ..test_options(0.8) };
    BodyProfile::bind_named(with(true).graph, &[(HumanBone::Hips, 0)], Vec3::Y, options)
        .expect("a named body binds a graph with events");
}

/// A move's side variants and a graph's impact are presentation's alone (M6 A8): a body binds a graph with
/// both (its rig has no spine to swing), and they leave its fingerprint, the variant's clip with them, while a
/// change to the row's own clip still moves it.
#[test]
fn side_variants_and_an_impact_bind_nothing_in_the_fixed_step_and_leave_the_fingerprint() {
    use sapphire_assets::graph::v2::{CombatLayer, Layer, LayerMotion, MoveRow, Side, Variant};
    use sapphire_assets::graph::{GraphClip, Impact, ImpactJoint};
    let clip = |name: &str, value: u8| GraphClip {
        name: name.to_owned(),
        source: id(value),
        clip: None,
        target: None,
        id: id(value),
    };
    let staggered = |variant: bool, impact: bool, row_clip: &str| {
        let mut graph = test_graph();
        graph.clips.push(clip("stagger", 3));
        if variant || row_clip == "stagger_behind" {
            graph.clips.push(clip("stagger_behind", 5));
        }
        let variants = if variant {
            vec![Variant { from: Side::Behind, clip: "stagger_behind".to_owned() }]
        } else {
            Vec::new()
        };
        let row = MoveRow {
            name: "stagger".to_owned(),
            clip: row_clip.to_owned(),
            mask: None,
            decay: None,
            variants,
        };
        match graph.layers.iter_mut().find_map(|layer| match &mut layer.plays {
            LayerMotion::Combat(combat) => Some(combat),
            _ => None,
        }) {
            Some(combat) => combat.moves.push(row),
            None => graph.layers.push(Layer {
                name: "combat".to_owned(),
                plays: LayerMotion::Combat(CombatLayer { decay: 3, exit: 6, moves: vec![row] }),
            }),
        }
        graph.impact = impact.then(|| Impact {
            joints: vec![ImpactJoint { bone: HumanBone::Spine, share: 1.0 }],
            frequency: 3.0,
            damping: 0.3,
            degrees: [4.0, 7.0, 11.0],
        });
        let mut assets = test_assets();
        let program = graph.compile_for(Target::Simulation).unwrap_or_else(|error| panic!("{error}"));
        assets.graph.clips = program
            .clip_ids()
            .map(|clip_id| {
                let clip = Clip {
                    name: format!("{clip_id}"),
                    skeleton: Some(id(2)),
                    joint_count: 1,
                    rate: DEFAULT_RATE,
                    ticks: 30,
                    ..Clip::default()
                };
                (clip_id, CpuResident::from_cooked(clip.to_cooked().unwrap()).unwrap())
            })
            .collect();
        assets.graph.graph = CpuResident::from_cooked(program.to_cooked().unwrap()).unwrap();
        BodyProfile::bind(assets, test_options(1.0)).unwrap_or_else(|error| panic!("{error}"))
    };
    let plain = staggered(false, false, "stagger");
    assert_eq!(plain.fingerprint(), staggered(true, false, "stagger").fingerprint(), "a variant leaves it");
    assert_eq!(plain.fingerprint(), staggered(false, true, "stagger").fingerprint(), "an impact leaves it");
    assert_eq!(plain.fingerprint(), staggered(true, true, "stagger").fingerprint());
    assert_ne!(
        plain.fingerprint(),
        staggered(false, false, "stagger_behind").fingerprint(),
        "the row's own clip is the fixed step's"
    );
}

#[test]
fn named_rig_identity_depends_on_joint_mappings_and_ignores_input_order() {
    let fingerprint = |bones: &[(HumanBone, usize)]| {
        let options = BodyProfileOptions { contact_joints: &["hips"], ..test_options(1.0) };
        BodyProfile::bind_named(humanoid_assets(), bones, Vec3::Y * 0.05, options).unwrap().fingerprint()
    };
    let mut reversed = HUMANOID;
    reversed.reverse();
    assert_eq!(fingerprint(&HUMANOID), fingerprint(&reversed));
    reversed[0].1 = 7;
    assert_ne!(fingerprint(&HUMANOID), fingerprint(&reversed));
}

/// A simulation's bodies all run on its one table: a profile bound on another is refused, and the table
/// can't change under a body or a step.
#[test]
fn a_body_binds_on_its_simulations_table_and_the_table_holds_from_then() {
    let mut other = *BodyTuning::shipped();
    other.feet.soften = 0.9;
    let mut sim = Simulation::new(SimConfig::default());
    let actor = sim.spawn(ActorSpawn::default()).unwrap();
    let elsewhere =
        BodyProfile::bind(test_assets(), BodyProfileOptions { tuning: other, ..test_options(1.0) });
    assert_eq!(sim.attach_body(actor, None, elsewhere.unwrap()), Err(BodyAttachError::Tuning));
    assert_eq!(sim.tune_bodies(other), Ok(true));
    assert_eq!(sim.tune_bodies(other), Ok(false), "the same table again changes nothing");
    let here = BodyProfile::bind(test_assets(), BodyProfileOptions { tuning: other, ..test_options(1.0) });
    sim.attach_body(actor, None, here.unwrap()).unwrap();
    assert_eq!(sim.tune_bodies(*BodyTuning::shipped()), Err(BodyAttachError::TableInUse));
    let mut stepped = Simulation::new(SimConfig::default());
    stepped.step(&TickActions::NEUTRAL);
    assert_eq!(stepped.tune_bodies(other), Err(BodyAttachError::TableInUse));
}

#[test]
fn fixed_body_is_ready_before_hits_and_reads_do_not_advance_it() {
    let (mut sim, actor) = with_body(1.0);
    let mut sample = sim.body_sample_buffer(actor).unwrap();
    assert!(!sim.read_body(actor, 1.0, &mut sample));
    sim.add_combat_system(CombatSet::Hits, move |world: &World| {
        let body = world.resource::<BodyAuthority>();
        let stamp = body.receipt(actor).expect("ready before hit resolution").0;
        assert_eq!(stamp.step, world.resource::<WorldClock>().0.ticks());
    });
    for _ in 0..4 {
        let allocations = AllocScope::begin();
        sim.step(&TickActions::NEUTRAL);
        let checksum = sim.checksum();
        for fraction in [0.0, 0.25, 0.6, 1.0, 0.25] {
            assert!(sim.read_body(actor, fraction, &mut sample));
            assert_eq!(sample.span().unwrap().after.step, sim.tick());
        }
        assert_eq!(sim.checksum(), checksum);
        assert!(!alloc::PER_THREAD_COUNTS || allocations.counts().allocations == 0);
    }
}

#[test]
fn fixed_body_cut_and_restart_do_not_publish_old_world_endpoints() {
    let (mut sim, actor) = with_body(1.0);
    let mut sample = sim.body_sample_buffer(actor).unwrap();
    for _ in 0..5 {
        sim.step(&TickActions::NEUTRAL);
    }
    let entity = sim.world().resource::<ActorTable>().entity(actor).unwrap();
    sim.cut_body(actor);
    sim.ecs_mut().world_mut().get_mut::<ActorTransform>(entity).unwrap().position = Vec3::X * 2.0;
    assert!(!sim.read_body(actor, 1.0, &mut sample));
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.read_body(actor, 0.25, &mut sample));
    let span = sample.span().unwrap();
    assert_eq!(span.before, span.after);
    assert_eq!(span.after.generation, 1);
    assert_eq!(sample.root().translation, Vec3::X * 2.0);

    sim.restart_builtin_fight(SimConfig::default());
    assert_eq!(sim.spawn(ActorSpawn::default()).unwrap(), actor);
    let (mut fresh, _) = with_body(1.0);
    assert_eq!(sim.checksum(), fresh.checksum());
    sim.step(&TickActions::NEUTRAL);
    fresh.step(&TickActions::NEUTRAL);
    assert_eq!(sim.checksum(), fresh.checksum());
    assert!(sim.read_body(actor, 0.25, &mut sample));
    let span = sample.span().unwrap();
    assert_eq!(span.before, span.after);
    assert_eq!(span.after.generation, 0);
    assert_eq!(sample.root().translation, Vec3::ZERO);

    assert!(sim.despawn(actor));
    assert!(!sim.read_body(actor, 1.0, &mut sample));
}

#[test]
fn fixed_body_uses_the_actors_frozen_and_fractional_clock() {
    let (mut sim, actor) = with_body(1.0);
    let entity = sim.world().resource::<ActorTable>().entity(actor).unwrap();
    let mut sample = sim.body_sample_buffer(actor).unwrap();
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.read_body(actor, 1.0, &mut sample));
    let initial = sample.span().unwrap().after;
    {
        let world = sim.ecs_mut().world_mut();
        let mut clock = world.get_mut::<EntityClock>(entity).unwrap();
        clock.0.push_scale(sapphire_time::ScaleSource::Debug, 250).unwrap();
        clock.0.apply_hitstop(2);
    }
    for expected_delta in [0, 0, 250, 250] {
        let previous = sample.span().unwrap().after;
        sim.step(&TickActions::NEUTRAL);
        assert!(sim.read_body(actor, 0.25, &mut sample));
        let now = sample.span().unwrap().after;
        assert_eq!(now.step, previous.step + 1);
        assert_eq!(now.owner_now.since(previous.owner_now).as_subticks(), expected_delta);
        assert_eq!(now.owner_now, sim.actor(actor).unwrap().clock_now);
    }
    assert_eq!(sample.span().unwrap().after.owner_now.since(initial.owner_now).as_subticks(), 500);
}

#[test]
fn named_body_without_morphs_binds_the_matching_stage_pose() {
    let assets = test_assets().graph;
    let mut stage_pose = sapphire_body_pose::CharacterPose::new(assets.skeleton.view(), &[], &[], Vec::new());
    let profile = BodyProfile::bind_named(
        assets,
        &[(HumanBone::Hips, 0)],
        Vec3::Y,
        BodyProfileOptions { grounded_gather: false, ..test_options(0.8) },
    )
    .unwrap();
    assert!(profile.owner.sample_buffer().bind_presentation(&mut stage_pose));
}

#[test]
fn two_fixed_bodies_publish_once_in_actor_order_on_separate_clocks() {
    fn bind(reverse: bool) -> (Simulation, [ActorId; 2]) {
        let mut sim = Simulation::new(SimConfig::default());
        let hero = sim.spawn(ActorSpawn::default()).unwrap();
        let warrior = sim.spawn(ActorSpawn { position: 2.0 * Vec3::X, ..ActorSpawn::default() }).unwrap();
        let hero_profile = BodyProfile::bind(test_assets(), test_options(1.0)).unwrap();
        let warrior_profile = BodyProfile::bind_named(
            test_assets().graph,
            &[(HumanBone::Hips, 0)],
            Vec3::Y,
            BodyProfileOptions { grounded_gather: false, ..test_options(0.8) },
        )
        .unwrap();
        let mut bindings = [(hero, warrior, hero_profile), (warrior, hero, warrior_profile)];
        if reverse {
            bindings.reverse();
        }
        for (actor, other, profile) in bindings {
            sim.attach_body(actor, Some(other), profile).unwrap();
        }
        assert_eq!(
            sim.attach_body(
                hero,
                Some(warrior),
                BodyProfile::bind(test_assets(), test_options(1.0)).unwrap()
            ),
            Err(BodyAttachError::Bound),
        );
        let mut clock = sim.clock_mut(warrior).unwrap();
        clock.0.push_scale(sapphire_time::ScaleSource::Debug, 250).unwrap();
        clock.0.apply_hitstop(2);
        (sim, [hero, warrior])
    }

    let (mut a, [hero, warrior]) = bind(false);
    let (mut b, _) = bind(true);
    assert_eq!(a.tables_hash(), b.tables_hash());
    assert_eq!(a.checksum(), b.checksum());
    let mut hero_body = a.body_sample_buffer(hero).unwrap();
    let mut warrior_body = a.body_sample_buffer(warrior).unwrap();
    a.add_combat_system(CombatSet::Hits, move |world: &World| {
        let tick = world.resource::<WorldClock>().0.ticks();
        let authority = world.resource::<BodyAuthority>();
        assert_eq!(authority.receipt(hero).unwrap().0.step, tick);
        assert_eq!(authority.receipt(warrior).unwrap().0.step, tick);
    });
    for warrior_now in [0, 0, 250, 500] {
        let allocations = AllocScope::begin();
        a.step(&TickActions::NEUTRAL);
        b.step(&TickActions::NEUTRAL);
        assert!(a.read_body(hero, 0.25, &mut hero_body));
        assert!(a.read_body(warrior, 0.25, &mut warrior_body));
        assert_eq!(a.checksum(), b.checksum());
        assert_eq!(hero_body.span().unwrap().after.owner_now.as_subticks(), a.tick() * 1000);
        assert_eq!(warrior_body.span().unwrap().after.owner_now.as_subticks(), warrior_now);
        assert_eq!(warrior_body.root().scale, 0.8);
        assert!(!alloc::PER_THREAD_COUNTS || allocations.counts().allocations == 0);
    }
    a.cut_body(hero);
    assert!(!a.read_body(hero, 0.25, &mut hero_body));
    assert!(a.read_body(warrior, 0.25, &mut warrior_body));
    a.step(&TickActions::NEUTRAL);
    assert!(a.read_body(hero, 0.25, &mut hero_body));
    assert!(a.read_body(warrior, 0.25, &mut warrior_body));
    assert_eq!(hero_body.span().unwrap().before, hero_body.span().unwrap().after);
    assert_eq!(hero_body.span().unwrap().after.generation, 1);
    assert_eq!(warrior_body.span().unwrap().fraction, 0.25);
    assert_eq!(warrior_body.span().unwrap().after.generation, 0);
}

#[derive(Clone, Copy)]
enum BodyRevisionOrder {
    BeforeBinding,
    AfterBinding,
}

fn late_overhead_fixture(
    apply: bool,
    bracket: crate::OverheadShadowBracket,
    revision: Option<BodyRevisionOrder>,
) -> (Simulation, [ActorId; 2]) {
    late_overhead_fixture_with_meshes(apply, bracket, revision, [[1; 32], [2; 32]])
}

/// Gives both a body and watches the warrior's `overhead` meet the hero's: with `meshes`, its contact is a hit.
pub(crate) fn attach_late_overhead(
    sim: &mut Simulation,
    [hero, warrior]: [ActorId; 2],
    bracket: crate::OverheadShadowBracket,
    meshes: Option<[[u8; 32]; 2]>,
) {
    attach_overhead_bodies(sim, [hero, warrior]);
    let shape = overhead_shape(bracket, "root");
    if let Some(meshes) = meshes {
        sim.attach_overhead_application(warrior, hero, shape, meshes).unwrap();
    } else {
        sim.attach_overhead_shadow(warrior, hero, shape).unwrap();
    }
}

fn attach_overhead_bodies(sim: &mut Simulation, [hero, warrior]: [ActorId; 2]) {
    for (actor, target, joint) in [(hero, warrior, "root"), (warrior, hero, "handslot.r")] {
        let options = BodyProfileOptions { contact_joints: &[joint], ..test_options(1.0) };
        let profile = BodyProfile::bind(test_assets_with_joint(joint), options).unwrap();
        sim.attach_body(actor, Some(target), profile).unwrap();
    }
}

fn overhead_shape(bracket: crate::OverheadShadowBracket, joint: &'static str) -> OverheadShadowShape {
    let point = |y| ShadowEndpoint { name: joint, local: Vec3::Y * y };
    OverheadShadowShape {
        socket: 0,
        bracket,
        warrior_scale: 1.0,
        heroine_scale: 1.0,
        steel_vertices: vec![Vec3::new(-0.2, 0.5, 0.5), Vec3::new(0.2, 0.5, 0.5), Vec3::new(0.0, 1.4, 0.5)],
        steel_triangles: vec![[0, 1, 2]],
        anatomy: vec![ShadowCapsule { ends: [point(0.7), point(0.9)], radius: 0.12 }],
    }
}

#[test]
fn an_overhead_on_a_body_without_its_joint_says_which_and_attaches_nothing() {
    let mut sim = Simulation::new(SimConfig::default());
    let actors = [(); 2].map(|()| sim.spawn(ActorSpawn::default()).unwrap());
    attach_overhead_bodies(&mut sim, actors);
    let [hero, warrior] = actors;
    let bracket = crate::OverheadShadowBracket::Strict;
    let before = sim.checksum();
    assert_eq!(
        sim.attach_overhead_shadow(warrior, hero, overhead_shape(bracket, "J_Bip_C_Head")),
        Err(OverheadBindError::Joint("J_Bip_C_Head"))
    );
    assert!(sim.overhead_shadow().is_none());
    assert_eq!(sim.checksum(), before);
    sim.attach_overhead_shadow(warrior, hero, overhead_shape(bracket, "root")).unwrap();
    let again = sim.attach_overhead_shadow(warrior, hero, overhead_shape(bracket, "root"));
    assert_eq!(again, Err(OverheadBindError::Setup));
}

fn late_overhead_fixture_with_meshes(
    apply: bool,
    bracket: crate::OverheadShadowBracket,
    revision: Option<BodyRevisionOrder>,
    meshes: [[u8; 32]; 2],
) -> (Simulation, [ActorId; 2]) {
    let mut sim = Simulation::new(SimConfig::default());
    let document = sapphire_moves::MoveSetDocument::parse(
        r#"(type: "sapphire::moves::MoveSetDocument", version: 1, data: (
            intents: [],
            fighter: (
                health: 100, poise: 30, poise_refill: 60,
                hurtboxes: [(name: "body", offset: (0.0, 0.8, 0.0), shape: Sphere(radius: 0.25))],
            ),
            moves: [
                (
                    name: "overhead", startup: 45, active: 6, recovery: 20,
                    motion: (
                        root: [
                            (at: 52, offset: (0.0, 0.0, 0.0)),
                            (at: 54, offset: (0.0, 0.0, 1.5)),
                            (at: 57, offset: (0.0, 0.0, 1.8)),
                        ],
                        paths: [(name: "blade", keys: [(at: 0, offset: (0.0, 0.8, 2.0))])],
                    ),
                    hitboxes: [(
                        name: "overhead_hit", from: 45, to: 51, path: "blade", shape: Sphere(radius: 0.2),
                        attack: (damage: 17, poise: 3, weight: Heavy, hitstop: 4),
                    )],
                ),
                (name: "off", startup: 0, active: 4, recovery: 0,
                    hurtboxes: [(name: "body", from: 0, to: 1, state: Off)]),
                (name: "immune", startup: 0, active: 4, recovery: 0, invulnerable: [(from: 0, to: 1)]),
                (name: "armoured", startup: 0, active: 4, recovery: 0,
                    armour: [(from: 0, to: 4, threshold: 12)]),
            ],
        ))"#,
    )
    .unwrap();
    let hero_set = sim.add_move_set(document.compile().unwrap());
    let warrior_set = sim.add_move_set(document.compile().unwrap());
    let hero = sim
        .spawn(ActorSpawn { moves: Some(hero_set), position: 2.0 * Vec3::Z, ..ActorSpawn::default() })
        .unwrap();
    let warrior = sim.spawn(ActorSpawn { moves: Some(warrior_set), ..ActorSpawn::default() }).unwrap();
    let replace_body = |sim: &mut Simulation| {
        let mut document = document.clone();
        document.fighter.as_mut().unwrap().hurtboxes[0].shape = sapphire_moves::Shape::Sphere { radius: 0.3 };
        assert!(matches!(
            sim.tune_move_set(hero_set, document.compile().unwrap()),
            Some(crate::Tuned::Replaced { .. })
        ));
    };
    if matches!(revision, Some(BodyRevisionOrder::BeforeBinding)) {
        replace_body(&mut sim);
    }
    attach_late_overhead(&mut sim, [hero, warrior], bracket, apply.then_some(meshes));
    if matches!(revision, Some(BodyRevisionOrder::AfterBinding)) {
        replace_body(&mut sim);
    }
    assert!(sim.force_move(warrior, Name::new("overhead")));
    (sim, [hero, warrior])
}

#[test]
fn refined_overhead_replay_identity_binds_each_calibrated_mesh() {
    use crate::OverheadShadowBracket::EngineSpatial;

    let meshes = [[1; 32], [2; 32]];
    let (configured, _) = late_overhead_fixture_with_meshes(true, EngineSpatial, None, meshes);
    let (shadow, _) = late_overhead_fixture_with_meshes(false, EngineSpatial, None, meshes);
    for index in 0..2 {
        let mut changed = meshes;
        changed[index][31] ^= 1;
        let (alternate, _) = late_overhead_fixture_with_meshes(true, EngineSpatial, None, changed);
        let (shadow_alternate, _) = late_overhead_fixture_with_meshes(false, EngineSpatial, None, changed);
        assert_ne!(configured.tables_hash(), alternate.tables_hash());
        assert_ne!(configured.checksum(), alternate.checksum());
        assert_eq!(shadow.tables_hash(), shadow_alternate.tables_hash());
        assert_eq!(shadow.checksum(), shadow_alternate.checksum());
    }
}

#[test]
fn refined_overhead_resolves_the_original_attack_after_its_published_volume_ended() {
    use crate::OverheadShadowBracket::EngineSpatial;

    let (mut passive, [hero, _]) = late_overhead_fixture(false, EngineSpatial, None);
    let (mut sim, [applied_hero, warrior]) = late_overhead_fixture(true, EngineSpatial, None);
    assert_eq!(hero, applied_hero);
    assert_ne!(sim.tables_hash(), passive.tables_hash());
    assert_ne!(sim.checksum(), passive.checksum());
    assert!(alloc::is_installed());

    let mut delivered = None;
    for _ in 0..66 {
        passive.step(&TickActions::NEUTRAL);
        sim.step(&TickActions::NEUTRAL);
        assert_no_fixed_allocations(&sim, "applied overhead");
        if let Some(receipt) = sim.applied_overhead_contact() {
            assert!(delivered.replace(receipt).is_none(), "the swing hit twice");
            let attack = sim.actor(warrior).unwrap();
            assert!(attack.moves.volumes.iter().next().is_none());
            assert_eq!(attack.moves.current.unwrap().serial, receipt.event.instance);
            assert_eq!(receipt.event.group, Name::new("overhead_hit"));
            assert_eq!(receipt.event.volume, crate::HitEvent::PRIVATE_VOLUME);
            assert_eq!(receipt.pair_stop_ticks, 4);
            assert!((53_000.0..54_000.0).contains(&receipt.witness.source_subticks));
            assert_eq!(sim.hits().events(), &[receipt.event]);
            let source = sim.hits().private_attack_source(&receipt.event).unwrap();
            let active = attack.moves.current.unwrap();
            assert_eq!(source.movement, active.at);
            assert_eq!(source.started_at, active.started_at);
            let mismatched = crate::HitEvent { instance: receipt.event.instance + 1, ..receipt.event };
            assert!(sim.hits().private_attack_source(&mismatched).is_none());
            sim.cut_body(hero);
            assert!(sim.applied_overhead_contact().is_none());
            assert!(sim.hits().private_attack_source(&receipt.event).is_none());
        }
        if passive.actor(hero).unwrap().fighter.health() == 100 {
            assert_eq!(legacy_state(sim.world()).finish(), legacy_state(passive.world()).finish());
        }
        if delivered.is_none() {
            assert_eq!(sim.actor(hero).unwrap().fighter.health(), 100);
            assert_eq!(sim.hits().record_count(), 0);
        }
    }
    assert!(delivered.is_some());
    assert_eq!(sim.actor(hero).unwrap().fighter.health(), 83);
    assert_eq!(passive.actor(hero).unwrap().fighter.health(), 83);
    sim.restart_builtin_fight(SimConfig::default());
    assert!(sim.applied_overhead_contact().is_none());
    assert!(sim.hits().private_attack_source(&delivered.unwrap().event).is_none());
}

#[test]
fn refined_overhead_keeps_off_and_invulnerability_eligible_later_and_does_not_pair_armour() {
    use crate::OverheadShadowBracket::EngineSpatial;
    for action in ["off", "immune", "armoured"] {
        let (mut sim, [hero, warrior]) = late_overhead_fixture(true, EngineSpatial, None);
        for _ in 0..53 {
            sim.step(&TickActions::NEUTRAL);
        }
        assert_eq!(sim.actor(warrior).unwrap().moves.current.unwrap().tick(), 53);
        assert_eq!(sim.actor(hero).unwrap().fighter.health(), 100);
        assert!(sim.force_move(hero, Name::new(action)));
        sim.step(&TickActions::NEUTRAL);
        if action == "armoured" {
            let hit = sim.applied_overhead_contact().unwrap();
            assert_eq!(hit.pair_stop_ticks, 0);
            assert_eq!(sim.actor(hero).unwrap().hitstop_ticks, 0);
            assert_eq!(sim.actor(warrior).unwrap().hitstop_ticks, 4);
        } else {
            assert!(sim.applied_overhead_contact().is_none());
            assert_eq!(sim.hits().record_count(), 0);
            assert_eq!(sim.actor(hero).unwrap().fighter.health(), 100);
            sim.step(&TickActions::NEUTRAL);
            let hit = sim.applied_overhead_contact().unwrap();
            assert!(hit.witness.source_subticks >= 54_000.0);
            assert_eq!(hit.pair_stop_ticks, 4);
        }
        assert_eq!(sim.actor(hero).unwrap().fighter.health(), 83);
    }
}

#[test]
fn refined_overhead_binds_exact_target_hurtbox_revision() {
    use crate::OverheadShadowBracket::EngineSpatial;
    let (mut stale, [hero, _]) =
        late_overhead_fixture(true, EngineSpatial, Some(BodyRevisionOrder::AfterBinding));
    let (mut current, _) = late_overhead_fixture(true, EngineSpatial, Some(BodyRevisionOrder::BeforeBinding));
    assert_eq!(legacy_state(stale.world()).finish(), legacy_state(current.world()).finish());
    assert_ne!(stale.tables_hash(), current.tables_hash());
    assert_ne!(stale.checksum(), current.checksum());

    let mut valid_contact = None;
    for _ in 0..60 {
        stale.step(&TickActions::NEUTRAL);
        current.step(&TickActions::NEUTRAL);
        assert!(stale.applied_overhead_contact().is_none());
        assert_eq!(stale.hits().record_count(), 0);
        if let Some(contact) = current.applied_overhead_contact() {
            assert!(valid_contact.replace(contact).is_none());
        }
    }
    assert!(valid_contact.is_some());
    assert_eq!(current.actor(hero).unwrap().fighter.health(), 83);
    assert_eq!(stale.actor(hero).unwrap().fighter.health(), 100);
}

#[test]
fn retained_contact_sample_copies_exactly_only_into_the_same_body_layout() {
    let (mut sim, actor) = with_body(1.0);
    let (other, other_actor) = with_body(1.0);
    let mut sample = sim.body_sample_buffer(actor).unwrap();
    let mut presentation = sim.body_sample_buffer(actor).unwrap();
    let mut wrong_binding = other.body_sample_buffer(other_actor).unwrap();
    assert!(!presentation.copy_from_sample(&sample));
    sim.step(&TickActions::NEUTRAL);
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.read_body(actor, 0.25, &mut sample));
    assert!(alloc::is_installed());
    let allocations = AllocScope::begin();
    for _ in 0..8 {
        assert!(presentation.copy_from_sample(&sample));
        assert_eq!(presentation.span(), sample.span());
        assert_eq!(presentation.pose_key(), sample.pose_key());
        assert_eq!(presentation.root(), sample.root());
        assert_eq!(presentation.grounded(), sample.grounded());
        assert_eq!(presentation.locals(), sample.locals());
        assert_eq!(presentation.model(), sample.model());
        assert_eq!(presentation.morphs(), sample.morphs());
        assert!(!wrong_binding.copy_from_sample(&sample));
        assert!(wrong_binding.span().is_none());
    }
    if alloc::PER_THREAD_COUNTS {
        assert_eq!(allocations.counts().allocations, 0);
    }
}

#[test]
fn presentation_release_preserves_live_motion_and_has_exact_endpoints() {
    use crate::OverheadShadowBracket::EngineSpatial;
    let (mut sim, [_, warrior]) = late_overhead_fixture(true, EngineSpatial, None);
    let mut held = sim.body_sample_buffer(warrior).unwrap();
    let mut origin = sim.body_sample_buffer(warrior).unwrap();
    let mut live = sim.body_sample_buffer(warrior).unwrap();
    let mut presented = sim.body_sample_buffer(warrior).unwrap();
    for _ in 0..54 {
        sim.step(&TickActions::NEUTRAL);
    }
    let impact = sim.applied_overhead_contact().unwrap();
    assert!(sim.read_body(warrior, impact.witness.witnessed_fraction, &mut held));
    for _ in 0..5 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert!(sim.read_body(warrior, 0.0, &mut origin));
    assert!(sim.read_body(warrior, 1.0, &mut live));
    let owner = sim.checksum();
    let allocations = AllocScope::begin();
    assert!(presented.copy_from_sample(&live));
    assert!(presented.apply_impact_residual(&held, &origin, 0.0));
    assert_eq!(presented.root(), live.root());
    assert_eq!(presented.model(), live.model());
    assert_eq!(presented.morphs(), live.morphs());

    assert!(presented.apply_impact_residual(&held, &origin, 1.0));
    assert_eq!(presented.root(), held.root());
    assert_eq!(presented.locals(), held.locals());
    assert_eq!(presented.model(), held.model());
    assert_eq!(presented.morphs(), held.morphs());
    assert_eq!(presented.span(), live.span());

    assert!(presented.copy_from_sample(&live));
    assert!(presented.apply_impact_residual(&held, &origin, 0.5));
    let source_motion = live.root().translation - origin.root().translation;
    let debt = held.root().translation - origin.root().translation;
    assert!(source_motion.length() > 0.05);
    assert!(debt.length() > 0.05);
    assert_eq!(presented.root().translation, live.root().translation + debt * 0.5);
    assert_eq!(sim.checksum(), owner);
    if alloc::PER_THREAD_COUNTS {
        assert_eq!(allocations.counts().allocations, 0);
    }
}

/// The graph pane's read of a fixed body's graph (M6 T17b) moves nothing: none before the first step, after a
/// cut or a restart, then each step's, with the checksum and the body's receipts those of a run that never read.
#[test]
fn reading_a_fixed_bodys_graph_snapshot_moves_no_checksum() {
    let (mut sim, actor) = with_body(1.0);
    let (mut unread, _) = with_body(1.0);
    let mut snapshot = sapphire_body_pose::GraphSnapshot::default();
    assert!(!sim.body_graph_snapshot(actor, &mut snapshot), "nothing's stepped");
    for _ in 0..5 {
        sim.step(&TickActions::NEUTRAL);
        unread.step(&TickActions::NEUTRAL);
        assert!(sim.body_graph_snapshot(actor, &mut snapshot));
        assert!(!snapshot.layers().is_empty(), "a layer plays");
        assert_eq!(sim.checksum(), unread.checksum());
        assert_eq!(sim.body_receipt(actor), unread.body_receipt(actor));
    }
    sim.cut_body(actor);
    assert!(!sim.body_graph_snapshot(actor, &mut snapshot), "a cut reads nothing until the next step");
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.body_graph_snapshot(actor, &mut snapshot));
    sim.restart_builtin_fight(SimConfig::default());
    assert_eq!(sim.spawn(ActorSpawn::default()).unwrap(), actor);
    assert!(!sim.body_graph_snapshot(actor, &mut snapshot), "a restart's body hasn't stepped");
    sim.step(&TickActions::NEUTRAL);
    assert!(
        sim.body_graph_snapshot(actor, &mut snapshot),
        "the body kept through the restart reads once stepped"
    );
}
