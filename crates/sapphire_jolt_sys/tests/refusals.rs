//! What a caller gets wrong comes back as an error, and the world is as it was.

mod common;

use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{GRAVITY, World, at, body, memory, start};
use sapphire_jolt_sys::*;

const SMALL: WorldConfig =
    WorldConfig { max_bodies: 4, max_body_pairs: 16, max_contact_constraints: 16, gravity: GRAVITY };

fn ball() -> BodyDesc {
    body(SHAPE_SPHERE, [0.5, 0.0, 0.0], MOTION_DYNAMIC, at(0.0, 3.0, 0.0))
}

const BAD: [f32; 3] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

#[test]
fn a_bad_world_handle_is_refused() {
    let world = World::try_new(&SMALL).unwrap();
    let ball_there = world.add(&ball()).unwrap();
    let dead = {
        let gone = World::try_new(&SMALL).unwrap();
        gone.0
    };
    let state = world.state();
    for handle in [0, dead, world.0 | 1 << 63, world.0 + 1_000_000, u64::MAX] {
        let bad = std::mem::ManuallyDrop::new(World(handle));
        assert_eq!(bad.add(&ball()), Err(Status::BAD_WORLD));
        assert_eq!(bad.step_for(common::STEP).0, Status::BAD_WORLD);
        assert_eq!(bad.pose(ball_there), Err(Status::BAD_WORLD));
        assert_eq!(bad.velocity(ball_there), Err(Status::BAD_WORLD));
        assert_eq!(bad.set_pose(ball_there, &at(0.0, 0.0, 0.0)), Status::BAD_WORLD);
        assert_eq!(bad.set_velocity(ball_there, &Velocity::default()), Status::BAD_WORLD);
        let mut size = 0;
        // SAFETY: a null buffer of 0 bytes is allowed, and `size` is a `u64`.
        assert_eq!(unsafe { sj_world_state(handle, ptr::null_mut(), 0, &mut size) }, Status::BAD_WORLD);
        // SAFETY: takes no pointer.
        assert_eq!(unsafe { sj_world_destroy(handle) }, Status::BAD_WORLD);
    }
    assert_eq!(world.state(), state);
}

#[test]
fn a_bad_body_handle_is_refused() {
    let world = World::try_new(&SMALL).unwrap();
    let falling = world.add(&ball()).unwrap();
    let other = World::try_new(&SMALL).unwrap();
    let others = other.add(&ball()).unwrap();
    assert_ne!(falling, others, "a body's handle names its world");
    let state = world.state();
    // None, one index on, another sequence number, Jolt's invalid ID, its broadphase bit, and another world's.
    for handle in
        [0, falling + 1, falling + (1 << 23), falling | 0xffff_ffff, falling | 1 << 31, others, u64::MAX]
    {
        assert_eq!(world.pose(handle), Err(Status::BAD_BODY), "{handle:#x}");
        assert_eq!(world.velocity(handle), Err(Status::BAD_BODY), "{handle:#x}");
        assert_eq!(world.set_pose(handle, &at(0.0, 0.0, 0.0)), Status::BAD_BODY, "{handle:#x}");
        assert_eq!(world.set_velocity(handle, &Velocity::default()), Status::BAD_BODY, "{handle:#x}");
    }
    assert_eq!(world.state(), state);
    assert_eq!(world.pose(falling).unwrap(), ball().pose);
}

#[test]
fn a_bad_pose_is_refused() {
    let world = World::try_new(&SMALL).unwrap();
    let falling = world.add(&ball()).unwrap();
    let state = world.state();
    let mut poses = Vec::new();
    for axis in 0..3 {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.0e6 + 1.0, f64::MAX] {
            let mut pose = ball().pose;
            pose.position[axis] = bad;
            poses.push(pose);
        }
    }
    for part in 0..4 {
        for bad in BAD {
            let mut pose = ball().pose;
            pose.rotation[part] = bad;
            poses.push(pose);
        }
    }
    for rotation in [[0.0; 4], [0.0, 0.0, 0.0, 1.001], [1.0, 0.0, 0.0, 1.0], [f32::MAX; 4]] {
        poses.push(Pose { rotation, ..ball().pose });
    }
    for pose in &poses {
        assert_eq!(world.set_pose(falling, pose), Status::INVALID_VALUE, "{pose:?}");
        assert_eq!(world.add(&BodyDesc { pose: *pose, ..ball() }), Err(Status::INVALID_VALUE), "{pose:?}");
    }
    assert_eq!(world.state(), state, "nothing was added or moved");
}

#[test]
fn a_bad_velocity_is_refused() {
    let world = World::try_new(&SMALL).unwrap();
    let falling = world.add(&ball()).unwrap();
    let still = world.add(&BodyDesc { motion: MOTION_STATIC, ..ball() }).unwrap();
    let state = world.state();
    for axis in 0..3 {
        for bad in BAD.into_iter().chain([501.0, f32::MAX]) {
            let (mut linear, mut angular) = (Velocity::default(), Velocity::default());
            linear.linear[axis] = bad;
            angular.angular[axis] = bad;
            assert_eq!(world.set_velocity(falling, &linear), Status::INVALID_VALUE, "{linear:?}");
            assert_eq!(world.set_velocity(falling, &angular), Status::INVALID_VALUE, "{angular:?}");
        }
    }
    let diagonal = Velocity { linear: [400.0; 3], angular: [0.0; 3] };
    assert_eq!(world.set_velocity(falling, &diagonal), Status::INVALID_VALUE, "its length is over 500");
    assert_eq!(world.set_velocity(still, &Velocity::default()), Status::STATIC_BODY);
    assert_eq!(world.state(), state);

    let fast = Velocity { linear: [300.0, -400.0, 0.0], angular: [0.0, 47.0, 0.0] };
    assert_eq!(world.set_velocity(falling, &fast), Status::OK);
    assert_eq!(world.velocity(falling).unwrap(), fast, "what's set is what's read back");
}

#[test]
fn a_bad_shape_is_refused() {
    let world = World::try_new(&SMALL).unwrap();
    for (shape, sizes) in [(SHAPE_BOX, 3), (SHAPE_SPHERE, 1), (SHAPE_CAPSULE, 2)] {
        let good: [f32; 3] = std::array::from_fn(|index| if index < sizes { 0.5 } else { 0.0 });
        for index in 0..3 {
            for bad in BAD.into_iter().chain([-0.5, 1.0e-4, 1.1e4]) {
                let mut size = good;
                size[index] = bad;
                assert_eq!(
                    world.add(&BodyDesc { size, shape, ..ball() }),
                    Err(Status::INVALID_VALUE),
                    "{shape} {size:?}"
                );
            }
            // One it needs left out, or one it hasn't given.
            let mut size = good;
            size[index] = if index < sizes { 0.0 } else { 0.5 };
            assert_eq!(
                world.add(&BodyDesc { size, shape, ..ball() }),
                Err(Status::INVALID_VALUE),
                "{shape} {size:?}"
            );
        }
    }
    for unknown in [3, u32::MAX] {
        assert_eq!(world.add(&BodyDesc { shape: unknown, ..ball() }), Err(Status::INVALID_VALUE));
        assert_eq!(world.add(&BodyDesc { motion: unknown, ..ball() }), Err(Status::INVALID_VALUE));
    }
    // The four places are all still free, for the smallest and the largest.
    for (shape, size, motion) in [
        (SHAPE_BOX, [1.0e-3; 3], MOTION_STATIC),
        (SHAPE_BOX, [1.0e4; 3], MOTION_DYNAMIC),
        (SHAPE_SPHERE, [1.0e-3, 0.0, 0.0], MOTION_STATIC),
        (SHAPE_CAPSULE, [1.0e4, 1.0e-3, 0.0], MOTION_DYNAMIC),
    ] {
        world.add(&BodyDesc { size, shape, motion, ..ball() }).unwrap();
    }
    world.step();
}

#[test]
fn a_full_world_refuses_one_more_body() {
    let world = World::try_new(&SMALL).unwrap();
    let bodies: Vec<u64> = (0..4)
        .map(|index| world.add(&BodyDesc { pose: at(f64::from(index) * 2.0, 3.0, 0.0), ..ball() }).unwrap())
        .collect();
    let state = world.state();
    for _ in 0..3 {
        assert_eq!(world.add(&ball()), Err(Status::WORLD_FULL));
    }
    assert_eq!(world.state(), state);
    // And goes on.
    world.step();
    for body in bodies {
        assert!(world.pose(body).unwrap().position[1] < 3.0);
    }
}

#[test]
fn a_bad_config_or_step_is_refused() {
    let mut configs = vec![
        WorldConfig { max_bodies: 0, ..SMALL },
        WorldConfig { max_bodies: 65_537, ..SMALL },
        WorldConfig { max_body_pairs: 3, ..SMALL },
        WorldConfig { max_body_pairs: u32::MAX, ..SMALL },
        WorldConfig { max_contact_constraints: 0, ..SMALL },
        WorldConfig { max_contact_constraints: u32::MAX, ..SMALL },
    ];
    configs.extend(BAD.map(|bad| WorldConfig { gravity: [0.0, bad, 0.0], ..SMALL }));
    for config in &configs {
        assert_eq!(World::try_new(config).err(), Some(Status::INVALID_VALUE), "{config:?}");
    }
    let world = World::try_new(&SMALL).unwrap();
    world.add(&ball()).unwrap();
    let state = world.state();
    for seconds in BAD.into_iter().chain([0.0, -common::STEP, 1.0e-5, 1.0]) {
        assert_eq!(world.step_for(seconds).0, Status::INVALID_VALUE, "{seconds}");
    }
    assert_eq!(world.state(), state);
}

#[test]
fn a_null_pointer_is_refused() {
    let world = World::try_new(&SMALL).unwrap();
    let falling = world.add(&ball()).unwrap();
    let state = world.state();
    let (mut handle, config, desc) = (0, SMALL, ball());
    // SAFETY: every pointer is null, which each function refuses, or to its type.
    let statuses = unsafe {
        [
            sj_build_info(ptr::null_mut()),
            sj_memory(ptr::null_mut()),
            sj_world_create(ptr::null(), &mut handle),
            sj_world_create(&config, ptr::null_mut()),
            sj_world_step(world.0, common::STEP, ptr::null_mut()),
            sj_world_state(world.0, ptr::null_mut(), 0, ptr::null_mut()),
            sj_world_state(world.0, ptr::null_mut(), 1, &mut handle),
            sj_body_add(world.0, ptr::null(), &mut handle),
            sj_body_add(world.0, &desc, ptr::null_mut()),
            sj_body_pose(world.0, falling, ptr::null_mut()),
            sj_body_velocity(world.0, falling, ptr::null_mut()),
            sj_body_set_pose(world.0, falling, ptr::null()),
            sj_body_set_velocity(world.0, falling, ptr::null()),
        ]
    };
    assert_eq!(statuses, [Status::NULL_POINTER; 13]);
    assert_eq!(handle, 0);
    assert_eq!(world.state(), state);
}

#[test]
fn a_short_buffer_is_left_whole_past_its_end() {
    let world = World::try_new(&SMALL).unwrap();
    world.add(&ball()).unwrap();
    let whole = world.state();
    for capacity in [0, 1, 11, whole.len() - 1] {
        let mut buffer = vec![0xA5u8; whole.len()];
        let mut size = 0;
        // SAFETY: `buffer` is longer than `capacity`.
        let status = unsafe { sj_world_state(world.0, buffer.as_mut_ptr(), capacity as u64, &mut size) };
        assert_eq!((status, size), (Status::BUFFER_TOO_SMALL, whole.len() as u64));
        assert!(buffer[capacity..].iter().all(|&byte| byte == 0xA5));
    }
}

/// Four threads in one world: each call runs alone or is turned away, so the world ends as one that a single
/// thread stepped as often.
#[test]
fn a_world_in_use_is_busy() {
    let world = World::try_new(&SMALL).unwrap();
    world.add(&ball()).unwrap();
    let handle = world.0;
    let ran: u32 = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(move || {
                    let mut ran = 0;
                    for _ in 0..2000 {
                        let mut report = StepReport::default();
                        // SAFETY: `report` is a `StepReport`, valid for the call.
                        match unsafe { sj_world_step(handle, common::STEP, &mut report) } {
                            Status::OK => ran += 1,
                            status => assert_eq!(status, Status::BUSY),
                        }
                    }
                    ran
                })
            })
            .collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).sum()
    });
    assert!(ran > 0);
    let alone = World::try_new(&SMALL).unwrap();
    alone.add(&ball()).unwrap();
    for _ in 0..ran {
        alone.step();
    }
    assert!(world.state() == alone.state(), "{ran} steps by four threads and by one");
}

/// Each call but the world's end, made while another thread steps: it comes back with [`Status::BUSY`] and doesn't
/// wait for its turn. A call that waited would get in between two steps, every time, until the steps run out.
#[test]
fn a_second_thread_is_turned_away_at_once() {
    let (world, bodies) = common::pile();
    let ball = *bodies.last().unwrap();
    let state = || {
        let mut size = 0;
        // SAFETY: a null buffer of 0 bytes is allowed, and `size` is a `u64`.
        unsafe { sj_world_state(world.0, ptr::null_mut(), 0, &mut size) }
    };
    let calls: [(&str, &dyn Fn() -> Status); 7] = [
        ("step", &|| world.step_for(common::STEP).0),
        ("state", &state),
        ("add", &|| world.add(&self::ball()).unwrap_err()),
        ("pose", &|| world.pose(ball).err().unwrap_or(Status::OK)),
        ("velocity", &|| world.velocity(ball).err().unwrap_or(Status::OK)),
        ("set_pose", &|| world.set_pose(ball, &at(40_000.0, 5.0, -25_000.0))),
        ("set_velocity", &|| world.set_velocity(ball, &Velocity::default())),
    ];
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let stepping = scope.spawn(|| {
            let mut steps = 0;
            while steps < 2000 && !done.load(Ordering::Relaxed) {
                match world.step_for(common::STEP).0 {
                    Status::OK => steps += 1,
                    status => assert_eq!(status, Status::BUSY),
                }
            }
        });
        for (name, call) in calls {
            while call() != Status::BUSY {
                assert!(!stepping.is_finished(), "{name} was never turned away");
            }
        }
        done.store(true, Ordering::Relaxed);
    });
}

#[test]
fn a_destroyed_world_gives_its_memory_back() {
    start();
    // Other tests of this binary run beside it, so it asks a process of its own.
    if std::env::var_os("SAPPHIRE_JOLT_ALONE").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "a_destroyed_world_gives_its_memory_back"])
            .env("SAPPHIRE_JOLT_ALONE", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
        return;
    }
    let before = memory();
    for _ in 0..100 {
        let (world, _) = common::pile();
        world.step();
        world.state();
    }
    let after = memory();
    assert!(after.allocations > before.allocations + 10_000);
    assert_eq!(after.allocations - before.allocations, after.frees - before.frees);
}
