//! A chain of capsules and boxes held by both kinds of joint, and the ground it falls on.

use sapphire_jolt_sys::*;

use super::World;

pub const LINKS: usize = 6;

/// Along +X, each link 0.3 m long, the odd ones boxes.
pub fn parts() -> Vec<Part> {
    (0..LINKS)
        .map(|link| {
            let (shape, size) = if link % 2 == 0 {
                (SHAPE_CAPSULE, [0.1, 0.05, 0.0])
            } else {
                (SHAPE_BOX, [0.05, 0.15, 0.05])
            };
            Part { size, shape, mass: 2.0, inertia: [0.02, 0.008, 0.02] }
        })
        .collect()
}

pub fn joints() -> Vec<Joint> {
    (1..LINKS as u32)
        .map(|child| {
            let ball = child % 2 == 1;
            // The links lie along +Y in their own spaces.
            let (axis, reference) =
                if ball { ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]) } else { ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]) };
            Joint {
                parent: child - 1,
                child,
                kind: if ball { JOINT_BALL } else { JOINT_HINGE },
                anchor: [[0.0, 0.15, 0.0], [0.0, -0.15, 0.0]],
                axis: [axis; 2],
                reference: [reference; 2],
                limit: if ball { [-1.0, 1.0, -1.0, 1.0, -0.5, 0.5] } else { [-0.2, 2.0, 0.0, 0.0, 0.0, 0.0] },
            }
        })
        .collect()
}

pub fn figure(parts: &[Part], joints: &[Joint]) -> Figure {
    Figure {
        parts: parts.as_ptr(),
        limbs: std::ptr::null(),
        joints: joints.as_ptr(),
        part_count: parts.len() as u32,
        joint_count: joints.len() as u32,
        friction: 0.5,
        restitution: 0.05,
        overlap: 0.005,
        parting: 0.0,
        max_speed: 12.0,
        max_spin: 30.0,
    }
}

/// The chain lying along +X at `height`, each part's velocity and spin its own.
pub fn lying(height: f32) -> Vec<PartState> {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    (0..LINKS)
        .map(|link| PartState {
            position: [0.3 * link as f32, height, 0.0],
            rotation: [0.0, 0.0, -half, half], // +Y to +X
            linear: [0.5, 0.0, 0.2 * link as f32],
            angular: [0.3 * link as f32, 1.0, -0.5],
        })
        .collect()
}

pub fn piece(shape: u32, given: &[f32]) -> Piece {
    let mut values = [0.0; 10];
    values[..given.len()].copy_from_slice(given);
    Piece { shape, values }
}

pub fn floor() -> Piece {
    piece(SHAPE_PLANE, &[0.0, 1.0, 0.0, 0.0])
}

/// A box's top at 0, as wide as it says.
pub fn slab(half: f32) -> Piece {
    piece(SHAPE_BOX, &[0.0, -0.5, 0.0, 0.0, 0.0, 0.0, 1.0, half, 0.5, half])
}

/// `side` squares a side, each of two triangles facing up, their middle at the origin.
pub fn sheet(side: u32) -> Vec<Piece> {
    let at = |i: u32, j: u32| [i as f32 - 0.5 * side as f32, 0.0, j as f32 - 0.5 * side as f32];
    let mut out = Vec::new();
    for (i, j) in (0..side * side).map(|square| (square % side, square / side)) {
        let [a, b, c, d] = [at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)];
        for corners in [[a, b, c], [a, c, d]] {
            out.push(piece(SHAPE_TRIANGLE, corners.as_flattened()));
        }
    }
    out
}

pub const STEP: FigureStep = FigureStep {
    seconds: 1.0 / 120.0,
    gravity: super::GRAVITY,
    velocity_passes: 10,
    position_passes: 2,
    led: std::ptr::null(),
    led_count: 0,
    reach: 0.02,
};

/// [`STEP`] with some parts led.
pub fn leading(led: &[Led]) -> FigureStep {
    FigureStep { led: led.as_ptr(), led_count: led.len() as u32, ..STEP }
}

/// A world with room for the chain.
pub fn world() -> World {
    World::try_new(&WorldConfig {
        max_bodies: LINKS as u32 + 1,
        max_body_pairs: 21,
        max_contact_constraints: 64,
        gravity: [0.0; 3],
    })
    .unwrap()
}

impl World {
    pub fn figure(&self, figure: &Figure, rest: &[PartState]) -> Status {
        assert_eq!(rest.len(), figure.part_count as usize);
        let room = FigureRoom { parts: figure.part_count, joints: figure.joint_count, limbs: 0 };
        // SAFETY: `figure` points to as many parts and joints as it says, and there is a state for each part.
        unsafe { sj_figure_create(self.0, &room, figure, rest.as_ptr()) }
    }

    pub fn start(&self, figure: &Figure, states: &[PartState]) -> Status {
        assert_eq!(states.len(), figure.part_count as usize);
        // SAFETY: as in `figure`.
        unsafe { sj_figure_start(self.0, figure, states.as_ptr()) }
    }

    pub fn hold(&self, index: u32, joint: &Joint) -> Status {
        // SAFETY: `joint` is one, valid for the call.
        unsafe { sj_figure_joint(self.0, index, joint) }
    }

    pub fn ground(&self, pieces: &[Piece]) -> Status {
        // SAFETY: as many pieces as the count says.
        unsafe { sj_figure_ground(self.0, pieces.as_ptr(), pieces.len() as u32) }
    }

    pub fn move_figure(&self, step: &FigureStep, states: &mut [PartState]) -> (Status, FigureReport) {
        assert_eq!(states.len(), LINKS);
        let mut report = FigureReport::default();
        // SAFETY: a state for each part of the chain, and a report.
        let status = unsafe {
            sj_figure_step(self.0, step, states.as_mut_ptr(), None, std::ptr::null_mut(), &mut report)
        };
        (status, report)
    }
}

/// The chain in a world of its own, on `ground`.
pub fn made(ground: &[Piece]) -> World {
    let world = world();
    let (parts, joints) = (parts(), joints());
    assert_eq!(world.figure(&figure(&parts, &joints), &lying(0.0)), Status::OK);
    assert_eq!(world.ground(ground), Status::OK);
    world
}

/// Starts the chain `height` up and steps it, damped a little so that it comes to rest.
pub fn fall(world: &World, height: f32, steps: usize) -> Vec<PartState> {
    let (parts, joints) = (parts(), joints());
    let mut states = lying(height);
    assert_eq!(world.start(&figure(&parts, &joints), &states), Status::OK);
    for _ in 0..steps {
        let (status, report) = world.move_figure(&STEP, &mut states);
        assert_eq!(status, Status::OK, "{report:?}");
        for state in &mut states {
            state.linear = state.linear.map(|v| v * 0.99);
            state.angular = state.angular.map(|v| v * 0.98);
        }
    }
    states
}
