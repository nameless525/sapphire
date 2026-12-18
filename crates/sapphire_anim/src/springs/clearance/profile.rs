//! Bind-time selectors for the twelve-strand clearance solver.

use super::Vec3;

/// Matches the heroine's strand routing and body-joint convention. Material, spring and morph
/// names are exact, except for the hair root prefix followed by a strand number (01 through 12).
/// Regions are in rest-model metres, Y up and Z forward, before applying `scale` about the origin.
/// Scaling changes sample selection, leaving physical contact tolerances in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClearanceProfile<'a> {
    pub shirt_material: &'a str,
    pub hair_material: &'a str,
    pub body_material: &'a str,
    pub face_material: &'a str,
    pub hair_spring: &'a str,
    pub hair_root_prefix: &'a str,
    /// Retained for the existing static [`crate::SpringBones::underarm_morph`] binding.
    pub underarm_target: &'static str,
    /// Left sleeve, right onset and right crest morphs.
    pub sleeve_targets: [&'a str; 3],
    /// Model size relative to these rest regions.
    pub scale: f32,
    /// Minimum height of the shirt and arm patches for the two long locks.
    pub upper_min_y: f32,
    /// Inclusive medial leg strip on either side of X = 0, Z = 0.
    pub leg_y: [f32; 2],
    pub leg_half_width: f32,
    pub leg_half_depth: f32,
    /// Outward-facing cheek near the short front locks.
    pub cheek_y: [f32; 2],
    pub cheek_min_z: f32,
    pub cheek_reach: f32,
    /// Right underarm fold and adjacent skin (also X below arm_max_x and Y above arm_min_y).
    pub underarm_center: Vec3,
    pub underarm_reach: f32,
    pub arm_max_x: f32,
    pub arm_min_y: f32,
    /// Local end offsets for dropped left fingertip joints, thumb through little finger.
    pub fingertips: [Vec3; 5],
}

impl Default for ClearanceProfile<'_> {
    fn default() -> Self {
        Self {
            shirt_material: "Tops_01_CLOTH",
            hair_material: "Hair_00_HAIR",
            body_material: "Body_00_SKIN",
            face_material: "Face_00_SKIN",
            hair_spring: "Hair",
            hair_root_prefix: "J_Sec_Hair1_",
            underarm_target: "__r10_right_underarm",
            sleeve_targets: ["__sleeve_p8_left", "__sleeve_p8_right_onset", "__sleeve_p8_right_crest"],
            scale: 1.0,
            upper_min_y: 0.86,
            leg_y: [0.33, 0.63],
            leg_half_width: 0.08,
            leg_half_depth: 0.085,
            cheek_y: [1.41, 1.55],
            cheek_min_z: 0.023,
            cheek_reach: 0.025,
            underarm_center: Vec3::new(-0.21, 1.19, 0.01),
            underarm_reach: 0.23,
            arm_max_x: -0.13,
            arm_min_y: 1.03,
            fingertips: [
                Vec3::new(0.022_038_998, -8.345_795e-8, 1.530_876_3e-7),
                Vec3::new(0.023_368_407, -8.568_288e-8, -8.913_02e-8),
                Vec3::new(0.024_743_27, 4.369_200_3e-7, 1.518_125_9e-8),
                Vec3::new(0.020_898_132, 2.448_655e-8, 4.258_938e-8),
                Vec3::new(0.019_241_221, -2.611_625_7e-7, -3.070_731_6e-8),
            ],
        }
    }
}

impl ClearanceProfile<'_> {
    /// Validate once and return regions in model space. No profile is retained per frame.
    pub(super) fn in_model(mut self) -> Option<Self> {
        let distinct = |names: [&str; 4]| {
            names.iter().enumerate().all(|(i, name)| !name.trim().is_empty() && !names[..i].contains(name))
        };
        let [left, onset, crest] = self.sleeve_targets;
        if !distinct([self.shirt_material, self.hair_material, self.body_material, self.face_material])
            || !distinct([self.underarm_target, left, onset, crest])
            || self.hair_spring.trim().is_empty()
            || self.hair_root_prefix.trim().is_empty()
            || !self.scale.is_finite()
            || self.scale <= 0.0
        {
            return None;
        }
        for tip in &mut self.fingertips {
            *tip *= self.scale;
            if !tip.length_squared().is_normal() {
                return None;
            }
        }
        self.underarm_center *= self.scale;
        for value in [
            &mut self.upper_min_y,
            &mut self.leg_half_width,
            &mut self.leg_half_depth,
            &mut self.cheek_min_z,
            &mut self.cheek_reach,
            &mut self.underarm_reach,
            &mut self.arm_max_x,
            &mut self.arm_min_y,
        ]
        .into_iter()
        .chain(&mut self.leg_y)
        .chain(&mut self.cheek_y)
        {
            *value *= self.scale;
            if !value.is_finite() {
                return None;
            }
        }
        (self.underarm_center.is_finite()
            && self.leg_y[0] < self.leg_y[1]
            && self.cheek_y[0] < self.cheek_y[1]
            && self.leg_half_width > 0.0
            && self.leg_half_depth > 0.0
            && [self.underarm_reach, self.cheek_reach, self.scale * 0.012]
                .iter()
                .all(|&r| r > 0.0 && (r * r).is_normal()))
        .then_some(self)
    }

    pub(super) fn strand_id(&self, root: &str) -> Option<u8> {
        let number = root.strip_prefix(self.hair_root_prefix)?;
        if number.len() != 2 || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let id = number.parse().ok()?;
        (1..=12).contains(&id).then_some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CharacterPose, HeroineClearance, Joint, JointTransform, Skeleton};
    use sapphire_assets::{
        AssetId,
        mesh::{
            Influences, MaterialSlot, Mesh, PositionFormat, Skin, SkinBind, SlotMaterial, Submesh, Vertex,
            VertexInfluence,
        },
        rig::{CharacterRig, HumanBone, HumanoidJoint, Spring, SpringJoint, SpringTip},
    };
    use sapphire_math::{Affine3A, Mat4};

    #[test]
    fn reject_ambiguous_selectors_and_unusable_regions() {
        let p = ClearanceProfile::default();
        assert_eq!(p.in_model(), Some(p));
        for bad in [
            ClearanceProfile { hair_material: p.shirt_material, ..p },
            ClearanceProfile { hair_spring: " ", ..p },
            ClearanceProfile { underarm_target: p.sleeve_targets[0], ..p },
            ClearanceProfile { scale: 0.0, ..p },
            ClearanceProfile { scale: f32::MAX, ..p },
            ClearanceProfile { leg_y: [0.7, 0.5], ..p },
            ClearanceProfile { cheek_reach: f32::NAN, ..p },
            ClearanceProfile { underarm_center: Vec3::NAN, ..p },
            ClearanceProfile { fingertips: [Vec3::ZERO; 5], ..p },
        ] {
            assert!(bad.in_model().is_none());
        }
    }

    // One triangle apiece for the shirt, arm, legs and cheek. Three short locks lie over
    // the cheek, and the two long locks need the leg strips as well as the shirt.
    fn fixture(profile: ClearanceProfile<'_>) -> (Mesh, Skeleton, CharacterRig) {
        let mut joints = Vec::new();
        let mut joint = |name, parent| {
            let index = joints.len() as u16;
            joints.push(Joint { name, parent, rest: JointTransform::IDENTITY });
            index
        };
        let mut rig = CharacterRig::default();
        for &bone in HumanBone::ALL {
            let name = match bone {
                HumanBone::Head => "J_Bip_C_Head".into(),
                HumanBone::LeftUpperLeg => "J_Bip_L_UpperLeg".into(),
                HumanBone::RightUpperLeg => "J_Bip_R_UpperLeg".into(),
                _ => format!("{bone:?}"),
            };
            let parent = (bone != HumanBone::Hips).then_some(0);
            rig.humanoid.push(HumanoidJoint { bone, joint: joint(name, parent) });
        }
        let mut vertices = Vec::new();
        let mut weights = Vec::new();
        let mut triangle = |bind, x: f32, y: f32| {
            for (dx, dy) in [(0.0, 0.0), (0.01, 0.0), (0.0, 0.01)] {
                let position = Vec3::new(x + dx, y + dy, 0.05) * profile.scale;
                vertices.push(Vertex { position: position.to_array(), ..Vertex::default() });
                weights.push(VertexInfluence { binds: [bind, 0, 0, 0], weights: [255, 0, 0, 0] });
            }
        };
        let bone = |bone| rig.human_joint(bone).unwrap();
        triangle(bone(HumanBone::UpperChest), 0.0, 1.0);
        triangle(bone(HumanBone::LeftUpperArm), 0.2, 1.1);
        triangle(bone(HumanBone::LeftUpperLeg), 0.04, 0.5);
        triangle(bone(HumanBone::RightUpperLeg), -0.04, 0.5);
        triangle(bone(HumanBone::Head), 0.0, 1.48);
        for id in 1..=12 {
            let mut parent = 0;
            let mut links = Vec::new();
            for link in 0..4 {
                let name = if link == 0 {
                    format!("{}{id:02}", profile.hair_root_prefix)
                } else {
                    format!("tip{id}_{link}")
                };
                parent = joint(name, Some(parent));
                links.push(SpringJoint {
                    joint: parent,
                    hit_radius: 0.0,
                    stiffness: 0.5,
                    gravity_power: 0.0,
                    gravity_dir: [0.0, -1.0, 0.0],
                    drag_force: 0.4,
                });
            }
            triangle(parent, 0.0, 1.49);
            rig.springs.push(Spring {
                name: profile.hair_spring.into(),
                joints: links,
                tip: SpringTip::Joint,
                collider_groups: vec![],
                center: None,
            });
        }
        rig.joint_count = joints.len() as u32;
        let materials =
            [profile.shirt_material, profile.body_material, profile.face_material, profile.hair_material]
                .map(|name| MaterialSlot {
                    name: name.into(),
                    material: SlotMaterial::Asset(AssetId::from_bytes([7; 16])),
                });
        let submeshes = [(0, 3), (3, 9), (12, 3), (15, 36)]
            .into_iter()
            .enumerate()
            .map(|(i, (first_index, index_count))| Submesh { first_index, index_count, material: i as u32 })
            .collect();
        let mut mesh = Mesh::from_vertices(
            &vertices,
            (0..vertices.len() as u32).collect(),
            submeshes,
            materials.into(),
            PositionFormat::Float32,
        );
        mesh.skin = Some(Skin {
            skeleton: None,
            joint_count: rig.joint_count,
            binds: (0..joints.len() as u16)
                .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
                .collect(),
            influences: Influences::pack(&weights, joints.len()),
        });
        (mesh, Skeleton::new(&joints), rig)
    }

    #[test]
    fn renamed_and_scaled_geometry_binds_the_same_contact_regions() {
        let default = ClearanceProfile::default();
        let other = ClearanceProfile {
            shirt_material: "Jacket",
            body_material: "Body",
            face_material: "Cheek",
            hair_material: "Locks",
            hair_spring: "Locks",
            hair_root_prefix: "Root_",
            scale: 2.0,
            ..default
        };
        for profile in [default, other] {
            let (mesh, skeleton, rig) = fixture(profile);
            let skeleton = skeleton.to_cooked().unwrap();
            let rig = rig.to_cooked().unwrap();
            let skeleton = Skeleton::read(&skeleton).unwrap();
            let rig = CharacterRig::read(&rig).unwrap();
            let mut fit = HeroineClearance::with_profile(&mesh, skeleton, rig, &profile).unwrap().0;
            assert!(fit.short_face.is_some() && fit.residual.is_some());
            assert!(fit.strands.iter().all(|strand| strand.samples.len() == 1));
            assert_eq!(fit.triangles, [[0, 1, 2]]);
            let normal = HeroineClearance::new(&mesh, skeleton, rig);
            if profile == default {
                assert!(normal.unwrap().0 == fit);
            } else {
                assert!(normal.is_none());
                let wrong = ClearanceProfile { scale: 1.0, ..profile };
                let fit = HeroineClearance::with_profile(&mesh, skeleton, rig, &wrong).unwrap().0;
                assert!(fit.short_face.is_none() && fit.residual.is_none());
            }
            let invalid = ClearanceProfile { cheek_y: [1.0, 0.0], ..profile };
            assert!(HeroineClearance::with_profile(&mesh, skeleton, rig, &invalid).is_none());

            let mut pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
            let normalized = Affine3A::from_scale(Vec3::splat(1.0 / profile.scale));
            fit.pose_garment(&mut pose, normalized, None);
            assert_eq!(fit.posed_shirt[0], Vec3::new(0.0, 1.0, 0.05));
            let hair = fit.strands[0].samples[0].model(pose.model());
            assert_eq!(normalized.transform_point3(hair), Vec3::new(0.0, 1.49, 0.05));
        }
    }
}
