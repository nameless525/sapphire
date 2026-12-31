//! Limbs for the tests' small skeletons, whose joints are the trunk's and a foot or two. A ragdoll is held to its
//! character's body, and a body has every limb.

use sapphire_anim::{Joint, JointTransform, Skeleton};
use sapphire_assets::AssetId;
use sapphire_assets::physique::body_on;
use sapphire_body::{Body, SegmentId};

#[path = "../../../sapphire_body/tests/plain/mod.rs"]
#[allow(dead_code, reason = "not every test wants all of it")]
pub mod plain;

/// The skeleton of `joints`, the first three of which are a pelvis, an abdomen and a head, with a limb's joints after them
/// for every segment that has none, and a body on it. It weighs 9 kg from the pelvis down and 7 from the abdomen up, limbs
/// and all, so a ragdoll of those two has the weights of a small trunk.
pub fn limbed(mut joints: Vec<Joint>) -> (Skeleton, Body) {
    let rig = AssetId::from_bytes([9; 16]);
    let (mut body, added) = plain::limbs(rig, joints.len() as u16, [0, 1, 2]);
    for segment in &mut body.segments {
        segment.mass = match segment.id {
            SegmentId::Pelvis => 7.5,
            SegmentId::Abdomen => 4.25,
            _ => 0.25,
        };
    }
    body.measures.mass = 16.0;
    let rest = JointTransform { translation: [0.0, -0.2, 0.0], ..JointTransform::IDENTITY };
    joints.extend(added.into_iter().map(|parent| Joint { name: String::new(), parent: Some(parent), rest }));
    let skeleton = Skeleton::new(&joints);
    let bytes = skeleton.to_cooked().expect("cooked");
    let body = body_on(body, rig, Skeleton::read(&bytes).expect("a valid skeleton"));
    (skeleton, body.expect("its own skeleton").expect("a body"))
}
