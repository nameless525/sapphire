//! The test humanoid's body, for the tests of a ragdoll that's held to one.

use sapphire_anim::{CharacterPose, Transform};
use sapphire_assets::AssetId;
use sapphire_body::{Body, Joints, SegmentBinding, SegmentId};

#[path = "../../../sapphire_body/tests/plain/mod.rs"]
#[expect(dead_code, reason = "the humanoid has a skeleton of its own")]
mod plain;

const RIG: AssetId = AssetId::from_bytes([7; 16]);

/// Which joints of the test humanoid lead to a segment. It has a neck and no clavicles.
fn path(id: SegmentId) -> Vec<u16> {
    match id {
        SegmentId::Pelvis => vec![0],
        SegmentId::Abdomen => vec![1],
        SegmentId::Chest => vec![2, 3],
        SegmentId::Neck => vec![4],
        SegmentId::Head => vec![5],
        SegmentId::LeftClavicle | SegmentId::RightClavicle => vec![],
        SegmentId::LeftThigh => vec![6],
        SegmentId::LeftShin => vec![7],
        SegmentId::LeftFoot => vec![8],
        SegmentId::RightThigh => vec![10],
        SegmentId::RightShin => vec![11],
        SegmentId::RightFoot => vec![12],
        SegmentId::LeftUpperArm => vec![14],
        SegmentId::LeftForearm => vec![15],
        SegmentId::LeftHand => vec![16],
        SegmentId::RightUpperArm => vec![17],
        SegmentId::RightForearm => vec![18],
        SegmentId::RightHand => vec![19],
    }
}

/// Its body, for a skeleton that rests as `rest`, `pose`'s joints or the first of them.
pub fn body(pose: &CharacterPose, rest: &[Transform]) -> Body {
    let parents: Vec<_> =
        (0..rest.len()).map(|joint| pose.parent(joint).map(|parent| parent as u16)).collect();
    let mut body = plain::physique(RIG, parents.len() as u16, path);
    for segment in &mut body.segments {
        if let SegmentBinding::FixedParent { rotation, .. } = &mut segment.binding {
            *rotation = [0.0, 0.0, 0.0, 1.0];
        }
    }
    let joints = Joints { parents: &parents, rest };
    Body::new(body, RIG, joints).expect("its own skeleton").expect("a body")
}
