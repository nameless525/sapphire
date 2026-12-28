//! What a call does to a body besides what it's named for.

mod common;

use common::{GRAVITY, World, at, body};
use sapphire_jolt_sys::*;

fn world(max_bodies: u32) -> World {
    let config = WorldConfig { max_bodies, max_body_pairs: 4, max_contact_constraints: 4, gravity: GRAVITY };
    World::try_new(&config).unwrap()
}

/// A world with a floor, whose top is at 0, and room for one body more.
fn floor() -> World {
    let world = world(2);
    world.add(&body(SHAPE_BOX, [5.0, 0.5, 5.0], MOTION_STATIC, at(0.0, -0.5, 0.0))).unwrap();
    world
}

/// A ball of 0.5 m asleep on the floor.
fn asleep() -> (World, u64) {
    let world = floor();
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

/// Jolt gives a body whose inertia is nearly 0 that of a sphere of 1 m radius, and it slides where it should roll. One is
/// refused, and the smallest that's taken rolls.
#[test]
fn a_moving_body_is_large_enough_to_turn() {
    for radius in [0.0129, 0.02, 0.1] {
        let world = floor();
        let place = at(0.0, f64::from(radius), 0.0);
        let ball = world.add(&body(SHAPE_SPHERE, [radius, 0.0, 0.0], MOTION_DYNAMIC, place)).unwrap();
        let along = Velocity { linear: [0.4, 0.0, 0.0], angular: [0.0; 3] };
        assert_eq!(world.set_velocity(ball, &along), Status::OK);
        for _ in 0..60 {
            world.step();
        }
        let Velocity { linear, angular } = world.velocity(ball).unwrap();
        let rolls = -angular[2] * radius / linear[0];
        assert!((0.95..1.05).contains(&rolls), "a ball of {radius} m turns at {rolls} of its speed");
    }

    let world = world(7);
    let state = world.state();
    let (small, large) = (
        [
            (SHAPE_SPHERE, [0.0127, 0.0, 0.0]),
            (SHAPE_SPHERE, [0.001, 0.0, 0.0]),
            (SHAPE_BOX, [0.01; 3]),
            (SHAPE_BOX, [0.06, 0.001, 0.001]),
            (SHAPE_CAPSULE, [0.0088, 0.0088, 0.0]),
        ],
        [(SHAPE_BOX, [0.0103; 3]), (SHAPE_CAPSULE, [0.0089, 0.0089, 0.0])],
    );
    for (shape, size) in small {
        let desc = body(shape, size, MOTION_DYNAMIC, at(0.0, 0.0, 0.0));
        assert_eq!(world.add(&desc), Err(Status::INVALID_VALUE), "{desc:?}");
    }
    assert_eq!(world.state(), state, "nothing was added");
    for (shape, size) in small {
        world.add(&body(shape, size, MOTION_STATIC, at(0.0, 0.0, 0.0))).unwrap();
    }
    for (shape, size) in large {
        world.add(&body(shape, size, MOTION_DYNAMIC, at(0.0, 0.0, 0.0))).unwrap();
    }
}
