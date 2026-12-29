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
        let (swing, bend) = solve(hip, knee, ankle, wanted, lateral, false).unwrap();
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
        let (swing, bend) = solve(Vec3::ZERO, knee, 2.0 * knee, wanted, Vec3::X, false).unwrap();
        let moved = swing * knee + (swing * bend) * knee;
        assert!(moved.distance(wanted) < 1e-5, "{knee}: {moved}");
    }
    for distance in [0.01, 0.00001] {
        let wanted = distance * Vec3::Z;
        let (swing, bend) = solve(Vec3::ZERO, -Vec3::Y, Vec3::ZERO, wanted, Vec3::X, false).unwrap();
        let moved = swing * -Vec3::Y + (swing * bend) * Vec3::Y;
        assert!(moved.distance(wanted) < 1e-6, "{distance}: {moved}");
    }
}

#[test]
fn a_planted_leg_holds_its_height_even_without_a_parent_above_the_thigh() {
    use crate::clip::retarget::HumanMap;
    use sapphire_assets::rig::HumanBone::{LeftFoot, LeftLowerLeg, LeftUpperLeg, RightUpperLeg};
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
    let (swing, bend) = solve(hip, knee, ankle, Vec3::new(0.1, 0.05, 0.0), lateral, false).unwrap();
    let moved_knee = hip + det::quat_rotate(swing, knee - hip);
    assert!(moved_knee.z > 0.05, "the knee comes forward: {moved_knee}");
    let _ = bend;

    let bent = Vec3::new(0.1, 0.5, 0.1);
    let (swing, bend) = solve(hip, bent, ankle, Vec3::new(0.1, -0.5, 0.0), lateral, false).unwrap();
    let moved_knee = hip + det::quat_rotate(swing, bent - hip);
    let moved_ankle = moved_knee + det::quat_rotate(det::quat_mul(swing, bend), ankle - bent);
    let length = bent.distance(hip) + ankle.distance(bent);
    assert!((moved_ankle.distance(hip) - length * STRAIGHT).abs() < 1e-4, "{moved_ankle}");
    assert!(moved_knee.z > 0.0, "still bent forward");
}

/// Where `solve` takes the knee and the ankle of a leg hanging from the origin, sent to `wanted`.
fn solved(knee: Vec3, ankle: Vec3, wanted: Vec3, left: Vec3) -> (Vec3, Vec3) {
    let (swing, bend) = solve(Vec3::ZERO, knee, ankle, wanted, left, false).unwrap();
    let moved_knee = det::quat_rotate(swing, knee);
    (moved_knee, moved_knee + det::quat_rotate(det::quat_mul(swing, bend), ankle - knee))
}

/// A leg of half-meter bones with its knee bent `degrees` forward about `left`, and out to the side by
/// `aside` degrees.
fn leg_bent(degrees: f32, aside: f32) -> (Vec3, Vec3) {
    let shin =
        Quat::from_rotation_z(aside.to_radians()) * Quat::from_rotation_x(degrees.to_radians()) * -Vec3::Y;
    (-0.5 * Vec3::Y, -0.5 * Vec3::Y + 0.5 * shin)
}

/// A knee a little past straight folds forward once it has folded through straight, with its ankle near
/// where it's sent on the way there.
#[test]
fn a_knee_past_straight_folds_forward() {
    for degrees in [-0.01, -1.0, -3.0, -9.0] {
        let (knee, ankle) = leg_bent(degrees, 0.0);
        // At three times what it was past straight it's bent forward by all that was asked.
        let through = (1.5 * degrees).to_radians().cos() / (0.5 * degrees).to_radians().cos();
        for share in [through - 1e-4, 0.9, 0.6] {
            let wanted = ankle * share;
            let (moved_knee, moved_ankle) = solved(knee, ankle, wanted, Vec3::X);
            assert!(moved_ankle.distance(wanted) < 1e-4, "{degrees}, {share}: {moved_ankle}");
            let ahead = (moved_knee - 0.5 * moved_ankle).z;
            assert!(ahead > 0.0, "{degrees}, {share}: the knee is {ahead} ahead");
        }
        // On that way it's short by the leg's length times three eighths of the square of what it was past
        // straight, at most: at twice that.
        let most = 0.375 * degrees.to_radians().powi(2) * 1.01 + 1e-6;
        for step in 0..50 {
            let wanted = ankle * (1.0 - (1.0 - through) * step as f32 / 50.0);
            let (_, moved_ankle) = solved(knee, ankle, wanted, Vec3::X);
            let short = moved_ankle.distance(wanted);
            assert!(short < most, "{degrees}, {step}: {short}");
        }
    }
    // Further back than that, a source means it.
    let (knee, ankle) = leg_bent(-30.0, 0.0);
    let (moved_knee, moved_ankle) = solved(knee, ankle, 0.8 * ankle, Vec3::X);
    assert!((moved_knee - 0.5 * moved_ankle).z < -0.2, "{moved_knee}");
}

/// Forward is the thigh's: a leg splayed to the side or turned out by its hip bends where it faces.
#[test]
fn a_splayed_or_turned_out_leg_bends_where_its_thigh_faces() {
    for turn in [
        Quat::from_rotation_z(1.2),
        Quat::from_rotation_y(1.5),
        Quat::from_rotation_z(0.8) * Quat::from_rotation_y(1.2),
    ] {
        let (knee, ankle) = leg_bent(-3.0, 0.0);
        let (knee, ankle) = (turn * knee, turn * ankle);
        let (moved_knee, moved_ankle) = solved(knee, ankle, 0.8 * ankle, turn * Vec3::X);
        let ahead = (moved_knee - 0.5 * moved_ankle).dot(turn * Vec3::Z);
        assert!(ahead > 0.2, "{turn}: {ahead}");
    }
}

/// A leg that leans a little aside passes through straight as the foot lock folds it: its knee neither
/// flips back nor jumps aside.
#[test]
fn a_leg_passing_straight_keeps_its_knee_on_one_path() {
    let mut last: Option<Vec3> = None;
    for step in -90..=100 {
        let (knee, ankle) = leg_bent(step as f32 * 0.1, 0.5);
        let (moved_knee, _) = solved(knee, ankle, 0.9 * ankle, Vec3::X);
        assert!(moved_knee.z > 0.15, "{step}: {moved_knee}");
        if let Some(last) = last {
            assert!(moved_knee.distance(last) < 0.005, "{step}: from {last} to {moved_knee}");
        }
        last = Some(moved_knee);
    }
}

/// However a leg bends or leans, holding its foot where it is leaves it as it was, and moving the foot a
/// little moves the knee a little.
#[test]
#[allow(clippy::print_stdout, reason = "how near it comes, with --nocapture")]
fn a_correction_of_nothing_changes_nothing_and_a_small_one_little() {
    let mut nothing = 0.0f32;
    for lean in [-5.0, -1.0, -0.1, 0.0, 0.1, 1.0, 5.0] {
        for step in -200..=200 {
            let degrees = step as f32 * 0.1;
            let (knee, ankle) = leg_bent(degrees, lean);
            let (moved_knee, moved_ankle) = solved(knee, ankle, ankle, Vec3::X);
            nothing = nothing.max(moved_knee.distance(knee)).max(moved_ankle.distance(ankle));
        }
    }
    println!("nothing: {nothing}");
    // A micrometer or two is an arc cosine's rounding, on a leg bent just enough for its own plane.
    assert!(nothing < 3e-6, "{nothing}");
    for by in [1e-6f32, 1e-5, 1e-4] {
        // A straight leg 1 m long has its knee move by the root of half of what it's shortened by. One that
        // folds through straight on its way moves it by the root of twice that, at most.
        let most = by.sqrt() * 1.01;
        let mut moved = 0.0f32;
        for lean in [-5.0, -1.0, -0.1, 0.0, 0.1, 1.0, 5.0] {
            for step in -200..=200 {
                let degrees = step as f32 * 0.1;
                let (knee, ankle) = leg_bent(degrees, lean);
                for way in [Vec3::X, -Vec3::Y, Vec3::Y, Vec3::Z] {
                    let (moved_knee, _) = solved(knee, ankle, ankle + by * way, Vec3::X);
                    let by_now = moved_knee.distance(knee);
                    assert!(by_now < most, "{degrees} leaning {lean}, {by} along {way}: {by_now}");
                    moved = moved.max(by_now);
                }
            }
        }
        println!("{by}: {moved}");
    }
}

/// A leg built to bend backward, 6° at rest: nothing it does near straight has its knee come forward, as its foot
/// is lifted or held, where a leg that rests forward has its own fold through straight.
#[test]
fn a_leg_built_to_bend_backward_folds_backward() {
    use crate::clip::retarget::HumanMap;
    use sapphire_assets::rig::HumanBone::{LeftFoot, LeftLowerLeg, LeftUpperLeg, RightUpperLeg};
    use sapphire_assets::skeleton::{Joint, JointTransform};

    let (thigh, shin) = (-0.4 * Vec3::Y, Quat::from_rotation_x(-6f32.to_radians()) * (-0.4 * Vec3::Y));
    let hip = Vec3::X * 0.1;
    let joints = [(None, Vec3::Y), (Some(0), hip), (Some(1), thigh), (Some(2), shin), (Some(0), -hip)];
    let joints = joints.into_iter().enumerate().map(|(index, (parent, offset))| Joint {
        name: format!("joint{index}"),
        parent,
        rest: JointTransform { translation: offset.to_array(), ..JointTransform::IDENTITY },
    });
    let skeleton = Skeleton::new(&joints.collect::<Vec<_>>());
    let map = HumanMap::from_joints(
        [(LeftUpperLeg, 1), (LeftLowerLeg, 2), (LeftFoot, 3), (RightUpperLeg, 4)].into(),
    );
    let rig = Rig { skeleton: &skeleton, map: &map };
    let leg = Limb::leg(rig, LeftFoot).unwrap();
    assert!(leg.rests_backward());

    // Sent up by 2 cm from 20° back to dead straight, the knee stays behind and follows on without a jump.
    let mut last: Option<f32> = None;
    for step in 0..=200 {
        let (knee, ankle) = leg_bent(-0.1 * (200 - step) as f32, 0.0);
        let wanted = ankle + 0.02 * Vec3::Y;
        let (swing, bend) = solve(Vec3::ZERO, knee, ankle, wanted, Vec3::X, leg.rests_backward()).unwrap();
        let moved_knee = swing * knee;
        let moved_ankle = moved_knee + swing * (bend * (ankle - knee));
        assert!(moved_ankle.distance(wanted) < 1e-5, "{step}: {moved_ankle}");
        let ahead = (moved_knee - 0.5 * moved_ankle).z;
        assert!(ahead < -0.09, "{step}: {ahead}");
        assert!(last.is_none_or(|last| (ahead - last).abs() < 0.001), "{step}: {last:?} to {ahead}");
        last = Some(ahead);
    }

    // And the lock itself, which finds that out from the rig: a leg 3° back and leaning ahead, whose hip drifts
    // 2 cm over a foot it holds.
    let (lean, knee) = (Quat::from_rotation_x(-0.17), Quat::from_rotation_x(3f32.to_radians()));
    let drift = |tick: i32| hip + Vec3::Z * 0.02 * ((tick as f32 - 7.0) / 5.0).clamp(0.0, 1.0);
    let mut clip = SampledClip {
        rate: 60,
        ticks: 20,
        rotations: vec![(1, vec![lean; 21]), (2, vec![knee; 21])],
        translations: vec![(1, (0..=20).map(drift).collect())],
        ..SampledClip::default()
    };
    let before = Positions::of(&clip, &skeleton);
    lock_feet(&mut clip, rig, &ContactSettings::default());
    let after = Positions::of(&clip, &skeleton);
    let ahead = |positions: &Positions, tick: usize| {
        let [hip, knee, ankle] = [1, 2, 3].map(|joint| positions.at(tick, joint));
        (knee - (hip + ankle) * 0.5).z
    };
    let mut folded = 0.0f32;
    for tick in 0..=20 {
        let (was, now) = (ahead(&before, tick), ahead(&after, tick));
        assert!(now < 0.0, "tick {tick}: from {was} to {now}");
        folded = folded.min(now - was);
    }
    assert!(folded < -0.02, "the lock folds the leg to hold its foot: {folded}");
}
