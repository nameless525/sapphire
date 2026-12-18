//! Synthetic body assets and fixed-step allocation checks shared by simulation and replay tests.

use std::alloc::System;

use sapphire_assets::clip::{Clip, DEFAULT_RATE};
use sapphire_assets::graph::v2::{AnimGraph, Target};
use sapphire_assets::rig::{CharacterRig, HumanBone};
use sapphire_assets::skeleton::{Joint, JointTransform, Skeleton};
use sapphire_assets::{AssetId, CpuResident};
use sapphire_core::alloc::{self, CountingAllocator};

use crate::Simulation;
use crate::body::{BodyAssets, BodyGraphAssets, BodyProfileOptions, BodyTuning};

#[global_allocator]
static TEST_ALLOCATOR: CountingAllocator<System> = CountingAllocator::new(System);

pub(super) fn assert_no_fixed_allocations(sim: &Simulation, case: &str) {
    if alloc::PER_THREAD_COUNTS {
        assert_eq!(sim.stats().allocations, 0, "{case} allocated by step {}", sim.tick());
    }
}

pub(super) fn id(value: u8) -> AssetId {
    AssetId::from_bytes([value; 16])
}

/// One idle, read as a version 1 document was written: it reads converted.
pub(super) fn test_graph() -> AnimGraph {
    let mut graph = AnimGraph::from_document(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [(name: "idle", source: "01010101-0101-0101-0101-010101010101")],
            locomotion: (start: "ground", states: [
                (name: "ground", plays: Clip(clip: "idle", looping: true)),
            ]),
        ))"#,
    )
    .unwrap();
    graph.resolve(|_| id(1));
    graph
}

pub(super) fn test_assets() -> BodyAssets {
    test_assets_with_joint("root")
}

pub(super) fn test_assets_with_joint(name: &str) -> BodyAssets {
    let skeleton =
        Skeleton::new(&[Joint { name: name.to_owned(), parent: None, rest: JointTransform::IDENTITY }]);
    let rig = CharacterRig { joint_count: 1, ..CharacterRig::default() };
    let clip = Clip {
        name: "idle".to_owned(),
        skeleton: Some(id(2)),
        joint_count: 1,
        rate: DEFAULT_RATE,
        ticks: 30,
        ..Clip::default()
    };
    let graph = test_graph();
    BodyAssets {
        graph: BodyGraphAssets {
            graph: CpuResident::from_cooked(
                graph.compile_for(Target::Simulation).unwrap().to_cooked().unwrap(),
            )
            .unwrap(),
            skeleton_id: id(2),
            skeleton: CpuResident::from_cooked(skeleton.to_cooked().unwrap()).unwrap(),
            clips: vec![(id(1), CpuResident::from_cooked(clip.to_cooked().unwrap()).unwrap())],
        },
        rig: CpuResident::from_cooked(rig.to_cooked().unwrap()).unwrap(),
    }
}

pub(super) fn test_options(scale: f32) -> BodyProfileOptions<'static> {
    BodyProfileOptions {
        tuning: *BodyTuning::shipped(),
        floor: 0.0,
        scale,
        morphs: &[],
        contact_joints: &["root"],
        seed: 1,
        ground_turn: false,
        grounded_gather: true,
        look_height: 0.0,
        look_weight: 0.0,
        head_authority: None,
    }
}

/// A body with legs and a head, playing the same idle as [`test_assets`]: what the feet and the look act on.
pub(super) fn humanoid_assets() -> BodyGraphAssets {
    const JOINTS: [(&str, Option<u16>, [f32; 3]); 9] = [
        ("hips", None, [0.0, 0.95, 0.0]),
        ("left_upper_leg", Some(0), [0.1, -0.05, 0.0]),
        ("left_lower_leg", Some(1), [0.0, -0.42, 0.0]),
        ("left_foot", Some(2), [0.0, -0.42, 0.0]),
        ("right_upper_leg", Some(0), [-0.1, -0.05, 0.0]),
        ("right_lower_leg", Some(4), [0.0, -0.42, 0.0]),
        ("right_foot", Some(5), [0.0, -0.42, 0.0]),
        ("neck", Some(0), [0.0, 0.5, 0.0]),
        ("head", Some(7), [0.0, 0.1, 0.0]),
    ];
    let joints: Vec<Joint> = JOINTS
        .iter()
        .map(|&(name, parent, translation)| Joint {
            name: name.to_owned(),
            parent,
            rest: JointTransform { translation, ..JointTransform::IDENTITY },
        })
        .collect();
    let mut assets = test_assets().graph;
    let clip = Clip {
        name: "idle".to_owned(),
        skeleton: Some(id(2)),
        joint_count: JOINTS.len() as u32,
        rate: DEFAULT_RATE,
        ticks: 30,
        ..Clip::default()
    };
    assets.skeleton = CpuResident::from_cooked(Skeleton::new(&joints).to_cooked().unwrap()).unwrap();
    assets.clips = vec![(id(1), CpuResident::from_cooked(clip.to_cooked().unwrap()).unwrap())];
    assets
}

/// [`humanoid_assets`]' bones.
pub(super) const HUMANOID: [(HumanBone, usize); 9] = [
    (HumanBone::Hips, 0),
    (HumanBone::LeftUpperLeg, 1),
    (HumanBone::LeftLowerLeg, 2),
    (HumanBone::LeftFoot, 3),
    (HumanBone::RightUpperLeg, 4),
    (HumanBone::RightLowerLeg, 5),
    (HumanBone::RightFoot, 6),
    (HumanBone::Neck, 7),
    (HumanBone::Head, 8),
];
