//! The humanoid ragdoll (M6 A10): dropped on seven beds (a floor, a step, a wall, a two-triangle mesh, a 4 cm slab,
//! a terrain with a hole and a closed mesh block) it settles within 4 s of owner time, 19 times in 20 within 3 s,
//! and passes through none of them, at every tier's quality and 30 and 60 frames a second; its limbs rest beside
//! each other; a frozen clock moves nothing; nothing steps before a start or asleep; the pose it writes lies where
//! its bodies do; a fall is the same bits in any ragdoll, and plays the same far from the origin; and ten minutes
//! of drops grow nothing and make no NaN.

use std::sync::Arc;

use sapphire_body::{Body, JointLimit, Turn};
use sapphire_body_pose::{CharacterPose, Transform};
use sapphire_math::det::quat_from_axis_angle;
use sapphire_math::rng::Pcg32;
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_pose_formats::rig::HumanBone;
use sapphire_pose_formats::skeleton::Skeleton;
use sapphire_ragdoll::{BodyShape, Ragdoll, RagdollGround, RagdollProfile, RagdollQuality, RagdollShape};

mod held;
#[path = "../../sapphire_pose_formats/tests/humanoid/mod.rs"]
mod humanoid;

/// In metres a second squared.
const GRAVITY: f32 = 9.81;

/// What the humanoid falls on, as the sandbox's look-dev bed has it (`--ragdoll-drop`): the paving, a
/// step 18 cm high whose edge runs 5 cm left of the middle, and a wall; and the ground as a mesh gives
/// it (two triangles) and a slab 4 cm thick with nothing under it; and a terrain as M6 W12b's height
/// fields give it, its squares cut as theirs are, sloping, with a hole away from the drop; and a block
/// 20 cm thick as a closed mesh, every face out, whose bottom a body resting on its top lies behind.
#[derive(Clone, Copy, Debug)]
enum Bed {
    Floor,
    Step,
    Wall,
    Mesh,
    Slab,
    Terrain,
    Block,
}

/// The terrain bed's height at `(x, z)`: rising 1 in 10 along +X.
fn terrain_height(x: f32, _z: f32) -> f32 {
    0.1 * (x + 6.0)
}

/// How far into a shape, or under a mesh's, a slab's, a block's or a terrain's top, most drops' deepest frame ends. A
/// landing's depth moves with its trajectory, and a millimetre's more height can add 1 cm to it. So 19 in 20 keep to this.
const SKIN: f32 = 0.035;

/// How far in a frame of any drop may end, the soak's too, which are thrown at up to 2 m/s and 3 rad/s. Of 6,300 drops of
/// the settle tests', on every bed and tier from heights 1 mm apart, the deepest went 45.6 mm in.
const DEEPEST_SKIN: f32 = 0.05;

/// How far into the floor a frame of an upright landing from 2 m may end, on both feet at 6 m/s: 35.3 mm at most.
const UPRIGHT_SKIN: f32 = 0.036;

const FLOOR: RagdollShape = RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 };
const STEP: RagdollShape = RagdollShape::Box {
    center: Vec3::new(3.05, 0.09, 0.0),
    rotation: Quat::IDENTITY,
    half_extents: Vec3::new(3.0, 0.09, 3.0),
};
const WALL: RagdollShape = RagdollShape::Box {
    center: Vec3::new(0.0, 1.25, -0.75),
    rotation: Quat::IDENTITY,
    half_extents: Vec3::new(3.0, 1.25, 0.2),
};

impl Bed {
    const ALL: [Self; 7] =
        [Self::Floor, Self::Step, Self::Wall, Self::Mesh, Self::Slab, Self::Terrain, Self::Block];

    fn ground(self) -> RagdollGround {
        let mut ground = RagdollGround::new();
        match self {
            Self::Floor => _ = ground.push(FLOOR),
            Self::Step => {
                ground.push(FLOOR);
                ground.push(STEP);
            }
            Self::Wall => {
                ground.push(FLOOR);
                ground.push(WALL);
            }
            // Wound to face up, as ground meshes are authored.
            Self::Mesh => {
                let [a, b, c, d] =
                    [(-5.0, -5.0), (-5.0, 5.0), (5.0, 5.0), (5.0, -5.0)].map(|(x, z)| Vec3::new(x, 0.0, z));
                ground.push(RagdollShape::Triangle { a, b, c });
                ground.push(RagdollShape::Triangle { a, b: c, c: d });
            }
            Self::Slab => {
                ground.push(RagdollShape::Box {
                    center: Vec3::new(0.0, -0.02, 0.0),
                    rotation: Quat::IDENTITY,
                    half_extents: Vec3::new(5.0, 0.02, 5.0),
                });
            }
            // 5 by 5 squares 2.4 m apart from (-6, -6) (48 triangles, under the ground's 128), each cut
            // from its -X -Z corner to its +X +Z one into two triangles counter-clockwise from above, as a
            // height field's are; the square at the +X +Z corner, 3.6 m out both ways, is a hole.
            Self::Terrain => {
                let at = |i: u32, j: u32| {
                    let (x, z) = (-6.0 + 2.4 * i as f32, -6.0 + 2.4 * j as f32);
                    Vec3::new(x, terrain_height(x, z), z)
                };
                for j in 0..5 {
                    for i in 0..5 {
                        if (i, j) == (4, 4) {
                            continue;
                        }
                        let [p00, p10, p01, p11] = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
                        ground.push(RagdollShape::Triangle { a: p00, b: p01, c: p11 });
                        ground.push(RagdollShape::Triangle { a: p00, b: p11, c: p10 });
                    }
                }
            }
            // 10 m square and 20 cm thick, its top at 0: two triangles a face, each wound to face out.
            Self::Block => {
                let (low, high) = (Vec3::new(-5.0, -0.2, -5.0), Vec3::new(5.0, 0.0, 5.0));
                let corner = |x: bool, y: bool, z: bool| {
                    Vec3::new(
                        if x { high.x } else { low.x },
                        if y { high.y } else { low.y },
                        if z { high.z } else { low.z },
                    )
                };
                for axis in 0..3 {
                    for far in [false, true] {
                        let normal = Vec3::from_array(std::array::from_fn(|i| {
                            if i == axis { if far { 1.0 } else { -1.0 } } else { 0.0 }
                        }));
                        // The face's corners round it in order, by the two other axes.
                        let [p0, p1, p2, p3] = [(false, false), (true, false), (true, true), (false, true)]
                            .map(|(u, v)| {
                                let mut sides = [far; 3];
                                sides[(axis + 1) % 3] = u;
                                sides[(axis + 2) % 3] = v;
                                corner(sides[0], sides[1], sides[2])
                            });
                        for [a, b, c] in [[p0, p1, p2], [p0, p2, p3]] {
                            let (b, c) = if (b - a).cross(c - a).dot(normal) > 0.0 { (b, c) } else { (c, b) };
                            ground.push(RagdollShape::Triangle { a, b, c });
                        }
                    }
                }
            }
        }
        assert_eq!(ground.dropped(), 0, "{self:?}: the bed doesn't fit the ground");
        ground
    }

    /// The shapes a probe is held out of, as clearance reads them: the ground's own, but the block as the
    /// box it bounds, since a triangle is read however deep behind it a point lies and the block's far
    /// faces would read a body on its top as 20 cm in.
    fn solids(self, ground: &RagdollGround) -> Vec<RagdollShape> {
        match self {
            Self::Block => vec![RagdollShape::Box {
                center: Vec3::new(0.0, -0.1, 0.0),
                rotation: Quat::IDENTITY,
                half_extents: Vec3::new(5.0, 0.1, 5.0),
            }],
            _ => ground.shapes().to_vec(),
        }
    }

    /// The ground's top under a mesh, a slab, a block or a terrain, as a plane, which reads a point
    /// however deep under it: every probe stays above it, never through. A box's own clearance is read
    /// from its nearest face, so a corner past a thin slab's middle would show as near its bottom.
    fn surface(self) -> Option<RagdollShape> {
        match self {
            Self::Mesh | Self::Slab | Self::Block => Some(FLOOR),
            Self::Terrain => {
                let normal = Vec3::new(-0.1, 1.0, 0.0).normalize();
                Some(RagdollShape::Plane {
                    normal,
                    offset: normal.dot(Vec3::new(0.0, terrain_height(0.0, 0.0), 0.0)),
                })
            }
            Self::Floor | Self::Step | Self::Wall => None,
        }
    }

    /// Where it stands as it falls, and how it was moving: tipping back on the paving, sideways onto the
    /// step, and thrown back against the wall.
    fn start(self) -> (Vec3, Vec3, Vec3) {
        match self {
            Self::Floor | Self::Mesh | Self::Slab | Self::Block => {
                (Vec3::new(0.0, 0.05, 0.0), Vec3::new(0.0, 0.0, -1.0), Vec3::X * -1.5)
            }
            Self::Terrain => (
                Vec3::new(0.0, terrain_height(0.0, 0.0) + 0.05, 0.0),
                Vec3::new(0.0, 0.0, -1.0),
                Vec3::X * -1.5,
            ),
            Self::Step => (Vec3::new(-0.3, 0.2, 0.0), Vec3::new(1.5, 0.0, 0.0), Vec3::Z * -1.5),
            Self::Wall => (Vec3::new(0.0, 0.05, 0.0), Vec3::new(0.0, 1.0, -3.0), Vec3::X * -2.0),
        }
    }
}

struct Dropped {
    pose: CharacterPose,
    profile: RagdollProfile,
    body: Arc<Body>,
    ragdoll: Ragdoll,
}

/// The humanoid as a ragdoll, at rest.
fn humanoid() -> Dropped {
    let (skeleton, bones) = humanoid::humanoid(0);
    on(&skeleton, &bones)
}

/// The humanoid's ragdoll on `skeleton`, whose humanoid map is `bones`.
fn on(skeleton: &Skeleton, bones: &[(HumanBone, usize)]) -> Dropped {
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile =
        RagdollProfile::humanoid(cooked, bones).expect("the humanoid has every bone a ragdoll needs");
    let body = Arc::new(held::person(&pose));
    let ragdoll = Ragdoll::new(&profile, Arc::clone(&body), &pose).expect("a valid profile");
    Dropped { pose, profile, body, ragdoll }
}

/// Starts `dropped` falling onto `bed` at `frames` a second.
fn start(dropped: &mut Dropped, bed: Bed, frames: f32) {
    let (place, velocity, spin) = bed.start();
    start_at(dropped, place, velocity, spin, frames);
}

/// Starts `dropped` falling from `place` at `velocity` and `spin`, at `frames` a second.
fn start_at(dropped: &mut Dropped, place: Vec3, velocity: Vec3, spin: Vec3, frames: f32) {
    let now = dropped.pose.rest().to_vec();
    // A frame ago the hips stood back along the fall, turned back by the spin.
    let mut before = now.clone();
    before[0].translation -= velocity / frames;
    before[0].rotation = quat_from_axis_angle(spin.normalize(), -spin.length() / frames);
    dropped.ragdoll.start(&now, &before, 1.0 / frames, &Mat4::from_translation(place));
}

/// Drops it on `bed` and steps it as [`fall`] does; returns how long it took to sleep.
fn settle(
    dropped: &mut Dropped,
    bed: Bed,
    frames: f32,
    quality: RagdollQuality,
    seconds: f32,
) -> Option<f32> {
    start(dropped, bed, frames);
    fall(dropped, bed, frames, quality, seconds).0
}

/// Steps what's falling on `bed` for at most `seconds`, holding after every frame that nothing has gone into the ground past
/// the deepest skin; returns how long it took to sleep, and how deep its deepest frame ended, in metres.
fn fall(
    dropped: &mut Dropped,
    bed: Bed,
    frames: f32,
    quality: RagdollQuality,
    seconds: f32,
) -> (Option<f32>, f32) {
    let ground = bed.ground();
    let solids = bed.solids(&ground);
    let (mut owner, mut deepest) = (0.0, 0.0_f32);
    while owner < seconds {
        dropped.ragdoll.update(1.0 / frames, &ground, quality);
        owner += 1.0 / frames;
        for shape in &solids {
            let clearance = dropped.ragdoll.clearance(shape);
            assert!(
                clearance > -DEEPEST_SKIN,
                "{bed:?} at {frames} a second, {quality:?}: {clearance} m into {shape:?} at {owner} s"
            );
            deepest = deepest.max(-clearance);
        }
        if let Some(surface) = bed.surface() {
            let above = dropped.ragdoll.clearance(&surface);
            deepest = deepest.max(-above);
            assert!(
                above > -DEEPEST_SKIN,
                "{bed:?} at {frames} a second, {quality:?}: {above} m under it at {owner} s"
            );
        }
        if matches!(bed, Bed::Wall) {
            let behind = dropped.ragdoll.bodies().map(|(middle, _)| middle.z).fold(f32::INFINITY, f32::min);
            assert!(behind > -0.55, "{bed:?}: a body went through the wall, to z = {behind}");
        }
        if dropped.ragdoll.is_asleep() {
            return (Some(owner), deepest);
        }
    }
    (None, deepest)
}

#[test]
fn translating_the_floor_and_the_model_preserves_free_fall() {
    let mut dropped = humanoid();
    let quality = RagdollQuality::DESKTOP_HIGH;
    for thrown in [false, true] {
        for rate in [60, 120, 240] {
            let (mut baseline, mut deepest) = (None, None);
            for y in [0.0, 256.0, 512.0, 1024.0] {
                let plane = RagdollShape::Plane { normal: Vec3::Y, offset: y };
                let mut ground = RagdollGround::new();
                assert!(ground.push(plane));
                let doll = &mut dropped.ragdoll;
                let rest = dropped.pose.rest();
                let dt = 1.0 / rate as f32;
                doll.start(rest, rest, dt, &Mat4::from_translation(Vec3::Y * (y + 2.0)));
                if thrown {
                    let throw = sapphire_ragdoll::DeathFall::shipped().throw(None, &Mat4::IDENTITY);
                    doll.throw(throw.velocity, throw.spin);
                }
                let start = doll.clearance(&plane);
                for _ in 0..rate / 2 {
                    doll.update(dt, &ground, quality);
                    assert!(!doll.is_asleep());
                }
                let fall = start - doll.clearance(&plane);
                let expected = *baseline.get_or_insert(fall);
                assert!(
                    fall > 0.8 && (fall - expected).abs() < 0.01,
                    "{rate} Hz, {y} m, thrown {thrown}: {fall} vs {expected}"
                );
                let (low, high) = doll.swept_bounds(dt);
                assert!(doll.bodies().all(|(at, _)| at.cmpge(low).all() && at.cmple(high).all()));
                let mut clearance = 0.0_f32;
                for _ in 0..rate * 3 {
                    if doll.is_asleep() {
                        break;
                    }
                    doll.update(dt, &ground, quality);
                    clearance = clearance.min(doll.clearance(&plane));
                }
                let expected = *deepest.get_or_insert(clearance);
                assert!(
                    clearance > -UPRIGHT_SKIN && (clearance - expected).abs() < 1e-4,
                    "{rate} Hz, {y} m, thrown {thrown}: {clearance} m vs {expected}"
                );
                assert!(doll.is_asleep(), "{rate} Hz, {y} m, thrown {thrown}");
            }
        }
    }
}

/// Dropped from its place and from 9 heights over it, across a frame's fall, it sleeps within 4 s and 19 times in 20 within
/// 3 s. No drop goes deeper than the deepest skin, and 19 in 20 keep to the skin.
#[test]
fn drops_settle_in_time_and_pass_through_nothing() {
    let mut dropped = humanoid();
    let (mut deep, mut took) = (Vec::new(), Vec::new());
    for bed in Bed::ALL {
        for frames in [30.0, 60.0] {
            for quality in
                [RagdollQuality::DESKTOP_HIGH, RagdollQuality::DESKTOP_LOW, RagdollQuality::MOBILE_LOW]
            {
                for lift in 0..10 {
                    let (place, velocity, spin) = bed.start();
                    let place = place + Vec3::Y * (0.017 * lift as f32);
                    start_at(&mut dropped, place, velocity, spin, frames);
                    let (slept, deepest) = fall(&mut dropped, bed, frames, quality, 4.0);
                    let slept = slept.unwrap_or_else(|| {
                        panic!("{bed:?} at {frames} a second, {quality:?}, {lift}: still moving after 4 s")
                    });
                    took.push(slept);
                    deep.push(deepest);
                }
            }
        }
    }
    let past = deep.iter().filter(|&&deepest| deepest > SKIN).count();
    let most = deep.iter().copied().fold(0.0, f32::max) * 1000.0;
    eprintln!("{past} of {} drops went over 35 mm in, the deepest {most:.1} mm", deep.len());
    assert!(past * 20 <= deep.len(), "{past} of {} went over 35 mm in, the deepest {most:.1} mm", deep.len());
    let late = took.iter().filter(|&&slept| slept > 3.0).count();
    let longest = took.iter().copied().fold(0.0, f32::max);
    eprintln!("{late} of {} drops took over 3 s to sleep, the longest {longest:.2} s", took.len());
    assert!(late * 20 <= took.len(), "{late} of {} took over 3 s, the longest {longest:.2} s", took.len());
}

/// The terrain's landing at Desktop-Low and 30 frames a second, dropped from 1 mm to 16 cm over the terrain, 1 mm apart. That's
/// more than a body landing at up to 4.8 m/s falls in a frame, so it lands in every phase of one. Prints each drop's deepest
/// frame end and holds the worst within [`SKIN`]. Ignored, since it is a measurement: run it in release after a change that
/// moves trajectories, with
/// `cargo test --release -p sapphire_ragdoll --test drops -- --ignored --nocapture a_terrain_landing`.
#[test]
#[ignore = "a sweep of 160 drops: run it after a change that moves trajectories"]
#[expect(clippy::print_stdout, reason = "the sweep's measurement is what it prints")]
fn a_terrain_landing_from_every_height_stays_within_the_skin() {
    let (bed, frames, quality) = (Bed::Terrain, 30.0, RagdollQuality::DESKTOP_LOW);
    let ground = bed.ground();
    let solids = bed.solids(&ground);
    let surface = bed.surface();
    let mut dropped = humanoid();
    let mut worst = (0.0_f32, 0.0_f32);
    for millimetres in 1..=160 {
        let lift = millimetres as f32 * 0.001;
        let (place, velocity, spin) = bed.start();
        let place = Vec3::new(place.x, terrain_height(place.x, place.z) + lift, place.z);
        start_at(&mut dropped, place, velocity, spin, frames);
        let (mut deepest, mut at, mut owner) = (0.0_f32, 0.0, 0.0);
        while owner < 3.0 && !dropped.ragdoll.is_asleep() {
            dropped.ragdoll.update(1.0 / frames, &ground, quality);
            owner += 1.0 / frames;
            for shape in solids.iter().chain(surface.iter()) {
                let depth = -dropped.ragdoll.clearance(shape);
                if depth > deepest {
                    (deepest, at) = (depth, owner);
                }
            }
        }
        println!("{lift:.3} m up: {:.2} mm deep at {at:.3} s", deepest * 1000.0);
        if deepest > worst.0 {
            worst = (deepest, lift);
        }
    }
    println!("worst: {:.2} mm, from {:.3} m up", worst.0 * 1000.0, worst.1);
    assert!(worst.0 < SKIN, "{:.2} mm from {:.3} m up, past the skin", worst.0 * 1000.0, worst.1);
}

#[test]
fn a_frozen_clock_holds_the_pose_to_the_bit() {
    let mut dropped = humanoid();
    start(&mut dropped, Bed::Step, 60.0);
    let ground = Bed::Step.ground();
    for _ in 0..20 {
        dropped.ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
    }
    let mut locals = dropped.pose.rest().to_vec();
    dropped.ragdoll.write_pose(&mut locals);
    let held = locals.iter().map(bits).collect::<Vec<_>>();
    let bodies: Vec<_> = dropped.ragdoll.bodies().collect();
    for _ in 0..120 {
        assert!(!dropped.ragdoll.update(0.0, &ground, RagdollQuality::DESKTOP_HIGH).stepped);
        dropped.ragdoll.write_pose(&mut locals);
    }
    assert_eq!(locals.iter().map(bits).collect::<Vec<_>>(), held, "hitstop moved the pose");
    assert_eq!(dropped.ragdoll.bodies().collect::<Vec<_>>(), bodies);
    // And it goes on falling from there once the clock runs.
    assert!(dropped.ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH).stepped);
}

/// Before a start it steps nothing and writes the rest it was made with, and asleep it steps nothing either.
#[test]
fn nothing_steps_before_a_start_or_while_asleep() {
    let mut dropped = humanoid();
    let (ground, quality) = (Bed::Floor.ground(), RagdollQuality::DESKTOP_LOW);
    assert!(!dropped.ragdoll.update(1.0 / 60.0, &ground, quality).stepped);
    let mut locals = dropped.pose.rest().to_vec();
    dropped.ragdoll.write_pose(&mut locals);
    assert_eq!(locals, dropped.pose.rest());
    assert!(settle(&mut dropped, Bed::Floor, 60.0, quality, 3.0).is_some());
    let asleep: Vec<_> = dropped.ragdoll.bodies().collect();
    for _ in 0..30 {
        assert!(!dropped.ragdoll.update(1.0 / 60.0, &ground, quality).stepped);
    }
    assert_eq!(dropped.ragdoll.bodies().collect::<Vec<_>>(), asleep);
}

/// Each bone, walked from the pose it writes, has its body where the body lies.
#[test]
fn a_written_pose_keeps_the_bodies_where_they_lie() {
    let mut dropped = humanoid();
    let place = Mat4::from_translation(Vec3::Y);
    let rest = dropped.pose.rest().to_vec();
    dropped.ragdoll.start(&rest, &rest, 0.0, &place);
    dropped.ragdoll.throw(Vec3::Z, Vec3::X * -1.5);
    let ground = Bed::Floor.ground();
    for _ in 0..60 {
        dropped.ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
    }
    let mut locals = rest;
    dropped.ragdoll.write_pose(&mut locals);
    let mut frames: Vec<Mat4> = Vec::new();
    for (joint, local) in locals.iter().enumerate() {
        let above = dropped.pose.parent(joint).map_or(place, |parent| frames[parent]);
        frames.push(
            above * Mat4::from_scale_rotation_translation(local.scale, local.rotation, local.translation),
        );
    }
    for (index, ((middle, _), body)) in dropped.ragdoll.bodies().zip(&dropped.profile.bodies).enumerate() {
        let drawn = frames[usize::from(body.joint)].transform_point3(body.offset);
        // The root's place is its body's. The rest keep their bones' lengths, so they can sit a little off.
        let slack = if index == 0 { 1e-4 } else { 0.02 };
        assert!(drawn.distance(middle) < slack, "body {index}: {drawn} against {middle}");
    }
}

/// Moved over next to no time it starts still, however far it was placed from where it stood, and an update as short
/// steps nothing.
#[test]
fn unusably_short_intervals_start_still_and_hold_the_pose() {
    let mut dropped = humanoid();
    let (ground, quality) = (Bed::Floor.ground(), RagdollQuality::DESKTOP_HIGH);
    let rest = dropped.pose.rest().to_vec();
    let tiny = f32::from_bits(1);
    for at in [Mat4::from_translation(Vec3::Y), Mat4::from_translation(Vec3::ONE)] {
        let ragdoll = &mut dropped.ragdoll;
        ragdoll.start_moving(&rest, &rest, tiny, &at, &Mat4::IDENTITY);
        let stood: Vec<_> = ragdoll.bodies().collect();
        assert!(!ragdoll.update(tiny, &ground, quality).stepped);
        assert_eq!(ragdoll.bodies().collect::<Vec<_>>(), stood);
        assert!(ragdoll.update(1.0 / 60.0, &ground, quality).stepped);
        // It falls 3 mm, or is held, and no more.
        for ((from, _), (to, turn)) in stood.into_iter().zip(ragdoll.bodies()) {
            assert!(turn.is_finite() && from.distance(to) < 0.02, "{from} to {to}");
        }
    }
}

/// The settled drop on the step at Desktop-High's quality and 60 frames a second, hashed (FNV-1a 64) over the bits of
/// the pose it writes. A change to the solver, the humanoid's profile or the drop moves it, and says so.
///
/// Linux and Windows must agree. arm64 and x86-64 do too, but nothing promises it: if a change to the solver parts
/// them, give each its own value.
#[test]
fn a_settled_drop_is_the_same_bytes_everywhere() {
    const SETTLED: u64 = 0x6d8c_06d6_663f_d0a4;

    let mut dropped = humanoid();
    let slept = settle(&mut dropped, Bed::Step, 60.0, RagdollQuality::DESKTOP_HIGH, 3.0);
    assert!(slept.is_some());
    let mut locals = dropped.pose.rest().to_vec();
    dropped.ragdoll.write_pose(&mut locals);
    let hash = locals.iter().flat_map(bits).fold(0xcbf2_9ce4_8422_2325_u64, |hash, word| {
        word.to_le_bytes()
            .iter()
            .fold(hash, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3))
    });
    let arch = std::env::consts::ARCH;
    assert_eq!(hash, SETTLED, "the settled drop on {arch} moved: {hash:#018x}, slept at {slept:?} s");
}

/// Every frame's pose as `dropped` falls on `bed` until it sleeps, as bits.
fn fall_bits(dropped: &mut Dropped, bed: Bed, frames: f32) -> Vec<[u32; 10]> {
    start(dropped, bed, frames);
    let ground = bed.ground();
    let mut locals = dropped.pose.rest().to_vec();
    let mut out = Vec::new();
    for _ in 0..(4.0 * frames) as u32 {
        dropped.ragdoll.update(1.0 / frames, &ground, RagdollQuality::DESKTOP_HIGH);
        dropped.ragdoll.write_pose(&mut locals);
        out.extend(locals.iter().map(bits));
        if dropped.ragdoll.is_asleep() {
            return out;
        }
    }
    panic!("{bed:?} at {frames} a second: it never slept");
}

/// A fall is the same bits in a new ragdoll, and in one that fell somewhere else before.
#[test]
fn a_fall_is_the_same_bits_whatever_came_before_it() {
    let mut used = humanoid();
    for bed in Bed::ALL {
        for frames in [60.0, 30.0] {
            let first = fall_bits(&mut humanoid(), bed, frames);
            fall_bits(&mut used, Bed::Wall, 30.0);
            // And one it's taken out of midway.
            start(&mut used, Bed::Terrain, 60.0);
            for _ in 0..40 {
                used.ragdoll.update(1.0 / 60.0, &Bed::Terrain.ground(), RagdollQuality::MOBILE_LOW);
            }
            assert!(fall_bits(&mut used, bed, frames) == first, "{bed:?} at {frames} a second");
        }
    }
}

/// 2 km from the world's origin a fall plays as it does beside it.
#[test]
fn a_fall_far_from_the_origin_plays_as_it_does_beside_it() {
    let mut dropped = humanoid();
    // Places `f32` has exactly at both ends, so that the two falls start alike.
    let place = Vec3::new(-0.25, 0.25, 0.0);
    let step = |away: Vec3| {
        let mut ground = RagdollGround::new();
        ground.push(FLOOR);
        ground.push(RagdollShape::Box {
            center: Vec3::new(3.0, 0.125, 0.0) + away,
            rotation: Quat::IDENTITY,
            half_extents: Vec3::new(3.0, 0.125, 3.0),
        });
        ground
    };
    let mut fall = |away: Vec3| {
        let ground = step(away);
        let rest = dropped.pose.rest().to_vec();
        dropped.ragdoll.start(&rest, &rest, 0.0, &Mat4::from_translation(place + away));
        dropped.ragdoll.throw(Vec3::new(1.5, 0.0, 0.5), Vec3::Z * -1.5);
        let mut middles: Vec<Vec3> = Vec::new();
        while !dropped.ragdoll.is_asleep() {
            assert!(middles.len() < 240 * 14, "{away}: it never slept");
            dropped.ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
            middles.extend(dropped.ragdoll.bodies().map(|(middle, _)| middle - away));
        }
        middles
    };
    let here = fall(Vec3::ZERO);
    let there = fall(Vec3::new(2048.0, 0.0, -2048.0));
    assert_eq!(here.len(), there.len(), "they sleep on the same frame");
    let apart = here.iter().zip(&there).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
    assert!(apart < 1e-3, "{apart} m apart");
}

/// A shape too large for the solver is left out and counted, and the rest of the ground still holds.
#[test]
fn a_shape_too_large_is_left_out_alone() {
    let mut dropped = humanoid();
    start_at(&mut dropped, Vec3::Y, Vec3::ZERO, Vec3::X, 60.0);
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Sphere { center: Vec3::NEG_Y * 3e5, radius: 2e5 });
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    let ragdoll = &mut dropped.ragdoll;
    assert_eq!(ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH).shapes_dropped, 1);
    for _ in 0..120 {
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
    }
    assert!(middle_height(ragdoll) > 0.0, "{}", middle_height(ragdoll));
}

/// How far a joint is past its limit, in degrees: of a cone, the least turn that would have its child within, which is
/// what there is to see of it. Near a half turn of swing a twist says little by itself, since a wide one hardly moves
/// the limb. Of an elbow or a knee, the furthest that its bend, its stray and its turn are past theirs. `parent` and
/// `child` are their segments' turns.
#[allow(
    clippy::disallowed_methods,
    reason = "a test measures with std's trigonometry, apart from what it tests"
)]
fn past_limit(limit: &JointLimit, parent: Quat, child: Quat) -> f32 {
    let (axis, beside, rest, (most, low, high)) = match *limit {
        JointLimit::SwingTwist {
            twist_axis, swing_axis, reference, swing: [_, swing, ..], twist, ..
        } => (twist_axis, swing_axis, reference, (swing, twist[0], twist[1])),
        JointLimit::Hinge { axis, along, reference, range, slack, turn, .. } => {
            let from = (parent * Quat::from_array(reference)).conjugate() * child;
            let [axis, along] = [axis, along].map(|axis| Vec3::from(axis).as_dvec3());
            let is = Turn::of_hinge(from.as_dquat(), axis, along);
            let past = [(is.swing[0], range), (is.swing[1], [-slack, slack]), (is.twist, turn)]
                .map(|(is, [least, most])| (f64::from(least) - is).max(is - f64::from(most)));
            return past.into_iter().fold(0.0, f64::max).to_degrees() as f32;
        }
        JointLimit::Wrist { .. } | JointLimit::Free => panic!("no joint of a ragdoll's"),
    };
    let (axis, beside) = (Vec3::from(axis), Vec3::from(beside));
    let parent = parent * Quat::from_array(rest);
    let [a, b] = [parent * axis, child * axis].map(Vec3::normalize);
    let swung = a.cross(b).length().atan2(a.dot(b));
    let reference = parent * beside;
    let undone = Quat::from_rotation_arc(b, a) * (child * beside);
    let across = |v: Vec3| v - a * a.dot(v);
    let (from, to) = (across(reference), across(undone));
    let twist = from.cross(to).dot(a).atan2(from.dot(to));
    let wrapped = |by: f32| by.sin().atan2(by.cos()).abs();
    let twisted =
        if (low..=high).contains(&twist) { 0.0 } else { wrapped(twist - low).min(wrapped(twist - high)) };
    let (along, out) = ((0.5 * swung).cos() * (0.5 * twisted).cos(), (0.5 * swung).sin());
    let nearest = out.atan2(along).clamp(0.0, 0.5 * most);
    (2.0 * (along * nearest.cos() + out * nearest.sin()).clamp(-1.0, 1.0).acos()).to_degrees()
}

/// Thrown at every bed 12 ways, at every tier's quality: how far past its limits any joint goes as it falls and as it
/// lies. An arm caught under a chest is what goes furthest.
#[test]
fn joints_keep_to_their_limits() {
    let mut dropped = humanoid();
    let mut random = Pcg32::new(0x11_31, 3);
    let (mut falls, mut frames, mut over, mut bent) = (0_u32, 0_u32, 0_u32, 0_u32);
    let (mut worst, mut lying) = (0.0_f32, 0.0_f32);
    for bed in Bed::ALL {
        let ground = bed.ground();
        for way in 0..12 {
            let mut range = |most: f32| most * (2.0 * random.unit_f32() - 1.0);
            let velocity = Vec3::new(range(4.0), range(1.5), range(4.0));
            let spin = Vec3::new(range(5.0), range(3.0), range(5.0));
            let (place, ..) = bed.start();
            for quality in
                [RagdollQuality::DESKTOP_HIGH, RagdollQuality::DESKTOP_LOW, RagdollQuality::MOBILE_LOW]
            {
                start_at(&mut dropped, place + Vec3::Y * 0.2, velocity, spin, 60.0);
                loop {
                    dropped.ragdoll.update(1.0 / 60.0, &ground, quality);
                    let bodies = &dropped.profile.bodies;
                    // What lies between two bodies, the neck, stays as it rests, so the chest turns as it does.
                    let turns = dropped.ragdoll.bodies().zip(bodies);
                    let turns: Vec<Quat> =
                        turns.map(|((_, turn), body)| turn * body.turn.conjugate()).collect();
                    let past = dropped.profile.joints.iter().fold(0.0, |most, joint| {
                        let [parent, child] = [joint.parent, joint.child].map(usize::from);
                        let id = dropped.body.segment_of_joint(bodies[child].joint).expect("a segment");
                        let limit = &dropped.body.segment(id).limit;
                        f32::max(most, past_limit(limit, turns[parent], turns[child]))
                    });
                    frames += 1;
                    over += u32::from(past > 20.0);
                    worst = worst.max(past);
                    if dropped.ragdoll.is_asleep() {
                        lying = lying.max(past);
                        bent += u32::from(past > 5.0);
                        falls += 1;
                        break;
                    }
                    assert!(frames < 200_000, "{bed:?}, throw {way}: never slept");
                }
            }
        }
    }
    let share = over as f32 / frames as f32;
    assert!(
        worst < 32.0 && share < 0.0015 && lying < 9.0 && bent * 50 <= falls,
        "worst {worst}°, over 20° in {share} of {frames} frames; at rest {lying}°, over 5° in {bent} of {falls} falls"
    );
}

/// A limb never rests in another: of the capsules (all but the feet, the hands and the trunk's boxes), those that
/// aren't jointed and start apart end so, within 2 cm.
#[test]
fn limbs_rest_beside_each_other() {
    let mut dropped = humanoid();
    let profile = &dropped.profile;
    let capsules: Vec<_> = profile
        .bodies
        .iter()
        .map(|body| match body.shape {
            BodyShape::Capsule { half_height, radius } => Some((half_height, radius)),
            BodyShape::Box { .. } => None,
        })
        .collect();
    let ends = |ragdoll: &Ragdoll| {
        let ends = ragdoll.bodies().zip(&capsules).map(|((middle, turn), capsule)| {
            capsule.map(|(half, radius)| {
                (middle - turn * Vec3::Y * half, middle + turn * Vec3::Y * half, radius)
            })
        });
        ends.collect::<Vec<_>>()
    };
    let depth = |ends: &[Option<(Vec3, Vec3, f32)>], a: usize, b: usize| {
        let (Some(a), Some(b)) = (ends[a], ends[b]) else { return 0.0 };
        let mut nearest = f32::INFINITY;
        for (i, j) in (0..17 * 17).map(|k| ((k % 17) as f32 / 16.0, (k / 17) as f32 / 16.0)) {
            nearest = nearest.min(a.0.lerp(a.1, i).distance(b.0.lerp(b.1, j)));
        }
        a.2 + b.2 - nearest
    };
    let count = capsules.len();
    let rest = dropped.pose.rest().to_vec();
    dropped.ragdoll.start(&rest, &rest, 0.0, &Mat4::IDENTITY);
    let standing = ends(&dropped.ragdoll);
    let pairs: Vec<_> = (0..count)
        .flat_map(|a| (0..a).map(move |b| (a, b)))
        .filter(|&(a, b)| depth(&standing, a, b) <= 0.0)
        .collect();
    assert!(pairs.len() > 20, "{} pairs", pairs.len());
    let mut random = Pcg32::new(0x11b5, 3);
    for fall in 0..24 {
        let mut any = || random.unit_f32() * 2.0 - 1.0;
        let (velocity, spin) = (Vec3::new(any(), any(), any()) * 2.0, Vec3::new(any(), any(), any()) * 5.0);
        let bed = Bed::ALL[fall % Bed::ALL.len()];
        dropped.ragdoll.start(&rest, &rest, 0.0, &Mat4::from_translation(bed.start().0));
        dropped.ragdoll.throw(velocity, spin);
        let ground = bed.ground();
        for _ in 0..240 {
            dropped.ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::MOBILE_LOW);
        }
        assert!(dropped.ragdoll.is_asleep(), "fall {fall} on {bed:?}");
        let lying = ends(&dropped.ragdoll);
        for &(a, b) in &pairs {
            let depth = depth(&lying, a, b);
            assert!(depth < 0.02, "fall {fall} on {bed:?}: bodies {a} and {b} are {depth} m in each other");
        }
    }
}

/// The ground comes up through a character as it lies or falls (a terrain changed under it), or it dies standing some way
/// in: no body's middle ends under. A triangle's front is all that holds a body, and it holds one a little behind too.
#[test]
fn ground_that_comes_up_through_it_lifts_it_out() {
    let grid = |height: f32| {
        let mut ground = RagdollGround::new();
        for (i, j) in (0..64).map(|square| ((square % 8 - 4) as f32, (square / 8 - 4) as f32)) {
            let at = |x: f32, z: f32| Vec3::new(i + x, height, j + z);
            let [a, b, c, d] = [at(0.0, 0.0), at(0.0, 1.0), at(1.0, 1.0), at(1.0, 0.0)];
            ground.push(RagdollShape::Triangle { a, b, c });
            ground.push(RagdollShape::Triangle { a, b: c, c: d });
        }
        assert_eq!(ground.dropped(), 0);
        ground
    };
    let (flat, quality) = (grid(0.0), RagdollQuality::DESKTOP_HIGH);
    let mut dropped = humanoid();
    let rest = dropped.pose.rest().to_vec();
    let ragdoll = &mut dropped.ragdoll;
    let mut random = Pcg32::new(0x6c, 9);
    for (sunk, raised) in [(0.0, 0.06), (0.0, 0.1), (0.1, 0.0)] {
        let after = grid(raised);
        for fall in 0..30 {
            let mut range = |most: f32| most * (2.0 * random.unit_f32() - 1.0);
            let place = Vec3::new(range(0.5), -sunk, range(0.5));
            let turn = quat_from_axis_angle(Vec3::Y, range(3.0));
            ragdoll.start(&rest, &rest, 0.0, &Mat4::from_rotation_translation(turn, place));
            ragdoll
                .throw(Vec3::new(range(2.0), 0.0, range(2.0)), Vec3::new(range(3.0), range(3.0), range(3.0)));
            for frame in 0..300 {
                // One asleep steps no more, whatever its ground does.
                assert!(frame != 45 || !ragdoll.is_asleep(), "fall {fall} sleeps too soon to tell");
                ragdoll.update(1.0 / 60.0, if frame < 45 { &flat } else { &after }, quality);
            }
            let low = ragdoll.bodies().map(|(middle, _)| middle.y).fold(f32::INFINITY, f32::min) - raised;
            assert!(
                low > 0.0,
                "started {sunk} m in, raised {raised} m, fall {fall}: a middle ends at {low} m"
            );
        }
    }
}

/// The solver takes the inertia of a body too light to tell from a point for a big sphere's, and the body would hardly
/// turn. Such a ragdoll isn't made, or started: its pose stays the one it was given.
#[test]
fn a_ragdoll_too_small_for_the_solver_never_starts() {
    let mut dropped = humanoid();
    let rest = dropped.pose.rest().to_vec();
    let mut locals = rest.clone();
    let ground = Bed::Floor.ground();
    // A tenth of a character is still well above it, and ten times one below the solver's most.
    for (scale, starts) in [(1.0, true), (0.1, true), (10.0, true), (0.001, false)] {
        let place = Mat4::from_scale(Vec3::splat(scale));
        dropped.ragdoll.start(&rest, &rest, 0.0, &place);
        assert_eq!(dropped.ragdoll.is_started(), starts, "scaled by {scale}");
        let work = dropped.ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
        assert_eq!(work.stepped, starts, "scaled by {scale}");
        dropped.ragdoll.write_pose(&mut locals);
        assert!(locals.iter().all(|local| local.translation.is_finite() && local.rotation.is_finite()));
        if !starts {
            assert!(locals.iter().zip(&rest).all(|(a, b)| bits(a) == bits(b)));
        }
    }
}

/// Ten minutes of the owner's clock in drops each unlike the last, from a seeded generator: a bed, a
/// frame rate (30 or 60), a tier's quality, where it stands, and a throw and spin; every third one thrown
/// again without a start, while it falls or after it sleeps. No body becomes NaN, none passes through,
/// every drop sleeps, and nothing grows (the allocation test in `tests/allocations.rs` holds that no frame
/// allocates). About 2 s in a debug build, so it runs with the rest.
#[test]
fn ten_minutes_of_drops_stay_finite_and_on_the_ground() {
    let mut dropped = humanoid();
    let mut random = Pcg32::new(0xa10, 7);
    let between = |random: &mut Pcg32, low: f32, high: f32| low + (high - low) * random.unit_f32();
    let (mut drops, mut owner) = (0_u32, 0.0_f32);
    let mut locals = dropped.pose.rest().to_vec();
    let qualities = [RagdollQuality::DESKTOP_HIGH, RagdollQuality::DESKTOP_LOW, RagdollQuality::MOBILE_LOW];
    while owner < 600.0 {
        let bed = Bed::ALL[random.below(Bed::ALL.len() as u32) as usize];
        let frames = [30.0, 60.0][random.below(2) as usize];
        let quality = qualities[random.below(qualities.len() as u32) as usize];
        let (place, _, _) = bed.start();
        let place = place + Vec3::new(between(&mut random, -0.3, 0.3), 0.0, between(&mut random, -0.2, 0.2));
        let velocity = Vec3::new(
            between(&mut random, -2.0, 2.0),
            between(&mut random, -0.5, 1.5),
            between(&mut random, -2.0, 2.0),
        );
        let spin = Vec3::new(
            between(&mut random, -3.0, 3.0),
            between(&mut random, -1.0, 1.0),
            between(&mut random, -3.0, 3.0),
        );
        let now = dropped.pose.rest().to_vec();
        dropped.ragdoll.start(&now, &now, 0.0, &Mat4::from_translation(place));
        dropped.ragdoll.throw(velocity, spin);
        // Thrown again, without a start: mid-fall, or once it sleeps.
        let again = drops % 3 == 2;
        let (mut seconds, mut thrown) = (0.0_f32, false);
        let ground = bed.ground();
        let solids = bed.solids(&ground);
        while !dropped.ragdoll.is_asleep() || (again && !thrown) {
            if again && !thrown && (dropped.ragdoll.is_asleep() || seconds > 0.4 && random.below(2) == 0) {
                dropped.ragdoll.throw(velocity * -0.5, spin * 0.5);
                thrown = true;
            }
            dropped.ragdoll.update(1.0 / frames, &ground, quality);
            seconds += 1.0 / frames;
            for shape in &solids {
                let clearance = dropped.ragdoll.clearance(shape);
                assert!(
                    clearance > -DEEPEST_SKIN,
                    "drop {drops} on {bed:?} at {quality:?}: {clearance} m into {shape:?}"
                );
            }
            if let Some(surface) = bed.surface() {
                let above = dropped.ragdoll.clearance(&surface);
                assert!(above > -DEEPEST_SKIN, "drop {drops} on {bed:?} at {quality:?}: {above} m under it");
            }
            assert!(seconds < 8.0, "drop {drops} on {bed:?} at {frames} a second, {quality:?} didn't sleep");
        }
        owner += seconds;
        dropped.ragdoll.write_pose(&mut locals);
        assert!(locals.iter().all(|local| local.translation.is_finite() && local.rotation.is_finite()));
        drops += 1;
    }
    assert!(drops > 100, "{drops} drops in ten minutes");
}

/// Off the end of a ramp (the reviews of M6 A10): a drop that slides down a 45° ramp for over a second
/// and leaves it into the air, its low end 6 m over the floor, falls at full speed and sleeps lying on
/// the floor, never frozen or slowed in the air by the time it spent on the ramp.
#[test]
fn a_drop_that_slides_off_sleeps_on_the_ground_not_in_the_air() {
    let mut dropped = humanoid();
    let slope = std::f32::consts::FRAC_PI_4;
    let turn = quat_from_axis_angle(Vec3::X, slope);
    let (normal, down) = (turn * Vec3::Y, turn * Vec3::Z);
    // Its top face's low end 6 m over the floor, 4 m down the slope from its high end.
    let low_end = Vec3::new(0.0, 6.0, 0.0);
    let half = Vec3::new(1.0, 0.1, 2.0);
    let ramp = RagdollShape::Box {
        center: low_end - down * half.z - normal * half.y,
        rotation: turn,
        half_extents: half,
    };
    let mut ground = RagdollGround::new();
    ground.push(FLOOR);
    ground.push(ramp);
    for (frames, quality) in [(60.0, RagdollQuality::DESKTOP_HIGH), (30.0, RagdollQuality::MOBILE_LOW)] {
        // Lying on its back along the ramp, feet first down it, its head 0.2 m down from the high end.
        let lying = Mat4::from_rotation_translation(
            quat_from_axis_angle(Vec3::X, slope - std::f32::consts::FRAC_PI_2),
            low_end - down * (2.0 * half.z - 0.2 - 1.75) + normal * 0.2,
        );
        let now = dropped.pose.rest().to_vec();
        dropped.ragdoll.start(&now, &now, 0.0, &lying);
        dropped.ragdoll.throw(down, Vec3::ZERO);
        let (mut seconds, mut on_ramp, mut aloft) = (0.0_f32, 0.0_f32, 0.0_f32);
        let mut was = middle_height(&dropped.ragdoll);
        // Its fall speed once clear of the ramp's edge, and when; then what it gained since against g·t.
        let (mut clear, mut gained) = (None, 0.0_f32);
        while !dropped.ragdoll.is_asleep() {
            dropped.ragdoll.update(1.0 / frames, &ground, quality);
            seconds += 1.0 / frames;
            assert!(seconds < 8.0, "{quality:?}: never slept");
            let now = middle_height(&dropped.ragdoll);
            let falling = (was - now) * frames;
            if dropped.ragdoll.clearance(&ramp) < 0.05 {
                on_ramp = seconds;
            } else if dropped.ragdoll.clearance(&FLOOR) > 0.05 {
                aloft += 1.0 / frames;
                match clear {
                    None if aloft >= 0.2 => clear = Some((aloft, falling)),
                    Some((since, speed)) if aloft - since >= 0.2 => {
                        gained = (falling - speed) / (GRAVITY * (aloft - since));
                    }
                    _ => {}
                }
            }
            was = now;
        }
        assert!(on_ramp > 1.0, "{quality:?}: off the ramp at {on_ramp} s, too soon to show anything");
        assert!(aloft > 0.5, "{quality:?}: {aloft} s in the air");
        assert!(gained > 0.8, "{quality:?}: its fall gained {gained} of g·t by its landing");
        let lowest = dropped.ragdoll.clearance(&FLOOR);
        assert!(
            lowest < 0.01 && lowest > -SKIN,
            "{quality:?}: slept at {seconds} s with its lowest point {lowest} m from the floor"
        );
    }
}

/// The mean height of its bodies' middles.
fn middle_height(ragdoll: &Ragdoll) -> f32 {
    let bodies = ragdoll.bodies();
    let count = bodies.len() as f32;
    bodies.map(|(middle, _)| middle.y).sum::<f32>() / count
}

/// A transform's bits.
fn bits(transform: &Transform) -> [u32; 10] {
    let [tx, ty, tz] = transform.translation.to_array();
    let [rx, ry, rz, rw] = transform.rotation.to_array();
    let [sx, sy, sz] = transform.scale.to_array();
    [tx, ty, tz, rx, ry, rz, rw, sx, sy, sz].map(f32::to_bits)
}

/// A skeleton authored in centimetres under a root scaled to metres is the same size in the model, so its
/// bodies are too: it falls and comes to rest as the one authored in metres does.
#[test]
fn a_skeleton_scaled_at_its_root_falls_as_one_in_metres() {
    let scaled = |scale: f32| {
        let (mut skeleton, bones) = humanoid::humanoid(0);
        for (joint, rest) in skeleton.rest.iter_mut().enumerate() {
            if joint == 0 {
                rest.scale = [scale; 3];
            } else {
                rest.translation = rest.translation.map(|along| along / scale);
            }
        }
        on(&skeleton, &bones)
    };
    let mut metres = scaled(1.0);
    start(&mut metres, Bed::Floor, 60.0);
    let above = metres.ragdoll.clearance(&FLOOR);
    assert!(settle(&mut metres, Bed::Floor, 60.0, RagdollQuality::DESKTOP_HIGH, 3.0).is_some());
    let lying = middle_height(&metres.ragdoll);
    for scale in [0.01, 100.0] {
        let mut dropped = scaled(scale);
        start(&mut dropped, Bed::Floor, 60.0);
        let scaled_above = dropped.ragdoll.clearance(&FLOOR);
        assert!((scaled_above - above).abs() < 1e-3, "scaled by {scale}: {scaled_above} m up, not {above}");
        assert_eq!(dropped.ragdoll.segments(), metres.ragdoll.segments(), "scaled by {scale}");
        let slept = settle(&mut dropped, Bed::Floor, 60.0, RagdollQuality::DESKTOP_HIGH, 3.0);
        assert!(slept.is_some(), "scaled by {scale}, it never settled");
        let scaled_lying = middle_height(&dropped.ragdoll);
        assert!(scaled_lying > 0.5 * lying, "scaled by {scale}, it lies {scaled_lying} m up, not {lying}");
    }
}
