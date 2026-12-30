//! The questions.

use sapphire_math::Vec3;
use sapphire_physics::{BodyId, ColliderId, HitTarget, Pose, RayTally, Shape, StaticView};

use crate::props::{GroundProp, PropNumber, Seen, swept};
use crate::{Ground, Purpose};

/// Whose surface was touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// The scenery's: which of its colliders.
    Static(ColliderId),
    Prop(PropNumber),
}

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
    pub whose: Whose,
    /// How fast that point moves, in metres a second: nothing on scenery.
    pub velocity: Vec3,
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
    whose: [Whose; N],
}

impl<const N: usize> Met<N> {
    /// The first of them: the scenery by its colliders' IDs, then the props in no lasting order.
    pub fn whose(&self) -> &[Whose] {
        &self.whose[..self.found.min(N)]
    }
}

/// Something with its bounds in a box ([`Ground::near`]).
#[derive(Clone, Copy, Debug)]
pub enum Near<'a> {
    Static(StaticView<'a>),
    Prop(&'a GroundProp),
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
        let takes = purpose.takes();
        let mut first = world.cast_ray_tallied(from, along, reach, &takes.scenery(), tally);
        if let Some(props) = &self.props
            && let Some((low, high)) = swept(from, along, reach, 0.0)
        {
            for slot in props.meeting(takes.props, low, high) {
                let hit = world.cast_ray_on_body(BodyId(slot), from, along, reach, tally);
                // Of two as near, the scenery, and then the first prop.
                if let Some(hit) = hit
                    && first.is_none_or(|known| hit.distance < known.distance)
                {
                    first = Some(hit);
                }
            }
        }
        first.map(|hit| self.touch(hit.target, hit.point, hit.normal, hit.distance, hit.distance == 0.0))
    }

    /// The first thing a ball of `radius` meets, moved up to `reach` metres from `from` along `along`, which needn't be
    /// unit length. What it starts in counts, at no distance.
    pub fn sweep(&self, purpose: Purpose, radius: f32, from: Vec3, along: Vec3, reach: f32) -> Option<Touch> {
        let world = self.world.as_ref()?;
        let filter = self.filter(purpose, || swept(from, along, reach, radius));
        let hit = world.cast_shape(&Shape::Sphere { radius }, Pose::at(from), along, reach, &filter)?;
        Some(self.touch(hit.target, hit.point, hit.normal, hit.distance, hit.started_overlapping))
    }

    /// The way out of the thing that a ball of `radius` at `at` is deepest in, if it's in any.
    pub fn push_out(&self, purpose: Purpose, radius: f32, at: Vec3) -> Option<PushOut> {
        let world = self.world.as_ref()?;
        let filter = self.filter(purpose, || swept(at, Vec3::X, 0.0, radius));
        let deepest = world.penetration(&Shape::Sphere { radius }, Pose::at(at), &filter)?;
        Some(PushOut { normal: deepest.normal, depth: deepest.depth })
    }

    /// What `shape` overlaps at `pose`.
    pub fn overlap<const N: usize>(&self, purpose: Purpose, shape: &Shape, pose: Pose) -> Met<N> {
        let mut met = [HitTarget::Static(ColliderId(0)); N];
        let filter = self.filter(purpose, || shape.bounds_at(&pose));
        let found =
            self.world.as_ref().map_or(0, |world| world.overlap(shape, pose, &filter, &mut met).found);
        let mut whose = [Whose::Static(ColliderId(0)); N];
        for (whose, met) in whose.iter_mut().zip(&met).take(found) {
            *whose = self.whose(*met);
        }
        Met { found, whose }
    }

    /// Hands `visit` what `purpose` takes that has its bounds in the box from `low` to `high`: the scenery by its
    /// colliders' IDs, then the props. Gives back what the asker keeps to know whether it's still so
    /// ([`Self::moved_since`]).
    pub fn near<'a>(
        &'a self,
        purpose: Purpose,
        low: Vec3,
        high: Vec3,
        mut visit: impl FnMut(Near<'a>),
    ) -> Seen {
        let takes = purpose.takes();
        if let Some(world) = &self.world {
            world.statics_meeting(low, high, |view| {
                if takes.meets(view.memberships) {
                    visit(Near::Static(view));
                }
            });
        }
        if let Some(props) = &self.props {
            for slot in props.meeting(takes.props, low, high) {
                visit(Near::Prop(props.held(slot)));
            }
        }
        self.look(purpose, low, high)
    }

    /// The height of the floor under `origin`, within `reach` metres, as
    /// [`PhysicsWorld::floor_below`](sapphire_physics::PhysicsWorld::floor_below) says: scenery, but not ice, which
    /// lies on the water that asks.
    pub fn floor_below(&self, origin: Vec3, reach: f32) -> Option<f32> {
        self.world.as_ref()?.floor_below(origin, reach)
    }

    /// Whether `origin` lies under ground, by what's within `reach` metres over it, as
    /// [`PhysicsWorld::ground_over`](sapphire_physics::PhysicsWorld::ground_over) says.
    pub fn ground_over(&self, origin: Vec3, reach: f32) -> bool {
        self.world.as_ref().is_some_and(|world| world.ground_over(origin, reach))
    }

    /// What a question for `purpose` in this box asks physics for: the props too only if it may meet one, since physics
    /// would go through all of them.
    fn filter(
        &self,
        purpose: Purpose,
        bounds: impl FnOnce() -> Option<(Vec3, Vec3)>,
    ) -> sapphire_physics::QueryFilter {
        let takes = purpose.takes();
        let near = self.props.as_ref().is_some_and(|props| {
            bounds().is_some_and(|(low, high)| props.meeting(takes.props, low, high).next().is_some())
        });
        if near { takes.both() } else { takes.scenery() }
    }

    fn touch(
        &self,
        target: HitTarget,
        point: Vec3,
        normal: Vec3,
        distance: f32,
        starts_inside: bool,
    ) -> Touch {
        let velocity = match (target, &self.props) {
            (HitTarget::Body(BodyId(slot)), Some(props)) => props.held(slot).velocity_at(point),
            _ => Vec3::ZERO,
        };
        Touch { point, normal, distance, starts_inside, whose: self.whose(target), velocity }
    }

    fn whose(&self, target: HitTarget) -> Whose {
        match (target, &self.props) {
            (HitTarget::Static(id), _) => Whose::Static(id),
            (HitTarget::Body(BodyId(slot)), Some(props)) => Whose::Prop(props.held(slot).number),
            (HitTarget::Body(_), None) => unreachable!("the only bodies in this world are props"),
        }
    }
}
