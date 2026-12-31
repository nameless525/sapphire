//! Rule R6: once its first prop is in, a ground takes no more from the heap, whatever moves, comes, goes or asks. And
//! with no prop it never takes any.

use std::alloc::System;

use sapphire_core::alloc::{AllocScope, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_ground::{GROUND_SLOTS, Ground, GroundProp, PropNumber, Purpose, Weight};
use sapphire_math::Vec3;
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, RayTally, Shape, StaticCollider, StaticShape};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

/// A frame: everyone's placed, and everyone asks.
fn frame(ground: &mut Ground, count: usize, at: u64) {
    ground.place_props(|placing| {
        for k in 0..count as u64 {
            // Each comes and goes in its turn, and is another when it's back.
            let (turn, out) = ((at + k) / 40, (at + k).is_multiple_of(40));
            if !out {
                let x = (k % 16) as f32 + (at % 7) as f32 * 0.01;
                let prop = GroundProp {
                    number: PropNumber(turn * GROUND_SLOTS as u64 + k),
                    named: None,
                    shape: Shape::Sphere { radius: 0.3 },
                    pose: Pose::at(Vec3::new(x, 0.3, (k / 16) as f32)),
                    velocity: Vec3::X,
                    spin: Vec3::Y,
                    weight: if k % 2 == 0 { Weight::Heavy } else { Weight::Light },
                };
                placing.put(&prop).expect("there's room");
            }
        }
    });
    let from = Vec3::new((at % 20) as f32, 2.0, 1.0);
    for purpose in [Purpose::Foot, Purpose::Fall, Purpose::Camera, Purpose::Raft] {
        ground.ray(purpose, from, Vec3::NEG_Y, 4.0, &mut RayTally::default());
        ground.sweep(purpose, 0.2, from, Vec3::NEG_Y, 4.0);
        ground.push_out(purpose, 0.2, from);
        ground.overlap::<8>(purpose, &Shape::Sphere { radius: 2.0 }, Pose::at(from));
        let seen = ground.near(purpose, from - 1.0, from + 1.0, |_| {});
        ground.moved_since(&seen);
    }
    ground.prop(PropNumber(at));
}

#[test]
fn a_settled_ground_allocates_nothing() {
    const { assert!(PER_THREAD_COUNTS) };
    let floor = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(20.0, 0.5, 20.0) }),
        pose: Pose::at(Vec3::new(0.0, -0.5, 0.0)),
        memberships: Group::World.mask(),
    };
    let mut ground = Ground::default();
    ground.stand_on(&PhysicsWorld::new(vec![floor], 0).expect("a world"));
    let taken = |ground: &mut Ground, count, frames: std::ops::Range<u64>| {
        let scope = AllocScope::begin();
        for at in frames {
            frame(ground, count, at);
        }
        scope.counts().allocations
    };
    assert_eq!(taken(&mut ground, 0, 0..50), 0, "with no props");
    assert!(taken(&mut ground, 1, 50..51) > 0, "the first takes the room");
    assert_eq!(taken(&mut ground, GROUND_SLOTS, 51..300), 0, "and nobody else does");
}
