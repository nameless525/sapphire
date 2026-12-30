//! A body made of known capsules, for tests: a skeleton in a T-pose and a skin around it.

use glam::{DMat4, DVec3};
use sapphire_assets::clip::ArchivedClip;
use sapphire_assets::mesh::{Lod, SkinBind, Submesh, Vertex};
use sapphire_assets::physique::PhysiqueOverride;
use sapphire_assets::ragdoll::CookedRagdoll;
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::Skeleton;
use sapphire_body::{Capsule, ProxyId, SegmentId};
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;

use super::fit::{PROXIES, ratios};
use super::rig::{Body, Frame, Moves, rest_frames, tests};
use super::{Made, MakeError, Source, make};
use crate::mesh::{ImportedMesh, ImportedSkin, SkinWeights};
use crate::test_util::material;

/// Its skeleton's ID.
pub(super) const RIG: AssetId = AssetId::from_bytes([7; 16]);

pub(super) struct Figure {
    pub skeleton: AlignedVec,
    pub bones: Vec<(HumanBone, usize)>,
    pub ragdoll: CookedRagdoll,
    pub body: Body,
    pub rest: Vec<Frame>,
    pub mesh: ImportedMesh,
    /// What the skin is around.
    pub capsules: [Capsule; PROXIES],
}

/// What a figure is like.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    /// Its size against one 1.6 m tall.
    pub size: f64,
    /// How far down its arms rest from straight out, in degrees.
    pub arms_down: f64,
    /// And then how far ahead of that, in degrees.
    pub arms_ahead: f64,
    /// A bone that its skeleton lacks.
    pub lacks: Option<HumanBone>,
    /// The capsules with no skin around them.
    pub bare: &'static [ProxyId],
}

impl Shape {
    /// 1.6 m tall in a T-pose, with every bone and skin around all of it.
    pub const T_POSE: Self = Self { size: 1.0, arms_down: 0.0, arms_ahead: 0.0, lacks: None, bare: &[] };
}

/// A figure 1.6 m tall in a T-pose, with a slot named for skin.
pub(super) fn figure() -> Figure {
    figure_of(Shape::T_POSE)
}

/// [`figure`], but of another shape.
pub(super) fn figure_of(shape: Shape) -> Figure {
    use HumanBone as B;
    let mut points = vec![
        (B::Hips, DVec3::new(0.0, 0.9, 0.0)),
        (B::Spine, DVec3::new(0.0, 1.0, 0.0)),
        (B::Chest, DVec3::new(0.0, 1.15, 0.0)),
        (B::Neck, DVec3::new(0.0, 1.38, 0.0)),
        (B::Head, DVec3::new(0.0, 1.46, 0.0)),
    ];
    for (bones, x) in [
        ([B::LeftUpperArm, B::LeftLowerArm, B::LeftHand], 1.0),
        ([B::RightUpperArm, B::RightLowerArm, B::RightHand], -1.0),
    ] {
        let (down, out) = shape.arms_down.to_radians().sin_cos();
        let (ahead, beside) = shape.arms_ahead.to_radians().sin_cos();
        let way = DVec3::new(out * beside, -down * beside, ahead);
        points.extend(
            bones
                .into_iter()
                .zip([0.0, 0.26, 0.5])
                .map(|(bone, along)| (bone, DVec3::new(0.17, 1.34, 0.0) + way * along))
                .map(|(bone, at)| (bone, at * DVec3::new(x, 1.0, 1.0))),
        );
    }
    for (bones, x) in [
        ([B::LeftUpperLeg, B::LeftLowerLeg, B::LeftFoot, B::LeftToes], 0.09),
        ([B::RightUpperLeg, B::RightLowerLeg, B::RightFoot, B::RightToes], -0.09),
    ] {
        let at = [[0.87, 0.0], [0.47, 0.0], [0.07, 0.0], [0.03, 0.12]];
        points.extend(bones.into_iter().zip(at).map(|(b, [y, z])| (b, DVec3::new(x, y, z))));
    }
    points.retain(|(bone, _)| Some(*bone) != shape.lacks);
    for (_, at) in &mut points {
        *at *= shape.size;
    }
    let (skeleton, bones) = tests::skeleton(&points);
    let ragdoll = tests::ragdoll(&skeleton, &bones, &[]);
    let read = Skeleton::read(&skeleton).expect("reads");
    let body = Body::new(read, &bones, &ragdoll).expect("a body");
    let rest = rest_frames(read).expect("no scale");
    let capsules = ratios(&body);

    let joints = tests::joints(&points).0;
    let binds = rest
        .iter()
        .enumerate()
        .map(|(joint, frame)| {
            let inverse = DMat4::from_rotation_translation(frame.rotation, frame.position).inverse();
            SkinBind { joint: joint as u16, inverse_bind_matrix: inverse.as_mat4().to_cols_array_2d() }
        })
        .collect();
    let mut figure = Figure {
        skeleton,
        bones,
        ragdoll,
        body,
        rest,
        mesh: ImportedMesh {
            lods: vec![Lod::default()],
            skin: Some(ImportedSkin { joints, binds, weights: Vec::new() }),
            ..ImportedMesh::default()
        },
        capsules,
    };
    for &id in ProxyId::ALL.iter().filter(|id| !shape.bare.contains(id)) {
        figure.cover("Body_00_SKIN", id.segment(), &capsules[id.index()]);
    }
    figure
}

impl Figure {
    /// Its body profile with the clips `clips`, the segments `locked` set by its ragdoll's document.
    pub fn make(&self, locked: &[SegmentId], clips: &[&ArchivedClip]) -> Made {
        self.try_make(locked, clips, &PhysiqueOverride::default()).expect("a body")
    }

    /// [`Self::make`] with a body document.
    pub fn try_make(
        &self,
        locked: &[SegmentId],
        clips: &[&ArchivedClip],
        document: &PhysiqueOverride,
    ) -> Result<Made, MakeError> {
        make(&Source {
            rig: RIG,
            skeleton: Skeleton::read(&self.skeleton).expect("reads"),
            bones: &self.bones,
            ragdoll: &self.ragdoll,
            locked,
            mesh: &self.mesh,
            clips,
            document,
        })
    }

    /// Adds the surface of `capsule` in slot `slot`, all on `segment`.
    pub fn cover(&mut self, slot: &str, segment: SegmentId, capsule: &Capsule) {
        const AROUND: u32 = 20;
        const RINGS: u32 = 7;
        let along = (capsule.b - capsule.a).normalize();
        let (u, v) = along.any_orthonormal_pair();
        let (mut points, mut triangles) = (Vec::new(), Vec::new());
        // Rings of a ball at each end, whose nearest rings the side joins.
        for ring in 0..RINGS * 2 {
            let (center, radius, step) = if ring < RINGS {
                (capsule.a, capsule.radius_a, f64::from(ring))
            } else {
                (capsule.b, capsule.radius_b, f64::from(ring - 1))
            };
            let polar = std::f64::consts::PI * step / f64::from((RINGS - 1) * 2);
            for side in 0..AROUND {
                let turn = std::f64::consts::TAU * f64::from(side) / f64::from(AROUND);
                let out = (u * turn.cos() + v * turn.sin()) * polar.sin() - along * polar.cos();
                points.push(center + out * radius);
            }
        }
        for ring in 0..RINGS * 2 - 1 {
            for side in 0..AROUND {
                let next = (side + 1) % AROUND;
                let [a, b] = [side, next].map(|side| ring * AROUND + side);
                let [c, d] = [a, b].map(|corner| corner + AROUND);
                triangles.extend([[a, b, c], [b, d, c]]);
            }
        }
        self.add(slot, segment, &points, &triangles);
    }

    /// Adds a flat disc of 12 triangles that faces along `facing`, all skin on `segment`.
    pub fn disc(&mut self, segment: SegmentId, center: DVec3, facing: DVec3, radius: f64) {
        let (u, v) = facing.any_orthonormal_pair();
        let mut points = vec![center];
        points.extend((0..12).map(|side| {
            let (sine, cosine) = (std::f64::consts::TAU * f64::from(side) / 12.0).sin_cos();
            center + (u * cosine + v * sine) * radius
        }));
        let triangles: Vec<_> = (0..12).map(|side| [0, 1 + side, 1 + (side + 1) % 12]).collect();
        self.add("Body_00_SKIN", segment, &points, &triangles);
    }

    fn add(&mut self, slot: &str, segment: SegmentId, points: &[DVec3], triangles: &[[u32; 3]]) {
        let mut moved = segment;
        let joint = loop {
            match self.body.segment(moved).moves {
                Moves::Joint { joint, .. } => break joint,
                Moves::Parent => moved = moved.parent().expect("the pelvis has a joint"),
            }
        };
        let (first, first_index) = (self.mesh.vertices.len() as u32, self.mesh.indices.len() as u32);
        let vertex = |at: &DVec3| Vertex { position: at.as_vec3().to_array(), ..Vertex::default() };
        self.mesh.vertices.extend(points.iter().map(vertex));
        self.mesh.indices.extend(triangles.iter().flatten().map(|corner| first + corner));
        let slot = self.mesh.materials.iter().position(|known| known.name == slot).unwrap_or_else(|| {
            self.mesh.materials.push(material(slot));
            self.mesh.materials.len() - 1
        });
        let index_count = self.mesh.indices.len() as u32 - first_index;
        self.mesh.lods[0].submeshes.push(Submesh { first_index, index_count, material: slot as u32 });
        self.mesh.lods[0].vertex_count = self.mesh.vertices.len() as u32;
        let skin = self.mesh.skin.as_mut().expect("it has a skin");
        skin.weights.resize(self.mesh.vertices.len(), SkinWeights::rigid(joint));
    }
}
