//! Links held together, to fall: for the tests of [`Figure`](sapphire_physics::dynamics::Figure).

use glam::Vec3;
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    FigureDesc, FigureStep, GroundPiece, Joint, JointLimit, Led, Part, PartShape, PartState, REACH,
};

pub const FLOOR: GroundPiece = GroundPiece::Plane { normal: Vec3::Y, offset: 0.0 };

pub struct Chain {
    pub parts: Vec<Option<Part>>,
    pub joints: Vec<Option<Joint>>,
    /// Lying along +X, a metre up.
    pub states: Vec<PartState>,
}

impl Chain {
    pub fn new(size: f32) -> Self {
        let half = 0.15 * size;
        let part = |link: usize| Part {
            shape: PartShape::Middle(if link.is_multiple_of(2) {
                Shape::Capsule { half_height: 0.1 * size, radius: 0.05 * size }
            } else {
                Shape::Box { half_extents: Vec3::new(0.05, 0.15, 0.05) * size }
            }),
            mass: 2.0,
            inertia: Vec3::new(0.02, 0.008, 0.02) * size * size,
        };
        let joint = |child: usize| {
            let ball = !child.is_multiple_of(2);
            let (axis, reference) = if ball { (Vec3::Y, Vec3::Z) } else { (Vec3::Z, Vec3::Y) };
            Joint {
                parent: child - 1,
                child,
                anchor: [Vec3::Y * half, Vec3::NEG_Y * half],
                axis: [axis; 2],
                reference: [reference; 2],
                limit: if ball {
                    JointLimit::Ball { swing: [-1.0, 1.0, -1.0, 1.0], twist: [-0.5, 0.5] }
                } else {
                    JointLimit::Hinge { min: -0.2, max: 2.0 }
                },
            }
        };
        let state = |link: usize| PartState {
            position: Vec3::new(2.0 * half * link as f32, 1.0, 0.0),
            rotation: sapphire_math::det::quat_from_axis_angle(Vec3::Z, -std::f32::consts::FRAC_PI_2),
            velocity: Vec3::new(0.5, 0.0, 0.2 * link as f32),
            spin: Vec3::new(0.3, 1.0, -0.5),
        };
        Self {
            parts: (0..6).map(part).map(Some).collect(),
            joints: (1..6).map(joint).map(Some).collect(),
            states: (0..6).map(state).collect(),
        }
    }

    pub fn desc(&self) -> FigureDesc<'_> {
        FigureDesc {
            parts: &self.parts,
            joints: &self.joints,
            friction: 0.5,
            restitution: 0.05,
            overlap: 0.005,
            parting: 0.0,
            max_speed: 12.0,
            max_spin: 30.0,
        }
    }
}

/// `side` metre squares a side, each of two triangles facing up.
pub fn sheet(side: u32) -> Vec<GroundPiece> {
    let at = |i: u32, j: u32| Vec3::new(i as f32, 0.0, j as f32) - Vec3::new(0.5, 0.0, 0.5) * side as f32;
    let square = |square: u32| {
        let (i, j) = (square % side, square / side);
        let [a, b, c, d] = [at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)];
        [GroundPiece::Triangle { a, b, c }, GroundPiece::Triangle { a, b: c, c: d }]
    };
    (0..side * side).flat_map(square).collect()
}

pub fn step(led: &[Led]) -> FigureStep<'_> {
    FigureStep {
        seconds: 1.0 / 120.0,
        gravity: Vec3::Y * -9.81,
        velocity_passes: 10,
        position_passes: 2,
        reach: REACH,
        led,
    }
}
