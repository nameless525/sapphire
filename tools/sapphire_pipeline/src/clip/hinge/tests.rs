//! The rule and its turns on their own; `clip::retarget::tests` holds them on every shipped retarget.

use sapphire_assets::skeleton::{Joint, JointTransform};

use super::*;
use crate::clip::retarget::{HumanMap, RetargetOptions, retarget_reporting};
use crate::clip::{Positions, SampledClip};

/// The bend the rule makes of a source's, for rigs that rest bent by `rests`, in degrees.
fn ruled(source: f32, rests: [f32; 2]) -> f32 {
    let radians = rests.map(f32::to_radians);
    source - (rests[0] - rests[1]) + change(source.to_radians(), radians).unwrap_or(0.0).to_degrees()
}

/// [`ruled`], for a retarget that keeps `gain` of the lower bone's own motion.
fn ruled_with(gain: f32, source: f32, rests: [f32; 2]) -> f32 {
    ruled(gain * source, [gain * rests[0], rests[1]])
}

/// KayKit's rig against the character's, the lancer's and the colossus's: one that joins the line at the
/// source's rest twice, and one that joins it at twice the difference.
const RESTS: [[f32; 2]; 3] = [[12.2, 2.24], [12.2, 4.86], [12.2, 7.04]];

#[test]
fn a_leg_the_source_straightens_comes_out_straight_and_never_bounces() {
    // The character's right leg as `Running_Strafe_Left` swings it off straight, which the turns alone
    // take from 9.7° past straight.
    for (source, wanted) in [(0.2, 0.0), (11.7, 1.77), (23.7, 13.74)] {
        let bend = ruled(source, RESTS[0]);
        assert!((bend - wanted).abs() < 0.01, "{source}: {bend}");
    }
    for rests in RESTS {
        let mut last = ruled(-20.0, rests);
        for step in -1999..=4000 {
            let source = step as f32 * 0.01;
            let bend = ruled(source, rests);
            let moved = bend - last;
            assert!((-1e-4..0.0102).contains(&moved), "{rests:?}, {source}: {moved}");
            assert!(
                bend >= source.min(0.0) - 1e-4 && bend <= source.max(0.0) + 1e-4,
                "{rests:?}, {source}: {bend}"
            );
            last = bend;
        }
    }
    // Where the rests leave room for it, the curve is s² / (4d).
    let bend = ruled(5.0, RESTS[2]);
    assert!((bend - 25.0 / (4.0 * 5.16)).abs() < 1e-3, "{bend}");
}

#[test]
fn the_turns_stand_at_rest_and_where_the_rests_agree_or_the_knee_is_well_bent() {
    for rests in RESTS {
        assert_eq!(change(rests[0].to_radians(), rests.map(f32::to_radians)), None, "{rests:?}");
    }
    for (source, rests) in [(0.0, [0.2, 0.2]), (-0.3, [0.2, 0.2]), (-0.1, [0.1, 0.3]), (0.4, [0.5, 0.3])] {
        assert_eq!(change(source, rests), None, "{source}, {rests:?}");
    }
    assert_eq!(change(0.0, [0.5, 0.25]), Some(0.25));
    assert_eq!(change(-0.1, [0.5, 0.25]), Some(0.25), "a source past straight keeps its own bend");
}

/// A target that rests straight leaves the curve no room: the leg is straight up to the source's rest and
/// the turns' own from there, with nothing divided by the room.
#[test]
fn a_target_that_rests_straight_has_no_curve() {
    for rest in [0.0, 1e-7, -1e-7, -RESTS_STRAIGHT] {
        let rests = [0.2, rest];
        for step in -300..=300 {
            let source = step as f32 * 0.001;
            let bend = source - (rests[0] - rests[1]) + change(source, rests).unwrap_or(0.0);
            assert!(bend.is_finite(), "{rest}, {source}");
            let wanted = if source < 0.0 { source } else { (source - 0.2).max(0.0) };
            assert!((bend - wanted).abs() <= rest.abs() + 1e-6, "{rest}, {source}: {bend}");
        }
    }
}

/// Two legs of a thigh and a shin under a pair of hips 0.2 m apart, each knee resting `degrees` forward,
/// with the feet and toes a rig has.
fn legs(degrees: f32, scale: f32, crossed: bool) -> (Skeleton, HumanMap) {
    use HumanBone::*;
    let half = degrees.to_radians() * 0.5;
    let thigh = Quat::from_rotation_x(-half) * Vec3::new(0.0, -0.4, 0.0) * scale;
    let shin = Quat::from_rotation_x(half) * Vec3::new(0.0, -0.4, 0.0) * scale;
    let mut joints = vec![(None, Vec3::new(0.0, 0.9, 0.0) * scale)];
    for side in [0.1, -0.1] {
        let first = joints.len();
        joints.push((Some(0u16), Vec3::new(side, 0.0, 0.0) * scale));
        joints.push((Some(first as u16), thigh));
        joints.push((Some(first as u16 + 1), shin));
        joints.push((Some(first as u16 + 2), Vec3::new(0.0, -0.05, 0.12) * scale));
    }
    let joints: Vec<Joint> = joints
        .into_iter()
        .enumerate()
        .map(|(index, (parent, offset))| Joint {
            name: format!("joint{index}"),
            parent,
            rest: JointTransform { translation: offset.to_array(), ..JointTransform::IDENTITY },
        })
        .collect();
    let (left, right) = if crossed { (5, 1) } else { (1, 5) };
    let map = HumanMap::from_joints(
        [
            (Hips, 0),
            (LeftUpperLeg, left),
            (LeftLowerLeg, left + 1),
            (LeftFoot, left + 2),
            (LeftToes, left + 3),
            (RightUpperLeg, right),
            (RightLowerLeg, right + 1),
            (RightFoot, right + 2),
            (RightToes, right + 3),
        ]
        .into(),
    );
    (Skeleton::new(&joints), map)
}

/// A leg lifted to its side and turned out, its knee swinging from 40° bent to straight and back.
fn swinging(rest: f32) -> SampledClip {
    let hip = Quat::from_rotation_z(0.4) * Quat::from_rotation_y(0.7) * Quat::from_rotation_x(-0.5);
    let knee =
        (0..=40).map(|tick| Quat::from_rotation_x(((tick as f32 - 20.0).abs() * 2.0 - rest).to_radians()));
    let foot = Quat::from_rotation_x(0.3);
    SampledClip {
        rate: 60,
        ticks: 40,
        rotations: vec![(1, vec![hip; 41]), (2, knee.collect()), (3, vec![foot; 41])],
        ..SampledClip::default()
    }
}

/// Each tick's bend of the left knee, and where its hip and ankle are.
fn left_leg(clip: &SampledClip, rig: Rig<'_>) -> Vec<(f32, Vec3, Vec3)> {
    let limb = Limb::leg(rig, HumanBone::LeftFoot).unwrap();
    let positions = Positions::of(clip, rig.skeleton);
    let turn = |tick: usize| {
        clip.rotations.iter().find(|(joint, _)| *joint == 1).map_or(Quat::IDENTITY, |(_, turns)| turns[tick])
    };
    (0..positions.ticks())
        .map(|tick| {
            let bend = limb.bend(|joint| positions.at(tick, joint), turn(tick)).unwrap().angle().to_degrees();
            (bend, positions.at(tick, limb.upper), positions.at(tick, limb.end))
        })
        .collect()
}

#[test]
fn a_retargeted_knee_keeps_the_rule_its_foot_its_line_and_its_turn() {
    let ((from, from_map), (to, to_map)) = (legs(12.0, 1.0, false), legs(3.0, 1.5, false));
    let (source, target) = (Rig { skeleton: &from, map: &from_map }, Rig { skeleton: &to, map: &to_map });
    let clip = swinging(12.0);
    let (out, reports) = retarget_reporting(&clip, source, target, &RetargetOptions::default()).unwrap();
    // The same turns on a target that rests as the source does are the turns alone.
    let (like, like_map) = legs(12.0, 1.5, false);
    let alike = Rig { skeleton: &like, map: &like_map };
    let (plain, none) = retarget_reporting(&clip, source, alike, &RetargetOptions::default()).unwrap();
    assert_eq!(none, []);

    for ((bend, hip, ankle), (from_bend, ..)) in
        left_leg(&out, target).into_iter().zip(left_leg(&clip, source))
    {
        assert!((bend - ruled(from_bend, [12.0, 3.0])).abs() < 0.05, "{from_bend}: {bend}");
        assert!(ankle.distance(hip) > 0.0);
    }
    let foot = |clip: &SampledClip, tick: usize| {
        [1, 2, 3].iter().fold(Quat::IDENTITY, |turn, joint| {
            let track = clip.rotations.iter().find(|(at, _)| at == joint).unwrap();
            turn * track.1[tick]
        })
    };
    for tick in 0..=40 {
        assert!(foot(&out, tick).angle_between(foot(&plain, tick)) < 1e-3, "tick {tick}: the foot turned");
    }
    let [HingeReport { bone: HumanBone::LeftLowerLeg, outcome: HingeOutcome::Mended { ticks, most, at } }] =
        reports[..]
    else {
        panic!("{reports:?}")
    };
    // Under the source's rest of 12° on ticks 15 to 25, and straight at 20. The right leg stands at its
    // rest, so it isn't touched.
    assert_eq!((ticks, at), (11, 20));
    assert!((most.to_degrees() - 9.0).abs() < 0.01, "{most}");
}

#[test]
fn a_mended_leg_points_where_the_turns_alone_point_it() {
    let (hip, knee) = (Vec3::ZERO, Vec3::new(0.05, -0.4, 0.02));
    let ankle = knee + Vec3::new(0.02, -0.39, 0.09);
    let limb = Limb { upper: 0, lower: 1, end: 2, left: Vec3::X, rest: 0.2 };
    let places = [hip, knee, ankle];
    let turns = [Quat::IDENTITY; 3];
    let before = limb.bend(|joint| places[joint], Quat::IDENTITY).unwrap().angle();
    assert!(before < -0.1, "past straight: {before}");
    let (bone, rests) = (HumanBone::LeftLowerLeg, [0.4, 0.2]);
    let straight = Limb { left: Vec3::X, ..limb };
    let mut hinge =
        Hinge { bone, source: straight, target: limb, gain: 1.0, rests, ticks: 0, most: 0.0, at: 0 };
    let source = [Vec3::ZERO, -Vec3::Y, -2.0 * Vec3::Y];
    let mend = hinge
        .mend(7, (|joint: usize| source[joint], &turns[..]), (|joint: usize| places[joint], &turns[..]))
        .unwrap();
    let moved_knee = mend.swing * knee;
    let moved = moved_knee + mend.swing * (mend.bend * (ankle - knee));
    assert!(moved.normalize().distance(ankle.normalize()) < 1e-6, "{moved}");
    let left = mend.swing * Vec3::X;
    let after = Bend::of(hip, moved_knee, moved, left).unwrap().angle();
    assert!((after - before - 0.2).abs() < 1e-4, "{before} to {after}");
    assert!((hinge.ticks, hinge.at) == (1, 7) && (hinge.most - 0.2).abs() < 1e-6);
}

/// A gain on the shin scales the knee's motion about its rest, so the rule holds for the motion that stays: the
/// knee is straight where the source's is, never turns back on the way, and rests as the target does.
#[test]
fn a_gain_on_the_shin_is_part_of_the_rule() {
    // The character's knee as its walk's 0.75 has it, down a swing to straight.
    let swing = [12.2, 10.0, 8.0, 4.0, 0.0];
    let wanted = [2.24, 0.89, 0.2, 0.0, 0.0];
    for (source, wanted) in swing.into_iter().zip(wanted) {
        let bend = ruled_with(0.75, source, [12.2, 2.24]);
        assert!((bend - wanted).abs() < 0.01, "{source}: {bend}");
    }

    let ((from, from_map), (to, to_map)) = (legs(12.0, 1.0, false), legs(3.0, 1.5, false));
    let (source, target) = (Rig { skeleton: &from, map: &from_map }, Rig { skeleton: &to, map: &to_map });
    let clip = swinging(12.0);
    let retargeted = |gain: f32, adjust: Option<crate::keypose::Turn>| {
        let options = RetargetOptions {
            gain: [(HumanBone::LeftLowerLeg, gain)].into(),
            adjust: adjust.map(|turn| (HumanBone::LeftLowerLeg, turn)).into_iter().collect(),
            ..RetargetOptions::default()
        };
        retarget_reporting(&clip, source, target, &options).unwrap()
    };
    for gain in [0.0, 0.25, 0.3, 0.5, 0.75, 1.0, 1.25, 1.5] {
        let (out, _) = retargeted(gain, None);
        let bends: Vec<f32> = left_leg(&out, target).into_iter().map(|(bend, ..)| bend).collect();
        for (tick, (&bend, (from, ..))) in bends.iter().zip(left_leg(&clip, source)).enumerate() {
            let wanted = ruled_with(gain, from, [12.0, 3.0]);
            assert!((bend - wanted).abs() < 0.05, "gain {gain}, tick {tick}: {from} to {bend}, not {wanted}");
        }
        // Down to straight at tick 20 and up again, with no turning back on either side.
        assert!(bends[..=20].windows(2).all(|pair| pair[1] <= pair[0] + 0.01), "gain {gain}: {bends:?}");
        assert!(bends[20..].windows(2).all(|pair| pair[1] >= pair[0] - 0.01), "gain {gain}: {bends:?}");
        if gain >= 0.5 {
            assert!(bends[20].abs() < 0.05, "gain {gain}: {} where the source is straight", bends[20]);
        }
        // An adjustment adds what it adds without the rule.
        let turn = crate::keypose::Turn { x: 5.0, ..Default::default() };
        let (turned, _) = retargeted(gain, Some(turn));
        for (tick, ((more, ..), bend)) in left_leg(&turned, target).into_iter().zip(&bends).enumerate() {
            assert!((more - bend - 5.0).abs() < 0.05, "gain {gain}, tick {tick}: {bend} to {more}");
        }
    }
}

/// Hips swapped in a map, or a leg made to bend backward: forward isn't known, so the turns stand.
#[test]
fn a_leg_that_rests_bent_backward_is_left_alone_and_said_so() {
    let (from, from_map) = legs(12.0, 1.0, false);
    let source = Rig { skeleton: &from, map: &from_map };
    for (degrees, crossed) in [(3.0, true), (-20.0, false)] {
        let (to, to_map) = legs(degrees, 1.0, crossed);
        let target = Rig { skeleton: &to, map: &to_map };
        let clip = swinging(12.0);
        let (_, reports) = retarget_reporting(&clip, source, target, &RetargetOptions::default()).unwrap();
        assert_eq!(reports.len(), 2, "{reports:?}");
        for report in reports {
            let HingeOutcome::RestsBackward(by) = report.outcome else { panic!("{report}") };
            assert!((by.to_degrees() - degrees.abs()).abs() < 0.01, "{report}");
        }
    }
}

/// Two arms held out along X, each elbow resting `degrees` toward the front.
fn arms(degrees: f32) -> (Skeleton, HumanMap) {
    use HumanBone::*;
    let mut joints = vec![(None, Vec3::Y)];
    for side in [1.0f32, -1.0] {
        let fore = Quat::from_rotation_y(-side * degrees.to_radians()) * Vec3::new(side * 0.25, 0.0, 0.0);
        let first = joints.len() as u16;
        joints.push((Some(0u16), Vec3::new(side * 0.15, 0.4, 0.0)));
        joints.push((Some(first), Vec3::new(side * 0.3, 0.0, 0.0)));
        joints.push((Some(first + 1), fore));
    }
    let joints: Vec<Joint> = joints
        .into_iter()
        .enumerate()
        .map(|(index, (parent, offset))| Joint {
            name: format!("joint{index}"),
            parent,
            rest: JointTransform { translation: offset.to_array(), ..JointTransform::IDENTITY },
        })
        .collect();
    let map = HumanMap::from_joints(
        [
            (Hips, 0),
            (LeftUpperArm, 1),
            (LeftLowerArm, 2),
            (LeftHand, 3),
            (RightUpperArm, 4),
            (RightLowerArm, 5),
            (RightHand, 6),
        ]
        .into(),
    );
    (Skeleton::new(&joints), map)
}

/// An elbow bends the hand to the front on both sides, however the upper arm has turned, and is kept
/// from bending past straight as a knee is, its hand on its line from the shoulder.
#[test]
fn an_elbow_keeps_the_rule_on_both_sides() {
    let ((from, from_map), (to, to_map)) = (arms(6.0), arms(0.0));
    let (source, target) = (Rig { skeleton: &from, map: &from_map }, Rig { skeleton: &to, map: &to_map });
    for (hand, side) in [(HumanBone::LeftHand, 1.0f32), (HumanBone::RightHand, -1.0)] {
        let limb = Limb::arm(source, hand).unwrap();
        let shoulder = Quat::from_rotation_z(-side * 1.2) * Quat::from_rotation_x(0.8);
        // From 40° bent to straight and back.
        let elbow = (0..=40)
            .map(|tick| Quat::from_rotation_y(-side * ((tick as f32 - 20.0).abs() * 2.0 - 6.0).to_radians()));
        let clip = SampledClip {
            rate: 60,
            ticks: 40,
            rotations: vec![(limb.upper as u16, vec![shoulder; 41]), (limb.lower as u16, elbow.collect())],
            ..SampledClip::default()
        };
        let options = RetargetOptions { scale: Some(1.0), ground: false, ..RetargetOptions::default() };
        let (out, reports) = retarget_reporting(&clip, source, target, &options).unwrap();
        let bend = |clip: &SampledClip, rig: Rig<'_>, tick: usize| {
            let limb = Limb::arm(rig, hand).unwrap();
            let positions = Positions::of(clip, rig.skeleton);
            let turns = clip.rotations.iter().find(|(joint, _)| usize::from(*joint) == limb.upper).unwrap();
            limb.bend(|joint| positions.at(tick, joint), turns.1[tick]).unwrap().angle().to_degrees()
        };
        for tick in 0..=40 {
            let (from, to) = (bend(&clip, source, tick), bend(&out, target, tick));
            assert!((from - (tick as f32 - 20.0).abs() * 2.0).abs() < 0.05, "{hand:?}, {tick}: {from}");
            assert!((to - ruled(from, [6.0, 0.0])).abs() < 0.05, "{hand:?}, {tick}: {from} to {to}");
        }
        let [HingeReport { outcome: HingeOutcome::Mended { ticks, most, at }, .. }] = reports[..] else {
            panic!("{reports:?}")
        };
        assert_eq!((ticks, at), (5, 20));
        assert!((most.to_degrees() - 6.0).abs() < 0.01, "{most}");
    }
}

/// Rests a tenth of a degree apart are a modeler's rounding, no reason to turn a limb.
#[test]
fn rests_that_all_but_agree_leave_the_turns_alone() {
    let ((from, from_map), (to, to_map)) = (legs(3.1, 1.0, false), legs(3.0, 1.0, false));
    let (source, target) = (Rig { skeleton: &from, map: &from_map }, Rig { skeleton: &to, map: &to_map });
    let (_, reports) =
        retarget_reporting(&swinging(3.1), source, target, &RetargetOptions::default()).unwrap();
    assert_eq!(reports, []);
}
