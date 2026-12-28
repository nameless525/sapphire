//! What a call does to a body besides what it's named for.

mod common;

use common::{GRAVITY, World, at, body};
use sapphire_jolt_sys::*;

/// A floor whose top is at 0, and a ball of 0.5 m asleep on it.
fn asleep() -> (World, u64) {
    let world = World::try_new(&WorldConfig {
        max_bodies: 2,
        max_body_pairs: 4,
        max_contact_constraints: 4,
        gravity: GRAVITY,
    })
    .unwrap();
    world.add(&body(SHAPE_BOX, [5.0, 0.5, 5.0], MOTION_STATIC, at(0.0, -0.5, 0.0))).unwrap();
    let ball = world.add(&body(SHAPE_SPHERE, [0.5, 0.0, 0.0], MOTION_DYNAMIC, at(0.0, 0.5, 0.0))).unwrap();
    assert!((0..300).any(|_| world.step().active_bodies == 0), "it lies still, and never slept");
    (world, ball)
}

#[test]
fn a_new_pose_wakes_a_sleeping_body() {
    let (world, ball) = asleep();
    assert_eq!(world.set_pose(ball, &at(0.0, 3.0, 0.0)), Status::OK);
    assert_eq!(world.step().active_bodies, 1);
    for _ in 0..10 {
        world.step();
    }
    let height = world.pose(ball).unwrap().position[1];
    assert!(height < 2.95, "it hangs where it was put: {height}");
}

#[test]
fn a_velocity_wakes_a_sleeping_body_unless_its_zero() {
    let (world, ball) = asleep();
    assert_eq!(world.set_velocity(ball, &Velocity::default()), Status::OK);
    assert_eq!(world.step().active_bodies, 0);
    let along = Velocity { linear: [1.0, 0.0, 0.0], angular: [0.0; 3] };
    assert_eq!(world.set_velocity(ball, &along), Status::OK);
    assert_eq!(world.step().active_bodies, 1);
    assert!(world.pose(ball).unwrap().position[0] > 0.01);
}
