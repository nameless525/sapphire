//! The heroine's hands on what a traversal move holds (M6 A18), with no GPU and no cook read: `course-grapple` and
//! `course-mantle` played on the course, her shipped graph posing her from what each step says of her, moves
//! included, then her feet and hands solved as the stage's IK solves them, the reach onto a move's hold last
//! (`sapphire_gameplay::body::hands_aim`). Each frame a move holds something, after the reach's ease, each wrist is
//! measured against its point, with the reach and as the clip alone left it.
//!
//! - **The grapple:** from the hang on (the pull's last tick), through the swing to its release, both wrists are
//!   within [`GRAPPLE_ON`] of their grips, 0.1 m down the line from the anchor toward her, as the clip keys them
//!   (the clip alone is 1.39 cm off them at worst). During the pull the anchor is out of an arm's reach, and the
//!   arms point at it, unmeasured.
//! - **The mantles:** `course-mantle` mantles the 2, 1.5, 1 and 0.5 m ledges, the first two by `mantle_high`
//!   (keyed for 1.75 m) and the others by `mantle_low` (keyed for 1 m). On every frame of a mantle's hold the
//!   reach leaves each wrist no further from its point on the ledge's edge than the clip alone did, and within
//!   [`MANTLE_ON`] for that ledge's height: none at 1.5 m and 0.9 cm from the 2 m ledge's second measured frame,
//!   where the clip alone misses by 15 to 28 cm. Each mantle's hold ends as its clip's last planted key comes
//!   (`MANTLE_HOLDS`: 22 of 34, 14 of 24), where the body has risen past an arm's reach (the high mantle's key 22
//!   2.5 to 2.9 cm short, the low one's 14 8.0 cm). At 1 m the low mantle rises toward that over its last held
//!   frames (3.9 cm), and at 0.5 m the edge is lower than her arms reach down from where its table holds her
//!   (12.4 cm; owed: a low mantle's own key).

#![allow(clippy::print_stdout, reason = "the measurements here are worth reading with --nocapture")]
#![allow(
    clippy::disallowed_methods,
    reason = "a test's own measurements are never cooked (the crate's clippy.toml)"
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use sapphire_anim::{
    AnimGraph, ArchivedClip, BodyTuning, CharacterIk, CharacterMotion, CharacterPose, Clip, ClipSource,
    CombatInput, FeetInput, FootContact, GraphBinding, GraphInput, GraphPlayer, GroundHit, IkInput, IkRig,
    LookInput, Skeleton, Target, graph_foot_contact,
};
use sapphire_assets::AssetId;
use sapphire_assets::rig::{ArchivedConstraint, CharacterRig, HumanBone};
use sapphire_gameplay::body::{MotionHistory, ground_under, hands_aim};
use sapphire_gameplay::replay::{Player, Replay, Scenario};
use sapphire_gameplay::traversal::TraversalKind;
use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
use sapphire_physics::{Group, PhysicsWorld, QueryFilter};
use sapphire_pipeline::clip::retarget::HumanMap;
use sapphire_pipeline::clip::{ClipOptions, ClipTarget, cook};
use sapphire_pipeline::import::vrm;
use sapphire_pipeline::keypose;
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::{SUBTICKS_PER_TICK, TICK_HZ};

/// The most a held wrist is off its grip on the grapple's swing, in metres: `course-grapple`'s worst is under a
/// tenth of a millimetre, the grips down the line within an arm's reach all the way.
const GRAPPLE_ON: f32 = 0.002;
/// The most a held wrist is off its point on a mantle's hold, by the hold's height, in metres, on every measured
/// frame and after the first: `course-mantle`'s worst at each (2 m: 4.44 cm on its first, 0.89 after; 1.5 m: none;
/// 1 m: 3.92, on its last held frame; 0.5 m: 12.41 on its first, 11.69 after).
const MANTLE_ON: [(f32, f32, f32); 4] =
    [(2.03, 0.045, 0.009), (1.53, 0.001, 0.001), (1.03, 0.040, 0.040), (0.53, 0.125, 0.117)];
/// Frames into a hold before it's measured: the reach's ease on (0.08 s), whole.
const EASED: u32 = 5;

static SCENARIOS: LazyLock<Vec<Scenario>> = LazyLock::new(|| {
    let zones = sapphire_synthetic_zone::ZONES;
    sapphire_gameplay::replay::SCENARIOS.iter().map(|scenario| Scenario { zones, ..*scenario }).collect()
});

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every key-pose document under `dir`, by its sidecar's ID.
fn key_poses(dir: &Path, found: &mut Vec<(AssetId, PathBuf)>) {
    let mut entries: Vec<PathBuf> =
        std::fs::read_dir(dir).expect("a folder").map(|entry| entry.expect("an entry").path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            key_poses(&path, found);
        } else if keypose::is_source(&path) {
            let sidecar = meta::read(&sidecar_path(&path)).expect("its sidecar");
            found.push((sidecar.id, path));
        }
    }
}

struct Table<'a>(Vec<(AssetId, &'a ArchivedClip)>);

impl ClipSource for Table<'_> {
    fn clip(&self, id: AssetId) -> Option<&ArchivedClip> {
        self.0.iter().find(|(candidate, _)| *candidate == id).map(|(_, clip)| *clip)
    }
}

/// One measured frame of a hold.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The replay's tick, for a failure's report.
    #[expect(dead_code, reason = "read through Debug, in a failure's report")]
    tick: u32,
    kind: TraversalKind,
    /// The move's tick.
    at: u64,
    /// The left wrist's point's height, which tells one ledge from another.
    height: f32,
    /// Each wrist's distance from its point: with the reach, and as the clip left it.
    reached: [f32; 2],
    clip: [f32; 2],
}

#[test]
fn a_traversal_moves_hands_meet_what_it_holds_at_any_height() {
    let content = repo().join("content");
    let vrm_bytes = std::fs::read(content.join("lookdev/character/character.vrm")).expect("the character");
    let rig = vrm::import_rig(&vrm_bytes, None).expect("its rig");
    let imported = vrm::import(&vrm_bytes, None).expect("the character");
    let skin = imported.mesh.skin.as_ref().expect("skinned");
    let skeleton = Skeleton::new(&skin.joints);
    let floor =
        imported.mesh.vertices.iter().map(|vertex| vertex.position[1]).fold(f32::MAX, f32::min).max(0.0);
    let targets: Vec<keypose::MorphTarget> = imported
        .mesh
        .morph_targets
        .iter()
        .map(|target| keypose::MorphTarget {
            name: target.name.clone(),
            default_weight: target.default_weight,
        })
        .collect();
    let morph_defaults: Vec<f32> = targets.iter().map(|target| target.default_weight).collect();

    let text = std::fs::read_to_string(content.join("lookdev/character/character.animgraph.ron"))
        .expect("the graph");
    let mut graph = AnimGraph::from_document(&text).expect("a good document");
    graph.resolve(sapphire_assets::graph::clip_id);
    let program = graph.compile_for(Target::COOKED).expect("it compiles");

    let mut documents = Vec::new();
    key_poses(&content, &mut documents);
    let map = HumanMap::from_rig(&rig);
    let skeleton_id = AssetId::from_bytes([7; 16]);
    let cooked_for = |path: &Path| {
        let sidecar = meta::read(&sidecar_path(path)).expect("its sidecar");
        let ImportSettings::KeyPose(settings) = &sidecar.importer else {
            panic!("{path:?} isn't a key pose")
        };
        let document = keypose::read(&std::fs::read(path).expect("the document")).expect("it reads");
        let named = if document.names_morphs() { &targets[..] } else { &[] };
        let sampled =
            keypose::sample(&document, &keypose::stem(path), &skeleton, &map, named).expect("it samples");
        let defaults = if named.is_empty() { &[][..] } else { &morph_defaults[..] };
        let target = ClipTarget {
            skeleton: Some((skeleton_id, &skeleton)),
            morph_defaults: defaults,
            map: Some(&map),
        };
        let options =
            ClipOptions { error: settings.error, contacts: settings.contacts, events: &settings.events };
        cook(&sampled, &target, &options).to_cooked().expect("cooked")
    };
    // The graph's other clips are KayKit's dodges, which nothing here plays: the idle stands in.
    let stand_in = cooked_for(&content.join("lookdev/character/idle_combat.keypose.ron"));
    let clips: Vec<(AssetId, AlignedVec)> = program
        .clips
        .iter()
        .map(|clip| {
            let bytes = documents
                .iter()
                .find(|(id, _)| *id == clip.id)
                .map_or_else(|| stand_in.clone(), |(_, path)| cooked_for(path));
            (clip.id, bytes)
        })
        .collect();
    let table = Table(clips.iter().map(|(id, bytes)| (*id, Clip::read(bytes).expect("a clip"))).collect());
    let rig_bytes = rig.to_cooked().expect("cooked");
    let rig = CharacterRig::read(&rig_bytes).expect("a rig");
    let skeleton_bytes = skeleton.to_cooked().expect("cooked");
    let skeleton = Skeleton::read(&skeleton_bytes).expect("a skeleton");
    let constraints: Vec<_> = rig.constraints.iter().map(ArchivedConstraint::to_native_constraint).collect();
    let joint = |bone: HumanBone| {
        rig.humanoid.iter().find(|entry| entry.bone == bone).map(|entry| usize::from(entry.joint.to_native()))
    };
    let hands = [joint(HumanBone::LeftHand).expect("a hand"), joint(HumanBone::RightHand).expect("a hand")];
    let binding = Arc::new(
        GraphBinding::from_program(&program, skeleton, Some(rig), morph_defaults.len(), &table)
            .expect("it binds"),
    );
    let motion = CharacterMotion::shipped();
    let body = BodyTuning::shipped();

    let mut held: Vec<Held> = Vec::new();
    for name in ["course-grapple", "course-mantle"] {
        let pose = CharacterPose::try_new(skeleton, &skin.binds, &constraints, morph_defaults.clone())
            .expect("a pose");
        let mut player = GraphPlayer::new(binding.clone(), pose, 1);
        let mut ik = CharacterIk::new(IkRig::from_cooked(player.pose(), rig, floor), body.feet, body.look);
        ik.set_launch_lifts_first(true);
        let bytes = std::fs::read(repo().join(format!("tests/replays/{name}.sreplay"))).expect("committed");
        let mut replay =
            Player::new(Replay::decode(&bytes).expect("it decodes"), &SCENARIOS).expect("it starts");
        let mut history = MotionHistory::default();
        let mut previous: Option<f64> = None;
        let mut holding = 0_u32;
        let mut tick = 0_u32;
        while replay.step() {
            tick += 1;
            let simulation = replay.simulation();
            let world: &PhysicsWorld = simulation.physics();
            let scenery = QueryFilter::new(Group::World.mask());
            let view = simulation.actors().next().expect("the player");
            let observed = sapphire_gameplay::body::observe_motion(&view);
            history.observe(observed);
            let locomotion = history.input(observed);
            let ticks = view.clock_now.as_subticks() as f64 / f64::from(SUBTICKS_PER_TICK);
            let combat = view.moves.current.map(|current| CombatInput {
                name: current.name,
                serial: current.serial,
                position: current.elapsed.as_subticks() as f64 / f64::from(SUBTICKS_PER_TICK),
            });
            let input = GraphInput { ticks, locomotion, combat, ..GraphInput::default() };
            let place = Mat4::from_rotation_translation(Quat::from_rotation_y(view.yaw), view.position);
            let world_from_model = Affine3A::from_mat4(place);
            let dt = previous.map_or(0.0, |last| ((ticks - last) / f64::from(TICK_HZ)) as f32);
            previous = Some(ticks);
            player.set_facing(view.yaw);
            if !player.evaluate_with_support(&input, &table, 0, None, None) {
                continue;
            }
            let contact = graph_foot_contact(&player, &table, place, None)
                .unwrap_or(if locomotion.grounded { FootContact::RollingStance } else { FootContact::Sole });
            let feet = if locomotion.grounded { motion.feet_weight } else { 0.0 };
            ik.solve_on_ground(
                player.pose_mut(),
                IkInput {
                    dt,
                    world_from_model,
                    feet: FeetInput { weight: feet, ..FeetInput::default() },
                    look: LookInput { target: None, weight: motion.look_weight },
                    weapon: None,
                },
                contact,
                1.0,
                |at, settings| ground_under(world, at, settings),
            );
            let points = hands_aim(&view).map(|aim| {
                aim.points(|from, direction, reach| {
                    let hit = world.cast_ray(from, direction, reach, &scenery)?;
                    (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
                })
            });
            let wrists = |player: &mut GraphPlayer| {
                let mut solving = player.pose_mut().solving();
                hands.map(|hand| {
                    solving.refresh_chain(hand);
                    world_from_model.transform_point3(solving.position(hand))
                })
            };
            let clip = wrists(&mut player);
            ik.solve_hands_on(player.pose_mut(), &world_from_model, points, dt);
            let reached = wrists(&mut player);
            player.finish();
            let Some(points) = points else {
                holding = 0;
                continue;
            };
            let current = view.moves.current.expect("a move holds");
            let aim = current.aim.expect("an aim");
            holding += 1;
            if holding <= EASED {
                continue;
            }
            let off = |wrists: [Vec3; 2]| [0, 1].map(|side| (wrists[side] - points[side]).length());
            held.push(Held {
                tick,
                kind: aim.kind,
                at: current.tick(),
                height: points[0].y,
                reached: off(reached),
                clip: off(clip),
            });
        }
    }

    let grapple: Vec<&Held> = held.iter().filter(|held| held.kind == TraversalKind::Grapple).collect();
    let swing: Vec<&&Held> = grapple.iter().filter(|held| held.at >= 18).collect();
    let mantles: Vec<&Held> = held.iter().filter(|held| held.kind == TraversalKind::Mantle).collect();
    let worst = |frames: &[&Held], of: fn(&Held) -> [f32; 2]| {
        frames.iter().flat_map(|held| of(held)).fold(0.0_f32, f32::max)
    };
    let swing_frames: Vec<&Held> = swing.iter().map(|held| **held).collect();
    println!(
        "grapple: {} frames held, {} of the swing from the hang, its wrists at most {:.4} m off their grips with the \
         reach and {:.4} m by the clip alone; mantles: {} frames held, at most {:.4} m off with the reach and {:.4} \
         m by the clip alone",
        grapple.len(),
        swing_frames.len(),
        worst(&swing_frames, |held| held.reached),
        worst(&swing_frames, |held| held.clip),
        mantles.len(),
        worst(&mantles, |held| held.reached),
        worst(&mantles, |held| held.clip),
    );
    // Every number first, then the asserts, so a run that moves them says all of them.
    for held in &mantles {
        println!("mantle frame: {held:?}");
    }
    let ledges: Vec<(f32, Vec<&Held>)> = MANTLE_ON
        .iter()
        .map(|&(height, ..)| {
            (height, mantles.iter().copied().filter(|held| (held.height - height).abs() < 0.01).collect())
        })
        .collect();
    for (height, ledge) in &ledges {
        let (reached, clip) = (worst(ledge, |held| held.reached), worst(ledge, |held| held.clip));
        let after = worst(ledge.get(1..).unwrap_or_default(), |held| held.reached);
        println!(
            "the ledge held at {height} m: {} frames, {reached:.4} m with the reach ({after:.4} after its first), \
             {clip:.4} by the clip",
            ledge.len()
        );
    }
    for ((height, ledge), &(_, most, after_first)) in ledges.iter().zip(&MANTLE_ON) {
        assert!(ledge.len() >= 5, "the ledge at {height} m held: {mantles:?}");
        let reached = worst(ledge, |held| held.reached);
        assert!(reached <= most, "a wrist {reached} m off the ledge at {height} m: {ledge:?}");
        let after = worst(&ledge[1..], |held| held.reached);
        assert!(
            after <= after_first,
            "a wrist {after} m off the ledge at {height} m after its first: {ledge:?}"
        );
    }
    assert_eq!(
        ledges.iter().map(|(_, ledge)| ledge.len()).sum::<usize>(),
        mantles.len(),
        "every mantle's hold at a ledge's height: {mantles:?}"
    );
    for held in &mantles {
        for side in 0..2 {
            assert!(held.reached[side] <= held.clip[side] + 1e-4, "the reach left it further off: {held:?}");
        }
    }
    assert!(swing_frames.len() >= 20, "the swing held: {grapple:?}");
    assert!(worst(&swing_frames, |held| held.reached) <= GRAPPLE_ON, "{swing_frames:?}");
}
