//! The skin a body is fitted to: the mesh's most detailed level as its skeleton rests, each vertex on the segment
//! that moves it, without what only hangs on the body.
//!
//! **What counts as skin.** An arm or a leg with at least [`LEAST_SKIN`] vertices in slots named for skin is fitted
//! to those alone, so a coat over a bare arm doesn't thicken it. Any other segment is fitted to whatever covers it.
//! Hair, eyes, brows and the inside of a mouth never count, nor does a slot that `<kind>.body.ron` leaves out,
//! nor what hangs from a joint made to hold a weapon. What lies further from its segment's bone than the document lets
//! that segment reach is a skirt's, a hat's or a cape's, and is left out too.
//!
//! **What a fit reads.** Vertices crowd where a mesh has detail and leave a plain sleeve bare but for a ring at
//! each end, so a capsule is fitted to [`Skin::samples`], spread evenly over the triangles, and only the report
//! counts vertices.

use std::collections::HashMap;

use glam::{DMat4, DVec3};
use sapphire_body::{SegmentId, line_distance, line_share, segments_by_joint};

use super::rig::{Body, Frame, Moves, SEGMENTS};
use crate::mesh::ImportedMesh;

/// The fewest skin vertices a segment is fitted to alone.
pub const LEAST_SKIN: usize = 64;
/// How many samples are spread over the whole skin.
const SAMPLES: usize = 40_000;
/// Parts of slot names that are never the body's surface.
const NEVER: [&str; 6] = ["hair", "eye", "brow", "mouth", "teeth", "tongue"];
/// Parts of slot names that are the body's own surface. `face` comes after [`NEVER`], for a `FaceMouth`.
const NAMED_SKIN: [&str; 3] = ["skin", "face", "body_00"];

/// What to leave out of the skin besides what the names say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    /// Slots by name.
    pub slots: Vec<String>,
    /// Regions by their material ID.
    pub regions: Vec<u8>,
    /// How far from its segment's bone a vertex may be, by segment, in metres.
    pub within: [Option<f64>; SEGMENTS],
}

/// A vertex of the skin, as the skeleton rests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub at: DVec3,
    /// Out of the skin: its triangles' normals by their area.
    pub normal: DVec3,
    pub segment: SegmentId,
    /// Its slot's region.
    pub region: u8,
    /// Whether it's as near its segment's bone as the document wants: only these are the body's.
    pub near: bool,
}

/// The skin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skin {
    pub points: Vec<Point>,
    pub triangles: Vec<[u32; 3]>,
    /// Points spread evenly over the triangles, on the segment of the corner each is nearest, and near its bone.
    pub samples: Vec<(DVec3, SegmentId)>,
    /// How far from its bone each segment's skin reaches, where the document says.
    within: [Option<f64>; SEGMENTS],
    /// How many vertices of the level, seams joined, aren't skin.
    pub left_out: usize,
}

impl Skin {
    /// The skin of `mesh`, on `body`, whose skeleton rests at `rest`.
    pub fn new(mesh: &ImportedMesh, body: &Body, rest: &[Frame], choice: &Choice) -> Self {
        let Some(skin) = &mesh.skin else { return Self::default() };
        let parents: Vec<_> = skin.joints.iter().map(|joint| joint.parent).collect();
        let moving = |id| match body.segment(id).moves {
            Moves::Joint { joint, .. } => Some(joint),
            Moves::Parent => None,
        };
        let owners = segments_by_joint(moving, &parents);
        let held: Vec<bool> =
            held_joints(skin.joints.iter().map(|joint| (joint.name.as_str(), joint.parent)));
        let binds: Vec<(usize, DMat4)> = skin
            .binds
            .iter()
            .map(|bind| {
                let joint = usize::from(bind.joint);
                let inverse =
                    DMat4::from_cols_array_2d(&bind.inverse_bind_matrix.map(|column| column.map(f64::from)));
                (
                    joint,
                    DMat4::from_rotation_translation(rest[joint].rotation, rest[joint].position) * inverse,
                )
            })
            .collect();

        // Vertices that differ only in UVs or shading are one, where they rest and move together.
        let mut joined = HashMap::new();
        let mut points: Vec<(Point, bool)> = Vec::new();
        let mut triangles = Vec::new();
        let mut left_out = 0;
        for submesh in &mesh.lods[0].submeshes {
            let name = &mesh.materials[submesh.material as usize].name;
            let lower = name.to_ascii_lowercase();
            let has = |parts: &[&str]| parts.iter().any(|part| lower.contains(part));
            let never = has(&NEVER) || choice.slots.iter().any(|slot| slot == name);
            let named = has(&NAMED_SKIN);
            let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
            for triangle in mesh.indices[range].as_chunks::<3>().0 {
                let corners = triangle.map(|index| {
                    let vertex = &mesh.vertices[index as usize];
                    let weights = &skin.weights[index as usize];
                    let key = (
                        vertex.position.map(f32::to_bits),
                        weights.binds,
                        weights.weights.map(f32::to_bits),
                        submesh.material,
                    );
                    *joined.entry(key).or_insert_with(|| {
                        let region = vertex.flags.material_id().get();
                        let source = glam::Vec3::from(vertex.position).as_dvec3();
                        let (mut at, mut share) = (DVec3::ZERO, [0.0; SEGMENTS]);
                        let mut hangs = 0.0;
                        for (&bind, &weight) in weights.binds.iter().zip(&weights.weights) {
                            if weight > 0.0 {
                                let (joint, matrix) = &binds[usize::from(bind)];
                                let weight = f64::from(weight);
                                at += matrix.transform_point3(source) * weight;
                                share[owners[*joint].index()] += weight;
                                hangs += if held[*joint] { weight } else { 0.0 };
                            }
                        }
                        let segment = body.beside(heaviest(&share), at);
                        let (from, to) = body.bone(segment);
                        let near = choice.within[segment.index()]
                            .is_none_or(|within| line_distance(at, from, to) <= within);
                        if never || hangs > 0.5 || choice.regions.contains(&region) {
                            left_out += 1;
                            return u32::MAX;
                        }
                        points.push((Point { at, normal: DVec3::ZERO, segment, region, near }, named));
                        points.len() as u32 - 1
                    })
                });
                if !corners.contains(&u32::MAX) {
                    triangles.push(corners);
                }
            }
        }

        // Where a segment has skin of its own, what covers it goes.
        let mut own = [0_usize; SEGMENTS];
        for (point, named) in &points {
            own[point.segment.index()] += usize::from(*named && point.near);
        }
        let mut kept = vec![u32::MAX; points.len()];
        let mut skin = Self {
            points: Vec::with_capacity(points.len()),
            left_out: left_out + points.iter().filter(|(point, _)| !point.near).count(),
            within: choice.within,
            ..Self::default()
        };
        for (index, (point, named)) in points.iter().enumerate() {
            if *named || !limb(point.segment) || own[point.segment.index()] < LEAST_SKIN {
                kept[index] = skin.points.len() as u32;
                skin.points.push(*point);
            } else {
                skin.left_out += usize::from(point.near);
            }
        }
        for triangle in triangles {
            let corners = triangle.map(|index| kept[index as usize]);
            if corners.contains(&u32::MAX) {
                continue;
            }
            let [a, b, c] = corners.map(|index| skin.points[index as usize].at);
            let normal = (b - a).cross(c - a);
            for index in corners {
                skin.points[index as usize].normal += normal;
            }
            skin.triangles.push(corners);
        }
        for point in &mut skin.points {
            point.normal = point.normal.try_normalize().unwrap_or(DVec3::Y);
        }
        skin.samples = skin.spread(body);
        skin
    }

    /// Whether `at`, on `segment`, is as near the bone as the document wants.
    pub fn near(&self, body: &Body, segment: SegmentId, at: DVec3) -> bool {
        let (from, to) = body.bone(segment);
        self.within[segment.index()].is_none_or(|within| line_distance(at, from, to) <= within)
    }

    /// One sample for each equal share of the skin's area, at places in the triangles that fill them evenly: the
    /// two-dimensional golden ratio's sequence.
    fn spread(&self, body: &Body) -> Vec<(DVec3, SegmentId)> {
        let corners = |triangle: &[u32; 3]| triangle.map(|index| self.points[index as usize]);
        let area = |[a, b, c]: [Point; 3]| (b.at - a.at).cross(c.at - a.at).length() * 0.5;
        let whole: f64 = self.triangles.iter().map(|triangle| area(corners(triangle))).sum();
        let each = whole / SAMPLES as f64;
        let mut samples = Vec::with_capacity(SAMPLES);
        let (mut covered, mut next) = (0.0, 0_usize);
        for triangle in &self.triangles {
            let corners = corners(triangle);
            covered += area(corners);
            while (next as f64 + 0.5) * each < covered {
                next += 1;
                let (mut u, mut v) = (
                    (next as f64 * 0.754_877_666_246_692_7).fract(),
                    (next as f64 * 0.569_840_290_998_053_2).fract(),
                );
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                let shares = [1.0 - u - v, u, v];
                let at = corners[0].at * shares[0] + corners[1].at * shares[1] + corners[2].at * shares[2];
                let nearest = if shares[0] >= u.max(v) { 0 } else { 1 + usize::from(v > u) };
                let segment = corners[nearest].segment;
                if self.near(body, segment, at) {
                    samples.push((at, segment));
                }
            }
        }
        samples
    }

    /// The body's own points on `segments`.
    pub fn of(&self, segments: &[SegmentId]) -> impl Iterator<Item = &Point> {
        let segments = segments.to_vec();
        self.points.iter().filter(move |point| point.near && segments.contains(&point.segment))
    }

    /// How far the hand `id` of `body` rests off the way its forearm goes, in radians, by the middle of its skin past
    /// the wrist: none for one with no skin there. A skeleton's joints don't say it, since many have no finger.
    pub fn hand_bends(&self, body: &Body, id: SegmentId) -> Option<f64> {
        let along = body.along(id);
        let ways =
            self.samples.iter().filter(|(_, segment)| *segment == id).map(|(at, _)| *at - body.pivot(id));
        let past: Vec<DVec3> = ways.filter(|way| way.dot(along) > 0.0).collect();
        let middle: DVec3 = past.iter().sum();
        (middle.length() > 1e-9).then(|| middle.angle_between(along))
    }
}

/// Whether what covers `segment` hangs off it: a sleeve or a skirt, where a torso's clothes lie on it.
fn limb(segment: SegmentId) -> bool {
    segment.mirror() != segment && !matches!(segment, SegmentId::LeftClavicle | SegmentId::RightClavicle)
}

/// 1 for a left part and one in the middle, and -1 for a right one.
fn side(id: SegmentId) -> f64 {
    if id > id.mirror() { -1.0 } else { 1.0 }
}

/// The first of the heaviest shares.
fn heaviest(share: &[f64; SEGMENTS]) -> SegmentId {
    let mut best = 0;
    for (index, &weight) in share.iter().enumerate() {
        if weight > share[best] {
            best = index;
        }
    }
    SegmentId::ALL[best]
}

/// Which joints hold a weapon rather than a part of the body: those named as slots, and all under them.
fn held_joints<'a>(joints: impl Iterator<Item = (&'a str, Option<u16>)>) -> Vec<bool> {
    let mut held: Vec<bool> = Vec::new();
    for (name, parent) in joints {
        let above = parent.is_some_and(|parent| held[usize::from(parent)]);
        held.push(above || name.to_ascii_lowercase().contains("slot"));
    }
    held
}

impl Body {
    /// The line a segment's flesh is around, in the model's space: from its joint to the next, or as far as the
    /// ragdoll's ratios say a head, a hand or a foot reaches.
    pub fn bone(&self, id: SegmentId) -> (DVec3, DVec3) {
        let size = self.landmarks.size;
        let from = self.pivot(id);
        let to = match id {
            SegmentId::Pelvis => return (self.landmarks.sockets, self.pivot(SegmentId::Abdomen)),
            SegmentId::Abdomen => self.pivot(SegmentId::Chest),
            SegmentId::Chest => self.pivot(SegmentId::Neck),
            SegmentId::Neck => self.pivot(SegmentId::Head),
            SegmentId::Head => from + DVec3::Y * (0.24 * size),
            SegmentId::LeftClavicle => self.pivot(SegmentId::LeftUpperArm),
            SegmentId::RightClavicle => self.pivot(SegmentId::RightUpperArm),
            SegmentId::LeftUpperArm => self.pivot(SegmentId::LeftForearm),
            SegmentId::RightUpperArm => self.pivot(SegmentId::RightForearm),
            SegmentId::LeftForearm => self.pivot(SegmentId::LeftHand),
            SegmentId::RightForearm => self.pivot(SegmentId::RightHand),
            SegmentId::LeftHand | SegmentId::RightHand => {
                let elbow = self.pivot(if id == SegmentId::LeftHand {
                    SegmentId::LeftForearm
                } else {
                    SegmentId::RightForearm
                });
                from + (from - elbow).normalize() * (0.15 * size)
            }
            SegmentId::LeftThigh => self.pivot(SegmentId::LeftShin),
            SegmentId::RightThigh => self.pivot(SegmentId::RightShin),
            SegmentId::LeftShin => self.pivot(SegmentId::LeftFoot),
            SegmentId::RightShin => self.pivot(SegmentId::RightFoot),
            SegmentId::LeftFoot | SegmentId::RightFoot => {
                let toes = self.landmarks.toes[usize::from(id == SegmentId::RightFoot)];
                from + toes.map_or(DVec3::Z * (0.15 * size), |toes| (toes - from) * 1.3)
            }
        };
        (from, to)
    }

    /// Which way the palm's side of `id`, a part of an arm, faces as the skeleton rests.
    ///
    /// **It is told from the arm's direction alone,** by no skin and no finger, for a skeleton that rests in a T-pose,
    /// an A-pose or with its arms hanging, their thumbs in front: down where the arm is straight out, and toward the
    /// thigh where it hangs. An arm that points ahead or back ([`Self::palm_is_guessed`]) says nothing of its palm,
    /// which is then taken to be underneath.
    pub fn palm(&self, id: SegmentId) -> DVec3 {
        let along = self.along(id);
        if self.palm_is_guessed(id) {
            return (along * along.y - DVec3::Y).normalize();
        }
        (along.cross(DVec3::Z) * side(id)).normalize()
    }

    /// Whether `id`, a part of an arm, rests pointing so far ahead or back that its [`Self::palm`] is a guess.
    pub fn palm_is_guessed(&self, id: SegmentId) -> bool {
        self.along(id).z.abs() > 0.7
    }

    /// Which way the thumb's side of `id`, a part of an arm, faces: in front, or toward the body where the arm points
    /// ahead with its palm down.
    pub fn thumb(&self, id: SegmentId) -> DVec3 {
        self.palm(id).cross(self.along(id)) * side(id)
    }

    fn along(&self, id: SegmentId) -> DVec3 {
        let (from, to) = self.bone(id);
        (to - from).normalize()
    }

    /// How tall it stands, by its bones alone.
    pub fn height(&self) -> f64 {
        let soles = [SegmentId::LeftFoot, SegmentId::RightFoot].map(|id| {
            let (ankle, tip) = self.bone(id);
            ankle.y.min(tip.y)
        });
        self.bone(SegmentId::Head).1.y - soles[0].min(soles[1])
    }

    /// The segment a point moved by `segment`'s joint is on, where that joint moves a neck or a chest the
    /// skeleton has none for: the point's own height along them says which. A clavicle's sleeve is the arm's.
    fn beside(&self, segment: SegmentId, at: DVec3) -> SegmentId {
        let arm = match segment {
            SegmentId::LeftClavicle => Some(SegmentId::LeftUpperArm),
            SegmentId::RightClavicle => Some(SegmentId::RightUpperArm),
            _ => None,
        };
        if let Some(arm) = arm {
            let (from, to) = self.bone(segment);
            return if line_share(at, from, to) >= 1.0 { arm } else { segment };
        }
        let rides = |id: SegmentId| self.segment(id).moves == Moves::Parent;
        let (neck, head) = (self.pivot(SegmentId::Neck), self.pivot(SegmentId::Head));
        if rides(SegmentId::Neck)
            && matches!(segment, SegmentId::Abdomen | SegmentId::Chest | SegmentId::Head)
        {
            let share = (at - neck).dot(head - neck) / (head - neck).length_squared();
            let narrow = line_distance(at, neck, head) < 0.1 * self.landmarks.size;
            if narrow && if segment == SegmentId::Head { share < 1.0 } else { share > 0.0 } {
                return SegmentId::Neck;
            }
        }
        if rides(SegmentId::Chest) && segment == SegmentId::Abdomen {
            let (spine, chest) = (self.pivot(SegmentId::Abdomen), self.pivot(SegmentId::Chest));
            if line_share(at, spine, chest) >= 1.0 {
                return SegmentId::Chest;
            }
        }
        segment
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::rig::HumanBone;

    use super::*;
    use crate::physique::figure::{Shape, figure_of};

    /// One joint moves the whole torso of a skeleton with no chest: its skin is the abdomen's below where a chest's
    /// joint would be, and the chest's from there up.
    #[test]
    fn a_missing_chests_skin_is_told_by_its_height() {
        let lacks = Some(HumanBone::Chest);
        let figure = figure_of(Shape { lacks, ..Shape::T_POSE });
        assert_eq!(figure.body.segment(SegmentId::Chest).moves, Moves::Parent);
        let skin = Skin::new(&figure.mesh, &figure.body, &figure.rest, &Choice::default());
        // Halfway from the spine at 1.0 m to the neck at 1.38 m.
        let joint = 1.19;
        for (id, above) in [(SegmentId::Abdomen, false), (SegmentId::Chest, true)] {
            let own: Vec<f64> = skin.of(&[id]).map(|point| point.at.y).collect();
            assert!(own.len() > 100, "{id:?} has {} points", own.len());
            assert!(own.iter().all(|&y| (y >= joint - 1e-6) == above), "{id:?}");
        }
    }

    /// The palm is under an arm that rests straight out and inside one that hangs. Down alone would turn it to the
    /// back on an arm that hangs a little ahead, and the arm's direction alone would turn it any way at all on one
    /// that points ahead, a few degrees in or out.
    #[test]
    fn a_palm_is_told_from_how_the_arm_rests() {
        let (down, inside) = (-DVec3::Y, -DVec3::X);
        for (arms_down, arms_ahead, palm, guessed) in [
            (0.0, 0.0, down, false),
            (90.0, 0.0, inside, false),
            (85.0, 0.0, inside, false),
            (80.0, 8.0, inside, false),
            (80.0, -8.0, inside, false),
            (0.0, 85.0, down, true),
            (0.0, 95.0, down, true),
            (5.0, 88.0, down, true),
            (0.0, -85.0, down, true),
        ] {
            let body = figure_of(Shape { arms_down, arms_ahead, ..Shape::T_POSE }).body;
            for (id, mirror) in [
                (SegmentId::LeftUpperArm, 1.0),
                (SegmentId::LeftHand, 1.0),
                (SegmentId::RightForearm, -1.0),
                (SegmentId::RightHand, -1.0),
            ] {
                let (from, to) = body.bone(id);
                let found = body.palm(id);
                let name = format!("{arms_down} down, {arms_ahead} ahead, {id:?}: {found}");
                assert_eq!(body.palm_is_guessed(id), guessed, "{name}");
                assert!(found.dot(palm * DVec3::new(mirror, 1.0, 1.0)) > 0.97, "{name}");
                let square = found.dot((to - from).normalize()).abs();
                assert!(square < 1e-9 && (found.length() - 1.0).abs() < 1e-9, "{name}");
                // In front of an arm out to the side or hanging, and inside one with its palm down ahead.
                let thumb = body.thumb(id);
                let front = if guessed { inside * mirror * arms_ahead.signum() } else { DVec3::Z };
                assert!(thumb.dot(front) > 0.97, "{name}, its thumb {thumb}");
            }
        }
    }
}
