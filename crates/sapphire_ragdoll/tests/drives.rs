//! A powered ragdoll (M6 A12): struck by the shipped heavy blow from each side, the humanoid's drives bring
//! every body back within the shipped reactions' `near` of a moving target pose within their count of ticks
//! from the blow, at every tier's quality and 30 and 60 frames a second, and hold it there; its root never
//! leaves the target's; a frozen clock holds a powered pose to the bit; and let loose, it falls and sleeps as
//! a death fall does.

#![expect(clippy::print_stderr, reason = "each case's ticks back is the figure the row owes")]

use sapphire_body::{JointRest, SegmentId, SegmentStrength};
use sapphire_body_pose::{CharacterPose, HitTaken, Transform};
use sapphire_math::det::{mat4_inverse, quat_from_axis_angle, quat_mul, sin};
use sapphire_math::{Mat4, Vec2, Vec3};
use sapphire_pose_formats::skeleton::Skeleton;
use sapphire_ragdoll::{
    BodyShape, MAX_FRAME_SECONDS, Ragdoll, RagdollGround, RagdollProfile, RagdollQuality, RagdollReactions,
    RagdollShape,
};

mod held;
#[path = "../../sapphire_pose_formats/tests/humanoid/mod.rs"]
mod humanoid;

const QUALITIES: [RagdollQuality; 4] = [
    RagdollQuality::DESKTOP_HIGH,
    RagdollQuality::DESKTOP_LOW,
    RagdollQuality::MOBILE_HIGH,
    RagdollQuality::MOBILE_LOW,
];

/// The humanoid's pose and its ragdoll, not started.
fn humanoid() -> (CharacterPose, Ragdoll) {
    humanoid_whose_feet_rest(None)
}

fn humanoid_whose_feet_rest(foot: Option<JointRest>) -> (CharacterPose, Ragdoll) {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let body = held::person_whose_feet_rest(&pose, foot).into();
    let ragdoll = Ragdoll::new(&profile, body, &pose).expect("a valid profile");
    (pose, ragdoll)
}

/// The target at `ticks`: the rest pose with its spine swaying forward and back and its arms lifting, standing
/// on a line walked at 1 m/s along +Z from `at` and turning about up, as a reaction's clip moves under its
/// drives.
fn target(rest: &[Transform], (ticks, at): (f32, Vec3), locals: &mut [Transform]) -> Mat4 {
    locals.copy_from_slice(rest);
    let seconds = ticks / 60.0;
    let sway = 0.35 * sin(std::f32::consts::TAU * 0.8 * seconds);
    locals[1].rotation = quat_mul(rest[1].rotation, quat_from_axis_angle(Vec3::X, sway));
    for arm in [14, 17] {
        locals[arm].rotation = quat_mul(rest[arm].rotation, quat_from_axis_angle(Vec3::Z, 0.5 * sway));
    }
    Mat4::from_rotation_translation(
        quat_from_axis_angle(Vec3::Y, 0.4 * seconds),
        at + Vec3::new(0.0, 0.0, seconds),
    )
}

/// A drive turns a body by what it takes to turn it: a box of 16 cm and one of 80, each held by its middle, come as far
/// round in a frame.
#[test]
fn a_drive_turns_a_box_of_any_size_at_the_same_rate() {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let mut profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    profile.bodies.truncate(2);
    profile.joints.truncate(1);
    // Turning about its middle, gravity has no hold on it.
    (profile.bodies[1].offset, profile.joints[0].anchor_in_child) = (Vec3::ZERO, Vec3::ZERO);
    let rest = pose.rest().to_vec();
    let mut turned = rest.clone();
    let spine = usize::from(profile.bodies[1].joint);
    turned[spine].rotation = quat_mul(rest[spine].rotation, quat_from_axis_angle(Vec3::X, 0.4));
    let left = [0.08, 0.4].map(|half| {
        profile.bodies[1].shape = BodyShape::Box { half_extents: Vec3::splat(half) };
        let body = held::person(&pose).into();
        let mut ragdoll = Ragdoll::new(&profile, body, &pose).expect("a valid profile");
        let place = Mat4::IDENTITY;
        ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
        ragdoll.drive_toward(&turned, &place);
        ragdoll.update(1.0 / 60.0, &no_ground(), RagdollQuality::DESKTOP_HIGH);
        ragdoll.off_target().1
    });
    eprintln!("left to turn after a frame: {left:?} rad of 0.4");
    assert!(left[0] < 0.35, "it turned: {left:?}");
    assert!((left[0] - left[1]).abs() < 1e-3, "{left:?}");
}

/// A target that isn't a place leaves the last one standing, and the next good one is followed again.
#[test]
fn a_target_that_is_no_place_is_passed_over() {
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let still = Mat4::IDENTITY;
    ragdoll.start_powered((&rest, &rest, 1.0 / 60.0), &still, &still);
    let ground = no_ground();
    let far = Mat4::from_translation(Vec3::X * 20_000.0);
    for bad in [Mat4::from_translation(Vec3::splat(f32::NAN)), far] {
        ragdoll.drive_toward(&rest, &bad);
        let work = ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
        assert_eq!(work.steps, 2);
        ragdoll.drive_toward(&rest, &still);
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
        let (off, turned) = ragdoll.off_target();
        assert!(off < 0.01 && turned < 0.05, "{off} m and {turned} rad off after {bad}");
    }
}

/// Nothing to stand on: the drives alone hold the body up against gravity.
fn no_ground() -> RagdollGround {
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: -5.0 });
    ground
}

/// Strikes the humanoid from `from` at `frames` a second and `quality`, following [`target`] from `at`;
/// returns the ticks from the blow until every body is within `near` of the target and stays there to the
/// end, three counts on, the root's farthest from the target's, and how far off its target it was each frame
/// (metres, radians).
fn struck(from: Vec2, frames: f32, quality: RagdollQuality, at: Vec3) -> (Option<f32>, f32, Vec<(f32, f32)>) {
    let reactions = RagdollReactions::shipped();
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let (mut now, mut before) = (rest.clone(), rest.clone());
    let tick = 60.0 / frames;
    let placed_before = target(&rest, (-tick, at), &mut before);
    let placed = target(&rest, (0.0, at), &mut now);
    ragdoll.start_powered((&now, &before, 1.0 / frames), &placed, &placed_before);
    let hit = HitTaken::new(from, None, 2, 0.0).expect("a hit");
    let blow = reactions.strike(&hit, &placed);
    ragdoll.strike(blow.velocity, blow.spin);
    let ground = no_ground();
    // Where the root body sits in the target's space: it rides the target's hips there.
    let seat = mat4_inverse(&placed).transform_point3(ragdoll.bodies().next().expect("a root").0);
    let (near, turned) = (reactions.near, reactions.near_degrees.to_radians());
    let count = reactions.from_blow.count as f32;
    let (mut back, mut root, mut off) = (None, 0.0_f32, Vec::new());
    let mut ticks = 0.0;
    while ticks < 3.0 * count {
        ticks += tick;
        let place = target(&rest, (ticks, at), &mut now);
        ragdoll.drive_toward(&now, &place);
        ragdoll.update(1.0 / frames, &ground, quality);
        let (far, angle) = ragdoll.off_target();
        off.push((far, angle));
        root = root.max((ragdoll.bodies().next().expect("a root").0 - place.transform_point3(seat)).length());
        if far <= near && angle <= turned {
            back = back.or(Some(ticks));
        } else {
            back = None;
        }
    }
    (back, root, off)
}

/// The row's own: back within the count, from every side, at every tier's quality, at 30 and 60 frames a
/// second, and staying back while the target moves on.
#[test]
fn a_struck_body_comes_back_to_its_moving_pose_within_the_count() {
    let reactions = RagdollReactions::shipped();
    let count = reactions.from_blow.count as f32;
    let sides = [Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0)];
    let mut slowest = 0.0_f32;
    for frames in [30.0, 60.0] {
        for quality in QUALITIES {
            for from in sides {
                let (back, root, _) = struck(from, frames, quality, Vec3::ZERO);
                let back = back.unwrap_or_else(|| {
                    panic!("struck from {from} at {frames} a second, {quality:?}: never back on its pose")
                });
                eprintln!("from {from} at {frames} a second, {quality:?}: back {back} ticks after the blow");
                assert!(back <= count, "from {from} at {frames} a second, {quality:?}: {back} ticks");
                // The root body rides the target's hips: within a millimetre of its seat.
                assert!(root < 1e-3, "from {from}: the root went {root} m from its seat");
                slowest = slowest.max(back);
            }
        }
    }
    eprintln!("slowest back: {slowest} ticks of {count}");
}

/// A heavy blow moves the body off its pose, past `near` within 8 ticks, so the reaction shows: at every
/// tier's quality, at 30 and 60 frames a second. (That the drives' damping is the same each second however a
/// frame is cut is asked beside `Pull::damped`.)
#[test]
fn a_blow_moves_the_body_off_its_pose() {
    let reactions = RagdollReactions::shipped();
    for frames in [30.0_f32, 60.0] {
        for quality in QUALITIES {
            let (pose, mut ragdoll) = humanoid();
            let rest = pose.rest().to_vec();
            let place = Mat4::IDENTITY;
            ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
            assert!(ragdoll.is_powered());
            let (far, _) = ragdoll.off_target();
            assert!(far < 1e-4, "it starts on its pose: {far}");
            let hit = HitTaken::new(Vec2::new(0.0, 1.0), None, 2, 0.0).expect("a hit");
            let blow = reactions.strike(&hit, &place);
            ragdoll.strike(blow.velocity, blow.spin);
            let ground = no_ground();
            let mut most = 0.0_f32;
            for _ in 0..(8.0 * frames / 60.0) as u32 {
                ragdoll.drive_toward(&rest, &place);
                ragdoll.update(1.0 / frames, &ground, quality);
                most = most.max(ragdoll.off_target().0);
            }
            eprintln!("at {frames} a second, {quality:?}: a heavy blow moved it {most} m at most");
            assert!(most > reactions.near, "at {frames} a second, {quality:?}: {most} m at most");
        }
    }
}

/// A fight at (1500, 0, 1500), about 2 km from its zone's origin, reacts as one beside it: the drives' strengths are
/// summed in the body's own metres, never the world's, where `f32` loses them.
#[test]
fn a_reaction_far_from_the_origin_plays_as_it_does_beside_it() {
    let far_away = Vec3::new(1500.0, 0.0, 1500.0);
    for (frames, quality) in [(60.0, RagdollQuality::DESKTOP_HIGH), (30.0, RagdollQuality::MOBILE_LOW)] {
        let from = Vec2::new(0.0, 1.0);
        let (back, _, near) = struck(from, frames, quality, Vec3::ZERO);
        let (back_far, root, far) = struck(from, frames, quality, far_away);
        let mut worst = (0.0_f32, 0.0_f32);
        for (here, there) in near.iter().zip(&far) {
            worst = (worst.0.max((here.0 - there.0).abs()), worst.1.max((here.1 - there.1).abs()));
        }
        eprintln!("at {frames} a second: back {back:?} here, {back_far:?} there; apart by {worst:?} at most");
        // Positions there are spaced 0.12 mm apart and the solver steps them there, so the two can't agree to
        // the bit: back on the same tick, and within 1 cm and 5° of each other every frame (summed in the
        // world's metres, the drives' strengths were noise there: never back, 9 cm and 23° apart).
        assert_eq!(back, back_far, "at {frames} a second");
        assert!(worst.0 < 1e-2 && worst.1 < 5_f32.to_radians(), "at {frames} a second: {worst:?}");
        assert!(root < 2e-3, "at {frames} a second: the root went {root} m from its seat");
    }
}

/// Each body is pulled as hard as its own segment says: whichever segment is made to pull harder, its body gains the most by
/// it in a frame.
#[test]
fn every_body_pulls_as_hard_as_its_segment() {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let rest = pose.rest().to_vec();
    let place = Mat4::IDENTITY;
    // How far each body is from a target that has turned about up, after a frame's pull.
    let after_a_frame = |harder: Option<SegmentId>| {
        let body = held::person_pulling(&pose, |id, strength| SegmentStrength {
            frequency_hz: strength.frequency_hz * if Some(id) == harder { 2.0 } else { 1.0 },
            ..strength
        });
        let mut ragdoll = Ragdoll::new(&profile, body.into(), &pose).expect("a valid profile");
        ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
        let turned = Mat4::from_quat(quat_from_axis_angle(Vec3::Y, 0.1));
        ragdoll.drive_toward(&rest, &turned);
        ragdoll.update(1.0 / 60.0, &no_ground(), RagdollQuality::DESKTOP_HIGH);
        let left = ragdoll.off_targets(0.0).map(|(_, turned)| turned).collect::<Vec<_>>();
        (ragdoll.segments().to_vec(), left)
    };
    let (segments, all) = after_a_frame(None);
    assert_eq!(segments[0], SegmentId::Pelvis);
    for (at, &segment) in segments.iter().enumerate().skip(1) {
        let (_, left) = after_a_frame(Some(segment));
        let closed = left.iter().zip(&all).map(|(left, all)| all - left).collect::<Vec<_>>();
        let most = closed.iter().copied().fold(0.0, f32::max);
        assert!(most > 0.0 && closed[at] == most, "{segment:?}: {closed:?}");
    }
}

/// A blow sets the upper body going, and leaves the pelvis, the arms and the legs to their joints.
#[test]
fn a_blow_moves_the_bodies_it_reaches_and_no_other() {
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let place = Mat4::IDENTITY;
    ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
    ragdoll.strike(Vec3::Z * -2.0, Vec3::ZERO);
    let going = ragdoll.off_targets(0.1).map(|(far, _)| far > 0.19).collect::<Vec<_>>();
    let still = ragdoll.off_targets(0.1).map(|(far, _)| far < 1e-6).collect::<Vec<_>>();
    let reached = |id: &SegmentId| matches!(id, SegmentId::Abdomen | SegmentId::Chest | SegmentId::Head);
    assert_eq!(going, ragdoll.segments().iter().map(reached).collect::<Vec<_>>());
    assert_eq!(still, ragdoll.segments().iter().map(|id| !reached(id)).collect::<Vec<_>>());
}

/// A blow's spin turns what it reaches about the pelvis, wherever the character stands.
#[test]
fn a_blow_turns_what_it_reaches_about_the_pelvis() {
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let place = Mat4::from_translation(Vec3::new(30.0, 0.0, -40.0));
    ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
    let spin = Vec3::new(1.0, 0.5, 0.0);
    ragdoll.strike(Vec3::ZERO, spin);
    let pelvis = ragdoll.bodies().next().expect("a body").0;
    let ahead = 0.01;
    for ((id, (at, _)), (far, turned)) in
        ragdoll.segments().iter().zip(ragdoll.bodies()).zip(ragdoll.off_targets(ahead))
    {
        let spin = if matches!(id, SegmentId::Abdomen | SegmentId::Chest | SegmentId::Head) {
            spin
        } else {
            Vec3::ZERO
        };
        let goes = spin.cross(at - pelvis).length() * ahead;
        assert!((far - goes).abs() < 1e-4, "{id:?} goes {far} m, not {goes}");
        assert!((turned - spin.length() * ahead).abs() < 1e-3, "{id:?} turns by {turned}");
    }
}

/// A segment that its body damps less follows a target that moves by less.
#[test]
fn every_body_is_damped_as_its_segment_says() {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let rest = pose.rest().to_vec();
    let after_a_frame = |damping: f32| {
        let body =
            held::person_pulling(&pose, |_, strength| SegmentStrength { damping_ratio: damping, ..strength });
        let mut ragdoll = Ragdoll::new(&profile, body.into(), &pose).expect("a valid profile");
        ragdoll.start_powered((&rest, &rest, 0.0), &Mat4::IDENTITY, &Mat4::IDENTITY);
        ragdoll.drive_toward(&rest, &Mat4::from_translation(Vec3::X * 0.02));
        ragdoll.update(1.0 / 60.0, &no_ground(), RagdollQuality::DESKTOP_HIGH);
        ragdoll.off_target().0
    };
    let [firm, loose] = [1.0, 0.25].map(after_a_frame);
    assert!(loose > 1.2 * firm, "{loose} m left, and {firm} m damped in full");
}

fn bits(transform: &Transform) -> [u32; 10] {
    let [tx, ty, tz] = transform.translation.to_array().map(f32::to_bits);
    let [rx, ry, rz, rw] = transform.rotation.to_array().map(f32::to_bits);
    let [sx, sy, sz] = transform.scale.to_array().map(f32::to_bits);
    [tx, ty, tz, rx, ry, rz, rw, sx, sy, sz]
}

/// Hitstop on a powered reaction: no time passes, nothing steps, and the pose it writes holds to the bit.
#[test]
fn a_frozen_clock_holds_a_powered_pose_to_the_bit() {
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let place = Mat4::IDENTITY;
    ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
    ragdoll.strike(Vec3::Z * -2.0, Vec3::Y);
    let ground = no_ground();
    for _ in 0..5 {
        ragdoll.drive_toward(&rest, &place);
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::MOBILE_LOW);
    }
    let mut locals = rest.clone();
    ragdoll.write_pose(&mut locals);
    let held = locals.iter().map(bits).collect::<Vec<_>>();
    for _ in 0..30 {
        ragdoll.drive_toward(&rest, &place);
        assert!(!ragdoll.update(0.0, &ground, RagdollQuality::MOBILE_LOW).stepped);
        ragdoll.write_pose(&mut locals);
    }
    assert_eq!(locals.iter().map(bits).collect::<Vec<_>>(), held, "hitstop moved the powered pose");
}

/// An arm is back by how it moves against its pose, however near it is as the frame ends and however still the others are.
/// One that crosses it fast is gone a tick later, and one whose pose runs away from it is left behind. One that crosses it
/// slowly is back, and so is one that goes along with it, however fast.
#[test]
fn a_limb_is_back_if_it_stays_by_its_pose() {
    let reactions = RagdollReactions::shipped();
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let (place, ground) = (Mat4::IDENTITY, no_ground());
    let lifted = |degrees: f32| {
        let mut locals = rest.clone();
        locals[14].rotation =
            quat_mul(rest[14].rotation, quat_from_axis_angle(Vec3::Z, degrees.to_radians()));
        locals
    };
    // Degrees a tick, over near and under it, of the arm and of its pose, over a frame so short that neither gets far and
    // the drives do little.
    let seconds = 1e-3;
    for ((arm, its_pose), back) in
        [((12.0, 0.0), false), ((0.0, 12.0), false), ((2.0, 0.0), true), ((12.0, 12.0), true)]
    {
        ragdoll.start_powered((&rest, &lifted(-arm), 1.0 / 60.0), &place, &place);
        ragdoll.drive_toward(&lifted(its_pose * 60.0 * seconds), &place);
        assert!(ragdoll.update(seconds, &ground, RagdollQuality::DESKTOP_HIGH).stepped);
        let (off, turned) = ragdoll.off_target();
        assert!(
            off < 0.2 * reactions.near && turned.to_degrees() < 0.2 * reactions.near_degrees,
            "{off}, {turned}"
        );
        assert_eq!(ragdoll.is_back(reactions), back, "the arm {arm} degrees a tick and its pose {its_pose}");
    }
}

/// A body at rest on its pose is back on it, after a long frame that's cut short too. One that has just been struck isn't,
/// and one that's loose never is.
#[test]
fn a_body_at_rest_on_its_pose_is_back_until_it_is_struck() {
    let reactions = RagdollReactions::shipped();
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let (place, ground) = (Mat4::IDENTITY, no_ground());
    ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
    let frame = |ragdoll: &mut Ragdoll, seconds: f32| {
        ragdoll.drive_toward(&rest, &place);
        assert!(ragdoll.update(seconds, &ground, RagdollQuality::DESKTOP_HIGH).stepped);
        ragdoll.is_back(reactions)
    };
    assert!(frame(&mut ragdoll, 1.0 / 60.0));
    assert!(frame(&mut ragdoll, 2.0 * MAX_FRAME_SECONDS));
    ragdoll.strike(Vec3::Z * -reactions.strike[2], Vec3::ZERO);
    assert!(!frame(&mut ragdoll, 1.0 / 60.0), "the blow");
    ragdoll.let_loose();
    assert!(!ragdoll.is_back(reactions), "loose");
}

/// A powered ragdoll never sleeps, however still it holds; let loose (a defeat's fall from a reaction), its
/// root has its mass again, it falls onto the floor and sleeps there within 3 s.
#[test]
fn let_loose_a_powered_ragdoll_falls_and_sleeps() {
    let (pose, mut ragdoll) = humanoid();
    let rest = pose.rest().to_vec();
    let place = Mat4::from_translation(Vec3::new(0.0, 0.05, 0.0));
    ragdoll.start_powered((&rest, &rest, 0.0), &place, &place);
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    for _ in 0..240 {
        ragdoll.drive_toward(&rest, &place);
        assert!(!ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH).slept);
    }
    assert!(!ragdoll.is_asleep() && ragdoll.is_powered());
    let hips = ragdoll.bodies().next().expect("a root").0;
    assert!((hips - (place.w_axis.truncate() + Vec3::Y * 0.9)).length() < 0.1, "held at the hips: {hips}");
    ragdoll.throw(Vec3::Z * -1.5, Vec3::X * -1.5);
    assert!(!ragdoll.is_powered(), "a throw lets it loose");
    let mut slept = None;
    for frame in 1..=180 {
        if ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH).slept {
            slept = Some(frame);
            break;
        }
    }
    assert!(slept.is_some(), "it never slept");
    let low = ragdoll.bodies().map(|(middle, _)| middle.y).fold(f32::INFINITY, f32::min);
    assert!(low < 0.3, "it lies on the floor: its lowest body at {low} m");
}

/// Muscles hold a powered body's feet, so where they'd rest by themselves changes nothing, to the bit, until it's let loose.
#[test]
fn a_reaction_never_feels_the_rest() {
    let turn = quat_from_axis_angle(Vec3::X, 0.3).to_array();
    let (pose, mut plain) = humanoid();
    let (_, mut resting) = humanoid_whose_feet_rest(Some(JointRest { turn, stiffness: 6.0 }));
    let rest = pose.rest().to_vec();
    let mut wanted = rest.clone();
    let mut frame = |ticks: f32| {
        let place = target(&rest, (ticks, Vec3::Y), &mut wanted);
        [&mut plain, &mut resting].map(|ragdoll| {
            if ticks == 0.0 {
                ragdoll.start_powered((&wanted, &wanted, 0.0), &place, &place);
                ragdoll.strike(Vec3::Z * -2.0, Vec3::X * -2.0);
            } else if ticks == 30.0 {
                ragdoll.let_loose();
            }
            ragdoll.drive_toward(&wanted, &place);
            ragdoll.update(1.0 / 60.0, &no_ground(), RagdollQuality::DESKTOP_HIGH);
            ragdoll.bodies().collect::<Vec<_>>()
        })
    };
    for ticks in 0..30 {
        let [plain, resting] = frame(ticks as f32);
        assert_eq!(plain, resting, "tick {ticks}");
    }
    let [plain, resting] = frame(30.0);
    assert_ne!(plain, resting, "loose, its feet go to where they rest");
}

/// Started again to fall, without being let loose, it falls to the bit as one that no drive ever held.
#[test]
fn a_fall_after_a_drive_is_the_fall_of_one_never_driven() {
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    let at = Mat4::from_translation(Vec3::Y * 0.5);
    let fall = |driven: bool| {
        let (pose, mut ragdoll) = humanoid();
        let rest = pose.rest().to_vec();
        if driven {
            ragdoll.start_powered((&rest, &rest, 0.0), &at, &at);
            // Toward a pose past its limits, which open for it.
            let mut bent = rest.clone();
            for local in &mut bent[1..] {
                local.rotation = quat_mul(local.rotation, quat_from_axis_angle(Vec3::X, 0.3));
            }
            for _ in 0..5 {
                ragdoll.drive_toward(&bent, &at);
                ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
            }
        }
        ragdoll.start(&rest, &rest, 0.0, &at);
        ragdoll.throw(Vec3::Z * 2.0, Vec3::X * 3.0);
        let mut locals = rest.clone();
        for _ in 0..90 {
            ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
        }
        ragdoll.write_pose(&mut locals);
        locals.iter().map(|local| (local.translation, local.rotation)).collect::<Vec<_>>()
    };
    let (never, once) = (fall(false), fall(true));
    let off = never.iter().zip(&once).map(|(a, b)| a.0.distance(b.0)).fold(0.0, f32::max);
    assert!(never == once, "its root lies {off} m from where it would");
}
