//! The pass's pieces on their own; `clip::retarget::tests` holds it on every shipped retarget.

use super::*;

#[test]
fn runs_are_each_stretch_of_planted_ticks() {
    let planted = [true, true, false, false, true, false, true];
    assert_eq!(runs(&planted), [(0, 1), (4, 4), (6, 6)]);
    assert_eq!(run_ends(&planted), [1, 1, 0, 0, 4, 0, 6]);
    assert!(runs(&[false; 3]).is_empty());
}

#[test]
fn a_correction_fades_eased_to_nothing_over_its_span() {
    assert_eq!(fade(0, 6), 1.0);
    assert_eq!(fade(3, 6), 0.5);
    assert_eq!(fade(6, 6), 0.0);
    assert_eq!(fade(9, 6), 0.0);
    assert!(fade(1, 6) > 0.9 && fade(5, 6) < 0.1, "eased at both ends");
}

/// A leg bent forward, its hip at 1 m: the ankle lands where it's sent, the thigh and shin keep their
/// lengths, and the knee stays forward of the line from hip to ankle.
#[test]
fn the_solve_puts_the_ankle_where_its_sent_and_keeps_the_leg_its_length() {
    let (hip, knee, ankle) = (Vec3::new(0.1, 1.0, 0.0), Vec3::new(0.1, 0.5, 0.1), Vec3::new(0.1, 0.0, 0.0));
    let lateral = Vec3::X;
    for wanted in [Vec3::new(0.1, 0.0, 0.05), Vec3::new(0.08, 0.02, -0.04), Vec3::new(0.15, 0.0, 0.0)] {
        let (swing, bend) = solve(hip, knee, ankle, wanted, lateral).unwrap();
        let moved_knee = hip + det::quat_rotate(swing, knee - hip);
        let moved_ankle = moved_knee + det::quat_rotate(det::quat_mul(swing, bend), ankle - knee);
        assert!(moved_ankle.distance(wanted) < 1e-5, "{wanted}: {moved_ankle}");
        assert!((moved_knee.distance(hip) - knee.distance(hip)).abs() < 1e-5);
        assert!((moved_ankle.distance(moved_knee) - ankle.distance(knee)).abs() < 1e-5);
        assert!(moved_knee.z > (hip.z + moved_ankle.z) * 0.5, "{wanted}: the knee bends back");
    }
}

#[test]
fn straight_and_folded_legs_reach_the_requested_span() {
    for knee in [-Vec3::Y, Vec3::new(0.6, -0.8, 0.0), Vec3::X] {
        let wanted = 1.5 * knee;
        let (swing, bend) = solve(Vec3::ZERO, knee, 2.0 * knee, wanted, Vec3::X).unwrap();
        let moved = swing * knee + (swing * bend) * knee;
        assert!(moved.distance(wanted) < 1e-5, "{knee}: {moved}");
    }
    for distance in [0.01, 0.00001] {
        let wanted = distance * Vec3::Z;
        let (swing, bend) = solve(Vec3::ZERO, -Vec3::Y, Vec3::ZERO, wanted, Vec3::X).unwrap();
        let moved = swing * -Vec3::Y + (swing * bend) * Vec3::Y;
        assert!(moved.distance(wanted) < 1e-6, "{distance}: {moved}");
    }
}

#[test]
fn a_planted_leg_holds_its_height_even_without_a_parent_above_the_thigh() {
    use crate::clip::retarget::HumanMap;
    use HumanBone::{LeftFoot, LeftLowerLeg, LeftUpperLeg, RightUpperLeg};
    use sapphire_assets::skeleton::{Joint, JointTransform};

    let run = |parent, thigh: Vec3| {
        let left = Vec3::X * 0.1;
        let joints =
            [(None, Vec3::ZERO), (parent, left), (Some(1), thigh), (Some(2), thigh), (Some(0), -left)];
        let joints: Vec<_> = joints
            .into_iter()
            .enumerate()
            .map(|(index, (parent, offset))| Joint {
                name: format!("joint{index}"),
                parent,
                rest: JointTransform { translation: offset.to_array(), ..JointTransform::IDENTITY },
            })
            .collect();
        let skeleton = Skeleton::new(&joints);
        let map = HumanMap::from_joints(
            [(LeftUpperLeg, 1), (LeftLowerLeg, 2), (LeftFoot, 3), (RightUpperLeg, 4)].into(),
        );
        // One planted interval with 2 cm of drift in its middle.
        let positions =
            (0..=20).map(|i| left + Vec3::X * 0.02 * ((i as f32 - 7.0) / 5.0).clamp(0.0, 1.0)).collect();
        let mut motion =
            SampledClip { rate: 60, ticks: 20, translations: vec![(1, positions)], ..SampledClip::default() };
        let before = Positions::of(&motion, &skeleton).at(0, 3);
        lock_feet(&mut motion, Rig { skeleton: &skeleton, map: &map }, &ContactSettings::default());
        Positions::of(&motion, &skeleton).at(20, 3) - before
    };
    for thigh in [Vec3::new(0.6, -0.8, 0.0), Vec3::X] {
        let difference = run(Some(0), thigh);
        assert!(difference.length() < 1e-5, "{thigh}: {difference}");
        assert_eq!(run(None, thigh), difference);
    }
}

/// A straight leg sent closer bends its knee forward, by the body's axis; one sent past its reach stops
/// short, at [`STRAIGHT`] of its length.
#[test]
fn a_straight_leg_bends_forward_and_reaches_no_further_than_it_can() {
    let (hip, knee, ankle) = (Vec3::new(0.1, 1.0, 0.0), Vec3::new(0.1, 0.5, 0.0), Vec3::new(0.1, 0.0, 0.0));
    // The character's left is +X: from the right hip to the left one.
    let lateral = Vec3::X;
    let (swing, bend) = solve(hip, knee, ankle, Vec3::new(0.1, 0.05, 0.0), lateral).unwrap();
    let moved_knee = hip + det::quat_rotate(swing, knee - hip);
    assert!(moved_knee.z > 0.05, "the knee comes forward: {moved_knee}");
    let _ = bend;

    let bent = Vec3::new(0.1, 0.5, 0.1);
    let (swing, bend) = solve(hip, bent, ankle, Vec3::new(0.1, -0.5, 0.0), lateral).unwrap();
    let moved_knee = hip + det::quat_rotate(swing, bent - hip);
    let moved_ankle = moved_knee + det::quat_rotate(det::quat_mul(swing, bend), ankle - bent);
    let length = bent.distance(hip) + ankle.distance(bent);
    assert!((moved_ankle.distance(hip) - length * STRAIGHT).abs() < 1e-4, "{moved_ankle}");
    assert!(moved_knee.z > 0.0, "still bent forward");
}
