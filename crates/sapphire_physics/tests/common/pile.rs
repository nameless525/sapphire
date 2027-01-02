//! A pile of as many rigid bodies as a world takes, in a pit, for `sapphire_gameplay`'s `bodies_bench`.

use sapphire_math::Vec3;
use sapphire_math::det::quat_from_axis_angle;
use sapphire_physics::rigid::MAX_RIGID_BODIES;
use sapphire_physics::{
    ColliderId, CollisionGroups, Group, PhysicsWorld, Pose, RigidDesc, RigidId, RigidLimits, Shape,
    StaticCollider, StaticShape,
};

const DT: f32 = 1.0 / 60.0;
/// Half the pit's width, in metres.
const HALF: f32 = 2.0;
/// kg.
const MASS: f32 = 20.0;

pub struct Pile {
    pub world: PhysicsWorld,
    /// Steps taken, and so whose turn it is to be thrown.
    steps: u32,
}

impl Pile {
    /// Crates, planks, balls and barrels in layers over the pit's floor, about to fall on each other.
    pub fn new() -> Self {
        let fixed = |id, half_extents, position| StaticCollider {
            id: ColliderId(id),
            shape: StaticShape::Convex(Shape::Box { half_extents }),
            pose: Pose::at(position),
            memberships: Group::World.mask(),
        };
        let wall = |id, way: Vec3| {
            let half_extents =
                Vec3::new(HALF + 1.0, 6.0, HALF + 1.0) * (Vec3::ONE - way.abs()) + way.abs() * 0.5;
            fixed(id, half_extents, way * (HALF + 0.5) + Vec3::Y * 5.0)
        };
        let statics = vec![
            fixed(0, Vec3::new(HALF + 1.0, 0.5, HALF + 1.0), Vec3::NEG_Y * 0.5),
            wall(1, Vec3::X),
            wall(2, Vec3::NEG_X),
            wall(3, Vec3::Z),
            wall(4, Vec3::NEG_Z),
        ];
        // What the simulation gives a zone with as many props.
        let limits = RigidLimits {
            bodies: MAX_RIGID_BODIES,
            parts: 0,
            pairs: 32 * MAX_RIGID_BODIES,
            contacts: 16 * MAX_RIGID_BODIES,
            characters: 1,
        };
        let world = PhysicsWorld::new(statics, 1).expect("the pit builds");
        let mut world = world.with_rigid_bodies(&limits).expect("the room is within what a world takes");
        for number in 0..MAX_RIGID_BODIES {
            let [column, row, layer] = [number % 6, number / 6 % 6, number / 36].map(|place| place as f32);
            let shape = match number % 4 {
                0 => Shape::Box { half_extents: Vec3::splat(0.22) },
                1 => Shape::Box { half_extents: Vec3::new(0.29, 0.06, 0.15) },
                2 => Shape::Sphere { radius: 0.22 },
                _ => Shape::Capsule { half_height: 0.1, radius: 0.18 },
            };
            let position = Vec3::new(0.63 * (column - 2.5), 0.4 + 0.62 * layer, 0.63 * (row - 2.5));
            let desc = RigidDesc {
                parts: shape.into(),
                pose: Pose::new(position, quat_from_axis_angle(Vec3::Y, 0.7 * number as f32)),
                groups: CollisionGroups::new(Group::Prop.mask(), Group::World | Group::Prop),
                mass: MASS,
                friction: 0.5,
                restitution: 0.0,
                damping: 0.05,
                spin_damping: 0.5,
            };
            world.add_rigid(RigidId(number), &desc).expect("there's room for it");
        }
        Self { world, steps: 0 }
    }

    /// Throws one of them up by 20 cm, each in its turn, and wakes whoever fell asleep in the last step, so that the
    /// next one solves them all. Most are kept awake by who touches them, and one that lies alone has nobody.
    pub fn stir(&mut self) {
        // An odd step goes round all 256.
        let thrown = self.steps.wrapping_mul(37) % MAX_RIGID_BODIES;
        for number in 0..MAX_RIGID_BODIES {
            let state = self.world.rigid_body(RigidId(number)).expect("nobody goes").state;
            let speed = if number == thrown { 2.0 } else { 0.01 };
            if number == thrown || !state.awake {
                let blow = Vec3::Y * (speed * MASS);
                let pushed = self.world.push_rigid(RigidId(number), blow, state.position.as_vec3());
                pushed.expect("a push that's within its limits");
            }
        }
        self.steps += 1;
    }

    pub fn step(&mut self) {
        self.world.step(DT).expect("a sixtieth of a second");
    }

    /// Whether everybody is still in the pit, or over it.
    pub fn is_whole(&self) -> bool {
        self.world.rigid_bodies().iter().all(|body| {
            let place = body.state.position.as_vec3();
            place.x.abs() < HALF && place.z.abs() < HALF && place.y > 0.0
        })
    }
}
