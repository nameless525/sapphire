//! What the order of a frame promises whoever comes between a pose and its finish.

use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

use sapphire_anim::{
    AnimGraph, CharacterPose, Clip, GraphBinding, GraphInput, GraphPlayer, Joint, JointTransform,
    LocomotionInput, PackedRotation, RotationTrack, Skeleton, SpringBones, Target,
};
use sapphire_assets::AssetId;
use sapphire_assets::clip::DEFAULT_RATE;
use sapphire_assets::mesh::SkinBind;
use sapphire_assets::rig::{CharacterRig, Spring, SpringJoint, SpringTip};
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Mat4, Vec3};
use sapphire_world::light_rig::{CharacterLightRig, LightRigId};

use super::finish::{FinishInput, finish};
use super::{Drawn, GraphDriver, GraphEvaluation, Listed, RenderPose, SpringTurn};
use crate::anim_graph::ClipTable;
use crate::lookdev::FigureJoints;
use crate::scene::Figure;

const CLIP: AssetId = AssetId::from_bytes([8; 16]);
const JOINTS: usize = 8;
const STRAND_END: usize = 7;

/// A body with a strand of hair down its back.
fn skeleton() -> Skeleton {
    let joint = |parent, translation| Joint {
        name: String::new(),
        parent,
        rest: JointTransform { translation, ..JointTransform::IDENTITY },
    };
    Skeleton::new(&[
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
    let driver = GraphDriver::new(GraphPlayer::new(Arc::new(binding), pose, 1), joints).with_springs(springs);
    let (render, figure) = (driver.render_pose(), driver.render_figure());
    let rig = CharacterLightRig { rig: LightRigId(0), head: figure.head };
    world.spawn((driver, render, figure, rig)).id()
}

type Everyone =
    (&'static mut GraphDriver, &'static mut RenderPose, &'static mut Figure, &'static mut CharacterLightRig);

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
                job.run(&table);
                return None;
            }
            Some((entity, job.pose(&table)))
        };
        posing(&mut world, &mut query, at_once, true);
        let waiting: Vec<(Entity, FinishInput)> = [later, other]
            .into_iter()
            .filter_map(|entity| posing(&mut world, &mut query, entity, false))
            .collect();
        for (entity, input) in waiting.iter().rev() {
            let (mut driver, render, figure, rig) = query.get_mut(&mut world, *entity).expect("spawned");
            finish(driver.body(), &mut Drawn::new(render, figure, rig), input);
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
