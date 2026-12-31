//! A plain body for tests, by itself: no skin to fit it to and no cook. Its segments all weigh, turn and are measured
//! alike.

use sapphire_body::*;
use sapphire_serialize::AssetId;

/// A body on the skeleton `rig` of a root, a joint a segment but the neck's and the clavicles', and a twist helper above
/// each hand: its profile and its joints' parents. The pelvis's joint is 1, the abdomen's 2 and the chest's 3.
pub fn body(rig: AssetId) -> (Physique, Vec<Option<u16>>) {
    let mut parents = vec![None];
    let mut at = [0; SegmentId::COUNT];
    let mut paths = Vec::new();
    for &id in SegmentId::ALL {
        let mut parent = id.parent().map_or(0, |above| at[above.index()]);
        let mut path = Vec::new();
        if !id.may_ride_parent() || id == SegmentId::Chest {
            if id == SegmentId::Pelvis {
                path.push(0);
            }
            for _ in 0..1 + usize::from(id.is_hand()) {
                parents.push(Some(parent));
                parent = parents.len() as u16 - 1;
                path.push(parent);
            }
        }
        at[id.index()] = parent;
        paths.push(path);
    }
    (physique(rig, parents.len() as u16, |id| paths[id.index()].clone()), parents)
}

/// A body on the skeleton `rig` that has `joints` joints, `trunk`'s its pelvis, its abdomen and its head, and after them
/// those this adds: its profile and the added joints' parents.
#[allow(dead_code, reason = "for the tests whose skeletons are small")]
pub fn limbs(rig: AssetId, joints: u16, trunk: [u16; 3]) -> (Physique, Vec<u16>) {
    let mut added = Vec::new();
    let mut at = [trunk[1]; SegmentId::COUNT];
    let mut paths = vec![Vec::new(); SegmentId::COUNT];
    for &id in SegmentId::ALL {
        let joint = match id {
            SegmentId::Pelvis => trunk[0],
            SegmentId::Abdomen => trunk[1],
            SegmentId::Head => trunk[2],
            id if id.may_ride_parent() => continue,
            id => {
                added.push(at[id.parent().expect("a limb hangs from something").index()]);
                joints + added.len() as u16 - 1
            }
        };
        at[id.index()] = joint;
        paths[id.index()].push(joint);
    }
    (physique(rig, joints + added.len() as u16, |id| paths[id.index()].clone()), added)
}

/// Whether it's part of a leg, which pulls harder, as in every cooked body.
fn is_leg(id: SegmentId) -> bool {
    use SegmentId as S;
    matches!(id, S::LeftThigh | S::RightThigh | S::LeftShin | S::RightShin | S::LeftFoot | S::RightFoot)
}

/// The body profile of a mesh on the skeleton `rig` of `joint_count` joints. `path` says which of them lead to a segment
/// from the one above it, its own the last. It gives none for one that has no joint and rides its parent, a little up it
/// and turned.
///
/// An upright bone's bend is about X and its length along Y. Limits stand at 0 where a segment is turned as its parent.
pub fn physique(rig: AssetId, joint_count: u16, path: impl Fn(SegmentId) -> Vec<u16>) -> Physique {
    let mut profile = Physique { joint_count, ..Physique::none(rig) };
    for &id in SegmentId::ALL {
        let mut path = path(id);
        let binding = match path.pop() {
            Some(joint) => {
                let helpers = Span { first: profile.joint_paths.len() as u16, count: path.len() as u16 };
                profile.joint_paths.append(&mut path);
                SegmentBinding::Joint { joint, helpers }
            }
            None => {
                SegmentBinding::FixedParent { translation: [0.03, 0.1, 0.0], rotation: [0.0, 0.6, 0.0, 0.8] }
            }
        };
        profile.segments.push(Segment {
            id,
            parent: id.parent(),
            binding,
            has_solved_translation: id == SegmentId::Pelvis,
            strength: SegmentStrength {
                frequency_hz: if is_leg(id) { 6.0 } else { 4.0 },
                damping_ratio: 1.0,
                max_torque: 90.0,
            },
            mass: 2.0,
            inertia: [0.02, 0.01, 0.02],
            inertia_turn: [0.0, 0.0, 0.0, 1.0],
            com_offset: [0.0, 0.1, 0.0],
            limit: match id {
                SegmentId::Pelvis => JointLimit::Free,
                id if id.is_hinged() => JointLimit::Hinge {
                    axis: [1.0, 0.0, 0.0],
                    along: [0.0, 1.0, 0.0],
                    reference: [0.0, 0.0, 0.0, 1.0],
                    range: [-0.1, 2.6],
                    slack: 0.1,
                    turn: [-1.4, 1.4],
                    margin: 0.1,
                },
                id if id.is_hand() => JointLimit::Wrist {
                    twist_axis: [0.0, 1.0, 0.0],
                    swing_axis: [1.0, 0.0, 0.0],
                    reference: [0.0, 0.0, 0.0, 1.0],
                    swing: [-1.3, 1.3, -0.6, 0.6],
                    twist: [-1.4, 1.4],
                    margin: 0.1,
                },
                _ => JointLimit::SwingTwist {
                    twist_axis: [0.0, 1.0, 0.0],
                    swing_axis: [1.0, 0.0, 0.0],
                    reference: [0.0, 0.0, 0.0, 1.0],
                    swing: [-0.5, 1.0, -0.5, 0.5],
                    twist: [-0.3, 0.3],
                    margin: 0.1,
                },
            },
            pose_weight: 1.0,
        });
    }
    profile.proxies = ProxyId::ALL
        .iter()
        .map(|&id| BodyProxy {
            id,
            segment: id.segment(),
            a: [0.0; 3],
            b: [0.0, 0.2, 0.0],
            radius_a: 0.05,
            radius_b: 0.04,
        })
        .collect();
    profile.soft = vec![SoftRegion {
        proxy: ProxyId::Pelvis,
        center: [0.0; 3],
        extent: [0.1; 3],
        compression_m: 0.012,
        rest_depth_m: 0.004,
        falloff_m: 0.006,
        bulge: 0.5,
        bulge_width_m: 0.02,
    }];
    profile.anchors = AnchorId::standard()
        .map(|id| BodyAnchor {
            id: id.number(),
            effector: EffectorId::standard(id).expect("a standard anchor").anchor().number(),
            segment: SegmentId::Pelvis,
            proxy: ProxyId::Pelvis,
            point: [0.0, 0.0, 0.05],
            normal: [0.0, 0.0, 1.0],
            tangent: [0.0, 1.0, 0.0],
            offset: 0.0,
            radius: 0.02,
            region: Some(0),
        })
        .collect();
    profile.self_pairs =
        vec![SelfPair { a: ProxyId::LeftThigh, b: ProxyId::RightThigh, keep_out: true, deform: true }];
    profile.measures = BodyMeasures {
        stature: 1.6,
        hip_height: 0.8,
        chest_depth: 0.2,
        shoulder_width: 0.3,
        hip_width: 0.2,
        upper_arm: 0.3,
        forearm: 0.3,
        hand: 0.15,
        thigh: 0.4,
        shin: 0.4,
        foot: 0.2,
        mass: 38.0,
    };
    profile
}
