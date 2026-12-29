//! The smallest ragdoll with both kinds of joint, a chain of capsules: it settles on a floor, a step and a wall, holds
//! while no time passes, steps nothing before a start or asleep, and writes the pose its bodies lie in.

use std::f32::consts::PI;

use sapphire_anim::ragdoll::{JointLimit, RagdollBody, RagdollJoint};
use sapphire_anim::{CharacterPose, Transform};
use sapphire_assets::skeleton::{Joint as SkeletonJoint, JointTransform, Skeleton};
use sapphire_math::det::{quat_conjugate, quat_from_axis_angle, quat_from_rotation_arc, quat_rotate};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_ragdoll::{BodyShape, Ragdoll, RagdollGround, RagdollProfile, RagdollQuality, RagdollShape};

/// How far into a shape a frame may end: a hard landing on a tier of one iteration sinks a few
/// centimetres for a frame or two before the contacts push it out, and never goes through.
const SKIN: f32 = 0.05;

/// Links in the chain, each this long.
const LINKS: usize = 5;
const LINK: f32 = 0.3;

/// A chain of joints along +X from a root at the origin.
fn chain_pose() -> CharacterPose {
    let joints: Vec<SkeletonJoint> = (0..LINKS)
        .map(|joint| SkeletonJoint {
            name: format!("link {joint}"),
            parent: joint.checked_sub(1).map(|parent| parent as u16),
            rest: JointTransform {
                translation: if joint == 0 { [0.0; 3] } else { [LINK, 0.0, 0.0] },
                ..JointTransform::IDENTITY
            },
        })
        .collect();
    let bytes = Skeleton::new(&joints).to_cooked().expect("cooked");
    let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
    CharacterPose::new(skeleton, &[], &[], Vec::new())
}

/// A capsule on each link, joined alternately by a ball joint and a hinge about +Z.
fn chain_profile() -> RagdollProfile {
    let along = quat_from_rotation_arc(Vec3::Y, Vec3::X);
    let in_body = |v: Vec3| quat_rotate(quat_conjugate(along), v);
    let bodies = (0..LINKS)
        .map(|joint| RagdollBody {
            joint: joint as u16,
            shape: BodyShape::Capsule { half_height: LINK * 0.5 - 0.05, radius: 0.05 },
            mass: 2.0,
            offset: Vec3::X * (LINK * 0.5),
            turn: along,
        })
        .collect();
    let joints = (1..LINKS)
        .map(|child| {
            let limit = if child % 2 == 1 {
                JointLimit::ConeTwist { swing: PI / 3.0, twist_min: -PI / 6.0, twist_max: PI / 6.0 }
            } else {
                JointLimit::Hinge { min: -PI / 18.0, max: PI * 2.0 / 3.0 }
            };
            let (axis, reference) = match limit {
                JointLimit::Hinge { .. } => (Vec3::Z, Vec3::X),
                JointLimit::ConeTwist { .. } => (Vec3::X, Vec3::Z),
            };
            RagdollJoint {
                parent: (child - 1) as u16,
                child: child as u16,
                anchor_in_parent: in_body(Vec3::X * (LINK * 0.5)),
                anchor_in_child: in_body(Vec3::X * (-LINK * 0.5)),
                axis_in_parent: in_body(axis),
                axis_in_child: in_body(axis),
                reference_in_parent: in_body(reference),
                reference_in_child: in_body(reference),
                limit,
            }
        })
        .collect();
    RagdollProfile { bodies, joints }
}

/// What the chain falls on.
#[derive(Clone, Copy, Debug)]
enum Bed {
    Floor,
    Step,
    Wall,
}

const STEP: RagdollShape = RagdollShape::Box {
    center: Vec3::new(0.6, 0.09, 0.0),
    rotation: Quat::IDENTITY,
    half_extents: Vec3::new(0.5, 0.09, 2.0),
};
const WALL: RagdollShape = RagdollShape::Box {
    center: Vec3::new(0.95, 1.0, 0.0),
    rotation: Quat::IDENTITY,
    half_extents: Vec3::new(0.15, 1.0, 2.0),
};
const FLOOR: RagdollShape = RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 };

impl Bed {
    fn ground(self) -> RagdollGround {
        let mut ground = RagdollGround::new();
        ground.push(FLOOR);
        match self {
            Self::Floor => {}
            Self::Step => _ = ground.push(STEP),
            Self::Wall => _ = ground.push(WALL),
        }
        ground
    }

    /// Where the chain starts: over the step's edge, or thrown at the wall.
    fn start(self) -> (Mat4, Vec3) {
        match self {
            Self::Floor => (Mat4::from_translation(Vec3::new(-0.6, 1.2, 0.0)), Vec3::ZERO),
            Self::Step => (Mat4::from_translation(Vec3::new(-0.4, 1.0, 0.1)), Vec3::ZERO),
            Self::Wall => (Mat4::from_translation(Vec3::new(-0.9, 1.0, 0.0)), Vec3::new(4.0, 1.0, 0.0)),
        }
    }
}

/// Drops the chain on `bed` at `frames` a second and `quality`, for at most `seconds`, checking after
/// every frame that nothing has passed through; returns how long it took to sleep.
fn drop_chain(bed: Bed, frames: f32, quality: RagdollQuality, seconds: f32) -> Option<f32> {
    let pose = chain_pose();
    let mut ragdoll = Ragdoll::new(&chain_profile(), &pose).expect("a valid profile");
    let (place, velocity) = bed.start();
    // The pose a frame ago stood back along the throw, and turned a little, so the chain spins too.
    let mut before = pose.rest().to_vec();
    before[0].translation -= velocity / frames;
    before[0].rotation = quat_from_axis_angle(Vec3::Z, 0.3 / frames);
    ragdoll.start(pose.rest(), &before, 1.0 / frames, &place);
    let ground = bed.ground();
    let mut owner = 0.0;
    while owner < seconds {
        ragdoll.update(1.0 / frames, &ground, quality);
        owner += 1.0 / frames;
        for shape in ground.shapes() {
            let clearance = ragdoll.clearance(shape);
            assert!(
                clearance > -SKIN,
                "{bed:?} at {frames} a second, {quality:?}: {clearance} m into {shape:?}"
            );
        }
        if matches!(bed, Bed::Wall) {
            let past = ragdoll.bodies().map(|(middle, _)| middle.x).fold(f32::NEG_INFINITY, f32::max);
            assert!(past < 0.8, "{bed:?}: a body went through the wall, to x = {past}");
        }
        for (middle, turn) in ragdoll.bodies() {
            assert!(middle.is_finite() && turn.is_finite(), "{bed:?}: {middle} {turn}");
        }
        if ragdoll.is_asleep() {
            return Some(owner);
        }
    }
    None
}

#[test]
fn a_chain_settles_on_a_floor_a_step_and_a_wall_without_passing_through() {
    for bed in [Bed::Floor, Bed::Step, Bed::Wall] {
        for frames in [30.0, 60.0] {
            for quality in
                [RagdollQuality::DESKTOP_HIGH, RagdollQuality::DESKTOP_LOW, RagdollQuality::MOBILE_LOW]
            {
                let slept = drop_chain(bed, frames, quality, 3.0);
                assert!(slept.is_some(), "{bed:?} at {frames} a second, {quality:?}: still moving after 3 s");
            }
        }
    }
}

#[test]
fn a_frozen_clock_moves_nothing() {
    let pose = chain_pose();
    let mut ragdoll = Ragdoll::new(&chain_profile(), &pose).expect("a valid profile");
    ragdoll.start(pose.rest(), pose.rest(), 0.0, &Mat4::from_translation(Vec3::Y));
    let ground = Bed::Floor.ground();
    for _ in 0..10 {
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
    }
    let mut locals = pose.rest().to_vec();
    ragdoll.write_pose(&mut locals);
    let (held, written) = (lying(&ragdoll), locals.clone());
    for _ in 0..30 {
        let work = ragdoll.update(0.0, &ground, RagdollQuality::DESKTOP_HIGH);
        assert!(!work.stepped);
    }
    ragdoll.write_pose(&mut locals);
    assert_eq!(lying(&ragdoll), held, "a frozen clock stepped the ragdoll");
    assert!(locals.iter().zip(&written).all(|(a, b)| bits(a) == bits(b)), "the pose moved");
}

#[test]
fn nothing_steps_before_a_start_or_while_asleep() {
    let pose = chain_pose();
    let mut ragdoll = Ragdoll::new(&chain_profile(), &pose).expect("a valid profile");
    let ground = Bed::Floor.ground();
    assert!(!ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_LOW).stepped);
    let mut locals = pose.rest().to_vec();
    ragdoll.write_pose(&mut locals);
    assert_eq!(locals, pose.rest(), "before a start it writes the rest it was made with");
    // Dropped, and stepped until it sleeps: then an update steps nothing and every body holds its bits.
    let (place, _) = Bed::Floor.start();
    ragdoll.start(pose.rest(), pose.rest(), 0.0, &place);
    let mut frames = 0;
    while !ragdoll.is_asleep() {
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_LOW);
        frames += 1;
        assert!(frames < 180, "slept within 3 s");
    }
    let asleep = lying(&ragdoll);
    for _ in 0..30 {
        assert!(!ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_LOW).stepped);
    }
    assert_eq!(lying(&ragdoll), asleep, "asleep, nothing moves");
}

#[test]
fn a_written_pose_keeps_the_bodies_where_they_lie() {
    let pose = chain_pose();
    let mut ragdoll = Ragdoll::new(&chain_profile(), &pose).expect("a valid profile");
    let place = Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0));
    ragdoll.start(pose.rest(), pose.rest(), 0.0, &place);
    let ground = Bed::Floor.ground();
    for _ in 0..40 {
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
    }
    let mut locals = pose.rest().to_vec();
    ragdoll.write_pose(&mut locals);
    // Each link's bone, walked from the written pose, runs along its body's capsule.
    let mut frame = place;
    for (link, (middle, _)) in ragdoll.bodies().enumerate() {
        frame *= Mat4::from_scale_rotation_translation(
            locals[link].scale,
            locals[link].rotation,
            locals[link].translation,
        );
        let bone_middle = frame.transform_point3(Vec3::X * (LINK * 0.5));
        // The root's place is the body's; the rest keep their bones' lengths, so they can sit a little off.
        let slack = if link == 0 { 1e-4 } else { 0.02 };
        assert!(bone_middle.distance(middle) < slack, "link {link}: {bone_middle} against {middle}");
    }
}

/// Its bodies' places and turns, to the bit.
fn lying(ragdoll: &Ragdoll) -> Vec<[u32; 7]> {
    let each = |(middle, turn): (Vec3, Quat)| {
        let ([x, y, z], [a, b, c, d]) = (middle.to_array(), turn.to_array());
        [x, y, z, a, b, c, d].map(f32::to_bits)
    };
    ragdoll.bodies().map(each).collect()
}

fn bits(transform: &Transform) -> [u32; 10] {
    let [tx, ty, tz] = transform.translation.to_array();
    let [rx, ry, rz, rw] = transform.rotation.to_array();
    let [sx, sy, sz] = transform.scale.to_array();
    [tx, ty, tz, rx, ry, rz, rw, sx, sy, sz].map(f32::to_bits)
}

/// The sub-steps a frame takes: the tier's at rest, more as the chain's fastest probe's travel over the
/// last sub-step passes its contact reach (a link's radius and the contacts' 5 cm, 10 cm), spin and
/// gravity's whole gain over the frame included, up to the cap; a box's probes are its corners, held at
/// the contacts' 5 cm alone; a NaN keeps the tier's.
#[test]
fn unusably_short_intervals_start_still_and_hold_the_pose() {
    let pose = chain_pose();
    let mut doll = Ragdoll::new(&chain_profile(), &pose).expect("chain");
    let ground = Bed::Floor.ground();
    let quality = RagdollQuality::DESKTOP_HIGH;
    let tiny = f32::from_bits(1);
    for at in [Mat4::from_translation(Vec3::Y), Mat4::from_translation(Vec3::ONE)] {
        doll.start_moving(pose.rest(), pose.rest(), tiny, &at, &Mat4::IDENTITY);
        let before = lying(&doll);
        assert!(!doll.update(tiny, &ground, quality).stepped);
        assert_eq!(lying(&doll), before);
        let stood: Vec<_> = doll.bodies().collect();
        assert!(doll.update(1.0 / 60.0, &ground, quality).stepped);
        // It started still, however far it was placed from where it stood: it falls 3 mm, or is held, and no more.
        for ((from, _), (to, turn)) in stood.into_iter().zip(doll.bodies()) {
            assert!(turn.is_finite() && from.distance(to) < 0.02, "{from} to {to}");
        }
    }
}
