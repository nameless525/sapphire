//! The solver's core on a chain of capsules (M6 A10's spike): cone-twist and hinge joints, at 2 and 4
//! sub-steps, against a floor, a step and a wall. `tests/ragdoll.rs` drops the humanoid.

use std::f32::consts::{PI, TAU};

use sapphire_assets::skeleton::{Joint as SkeletonJoint, JointTransform, Skeleton};
use sapphire_math::det::{
    exp, quat_conjugate, quat_from_axis_angle, quat_from_rotation_arc, quat_mul, quat_rotate,
};

use super::maths::Frame;
use super::*;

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

#[test]
fn a_hinge_either_side_of_a_half_turn_returns_to_the_nearer_limit() {
    let pose = chain_pose();
    let mut profile = chain_profile();
    let joint = &mut profile.joints[1];
    joint.limit = JointLimit::Hinge { min: -5_f32.to_radians(), max: 150_f32.to_radians() };
    joint.anchor_in_parent = Vec3::ZERO;
    joint.anchor_in_child = Vec3::ZERO;
    let joint = *joint;
    let mut doll = Ragdoll::new(&profile, &pose).expect("chain");
    for degrees in [90.0_f32, 179.0, 180.0, 181.0] {
        doll.start(pose.rest(), pose.rest(), 0.0, &Mat4::IDENTITY);
        doll.bodies[2].position = doll.bodies[1].position;
        doll.bodies[2].rotation =
            quat_mul(quat_from_axis_angle(Vec3::Z, degrees.to_radians()), doll.bodies[1].rotation);
        for _ in 0..32 {
            doll.solve_joint(1);
        }
        let (a, b) = (doll.bodies[1].rotation, doll.bodies[2].rotation);
        let angle = angle_about(
            quat_rotate(a, joint.reference_in_parent),
            quat_rotate(b, joint.reference_in_child),
            quat_rotate(a, joint.axis_in_parent),
        )
        .to_degrees();
        assert!((angle - degrees.min(150.0)).abs() < 0.1, "{degrees}° went to {angle}°");
    }
}

#[test]
fn an_inverted_cone_has_a_direction_to_recover_in() {
    let pose = chain_pose();
    let mut profile = chain_profile();
    let joint = &mut profile.joints[0];
    joint.anchor_in_parent = Vec3::ZERO;
    joint.anchor_in_child = Vec3::ZERO;
    let joint = *joint;
    let mut doll = Ragdoll::new(&profile, &pose).expect("chain");
    doll.start(pose.rest(), pose.rest(), 0.0, &Mat4::IDENTITY);
    doll.bodies[1].position = doll.bodies[0].position;
    doll.bodies[1].rotation = quat_mul(Quat::from_xyzw(0.0, 0.0, 1.0, 0.0), doll.bodies[0].rotation);
    for _ in 0..32 {
        doll.solve_joint(0);
    }
    let swing = angle_between(
        quat_rotate(doll.bodies[0].rotation, joint.axis_in_parent),
        quat_rotate(doll.bodies[1].rotation, joint.axis_in_child),
    );
    assert!(swing <= PI / 3.0 + 0.001, "{swing}");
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
            for substeps in [2, 4] {
                for iterations in [1, 2] {
                    let quality = RagdollQuality { substeps, iterations };
                    let slept = drop_chain(bed, frames, quality, 3.0);
                    assert!(
                        slept.is_some(),
                        "{bed:?} at {frames} a second, {quality:?}: still moving after 3 s"
                    );
                }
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
    let (held, written) = (ragdoll.clone(), locals.clone());
    for _ in 0..30 {
        let work = ragdoll.update(0.0, &ground, RagdollQuality::DESKTOP_HIGH);
        assert!(!work.stepped);
    }
    ragdoll.write_pose(&mut locals);
    assert_eq!(ragdoll, held, "a frozen clock stepped the ragdoll");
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
    let bits = |ragdoll: &Ragdoll| -> Vec<[u32; 7]> {
        ragdoll
            .bodies()
            .map(|(middle, turn)| {
                let [x, y, z] = middle.to_array();
                let [a, b, c, d] = turn.to_array();
                [x, y, z, a, b, c, d].map(f32::to_bits)
            })
            .collect()
    };
    let asleep = bits(&ragdoll);
    for _ in 0..30 {
        assert!(!ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_LOW).stepped);
    }
    assert_eq!(bits(&ragdoll), asleep, "asleep, nothing moves");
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
    let mut frame = Frame::rigid(Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY);
    for (link, (middle, _)) in ragdoll.bodies().enumerate() {
        frame = frame.then(&locals[link]);
        let bone_middle = frame.point(Vec3::X * (LINK * 0.5));
        // The root's place is the body's; the rest keep their bones' lengths, so they can sit a little off.
        let slack = if link == 0 { 1e-4 } else { 0.02 };
        assert!(bone_middle.distance(middle) < slack, "link {link}: {bone_middle} against {middle}");
    }
}

#[test]
fn a_profile_that_isnt_a_tree_is_refused() {
    let mut profile = chain_profile();
    profile.joints.swap(0, 1);
    assert_eq!(profile.check(LINKS), Err(RagdollError::NotATree(0)));
    let mut profile = chain_profile();
    profile.joints.pop();
    assert_eq!(profile.check(LINKS), Err(RagdollError::Unjoined(1)));
    let mut profile = chain_profile();
    profile.bodies[2].mass = 0.0;
    assert_eq!(profile.check(LINKS), Err(RagdollError::BadBody(2)));
    let mut profile = chain_profile();
    profile.bodies[1].joint = 0;
    assert_eq!(profile.check(LINKS), Err(RagdollError::SameJoint(0, 1)));
    assert_eq!(
        chain_profile().check(LINKS - 1),
        Err(RagdollError::NoSuchJoint { body: 4, joint: 4, joints: 4 })
    );
    let mut profile = chain_profile();
    profile.joints[1].limit = JointLimit::Hinge { min: 1.0, max: 0.0 };
    assert_eq!(profile.check(LINKS), Err(RagdollError::BadJoint(1)));
}

/// A transform's bits.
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
fn a_frame_takes_more_sub_steps_as_its_fastest_probe_travels_further() {
    let pose = chain_pose();
    let mut ragdoll = Ragdoll::new(&chain_profile(), &pose).expect("a valid profile");
    let (place, _) = Bed::Floor.start();
    let tier = RagdollQuality::MOBILE_LOW.substeps;
    let mut count = |velocity: Vec3, spin: Vec3, seconds: f32| {
        ragdoll.start(pose.rest(), pose.rest(), 0.0, &place);
        ragdoll.throw(velocity, spin);
        ragdoll.substeps_for(seconds, tier)
    };
    assert_eq!(count(Vec3::ZERO, Vec3::ZERO, 1.0 / 60.0), tier, "at rest, the tier's");
    assert_eq!(count(Vec3::ZERO, Vec3::ZERO, 1.0 / 15.0), tier, "at rest in a hitch, the tier's");
    // 6 m/s down over 1/30 s: (6 + 9.81 / 30) / 30 = 0.21 m, over 10 cm: 3.
    let down = Vec3::new(0.0, -6.0, 0.0);
    assert_eq!(count(down, Vec3::ZERO, 1.0 / 30.0), 3);
    // Over a 1/15 s hitch: 0.44 m, 5; at the solver's 12 m/s, 0.84 m, past the cap of 8.
    assert_eq!(count(down, Vec3::ZERO, 1.0 / 15.0), 5);
    assert_eq!(count(down * 2.0, Vec3::ZERO, 1.0 / 15.0), MAX_RAGDOLL_SUBSTEPS);
    // 4 m/s down over 1/15 s: (4 + 9.81 / 15) / 15 = 0.31 m, 4; half of gravity's gain would give 3.
    assert_eq!(count(Vec3::new(0.0, -4.0, 0.0), Vec3::ZERO, 1.0 / 15.0), 4);
    assert_eq!(count(Vec3::NAN, Vec3::ZERO, 1.0 / 30.0), tier, "a NaN keeps the tier's");
    // Each link spinning in place at 30 rad/s with no speed (a throw's spin moves the links too), a
    // link's end 10 cm from its middle moves 3 m/s: over 1/15 s, (3 + 9.81 / 15) / 15 = 0.24 m, 3.
    ragdoll.start(pose.rest(), pose.rest(), 0.0, &place);
    for body in &mut ragdoll.bodies {
        body.spin = Vec3::new(0.0, 30.0, 0.0);
    }
    assert_eq!(ragdoll.substeps_for(1.0 / 15.0, tier), 3);

    // Each link a box, its corners 13 cm from its middle and held at the contacts' 5 cm alone.
    let mut boxes = chain_profile();
    for body in &mut boxes.bodies {
        body.shape = BodyShape::Box { half_extents: Vec3::new(0.04, 0.12, 0.03) };
    }
    let mut ragdoll = Ragdoll::new(&boxes, &pose).expect("a valid profile");
    // 3 m/s down over 1/30 s: (3 + 9.81 / 30) / 30 = 0.11 m, over 5 cm, 3; a capsule's 10 cm would give 2.
    ragdoll.start(pose.rest(), pose.rest(), 0.0, &place);
    ragdoll.throw(Vec3::new(0.0, -3.0, 0.0), Vec3::ZERO);
    assert_eq!(ragdoll.substeps_for(1.0 / 30.0, tier), 3);
    // Spinning in place at 21.5 rad/s, its corners move 2.8 m/s: over 1/30 s, (2.8 + 9.81 / 30) / 30 =
    // 0.104 m, 3; its longest half side's 12 cm would give 2.
    ragdoll.start(pose.rest(), pose.rest(), 0.0, &place);
    for body in &mut ragdoll.bodies {
        body.spin = Vec3::new(0.0, 0.0, 21.5);
    }
    assert_eq!(ragdoll.substeps_for(1.0 / 30.0, tier), 3);
}

/// A driven body's speed and spin, less its target's, decay by e^(−2ζω) a second whatever the sub-steps cut
/// it into (M6 A12): over a phone's 30 Hz frame and a desktop's 60 Hz one, in one sub-step or eight, each
/// shipped drive keeps what the continuous decay keeps, within 1%. (An explicit 2ζωh share kept a phone's
/// torso a seventh of that over its frame of two sub-steps, and its legs nothing.)
#[test]
fn the_drives_damping_is_the_same_each_second_however_the_frame_is_cut() {
    let reactions = RagdollReactions::shipped();
    for (group, drive) in reactions.drives().into_iter().enumerate() {
        for frame in [1.0 / 30.0, 1.0 / 60.0_f32] {
            let continuous = exp(-2.0 * drive.damping * TAU * drive.frequency * frame);
            for substeps in [1_u8, 2, 4, 8] {
                let step = frame / f32::from(substeps);
                let kept = (0..substeps).fold(1.0_f32, |kept, _| kept * (1.0 - drive.damping_share(step)));
                assert!(
                    (kept - continuous).abs() <= 0.01 * continuous,
                    "group {group}, a {frame} s frame in {substeps}: kept {kept}, not {continuous}"
                );
            }
        }
    }
}

#[test]
fn unusably_short_intervals_start_still_and_hold_the_pose() {
    let pose = chain_pose();
    let mut doll = Ragdoll::new(&chain_profile(), &pose).expect("chain");
    let ground = Bed::Floor.ground();
    let quality = RagdollQuality::DESKTOP_HIGH;
    let tiny = f32::from_bits(1);
    for at in [Mat4::IDENTITY, Mat4::from_translation(Vec3::X)] {
        doll.start_moving(pose.rest(), pose.rest(), tiny, &at, &Mat4::IDENTITY);
        for body in &doll.bodies {
            assert_eq!((body.velocity, body.spin), (Vec3::ZERO, Vec3::ZERO));
        }
        let before = doll.clone();
        assert!(!doll.update(tiny, &ground, quality).stepped);
        assert_eq!(doll, before);
        assert!(doll.update(1.0 / 60.0, &ground, quality).stepped);
        for body in &doll.bodies {
            assert!(body.position.is_finite() && body.rotation.is_finite());
            assert!(body.velocity.is_finite() && body.spin.is_finite());
        }
    }
}

#[test]
fn only_unit_box_rotations_preserve_ground_distances() {
    let mut ground = RagdollGround::new();
    let turn = quat_from_axis_angle(Vec3::Z, FRAC_PI_2);
    let shape =
        |rotation| RagdollShape::Box { center: Vec3::ZERO, rotation, half_extents: Vec3::new(2.0, 1.0, 1.0) };
    assert!(ground.push(shape(turn)));
    for invalid in [shape(turn * 2.0), shape(turn * 0.0)] {
        assert!(!ground.push(invalid));
        assert!(!ground.replace(0, invalid));
    }
    assert_eq!(ground.shapes(), &[shape(turn)]);
    let at = Vec3::Y * 3.0;
    let (distance, normal) = ground.shapes()[0].distance(at, at, at, 0.0);
    assert!((distance - 1.0).abs() < 1e-5);
    assert!((normal - Vec3::Y).length() < 1e-5);
}

#[test]
fn a_capsule_on_a_plane_has_one_contact_per_distinct_end() {
    let pose = chain_pose();
    let mut profile = chain_profile();
    profile.bodies.truncate(1);
    profile.joints.clear();
    let ground = Bed::Floor.ground();
    for (half_height, count) in [(0.0, 1), (0.1, 2)] {
        profile.bodies[0].shape = BodyShape::Capsule { half_height, radius: 0.05 };
        let mut doll = Ragdoll::new(&profile, &pose).expect("capsule");
        doll.start(pose.rest(), pose.rest(), 0.0, &Mat4::from_translation(Vec3::Y * 0.04));
        let mut work = RagdollWork::default();
        doll.find_pairs(&ground, 1.0 / 60.0, &mut work);
        doll.find_contacts(&ground, REACH, &mut work);
        doll.find_contacts(&ground, 0.0, &mut work);
        assert_eq!(work.contacts, count);
        if count == 2 {
            assert_ne!(doll.contacts[0].point, doll.contacts[1].point);
        }
    }
}

#[test]
fn a_drive_turns_centered_boxes_at_the_same_rate_across_sizes() {
    let pose = chain_pose();
    let solve = |half: f32, offset: f32| {
        let mut profile = chain_profile();
        profile.bodies.truncate(2);
        profile.joints.truncate(1);
        profile.bodies[1].offset = Vec3::X * offset;
        profile.bodies[1].shape = BodyShape::Box { half_extents: Vec3::splat(half) };
        profile.joints[0].anchor_in_child = Vec3::Y * -offset;
        let mut ragdoll = Ragdoll::new(&profile, &pose).unwrap();
        let drives = [RagdollDrive { frequency: 6.0, damping: 1.0 }; 3];
        ragdoll.start_powered((pose.rest(), pose.rest(), 0.0), &Mat4::IDENTITY, &Mat4::IDENTITY, drives);
        let inertia = ragdoll.drive_inertia[0];
        let expected = profile.bodies[1].mass * (offset * offset + 2.0 * half * half / 3.0);
        assert!((inertia - expected).abs() < 1e-6);
        let target = ragdoll.targets[1].1;
        ragdoll.bodies[1].rotation = turned(target, Vec3::Z * 0.4);
        ragdoll.solve_drive(0, &drives, 1.0 / 60.0, 1.0);
        spin(ragdoll.bodies[1].rotation, target, 1.0).length()
    };
    let small = solve(0.08, 0.0);
    assert!(small < 0.35);
    assert!((solve(0.4, 0.0) - small).abs() < 1e-5);
    assert!((solve(0.08, 0.001) - small).abs() < 1e-4);
}

#[test]
fn pushing_out_an_embedded_body_preserves_only_genuine_separation() {
    let pose = chain_pose();
    let mut profile = chain_profile();
    profile.bodies.truncate(1);
    profile.joints.clear();
    profile.bodies[0].shape = BodyShape::Capsule { half_height: 0.0, radius: 0.05 };
    let speed_after = |height: f32, velocity: Vec3| {
        let mut ragdoll = Ragdoll::new(&profile, &pose).unwrap();
        let place = Mat4::from_translation(Vec3::Y * height);
        ragdoll.start_moving(pose.rest(), pose.rest(), 0.0, &place, &place);
        ragdoll.bodies[0].velocity = velocity;
        ragdoll.update(1.0 / 60.0, &Bed::Floor.ground(), RagdollQuality { substeps: 1, iterations: 2 });
        ragdoll.bodies[0].velocity
    };
    let free = speed_after(0.1, Vec3::Y * 0.5);
    assert!(free.y > 0.3);
    for sideways in [0.0, 0.8] {
        let embedded = speed_after(0.04, Vec3::new(sideways, 0.5, 0.0));
        assert!((embedded.y - free.y).abs() < 1e-5, "{embedded:?} and {free:?}");
        assert!(embedded.x.abs() <= sideways);
    }
    assert!(speed_after(0.04, Vec3::ZERO).y.abs() < 1e-5);
}
