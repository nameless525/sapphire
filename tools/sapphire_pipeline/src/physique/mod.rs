//! Body profiles at cook (M7 I2): what each humanoid mesh's body is made of, for poses that touch.
//!
//! - [`rig`]: its 19 segments, from its skeleton and that skeleton's ragdoll.
//! - [`skin`]: what of its mesh is its body, as the skeleton rests.
//! - [`fit`]: the 18 capsules in that skin.
//! - [`anchors`]: the 67 places on it that a contact can name.
//! - [`limits`]: how far each segment turns, as far as the kind's own clips turn it.
//! - [`parts`]: its measures, its strength, where it gives and which of its parts can meet.
//!
//! All of it is scalar `f64` arithmetic in a fixed order, so every system cooks the same bytes.

use glam::DVec3;
use sapphire_assets::clip::ArchivedClip;
use sapphire_assets::physique::{
    BodyAnchor, BodyProxy, FitSource, Physique, ProxyId, Segment, SegmentBinding, SegmentId,
    standard_effector,
};
use sapphire_assets::ragdoll::CookedRagdoll;
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::ArchivedSkeleton;
use sapphire_serialize::AssetId;

use crate::mesh::ImportedMesh;

pub mod anchors;
#[cfg(test)]
mod figure;
pub mod fit;
pub mod limits;
pub mod parts;
pub mod rig;
pub mod skin;

/// What a body profile is made from.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    /// The skeleton's ID.
    pub rig: AssetId,
    pub skeleton: &'a ArchivedSkeleton,
    /// The skeleton's humanoid map.
    pub bones: &'a [(HumanBone, usize)],
    /// The skeleton's ragdoll, after its document.
    pub ragdoll: &'a CookedRagdoll,
    /// The segments whose limits that document set.
    pub locked: &'a [SegmentId],
    /// The mesh, on that skeleton's joints.
    pub mesh: &'a ImportedMesh,
    /// The skeleton's clips.
    pub clips: &'a [&'a ArchivedClip],
}

/// A body profile, and what its report says of how it was made.
pub struct Made {
    pub physique: Physique,
    pub body: rig::Body,
    pub skin: skin::Skin,
    pub capsules: [fit::Capsule; fit::PROXIES],
    /// The standard anchors, by number.
    pub places: Vec<anchors::Place>,
    /// Each segment's limit, by its number.
    pub limits: Vec<limits::Widened>,
}

/// The body profile of `source`.
pub fn make(source: &Source<'_>) -> Result<Made, rig::RigError> {
    let body = rig::Body::new(source.skeleton, source.bones, source.ragdoll)?;
    let rest = rig::rest_frames(source.skeleton)?;
    let mut skin = skin::Skin::new(source.mesh, &body, &rest, &skin::Choice::default());
    let fitted = skin.samples.len().min(skin.points.len()) >= skin::LEAST_SKIN;
    if !fitted {
        let left_out = skin.left_out + skin.points.len();
        skin = skin::Skin::default();
        skin.left_out = left_out;
    }
    let capsules = fit::fit(&body, &skin, true, &[None; fit::PROXIES]);
    let places = anchors::place(&body, &skin, &capsules, true);

    let seeds = limits::seeds(&body, source.ragdoll, &rest, source.locked);
    let mut widening = limits::Widening::new(seeds);
    for clip in source.clips {
        widening.play(&body, source.skeleton, clip);
    }
    let limits = widening.widened();

    let soft = parts::soft(&body, &capsules);
    let physique = Physique {
        rig: source.rig,
        joint_count: source.skeleton.len() as u16,
        fit: if fitted { FitSource::Mesh } else { FitSource::RigOnly },
        measures: parts::measures(&body, &skin, &capsules, &places),
        segments: SegmentId::ALL
            .iter()
            .map(|&id| segment(&body, &capsules, id, &limits[id.index()]))
            .collect(),
        joint_paths: body.joint_paths.clone(),
        proxies: ProxyId::ALL.iter().map(|&id| proxy(&body, id, &capsules[id.index()])).collect(),
        anchors: places.iter().zip(0..).map(|(place, id)| anchor(&body, &soft, id, place)).collect(),
        self_pairs: parts::self_pairs(&capsules, &soft),
        soft,
    };
    Ok(Made { physique, body, skin, capsules, places, limits })
}

fn array(v: DVec3) -> [f32; 3] {
    v.as_vec3().to_array()
}

fn segment(
    body: &rig::Body,
    capsules: &[fit::Capsule; fit::PROXIES],
    id: SegmentId,
    limit: &limits::Widened,
) -> Segment {
    let part = body.segment(id);
    let binding = match part.moves {
        rig::Moves::Joint { joint, helpers } => SegmentBinding::Joint { joint, helpers },
        rig::Moves::Parent => {
            let parent = id.parent().expect("only segments with a parent ride one");
            let local = body.segment(parent).frame.inverse().then(part.frame);
            SegmentBinding::FixedParent {
                translation: array(local.position),
                rotation: local.rotation.to_array().map(|part| part as f32),
            }
        }
    };
    let (inertia, turn) = parts::inertia(body, capsules, id);
    Segment {
        id,
        parent: id.parent(),
        binding,
        has_solved_translation: id == SegmentId::Pelvis,
        strength: parts::strength(body, id),
        mass: part.mass as f32,
        inertia: inertia.map(|about| about as f32),
        inertia_turn: turn.to_array().map(|part| part as f32),
        com_offset: array(part.frame.local(part.center)),
        limit: limit.bound.cooked(),
        pose_weight: parts::pose_weight(id),
    }
}

fn proxy(body: &rig::Body, id: ProxyId, capsule: &fit::Capsule) -> BodyProxy {
    let frame = body.segment(id.segment()).frame;
    BodyProxy {
        id,
        segment: id.segment(),
        a: array(frame.local(capsule.a)),
        b: array(frame.local(capsule.b)),
        radius_a: capsule.radius_a as f32,
        radius_b: capsule.radius_b as f32,
    }
}

fn anchor(
    body: &rig::Body,
    soft: &[sapphire_assets::physique::SoftRegion],
    id: u8,
    place: &anchors::Place,
) -> BodyAnchor {
    let segment = place.proxy.segment();
    let frame = body.segment(segment).frame;
    BodyAnchor {
        id,
        effector: standard_effector(id),
        segment,
        proxy: place.proxy,
        point: array(frame.local(place.point)),
        normal: array(frame.local_direction(place.normal)),
        tangent: array(frame.local_direction(place.tangent)),
        offset: place.offset as f32,
        radius: place.radius as f32,
        region: soft.iter().position(|region| region.proxy == place.proxy).map(|region| region as u8),
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::physique::{
        ANCHOR_LIMIT, ANCHORS, FIRST_CUSTOM_ANCHOR, SegmentBinding, anchor_named,
    };
    use sapphire_assets::skeleton::Skeleton;
    use sapphire_contact::{AnchorId, EffectorMap};

    use super::figure::{RIG, figure};
    use super::*;

    #[test]
    fn a_body_is_a_profile_its_format_takes() {
        let figure = figure();
        let made = figure.make(&[], &[]);
        let bytes = made.physique.to_cooked().expect("the format takes it");
        let again = figure.make(&[], &[]).physique.to_cooked().expect("cooks");
        assert_eq!(bytes.as_slice(), again.as_slice(), "twice the same");
        let read = Physique::from_cooked(&bytes).expect("reads");
        assert_eq!(read, made.physique);
        let worn = read.body_on(RIG, Skeleton::read(&figure.skeleton).expect("reads"));
        assert!(worn.expect("its own skeleton").is_some());
        assert_eq!(read.fit, FitSource::Mesh);

        let measures = read.measures;
        for (name, value, near) in [
            ("stature", measures.stature, 1.7),
            ("hip height", measures.hip_height, 0.85),
            ("shoulders", measures.shoulder_width, 0.34),
            ("hips", measures.hip_width, 0.18),
            ("upper arm", measures.upper_arm, 0.26),
            ("shin", measures.shin, 0.4),
        ] {
            assert!((value - near).abs() < 0.04, "{name} {value}");
        }
        // Heavier parts are harder to turn, and an arm turns most easily about itself.
        let inertia = |id: SegmentId| read.segments[id.index()].inertia;
        assert!(inertia(SegmentId::Chest)[0] > inertia(SegmentId::LeftForearm)[0] * 5.0);
        let [x, y, z] = inertia(SegmentId::LeftForearm);
        assert!(y < x * 0.5 && y < z * 0.5, "{x} {y} {z}");
        let holds = |id: SegmentId| read.segments[id.index()].strength.max_torque;
        assert!(holds(SegmentId::LeftUpperArm) > holds(SegmentId::LeftForearm));
        assert!(holds(SegmentId::LeftForearm) > holds(SegmentId::LeftHand));
        // Only what has flesh has a region, so a reader takes every other part as hard.
        let gives: Vec<_> = read.soft.iter().map(|region| (region.proxy, region.compression_m)).collect();
        let flesh = [
            (ProxyId::Pelvis, 0.012),
            (ProxyId::Abdomen, 0.012),
            (ProxyId::LowerChest, 0.008),
            (ProxyId::UpperChest, 0.008),
            (ProxyId::LeftUpperArm, 0.006),
            (ProxyId::RightUpperArm, 0.006),
            (ProxyId::LeftThigh, 0.012),
            (ProxyId::RightThigh, 0.012),
        ];
        assert_eq!(gives, flesh);
        // Its thighs lie apart and are kept so; its upper arms start in its chest.
        let pair = |a, b| read.self_pairs.iter().find(|pair| (pair.a, pair.b) == (a, b)).expect("a pair");
        let arm = pair(ProxyId::UpperChest, ProxyId::LeftUpperArm);
        assert!(arm.deform && !arm.keep_out);
        assert!(pair(ProxyId::LeftHand, ProxyId::RightHand).keep_out);
    }

    #[test]
    fn a_mesh_with_no_skin_keeps_the_skeletons_proportions_and_says_so() {
        let mut figure = figure();
        figure.mesh.materials[0].name = "Hair".into();
        let made = figure.make(&[], &[]);
        assert_eq!(made.physique.fit, FitSource::RigOnly);
        made.physique.to_cooked().expect("still a profile");
        assert_eq!(made.capsules[0].radius_a, fit::ratios(&figure.body)[0].radius_a);
    }

    /// `sapphire_contact` numbers anchors, hands, feet and segments, and this format does too. The two crates don't
    /// know each other, so this holds them to one numbering.
    #[test]
    fn a_profile_and_a_contact_number_a_body_alike() {
        assert_eq!(SegmentId::ALL.len(), usize::from(sapphire_contact::SegmentId::COUNT));
        assert_eq!(usize::from(ANCHOR_LIMIT), AnchorId::LIMIT);
        let taken: Vec<u8> = (0..=u8::MAX).filter(|&number| AnchorId::new(number).is_some()).collect();
        let standard = 0..ANCHORS.len() as u8;
        assert_eq!(taken, standard.clone().chain(FIRST_CUSTOM_ANCHOR..ANCHOR_LIMIT).collect::<Vec<_>>());
        let map = EffectorMap::new(&[]).expect("the standard body");
        for number in standard {
            let slot = map.slot(AnchorId::new(number).expect("standard")).expect("a part");
            assert_eq!(slot.anchor().number(), standard_effector(number), "{}", ANCHORS[usize::from(number)]);
        }
        // The hands and feet, by the names an author writes.
        for (part, others) in [
            ("palm_l", ["hand_back_l", "fingertips_l"]),
            ("palm_r", ["hand_back_r", "fingertips_r"]),
            ("heel_l", ["ball_l", "instep_l"]),
            ("heel_r", ["ball_r", "instep_r"]),
        ] {
            let part = anchor_named(part).expect("known");
            for other in others {
                assert_eq!(standard_effector(anchor_named(other).expect("known")), part);
            }
        }
        // A hand rides the segment the contact's pose buffer keeps for it.
        let made = figure().make(&[], &[]).physique;
        assert!(made.segments.iter().zip(0..).all(|(segment, number)| segment.id.index() == number));
        assert!(matches!(made.segments[0].binding, SegmentBinding::Joint { .. }));
    }
}
