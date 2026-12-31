//! The test humanoid's body, which holds its ragdoll's joints.

use sapphire_body::{Body, JointLimit, JointRest, Joints, SegmentBinding, SegmentId, SegmentStrength};
use sapphire_body_pose::{CharacterPose, Transform};
use sapphire_math::Vec3;
use sapphire_serialize::AssetId;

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

/// Its body, for a skeleton that rests as `rest`, `pose`'s joints or the first of them. Its limits are few and round, each
/// about the axes of its own joint.
#[allow(dead_code, reason = "for the tests that open a limit")]
pub fn body(pose: &CharacterPose, rest: &[Transform]) -> Body {
    made(pose, rest, None, |_, limit| limit, |_, strength| strength)
}

/// Its body with a person's limits, about its bones: what a drop is measured with. An elbow and a knee stray by 5°, a
/// forearm rolls and a shin hardly turns, as every cooked body has them.
#[allow(dead_code, reason = "for the tests that drop it")]
pub fn person(pose: &CharacterPose) -> Body {
    person_with(pose, None, |_, strength| strength)
}

/// The same, each joint pulling as `strength` changes the plain one.
#[allow(dead_code, reason = "for the test of what each pulls")]
pub fn person_pulling(
    pose: &CharacterPose,
    strength: impl Fn(SegmentId, SegmentStrength) -> SegmentStrength,
) -> Body {
    person_with(pose, None, strength)
}

/// The same, whose feet come to rest at `foot` when nobody holds them.
#[allow(dead_code, reason = "for the test that lets go of its feet")]
pub fn person_whose_feet_rest(pose: &CharacterPose, foot: Option<JointRest>) -> Body {
    person_with(pose, foot, |_, strength| strength)
}

fn person_with(
    pose: &CharacterPose,
    foot: Option<JointRest>,
    strength: impl Fn(SegmentId, SegmentStrength) -> SegmentStrength,
) -> Body {
    use SegmentId as S;
    let rest = pose.rest();
    // The way to a segment's joint from the one over it, past any helper between them.
    let to = |next: SegmentId| {
        path(next).iter().map(|&joint| rest[usize::from(joint)].translation).sum::<Vec3>().normalize()
    };
    let limit = |id, limit| {
        // Its bone, and how far it swings and twists, or how far it closes, in degrees.
        let (bone, swing, most) = match id {
            S::Abdomen => (to(S::Chest), 30.0, 25.0),
            S::Chest => (to(S::Neck), 30.0, 25.0),
            S::Head => (Vec3::Y, 45.0, 60.0),
            S::LeftUpperArm => (to(S::LeftForearm), 100.0, 80.0),
            S::RightUpperArm => (to(S::RightForearm), 100.0, 80.0),
            S::LeftForearm | S::LeftHand => (to(S::LeftHand), 0.0, 145.0),
            S::RightForearm | S::RightHand => (to(S::RightHand), 0.0, 145.0),
            S::LeftThigh => (to(S::LeftShin), 80.0, 35.0),
            S::RightThigh => (to(S::RightShin), 80.0, 35.0),
            S::LeftShin => (to(S::LeftFoot), 0.0, 150.0),
            S::RightShin => (to(S::RightFoot), 0.0, 150.0),
            // To its toes, which no segment is on.
            S::LeftFoot => (rest[9].translation.normalize(), 35.0, 15.0),
            S::RightFoot => (rest[13].translation.normalize(), 35.0, 15.0),
            S::Pelvis | S::Neck | S::LeftClavicle | S::RightClavicle => return limit,
        };
        let beside = if bone.dot(Vec3::Z).abs() < 0.9 { Vec3::Z } else { Vec3::Y };
        let across = (beside - bone * bone.dot(beside)).normalize().to_array();
        let (swing, most) = (f32::to_radians(swing), f32::to_radians(most));
        match limit {
            JointLimit::SwingTwist { reference, margin, .. } => JointLimit::SwingTwist {
                twist_axis: bone.to_array(),
                swing_axis: across,
                reference,
                swing: [-swing, swing, -swing, swing],
                twist: [-most, most],
                margin,
            },
            JointLimit::Hinge { reference, margin, .. } => {
                // A forearm closes to the front, a shin to the back.
                let shin = matches!(id, S::LeftShin | S::RightShin);
                let (front, turn) = if shin { (Vec3::NEG_Z, 5.0) } else { (Vec3::Z, 80.0) };
                let turn = f32::to_radians(turn);
                JointLimit::Hinge {
                    axis: bone.cross(front).normalize().to_array(),
                    along: bone.to_array(),
                    reference,
                    range: [f32::to_radians(-5.0), most],
                    slack: f32::to_radians(5.0),
                    turn: [-turn, turn],
                    margin,
                }
            }
            JointLimit::Wrist { reference, swing, twist, margin, .. } => JointLimit::Wrist {
                twist_axis: bone.to_array(),
                swing_axis: across,
                reference,
                swing,
                twist,
                margin,
            },
            JointLimit::Free => limit,
        }
    };
    made(pose, rest, foot, limit, strength)
}

/// What a segment weighs, in kilograms: about a person's 63 in all.
fn mass(id: SegmentId) -> f32 {
    use SegmentId as S;
    match id {
        S::Pelvis | S::Chest => 9.0,
        S::Abdomen | S::LeftThigh | S::RightThigh => 7.0,
        S::Neck | S::LeftClavicle | S::RightClavicle | S::LeftFoot | S::RightFoot => 1.0,
        S::Head => 5.0,
        S::LeftUpperArm | S::RightUpperArm => 2.0,
        S::LeftForearm | S::RightForearm => 1.28,
        // The two add up to 1.6 exactly.
        S::LeftHand | S::RightHand => 1.6 - 1.28,
        S::LeftShin | S::RightShin => 3.5,
    }
}

/// Its body, each joint's limit as `limit` changes the plain one, its feet resting at `foot`, and how hard each pulls as
/// `strength` changes it.
fn made(
    pose: &CharacterPose,
    rest: &[Transform],
    foot: Option<JointRest>,
    limit: impl Fn(SegmentId, JointLimit) -> JointLimit,
    strength: impl Fn(SegmentId, SegmentStrength) -> SegmentStrength,
) -> Body {
    let parents: Vec<_> =
        (0..rest.len()).map(|joint| pose.parent(joint).map(|parent| parent as u16)).collect();
    let mut body = plain::physique(RIG, parents.len() as u16, path);
    for segment in &mut body.segments {
        if let SegmentBinding::FixedParent { rotation, .. } = &mut segment.binding {
            *rotation = [0.0, 0.0, 0.0, 1.0];
        }
        segment.limit = limit(segment.id, segment.limit);
        segment.strength = strength(segment.id, segment.strength);
        segment.rest = foot.filter(|_| segment.id.is_foot());
        segment.mass = mass(segment.id);
    }
    body.measures.mass = body.segments.iter().map(|segment| segment.mass).sum();
    let joints = Joints { parents: &parents, rest };
    Body::new(body, RIG, joints).expect("its own skeleton").expect("a body")
}
