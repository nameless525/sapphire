//! The profile the cook makes from a humanoid's skeleton (M6 A13): what its check refuses, its cooked form read back, and
//! what an override document changes.

use sapphire_anim::Skeleton;
use sapphire_anim::ragdoll::{
    BodyShape, CookedRagdoll, JointLimit, RagdollError, RagdollOverride, RagdollProfile,
};
use sapphire_assets::ragdoll::{BodyOverride, JointOverride};
use sapphire_assets::rig::HumanBone;

#[expect(dead_code, reason = "a profile needs the test humanoid's bones but not its IK")]
mod humanoid;

#[test]
fn a_profile_that_isnt_a_tree_is_refused() {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let whole = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let refused = |change: &dyn Fn(&mut RagdollProfile)| {
        let mut profile = whole.clone();
        change(&mut profile);
        profile.check(cooked.len()).expect_err("refused")
    };
    assert_eq!(refused(&|profile| profile.joints.swap(0, 1)), RagdollError::NotATree(0));
    assert_eq!(refused(&|profile| _ = profile.joints.pop()), RagdollError::Unjoined(1));
    assert_eq!(refused(&|profile| profile.bodies[2].mass = 0.0), RagdollError::BadBody(2));
    assert_eq!(
        refused(&|profile| profile.bodies[1].joint = profile.bodies[0].joint),
        RagdollError::SameJoint(0, 1)
    );
    assert_eq!(
        refused(&|profile| profile.joints[1].limit = JointLimit::Hinge { min: 1.0, max: 0.0 }),
        RagdollError::BadJoint(1)
    );
    // A skeleton that stops short of the last joint a body rides.
    let (body, joint) =
        whole.bodies.iter().map(|body| body.joint).enumerate().max_by_key(|&(_, joint)| joint).unwrap();
    let joints = usize::from(joint);
    assert_eq!(whole.check(joints), Err(RagdollError::NoSuchJoint { body, joint, joints }));
}

/// A profile cooked (M6 A13) reads back number for number, and is checked as it reads: against a skeleton
/// with fewer joints than its bodies ride it is refused. An override changes the bodies and joints it names
/// alone, and one naming a bone no body rides is refused by its field.
#[test]
fn a_cooked_profile_reads_back_as_it_was_and_an_override_changes_what_it_names() {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let written = profile.to_cooked().to_cooked().expect("it writes");
    let read = CookedRagdoll::read(&written).expect("it reads");
    assert_eq!(RagdollProfile::from_cooked(read, cooked.len()).expect("it checks"), profile);
    let ridden = profile.bodies.iter().map(|body| usize::from(body.joint)).max().expect("bodies");
    assert!(RagdollProfile::from_cooked(read, ridden).is_err(), "a skeleton missing a joint a body rides");

    let mut document = RagdollOverride::default();
    document
        .bodies
        .insert(HumanBone::Head, BodyOverride { mass: Some(6.0), radius: Some(0.08), half_extents: None });
    document.joints.insert(HumanBone::LeftLowerLeg, JointOverride::Hinge { min: 0.0, max: 90.0 });
    let mut changed = profile.clone();
    changed.apply(&document, &bones, cooked.len()).expect("it takes it");
    let head =
        bones.iter().find(|(bone, _)| *bone == HumanBone::Head).map(|&(_, joint)| joint).expect("a head");
    for (body, (before, after)) in profile.bodies.iter().zip(&changed.bodies).enumerate() {
        if usize::from(before.joint) != head {
            assert_eq!(before, after, "body {body}");
            continue;
        }
        let (BodyShape::Capsule { half_height: was, radius: r0 }, BodyShape::Capsule { half_height, radius }) =
            (before.shape, after.shape)
        else {
            panic!("the head is a capsule");
        };
        assert_eq!((after.mass, radius), (6.0, 0.08));
        assert!((half_height + radius - (was + r0)).abs() < 1e-6, "its ends stay where they were");
    }
    let knees: Vec<_> =
        (0..profile.joints.len()).filter(|&j| profile.joints[j] != changed.joints[j]).collect();
    assert_eq!(knees.len(), 1);
    assert_eq!(
        changed.joints[knees[0]].limit,
        JointLimit::Hinge { min: 0.0, max: std::f32::consts::FRAC_PI_2 }
    );

    let mut document = RagdollOverride::default();
    document
        .bodies
        .insert(HumanBone::LeftThumbProximal, BodyOverride { mass: Some(1.0), ..BodyOverride::default() });
    match profile.clone().apply(&document, &bones, cooked.len()) {
        Err(RagdollError::Override { field, .. }) => assert_eq!(field, "bodies.LeftThumbProximal"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_refused_override_leaves_the_entire_profile_unchanged() {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let mut profile = RagdollProfile::humanoid(cooked, &bones).expect("humanoid");
    let before = profile.clone();
    let mut document = RagdollOverride::default();
    let foot = |mass, radius| BodyOverride { mass: Some(mass), radius, half_extents: None };
    // The foot is a box. Fail first on its shape, then in the final consistency check.
    for change in [foot(3.0, Some(0.1)), foot(-1.0, None)] {
        document.bodies.insert(HumanBone::LeftFoot, change);
        assert!(profile.apply(&document, &bones, cooked.len()).is_err());
        assert_eq!(profile, before);
    }
    document.bodies.insert(HumanBone::LeftFoot, foot(3.0, None));
    profile.apply(&document, &bones, cooked.len()).expect("mass alone");
    assert_ne!(profile, before);
}

#[test]
fn a_vertical_toe_uses_the_same_box_as_a_missing_toe() {
    let foot = |toe: Option<[f32; 3]>| {
        let (mut source, mut bones) = humanoid::humanoid(0);
        let index = bones.iter().find(|(name, _)| *name == HumanBone::LeftToes).unwrap().1;
        if let Some(position) = toe {
            source.rest[index].translation = position;
        } else {
            bones.retain(|(bone, _)| *bone != HumanBone::LeftToes);
        }
        let foot = bones.iter().find(|(name, _)| *name == HumanBone::LeftFoot).unwrap().1;
        let bytes = source.to_cooked().unwrap();
        let skeleton = Skeleton::read(&bytes).unwrap();
        let profile = RagdollProfile::humanoid(skeleton, &bones).unwrap();
        profile.bodies.into_iter().find(|b| usize::from(b.joint) == foot).unwrap()
    };
    assert_eq!(foot(None), foot(Some([0.0, -0.12, 0.0])));
    let forward = foot(Some([0.0, -0.12, 0.2]));
    let BodyShape::Box { half_extents } = forward.shape else { panic!("expected a foot box") };
    assert!((half_extents.z - 0.2 * 1.3 * 0.6).abs() < 1e-6);
}
