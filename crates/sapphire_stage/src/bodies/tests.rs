//! What the order of a frame promises whoever comes between a pose and its finish.

use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

use sapphire_anim::{
    AnimGraph, ArchivedSkeleton, CharacterPose, Clip, GraphBinding, GraphInput, GraphPlayer, Joint,
    JointTransform, LocomotionInput, PackedRotation, RotationTrack, Skeleton, SpringBones, Target,
};
use sapphire_assets::AssetId;
use sapphire_assets::clip::DEFAULT_RATE;
use sapphire_assets::mesh::SkinBind;
use sapphire_assets::ragdoll::{BodyShape, RagdollBody, RagdollProfile};
use sapphire_assets::rig::{CharacterRig, Spring, SpringJoint, SpringTip};
use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
use sapphire_ragdoll::RagdollQuality;
use sapphire_world::light_rig::{CharacterLightRig, LightRigId};

use super::finish::{FinishInput, PoseChange, finish};
use super::{
    ClipEvaluation, ClipPlayer, Drawn, GraphDriver, GraphEvaluation, Listed, RenderPose, SpringTurn,
};
use crate::anim_graph::ClipTable;
use crate::extract::RenderTransform;
use crate::limbed::limbed;
use crate::lookdev::FigureJoints;
use crate::ragdolls::{RagdollDriver, RagdollSlots, RagdollThrow};
use crate::scene::Figure;

const CLIP: AssetId = AssetId::from_bytes([8; 16]);
/// The first of them have a skin on them.
const JOINTS: usize = 20;
const STRAND_END: usize = 7;

/// A body with a strand of hair down its back.
fn skeleton() -> Skeleton {
    with_body().0
}

/// It, and the body that its ragdoll is held to.
fn with_body() -> (Skeleton, sapphire_body::Body) {
    let joint = |parent, translation| Joint {
        name: String::new(),
        parent,
        rest: JointTransform { translation, ..JointTransform::IDENTITY },
    };
    limbed(vec![
        joint(None, [0.0, 0.8, 0.0]),
        joint(Some(0), [0.0, 0.4, 0.0]),
        joint(Some(1), [0.0, 0.3, 0.0]),
        joint(Some(0), [0.1, -0.7, 0.0]),
        joint(Some(0), [-0.1, -0.7, 0.0]),
        joint(Some(2), [0.0, 0.0, -0.1]),
        joint(Some(5), [0.0, -0.2, 0.0]),
        joint(Some(6), [0.0, -0.2, 0.0]),
    ])
}

/// The head turning a quarter about Y in a second.
fn clip() -> Clip {
    Clip {
        name: "turn".into(),
        skeleton: Some(AssetId::from_bytes([9; 16])),
        joint_count: JOINTS as u32,
        rate: DEFAULT_RATE,
        ticks: 60,
        rotations: vec![RotationTrack { joint: 2, count: 2, first: 0 }],
        rotation_ticks: vec![0, 60],
        rotation_keys: vec![
            PackedRotation::encode([0.0, 0.0, 0.0, 1.0]),
            PackedRotation::encode([0.0, FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2]),
        ],
        ..Clip::default()
    }
}

/// What everyone here is posed with: a pose, its strand and where its parts are.
fn body(skeleton: &ArchivedSkeleton) -> (CharacterPose, Option<SpringBones>, FigureJoints) {
    let binds: Vec<SkinBind> = (0..JOINTS as u16)
        .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
        .collect();
    let pose = CharacterPose::new(skeleton, &binds, &[], Vec::new());
    let strand = |joint| SpringJoint {
        joint,
        hit_radius: 0.0,
        stiffness: 0.5,
        gravity_power: 0.0,
        gravity_dir: [0.0, -1.0, 0.0],
        drag_force: 0.4,
    };
    let rig = CharacterRig {
        joint_count: JOINTS as u32,
        springs: vec![Spring {
            name: "strand".into(),
            joints: vec![strand(5), strand(6), strand(7)],
            tip: SpringTip::Joint,
            collider_groups: Vec::new(),
            center: None,
        }],
        ..CharacterRig::default()
    };
    let rig = rig.to_cooked().expect("cooked");
    let springs = SpringBones::new(CharacterRig::read(&rig).expect("a valid rig"), &pose);
    let joints = FigureJoints::of_joints(&pose, 2, 0.0, [3, 4]);
    (pose, springs, joints)
}

/// Puts one who plays [`clip`] by itself into `world`.
fn spawn_clip(world: &mut World) -> Entity {
    let bytes = skeleton().to_cooked().expect("cooked");
    let (pose, springs, joints) = body(Skeleton::read(&bytes).expect("a valid skeleton"));
    let player = ClipPlayer::new(pose, joints).with_springs(springs).with_root_motion(false);
    let (render, figure) = (player.render_pose(), player.render_figure());
    let rig = CharacterLightRig { rig: LightRigId(0), head: figure.head };
    world.spawn((player, render, figure, rig, RenderTransform(Mat4::IDENTITY))).id()
}

/// Puts one who plays [`clip`] by a graph into `world`.
fn spawn(world: &mut World, table: &ClipTable<'_>) -> Entity {
    let bytes = skeleton().to_cooked().expect("cooked");
    let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
    let mut graph = AnimGraph::from_document(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [(name: "turn", source: "15af86bb-67b3-4208-bc54-1618aabf450b")],
            locomotion: (start: "ground", states: [
                (name: "ground", plays: Clip(clip: "turn", looping: true)),
            ]),
        ))"#,
    )
    .expect("a good document");
    graph.resolve(|_| CLIP);
    let program = graph.compile_for(Target::COOKED).expect("it compiles");
    let binding = GraphBinding::from_program(&program, skeleton, None, 0, table).expect("it binds");
    let (pose, springs, joints) = body(skeleton);
    let driver = GraphDriver::new(GraphPlayer::new(Arc::new(binding), pose, 1), joints).with_springs(springs);
    let (render, figure) = (driver.render_pose(), driver.render_figure());
    let rig = CharacterLightRig { rig: LightRigId(0), head: figure.head };
    world.spawn((driver, render, figure, rig)).id()
}

type Everyone =
    (&'static mut GraphDriver, &'static mut RenderPose, &'static mut Figure, &'static mut CharacterLightRig);

type Clips = (
    &'static mut ClipPlayer,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
    &'static mut RenderTransform,
);

fn bits(world: &World, entity: Entity) -> Vec<[u32; 12]> {
    let palette = world.get::<RenderPose>(entity).expect("drawn").palette();
    palette.iter().map(|joint| joint.to_cols_array().map(f32::to_bits)).collect()
}

/// A pose can be finished later than its job, by entity, once everyone's posed: what characters joined together
/// need, as something moves their poses in between. It draws what finishing in the job does, to the bit.
#[test]
fn a_pose_finished_later_draws_what_one_finished_at_once_does() {
    let bytes = clip().to_cooked().expect("cooked");
    let clip = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(CLIP, Some(clip))].into_iter());
    let mut world = World::new();
    let [at_once, later, other] = [(); 3].map(|()| spawn(&mut world, &table));
    let mut query = world.query::<Everyone>();
    let mut swung = false;
    for frame in 0..90 {
        let input = GraphInput {
            ticks: f64::from(frame) * 0.7,
            locomotion: LocomotionInput { grounded: true, ..LocomotionInput::default() },
            ..GraphInput::default()
        };
        let root = Mat4::from_translation(Vec3::new(frame as f32 * 0.03, 0.0, 0.0));
        let turn = SpringTurn { run: true, floor: false, wind: Vec3::new(0.5, 0.0, 0.0) };
        let posing = |world: &mut World, query: &mut QueryState<Everyone>, entity, whole: bool| {
            let (driver, render, figure, rig) = query.get_mut(world, entity).expect("spawned");
            let listed = Listed::standing(entity, root);
            let mut job = GraphEvaluation::new(driver, Drawn::new(render, figure, rig), input, &listed)
                .with_springs(turn);
            if whole {
                job.run(&table, &Ground::default());
                return None;
            }
            Some((entity, job.pose(&table, &Ground::default())))
        };
        posing(&mut world, &mut query, at_once, true);
        let waiting: Vec<(Entity, FinishInput)> = [later, other]
            .into_iter()
            .filter_map(|entity| posing(&mut world, &mut query, entity, false))
            .collect();
        for (entity, input) in waiting.iter().rev() {
            let (mut driver, render, figure, rig) = query.get_mut(&mut world, *entity).expect("spawned");
            finish(driver.body(), &mut Drawn::new(render, figure, rig), &root, input, &Ground::default());
        }
        let drawn = bits(&world, at_once);
        assert_eq!(bits(&world, later), drawn, "frame {frame}");
        assert_eq!(bits(&world, other), drawn, "frame {frame}");
        assert_eq!(world.get::<Figure>(later), world.get::<Figure>(at_once), "frame {frame}");
        let end = world.get::<RenderPose>(later).expect("drawn").palette()[STRAND_END];
        swung |= !end.matrix3.abs_diff_eq(Affine3A::IDENTITY.matrix3, 0.2);
    }
    assert!(swung, "the strand never moved, so this proves nothing of springs");
}

/// The same of a clip's: its evaluation stops at the pose like the graph's, and what's left waits as plain values.
#[test]
fn a_clip_finished_later_draws_what_one_finished_at_once_does() {
    let bytes = clip().to_cooked().expect("cooked");
    let clip = Clip::read(&bytes).expect("a valid clip");
    let mut world = World::new();
    let [at_once, later] = [(); 2].map(|()| spawn_clip(&mut world));
    let mut query = world.query::<Clips>();
    let mut swung = false;
    for frame in 0..90 {
        let ticks = f64::from(frame) * 0.7;
        // Every fourth frame the clip stands still, and only its springs go on.
        let position = (frame % 4 != 3).then_some((ticks % 60.0) as f32);
        let root = Mat4::from_translation(Vec3::new(frame as f32 * 0.03, 0.0, 0.0));
        let turn = SpringTurn { run: true, floor: false, wind: Vec3::new(0.5, 0.0, 0.0) };
        let mut waiting = None;
        for entity in [at_once, later] {
            let (player, render, figure, rig, transform) =
                query.get_mut(&mut world, entity).expect("spawned");
            let listed = Listed::standing(entity, root);
            let of = (position, ticks, turn);
            let drawn = Drawn::new(render, figure, rig);
            let mut job =
                ClipEvaluation::new(player, drawn, transform, listed, of, RagdollQuality::DESKTOP_HIGH);
            if entity == at_once {
                let (did, moved_to) = job.run(clip, &Ground::default());
                assert_eq!(
                    (did.evaluated, did.moved, moved_to),
                    (position.is_some(), position.is_some(), None)
                );
            } else {
                waiting = Some(job.pose(clip, &Ground::default()));
            }
        }
        let input = waiting.expect("posed");
        let (mut player, render, figure, rig, _) = query.get_mut(&mut world, later).expect("spawned");
        finish(player.body(), &mut Drawn::new(render, figure, rig), &root, &input, &Ground::default());
        assert_eq!(bits(&world, later), bits(&world, at_once), "frame {frame}");
        assert_eq!(world.get::<Figure>(later), world.get::<Figure>(at_once), "frame {frame}");
        let end = world.get::<RenderPose>(later).expect("drawn").palette()[STRAND_END];
        swung |= !end.matrix3.abs_diff_eq(Affine3A::IDENTITY.matrix3, 0.2);
    }
    assert!(swung, "the strand never moved, so this proves nothing of springs");
}

/// What comes between a pose and its finish may move the character: its springs feel the root they're finished at.
#[test]
fn a_root_moved_before_the_finish_is_the_one_springs_feel() {
    let bytes = clip().to_cooked().expect("cooked");
    let clip = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(CLIP, Some(clip))].into_iter());
    let mut world = World::new();
    let [listed_there, moved_there] = [(); 2].map(|()| spawn(&mut world, &table));
    let mut query = world.query::<Everyone>();
    for frame in 0..30 {
        let input = GraphInput { ticks: f64::from(frame), ..GraphInput::default() };
        let there = Mat4::from_translation(Vec3::new((frame as f32 * 0.4).sin(), 0.0, 0.0));
        for (entity, listed) in [(listed_there, there), (moved_there, Mat4::IDENTITY)] {
            let (driver, render, figure, rig) = query.get_mut(&mut world, entity).expect("spawned");
            let turn = SpringTurn { run: true, floor: false, wind: Vec3::ZERO };
            let listed = Listed::standing(entity, listed);
            let mut job = GraphEvaluation::new(driver, Drawn::new(render, figure, rig), input, &listed)
                .with_springs(turn);
            let input = job.pose(&table, &Ground::default());
            let (mut driver, render, figure, rig) = query.get_mut(&mut world, entity).expect("spawned");
            finish(driver.body(), &mut Drawn::new(render, figure, rig), &there, &input, &Ground::default());
        }
        assert_eq!(bits(&world, moved_there), bits(&world, listed_there), "frame {frame}");
    }
}

/// What holds a character's hand follows a pose that something else moved between its job and its finish, on a frame
/// its graph stood still as well.
#[test]
fn a_pose_moved_before_its_finish_says_it_moved() {
    let bytes = clip().to_cooked().expect("cooked");
    let clip = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(CLIP, Some(clip))].into_iter());
    let mut world = World::new();
    let entity = spawn(&mut world, &table);
    let mut query = world.query::<Everyone>();
    let listed = Listed::standing(entity, Mat4::IDENTITY);
    for (held, solved, moved) in [(false, false, true), (true, false, false), (true, true, true)] {
        let (driver, render, figure, rig) = query.get_mut(&mut world, entity).expect("spawned");
        let still = GraphInput { ticks: 5.0, ..GraphInput::default() };
        let mut job = GraphEvaluation::new(driver, Drawn::new(render, figure, rig), still, &listed);
        let mut input = job.pose(&table, &Ground::default());
        let mut did = job.outcome();
        assert_eq!(did.evaluated, !held);
        if solved {
            input.pose = PoseChange::Joints;
        }
        let (mut driver, render, figure, rig) = query.get_mut(&mut world, entity).expect("spawned");
        let ground = Ground::default();
        did.finished(finish(
            driver.body(),
            &mut Drawn::new(render, figure, rig),
            &listed.root,
            &input,
            &ground,
        ));
        assert_eq!((did.evaluated, did.moved), (!held, moved));
    }
}

/// One frame of a graph's character: its time in ticks, how far along X it stands, and whether it's a cut.
type Frame = (f64, f32, bool);

/// A frame of it running at 4 m/s.
fn running(ticks: f64) -> Frame {
    (ticks, ticks as f32 / 15.0, false)
}

/// Draws `frames`, then one more a tick after them, for a character whose fall is asked for just before frame `asked`.
/// Says which frame it falls from, and how fast it goes along X from there to the next, in m/s.
fn falls(frames: &[Frame], asked: usize) -> (usize, f32) {
    let bytes = clip().to_cooked().expect("cooked");
    let table = ClipTable::new(0, [(CLIP, Some(Clip::read(&bytes).expect("a valid clip")))].into_iter());
    let mut world = World::new();
    let entity = spawn(&mut world, &table);
    let mut query = world.query::<Everyone>();
    let bytes = skeleton().to_cooked().expect("cooked");
    let (pose, ..) = body(Skeleton::read(&bytes).expect("a valid skeleton"));
    let shape = BodyShape::Box { half_extents: Vec3::splat(0.1) };
    let hips = RagdollBody { joint: 0, shape, mass: 8.0, offset: Vec3::ZERO, turn: Quat::IDENTITY };
    let profile = RagdollProfile { bodies: vec![hips], joints: Vec::new() };
    let mut fall = RagdollDriver::new(&profile, with_body().1.into(), &pose).expect("a valid ragdoll");
    let mut slots = RagdollSlots::new(1);
    let mut from = None;
    let &(ticks, x, _) = frames.last().expect("a frame");
    for (index, &(ticks, x, cut)) in frames.iter().chain([&(ticks + 1.0, x, false)]).enumerate() {
        if index == asked {
            fall.ask(RagdollThrow::default());
            assert!(fall.take_slot(&mut slots));
        }
        let listed = Listed::standing(entity, Mat4::from_translation(Vec3::X * x));
        let input = GraphInput { ticks, cut, ..GraphInput::default() };
        let (driver, render, figure, rig) = query.get_mut(&mut world, entity).expect("spawned");
        GraphEvaluation::new(driver, Drawn::new(render, figure, rig), input, &listed)
            .with_ragdoll(Some(&mut fall), RagdollQuality::MOBILE_LOW)
            .run(&table, &Ground::default());
        if fall.is_active() {
            let at = fall.ragdoll().bodies().next().expect("its hips").0.x;
            if let Some((start, then, x)) = from {
                return (start, (at - x) / ((ticks - then) / 60.0) as f32);
            }
            from = Some((index, ticks, at));
        }
    }
    panic!("it never fell")
}

/// A fall goes on at the speed the character ran at, however close together its frames were, or as far apart as those
/// of anyone who's posed at all.
#[test]
fn a_fall_goes_on_from_a_run() {
    for (then, last) in [(1.0, 2.0), (1.0, 1.1), (1.0, 1.01), (1.0, 1.001), (1.0, 1.0001), (-9.0, -3.0)] {
        let (_, speed) = falls(&[running(60.0 + then), running(60.0 + last), running(63.0)], 2);
        assert!((speed - 4.0).abs() < 0.4, "drawn at {then} and {last}: {speed} m/s");
    }
}

/// A character held for three seconds, off screen, doesn't fall as it moved before them. Nor on the frame after it's
/// back, as it moved over them.
#[test]
fn a_fall_carries_nothing_from_before_a_long_hold() {
    let ran = [running(0.0), running(1.0), running(2.0)];
    let back = [(180.0, 9.0, false), (181.0, 9.0, false)];
    let frames = [&ran[..], &back].concat();
    for asked in [3, 4] {
        let (start, speed) = falls(&frames[..=asked], asked);
        assert_eq!(start, asked);
        assert!(speed.abs() < 0.1, "it stands still, and falls from frame {asked} at {speed} m/s");
    }
}

/// A cut is no motion: a fall on it starts still, and one on the frame after it. The next goes on from the two drawn
/// since.
#[test]
fn a_fall_carries_nothing_over_a_cut() {
    let there = |ticks| (ticks, 20.0 + ticks as f32 / 15.0, ticks == 2.0);
    let frames = [running(0.0), running(1.0), there(2.0), there(3.0), there(4.0)];
    for (asked, wanted) in [(2, 0.0), (3, 0.0), (4, 4.0)] {
        let (start, speed) = falls(&frames[..=asked], asked);
        assert_eq!(start, asked);
        assert!((speed - wanted).abs() < 0.1, "from frame {asked}: {speed} m/s");
    }
}

/// On a clock that has stopped, as a hit's freeze stops it, a fall waits for it to go on, and then moves as the
/// character did before it stopped, however long that was.
#[test]
fn a_fall_waits_out_a_frozen_clock_and_goes_on_from_before_it() {
    let still = running(3.0);
    let frames = [running(1.0), running(2.0), still, still, still, still, running(4.0)];
    for asked in 3..6 {
        let (start, speed) = falls(&frames, asked);
        assert_eq!(start, 6, "asked on frame {asked}");
        assert!((speed - 4.0).abs() < 0.1, "asked on frame {asked}: {speed} m/s");
    }
}

/// A clock put back says nothing of how fast a character went: a fall on that frame or the next starts still.
#[test]
fn a_fall_carries_nothing_over_a_clock_put_back() {
    let frames = [running(10.0), running(11.0), running(5.0), running(6.0)];
    for asked in [2, 3] {
        let (start, speed) = falls(&frames[..=asked], asked);
        assert_eq!(start, asked);
        assert!(speed.abs() < 0.1, "from frame {asked}: {speed} m/s");
    }
}
