//! A safe handle on a world for the tests, and the pile they drop.
#![allow(dead_code, reason = "each test binary uses its own part")]

use std::ptr;
use std::sync::OnceLock;

use sapphire_jolt_sys::*;

pub const GRAVITY: [f32; 3] = [0.0, -9.81, 0.0];
pub const STEP: f32 = 1.0 / 60.0;

/// Starts the library for this test binary, once.
pub fn start() {
    static STARTED: OnceLock<Status> = OnceLock::new();
    let status = *STARTED.get_or_init(|| {
        check_build().expect("the library this binary linked");
        // SAFETY: takes no pointer.
        unsafe { sj_start(JOLT_VERSION_ID, ABI_VERSION) }
    });
    assert_eq!(status, Status::OK);
}

pub fn memory() -> Memory {
    let mut memory = Memory::default();
    // SAFETY: `memory` is a `Memory`, valid for the call.
    assert_eq!(unsafe { sj_memory(&mut memory) }, Status::OK);
    memory
}

pub fn at(x: f64, y: f64, z: f64) -> Pose {
    Pose { position: [x, y, z], rotation: [0.0, 0.0, 0.0, 1.0] }
}

pub fn body(shape: u32, size: [f32; 3], motion: u32, pose: Pose) -> BodyDesc {
    BodyDesc { pose, size, shape, motion }
}

/// Destroyed when dropped.
pub struct World(pub u64);

impl World {
    pub fn try_new(config: &WorldConfig) -> Result<Self, Status> {
        start();
        let mut world = 0;
        // SAFETY: both pointers are to their types, valid for the call.
        match unsafe { sj_world_create(config, &mut world) } {
            Status::OK => Ok(Self(world)),
            status => Err(status),
        }
    }

    pub fn add(&self, desc: &BodyDesc) -> Result<u64, Status> {
        let mut body = 0;
        // SAFETY: both pointers are to their types, valid for the call.
        match unsafe { sj_body_add(self.0, desc, &mut body) } {
            Status::OK => Ok(body),
            status => Err(status),
        }
    }

    pub fn step_for(&self, seconds: f32) -> (Status, StepReport) {
        let mut report = StepReport::default();
        // SAFETY: `report` is a `StepReport`, valid for the call.
        let status = unsafe { sj_world_step(self.0, seconds, &mut report) };
        (status, report)
    }

    pub fn step(&self) -> StepReport {
        let (status, report) = self.step_for(STEP);
        assert_eq!(status, Status::OK, "{report:?}");
        report
    }

    pub fn pose(&self, body: u64) -> Result<Pose, Status> {
        let mut pose = Pose::default();
        // SAFETY: `pose` is a `Pose`, valid for the call.
        match unsafe { sj_body_pose(self.0, body, &mut pose) } {
            Status::OK => Ok(pose),
            status => Err(status),
        }
    }

    pub fn velocity(&self, body: u64) -> Result<Velocity, Status> {
        let mut velocity = Velocity::default();
        // SAFETY: `velocity` is a `Velocity`, valid for the call.
        match unsafe { sj_body_velocity(self.0, body, &mut velocity) } {
            Status::OK => Ok(velocity),
            status => Err(status),
        }
    }

    pub fn set_pose(&self, body: u64, pose: &Pose) -> Status {
        // SAFETY: `pose` is a `Pose`, valid for the call.
        unsafe { sj_body_set_pose(self.0, body, pose) }
    }

    pub fn set_velocity(&self, body: u64, velocity: &Velocity) -> Status {
        // SAFETY: `velocity` is a `Velocity`, valid for the call.
        unsafe { sj_body_set_velocity(self.0, body, velocity) }
    }

    pub fn state(&self) -> Vec<u8> {
        let mut size = 0;
        // SAFETY: a null buffer of 0 bytes is allowed, and `size` is a `u64`.
        let status = unsafe { sj_world_state(self.0, ptr::null_mut(), 0, &mut size) };
        assert_eq!(status, Status::BUFFER_TOO_SMALL);
        let mut bytes = vec![0xA5; usize::try_from(size).unwrap()];
        // SAFETY: `bytes` is `size` bytes long.
        let status = unsafe { sj_world_state(self.0, bytes.as_mut_ptr(), size, &mut size) };
        assert_eq!((status, size), (Status::OK, bytes.len() as u64));
        bytes
    }
}

impl Drop for World {
    fn drop(&mut self) {
        // SAFETY: takes no pointer.
        let status = unsafe { sj_world_destroy(self.0) };
        if !std::thread::panicking() {
            assert_eq!(status, Status::OK);
        }
    }
}

/// SplitMix64, so the pile's jitter is the same everywhere.
pub struct Random(pub u64);

impl Random {
    pub fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }

    fn rotation(&mut self) -> [f32; 4] {
        let q: [f64; 4] = std::array::from_fn(|_| self.between(-1.0, 1.0));
        let length = q.iter().map(|x| x * x).sum::<f64>().sqrt();
        if length < 0.1 { [0.0, 0.0, 0.0, 1.0] } else { q.map(|x| (x / length) as f32) }
    }
}

/// How many bodies fall in [`pile`], and how many stand around them.
pub const FALLING: usize = 240;
pub const STANDING: usize = 6;

/// A pit of five boxes with a capsule across it, and boxes, spheres and capsules dropped in, touching all at
/// once: far enough from the origin that `f32` positions would tell. The world has room for these bodies and
/// not one more.
pub fn pile() -> (World, Vec<u64>) {
    const FAR: [f64; 2] = [40_000.0, -25_000.0];
    let place = |x: f64, y: f64, z: f64| at(FAR[0] + x, y, FAR[1] + z);
    let world = World::try_new(&WorldConfig {
        max_bodies: (FALLING + STANDING) as u32,
        max_body_pairs: 4096,
        max_contact_constraints: 2048,
        gravity: GRAVITY,
    })
    .unwrap();
    let mut bodies = Vec::new();
    for (size, pose) in [
        ([6.0, 0.5, 6.0], place(0.0, -0.5, 0.0)),
        ([0.5, 4.0, 3.0], place(3.5, 4.0, 0.0)),
        ([0.5, 4.0, 3.0], place(-3.5, 4.0, 0.0)),
        ([3.0, 4.0, 0.5], place(0.0, 4.0, 3.5)),
        ([3.0, 4.0, 0.5], place(0.0, 4.0, -3.5)),
    ] {
        bodies.push(world.add(&body(SHAPE_BOX, size, MOTION_STATIC, pose)).unwrap());
    }
    // Lying along x: a quarter turn about z.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let across = Pose { rotation: [0.0, 0.0, half, half], ..place(0.0, 1.5, 0.0) };
    bodies.push(world.add(&body(SHAPE_CAPSULE, [2.5, 0.25, 0.0], MOTION_STATIC, across)).unwrap());

    let mut random = Random(0x5A99_41E5);
    for index in 0..FALLING {
        let (layer, cell) = (index / 16, index % 16);
        let mut near = |centre: f64| centre + random.between(-0.05, 0.05);
        let mut pose = place(
            near((cell % 4) as f64 * 1.2 - 1.8),
            near(2.5 + layer as f64 * 0.9),
            near((cell / 4) as f64 * 1.2 - 1.8),
        );
        pose.rotation = random.rotation();
        let (shape, size) = match index % 3 {
            0 => (SHAPE_BOX, [0.35, 0.25, 0.3]),
            1 => (SHAPE_SPHERE, [0.32, 0.0, 0.0]),
            _ => (SHAPE_CAPSULE, [0.2, 0.22, 0.0]),
        };
        let falling = world.add(&body(shape, size, MOTION_DYNAMIC, pose)).unwrap();
        let spin = std::array::from_fn(|_| random.between(-3.0, 3.0) as f32);
        assert_eq!(
            world.set_velocity(falling, &Velocity { linear: [0.0, -2.0, 0.0], angular: spin }),
            Status::OK
        );
        bodies.push(falling);
    }
    (world, bodies)
}
