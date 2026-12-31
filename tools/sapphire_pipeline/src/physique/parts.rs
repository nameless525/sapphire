//! What a body profile holds besides its joints, capsules, anchors and limits: how it is measured, how hard it is to
//! turn, how it holds a pose, where it gives, and which of its own parts can meet.

use glam::{DMat3, DQuat, DVec3};
use sapphire_assets::physique::{PhysiqueOverride, on_either_side};
use sapphire_body::{
    AnchorId, BodyMeasures, Capsule, LEAST_RADIUS, ProxyId, SegmentId, SegmentStrength, SelfPair, SoftRegion,
    across,
};

use super::anchors::Place;
use super::fit::PROXIES;
use super::rig::Body;
use super::skin::Skin;

/// The share of its compression a region is pressed in by a contact at rest.
const REST: f32 = 0.35;
const FALLOFF: f32 = 0.006;
const BULGE: f32 = 0.5;
const BULGE_WIDTH: f32 = 0.02;
const GRAVITY: f64 = 9.81;

/// The body's sizes, from its joints, capsules and anchors.
pub fn measures(body: &Body, skin: &Skin, capsules: &[Capsule; PROXIES], places: &[Place]) -> BodyMeasures {
    let at = |name: &str| places[AnchorId::named(name).expect("a standard anchor").index()].point;
    let apart = |a: SegmentId, b: SegmentId| (body.pivot(a) - body.pivot(b)).length();
    // Left and right averaged.
    let both = |left: SegmentId, of: &dyn Fn(SegmentId) -> f64| (of(left) + of(left.mirror())) * 0.5;
    let bone = |id: SegmentId| {
        let (from, to) = body.bone(id);
        (to - from).length()
    };
    let sole =
        ["heel_l", "heel_r", "ball_l", "ball_r"].map(|name| at(name).y).into_iter().fold(f64::MAX, f64::min);
    let chest = [ProxyId::LowerChest, ProxyId::UpperChest].map(|id| capsules[id.index()]);
    let chest = extent(&chest, DVec3::Z);
    let hand = |id: SegmentId| {
        let tips = at(if id == SegmentId::LeftHand { "fingertips_l" } else { "fingertips_r" });
        (tips - body.pivot(id)).length()
    };
    let foot = |id: SegmentId| {
        let (ankle, tip) = body.bone(id);
        let along = DVec3::new(tip.x - ankle.x, 0.0, tip.z - ankle.z).try_normalize().unwrap_or(DVec3::Z);
        let (mut least, mut most) = (f64::MAX, f64::MIN);
        for point in skin.of(&[id]) {
            least = least.min(point.at.dot(along));
            most = most.max(point.at.dot(along));
        }
        if most > least {
            return most - least;
        }
        let proxy = if id == SegmentId::LeftFoot { ProxyId::LeftFoot } else { ProxyId::RightFoot };
        let [least, most] = extent(&[capsules[proxy.index()]], along);
        most - least
    };
    BodyMeasures {
        stature: (at("crown").y - sole) as f32,
        hip_height: (body.landmarks.sockets.y - sole) as f32,
        chest_depth: (chest[1] - chest[0]) as f32,
        shoulder_width: apart(SegmentId::LeftUpperArm, SegmentId::RightUpperArm) as f32,
        hip_width: apart(SegmentId::LeftThigh, SegmentId::RightThigh) as f32,
        upper_arm: both(SegmentId::LeftUpperArm, &bone) as f32,
        forearm: both(SegmentId::LeftForearm, &bone) as f32,
        hand: both(SegmentId::LeftHand, &hand) as f32,
        thigh: both(SegmentId::LeftThigh, &bone) as f32,
        shin: both(SegmentId::LeftShin, &bone) as f32,
        foot: both(SegmentId::LeftFoot, &foot) as f32,
        mass: body.segments.iter().map(|segment| segment.mass).sum::<f64>() as f32,
    }
}

/// How far `capsules` reach along the unit `axis`: least and most.
fn extent(capsules: &[Capsule], axis: DVec3) -> [f64; 2] {
    let (mut least, mut most) = (f64::MAX, f64::MIN);
    for capsule in capsules {
        for (end, radius) in [(capsule.a, capsule.radius_a), (capsule.b, capsule.radius_b)] {
            least = least.min(end.dot(axis) - radius);
            most = most.max(end.dot(axis) + radius);
        }
    }
    [least, most]
}

/// How hard segment `id` is to turn about its middle of mass, along axes the turn takes to its frame: an upright
/// cylinder with an elliptical base, as wide, as deep and as long as its capsules. A clavicle has none, and is a
/// rod along its bone.
pub fn inertia(body: &Body, capsules: &[Capsule; PROXIES], id: SegmentId) -> ([f64; 3], DQuat) {
    let segment = body.segment(id);
    let (from, to) = body.bone(id);
    let along = (to - from).try_normalize().unwrap_or(DVec3::Y);
    let wide = across(if along.x.abs() < 0.7 { DVec3::X } else { DVec3::Z }, along);
    let deep = wide.cross(along);
    let own: Vec<Capsule> = ProxyId::ALL
        .iter()
        .filter(|proxy| proxy.segment() == id)
        .map(|proxy| capsules[proxy.index()])
        .collect();
    let half = |axis: DVec3| {
        let [least, most] = extent(&own, axis);
        (most - least) * 0.5
    };
    let [x, y, z] = if own.is_empty() {
        let radius = 0.03 * body.landmarks.size;
        [radius, (to - from).length() * 0.5, radius]
    } else {
        [half(wide), half(along), half(deep)]
    };
    let mass = segment.mass;
    let long = y * y / 3.0;
    let about = [mass * (z * z * 0.25 + long), mass * (x * x + z * z) * 0.25, mass * (x * x * 0.25 + long)];
    let axes = DQuat::from_mat3(&DMat3::from_cols(wide, along, deep));
    (about, (segment.frame.rotation.conjugate() * axes).normalize())
}

/// How hard segment `id` holds its pose, for every solver that pulls a body to one: the legs hold their stance harder than
/// the upper body reels. When a struck body must be back (`RagdollReactions`) is tuned to these.
///
/// Its torque holds three times the weight of all that hangs from its joint, straight out.
pub fn strength(body: &Body, id: SegmentId) -> SegmentStrength {
    let frequency_hz = match id {
        SegmentId::LeftThigh
        | SegmentId::RightThigh
        | SegmentId::LeftShin
        | SegmentId::RightShin
        | SegmentId::LeftFoot
        | SegmentId::RightFoot => 6.0,
        SegmentId::Pelvis
        | SegmentId::Abdomen
        | SegmentId::Chest
        | SegmentId::Neck
        | SegmentId::Head
        | SegmentId::LeftClavicle
        | SegmentId::RightClavicle
        | SegmentId::LeftUpperArm
        | SegmentId::RightUpperArm
        | SegmentId::LeftForearm
        | SegmentId::RightForearm
        | SegmentId::LeftHand
        | SegmentId::RightHand => 4.0,
    };
    let (mass, center) = body.subtree(id);
    // A pelvis is near the middle of all it holds, and would have no lever at all.
    let lever = (center - body.pivot(id)).length().max(0.05 * body.landmarks.size);
    SegmentStrength { frequency_hz, damping_ratio: 1.0, max_torque: (3.0 * mass * GRAVITY * lever) as f32 }
}

/// How much a solver resists moving segment `id` away from its pose.
pub const fn pose_weight(id: SegmentId) -> f32 {
    match id {
        SegmentId::Pelvis => 4.0,
        SegmentId::Abdomen | SegmentId::Chest => 2.5,
        SegmentId::LeftClavicle | SegmentId::RightClavicle | SegmentId::LeftThigh | SegmentId::RightThigh => {
            1.5
        }
        SegmentId::Neck
        | SegmentId::Head
        | SegmentId::LeftUpperArm
        | SegmentId::RightUpperArm
        | SegmentId::LeftShin
        | SegmentId::RightShin => 1.0,
        SegmentId::LeftForearm | SegmentId::RightForearm => 0.7,
        SegmentId::LeftFoot | SegmentId::RightFoot => 0.6,
        SegmentId::LeftHand | SegmentId::RightHand => 0.4,
    }
}

/// How deep the flesh of proxy `id` can be pressed in where no document says, in metres. The rest of a body is bone
/// close under its skin, and gives nothing.
const fn flesh(id: ProxyId) -> f32 {
    match id {
        ProxyId::Pelvis | ProxyId::Abdomen | ProxyId::LeftThigh | ProxyId::RightThigh => 0.012,
        ProxyId::LowerChest | ProxyId::UpperChest => 0.008,
        ProxyId::LeftUpperArm | ProxyId::RightUpperArm => 0.006,
        ProxyId::Neck
        | ProxyId::Head
        | ProxyId::LeftForearm
        | ProxyId::RightForearm
        | ProxyId::LeftHand
        | ProxyId::RightHand
        | ProxyId::LeftShin
        | ProxyId::RightShin
        | ProxyId::LeftFoot
        | ProxyId::RightFoot => 0.0,
    }
}

/// Where the body gives: a region over the whole of each proxy that has `flesh` to give, or that the document says
/// has, down to the thickness that always stays. One with none has no region, which tells a reader that it is hard.
pub fn soft(body: &Body, capsules: &[Capsule; PROXIES], document: &PhysiqueOverride) -> Vec<SoftRegion> {
    ProxyId::ALL
        .iter()
        .filter_map(|&id| {
            let capsule = capsules[id.index()];
            let wanted = on_either_side(&document.soft, id, id.mirror(), document.asymmetric);
            let compression_m = wanted.map_or(flesh(id).min(core(&capsule)), |(&wanted, _)| wanted);
            let frame = body.segment(id.segment()).frame;
            let size = DVec3::AXES.map(|axis| {
                let [least, most] = extent(&[capsule], frame.rotation * axis);
                ((most - least) * 0.5) as f32
            });
            (compression_m > 0.0).then(|| SoftRegion {
                proxy: id,
                center: frame.local((capsule.a + capsule.b) * 0.5).as_vec3().to_array(),
                extent: size,
                compression_m,
                rest_depth_m: compression_m * REST,
                falloff_m: FALLOFF,
                bulge: BULGE,
                bulge_width_m: BULGE_WIDTH,
            })
        })
        .collect()
}

/// How deep a capsule can be pressed in, down to the thickness that always stays.
pub fn core(capsule: &Capsule) -> f32 {
    capsule.radius_a.min(capsule.radius_b) as f32 - LEAST_RADIUS
}

/// The body's own parts that most often meet, in order: the list that [`Physique::self_pairs`] speaks of, and all it has
/// room for. Two that touch as the body rests aren't kept apart, or a solver would fight the rest pose; they still press
/// each other in, if either gives.
///
/// [`Physique::self_pairs`]: sapphire_body::Physique::self_pairs
pub fn self_pairs(capsules: &[Capsule; PROXIES], soft: &[SoftRegion]) -> Vec<SelfPair> {
    use ProxyId as P;
    let mut pairs = vec![
        (P::LeftHand, P::RightHand),
        (P::LeftThigh, P::RightThigh),
        (P::LeftShin, P::RightShin),
        (P::LeftFoot, P::RightFoot),
    ];
    for (forearm, hand, upper_arm, thigh, shin) in [
        (P::LeftForearm, P::LeftHand, P::LeftUpperArm, P::LeftThigh, P::LeftShin),
        (P::RightForearm, P::RightHand, P::RightUpperArm, P::RightThigh, P::RightShin),
    ] {
        for torso in [P::Pelvis, P::Abdomen, P::LowerChest, P::UpperChest] {
            pairs.extend([(torso, forearm), (torso, hand)]);
        }
        pairs.extend([
            (P::LowerChest, upper_arm),
            (P::UpperChest, upper_arm),
            (upper_arm, forearm),
            (forearm, thigh),
            (hand, thigh),
            (thigh, shin),
        ]);
    }
    pairs.sort_unstable();
    let gives = |id: ProxyId| soft.iter().any(|region| region.proxy == id);
    pairs
        .into_iter()
        .map(|(a, b)| SelfPair {
            a,
            b,
            keep_out: gap(&capsules[a.index()], &capsules[b.index()]) > 0.0,
            deform: gives(a) || gives(b),
        })
        .filter(|pair| pair.keep_out || pair.deform)
        .collect()
}

/// How far apart two capsules are, below zero where they overlap: from points along the first.
fn gap(a: &Capsule, b: &Capsule) -> f64 {
    (0..=32)
        .map(|step| {
            let share = f64::from(step) / 32.0;
            b.distance(a.a + (a.b - a.a) * share) - a.radius(share)
        })
        .fold(f64::INFINITY, f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physique::figure::figure;

    fn close(found: f64, wanted: f64) -> bool {
        (found - wanted).abs() < wanted * 1e-5
    }

    /// Against cylinders worked out by hand: m·r²/2 about its own axis and m·(3r² + h²)/12 across it, and for one of
    /// half widths a and b, m·(a² + b²)/4 about its axis and m·(3b² + h²)/12 about a.
    #[test]
    fn a_segment_is_as_hard_to_turn_as_its_cylinder() {
        let figure = figure();
        let mut capsules = figure.capsules;
        // 0.5 m long from ball to ball and 0.05 m in radius.
        capsules[ProxyId::LeftShin.index()] = Capsule {
            a: DVec3::new(0.09, 0.47, 0.0),
            b: DVec3::new(0.09, 0.07, 0.0),
            radius_a: 0.05,
            radius_b: 0.05,
        };
        // Across the body: 0.4 m wide, 0.2 m deep and 0.2 m high.
        capsules[ProxyId::Pelvis.index()] = Capsule {
            a: DVec3::new(0.1, 0.9, 0.0),
            b: DVec3::new(-0.1, 0.9, 0.0),
            radius_a: 0.1,
            radius_b: 0.1,
        };
        for (id, wide, along, deep) in [
            (SegmentId::LeftShin, 0.2575 / 12.0, 0.00125, 0.2575 / 12.0),
            (SegmentId::Pelvis, 0.07 / 12.0, 0.0125, 0.16 / 12.0),
        ] {
            let segment = figure.body.segment(id);
            let (found, turn) = inertia(&figure.body, &capsules, id);
            for (found, wanted) in found.into_iter().zip([wide, along, deep]) {
                assert!(
                    close(found, segment.mass * wanted),
                    "{id:?}: {found}, not {}",
                    segment.mass * wanted
                );
            }
            // Wide is side to side, and along is up or down the bone.
            let axes = segment.frame.rotation * turn;
            assert!((axes * DVec3::X).x.abs() > 0.999_999 && (axes * DVec3::Y).y.abs() > 0.999_999, "{id:?}");
        }
    }

    /// Three times the weight of what hangs from the joint, straight out: the forearm's middle is 0.12 m from the
    /// elbow and its hand's, a fifth of the two, at 0.27 m. The hand's own is nearer its wrist than any lever counts.
    #[test]
    fn a_joint_holds_three_times_what_hangs_from_it() {
        let body = figure().body;
        let mass = |id: SegmentId| body.segment(id).mass;
        let hand = mass(SegmentId::LeftHand);
        let arm = mass(SegmentId::LeftForearm) + hand;
        for (id, torque, frequency) in [
            (SegmentId::LeftForearm, 3.0 * 9.81 * arm * 0.15, 4.0),
            (SegmentId::LeftHand, 3.0 * 9.81 * hand * 0.05, 4.0),
        ] {
            let found = strength(&body, id);
            assert!(close(f64::from(found.max_torque), torque), "{id:?}: {}, not {torque}", found.max_torque);
            assert_eq!((found.frequency_hz, found.damping_ratio), (frequency, 1.0), "{id:?}");
        }
    }
}
