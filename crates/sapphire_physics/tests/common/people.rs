//! People of [`PERSON`] parts, in seats, for the tests of a [`Figure`](sapphire_physics::dynamics::Figure) that holds
//! several.

use glam::{Quat, Vec3};
use sapphire_math::det::quat_rotate;
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    FigureDesc, FigureStep, GroundPiece, Joint, JointLimit, Led, Part, PartState,
};

pub const PERSON: usize = 18;
/// The joints within one.
pub const JOINTS: usize = PERSON - 1;
pub const PELVIS: usize = 0;
pub const CHEST: usize = 3;
pub const HAND: usize = 8;
pub const FOOT: usize = 14;
pub const FLOOR: GroundPiece = GroundPiece::Plane { normal: Vec3::Y, offset: 0.0 };

/// A part's middle in someone who stands at the origin, its shape and its mass.
type Limb = (Vec3, Shape, f32);

fn limbs() -> [Limb; PERSON] {
    let block = |x, y, z| Shape::Box { half_extents: Vec3::new(x, y, z) };
    let capsule = |half_height, radius| Shape::Capsule { half_height, radius };
    let up = |y| Vec3::Y * y;
    let trunk = [
        (up(0.95), block(0.15, 0.07, 0.1), 9.0),
        (up(1.09), block(0.13, 0.05, 0.09), 6.0),
        (up(1.21), block(0.14, 0.05, 0.1), 7.0),
        (up(1.36), block(0.16, 0.08, 0.1), 9.0),
        (up(1.49), capsule(0.02, 0.05), 1.5),
        (up(1.63), capsule(0.03, 0.09), 4.5),
    ];
    let arm = |side: f32| {
        [
            (Vec3::new(0.22 * side, 1.28, 0.0), capsule(0.1, 0.04), 2.0),
            (Vec3::new(0.22 * side, 1.01, 0.0), capsule(0.09, 0.035), 1.3),
            (Vec3::new(0.22 * side, 0.85, 0.0), capsule(0.03, 0.03), 0.5),
        ]
    };
    let leg = |side: f32| {
        [
            (Vec3::new(0.09 * side, 0.69, 0.0), capsule(0.13, 0.07), 7.0),
            (Vec3::new(0.09 * side, 0.29, 0.0), capsule(0.14, 0.05), 3.5),
            (Vec3::new(0.09 * side, 0.04, 0.05), block(0.045, 0.035, 0.12), 1.0),
        ]
    };
    let mut limbs = [trunk[0]; PERSON];
    let all = trunk.into_iter().chain(arm(1.0)).chain(arm(-1.0)).chain(leg(1.0)).chain(leg(-1.0));
    limbs.iter_mut().zip(all).for_each(|(to, from)| *to = from);
    limbs
}

pub fn part((_, shape, mass): Limb) -> Part {
    // A solid box's as large as the shape.
    let half = match shape {
        Shape::Box { half_extents } => half_extents,
        Shape::Capsule { half_height, radius } => Vec3::new(radius, half_height + radius, radius),
        Shape::Sphere { radius } => Vec3::splat(radius),
    };
    let square = half * half;
    let inertia = Vec3::new(square.y + square.z, square.z + square.x, square.x + square.y) * mass / 3.0;
    Part { shape, mass, inertia }
}

/// What a part hangs from, where in one who stands at the origin, and whether it only bends.
const HELD: [(usize, usize, Vec3, bool); JOINTS] = {
    const fn at(x: f32, y: f32) -> Vec3 {
        Vec3::new(x, y, 0.0)
    }
    [
        (0, 1, at(0.0, 1.03), false),
        (1, 2, at(0.0, 1.15), false),
        (2, 3, at(0.0, 1.27), false),
        (3, 4, at(0.0, 1.44), false),
        (4, 5, at(0.0, 1.53), false),
        (3, 6, at(0.22, 1.42), false),
        (6, 7, at(0.22, 1.14), true),
        (7, 8, at(0.22, 0.9), false),
        (3, 9, at(-0.22, 1.42), false),
        (9, 10, at(-0.22, 1.14), true),
        (10, 11, at(-0.22, 0.9), false),
        (0, 12, at(0.09, 0.89), false),
        (12, 13, at(0.09, 0.49), true),
        (13, 14, at(0.09, 0.09), false),
        (0, 15, at(-0.09, 0.89), false),
        (15, 16, at(-0.09, 0.49), true),
        (16, 17, at(-0.09, 0.09), false),
    ]
};

/// Seats for people, and joints between them after their own.
#[derive(Clone)]
pub struct Crowd {
    pub parts: Vec<Option<Part>>,
    pub joints: Vec<Option<Joint>>,
    /// Everybody's own pose, far from the others.
    pub rest: Vec<PartState>,
    pub states: Vec<PartState>,
}

impl Crowd {
    pub fn new(seats: usize, grips: usize) -> Self {
        Self {
            parts: vec![None; seats * PERSON],
            joints: vec![None; seats * JOINTS + grips],
            rest: vec![PartState::default(); seats * PERSON],
            states: vec![PartState::default(); seats * PERSON],
        }
    }

    /// Puts somebody in `seat`, their feet at `at`, all of them turned by `turn` and going at `velocity`.
    pub fn sit(&mut self, seat: usize, at: Vec3, turn: Quat, velocity: Vec3) {
        let limbs = limbs();
        let first = seat * PERSON;
        for (index, limb) in limbs.into_iter().enumerate() {
            let apart = Vec3::X * (10.0 * seat as f32);
            self.parts[first + index] = Some(part(limb));
            self.rest[first + index] = PartState { position: limb.0 + apart, ..PartState::default() };
            let position = at + quat_rotate(turn, limb.0);
            self.states[first + index] = PartState { position, rotation: turn, velocity, spin: Vec3::ZERO };
        }
        for (index, (parent, child, at, bends)) in HELD.into_iter().enumerate() {
            let (axis, reference) = if bends { (Vec3::X, Vec3::Y) } else { (Vec3::Y, Vec3::X) };
            self.joints[seat * JOINTS + index] = Some(Joint {
                parent: first + parent,
                child: first + child,
                anchor: [at - limbs[parent].0, at - limbs[child].0],
                axis: [axis; 2],
                reference: [reference; 2],
                limit: if bends {
                    JointLimit::Hinge { min: -1.2, max: 1.2 }
                } else {
                    JointLimit::Ball { swing: [-0.8, 0.8, -0.8, 0.8], twist: [-0.5, 0.5] }
                },
            });
        }
    }

    pub fn leave(&mut self, seat: usize) {
        self.parts[seat * PERSON..][..PERSON].fill(None);
        self.joints[seat * JOINTS..][..JOINTS].fill(None);
    }

    pub fn desc(&self) -> FigureDesc<'_> {
        FigureDesc {
            parts: &self.parts,
            joints: &self.joints,
            friction: 0.5,
            restitution: 0.0,
            overlap: 0.005,
            max_speed: 12.0,
            max_spin: 30.0,
        }
    }
}

pub fn step(led: &[Led]) -> FigureStep<'_> {
    FigureStep {
        seconds: 1.0 / 120.0,
        gravity: Vec3::Y * -9.81,
        velocity_passes: 10,
        position_passes: 2,
        led,
    }
}
