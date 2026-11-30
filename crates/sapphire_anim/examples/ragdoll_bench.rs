//! What one ragdoll costs a frame (M6 A10), against spec §3.2's proposed "Physical animation" row (0.3 ms
//! for 4 on Desktop-High, 0.2 for 2 on Mobile-High).
//!
//! ```text
//! cargo run --release -p sapphire_anim --example ragdoll_bench [rounds]
//! ```
//!
//! Drops the test humanoid onto a step beside a wall at 60 frames a second, at each tier's quality (4
//! sub-steps and 2 iterations, 2 and 2, 2 and 1), and times every frame it moves, its step and its pose
//! written, from the fall through its landing until it sleeps or 120 frames pass. Those are what the
//! row's budgets and the kill line read: a tier's count of sub-steps at 60 Hz. A frame takes more while
//! a body moves fast (up to 8), so it also drops at a phone's quality at 30 frames a second, and throws
//! it hard (6 m/s and 8 rad/s) in 1/15 s frames, a hitch's, at Desktop-High's and a phone's, to price
//! what a long frame takes. Reports each case's lowest median across rounds, the median round's 99th
//! percentile and the worst frame of any round, and, by count, which no timing moves: bodies a ragdoll,
//! sub-steps a frame (on average and at most), and contacts and joint solves a sub-step. Then the powered
//! arm (M6 A12): the humanoid standing on the floor, struck by the shipped heavy blow from in front and driven
//! back to its rest pose for [`POWERED_FRAMES`] frames (a reaction's count and hand-back), at the same
//! qualities and rates, each frame's drive, step and pose written timed. It leaves out
//! what the stage adds: gathering the ground from the physics world (on a start and whenever a frame's
//! reach leaves what it gathered) and finishing the pose; and its ground is planes and boxes, no mesh's
//! triangles.

#![allow(clippy::print_stdout, reason = "a bench's output is what it's for")]

use std::time::Duration;

use sapphire_anim::ragdoll::RagdollReactions;
use sapphire_anim::{
    CharacterPose, HitTaken, Ragdoll, RagdollGround, RagdollProfile, RagdollQuality, RagdollShape, Skeleton,
    Transform,
};
use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_time::Stopwatch;

#[path = "../tests/humanoid/mod.rs"]
#[expect(dead_code, reason = "the ragdoll stands the test humanoid but doesn't solve its IK")]
mod humanoid;

const FRAMES: usize = 120;

/// A case: its name, its quality, its frame's length, and the blow it's thrown with (speed and spin).
type Case = (&'static str, RagdollQuality, f32, Vec3, Vec3);

const HARD: Vec3 = Vec3::new(-6.0, 1.0, 0.0);
const HARD_SPIN: Vec3 = Vec3::new(0.0, 0.0, 8.0);

const CASES: [Case; 6] = [
    ("desktop-high, 60 Hz", RagdollQuality::DESKTOP_HIGH, 1.0 / 60.0, Vec3::ZERO, Vec3::ZERO),
    ("desktop-low, 60 Hz", RagdollQuality::DESKTOP_LOW, 1.0 / 60.0, Vec3::ZERO, Vec3::ZERO),
    ("mobile, 60 Hz", RagdollQuality::MOBILE_HIGH, 1.0 / 60.0, Vec3::ZERO, Vec3::ZERO),
    ("mobile, 30 Hz", RagdollQuality::MOBILE_LOW, 1.0 / 30.0, Vec3::ZERO, Vec3::ZERO),
    ("desktop-high, 1/15 s frames, thrown hard", RagdollQuality::DESKTOP_HIGH, 1.0 / 15.0, HARD, HARD_SPIN),
    ("mobile, 1/15 s frames, thrown hard", RagdollQuality::MOBILE_LOW, 1.0 / 15.0, HARD, HARD_SPIN),
];

/// How many frames a powered reaction is timed for: the shipped count from the blow and the hand-back, at
/// 60 Hz.
const POWERED_FRAMES: usize = 26;

/// A powered case: its name, its quality and its frame's length.
const POWERED: [(&str, RagdollQuality, f32); 4] = [
    ("powered, desktop-high, 60 Hz", RagdollQuality::DESKTOP_HIGH, 1.0 / 60.0),
    ("powered, desktop-low, 60 Hz", RagdollQuality::DESKTOP_LOW, 1.0 / 60.0),
    ("powered, mobile, 60 Hz", RagdollQuality::MOBILE_HIGH, 1.0 / 60.0),
    ("powered, mobile, 30 Hz", RagdollQuality::MOBILE_LOW, 1.0 / 30.0),
];

/// One powered reaction at `quality` in `frame`-long frames: every frame's time, pushed onto `times`.
fn reel(
    ragdoll: &mut Ragdoll,
    rest: &[Transform],
    ground: &RagdollGround,
    (quality, frame): (RagdollQuality, f32),
    times: &mut Vec<Duration>,
    locals: &mut [Transform],
) {
    let reactions = RagdollReactions::shipped();
    let place = Mat4::from_translation(Vec3::new(0.0, 0.05, 0.0));
    ragdoll.start_powered((rest, rest, frame), &place, &place, reactions.drives());
    let hit = HitTaken::new(Vec2::new(0.0, 1.0), None, 2, 0.0).expect("a hit");
    let blow = reactions.strike(&hit, &place);
    ragdoll.strike(blow.velocity, blow.spin);
    let frames = (POWERED_FRAMES as f32 / (frame * 60.0)).round() as usize;
    for _ in 0..frames {
        let stopwatch = Stopwatch::start();
        ragdoll.drive_toward(rest, &place);
        ragdoll.update(frame, ground, quality);
        ragdoll.write_pose(locals);
        times.push(stopwatch.elapsed());
    }
}

/// What one quality's drops counted, over every frame that moved.
#[derive(Default)]
struct Counted {
    frames: u64,
    substeps: u64,
    most_substeps: u32,
    contacts: u64,
    most_contacts: u32,
    joint_solves: u64,
    contact_solves: u64,
}

/// One drop of `case`: every moving frame's time, pushed onto `times`.
fn fall(
    ragdoll: &mut Ragdoll,
    rest: &[Transform],
    ground: &RagdollGround,
    case: Case,
    times: &mut Vec<Duration>,
    counted: &mut Counted,
    locals: &mut [Transform],
) {
    let (_, quality, frame, blow, blow_spin) = case;
    let mut before = rest.to_vec();
    before[0].translation -= Vec3::new(1.5, 0.0, -1.0) / 60.0;
    ragdoll.start(rest, &before, 1.0 / 60.0, &Mat4::from_translation(Vec3::new(-0.3, 0.2, 0.0)));
    ragdoll.throw(blow, Vec3::new(-1.0, 0.0, -1.5) + blow_spin);
    for _ in 0..FRAMES {
        let stopwatch = Stopwatch::start();
        let work = ragdoll.update(frame, ground, quality);
        if work.stepped {
            ragdoll.write_pose(locals);
        }
        let time = stopwatch.elapsed();
        if !work.stepped {
            break;
        }
        times.push(time);
        counted.frames += 1;
        counted.substeps += u64::from(work.substeps);
        counted.most_substeps = counted.most_substeps.max(work.substeps);
        counted.contacts += u64::from(work.contacts);
        counted.most_contacts = counted.most_contacts.max(work.most_contacts);
        counted.joint_solves += u64::from(work.joint_solves);
        counted.contact_solves += u64::from(work.contact_solves);
    }
}

fn main() {
    let rounds: usize = std::env::args().nth(1).and_then(|raw| raw.parse().ok()).unwrap_or(9).max(1);
    let (skeleton, bones): (Skeleton, _) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("the humanoid's ragdoll");
    let mut ragdoll = Ragdoll::new(&profile, &pose).expect("a valid profile");
    let rest = pose.rest().to_vec();
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    ground.push(RagdollShape::Box {
        center: Vec3::new(3.05, 0.09, 0.0),
        rotation: Quat::IDENTITY,
        half_extents: Vec3::new(3.0, 0.09, 3.0),
    });
    ground.push(RagdollShape::Box {
        center: Vec3::new(0.0, 1.25, -0.75),
        rotation: Quat::IDENTITY,
        half_extents: Vec3::new(3.0, 1.25, 0.2),
    });
    println!(
        "{} bodies, {} joints, {rounds} rounds of a drop on a step by a wall",
        profile.bodies.len(),
        profile.joints.len()
    );
    let mut times = Vec::with_capacity(FRAMES);
    let mut highs = Vec::with_capacity(rounds);
    let mut locals = rest.clone();
    for case in CASES {
        let (name, quality, ..) = case;
        let (mut median, mut worst) = (Duration::MAX, Duration::ZERO);
        let mut counted = Counted::default();
        highs.clear();
        for round in 0..rounds {
            times.clear();
            let mut this = Counted::default();
            fall(&mut ragdoll, &rest, &ground, case, &mut times, &mut this, &mut locals);
            if round == 0 {
                counted = this;
            }
            times.sort_unstable();
            let at = |share: usize| times[(times.len() - 1) * share / 100];
            median = median.min(at(50));
            highs.push(at(99));
            worst = worst.max(at(100));
        }
        highs.sort_unstable();
        let high = highs[highs.len() / 2];
        let micros = |time: Duration| time.as_secs_f64() * 1e6;
        let substeps = counted.substeps.max(1) as f64;
        println!(
            "  {name} (at least {} sub-steps, {} iterations): median {:.2} µs (lowest round), p99 {:.2} µs (median round), worst {:.2} µs (any round)",
            quality.substeps,
            quality.iterations,
            micros(median),
            micros(high),
            micros(worst)
        );
        println!(
            "    {} frames moving; {:.1} sub-steps a frame (at most {}); a sub-step: {:.1} contacts (at most {}), {:.1} joint solves, {:.1} contact solves",
            counted.frames,
            counted.substeps as f64 / counted.frames.max(1) as f64,
            counted.most_substeps,
            counted.contacts as f64 / substeps,
            counted.most_contacts,
            counted.joint_solves as f64 / substeps,
            counted.contact_solves as f64 / substeps,
        );
    }
    let _ = RagdollReactions::shipped();
    for (name, quality, frame) in POWERED {
        let (mut median, mut worst) = (Duration::MAX, Duration::ZERO);
        highs.clear();
        for _ in 0..rounds {
            times.clear();
            reel(&mut ragdoll, &rest, &ground, (quality, frame), &mut times, &mut locals);
            times.sort_unstable();
            let at = |share: usize| times[(times.len() - 1) * share / 100];
            median = median.min(at(50));
            highs.push(at(99));
            worst = worst.max(at(100));
        }
        highs.sort_unstable();
        let micros = |time: Duration| time.as_secs_f64() * 1e6;
        println!(
            "  {name} (at least {} iterations): median {:.2} µs (lowest round), p99 {:.2} µs (median round), worst {:.2} µs (any round), {} frames",
            quality.iterations.max(2),
            micros(median),
            micros(highs[highs.len() / 2]),
            micros(worst),
            times.len(),
        );
    }
}
