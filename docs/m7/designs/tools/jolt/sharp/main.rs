//! Public M6 differential. Only this driver links the engine.
mod compat;

use compat::One;
use glam::{Quat, Vec3};
use sapphire_physics::*;

const STATIC: ColliderId = ColliderId(7);
const BODY: BodyId = BodyId(13);
const TARGET: HitTarget = HitTarget::Static(STATIC);
const FILTER: QueryFilter = QueryFilter::new(GroupMask::ALL);
const N: usize = 10_000;

fn bits(v: Vec3) -> [u32; 3] {
    assert!(v.is_finite());
    v.to_array().map(f32::to_bits)
}

fn hit((axis, point, value, inside): compat::Hit) -> ([u32; 3], [u32; 3], u32, bool) {
    assert!(value.is_finite());
    (bits(axis), bits(point), value.to_bits(), inside)
}

fn check(pair: One, motion: Vec3, range: f32, skin: f32) -> [bool; 7] {
    let mut world = PhysicsWorld::new(
        vec![StaticCollider {
            id: STATIC,
            shape: StaticShape::Convex(Shape::Box {
                half_extents: pair.half,
            }),
            pose: Pose::new(pair.center, pair.rotation),
            memberships: GroupMask::ALL,
        }],
        1,
    )
    .unwrap();
    let capsule = Shape::Capsule {
        half_height: pair.h,
        radius: pair.r,
    };
    let pose = Pose::new(pair.pos, pair.orientation);
    let mut out = [HitTarget::Body(BODY)];
    let result = world.overlap(&capsule, pose, &FILTER, &mut out);
    let overlaps = pair.overlap();
    assert_eq!(
        (result.found, result.written),
        (overlaps as usize, overlaps as usize)
    );
    if overlaps {
        assert_eq!(out[0], TARGET);
    }

    let contact = world.penetration(&capsule, pose, &FILTER).map(|c| {
        assert_eq!(c.target, TARGET);
        (c.normal, c.point, c.depth)
    });
    let depth = |(n, p, d)| hit((n, p, d, false));
    assert_eq!(contact.map(depth), pair.contact().map(depth));

    let cast = world.cast_shape(&capsule, pose, motion, range, &FILTER);
    world
        .add_body(BodyDesc {
            id: BODY,
            shape: capsule,
            pose,
            groups: CollisionGroups::new(GroupMask::ALL, GroupMask::ALL),
        })
        .unwrap();
    let body = world.cast_body(BODY, Vec3::ZERO, motion, range).unwrap();
    for (actual, mover) in [(cast, false), (body, true)] {
        let expected = pair.cast(motion, range, mover);
        let fields = actual.map(|c| {
            assert_eq!(c.target, TARGET);
            (
                hit((c.normal, c.point, c.distance, c.started_overlapping)),
                c.fraction.to_bits(),
            )
        });
        assert_eq!(
            fields,
            expected.map(|h| {
                let fraction = if range > 0. { h.2 / range } else { 0. };
                (hit(h), fraction.to_bits())
            }),
            "cast mover={mover}"
        );
    }
    let moved = world
        .move_and_collide(
            BODY,
            motion,
            &MoveOptions {
                skin,
                max_sweeps: 1,
            },
        )
        .unwrap();
    let (pos, push, remaining, started, unresolved, first) = pair.single_move(motion, skin);
    let stored = world.body_pose(BODY).unwrap();
    assert_eq!(bits(stored.position), bits(pos));
    assert_eq!(
        stored.rotation.to_array().map(f32::to_bits),
        pair.orientation.to_array().map(f32::to_bits)
    );
    assert_eq!(bits(moved.position), bits(pos));
    assert_eq!(bits(moved.moved), bits(pos - pair.pos));
    assert_eq!(bits(moved.overlap_push), bits(push));
    assert_eq!(bits(moved.remaining), bits(remaining));
    assert_eq!(
        (moved.started_overlapping(), moved.still_overlapping),
        (started, unresolved)
    );
    assert_eq!(moved.hits().len(), first.is_some() as usize);
    assert_eq!(
        moved.hits().first().map(|h| {
            assert_eq!(h.target, TARGET);
            hit((h.normal, h.point, h.fraction, h.started_overlapping))
        }),
        first.map(hit)
    );
    [
        overlaps,
        contact.is_some(),
        cast.is_some(),
        body.is_some(),
        started,
        first.is_some(),
        unresolved,
    ]
}

struct Sequence(u32);
impl Sequence {
    fn word(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    fn sign(&mut self) -> f32 {
        if self.word() & 1 == 0 { 1. } else { -1. }
    }
    fn u(&mut self) -> f32 {
        (self.word() >> 8) as f32 / 16_777_216.
    }
    fn any(&mut self) -> f32 {
        self.u() * 2. - 1.
    }
    fn vector(&mut self) -> Vec3 {
        Vec3::new(self.any(), self.any(), self.any())
    }
    fn rot(&mut self) -> Quat {
        let v = self.vector();
        Quat::from_xyzw(v.x, v.y, v.z, self.any()).normalize()
    }
    fn extent(&mut self) -> f32 {
        let a = [
            0.001, 0.002, 0.005, 0.015, 0.03, 0.0625, 0.125, 0.25, 0.5, 1., 1.5, 3., 10., 30., 64.,
            100.,
        ];
        a[(self.word() & 15) as usize]
    }
    fn tiny(&mut self) -> f32 {
        let j = 12 + self.word() % 19;
        self.sign() / (1 << j) as f32
    }
}

const LABEL: [&str; 10] = [
    "axis", "free", "tilted", "rotated", "thin", "parallel", "remote", "corners", "small", "long",
];

fn scene(mode: &str, i: usize, rng: &mut Sequence) -> (One, Vec3, f32, f32) {
    let (mut h, mut r, mut half) = (0.5, 0.3, Vec3::ONE);
    let mut center = Vec3::ZERO;
    let mut rotation = Quat::IDENTITY;
    let mut orientation = Quat::IDENTITY;
    let mut off = rng.vector() * 1.8;
    let mut skin = 0.01;
    let mut range = 2.5;
    match mode {
        "axis" => {
            off = match i % 13 {
                0 => Vec3::new(1.2898985, 0., 1.0776781),
                1 => Vec3::new(1.2, 0., 1.2),
                2 => Vec3::new(1.3, 0., 0.),
                3 => Vec3::new(1.2, 0.01, 1.2),
                4 => Vec3::ZERO,
                5 => Vec3::new(1.0000005, 0., 1.0000005),
                6 => Vec3::new(1.000001, 0., 1.000001),
                7 => Vec3::new(1.3002007, 0., 1.0004342),
                8 => Vec3::new(off.x, 0., off.x),
                9 => Vec3::new(off.x, off.y, off.x),
                10 => Vec3::new(off.x, 0., 0.),
                _ => {
                    let a = rng.vector();
                    let n = Vec3::new(a.x.abs(), 0., a.z.abs()).normalize_or(Vec3::X);
                    Vec3::new(1., 0., 1.) + n * (r + rng.any() * 0.0003)
                }
            }
        }
        "free" => {}
        "tilted" => rotation = Quat::from_xyzw(0.8, 0., 0., 0.6),
        "rotated" => {
            rotation = rng.rot();
            orientation = rng.rot();
        }
        _ => {
            half = Vec3::new(rng.extent(), rng.extent(), rng.extent());
            h = rng.extent().min(5.);
            r = rng.extent().min(1.5);
            rotation = rng.rot();
            orientation = rng.rot();
            center = rng.vector() * 64.;
            range = rng.extent();
            skin = if i % 3 == 0 { 0. } else { 0.01 };
            match mode {
                "thin" => {
                    half = Vec3::new(0.001, 100., 100.);
                }
                "parallel" => {
                    orientation = rotation
                        * Quat::from_xyzw(rng.tiny(), rng.tiny(), rng.tiny(), 1.).normalize()
                }
                "remote" => center = rng.vector() * 16_000.,
                "corners" => {
                    rotation = Quat::IDENTITY;
                    orientation = Quat::IDENTITY;
                    center = Vec3::ZERO;
                }
                "small" => {
                    half = Vec3::splat(0.001);
                    h = 0.001;
                    r = 0.001;
                }
                "long" => {
                    h = rng.extent().max(10.);
                    r = 0.002;
                }
                _ => unreachable!(),
            }
            let axis = rotation.inverse() * (orientation * Vec3::Y);
            let offset = rng.vector();
            let k = i % 3;
            // Draw the perturbation on every iteration to keep the RNG stream fixed.
            let face = half[k] + axis[k].abs() * h + r + rng.tiny();
            let local = match i % 7 {
                0 => offset * half,
                1 => offset.signum() * (half + rng.tiny()),
                2 => offset.signum() * half + offset.normalize_or(Vec3::X) * (r + rng.tiny()),
                3 => offset * (half + Vec3::splat(h + r)),
                4 => Vec3::ZERO,
                _ => {
                    let mut p = offset * half;
                    p[k] = offset[k].signum() * face;
                    p
                }
            };
            off = rotation * local;
        }
    }
    let x = One {
        center,
        rotation,
        half,
        pos: center + off,
        orientation,
        h,
        r,
    };
    let motion = match i % 9 {
        0 => -off,
        1 => off,
        2 => Vec3::ZERO,
        3 => Vec3::Y,
        4 => Vec3::new(1., 0., -1.),
        5 => Vec3::new(-0.0009, 0., 1.),
        6 => Vec3::new(-0.001, 0., 1.),
        7 => Vec3::new(off.z, off.x, -off.y),
        _ => rng.vector() * 5.,
    };
    (x, motion, range, skin)
}

// Two physically opposite cases share the same M6 answers. Keep them
// separate from the generated coverage counts.
fn check_limitations() {
    let outside = One {
        center: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        orientation: Quat::IDENTITY,
        half: Vec3::splat(0.001),
        pos: Vec3::new(0.01, 0., 0.01),
        h: 0.01,
        r: 0.01,
    };
    let inside = One {
        half: Vec3::new(50., 0.02, 0.02),
        pos: Vec3::new(12.5, 0., 0.),
        h: 0.002,
        r: 0.005,
        ..outside
    };
    for pair in [outside, inside] {
        let [overlap, penetration, ..] = check(pair, Vec3::ZERO, 0., 0.);
        assert!(overlap && !penetration, "{pair:?}");
    }
}

fn main() {
    check_limitations();
    let mut rng = Sequence(0x7456d82f);
    let mut totals = [0; 9];
    println!(
        "case n overlap penetration shape_cast body_cast pushed move_hit unresolved overlap_xor_penetration shape_xor_body"
    );
    for kind in LABEL {
        let mut counts = [0; 9];
        for i in 0..N {
            let (pair, motion, range, skin) = scene(kind, i, &mut rng);
            let sample = std::panic::catch_unwind(|| check(pair, motion, range, skin))
                .unwrap_or_else(|err| {
                    eprintln!("{kind} i={i} {pair:?} {motion:?} range={range} skin={skin}");
                    std::panic::resume_unwind(err)
                });
            for (count, hit) in counts.iter_mut().zip(sample) {
                *count += hit as usize;
            }
            counts[7] += (sample[0] != sample[1]) as usize;
            counts[8] += (sample[2] != sample[3]) as usize;
        }
        print!("{kind} {N}");
        for (total, count) in totals.iter_mut().zip(counts) {
            *total += count;
            print!(" {count}");
        }
        println!();
    }
    assert!(totals.iter().all(|&count| count > 0));
    print!("all {}", N * LABEL.len());
    for count in totals {
        print!(" {count}");
    }
    println!();
}
