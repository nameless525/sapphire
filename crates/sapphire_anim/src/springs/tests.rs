use crate::CharacterMotion;
use sapphire_assets::rig::{
    CharacterRig, Collider as RigCollider, ColliderGroup, ColliderShape, Spring, SpringJoint, SpringTip,
};
use sapphire_assets::skeleton::{Joint, JointTransform, Skeleton};

use super::*;

mod others;

const STRAND: [u16; 5] = [3, 4, 5, 6, 7];
const ARM: usize = 8;
const TIP: usize = 7;

fn joint(name: &str, parent: Option<u16>, translation: [f32; 3]) -> Joint {
    Joint { name: name.to_owned(), parent, rest: JointTransform { translation, ..JointTransform::IDENTITY } }
}

/// A root, a chest, a head with a strand 40 cm long hanging down its back, and an arm beside the chest.
fn joints() -> Vec<Joint> {
    vec![
        joint("root", None, [0.0; 3]),
        joint("chest", Some(0), [0.0, 1.0, 0.0]),
        joint("head", Some(1), [0.0, 0.4, 0.0]),
        joint("strand 1", Some(2), [0.0, 0.0, -0.1]),
        joint("strand 2", Some(3), [0.0, -0.1, 0.0]),
        joint("strand 3", Some(4), [0.0, -0.1, 0.0]),
        joint("strand 4", Some(5), [0.0, -0.1, 0.0]),
        joint("strand end", Some(6), [0.0, -0.1, 0.0]),
        joint("arm", Some(1), [0.3, 0.0, 0.0]),
    ]
}

fn spring_joint(joint: u16, stiffness: f32, drag: f32, gravity: f32) -> SpringJoint {
    SpringJoint {
        joint,
        hit_radius: 0.01,
        stiffness,
        gravity_power: gravity,
        gravity_dir: [0.0, -1.0, 0.0],
        drag_force: drag,
    }
}

fn strand(stiffness: f32, drag: f32, gravity: f32) -> Spring {
    Spring {
        name: "strand".into(),
        joints: STRAND.iter().map(|&joint| spring_joint(joint, stiffness, drag, gravity)).collect(),
        tip: SpringTip::Joint,
        collider_groups: Vec::new(),
        center: None,
    }
}

fn rig(springs: Vec<Spring>) -> CharacterRig {
    CharacterRig { joint_count: joints().len() as u32, springs, ..CharacterRig::default() }
}

/// The hair the character ships with, near enough.
fn hair() -> CharacterRig {
    rig(vec![strand(0.5, 0.4, 0.1)])
}

/// What the animation does over time.
type Motion = fn(f64) -> Posed;

/// What a test's motion makes of a tick.
#[derive(Clone, Copy, Debug)]
struct Posed {
    root: Vec3,
    /// How the whole character is turned.
    turn: Quat,
    chest: Quat,
    head: Quat,
    /// Where the arm is on the chest.
    arm: Vec3,
}

impl Default for Posed {
    fn default() -> Self {
        Self {
            root: Vec3::ZERO,
            turn: Quat::IDENTITY,
            chest: Quat::IDENTITY,
            head: Quat::IDENTITY,
            arm: Vec3::new(0.3, 0.0, 0.0),
        }
    }
}

fn still(_: f64) -> Posed {
    Posed::default()
}

/// Swaying and turning from a standstill, at about a walk's pace.
fn sway(ticks: f64) -> Posed {
    let seconds = ticks as f32 / 60.0;
    let wave = |hz: f32| (seconds * hz * core::f32::consts::TAU).sin();
    let ease = |hz: f32| 1.0 - (seconds * hz * core::f32::consts::TAU).cos();
    Posed {
        root: Vec3::new(ease(0.7) * 0.25, 0.0, ease(0.35) * 0.3),
        chest: Quat::from_rotation_y(wave(1.1) * 0.5),
        head: Quat::from_rotation_x(wave(1.7) * 0.2),
        ..Posed::default()
    }
}

/// A strike, as fast as the character's own: still, then a lunge of 35 cm and a turn of the body by a
/// third of a radian over 6 ticks, then still.
fn strike(ticks: f64) -> Posed {
    let u = ((ticks as f32 - 30.0) / 6.0).clamp(0.0, 1.0);
    let eased = u * u * (3.0 - 2.0 * u);
    Posed {
        root: Vec3::new(0.0, 0.0, eased * 0.35),
        chest: Quat::from_rotation_y(eased * 0.6),
        head: Quat::from_rotation_y(eased * -0.2),
        ..Posed::default()
    }
}

/// A character and its springs, driven as a frame drives them.
struct Character {
    pose: CharacterPose,
    springs: SpringBones,
    world: Affine3A,
}

impl Character {
    fn new(rig: &CharacterRig, substeps: Substeps) -> Self {
        Self::with_joints(rig, &joints(), substeps)
    }

    fn with_joints(rig: &CharacterRig, joints: &[Joint], substeps: Substeps) -> Self {
        let bytes = rig.to_cooked().expect("cooked");
        let rig = CharacterRig::read(&bytes).expect("a valid rig");
        let skeleton_bytes = Skeleton::new(joints).to_cooked().expect("cooked");
        let skeleton = Skeleton::read(&skeleton_bytes).expect("a valid skeleton");
        let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
        let mut springs = SpringBones::new(rig, &pose).expect("it has springs");
        springs.set_substeps(substeps);
        // VRM's own, and the most these tests can ask of them.
        springs.set_tuning(SpringTuning::VRM);
        Self { pose, springs, world: Affine3A::IDENTITY }
    }

    fn set_pose(&mut self, posed: Posed) {
        self.pose.reset();
        let locals = self.pose.locals_mut();
        locals[1].rotation = posed.chest;
        locals[2].rotation = posed.head;
        locals[ARM].translation = posed.arm;
        self.pose.finish();
        self.world = Affine3A::from_rotation_translation(posed.turn, posed.root);
    }

    /// A frame at `ticks` of `motion`, with its pose evaluated.
    fn frame(&mut self, motion: Motion, ticks: f64) -> SpringWork {
        self.set_pose(motion(ticks));
        let frame = self.frame_at(ticks, true, true);
        self.springs.update(&mut self.pose, &frame)
    }

    fn frame_at(&self, ticks: f64, pose_moved: bool, active: bool) -> SpringFrame {
        SpringFrame { world_from_model: self.world, ticks, pose_moved, active, wind: Vec3::ZERO }
    }

    /// Where `joint` is in the world.
    fn world_of(&self, joint: usize) -> Vec3 {
        self.world.transform_point3(Vec3::from(self.pose.model()[joint].translation))
    }

    /// Where `joint` would be at its parent's place with the chain as the pose has it, in the world:
    /// the strand hanging straight from wherever the head is.
    fn posed_tip(&self) -> Vec3 {
        let head = self.pose.model()[2];
        self.world.transform_point3(head.transform_point3(Vec3::new(0.0, -0.4, -0.1)))
    }

    /// Every output, as bits.
    fn bits(&self) -> Vec<u32> {
        let mut bits = Vec::new();
        for local in self.pose.locals() {
            bits.extend(local.rotation.to_array().map(f32::to_bits));
        }
        for model in self.pose.model() {
            bits.extend(model.to_cols_array().map(f32::to_bits));
        }
        bits
    }
}

/// `motion` for `seconds` at `hz`, from a start everyone shares: the tip's place in the world at every
/// 30th of a second, which every rate here draws.
fn tip_path(rig: &CharacterRig, substeps: Substeps, hz: u32, motion: Motion, seconds: u32) -> Vec<Vec3> {
    let mut character = Character::new(rig, substeps);
    let mut path = Vec::new();
    for frame in 0..=seconds * hz {
        let ticks = f64::from(frame) * 60.0 / f64::from(hz);
        character.frame(motion, ticks);
        if frame % (hz / 30) == 0 {
            path.push(character.world_of(TIP));
        }
    }
    path
}

fn furthest_apart(a: &[Vec3], b: &[Vec3]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max)
}

/// The promise the module docs make: the frame rate doesn't change the result, beyond the coarser
/// path a chain's root takes between bigger frames. For a 40 cm strand, at each sub-step count that
/// ships, the tip stays within these of where the 120 Hz run has it, at every 30th of a second.
#[test]
fn springs_at_30_60_and_120_hz() {
    // A swaying walk: 2.5 mm at 30 Hz, 1 mm at 60 Hz. A strike: 25 mm at 30 Hz, 8 mm at 60 Hz, where a
    // lunge of 35 cm in 6 ticks is only 4 frames at 30 Hz.
    let tolerances: [(Motion, f32, f32); 2] = [(sway, 0.0025, 0.001), (strike, 0.025, 0.008)];
    for (motion, at_30, at_60) in tolerances {
        for substeps in [Substeps::One, Substeps::Two] {
            let reference = tip_path(&hair(), substeps, 120, motion, 3);
            let a = furthest_apart(&tip_path(&hair(), substeps, 30, motion, 3), &reference);
            let b = furthest_apart(&tip_path(&hair(), substeps, 60, motion, 3), &reference);
            assert!(a <= at_30, "{substeps:?}: 30 Hz is {a} m from 120 Hz");
            assert!(b <= at_60, "{substeps:?}: 60 Hz is {b} m from 120 Hz");
        }
    }
}

/// Somebody else moves the body under a pose that the springs have written, and the animation gives nothing. The hair
/// hangs as if the animation had moved it there, and isn't bent further by where it was drawn.
#[test]
fn a_body_moved_under_the_springs_is_read_again() {
    let sways_on = |ticks: f64| Posed { chest: sway(ticks).chest, ..sway(60.0) };
    let [mut evaluated, mut moved] = [(); 2].map(|()| Character::new(&hair(), Substeps::Two));
    for character in [&mut evaluated, &mut moved] {
        (0..=60).for_each(|tick| _ = character.frame(sway, f64::from(tick)));
    }
    for tick in 61..=150 {
        let ticks = f64::from(tick);
        evaluated.frame(sways_on, ticks);
        moved.pose.locals_mut()[1].rotation = sways_on(ticks).chest;
        moved.pose.finish();
        moved.springs.read_again();
        let frame = moved.frame_at(ticks, false, true);
        moved.springs.update(&mut moved.pose, &frame);
        let apart = evaluated.world_of(TIP).distance(moved.world_of(TIP));
        assert!(apart < 1e-5, "{apart} m apart at {tick}");
    }
}

/// How a test's character is driven a frame: leading, or taking a turn every `n`th frame and waiting
/// between.
#[derive(Clone, Copy, Debug)]
enum Turns {
    Lead,
    Every(u32),
}

/// `motion` for `seconds` at `hz` with `turns` and `tuning`: the solver's tails, in the world, at every
/// fifth of a second (every 12 ticks), when every rotation here has just stepped.
fn turns_path_tuned(
    rig: &CharacterRig,
    substeps: Substeps,
    tuning: SpringTuning,
    hz: u32,
    turns: Turns,
    motion: Motion,
    seconds: u32,
) -> Vec<Vec3> {
    let mut character = Character::new(rig, substeps);
    character.springs.set_tuning(tuning);
    let mut tails = Vec::new();
    for frame in 0..=seconds * hz {
        character.springs.set_pace(match turns {
            Turns::Lead => SpringPace::Lead,
            Turns::Every(n) if frame.is_multiple_of(n) => SpringPace::Step,
            Turns::Every(_) => SpringPace::Wait,
        });
        let ticks = f64::from(frame) * 60.0 / f64::from(hz);
        character.frame(motion, ticks);
        if (frame * 60) % (hz * 12) == 0 {
            tails.extend(character.springs.tails().map(|tail| tail.position));
        }
    }
    tails
}

/// The promise kept for a character taking turns (M5 C2): one step over the time it waited, stable and
/// near the path every frame's sub-steps take. At 60 Hz, a turn every 2nd, 3rd and 4th frame steps at
/// 30, 20 and 15 Hz. At each sub-step count that ships, the solver's tails stay within these of where the
/// 120 Hz lead has them, at every fifth of a second, with the shipped tuning and with VRM's, which throws
/// the strand much further (a lead at the same rates stays within 3.5 mm of it: a step's length, not the
/// frame rate, is what moves it). The rotation goes no further than every other frame on any tier.
#[test]
fn springs_take_turns_at_30_20_and_15_hz() {
    let shipped = CharacterMotion::shipped().springs;
    // As built, the most either motion reached at either sub-step count: shipped 20, 26 and 29 mm, VRM's
    // 109, 134 and 154 mm, on the strike at two sub-steps.
    for (every, most_shipped, most_vrm) in [(2, 0.025, 0.12), (3, 0.03, 0.15), (4, 0.035, 0.17)] {
        for (motion, name) in [(sway as Motion, "sway"), (strike, "strike")] {
            for substeps in [Substeps::One, Substeps::Two] {
                for (tuning, most) in [(shipped, most_shipped), (SpringTuning::VRM, most_vrm)] {
                    let reference = turns_path_tuned(&hair(), substeps, tuning, 120, Turns::Lead, motion, 3);
                    let tails =
                        turns_path_tuned(&hair(), substeps, tuning, 60, Turns::Every(every), motion, 3);
                    let apart = furthest_apart(&tails, &reference);
                    assert!(
                        apart.is_finite() && apart <= most,
                        "{name} {substeps:?} every {every}: {apart} m off"
                    );
                }
            }
        }
    }
}

/// A turn every `n`th frame steps exactly as a frame every `n`th would: waiting changes nothing the
/// solver keeps, and that goes for somebody's arm it's told of every frame too, slow or quick.
#[test]
fn a_turn_every_few_frames_is_a_frame_every_few() {
    let arms: [Option<f32>; 3] = [None, Some(0.002), Some(0.02)];
    for (substeps, arm) in [Substeps::One, Substeps::Two].into_iter().flat_map(|s| arms.map(|arm| (s, arm))) {
        let others = |frame: u32| -> Vec<Outside> {
            let at = |speed: f32| others::arm_at(1.2, -0.25 + speed * frame as f32);
            arm.map(at).into_iter().collect()
        };
        for every in [2_u32, 3, 4] {
            let mut turns = Character::new(&hair(), substeps);
            let mut slow = Character::new(&hair(), substeps);
            slow.springs.set_pace(SpringPace::Step);
            for frame in 0_u32..=180 {
                turns.springs.set_pace(if frame.is_multiple_of(every) {
                    SpringPace::Step
                } else {
                    SpringPace::Wait
                });
                turns.springs.set_others(&others(frame));
                turns.frame(strike, f64::from(frame));
                if frame.is_multiple_of(every) {
                    slow.springs.set_others(&others(frame));
                    slow.frame(strike, f64::from(frame));
                    assert_eq!(
                        turns.springs.tails, slow.springs.tails,
                        "{substeps:?} every {every} at {frame}, {arm:?}"
                    );
                    assert_eq!(turns.bits(), slow.bits(), "the step's frame draws the same");
                }
            }
        }
    }
}

/// A character standing in a bare pose converges on its rest and stays there, with no jitter, at every
/// sub-step count. Then it stops: updates write nothing, so the character isn't skinned again.
#[test]
fn a_still_character_settles_without_jitter_and_stops() {
    for substeps in [Substeps::One, Substeps::Two, Substeps::Four] {
        for (stiffness, drag, gravity) in [(0.5, 0.4, 0.1), (0.5, 0.05, 0.0), (1.0, 0.5, 2.0)] {
            let mut character = Character::new(&rig(vec![strand(stiffness, drag, gravity)]), substeps);
            // Set swinging first.
            for tick in 0..60 {
                character.frame(sway, f64::from(tick));
            }
            let mut ticks = 60.0;
            character.set_pose(still(0.0));
            let mut stopped = None;
            let mut last = character.world_of(TIP);
            for tick in 0..1_200 {
                ticks += 1.0;
                let frame = character.frame_at(ticks, tick == 0, true);
                let work = character.springs.update(&mut character.pose, &frame);
                let tip = character.world_of(TIP);
                if tick > 600 {
                    let moved = tip.distance(last);
                    assert!(moved < 2e-4, "{substeps:?} still moving {moved} m a tick at {tick}");
                }
                last = tip;
                if !work.wrote_pose {
                    stopped = Some(tick);
                    break;
                }
            }
            let stopped = stopped.unwrap_or_else(|| panic!("{substeps:?} {stiffness} {drag}: never stopped"));
            assert!(character.springs.is_resting());
            assert!(stopped > 30, "it ran until the tails had been still a while, not {stopped}");
            // And stays stopped, to the bit, however time goes on.
            let bits = character.bits();
            for _ in 0..30 {
                ticks += 1.0;
                let frame = character.frame_at(ticks, false, true);
                assert!(!character.springs.is_due(frame.ticks, &frame.world_from_model, frame.wind));
                assert_eq!(character.springs.update(&mut character.pose, &frame), SpringWork::default());
                assert_eq!(character.bits(), bits);
            }
            // Until something moves it.
            let moved = character.frame(strike, 40.0);
            assert!(moved.wrote_pose);
            assert!(!character.springs.is_resting());
        }
    }
}

/// With no force but stiffness, the strand hangs as the pose has it: nothing moves it off the pose.
#[test]
fn a_chain_with_no_gravity_rests_where_the_pose_puts_it() {
    let mut character = Character::new(&rig(vec![strand(0.5, 0.4, 0.0)]), Substeps::Two);
    for tick in 0..300 {
        character.frame(still, f64::from(tick));
    }
    let tip = character.world_of(TIP);
    assert!(tip.abs_diff_eq(character.posed_tip(), 1e-5), "{tip} against {}", character.posed_tip());
}

/// A joint scaled to nothing at rest, as a file hides what hangs from it, has no space to point its tail
/// in: it doesn't swing, and the rest of the character stays whole.
#[test]
fn a_joint_with_no_size_at_rest_does_not_swing() {
    for scale in [[0.0; 3], [1.0, 1.0, 0.0], [1.0, 0.0, 1.0]] {
        // Under a first joint with no size nothing would be left to swing.
        for &index in &STRAND[1..] {
            let mut joints = joints();
            joints[usize::from(index)].rest.scale = scale;
            let mut character = Character::with_joints(&hair(), &joints, Substeps::Two);
            for tick in 0..60 {
                character.frame(sway, f64::from(tick));
                let model = character.pose.model();
                assert!(
                    model.iter().all(|joint| joint.is_finite()),
                    "joint {index} at {scale:?}, tick {tick}"
                );
            }
        }
    }
}

/// One sub-step a tick is VRM's own step at 60 Hz: checked against the specification's formula, written
/// out by hand, for a single joint swinging behind a moving parent.
#[test]
fn one_substep_a_tick_is_vrms_step_at_60_hz() {
    let (stiffness, drag, gravity) = (0.5, 0.4, 0.3);
    let one = Spring {
        joints: vec![spring_joint(3, stiffness, drag, gravity), spring_joint(4, 1.0, 0.5, 0.0)],
        ..strand(0.0, 0.0, 0.0)
    };
    let mut character = Character::new(&rig(vec![one]), Substeps::One);
    fn walk(ticks: f64) -> Posed {
        Posed { root: Vec3::new((ticks as f32 / 20.0).sin() * 0.3, 0.0, 0.0), ..Posed::default() }
    }
    character.frame(walk, 0.0);
    let head_at = |ticks: f64| walk(ticks).root + Vec3::new(0.0, 1.4, -0.1);
    let mut tail = head_at(0.0) + Vec3::new(0.0, -0.1, 0.0);
    let mut before = tail;
    let dt = 1.0 / 60.0;
    for tick in 1..120 {
        let ticks = f64::from(tick);
        character.frame(walk, ticks);
        // VRMC_springBone-1.0's update.
        let head = head_at(ticks);
        let next = tail
            + (tail - before) * (1.0 - drag)
            + Vec3::NEG_Y * (stiffness * dt)
            + Vec3::NEG_Y * (gravity * dt);
        let next = head + (next - head).normalize() * 0.1;
        (before, tail) = (tail, next);
        // Its sub-step is the frame's; drawing lags one sub-step, so read the state, not the draw.
        let ours = character.springs.tails[0].now + character.springs.origin;
        assert!(ours.abs_diff_eq(tail, 2e-5), "tick {tick}: {ours} against the formula's {tail}");
    }
}

/// A sub-step count only changes how finely the same thing is computed, so a tier's hair moves as
/// another's does. The tip stays this near where one sub-step a tick has it, through a walk and a strike.
#[test]
fn every_substep_count_makes_about_the_same_motion() {
    let cases: [(&str, CharacterRig, Motion, f32, f32); 4] = [
        ("hair, a walk", hair(), sway, 0.035, 0.05),
        ("hair, a strike", hair(), strike, 0.07, 0.10),
        ("cloth, a walk", rig(vec![strand(0.5, 0.05, 0.0)]), sway, 0.05, 0.07),
        ("cloth, a strike", rig(vec![strand(0.5, 0.05, 0.0)]), strike, 0.12, 0.22),
    ];
    for (name, rig, motion, at_two, at_four) in cases {
        let one = tip_path(&rig, Substeps::One, 60, motion, 3);
        let two = furthest_apart(&tip_path(&rig, Substeps::Two, 60, motion, 3), &one);
        let four = furthest_apart(&tip_path(&rig, Substeps::Four, 60, motion, 3), &one);
        assert!(two <= at_two, "{name}: two sub-steps are {two} m from one");
        assert!(four <= at_four, "{name}: four sub-steps are {four} m from one");
    }
}

/// Hair trails the body: under a sudden step the tip moves away from the pose, and comes back.
#[test]
fn the_tip_lags_behind_the_body_and_comes_back() {
    let mut character = Character::new(&hair(), Substeps::Two);
    let mut most = 0.0_f32;
    for tick in 0..240 {
        character.frame(strike, f64::from(tick));
        let off = character.world_of(TIP).distance(character.posed_tip());
        if tick < 30 {
            assert!(off < 0.02, "still before the strike, {off} m off at {tick}");
        }
        most = most.max(off);
    }
    assert!(most > 0.1, "it swung: {most} m at most");
    let back = character.world_of(TIP).distance(character.posed_tip());
    assert!(back < 0.02, "and came back to {back} m");
}

/// A teleport with a reset doesn't move the hair: it stands as the pose has it, in the new place, and
/// nothing stored from before moves it. Without one the hair is left pointing back across the world,
/// which is what the reset is for.
#[test]
fn a_reset_settles_from_the_pose_with_no_whip() {
    fn walk(ticks: f64) -> Posed {
        Posed { root: Vec3::new(0.0, 0.0, ticks as f32 * 0.03), ..Posed::default() }
    }
    fn elsewhere(_: f64) -> Posed {
        Posed { root: Vec3::new(500.0, 0.0, 0.0), ..Posed::default() }
    }
    let run = |reset: bool| {
        let mut character = Character::new(&hair(), Substeps::Two);
        for tick in 0..60 {
            character.frame(walk, f64::from(tick));
        }
        if reset {
            character.springs.reset();
        }
        character.frame(elsewhere, 60.0);
        let first = character.world_of(TIP).distance(character.posed_tip());
        let mut most = first;
        for tick in 61..90 {
            character.frame(elsewhere, f64::from(tick));
            most = most.max(character.world_of(TIP).distance(character.posed_tip()));
        }
        (first, most)
    };
    let (first, most) = run(true);
    assert!(first < 1e-4, "with a reset it stands on the pose: {first} m off");
    assert!(most < 1e-3, "and stays: {most} m off");
    let (_, most) = run(false);
    assert!(most > 0.3, "without one it is flung right away: {most} m off");
}

/// A body that bobs a long way fast and sways as it does, as a run's does.
fn a_bob(ticks: f64) -> Posed {
    let phase = ticks as f32 * std::f32::consts::TAU / 24.0;
    Posed { root: Vec3::new(phase.cos() * 0.1, phase.sin() * 0.15, 0.0), ..Posed::default() }
}

/// The worst any joint of the strand comes off the pose, which hangs it straight down, and bends from
/// the joint above it.
fn worst_shape(tuning: SpringTuning, substeps: Substeps, motion: Motion) -> (f32, f32) {
    let mut character = Character::new(&hair(), substeps);
    character.springs.set_tuning(tuning);
    let (mut swing, mut bend) = (0.0_f32, 0.0_f32);
    for tick in 0..240 {
        character.frame(motion, f64::from(tick));
        let mut above = None;
        for pair in STRAND.windows(2) {
            let ours = (character.world_of(usize::from(pair[1])) - character.world_of(usize::from(pair[0])))
                .normalize();
            swing = swing.max(ours.angle_between(Vec3::NEG_Y));
            if let Some(above) = above {
                bend = bend.max(ours.angle_between(above));
            }
            above = Some(ours);
        }
    }
    (swing, bend)
}

/// VRM's step lets a joint go anywhere. Tuned, none leaves its cones at any sub-step count.
#[test]
fn the_limits_keep_a_strand_in_shape() {
    let (free_swing, free_bend) = worst_shape(SpringTuning::VRM, Substeps::Two, a_bob);
    assert!(free_swing > 1.5 && free_bend > 1.0, "VRM's step: {free_swing} and {free_bend} rad");
    let tuning =
        SpringTuning { root_inertia: 1.0, anchor_inertia: 1.0, ..CharacterMotion::shipped().springs };
    for substeps in [Substeps::One, Substeps::Two, Substeps::Four] {
        let (swing, bend) = worst_shape(tuning, substeps, a_bob);
        assert!(swing <= tuning.swing_limit + 0.02, "{substeps:?}: {swing} rad off the pose");
        assert!(bend <= tuning.bend_limit + 0.02, "{substeps:?}: bends {bend} rad");
    }
}

/// The share of the motion of the joint a chain hangs from that its tails feel: with none it moves as
/// a rigid part of that joint, with all of it as VRM has it, and between the two it swings between them.
#[test]
fn the_anchor_inertia_is_the_share_of_the_anchors_motion_chains_feel() {
    fn chest_bob(ticks: f64) -> Posed {
        let turn = (ticks as f32 * std::f32::consts::TAU / 24.0).sin() * 0.6;
        Posed { chest: Quat::from_rotation_x(turn), ..Posed::default() }
    }
    let most = |share: f32| {
        // No gravity, whose droop is off the pose whatever carries the chain.
        let mut character = Character::new(&rig(vec![strand(0.5, 0.4, 0.0)]), Substeps::Two);
        character.springs.set_tuning(SpringTuning { anchor_inertia: share, ..SpringTuning::VRM });
        let mut most = 0.0_f32;
        for tick in 0..120 {
            character.frame(chest_bob, f64::from(tick));
            most = most.max(character.world_of(TIP).distance(character.posed_tip()));
        }
        most
    };
    let (none, some, all) = (most(0.0), most(CharacterMotion::shipped().springs.anchor_inertia), most(1.0));
    assert!(none < 1e-3, "with none it is carried with the pose: {none} m off");
    assert!(some > 0.03, "with some it swings: {some} m");
    assert!(all > some * 1.2, "and with all it swings more: {all} m against {some}");
}

#[test]
fn nonfinite_tuning_preserves_each_previous_value() {
    let mut springs = Character::new(&hair(), Substeps::Two).springs;
    springs.set_tuning(SpringTuning {
        root_inertia: 0.5,
        anchor_inertia: f32::NAN,
        swing_limit: f32::INFINITY,
        bend_limit: f32::NAN,
    });
    assert_eq!(springs.tuning, SpringTuning { root_inertia: 0.5, ..SpringTuning::VRM });
    springs.set_tuning(SpringTuning { root_inertia: f32::NAN, ..SpringTuning::VRM });
    assert_eq!(springs.tuning.root_inertia, 0.5);
    assert!(springs.swing_cone.cos.is_finite() && springs.bend_cone.cos.is_finite());
}

/// The tuned step holds what the clock promises: 30, 60 and 120 Hz draw about the same hair.
#[test]
fn the_tuning_keeps_to_the_rates() {
    for (motion, at_30, at_60) in
        [(sway as Motion, 0.0025, 0.001), (strike, 0.025, 0.008), (a_bob, 0.025, 0.01)]
    {
        let path = |hz| {
            let mut character = Character::new(&hair(), Substeps::Two);
            character.springs.set_tuning(CharacterMotion::shipped().springs);
            let mut path = Vec::new();
            for frame in 0..=3 * hz {
                let ticks = f64::from(frame) * f64::from(SPRING_TICK_HZ) / f64::from(hz);
                character.frame(motion, ticks);
                if frame % (hz / 30) == 0 {
                    path.push(character.world_of(TIP));
                }
            }
            path
        };
        let reference = path(120);
        let (thirty, sixty) = (furthest_apart(&path(30), &reference), furthest_apart(&path(60), &reference));
        assert!(thirty <= at_30, "30 Hz is {thirty} m from 120");
        assert!(sixty <= at_60, "60 Hz is {sixty} m from 120");
    }
}

/// The root inertia is the share of the character's own motion its chains feel. Told none, its travel
/// and turning at any speed leave hair as the pose has it. Told all, as VRM has it, a lunge flings it.
#[test]
fn the_root_inertia_is_the_share_of_the_characters_motion_chains_feel() {
    fn lunge(ticks: f64) -> Posed {
        let u = ((ticks as f32 - 10.0) / 6.0).clamp(0.0, 1.0);
        Posed { root: Vec3::new(0.0, 0.0, u * 0.5), ..Posed::default() }
    }
    fn turn(ticks: f64) -> Posed {
        let u = ((ticks as f32 - 10.0) / 6.0).clamp(0.0, 1.0);
        Posed { turn: Quat::from_rotation_y(u * 3.0), ..Posed::default() }
    }
    for motion in [lunge as Motion, turn] {
        let most = |share: f32| {
            let mut character = Character::new(&hair(), Substeps::Two);
            character.springs.set_tuning(SpringTuning { root_inertia: share, ..SpringTuning::VRM });
            let mut most = 0.0_f32;
            for tick in 0..60 {
                character.frame(motion, f64::from(tick));
                most = most.max(character.world_of(TIP).distance(character.posed_tip()));
            }
            most
        };
        let (none, some, all) = (most(0.0), most(CharacterMotion::shipped().springs.root_inertia), most(1.0));
        assert!(none < 5e-4, "with none it hangs as the pose has it: {none} m off");
        assert!(some > 0.03, "with some it swings: {some} m");
        assert!(all > 2.0 * some, "and with all it swings much more: {all} m against {some}");
    }
}

/// A clock that stands still holds the springs to the bit, and they carry on as if it never stopped.
#[test]
fn a_frozen_clock_holds_to_the_bit_and_carries_on() {
    for substeps in [Substeps::One, Substeps::Two] {
        let mut stopping = Character::new(&hair(), substeps);
        let mut running = Character::new(&hair(), substeps);
        for tick in 0..40 {
            stopping.frame(strike, f64::from(tick) + 0.25);
            running.frame(strike, f64::from(tick) + 0.25);
        }
        let held = stopping.bits();
        let tails = stopping.springs.tails.clone();
        for _ in 0..12 {
            // Whether or not the frame evaluates the pose again, as a graph may on a frozen clock.
            let frame = stopping.frame_at(39.25, false, true);
            assert!(!stopping.springs.is_due(frame.ticks, &frame.world_from_model, frame.wind));
            assert_eq!(stopping.springs.update(&mut stopping.pose, &frame), SpringWork::default());
            assert_eq!(stopping.bits(), held);
            let work = stopping.frame(strike, 39.25);
            assert_eq!(work.substeps, 0);
            assert_eq!(stopping.bits(), held, "the same pose evaluated again draws the same");
            assert_eq!(stopping.springs.tails, tails);
        }
        // Past the freeze, frames come at the same times as the other's: no pop, and no difference.
        for tick in 40..70 {
            stopping.frame(strike, f64::from(tick) + 0.25);
            running.frame(strike, f64::from(tick) + 0.25);
            assert_eq!(stopping.bits(), running.bits(), "{substeps:?} at {tick}");
        }
    }
}

/// A frozen clock steps nobody, whatever their turn: a character stepping or waiting holds to the bit,
/// and carries on as if the clock never stopped.
#[test]
fn a_frozen_clock_steps_nobody_taking_turns() {
    for pace in [SpringPace::Step, SpringPace::Wait] {
        let mut stopping = Character::new(&hair(), Substeps::Two);
        let mut running = Character::new(&hair(), Substeps::Two);
        let turn = |frame: u32| if frame.is_multiple_of(3) { SpringPace::Step } else { SpringPace::Wait };
        for frame in 0..40 {
            stopping.springs.set_pace(turn(frame));
            running.springs.set_pace(turn(frame));
            stopping.frame(strike, f64::from(frame) + 0.25);
            running.frame(strike, f64::from(frame) + 0.25);
        }
        let held = stopping.bits();
        let tails = stopping.springs.tails.clone();
        stopping.springs.set_pace(pace);
        for _ in 0..12 {
            let frame = stopping.frame_at(39.25, false, true);
            assert!(!stopping.springs.is_due(frame.ticks, &frame.world_from_model, frame.wind), "{pace:?}");
            assert_eq!(
                stopping.springs.update(&mut stopping.pose, &frame),
                SpringWork::default(),
                "{pace:?}"
            );
            assert_eq!(stopping.bits(), held, "{pace:?}");
            let work = stopping.frame(strike, 39.25);
            assert_eq!(work.substeps, 0);
            assert_eq!(stopping.bits(), held, "{pace:?}: the same pose evaluated again draws the same");
            assert_eq!(stopping.springs.tails, tails);
        }
        for frame in 40..70 {
            stopping.springs.set_pace(turn(frame));
            running.springs.set_pace(turn(frame));
            stopping.frame(strike, f64::from(frame) + 0.25);
            running.frame(strike, f64::from(frame) + 0.25);
            assert_eq!(stopping.bits(), running.bits(), "{pace:?} at {frame}");
        }
    }
}

/// The tip's path drawn at 60 Hz through `motion`, taking a turn every `every`th frame (every frame
/// leads for 1), past the first second: its biggest move a frame, its biggest bend (the change of move
/// from one frame to the next), and its biggest move on a frame that waited.
fn drawn_path(every: u32, motion: Motion) -> (f32, f32, f32) {
    let mut character = Character::new(&hair(), Substeps::Two);
    let mut path = Vec::new();
    for frame in 0_u32..=240 {
        character.springs.set_pace(match every {
            1 => SpringPace::Lead,
            _ if frame.is_multiple_of(every) => SpringPace::Step,
            _ => SpringPace::Wait,
        });
        let work = character.frame(motion, f64::from(frame));
        if every > 1 && frame % every != 0 {
            assert_eq!(work.substeps, 0, "frame {frame}");
        }
        if frame > 60 {
            path.push((frame % every != 0, character.world_of(TIP)));
        }
    }
    let steps: Vec<(bool, Vec3)> = path.windows(2).map(|pair| (pair[1].0, pair[1].1 - pair[0].1)).collect();
    let bend = steps.windows(2).map(|pair| (pair[1].1 - pair[0].1).length()).fold(0.0, f32::max);
    let speed = steps.iter().map(|(_, step)| step.length()).fold(0.0, f32::max);
    let waiting =
        steps.iter().filter(|(waited, _)| *waited).map(|(_, step)| step.length()).fold(0.0, f32::max);
    (speed, bend, waiting)
}

/// Between its turns a waiting character's chains ride with the body in their bones' own space, drawn
/// on toward the last step: the tip moves on through the frames that wait no faster than through any
/// other, so nothing jumps, and its path bends where the strides meet by no more than these times the
/// lead's own bend on the same motion: a stride's change of motion comes at once, where the lead's
/// comes a sub-step at a time.
#[test]
fn waiting_chains_draw_on_smoothly() {
    for motion in [sway as Motion, strike] {
        let (_, lead_bend, _) = drawn_path(1, motion);
        for (every, most) in [(2, 3.0), (3, 4.5), (4, 6.0)] {
            let (speed, bend, waiting) = drawn_path(every, motion);
            eprintln!(
                "every {every}: speed {speed} bend {bend} waiting {waiting}, the lead's bend {lead_bend}"
            );
            assert!(waiting <= speed, "every {every}: {waiting} m on a frame that waited against {speed}");
            assert!(
                bend <= lead_bend * most,
                "every {every}: a bend of {bend} m against the lead's {lead_bend}"
            );
        }
    }
}

/// Lying on its back, a character's strand falls on the floor (M5 C2).
fn lying(_: f64) -> Posed {
    Posed {
        root: Vec3::new(0.0, 0.3, 0.0),
        turn: Quat::from_rotation_x(core::f32::consts::FRAC_PI_2),
        ..Posed::default()
    }
}

/// The world's floor at `height` with its `up`, in the model's space of a character [`lying`].
fn floor_under_lying(height: f32, up: Vec3) -> SpringFloor {
    let Posed { root, turn, .. } = lying(0.0);
    let point = turn.inverse() * (Vec3::new(0.0, height, UNDER_THE_HEAD) - root);
    SpringFloor { point, normal: turn.inverse() * up }
}

/// How far `tail` is above the world's floor at `height` with its `up`, past its hit radius.
fn above(tail: &SpringTail, height: f32, up: Vec3) -> f32 {
    up.dot(tail.position - Vec3::new(0.0, height, UNDER_THE_HEAD)) - tail.hit_radius
}

/// Where along the world's z the floor's height is measured: under the strand of a character [`lying`].
const UNDER_THE_HEAD: f32 = 1.2;

/// A strand falling on a floor, flat or sloping, stops on it with its hit radius between and never goes
/// below, at every rate and pace; then it comes to rest, doesn't creep along the slope, and stops work.
#[test]
fn a_strand_falling_on_a_floor_settles_above_it_and_rests() {
    // Heavy hair that a body lying down lets fall: 30 cm under its head.
    let heavy = rig(vec![strand(0.05, 0.4, 1.0)]);
    let slope = Vec3::new(0.0, 1.0, 0.35).normalize();
    for (up, ground) in [(Vec3::Y, "flat"), (slope, "slope")] {
        for substeps in [Substeps::One, Substeps::Two] {
            for turns in [Turns::Lead, Turns::Every(3)] {
                let mut character = Character::new(&heavy, substeps);
                character.springs.set_floor(Some(floor_under_lying(0.12, up)));
                let mut rested = 0;
                let mut tip_at_rest = None;
                for frame in 0..=900 {
                    character.springs.set_pace(match turns {
                        Turns::Every(n) if frame % n != 0 => SpringPace::Wait,
                        Turns::Every(_) => SpringPace::Step,
                        Turns::Lead => SpringPace::Lead,
                    });
                    // Lying still: the pose evaluated once, then frames with nothing new but time.
                    let work = if frame == 0 {
                        character.frame(lying, 0.0)
                    } else {
                        let at = character.frame_at(f64::from(frame), false, true);
                        character.springs.update(&mut character.pose, &at)
                    };
                    let lowest =
                        character.springs.tails().map(|tail| above(&tail, 0.12, up)).fold(f32::MAX, f32::min);
                    assert!(
                        lowest >= -1e-4,
                        "{ground} {substeps:?} {turns:?}: {lowest} m into it at {frame}"
                    );
                    rested = if work.wrote_pose { 0 } else { rested + 1 };
                    if frame == 600 {
                        tip_at_rest = character.springs.tails().last().map(|tail| tail.position);
                    }
                }
                let lowest =
                    character.springs.tails().map(|tail| above(&tail, 0.12, up)).fold(f32::MAX, f32::min);
                assert!(
                    lowest < 0.002,
                    "{ground} {substeps:?} {turns:?}: it lies on the floor, {lowest} m up"
                );
                assert!(rested > 60, "{ground} {substeps:?} {turns:?}: it comes to rest ({rested} frames)");
                let tip = character.springs.tails().last().map(|tail| tail.position);
                let crept = tip.zip(tip_at_rest).map_or(0.0, |(tip, was)| tip.distance(was));
                assert!(crept < 1e-4, "{ground} {substeps:?} {turns:?}: crept {crept} m");
            }
        }
    }
}

/// A floor nothing reaches changes nothing, to the bit, and neither does taking it away.
#[test]
fn a_floor_out_of_reach_changes_nothing() {
    let mut plain = Character::new(&hair(), Substeps::Two);
    let mut floored = Character::new(&hair(), Substeps::Two);
    let far_below = SpringFloor { point: Vec3::new(0.0, -0.5, 0.0), normal: Vec3::Y };
    for frame in 0..120 {
        floored.springs.set_floor((frame % 50 < 40).then_some(far_below));
        plain.frame(strike, f64::from(frame));
        floored.frame(strike, f64::from(frame));
        assert_eq!(plain.bits(), floored.bits(), "at {frame}");
    }
}

/// Slow motion is the same path, slower: a fifth of a tick a frame ends where a whole tick a frame
/// does, within what frame rate alone changes.
#[test]
fn slow_motion_takes_the_same_path_slowly() {
    let mut slowed = Character::new(&hair(), Substeps::Two);
    let mut full = Character::new(&hair(), Substeps::Two);
    for frame in 0..=900 {
        let ticks = f64::from(frame) / 5.0;
        slowed.frame(strike, ticks);
        if frame % 5 == 0 {
            full.frame(strike, ticks);
            let apart = slowed.world_of(TIP).distance(full.world_of(TIP));
            assert!(apart < 0.008, "{apart} m apart at tick {ticks}");
        }
    }
}

/// Between sub-steps a frame draws an interpolated turn, so frames between two sub-steps move smoothly
/// on and never jump: at 240 Hz with one sub-step a tick, three of every four frames run no sub-step,
/// and the tip's path through them is as smooth as the path of the sub-steps themselves.
#[test]
fn frames_between_substeps_move_smoothly() {
    let mut character = Character::new(&hair(), Substeps::One);
    let mut fine = Vec::new();
    for frame in 0..=4 * 120 {
        let work = character.frame(sway, f64::from(frame) / 4.0);
        if frame % 4 != 0 {
            assert_eq!(work.substeps, 0, "frame {frame}");
        }
        // Past the first second's start from nothing.
        if frame > 4 * 60 {
            fine.push(character.world_of(TIP));
        }
    }
    let steps: Vec<Vec3> = fine.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let bend = steps.windows(2).map(|pair| (pair[1] - pair[0]).length()).fold(0.0, f32::max);
    let speed = steps.iter().map(|step| step.length()).fold(0.0, f32::max);
    // Drawing only what a sub-step left, 3 frames in 4 wouldn't move at all, and the fourth would move
    // as far as all of them: a bend as big as the biggest step.
    assert!(bend < speed * 0.35, "a bend of {bend} m against steps of up to {speed} m");
}

/// Off-screen nothing runs, and coming back goes on from the pose with no motion stored: a character
/// that walked 50 m unseen doesn't drag its hair after it.
#[test]
fn asleep_nothing_runs_and_waking_settles_from_the_pose() {
    let mut character = Character::new(&hair(), Substeps::Two);
    for tick in 0..60 {
        assert!(character.frame(sway, f64::from(tick)).wrote_pose);
    }
    fn away(ticks: f64) -> Posed {
        Posed {
            root: Vec3::new(ticks as f32 * 0.03, 0.0, 0.0),
            chest: Quat::from_rotation_y(1.0),
            ..Posed::default()
        }
    }
    let tails = character.springs.tails.clone();
    for tick in 60..200 {
        character.set_pose(away(f64::from(tick)));
        let posed = character.bits();
        let frame = character.frame_at(f64::from(tick), true, false);
        assert_eq!(character.springs.update(&mut character.pose, &frame), SpringWork::default());
        assert_eq!(character.bits(), posed, "the pose as the animation made it");
        assert_eq!(character.springs.tails, tails, "no work");
    }
    // Awake: first the frame settles on the pose, then motion starts from nothing.
    character.set_pose(away(200.0));
    let frame = character.frame_at(200.0, true, true);
    let work = character.springs.update(&mut character.pose, &frame);
    assert_eq!(work, SpringWork { wrote_pose: true, entered: true, ..SpringWork::default() });
    assert!(
        character.world_of(TIP).abs_diff_eq(character.posed_tip(), 1e-4),
        "{} against {}",
        character.world_of(TIP),
        character.posed_tip()
    );
    // Walking on at its pace: nothing whips, however far it went unseen.
    let mut last = character.world_of(TIP);
    for tick in 201..240 {
        character.frame(away, f64::from(tick));
        let tip = character.world_of(TIP);
        assert!(tip.distance(last) < 0.06, "at twice its pace at most: {} m at {tick}", tip.distance(last));
        last = tip;
    }

    // Asleep with nothing evaluated, then awake with nothing evaluated: the stale pose is the last
    // evaluated, not the springs' own result.
    let mut character = Character::new(&hair(), Substeps::Two);
    for tick in 0..40 {
        character.frame(sway, f64::from(tick));
    }
    character.set_pose(sway(40.0));
    let frame = character.frame_at(40.0, true, false);
    character.springs.update(&mut character.pose, &frame);
    let frame = character.frame_at(41.0, false, true);
    assert!(character.springs.is_due(frame.ticks, &frame.world_from_model, frame.wind), "waking is due");
    assert!(character.springs.update(&mut character.pose, &frame).wrote_pose);
    assert!(character.world_of(TIP).abs_diff_eq(character.posed_tip(), 1e-4));
}

/// The tier's limit, with a margin so a character standing at it doesn't flip.
#[test]
fn a_character_past_the_limit_sleeps_and_wakes_nearer() {
    let quality = SpringQuality::DESKTOP_HIGH;
    assert!(quality.in_range(quality.distance - 0.1, true));
    assert!(!quality.in_range(quality.distance + 0.1, true));
    assert!(!quality.in_range(quality.distance - 0.1, false), "it wakes a little nearer");
    assert!(quality.in_range(quality.distance * 0.8, false));
    // Phones run fewer sub-steps and stop sooner.
    assert!(SpringQuality::MOBILE.substeps.count() < SpringQuality::DESKTOP_HIGH.substeps.count());
    const { assert!(SpringQuality::MOBILE.distance < SpringQuality::DESKTOP_HIGH.distance) };
}

/// Cloth solves 4, 2, 2 and 1 iterations from Desktop-High down to Mobile-Low (M5 C4), out to its own
/// distance, which is nearer than the springs' own, and comes back on a little nearer than it went off.
#[test]
fn cloth_solves_fewer_iterations_on_lighter_tiers_and_none_past_its_distance() {
    let iterations = SpringQuality::SHIPPED.map(|quality| quality.cloth.iterations_at(1.0, true));
    assert_eq!(iterations, [4, 2, 2, 1]);
    for quality in SpringQuality::SHIPPED {
        let cloth = quality.cloth;
        assert!(cloth.distance < quality.distance * 0.9, "{quality:?}: cloth stops before the springs do");
        assert_eq!(cloth.iterations_at(cloth.distance - 0.1, true), cloth.iterations);
        assert_eq!(cloth.iterations_at(cloth.distance + 0.1, true), 0, "past it, plain springs");
        assert_eq!(cloth.iterations_at(cloth.distance - 0.1, false), 0, "it comes back on a little nearer");
        assert_eq!(cloth.iterations_at(cloth.distance * 0.85, false), cloth.iterations);
        assert!(cloth.iterations <= MAX_CLOTH_ITERATIONS);
    }
}

/// A strand clears a grounded torso to the side its joint is on, and keeps that side while the joint
/// wanders about the middle, where the sign of a dot product near zero would flip it frame to frame.
#[test]
fn a_strand_by_a_grounded_torsos_middle_keeps_its_side() {
    let hold = TORSO_SIDE_HOLD;
    assert_eq!(torso_side(0.0, 0.004, hold), 1.0);
    assert_eq!(torso_side(0.0, -0.004, hold), -1.0);
    let mut side = torso_side(0.0, 1.0e-7, hold);
    for wander in [-1.0e-7, 3.0e-4, -0.006, 0.0, -0.0, -0.019, 0.01] {
        side = torso_side(side, wander, hold);
        assert_eq!(side, 1.0, "at {wander}");
    }
    assert_eq!(torso_side(side, -0.021, hold), -1.0, "clearly on the other side");
    assert_eq!(torso_side(-1.0, 0.019, hold), -1.0);
}

/// Clearance solves every frame in a close-up and every second tick out to `near` on Desktop-High (since
/// M6 J1b), every fourth tick on Desktop-Low and every eighth on the phones (M6 J1; Desktop-High every
/// frame and the phones every fourth before), half as often again past `near` on every tier, and holds
/// past `far`. `FULL` is Desktop-High's before, every frame near, which `--spring-interval 1` gives a fight.
#[test]
fn clearance_solves_less_often_on_lighter_tiers_and_further_away() {
    let [shipped_high, low, mobile, mobile_low] = SpringQuality::SHIPPED.map(|quality| quality.clearance);
    assert_eq!(shipped_high, ClearanceQuality::DESKTOP_HIGH, "the band, since it passed its probe");
    let high = shipped_high;
    assert_eq!(high.interval_at(0.8), Some(1), "the look-dev face's shot");
    assert_eq!(high.interval_at(3.0), Some(1), "the look-dev hero's shot");
    assert_eq!(high.interval_at(high.close), Some(1));
    assert_eq!(high.interval_at(high.close + 0.1), Some(2));
    assert_eq!(high.interval_at(5.0), Some(2), "a fight's camera");
    assert_eq!(low.interval_at(2.0), Some(4));
    assert_eq!(mobile.interval_at(2.0), Some(8));
    assert_eq!(
        mobile_low,
        ClearanceQuality { schedule: ClearanceSchedule::SplitChain, ..mobile },
        "Mobile-Low splits the chain with the shirt's strands first (M6 J1c)"
    );
    assert_eq!(mobile.schedule, ClearanceSchedule::Even, "Mobile-High keeps the chain whole");
    assert_eq!(ClearanceQuality::FULL.interval_at(2.0), Some(1));
    assert_eq!(ClearanceQuality::FULL.interval_at(5.0), Some(1));
    let entries = SpringQuality::SHIPPED.map(|quality| quality.entry);
    assert_eq!(entries, [SpringEntry::Seed, SpringEntry::Seed, SpringEntry::Chain, SpringEntry::Chain]);
    for clearance in [high, low, mobile, ClearanceQuality::FULL] {
        assert_eq!(clearance.interval_at(clearance.near), Some(clearance.interval));
        assert_eq!(clearance.interval_at(clearance.near + 0.1), Some(clearance.interval * 2));
        assert_eq!(clearance.interval_at(clearance.far), Some(clearance.interval * 2));
        assert_eq!(clearance.interval_at(clearance.far + 0.1), None);
    }
}

/// A rig with a joint per chain and a collider beside the strand, in the given group.
fn collided(shape: ColliderShape) -> CharacterRig {
    let joints =
        vec![spring_joint(3, 0.5, 0.4, 0.1), spring_joint(4, 0.5, 0.4, 0.1), spring_joint(5, 0.5, 0.4, 0.1)];
    CharacterRig {
        colliders: vec![RigCollider { joint: ARM as u16, shape }],
        collider_groups: vec![ColliderGroup { name: "arm".into(), colliders: vec![0] }],
        ..rig(vec![Spring { joints, collider_groups: vec![0], ..strand(0.0, 0.0, 0.0) }])
    }
}

/// `collider`'s motion across the strand, from one side of it to the other, at 15 m/s: 25 cm a tick,
/// more than a collider's diameter in a tick.
fn fast_pass(ticks: f64) -> Posed {
    let x = ((ticks - 30.0) as f32 * 0.25).clamp(-3.0, 3.0);
    // The strand's second joint is 0.1 m below the head at z −0.1, on the chest's +0.3.
    Posed { arm: Vec3::new(x, 0.3, -0.1), ..Posed::default() }
}

/// A tail against a collider through a fast pass: never inside it, to a tolerance for a capsule's nearest
/// point moving under the tail, at every sub-step; pushed along ahead of it for as long as the collider
/// is near; and only then back to its rest, from the side the collider went. A collider stepping over
/// the tail would leave it on the side the collider came from. Run on each sub-step count that ships.
fn a_fast_pass_stays_out(shape: ColliderShape, reach: f32) {
    for quality in SpringQuality::SHIPPED {
        let count = quality.substeps.count();
        let mut character = Character::new(&collided(shape), quality.substeps);
        character.frame(fast_pass, 0.0);
        let mut furthest = 0.0_f32;
        // Every sub-step gets a frame of its own, so all of them are looked at.
        for frame in 1..120 * count {
            let ticks = f64::from(frame) / f64::from(count);
            character.frame(fast_pass, ticks);
            let springs = &character.springs;
            let placed = &springs.colliders_now[0];
            // A later tail hangs from the one before it, which may have left it no way out: a bone is
            // a line, and the collider can come between it and its head.
            for (at, tail) in springs.tails.iter().enumerate() {
                let inside = reach - tail.now.distance(placed.nearest(tail.now));
                let allowed = if at == 0 { 2e-3 } else { reach * 0.6 };
                assert!(inside < allowed, "{quality:?} at {ticks}: tail {at} is {inside} m in");
            }
            let tail = springs.tails[0].now;
            if ticks >= 30.0 {
                furthest = furthest.max(tail.x);
            }
            if (30.0..40.0).contains(&ticks) {
                assert!(tail.x > -1e-3, "{quality:?} at {ticks}: left behind at {tail}, past {placed:?}");
            }
        }
        assert!(furthest > 0.05, "{quality:?}: pushed along, to {furthest} m at most");
    }
}

/// The limits have the last word: an arm sweeping across a strand with no room left goes through it,
/// rather than flinging it past its limit, and the strand comes back when the arm has gone.
#[test]
fn the_limits_have_the_last_word_over_a_collider() {
    let rig = collided(ColliderShape::Sphere { offset: [0.0; 3], radius: 0.06 });
    let tuning =
        SpringTuning { root_inertia: 1.0, anchor_inertia: 1.0, ..CharacterMotion::shipped().springs };
    for substeps in [Substeps::One, Substeps::Two, Substeps::Four] {
        let mut character = Character::new(&rig, substeps);
        character.springs.set_tuning(tuning);
        let mut last = None;
        for tick in 0..180 {
            character.frame(fast_pass, f64::from(tick));
            for pair in STRAND.windows(2).take(3) {
                let bone =
                    character.world_of(usize::from(pair[1])) - character.world_of(usize::from(pair[0]));
                let swing = bone.normalize().angle_between(Vec3::NEG_Y);
                assert!(
                    swing <= tuning.swing_limit + 0.02,
                    "{substeps:?} at {tick}: {swing} rad off the pose"
                );
            }
            let tip = character.world_of(TIP);
            if let Some(last) = last {
                let moved: Vec3 = tip - last;
                assert!(moved.length() < 0.2, "{substeps:?} at {tick}: thrown {} m", moved.length());
            }
            last = Some(tip);
        }
        let off = character.world_of(TIP).distance(character.posed_tip());
        assert!(off < 0.05, "{substeps:?}: {off} m off the pose once the arm has gone");
    }
}

#[test]
fn a_fast_sphere_never_passes_through_hair() {
    let radius = 0.06;
    a_fast_pass_stays_out(ColliderShape::Sphere { offset: [0.0; 3], radius }, radius + 0.01);
}

#[test]
fn a_fast_capsule_never_passes_through_hair() {
    let radius = 0.04;
    let shape = ColliderShape::Capsule { offset: [-0.1, 0.0, 0.0], radius, tail: [0.1, 0.0, 0.0] };
    a_fast_pass_stays_out(shape, radius + 0.01);
    // Across the capsule's length, as an arm sweeping past a strand end on.
    let shape = ColliderShape::Capsule { offset: [0.0, -0.1, 0.0], radius, tail: [0.0, 0.1, 0.0] };
    a_fast_pass_stays_out(shape, radius + 0.01);
}

#[test]
fn a_point_crossing_a_point_has_no_surface_contact() {
    let point = Placed { start: Vec3::ZERO, axis: Vec3::ZERO, radius: 0.0 };
    assert_eq!(contact(-Vec3::X, Vec3::X, &point, &point, 0.0), None);
    assert!(contact(-Vec3::X, Vec3::X, &point, &point, 0.1).is_some());
}

/// The path test is what stops a fast collider stepping over a tail: a discrete test at the sub-step's
/// end sees it past the tail and pushes the tail through. This pins that the test has something to
/// catch: the last step really does step over.
#[test]
fn a_discrete_test_would_step_over_the_fast_pass() {
    let (was, now) = (
        Placed { start: Vec3::new(-0.13, 0.0, 0.0), axis: Vec3::ZERO, radius: 0.06 },
        Placed { start: Vec3::new(0.12, 0.0, 0.0), axis: Vec3::ZERO, radius: 0.06 },
    );
    let tail = Vec3::ZERO;
    // At the end the tail is behind the collider's center, so a discrete test would push it to -x.
    let out = contact(tail, tail, &was, &now, 0.01).expect("it touched");
    assert!(out.x > now.start.x, "ahead of it, on the side it started: {out}");
}

#[test]
fn grouped_colliders_keep_the_scalar_order_after_a_hit() {
    let mut springs = Character::new(&rig(vec![strand(0.0, 0.0, 0.0)]), Substeps::Two).springs;
    let sphere = |x| Placed { start: Vec3::X * x, axis: Vec3::ZERO, radius: 0.06 };
    let far = Placed { start: Vec3::Z, axis: Vec3::Y, radius: 0.1 };
    // The first sphere crosses the tail and pushes it into the second. The second would
    // miss had it been tested against the original path. A cloth pass sees neither move.
    springs.colliders_was = vec![far, sphere(-0.13), sphere(0.22), far];
    springs.colliders_now = vec![far, sphere(0.12), sphere(0.22), far];
    springs.collider_lists = vec![0, 1, 2, 3, 0, 2, 3];
    let bone = Bone { head: Vec3::NEG_Y, length: 1.0, hit_radius: 0.01, fallback: Vec3::Y };
    let mut sweeps = Sweeps::default();
    let solve = |sweeps: &mut Sweeps, range, to| springs.collide(range, sweeps, &bone, Vec3::ZERO, to);
    let first = solve(&mut sweeps, (0, 2), Vec3::ZERO);
    let both = solve(&mut sweeps, (2, 4), first);
    assert!(first.x > both.x && both.x > 0.0);
    // Reuse the same slot for a different list, then again for the original one.
    assert_eq!(solve(&mut sweeps, (4, 7), Vec3::ZERO), Vec3::ZERO);
    assert_eq!(solve(&mut sweeps, (0, 4), Vec3::ZERO), both);
    assert_eq!(solve(&mut sweeps, (0, 3), Vec3::ZERO), both);
    sweeps.fixed = true;
    assert_eq!(solve(&mut sweeps, (0, 4), Vec3::ZERO), Vec3::ZERO);
}

#[test]
fn grouped_sweeps_reject_misses_and_keep_boundary_contacts() {
    let far = Placed { start: Vec3::Y * 8.0, axis: Vec3::ZERO, radius: 0.125 };
    let capsule = Placed { start: -Vec3::Y, axis: 2.0 * Vec3::Y, radius: 0.125 };
    let shapes = [far, far, capsule, far];
    let axes = Axes::of(shapes);
    let sweep = Sweep { ids: [0, 1, 2, 3], was: axes, now: axes, radius: Vec4::splat(0.125) };
    for (x0, x1, z, rejected, hit) in [
        (-1.0, 1.0, 0.25, true, false),    // misses the capsule
        (-1.0, -0.5, 0.0, true, false),    // stops short
        (-0.125, -0.25, 0.0, true, false), // escapes from the surface
        (-0.125, 0.25, 0.0, false, true),  // crosses from the surface
        (-0.0625, 0.25, 0.0, false, true), // starts inside
        (-1.0, 1.0, 0.125, false, false),  // tangent: the scalar path decides
    ] {
        let from = Vec3::new(x0, 0.0, z);
        let to = Vec3::new(x1, 0.0, z);
        assert_eq!(sweep.clear(from, to, 0.0, false), rejected);
        assert_eq!(shapes.iter().any(|p| contact(from, to, p, p, 0.0).is_some()), hit);
    }
}

/// A group may be skipped only if every contact in it misses, however little of the path is left
/// when it touches, and whether the collider moved this sub-step or already stands at its end.
#[test]
fn a_cleared_group_holds_no_contact_wherever_the_path_ends() {
    let capsule = |x: f32| Placed { start: Vec3::new(x, -1.0, 0.0), axis: 2.0 * Vec3::Y, radius: 0.125 };
    let now = capsule(0.0);
    let from = Vec3::new(-1.0, 0.0, 0.05);
    for (was, fixed) in [(now, false), (capsule(0.5), false), (capsule(0.5), true)] {
        let sweep = Sweep {
            ids: [0; 4],
            was: Axes::of([was; 4]),
            now: Axes::of([now; 4]),
            radius: Vec4::splat(now.radius),
        };
        let start = if fixed { &now } else { &was };
        let (mut cleared, mut touched) = (0, 0);
        for step in 0..512 {
            let to = Vec3::new(-1.0 + step as f32 / 256.0, 0.0, 0.05);
            let clear = sweep.clear(from, to, 0.0, fixed);
            let hit = contact(from, to, start, &now, 0.0).is_some();
            assert!(!(clear && hit), "skipped a contact on the way to {to}, fixed {fixed}");
            cleared += u32::from(clear);
            touched += u32::from(hit);
        }
        assert!(cleared > 100 && touched > 100, "{cleared} cleared, {touched} touched");
    }
}

/// A chain with a center doesn't swing when the center moves, as far as its tails are carried.
#[test]
fn a_center_carries_its_chain_along() {
    fn jump(ticks: f64) -> Posed {
        Posed {
            chest: Quat::from_rotation_y(((ticks - 10.0).clamp(0.0, 4.0) * 0.4) as f32),
            ..Posed::default()
        }
    }
    let run = |center: Option<u16>| {
        let spring = Spring { center, ..strand(0.5, 0.4, 0.0) };
        let mut character = Character::new(&rig(vec![spring]), Substeps::Two);
        let mut most = 0.0_f32;
        for tick in 0..30 {
            character.frame(jump, f64::from(tick));
            most = most.max(character.world_of(TIP).distance(character.posed_tip()));
        }
        most
    };
    let free = run(None);
    let carried = run(Some(1));
    assert!(free > 0.05, "a free chain swings: {free} m");
    assert!(carried < free / 5.0, "a carried one much less: {carried} m against {free}");
}

/// VRM 0.x's virtual tails: the last joint swings too, toward a point past it along its bone.
#[test]
fn an_extended_tip_swings_the_last_joint() {
    let spring = Spring { tip: SpringTip::Extended { length: 0.07 }, ..strand(0.5, 0.4, 0.1) };
    let mut character = Character::new(&rig(vec![spring]), Substeps::Two);
    assert_eq!(character.springs.swing_count(), 5);
    for tick in 0..40 {
        character.frame(strike, f64::from(tick));
    }
    let turned = character.pose.locals()[TIP].rotation;
    assert!(!turned.abs_diff_eq(Quat::IDENTITY, 1e-3), "the last joint turned: {turned}");
    // And with a joint for a tip, it doesn't.
    let mut plain = Character::new(&hair(), Substeps::Two);
    assert_eq!(plain.springs.swing_count(), 4);
    for tick in 0..40 {
        plain.frame(strike, f64::from(tick));
    }
    assert_eq!(plain.pose.locals()[TIP].rotation, Quat::IDENTITY);
}

/// A chain may skip a joint, and a chain may hang from another's joint: what's between follows, and the
/// lower chain follows the upper one's swing.
#[test]
fn chains_with_joints_between_or_below_others_follow_them() {
    let (upper, lower) = (
        Spring {
            joints: vec![spring_joint(3, 0.5, 0.4, 0.0), spring_joint(5, 1.0, 0.5, 0.0)],
            ..strand(0.0, 0.0, 0.0)
        },
        Spring {
            joints: vec![
                spring_joint(5, 0.5, 0.4, 0.0),
                spring_joint(6, 0.5, 0.4, 0.0),
                spring_joint(7, 1.0, 0.5, 0.0),
            ],
            ..strand(0.0, 0.0, 0.0)
        },
    );
    let mut character = Character::new(&rig(vec![lower, upper]), Substeps::Two);
    assert_eq!(character.springs.swing_count(), 3, "3 and 5 and 6");
    assert_eq!(character.springs.steps.len(), 4, "4 is walked through");
    for tick in 0..40 {
        character.frame(strike, f64::from(tick));
    }
    // The joint between keeps its pose relative to its parent.
    assert_eq!(character.pose.locals()[4].rotation, Quat::IDENTITY);
    assert_ne!(character.pose.locals()[3].rotation, Quat::IDENTITY);
    // The solved tails are where the skeleton puts the joints, the lower chain's root included.
    let first_tail = character.springs.tails[0].now + character.springs.origin;
    // Drawing lags a sub-step, so compare with what that sub-step left in the walk.
    let walked =
        character.springs.slots[character.springs.anchors.len() + 2].position + character.springs.origin;
    assert!(first_tail.abs_diff_eq(walked, 1e-5), "{first_tail} against {walked}");
}

/// Motion survives a new version of the character, when it swings the same joints: a stiffer rig goes
/// on from where the tails were. One that swings others starts again, from the pose.
#[test]
fn motion_survives_a_new_version_of_the_character() {
    let mut old = Character::new(&hair(), Substeps::One);
    for tick in 0..34 {
        old.frame(strike, f64::from(tick));
    }
    let tails = old.springs.tails.clone();

    let mut new = Character::new(&rig(vec![strand(1.0, 0.4, 0.1)]), Substeps::Two);
    new.springs.continue_from(&old.springs);
    assert_eq!(new.springs.substeps(), Substeps::One, "the tier hasn't changed");
    assert_eq!(new.springs.tails, tails);
    let work = new.frame(strike, 34.0);
    assert_eq!(work.substeps, 1, "it goes on, rather than settling");
    assert!(new.springs.tails[0].now.distance(tails[0].now) < 0.1, "from where it was");

    let other = Spring {
        joints: vec![spring_joint(4, 0.5, 0.4, 0.0), spring_joint(5, 1.0, 0.5, 0.0)],
        ..strand(0.0, 0.0, 0.0)
    };
    let mut new = Character::new(&rig(vec![other]), Substeps::Two);
    new.springs.continue_from(&old.springs);
    let settled = SpringWork { wrote_pose: true, entered: true, ..SpringWork::default() };
    assert_eq!(new.frame(strike, 34.0), settled, "settles");
}

/// A new version can swap one of a chain's colliders for one the old version hadn't, on a joint it
/// already placed: the same joints swing the same way, with more colliders to place.
#[test]
fn a_new_version_with_another_collider_keeps_running() {
    let sphere = |radius| ColliderShape::Sphere { offset: [0.0; 3], radius };
    let collider = |radius| RigCollider { joint: ARM as u16, shape: sphere(radius) };
    let with = |colliders: Vec<RigCollider>, listed: Vec<u32>| CharacterRig {
        colliders,
        collider_groups: vec![ColliderGroup { name: "arm".into(), colliders: listed }],
        ..collided(sphere(0.06))
    };
    let mut old = Character::new(&with(vec![collider(0.06), collider(0.07)], vec![0, 1]), Substeps::One);
    for tick in 0..34 {
        old.frame(fast_pass, f64::from(tick));
    }
    let mut new = Character::new(
        &with(vec![collider(0.06), collider(0.07), collider(0.08)], vec![0, 2]),
        Substeps::One,
    );
    new.springs.continue_from(&old.springs);
    for tick in 34..40 {
        new.frame(fast_pass, f64::from(tick));
    }
    assert!(new.world_of(TIP).is_finite());
}

/// A new version's tuning is its own, as its cloth and wind are: a party swap between kinds with one
/// skeleton hands the motion over, not how the last kind's hair hangs.
#[test]
fn a_new_version_keeps_its_own_tuning() {
    let mut old = Character::new(&hair(), Substeps::One);
    for tick in 0..34 {
        old.frame(strike, f64::from(tick));
    }
    let own = SpringTuning { root_inertia: 0.25, anchor_inertia: 0.5, swing_limit: 0.4, bend_limit: 0.2 };
    let mut new = Character::new(&hair(), Substeps::One);
    new.springs.set_tuning(own);
    let (swing, bend, centers) = (new.springs.swing_cone, new.springs.bend_cone, new.springs.centers.clone());
    new.springs.continue_from(&old.springs);
    assert_eq!(new.springs.tails, old.springs.tails, "the motion carries over");
    assert_eq!(new.springs.tuning, own);
    assert!(new.springs.limited);
    assert_eq!((new.springs.swing_cone, new.springs.bend_cone), (swing, bend));
    assert_eq!(new.springs.centers, centers);
}

/// A new version whose chain is carried by another joint, or whose collider sits on another, settles: where the
/// old one's was is no place to sweep the new one's from.
#[test]
fn a_new_version_carried_by_another_joint_settles() {
    let sphere = ColliderShape::Sphere { offset: [0.0, 0.0, 5.0], radius: 0.01 };
    let of = |joints: [u16; 3], center| CharacterRig {
        colliders: joints.map(|joint| RigCollider { joint, shape: sphere }).into(),
        ..rig(vec![Spring { center: Some(center), ..strand(0.5, 0.4, 0.1) }])
    };
    for (joints, center) in [([1, 2, 2], 2), ([1, 1, 2], 1)] {
        let mut old = Character::new(&of([1, 2, 2], 1), Substeps::One);
        for tick in 0..120 {
            old.frame(still, f64::from(tick));
        }
        let mut new = Character::new(&of(joints, center), Substeps::One);
        new.springs.continue_from(&old.springs);
        assert_eq!(new.springs.anchors, old.springs.anchors, "the same joints, put to other uses");
        assert!(new.frame(still, 120.0).entered, "colliders on {joints:?}, carried by {center}");
        let moved = new.world_of(TIP).distance(old.world_of(TIP));
        assert!(moved < 0.01, "a still character's hair moved {moved} m");
    }
}

/// A tier change keeps a tail's place and its speed, so hair doesn't jump.
#[test]
fn a_new_substep_count_keeps_the_motion() {
    let mut character = Character::new(&hair(), Substeps::Two);
    for tick in 0..34 {
        character.frame(strike, f64::from(tick));
    }
    let before = character.world_of(TIP);
    let speed = (character.springs.tails[0].now - character.springs.tails[0].before) * 2.0;
    character.springs.set_substeps(Substeps::One);
    let kept = character.springs.tails[0].now - character.springs.tails[0].before;
    assert!(kept.abs_diff_eq(speed, 1e-6), "{kept} against {speed}");
    character.frame(strike, 35.0);
    assert!(character.world_of(TIP).distance(before) < 0.2);
}

#[test]
fn full_drag_keeps_both_samples_finite_over_long_strides() {
    for steps in [Substeps::One, Substeps::Two, Substeps::Four] {
        assert_eq!(Rate::over(1.0, steps, 1), Rate::new(1.0, steps));
        assert_eq!(Rate::over(1.0, steps, 2).carry, 0.0);
        let mut character = Character::new(&rig(vec![strand(0.5, 1.0, 0.1)]), steps);
        character.springs.set_pace(SpringPace::Step);
        for ticks in [0.0, 4.0, 6.0, 9.0] {
            character.frame(sway, ticks);
            assert!(character.springs.tails.iter().all(|t| t.now.is_finite() && t.before.is_finite()));
        }
    }
}

/// One non-finite frame doesn't stay in the state: the frames after it are finite again.
#[test]
fn a_bad_frame_heals() {
    let mut character = Character::new(&hair(), Substeps::Two);
    for tick in 0..10 {
        character.frame(strike, f64::from(tick));
    }
    character.set_pose(still(0.0));
    character.world = Affine3A::from_translation(Vec3::splat(f32::NAN));
    let frame = character.frame_at(10.0, true, true);
    character.springs.update(&mut character.pose, &frame);
    assert!(character.springs.tails.iter().all(|t| t.now.is_finite() && t.before.is_finite()));
    // Also recover a bad velocity already retained from an earlier sample.
    character.springs.tails[0].before = Vec3::splat(f32::NAN);
    for tick in 11..16 {
        character.frame(strike, f64::from(tick));
    }
    assert!(character.world_of(TIP).is_finite());
    assert!(character.world_of(TIP).distance(character.posed_tip()) < 0.1);
    assert!(character.springs.tails.iter().all(|t| t.now.is_finite() && t.before.is_finite()));
}

/// A rig with no springs makes nothing, so it costs nothing; nor does one for another skeleton.
#[test]
fn a_rig_with_no_springs_makes_none() {
    let bytes = rig(Vec::new()).to_cooked().expect("cooked");
    let none = CharacterRig::read(&bytes).expect("a valid rig");
    let skeleton_bytes = Skeleton::new(&joints()).to_cooked().expect("cooked");
    let skeleton = Skeleton::read(&skeleton_bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
    assert!(SpringBones::new(none, &pose).is_none());

    // A chain of one joint with a joint for a tip has nothing to swing.
    let single = Spring { joints: vec![spring_joint(3, 1.0, 0.5, 0.0)], ..strand(0.0, 0.0, 0.0) };
    let bytes = rig(vec![single]).to_cooked().expect("cooked");
    assert!(SpringBones::new(CharacterRig::read(&bytes).expect("a valid rig"), &pose).is_none());

    let other = CharacterRig { joint_count: 20, ..hair() };
    let bytes = other.to_cooked().expect("cooked");
    assert!(SpringBones::new(CharacterRig::read(&bytes).expect("a valid rig"), &pose).is_none());
}

/// Drag converts exactly at one sub-step, and the speed where drag balances a push holds across counts.
#[test]
fn a_substep_count_keeps_the_speed_where_drag_balances_a_push() {
    for drag in [0.05, 0.4, 0.5, 1.0] {
        let one = Rate::new(drag, Substeps::One);
        assert!((one.keep - (1.0 - drag)).abs() < 1e-6);
        assert!((one.force - 1.0 / 60.0).abs() < 1e-6, "{drag}: {one:?}");
        assert!((one.carry - 1.0).abs() < 1e-6, "{drag}: {one:?}");
        for substeps in [Substeps::Two, Substeps::Four] {
            let rate = Rate::new(drag, substeps);
            let count = substeps.count() as f32;
            assert!((rate.keep.powf(count) - (1.0 - drag)).abs() < 1e-5, "{drag} {substeps:?}: {rate:?}");
            let speed = |rate: Rate, count: f32| count * rate.force / (1.0 - rate.keep).max(1e-6);
            assert!((speed(rate, count) - speed(one, 1.0)).abs() < 1e-4, "{drag} {substeps:?}: {rate:?}");
            assert!((rate.carry - rate.force * count * 60.0).abs() < 1e-5, "{drag} {substeps:?}: {rate:?}");
        }
    }
    let none = Rate::new(0.0, Substeps::Two);
    assert_eq!(none.keep, 1.0);
    assert!((none.force - 1.0 / 240.0).abs() < 1e-7);
    assert_eq!(none.carry, 0.5);
}

#[test]
fn spring_reload_refuses_changed_joint_identity_even_when_counts_match() {
    let mut old = Character::new(&hair(), Substeps::One);
    for tick in 0..20 {
        old.frame(sway, f64::from(tick));
    }
    assert!(!old.springs.settling);
    let mut changed = joints();
    changed[usize::from(STRAND[0])].name = "different strand".into();
    let bytes = Skeleton::new(&changed).to_cooked().unwrap();
    let pose = CharacterPose::new(Skeleton::read(&bytes).unwrap(), &[], &[], Vec::new());
    let bytes = hair().to_cooked().unwrap();
    let mut springs = SpringBones::new(CharacterRig::read(&bytes).unwrap(), &pose).unwrap();
    springs.continue_from(&old.springs);
    assert!(springs.settling, "new joint identities must settle rather than inherit old tails");
    let mut compatible = Character::new(&hair(), Substeps::One);
    compatible.springs.continue_from(&old.springs);
    assert!(!compatible.springs.settling);
    assert_eq!(compatible.springs.tails, old.springs.tails);
}

/// `rig`'s cooked self, for [`SpringBones::set_wind`].
fn leaning(
    character: &mut Character,
    rig: &CharacterRig,
    responses: &[WindResponse],
) -> Result<(), WindError> {
    let bytes = rig.to_cooked().expect("cooked");
    character.springs.set_wind(CharacterRig::read(&bytes).expect("a valid rig"), responses)
}

fn strand_by(response: f32) -> Vec<WindResponse> {
    vec![WindResponse { chains: vec!["strand".into()], response }]
}

/// The promise the wind module's docs make (M6 Y3): a calm frame, or a chain with no response, steps to
/// the bits springs stepped to before the wind, in 30, 60 and 120 Hz frames at each sub-step count.
#[test]
fn a_calm_frame_or_no_response_steps_to_the_bits_of_springs_before_the_wind() {
    for (hz, substeps) in
        [30_u32, 60, 120].into_iter().flat_map(|hz| [(hz, Substeps::One), (hz, Substeps::Two)])
    {
        let mut before = Character::new(&hair(), substeps);
        let mut calm = Character::new(&hair(), substeps);
        leaning(&mut calm, &hair(), &strand_by(0.3)).expect("it has a strand");
        let mut unmoved = Character::new(&hair(), substeps);
        leaning(&mut unmoved, &hair(), &strand_by(0.0)).expect("it has a strand");
        assert_eq!((calm.springs.wind_chains(), unmoved.springs.wind_chains()), (1, 0));
        // Four seconds: two swaying, two still.
        for frame in 0..4 * hz {
            let ticks = f64::from(frame) * 60.0 / f64::from(hz);
            let motion = if ticks < 120.0 { sway } else { still };
            let work = before.frame(motion, ticks);
            assert_eq!(calm.frame(motion, ticks), work, "{substeps:?} at {hz} Hz, frame {frame}");
            unmoved.set_pose(motion(ticks));
            let air = SpringFrame { wind: Vec3::new(3.5, 0.0, 1.0), ..unmoved.frame_at(ticks, true, true) };
            let at = || format!("{substeps:?} at {hz} Hz, frame {frame}");
            assert_eq!(unmoved.springs.update(&mut unmoved.pose, &air), work, "{}", at());
            assert_eq!(calm.bits(), before.bits(), "{}", at());
            assert_eq!(unmoved.bits(), before.bits(), "{}", at());
        }
    }
}

#[test]
fn skipping_idle_jobs_keeps_the_first_gust_on_its_own_tick() {
    for steps in [Substeps::One, Substeps::Two, Substeps::Four] {
        let mut direct = Character::new(&hair(), steps);
        let mut gated = Character::new(&hair(), steps);
        for character in [&mut direct, &mut gated] {
            leaning(character, &hair(), &strand_by(0.3)).unwrap();
            character.frame(still, 0.0);
        }
        let mut skipped = 0;
        for half in 1..=1201 {
            let ticks = f64::from(half) * 0.5;
            let wind = if (601..=1200).contains(&half) { Vec3::X * 3.5 } else { Vec3::ZERO };
            let frame = SpringFrame { wind, ..direct.frame_at(ticks, false, true) };
            let actual = if gated.springs.schedule(ticks, &gated.world, wind) {
                gated.springs.update(&mut gated.pose, &frame)
            } else {
                skipped += 1;
                SpringWork::default()
            };
            let expected = direct.springs.update(&mut direct.pose, &frame);
            assert_eq!(actual.substeps, expected.substeps);
            assert_eq!(gated.springs.tails, direct.springs.tails);
            assert_eq!(gated.world_of(TIP), direct.world_of(TIP));
        }
        assert!(skipped > 100);
    }
}

#[test]
fn a_constraint_change_wakes_the_strand_in_place() {
    let mut character = Character::new(&hair(), Substeps::Two);
    character.frame(still, 0.0);
    for tick in 1..=300 {
        let frame = character.frame_at(f64::from(tick), false, true);
        character.springs.update(&mut character.pose, &frame);
    }
    let springs = &mut character.springs;
    let tails = springs.tails.clone();
    springs.set_floor(None);
    springs.set_tuning(springs.tuning);
    assert!(springs.is_resting());
    let mut limited = springs.clone();
    limited.set_tuning(SpringTuning { swing_limit: 0.1, ..limited.tuning });
    springs.set_floor(Some(SpringFloor { normal: Vec3::Y, point: Vec3::Y * 1.02 }));
    for changed in [&mut limited, springs] {
        assert_eq!(changed.tails, tails);
        assert!(changed.schedule(301.0, &character.world, Vec3::ZERO));
    }
}

/// A still character's hair stirs when the air changes, leans downwind, says how many chains the wind
/// moved, and comes to rest leaning when the air holds.
#[test]
fn a_still_characters_hair_stirs_in_a_gust_and_rests_leaning_into_steady_air() {
    let mut character = Character::new(&hair(), Substeps::Two);
    leaning(&mut character, &hair(), &strand_by(0.3)).expect("it has a strand");
    let mut ticks = 0.0;
    let mut work = character.frame(still, ticks);
    while work.wrote_pose {
        ticks += 1.0;
        let frame = character.frame_at(ticks, false, true);
        work = character.springs.update(&mut character.pose, &frame);
        assert!(ticks < 2_000.0, "it never came to rest");
    }
    assert!(character.springs.is_resting());
    let calm_tip = character.world_of(TIP);
    let air = Vec3::new(3.5, 0.0, 0.0);
    let in_air =
        |character: &Character, ticks| SpringFrame { wind: air, ..character.frame_at(ticks, false, true) };
    ticks += 1.0;
    assert!(character.springs.is_due(ticks, &character.world, air), "a change of air is due");
    let frame = in_air(&character, ticks);
    let work = character.springs.update(&mut character.pose, &frame);
    assert!(work.wrote_pose);
    assert_eq!(work.wind_chains, 1);
    let mut rested = false;
    for _ in 0..2_000 {
        ticks += 1.0;
        let frame = in_air(&character, ticks);
        let work = character.springs.update(&mut character.pose, &frame);
        if !work.wrote_pose {
            rested = true;
            break;
        }
        assert_eq!(work.wind_chains, 1);
    }
    assert!(rested, "it rests in air that holds");
    let leaning_tip = character.world_of(TIP);
    assert!(leaning_tip.x - calm_tip.x > 0.01, "the tip leans downwind: {calm_tip} to {leaning_tip}");
    let steady = character.springs.clone();
    let posed = character.pose.clone();
    for response in [0.3, 0.01, 0.6, -1.0] {
        character.springs = steady.clone();
        character.pose.clone_from(&posed);
        let edited = leaning(&mut character, &hair(), &strand_by(response));
        assert_eq!(edited.is_ok(), response >= 0.0);
        assert_eq!(steady.tails, character.springs.tails);
        let frame = in_air(&character, ticks + 1.0);
        let changed = response != 0.3;
        assert_eq!(character.springs.is_due(frame.ticks, &character.world, air), changed);
        assert_eq!(character.springs.update(&mut character.pose, &frame).wrote_pose, changed);
    }
    character.springs = steady;
    character.pose = posed;
    // The air dropping stirs it again, and calm air moves nothing by wind.
    ticks += 1.0;
    let frame = character.frame_at(ticks, false, true);
    let work = character.springs.update(&mut character.pose, &frame);
    assert!(work.wrote_pose);
    assert_eq!(work.wind_chains, 0);
}

/// A joint in two chains swings for the first, so it leans by the first's response, and one that only ends a
/// chain leans by the chain it swings for, whichever the rig lists first.
#[test]
fn a_joint_in_two_chains_leans_by_the_one_it_swings_for() {
    let chain = |name: &str, joints: &[u16]| Spring {
        name: name.into(),
        joints: joints.iter().map(|&joint| spring_joint(joint, 0.5, 0.4, 0.0)).collect(),
        ..strand(0.0, 0.0, 0.0)
    };
    let responses = [
        WindResponse { chains: vec!["upper".into()], response: 0.6 },
        WindResponse { chains: vec!["lower".into()], response: 0.2 },
    ];
    let leans = |chains: Vec<Spring>| {
        let two = rig(chains);
        let mut character = Character::new(&two, Substeps::Two);
        leaning(&mut character, &two, &responses).expect("both are its chains");
        character.springs.wind_responses.clone()
    };
    // The upper chain ends where the lower starts: 3 and 4 swing for the upper, 5 and 6 for the lower.
    let (upper, lower) = (chain("upper", &[3, 4, 5]), chain("lower", &[5, 6, 7]));
    assert_eq!(leans(vec![lower.clone(), upper.clone()]), [0.6, 0.6, 0.2, 0.2]);
    assert_eq!(leans(vec![upper, lower]), [0.6, 0.6, 0.2, 0.2]);
    // Both swing 5: the first listed has it.
    let (upper, lower) = (chain("upper", &[3, 4, 5, 6]), chain("lower", &[5, 6, 7]));
    assert_eq!(leans(vec![upper, lower]), [0.6, 0.6, 0.6, 0.2]);
}

/// Responses name chains: a name the rig gives several names all of them; a name it lacks, a chain named
/// twice and a response out of range are refused, leaving every chain at 0.
#[test]
fn wind_responses_name_chains_and_refuse_what_the_rig_cant_take() {
    let (upper, lower) = (
        Spring {
            joints: vec![spring_joint(3, 0.5, 0.4, 0.0), spring_joint(5, 1.0, 0.5, 0.0)],
            ..strand(0.0, 0.0, 0.0)
        },
        Spring {
            joints: vec![
                spring_joint(5, 0.5, 0.4, 0.0),
                spring_joint(6, 0.5, 0.4, 0.0),
                spring_joint(7, 1.0, 0.5, 0.0),
            ],
            ..strand(0.0, 0.0, 0.0)
        },
    );
    let two = rig(vec![lower, upper]);
    let mut character = Character::new(&two, Substeps::Two);
    leaning(&mut character, &two, &strand_by(0.15)).expect("both are strands");
    assert_eq!(character.springs.wind_chains(), 2);
    let twice = vec![
        WindResponse { chains: vec!["strand".into()], response: 0.3 },
        WindResponse { chains: vec!["strand".into()], response: 0.1 },
    ];
    let unknown = vec![WindResponse { chains: vec!["braid".into()], response: 0.3 }];
    let refusals = [
        (unknown, WindError::UnknownChain("braid".into())),
        (twice, WindError::RepeatedChain("strand".into())),
        (strand_by(1.5), WindError::BadResponse(1.5)),
        (strand_by(-0.1), WindError::BadResponse(-0.1)),
    ];
    for (responses, refusal) in refusals {
        assert_eq!(leaning(&mut character, &two, &responses), Err(refusal));
        assert_eq!(character.springs.wind_chains(), 0);
        assert!(character.springs.wind_responses.iter().all(|&response| response == 0.0));
    }
    assert!(matches!(leaning(&mut character, &two, &strand_by(f32::NAN)), Err(WindError::BadResponse(_))));
    leaning(&mut character, &two, &[]).expect("none is calm");
    assert_eq!(character.springs.wind_chains(), 0);
}
