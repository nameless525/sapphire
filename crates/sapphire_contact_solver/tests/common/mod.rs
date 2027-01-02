//! Made-up people for the tests: a body with a person's sizes and limits, how it stands, and who holds whom.
//!
//! Whoever includes this has the crate's own names in scope over it, as the crate's unit tests and its other tests know
//! them by different paths.

#![allow(dead_code, reason = "each test binary uses its own part")]

use std::f32::consts::PI;

use sapphire_body::{
    ANCHORS, AnchorId, Body, BodyAnchor, BodyMeasures, BodyProxy, EffectorId, Frame, JointLimit, Joints,
    Physique, ProxyId, Segment, SegmentBinding, SegmentId, SegmentStrength, SoftRegion, Span,
};
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_math::det::{quat_conjugate, quat_from_axis_angle, quat_mul, quat_normalize, quat_rotate};
use sapphire_math::{Quat, Transform, Vec3};
use sapphire_serialize::AssetId;

use super::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};

pub const SEGMENTS: usize = SegmentId::COUNT;
pub type Pose = [Frame; SEGMENTS];

/// Where each segment's joint is under its parent, for a person of 1.7 m who stands with arms hanging, faces +z and has
/// their left at +x. Every segment's axes are the model's, so an arm and a leg lie along -y.
fn joint(id: SegmentId) -> Vec3 {
    use SegmentId as S;
    let (left, v) = match id {
        S::Pelvis => (true, [0.0, 0.92, 0.0]),
        S::Abdomen => (true, [0.0, 0.10, 0.0]),
        S::Chest => (true, [0.0, 0.16, 0.0]),
        S::Neck => (true, [0.0, 0.26, 0.0]),
        S::Head => (true, [0.0, 0.10, 0.01]),
        S::LeftClavicle | S::RightClavicle => (id == S::LeftClavicle, [0.04, 0.20, 0.0]),
        S::LeftUpperArm | S::RightUpperArm => (id == S::LeftUpperArm, [0.13, 0.0, 0.0]),
        S::LeftForearm | S::RightForearm => (true, [0.0, -0.28, 0.0]),
        S::LeftHand | S::RightHand => (true, [0.0, -0.25, 0.0]),
        S::LeftThigh | S::RightThigh => (id == S::LeftThigh, [0.09, -0.05, 0.0]),
        S::LeftShin | S::RightShin => (true, [0.0, -0.42, 0.0]),
        S::LeftFoot | S::RightFoot => (true, [0.0, -0.40, 0.0]),
    };
    let v = Vec3::from_array(v);
    if left { v } else { Vec3::new(-v.x, v.y, v.z) }
}

fn is_left(id: SegmentId) -> bool {
    id < id.mirror()
}

fn limit(id: SegmentId) -> JointLimit {
    use SegmentId as S;
    let (down, x) = ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let reference = [0.0, 0.0, 0.0, 1.0];
    let margin = 0.1;
    // Along -y, a turn about x takes the far end back, and one about z takes it to the left.
    let ball = |[back, out]: [[f32; 2]; 2], twist: f32| {
        let [least, most] = if is_left(id) { out } else { [-out[1], -out[0]] };
        JointLimit::SwingTwist {
            twist_axis: down,
            swing_axis: x,
            reference,
            swing: [back[0], back[1], least, most],
            twist: [-twist, twist],
            margin,
        }
    };
    let hinge = |axis: [f32; 3], turn: f32| JointLimit::Hinge {
        axis,
        along: down,
        reference,
        range: [-0.05, 2.5],
        slack: 0.1,
        turn: [-turn, turn],
        margin,
    };
    match id {
        S::Pelvis => JointLimit::Free,
        S::Abdomen | S::Chest | S::Neck | S::Head => ball([[-0.5, 0.5], [-0.4, 0.4]], 0.4),
        S::LeftClavicle | S::RightClavicle => ball([[-0.3, 0.3], [-0.2, 0.4]], 0.1),
        S::LeftUpperArm | S::RightUpperArm => ball([[-2.6, 0.8], [-0.6, 2.0]], 1.2),
        S::LeftForearm | S::RightForearm => hinge([-1.0, 0.0, 0.0], 1.4),
        S::LeftHand | S::RightHand => JointLimit::Wrist {
            twist_axis: down,
            swing_axis: x,
            reference,
            swing: [-1.2, 1.2, -0.5, 0.5],
            twist: [-1.6, 1.6],
            margin,
        },
        S::LeftThigh | S::RightThigh => ball([[-1.9, 0.5], [-0.4, 0.8]], 0.7),
        S::LeftShin | S::RightShin => hinge(x, 0.3),
        S::LeftFoot | S::RightFoot => ball([[-0.7, 0.5], [-0.4, 0.4]], 0.4),
    }
}

/// The weights that the cook gives every body, by [`SegmentId`].
const POSE_WEIGHTS: [f32; SEGMENTS] =
    [4.0, 2.5, 2.5, 1.0, 1.0, 1.5, 1.5, 1.0, 1.0, 0.7, 0.7, 0.4, 0.4, 1.5, 1.5, 1.0, 1.0, 0.6, 0.6];

/// Where an anchor of [`person`] is. Those that a test holds somebody by lie where [`spot`] has them, and the others all
/// on the pelvis.
fn anchored(name: &str, scale: f32) -> (SegmentId, Place) {
    let (stem, side) = match name.rsplit_once('_') {
        Some((stem, "l")) => (stem, Left),
        Some((stem, "r")) => (stem, Right),
        _ => (name, Left),
    };
    let spot = match stem {
        "palm" => "palm",
        "heel" => "heel",
        "ball" => "ball",
        "shoulder_top" => "shoulder",
        "sternum" => "breastbone",
        "upper_back" => "upper back",
        "mid_back" => "middle back",
        "lower_back" => "lower back",
        _ => {
            let [point, normal, tangent] = [Vec3::Z * 0.05, Vec3::Z, Vec3::Y];
            return (SegmentId::Pelvis, Place { point, normal, tangent });
        }
    };
    let Site::On { segment, place, .. } = on(0, scale, spot, side) else { unreachable!() };
    (segment, place)
}

/// The ends of a capsule in its segment, and its radius at each, for a person of 1.7 m. The [`spot`]s lie on them.
fn capsule(id: ProxyId) -> ([[f32; 3]; 2], [f32; 2]) {
    use ProxyId as P;
    let across = |half: f32, y: f32| [[-half, y, 0.0], [half, y, 0.0]];
    let down = |from: f32, to: f32| [[0.0, -from, 0.0], [0.0, -to, 0.0]];
    match id {
        P::Pelvis => (across(0.06, 0.0), [0.1; 2]),
        P::Abdomen => (across(0.04, 0.05), [0.1; 2]),
        P::LowerChest => (across(0.05, 0.03), [0.1; 2]),
        P::UpperChest => (across(0.07, 0.13), [0.1; 2]),
        P::Neck => (down(0.0, -0.08), [0.055; 2]),
        P::Head => ([[0.0, 0.06, 0.01], [0.0, 0.13, 0.01]], [0.08, 0.09]),
        P::LeftUpperArm | P::RightUpperArm => (down(0.0, 0.28), [0.045, 0.035]),
        P::LeftForearm | P::RightForearm => (down(0.0, 0.25), [0.04, 0.028]),
        P::LeftHand | P::RightHand => (down(0.03, 0.15), [0.02; 2]),
        P::LeftThigh | P::RightThigh => (down(0.0, 0.42), [0.075, 0.055]),
        P::LeftShin | P::RightShin => (down(0.0, 0.4), [0.052, 0.04]),
        P::LeftFoot | P::RightFoot => ([[0.0, -0.02, -0.03], [0.0, -0.025, 0.13]], [0.03, 0.025]),
    }
}

/// What a segment of a person of 1.7 m weighs, and where. No contact reads it, and a blow does.
struct Heft {
    mass: f32,
    /// About `middle`, along the axes that `turn` gives.
    inertia: [f32; 3],
    turn: [f32; 4],
    middle: [f32; 3],
}

fn heft(id: SegmentId) -> Heft {
    use SegmentId as S;
    let mass = match id {
        S::Pelvis | S::Chest => 9.0,
        S::Abdomen | S::LeftThigh | S::RightThigh => 7.0,
        S::Head => 5.0,
        S::Neck | S::LeftClavicle | S::RightClavicle | S::LeftFoot | S::RightFoot => 1.0,
        S::LeftUpperArm | S::RightUpperArm => 2.0,
        S::LeftForearm | S::RightForearm => 1.3,
        S::LeftHand | S::RightHand => 0.35,
        S::LeftShin | S::RightShin => 3.5,
    };
    // As even as its capsule, whose middle is its own. A clavicle has none.
    let of_it = ProxyId::ALL.iter().rfind(|proxy| proxy.segment() == id);
    let ([a, b], [thick, _]) = of_it.map_or(([[0.0; 3]; 2], [0.05; 2]), |&proxy| capsule(proxy));
    let [a, b] = [a, b].map(Vec3::from_array);
    let long = a.distance(b) + 2.0 * thick;
    let across = mass * (3.0 * thick * thick + long * long) / 12.0;
    // The capsule's own axis is y.
    let turn = match (b - a).try_normalize() {
        Some(along) if along.y.abs() < 0.7 => {
            quat_from_axis_angle(Vec3::Y.cross(along).normalize(), sapphire_math::det::acos(along.y))
        }
        _ => Quat::IDENTITY,
    };
    Heft {
        mass,
        inertia: [across, mass * thick * thick / 2.0, across],
        turn: turn.to_array(),
        middle: ((a + b) / 2.0).to_array(),
    }
}

/// A person `scale` × 1.7 m tall.
pub fn person(scale: f32) -> Body {
    person_with_flesh(scale, &[])
}

/// The same, and those of their capsules give so deep, in metres.
pub fn person_with_flesh(scale: f32, flesh: &[(ProxyId, f32)]) -> Body {
    let rig = AssetId::from_bytes([7; 16]);
    let segments = SegmentId::ALL.iter().map(|&id| Segment {
        id,
        parent: id.parent(),
        binding: SegmentBinding::Joint { joint: id.index() as u16, helpers: Span::default() },
        has_solved_translation: id == SegmentId::Pelvis,
        strength: SegmentStrength { frequency_hz: 4.0, damping_ratio: 1.0 },
        mass: heft(id).mass,
        inertia: heft(id).inertia.map(|about| about * scale * scale),
        inertia_turn: heft(id).turn,
        com_offset: heft(id).middle.map(|x| x * scale),
        limit: limit(id),
        rest: None,
        pose_weight: POSE_WEIGHTS[id.index()],
    });
    let proxies = ProxyId::ALL.iter().map(|&id| {
        let ([a, b], [radius_a, radius_b]) = capsule(id);
        let [a, b] = [a, b].map(|end| end.map(|x| x * scale));
        BodyProxy { id, segment: id.segment(), a, b, radius_a: radius_a * scale, radius_b: radius_b * scale }
    });
    let soft = flesh.iter().map(|&(proxy, compression_m)| SoftRegion {
        proxy,
        center: [0.0; 3],
        extent: [0.1; 3],
        compression_m,
        rest_depth_m: 0.0,
        falloff_m: 0.02,
        bulge: 0.0,
        bulge_width_m: 0.02,
    });
    let anchors = AnchorId::standard().map(|id| {
        let (segment, Place { point, normal, tangent }) = anchored(ANCHORS[id.index()], scale);
        BodyAnchor {
            id: id.number(),
            effector: EffectorId::standard(id).expect("a standard anchor").anchor().number(),
            segment,
            proxy: *ProxyId::ALL
                .iter()
                .find(|proxy| proxy.segment() == segment)
                .expect("a capsule a segment"),
            point: point.to_array(),
            normal: normal.to_array(),
            tangent: tangent.to_array(),
            offset: 0.0,
            radius: 0.02,
            region: None,
        }
    });
    let physique = Physique {
        joint_count: SEGMENTS as u16,
        segments: segments.collect(),
        proxies: proxies.collect(),
        anchors: anchors.collect(),
        soft: soft.collect(),
        measures: BodyMeasures {
            stature: 1.7 * scale,
            hip_height: 0.87 * scale,
            chest_depth: 0.2 * scale,
            shoulder_width: 0.34 * scale,
            hip_width: 0.18 * scale,
            upper_arm: 0.28 * scale,
            forearm: 0.25 * scale,
            hand: 0.18 * scale,
            thigh: 0.42 * scale,
            shin: 0.4 * scale,
            foot: 0.22 * scale,
            mass: SegmentId::ALL.iter().map(|&id| heft(id).mass).sum(),
        },
        ..Physique::none(rig)
    };
    let parents: Vec<Option<u16>> =
        SegmentId::ALL.iter().map(|id| id.parent().map(|parent| parent.index() as u16)).collect();
    let rest: Vec<Transform> =
        SegmentId::ALL.iter().map(|&id| Transform::from_translation(joint(id) * scale)).collect();
    let joints = Joints { parents: &parents, rest: &rest };
    Body::new(physique, rig, joints).expect("a sound profile").expect("a body")
}

/// How a person `scale` × 1.7 m tall stands: arms a little out and bent, knees soft.
pub fn standing(scale: f32) -> Pose {
    use SegmentId as S;
    let mut pose = SegmentId::ALL
        .iter()
        .map(|&id| Frame { translation: joint(id) * scale, rotation: Quat::IDENTITY })
        .collect::<Vec<_>>()
        .try_into()
        .expect("a frame a segment");
    for (id, axis, angle) in [
        (S::LeftUpperArm, Vec3::Z, 0.2),
        (S::RightUpperArm, Vec3::Z, -0.2),
        (S::LeftForearm, Vec3::X, -0.35),
        (S::RightForearm, Vec3::X, -0.35),
        (S::LeftThigh, Vec3::X, -0.1),
        (S::RightThigh, Vec3::X, -0.1),
        (S::LeftShin, Vec3::X, 0.2),
        (S::RightShin, Vec3::X, 0.2),
        (S::LeftFoot, Vec3::X, -0.1),
        (S::RightFoot, Vec3::X, -0.1),
    ] {
        turn(&mut pose, id, axis, angle);
    }
    pose
}

/// Turns a segment of `pose` by `angle` about `axis` of its parent.
pub fn turn(pose: &mut Pose, id: SegmentId, axis: Vec3, angle: f32) {
    let frame = &mut pose[id.index()];
    frame.rotation = quat_normalize(quat_mul(quat_from_axis_angle(axis, angle), frame.rotation));
}

/// `pose`, turned by `yaw` and then moved.
pub fn moved(pose: &Pose, x: f32, z: f32, yaw: f32) -> Pose {
    let turn = quat_from_axis_angle(Vec3::Y, yaw);
    let mut pose = *pose;
    let root = &mut pose[0];
    root.translation = quat_rotate(turn, root.translation) + Vec3::new(x, 0.0, z);
    root.rotation = quat_normalize(quat_mul(turn, root.rotation));
    pose
}

/// A place on a person of 1.7 m by its name: the segment, the point, out of the skin, and along it.
pub fn spot(name: &str) -> (SegmentId, Place) {
    use SegmentId as S;
    let (id, point, normal, tangent) = match name {
        "palm" => (S::LeftHand, [-0.012, -0.08, 0.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        "heel" => (S::LeftFoot, [0.0, -0.05, -0.05], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        "ball" => (S::LeftFoot, [0.0, -0.05, 0.12], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        "breastbone" => (S::Chest, [0.0, 0.10, 0.10], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        "upper back" => (S::Chest, [0.0, 0.12, -0.10], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        "middle back" => (S::Chest, [0.0, 0.02, -0.10], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        "lower back" => (S::Abdomen, [0.0, 0.05, -0.10], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        "shoulder" => (S::Chest, [0.14, 0.22, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        "shoulder blade" => (S::Chest, [0.08, 0.13, -0.10], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        "chest" => (S::Chest, [0.08, 0.12, 0.10], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        "waist" => (S::Abdomen, [0.14, 0.05, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        "upper arm" => (S::LeftUpperArm, [0.04, -0.14, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        "shin" => (S::LeftShin, [0.0, -0.15, 0.05], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]),
        "elbow" => (S::LeftForearm, [0.0, 0.0, -0.04], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]),
        _ => panic!("no place is called {name}"),
    };
    let [point, normal, tangent] = [point, normal, tangent].map(Vec3::from_array);
    (id, Place { point, normal, tangent })
}

/// Which side of the body a [`spot`] is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}
pub use Side::{Left, Right};

/// The place called `name` on that side of a person of `member`, who is `scale` × 1.7 m tall.
pub fn on(member: usize, scale: f32, name: &str, side: Side) -> Site {
    let (segment, Place { point, normal, tangent }) = spot(name);
    let (segment, flip) = if side == Left { (segment, 1.0) } else { (segment.mirror(), -1.0) };
    let mirrored = |v: Vec3| Vec3::new(v.x * flip, v.y, v.z);
    let place =
        Place { point: mirrored(point) * scale, normal: mirrored(normal), tangent: mirrored(tangent) };
    Site::On { member: member as u8, segment, place }
}

/// Where `site` is in the group, for the poses `poses`.
pub fn whereabouts(poses: &[Pose], site: &Site) -> Place {
    match *site {
        Site::At(place) => place,
        Site::On { member, segment, place } => {
            let frame = Body::in_model(&poses[usize::from(member)])[segment.index()];
            let turned = |v| quat_rotate(frame.rotation, v);
            Place {
                point: frame.point(place.point),
                normal: turned(place.normal),
                tangent: turned(place.tangent),
            }
        }
    }
}

/// Nothing moves: somebody who is to be touched as they stand.
pub fn stock_still() -> Free {
    SegmentId::ALL.iter().fold(Free::ALL.holding_root(), |free, &id| free.holding(id))
}

pub fn goal(kind: ContactKind, ends: [Site; 2]) -> Goal {
    let (flags, weight) = (ContactFlags::NONE, ContactLoad::FULL);
    Goal { ends, kind, flags, gap: 0.0, slide: 0.0, weight, key: 0 }
}

/// A problem that owns what it's made of.
#[derive(Clone, Debug)]
pub struct Scene {
    pub body: Body,
    pub scale: f32,
    pub targets: Vec<Pose>,
    pub free: Vec<Free>,
    /// Whose bodies nobody keeps out of: a bit each.
    pub gone: u8,
    pub goals: Vec<Goal>,
    pub obstacles: Vec<Obstacle>,
    pub keep_out: bool,
    /// How far a solve may take anybody, in metres, but for those who may go as far as they like: a bit each.
    pub pace: Option<f32>,
    pub at_once: u8,
    /// Where each member's last solve left them. Those past its end have none.
    pub starts: Vec<Option<Start>>,
    /// The pose that each was drawn in last, or nobody's.
    pub drawn: Vec<Pose>,
}

impl Scene {
    /// People as they stand, each at `(x, z)` and turned by a yaw, with both feet planted where they are.
    pub fn standing(places: &[(f32, f32, f32)]) -> Self {
        let pose = standing(1.0);
        let targets: Vec<Pose> = places.iter().map(|&(x, z, yaw)| moved(&pose, x, z, yaw)).collect();
        let free = vec![Free::ALL; targets.len()];
        let mut scene = Self {
            body: person(1.0),
            scale: 1.0,
            targets,
            free,
            gone: 0,
            goals: Vec::new(),
            obstacles: Vec::new(),
            keep_out: true,
            pace: None,
            at_once: 0,
            starts: Vec::new(),
            drawn: Vec::new(),
        };
        for member in 0..places.len() {
            scene.plant(member, [0.0; 2]);
        }
        scene
    }

    /// Holds a member's heels and balls to the ground where the target has them, which is `lift` higher under the left
    /// foot and under the right.
    pub fn plant(&mut self, member: usize, lift: [f32; 2]) {
        for (side, lift) in [Left, Right].into_iter().zip(lift) {
            for name in ["heel", "ball"] {
                let foot = on(member, self.scale, name, side);
                let Place { point, normal, tangent } = whereabouts(&self.targets, &foot);
                let ground = Place { point: point + Vec3::Y * lift, normal: -normal, tangent };
                self.add(goal(ContactKind::Support, [foot, Site::At(ground)]));
            }
        }
    }

    /// Adds a goal under the next key, and gives its place.
    pub fn add(&mut self, goal: Goal) -> usize {
        let key = self.goals.len() as u64;
        self.goals.push(Goal { key, ..goal });
        self.goals.len() - 1
    }

    /// Has the first place hold the second.
    pub fn grip(&mut self, a: (usize, &str, Side), b: (usize, &str, Side)) -> usize {
        let ends = [a, b].map(|(member, name, side)| on(member, self.scale, name, side));
        self.add(goal(ContactKind::Grip, ends))
    }

    /// The capsule of a segment that `point` of it is nearest to.
    fn touched(&self, segment: SegmentId, point: Vec3) -> &BodyProxy {
        let capsules = ProxyId::ALL.iter().map(|&id| self.body.proxy(id));
        let on = capsules.filter(|capsule| capsule.segment == segment);
        let off = |capsule: &&BodyProxy| capsule.distance(point).abs();
        on.min_by(|a, b| off(a).total_cmp(&off(b))).expect("a capsule")
    }

    /// Calls `with` with the whole problem.
    pub fn problem<T>(&self, iterations: u8, with: impl FnOnce(&Problem<'_>) -> T) -> T {
        let starts = self.starts.iter().map(Option::as_ref).chain(std::iter::repeat(None));
        let members: Vec<Member<'_>> = (self.targets.iter().zip(&self.free).zip(starts).enumerate())
            .map(|(m, ((target, &free), start))| {
                let pace = self.pace.filter(|_| self.at_once >> m & 1 == 0);
                let drawn = self.drawn.get(m).map(|pose| &pose[..]);
                Member { body: &self.body, target, free, solid: self.gone >> m & 1 == 0, start, pace, drawn }
            })
            .collect();
        let Self { goals, obstacles, keep_out, .. } = self;
        with(&Problem { members: &members, goals, obstacles, keep_out: *keep_out, iterations })
    }
}

/// Two who face each other `apart` and shake right hands, palm to palm, at `weight`. The hands' goal is the last.
pub fn handshake(apart: f32, weight: f32) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, apart, PI)]);
    let hands = scene.grip((0, "palm", Right), (1, "palm", Right));
    let hands = &mut scene.goals[hands];
    hands.flags = ContactFlags::ALIGN_NORMAL;
    hands.weight = ContactLoad::from_share(weight).expect("a share");
    scene
}

/// Somebody who stands on one foot, while what carries the other (0 the left, 1 the right) ramps in at `weight`, moved by
/// `off`.
pub fn foot_under_way(foot: usize, weight: f32, off: Vec3) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    let side = [SegmentId::LeftFoot, SegmentId::RightFoot][foot];
    for goal in &mut scene.goals {
        if let [Site::On { segment, .. }, Site::At(there)] = &mut goal.ends
            && *segment == side
        {
            there.point += off;
            goal.weight = ContactLoad::from_share(weight).expect("a share");
        }
    }
    scene
}

/// Two who stand face to face, one with a hand on the other's shin.
pub fn hand_on_a_shin() -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.5, PI)]);
    scene.grip((0, "palm", Right), (1, "shin", Left));
    scene
}

/// Two who stand face to face, the first with a palm on that place of the other's, where it may slide so far.
pub fn hand_slides(place: &str, slide: f32, flags: ContactFlags) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.55, PI)]);
    let ends = [on(0, 1.0, "palm", Right), on(1, 1.0, place, Left)];
    let hand = scene.add(goal(ContactKind::Touch, ends));
    (scene.goals[hand].flags, scene.goals[hand].slide) = (flags, slide);
    scene
}

/// Two who lean back to back.
pub fn leaning() -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, -0.35, PI)]);
    scene.grip((0, "upper back", Left), (1, "upper back", Left));
    scene
}

/// One alone whose left foot stands 25 cm low and whose right stands 5 cm high.
pub fn low_ground() -> Scene {
    let mut scene = Scene::standing(&[]);
    scene.targets.push(standing(1.0));
    scene.free.push(Free::ALL);
    scene.plant(0, [-0.25, 0.05]);
    scene
}

/// One alone with their right palm on their own breastbone, where it may slide.
pub fn hand_on_heart() -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    let ends = [on(0, 1.0, "palm", Right), on(0, 1.0, "breastbone", Left)];
    let hand = scene.add(goal(ContactKind::Touch, ends));
    (scene.goals[hand].flags, scene.goals[hand].slide) = (ContactFlags::ALIGN_NORMAL, 0.05);
    scene
}

/// One alone whose right palm stays where it is and is asked to face as if the hand were turned by `turn`, whole or only
/// its normal. The palm's goal is the last.
pub fn palm_turned(turn: Quat, flags: ContactFlags) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    let palm = on(0, 1.0, "palm", Right);
    let Place { point, normal, tangent } = whereabouts(&scene.targets, &palm);
    let [normal, tangent] = [-normal, tangent].map(|v| quat_rotate(turn, v));
    let hand = scene.add(goal(ContactKind::Grip, [palm, Site::At(Place { point, normal, tangent })]));
    scene.goals[hand].flags = flags;
    scene
}

/// The way the fingers of [`palm_turned`]'s right hand point: a turn about it is what a wrist and a forearm do best.
pub fn fingers() -> Vec3 {
    whereabouts(&[standing(1.0)], &on(0, 1.0, "palm", Right)).tangent
}

/// Two who shake hands as [`handshake`] has it, the second's palm lying in their hand as if it were turned by `turn`,
/// which is in the hand's own axes. Both hands' frames are to match.
pub fn hand_turned(turn: Quat) -> Scene {
    let mut scene = handshake(0.75, 1.0);
    let hands = scene.goals.last_mut().expect("the hands");
    hands.flags = ContactFlags::ALIGN_FRAME;
    let Site::On { place, .. } = &mut hands.ends[1] else { unreachable!() };
    (place.normal, place.tangent) = (quat_rotate(turn, place.normal), quat_rotate(turn, place.tangent));
    scene
}

/// The places of `count` people round a circle, facing in.
fn circle(count: usize, radius: f32) -> impl Iterator<Item = (f32, f32, f32)> {
    (0..count).map(move |at| {
        let (sin, cos) = sapphire_math::det::sin_cos(at as f32 / count as f32 * 2.0 * PI);
        (radius * sin, radius * cos, at as f32 / count as f32 * 2.0 * PI + PI)
    })
}

/// Six in a ring who hold hands.
pub fn ring_of_six() -> Scene {
    let places: Vec<_> = circle(6, 0.95).collect();
    let mut scene = Scene::standing(&places);
    // Each faces in, so the next one round is at the left.
    for at in 0..6 {
        scene.grip((at, "palm", Left), ((at + 1) % 6, "palm", Right));
    }
    scene
}

/// Five who each lay a hand on one in the middle.
pub fn five_hold_one() -> Scene {
    let places: Vec<_> = [(0.0, 0.0, 0.0)].into_iter().chain(circle(5, 0.7)).collect();
    let mut scene = Scene::standing(&places);
    let held = [("breastbone", Left), ("shoulder", Left), ("upper back", Left), ("shoulder blade", Right)];
    for (at, &(name, side)) in held.iter().chain([&("shoulder", Right)]).enumerate() {
        scene.grip((at + 1, "palm", Right), (0, name, side));
    }
    scene
}

/// Seven who hold one in the middle, with both hands each.
pub fn seven_hold_one() -> Scene {
    let places: Vec<_> = [(0.0, 0.0, 0.0)].into_iter().chain(circle(7, 0.8)).collect();
    let mut scene = Scene::standing(&places);
    let held = [
        [("chest", Left), ("chest", Right)],
        [("shoulder", Left), ("upper arm", Left)],
        [("elbow", Left), ("waist", Left)],
        [("shoulder blade", Left), ("middle back", Left)],
        [("shoulder blade", Right), ("lower back", Left)],
        [("elbow", Right), ("waist", Right)],
        [("shoulder", Right), ("upper arm", Right)],
    ];
    for (at, [right, left]) in held.into_iter().enumerate() {
        scene.grip((at + 1, "palm", Right), (0, right.0, right.1));
        scene.grip((at + 1, "palm", Left), (0, left.0, left.1));
    }
    scene
}

/// Two face to face and chest to chest, who each lay both palms on the other's back, with their arms open for it.
pub fn hug() -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.32, PI)]);
    // One arm of each over the other's and one under, as people do.
    for target in &mut scene.targets {
        for (upper, forearm, side, up) in [
            (SegmentId::LeftUpperArm, SegmentId::LeftForearm, 1.0, 1.75),
            (SegmentId::RightUpperArm, SegmentId::RightForearm, -1.0, 1.0),
        ] {
            turn(target, upper, Vec3::NEG_X, up);
            turn(target, upper, Vec3::Y, 0.6 * side);
            turn(target, forearm, Vec3::NEG_X, 0.3);
        }
    }
    for (member, other) in [(0, 1), (1, 0)] {
        for side in [Left, Right] {
            let ends = [on(member, 1.0, "palm", side), on(other, 1.0, "shoulder blade", side)];
            scene.add(Goal { slide: 0.05, ..goal(ContactKind::Touch, ends) });
        }
    }
    scene
}

/// So many in a ring, that far from the next, each with an arm over both neighbours' shoulders. Their clips have the arms
/// up from their sides by `up`.
pub fn huddle(count: usize, apart: f32, up: f32) -> Scene {
    let radius = apart * 0.5 / sapphire_math::det::sin(PI / count as f32);
    let places: Vec<_> = circle(count, radius).collect();
    let mut scene = Scene::standing(&places);
    for target in &mut scene.targets {
        turn(target, SegmentId::LeftUpperArm, Vec3::Z, up);
        turn(target, SegmentId::RightUpperArm, Vec3::Z, -up);
    }
    for at in 0..count {
        for (side, other) in [(Left, at + 1), (Right, at + count - 1)] {
            let ends = [on(at, 1.0, "palm", side), on(other % count, 1.0, "shoulder", side)];
            scene.add(Goal { slide: 0.05, ..goal(ContactKind::Touch, ends) });
        }
    }
    scene
}

/// So many shoulder to shoulder, each with an arm round both neighbours.
pub fn row(count: usize) -> Scene {
    let places: Vec<_> = (0..count).map(|at| (0.45 * at as f32, 0.0, 0.0)).collect();
    let mut scene = Scene::standing(&places);
    for right in 1..count {
        for (at, side, other, place) in
            [(right - 1, Left, right, "lower back"), (right, Right, right - 1, "shoulder blade")]
        {
            let ends = [on(at, 1.0, "palm", side), on(other, 1.0, place, Left)];
            scene.add(Goal { slide: 0.05, ..goal(ContactKind::Touch, ends) });
        }
    }
    scene
}

/// Two who face each other, with `count` more contacts between them than their feet's, all to be faced: each has its hand
/// on a place of the other's, over and over.
pub fn many_faced(count: usize) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.5, PI)]);
    let places = ["shoulder", "chest", "breastbone", "waist", "upper arm"];
    for at in 0..count {
        let (one, side) = (at % 2, if at / 2 % 2 == 0 { Left } else { Right });
        let hand = scene.grip((one, "palm", side), (1 - one, places[at % places.len()], side));
        scene.goals[hand].flags = ContactFlags::ALIGN_NORMAL;
    }
    scene
}

/// A box of that size round `middle`, square to the group.
pub fn block(middle: Vec3, half: Vec3) -> Obstacle {
    let at = Frame { translation: middle, rotation: Quat::IDENTITY };
    Obstacle { shape: Solid::Box { half }, at, key: 1 }
}

/// One alone at a table whose top is so high and whose edge is so far in front of them, both palms on it.
pub fn at_a_table(top: f32, edge: f32) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    scene.obstacles.push(block(Vec3::new(0.0, top - 0.02, edge + 0.3), Vec3::new(0.6, 0.02, 0.3)));
    for (side, x) in [(Left, 0.2), (Right, -0.2)] {
        let point = Vec3::new(x, top, edge + 0.12);
        let there = Site::At(Place { point, normal: Vec3::Y, tangent: Vec3::Z });
        let hand = goal(ContactKind::Touch, [on(0, 1.0, "palm", side), there]);
        scene.add(Goal { slide: 0.05, ..hand });
    }
    scene
}

/// Every case with a name, and how many iterations it has in a tick.
pub fn cases() -> Vec<(&'static str, u8, Scene)> {
    vec![
        ("a handshake", 8, handshake(0.75, 1.0)),
        ("a handshake at half weight", 8, handshake(0.75, 0.5)),
        ("a handshake out of reach", 8, handshake(1.9, 1.0)),
        ("a palm on their own chest", 8, hand_on_heart()),
        ("one alone on low ground", 8, low_ground()),
        ("palms on a table", 8, at_a_table(1.05, 0.2)),
        ("two back to back", 8, leaning()),
        ("a ring of six", 4, ring_of_six()),
        ("five hold one", 4, five_hold_one()),
        ("seven hold one", 4, seven_hold_one()),
    ]
}

/// `pose` seen in a mirror across x = 0: left is right.
pub fn mirrored(pose: &Pose) -> Pose {
    std::array::from_fn(|s| {
        let id = SegmentId::ALL[s].mirror();
        let Frame { translation: t, rotation: q } = pose[id.index()];
        Frame { translation: Vec3::new(-t.x, t.y, t.z), rotation: Quat::from_xyzw(q.x, -q.y, -q.z, q.w) }
    })
}

/// The most that a segment's origin, or a point 0.1 m from it, is apart in two poses, in metres.
pub fn apart(a: &Pose, b: &Pose) -> f32 {
    let (a, b) = (Body::in_model(a), Body::in_model(b));
    let points = [Vec3::ZERO, Vec3::X * 0.1, Vec3::Y * 0.1, Vec3::Z * 0.1];
    let mut most: f32 = 0.0;
    for (a, b) in a.iter().zip(&b) {
        for point in points {
            most = most.max(a.point(point).distance(b.point(point)));
        }
    }
    most
}

/// How far `rotation` turns, in radians.
pub fn angle(rotation: Quat) -> f32 {
    let q = quat_normalize(rotation);
    let sine = Vec3::new(q.x, q.y, q.z).length();
    2.0 * sapphire_math::det::atan2(sine, q.w.abs())
}

/// The angle between two unit vectors, in radians.
pub fn angle_between(a: Vec3, b: Vec3) -> f32 {
    sapphire_math::det::atan2(a.cross(b).length(), a.dot(b))
}

/// The turn from `a` to `b`.
pub fn between(a: Quat, b: Quat) -> f32 {
    angle(quat_mul(b, quat_conjugate(a)))
}

/// Numbers from -1 to 1 that look random and are the same every time.
pub struct Dice(pub u32);

impl Dice {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1 << 23) as f32 - 1.0
    }

    pub fn vector(&mut self) -> Vec3 {
        Vec3::new(self.next(), self.next(), self.next())
    }
}

/// `scene` with a clip playing, `tick` ticks of 60 on: everybody sways and breathes, looks about and moves their arms. A
/// place on them moves by up to 16 mm a tick.
pub fn playing(scene: &Scene, tick: usize) -> Scene {
    let mut now = scene.clone();
    for (member, target) in now.targets.iter_mut().enumerate() {
        sway(target, member, tick as f32 / 60.0);
    }
    now
}

/// What [`playing`] does to one of them, `seconds` on.
pub fn sway(pose: &mut Pose, member: usize, seconds: f32) {
    let wave = |times: f32| {
        let share = seconds * times + member as f32 * 0.3;
        sapphire_math::det::sin_cos(share * 2.0 * PI).0
    };
    pose[0].translation += Vec3::new(0.02 * wave(1.0), 0.01 * wave(2.0), 0.0);
    turn(pose, SegmentId::Chest, Vec3::X, 0.04 * wave(1.0));
    for (id, axis, most) in [
        (SegmentId::Head, Vec3::Y, 0.1),
        (SegmentId::LeftUpperArm, Vec3::X, 0.1),
        (SegmentId::RightUpperArm, Vec3::Z, 0.1),
        (SegmentId::RightForearm, Vec3::X, 0.15),
        (SegmentId::LeftHand, Vec3::Z, 0.1),
    ] {
        turn(pose, id, axis, most * wave(2.0));
    }
}

/// People who stand anywhere within `wide` of one place, their joints bent any way by up to `bent`, each with both hands on
/// one of the others. Nobody asks for it, and a caller's mistake can.
pub fn heap(dice: &mut Dice, people: usize, wide: f32, bent: f32) -> Scene {
    let mut places = Vec::new();
    for _ in 0..people {
        places.push((dice.next() * wide, dice.next() * wide, dice.next() * PI));
    }
    let mut scene = Scene::standing(&places);
    for target in &mut scene.targets {
        for &id in SegmentId::ALL.iter().skip(1) {
            let Vec3 { x, y, z } = dice.vector() * bent;
            for (axis, angle) in [(Vec3::X, x), (Vec3::Y, y), (Vec3::Z, z)] {
                turn(target, id, axis, angle);
            }
        }
    }
    let spots = ["breastbone", "upper back", "waist", "shoulder", "upper arm", "elbow", "palm", "shin"];
    let mut any = |n: usize| (((dice.next() + 1.0) * 0.5 * n as f32) as usize).min(n - 1);
    for hand in 0..people {
        for side in [Left, Right] {
            let other = (hand + 1 + any(people - 1)) % people;
            let place = on(other, 1.0, spots[any(spots.len())], [Left, Right][any(2)]);
            let kind = [ContactKind::Touch, ContactKind::Grip][any(2)];
            let mut goal = goal(kind, [on(hand, 1.0, "palm", side), place]);
            goal.slide = if kind == ContactKind::Touch { 0.05 } else { 0.0 };
            scene.add(goal);
        }
    }
    scene
}

/// Room for a solve, and its answer.
pub struct Bench {
    pub scratch: Scratch,
    pub out: Solution,
}

impl Bench {
    pub fn new() -> Self {
        Self::with(Room::EIGHT)
    }

    pub fn with(room: Room) -> Self {
        Self { scratch: Scratch::new(room), out: Solution::new(room) }
    }

    pub fn solve(&mut self, scene: &Scene, iterations: u8) -> Report {
        scene.problem(iterations, |problem| solve(problem, &mut self.scratch, &mut self.out)).expect("solved")
    }

    /// A tick: solves from the starts that `scene` has, and leaves it with those for the next.
    pub fn tick(&mut self, scene: &mut Scene, iterations: u8) -> Report {
        let report = self.solve(scene, iterations);
        scene.starts = (0..scene.targets.len()).map(|member| Some(self.scratch.start(member))).collect();
        scene.drawn = self.poses(scene);
        report
    }

    pub fn pose(&self, member: usize) -> Pose {
        self.out.pose(member).try_into().expect("a frame a segment")
    }

    pub fn poses(&self, scene: &Scene) -> Vec<Pose> {
        (0..scene.targets.len()).map(|member| self.pose(member)).collect()
    }

    /// How far a goal is from being met in the poses it gave, in metres, by the frames and the capsules alone.
    pub fn gap(&self, scene: &Scene, goal: usize) -> f32 {
        let poses = self.poses(scene);
        let Goal { ends, gap, slide, flags, .. } = scene.goals[goal];
        let [a, b] = ends.map(|site| whereabouts(&poses, &site));
        let apart = a.point.distance(b.point + b.normal * gap);
        if slide < 1e-3 || flags.contains(ContactFlags::PIN_TANGENT) {
            return apart;
        }
        let off = match &ends[1] {
            Site::At(_) => (a.point - b.point).dot(b.normal),
            // As deep in the capsule that the place is on as the place is.
            Site::On { member, segment, place } => {
                let frame = Body::in_model(&poses[usize::from(*member)])[segment.index()];
                let there = frame.inverse().point(a.point);
                let touched = scene.touched(*segment, place.point);
                touched.distance(there) - touched.distance(place.point)
            }
        };
        (off - gap).abs().max(apart - slide)
    }

    /// How far a goal's facing is off in the poses it gave, in radians, by the frames and the capsules alone.
    pub fn turned_off(&self, scene: &Scene, goal: usize) -> f32 {
        let poses = self.poses(scene);
        let Goal { ends, slide, flags, .. } = scene.goals[goal];
        let [a, mut b] = ends.map(|site| whereabouts(&poses, &site));
        if let Site::On { member, segment, place } = &ends[1]
            && slide >= 1e-3
            && !flags.contains(ContactFlags::PIN_TANGENT)
        {
            // The skin faces as the place does, and turns as the capsule's way out does from there.
            let frame = Body::in_model(&poses[usize::from(*member)])[segment.index()];
            let there = frame.inverse().point(a.point);
            let touched = scene.touched(*segment, place.point);
            let out = |at: Vec3| {
                let far = |way: Vec3| touched.distance(at + way * 1e-3) - touched.distance(at - way * 1e-3);
                Vec3::new(far(Vec3::X), far(Vec3::Y), far(Vec3::Z)).normalize()
            };
            let face = (place.normal + out(there) - out(place.point)).normalize();
            // And its tangent goes the shortest way with it.
            let along = place.tangent
                - (place.normal + face) * (place.tangent.dot(face) / (1.0 + place.normal.dot(face)));
            [b.normal, b.tangent] = [face, along].map(|way| quat_rotate(frame.rotation, way));
        }
        if flags.contains(ContactFlags::ALIGN_FRAME) {
            let pairs = [
                (a.normal, -b.normal),
                (a.tangent, b.tangent),
                (a.normal.cross(a.tangent), (-b.normal).cross(b.tangent)),
            ];
            let twice_the_sine = pairs.iter().fold(Vec3::ZERO, |sum, (a, b)| sum + a.cross(*b)).length();
            let trace: f32 = pairs.iter().map(|(a, b)| a.dot(*b)).sum();
            sapphire_math::det::atan2(twice_the_sine, trace - 1.0)
        } else if flags.contains(ContactFlags::ALIGN_NORMAL) {
            angle_between(a.normal, -b.normal)
        } else {
            0.0
        }
    }

    /// The widest gap of the goals `scene` has.
    pub fn widest(&self, scene: &Scene) -> f32 {
        (0..scene.goals.len()).map(|goal| self.gap(scene, goal)).fold(0.0, f32::max)
    }
}

/// Every bit of an answer.
pub fn bits(scene: &Scene, bench: &Bench, report: &Report) -> Vec<u32> {
    let mut bits = vec![report.cost.to_bits(), u32::from(report.iterations), report.past_limit.to_bits()];
    for frame in (0..scene.targets.len()).flat_map(|m| bench.out.pose(m)) {
        bits.extend(frame.translation.to_array().map(f32::to_bits));
        bits.extend(frame.rotation.to_array().map(f32::to_bits));
    }
    for goal in 0..scene.goals.len() {
        let met = bench.out.goal(goal);
        bits.extend([met.gap, met.slid].map(f32::to_bits));
    }
    bits
}
