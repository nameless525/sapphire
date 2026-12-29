//! The questions.

use sapphire_math::Vec3;
use sapphire_physics::{ColliderId, HitTarget, Pose, RayTally, Shape, StaticView};

use crate::{Ground, Purpose};

/// Something touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub point: Vec3,
    /// Away from what was touched.
    pub normal: Vec3,
    /// How far along the ray or the sweep it is, in metres. Zero for something it starts in or on.
    pub distance: f32,
    /// It starts in or on this. From inside, a ray's [`Self::normal`] points back the way it came.
    pub starts_inside: bool,
    /// Which of the scenery's colliders.
    pub collider: ColliderId,
}

/// The way out of what a ball overlaps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PushOut {
    /// Moving [`Self::depth`] metres this way gets it out of the thing it's deepest in.
    pub normal: Vec3,
    pub depth: f32,
}

/// What a shape overlaps ([`Ground::overlap`]): how many things, and the first `N` of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Met<const N: usize> {
    pub found: usize,
    colliders: [ColliderId; N],
}

impl<const N: usize> Met<N> {
    /// The first of them, by their IDs.
    pub fn colliders(&self) -> &[ColliderId] {
        &self.colliders[..self.found.min(N)]
    }
}

impl Ground {
    /// The first thing a ray from `from` meets within `reach` metres along `along`, which needn't be unit length.
    /// Counted in `tally`.
    pub fn ray(
        &self,
        purpose: Purpose,
        from: Vec3,
        along: Vec3,
        reach: f32,
        tally: &mut RayTally,
    ) -> Option<Touch> {
        let world = self.world.as_ref()?;
        let hit = world.cast_ray_tallied(from, along, reach, &purpose.takes().filter(), tally)?;
        Some(Touch {
            point: hit.point,
            normal: hit.normal,
            distance: hit.distance,
            starts_inside: hit.distance == 0.0,
            collider: id(hit.target),
        })
    }

    /// The first thing a ball of `radius` meets, moved up to `reach` metres from `from` along `along`, which needn't
    /// be unit length. What it starts in counts, at no distance.
    pub fn sweep(&self, purpose: Purpose, radius: f32, from: Vec3, along: Vec3, reach: f32) -> Option<Touch> {
        let world = self.world.as_ref()?;
        let ball = Shape::Sphere { radius };
        let hit = world.cast_shape(&ball, Pose::at(from), along, reach, &purpose.takes().filter())?;
        Some(Touch {
            point: hit.point,
            normal: hit.normal,
            distance: hit.distance,
            starts_inside: hit.started_overlapping,
            collider: id(hit.target),
        })
    }

    /// The way out of the thing that a ball of `radius` at `at` is deepest in, if it's in any.
    pub fn push_out(&self, purpose: Purpose, radius: f32, at: Vec3) -> Option<PushOut> {
        let world = self.world.as_ref()?;
        let ball = Shape::Sphere { radius };
        let deepest = world.penetration(&ball, Pose::at(at), &purpose.takes().filter())?;
        Some(PushOut { normal: deepest.normal, depth: deepest.depth })
    }

    /// What `shape` overlaps at `pose`.
    pub fn overlap<const N: usize>(&self, purpose: Purpose, shape: &Shape, pose: Pose) -> Met<N> {
        let mut met = [HitTarget::Static(ColliderId(0)); N];
        let filter = purpose.takes().filter();
        let found =
            self.world.as_ref().map_or(0, |world| world.overlap(shape, pose, &filter, &mut met).found);
        Met { found, colliders: met.map(id) }
    }

    /// Hands `visit` the colliders `purpose` takes that have their bounds in the box from `low` to `high`, by their
    /// IDs.
    pub fn near<'a>(
        &'a self,
        purpose: Purpose,
        low: Vec3,
        high: Vec3,
        mut visit: impl FnMut(StaticView<'a>),
    ) {
        let takes = purpose.takes();
        if let Some(world) = &self.world {
            world.statics_meeting(low, high, |view| {
                if takes.meets(view.memberships) {
                    visit(view);
                }
            });
        }
    }

    /// The height of the floor under `origin`, within `reach` metres: scenery, but not ice, which lies on the water
    /// that asks ([`sapphire_physics::PhysicsWorld::floor_below`]).
    pub fn floor_below(&self, origin: Vec3, reach: f32) -> Option<f32> {
        self.world.as_ref()?.floor_below(origin, reach)
    }

    /// Whether `origin` lies under ground, by what's within `reach` metres over it
    /// ([`sapphire_physics::PhysicsWorld::ground_over`]).
    pub fn ground_over(&self, origin: Vec3, reach: f32) -> bool {
        self.world.as_ref().is_some_and(|world| world.ground_over(origin, reach))
    }
}

fn id(target: HitTarget) -> ColliderId {
    match target {
        HitTarget::Static(id) => id,
        HitTarget::Body(_) => unreachable!("this world has the scenery alone"),
    }
}
