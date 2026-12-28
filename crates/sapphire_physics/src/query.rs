//! Ray, shape and overlap queries over the whole world.

use std::cell::Cell;

use glam::Vec3;
use parry3d::bounding_volume::{Aabb, BoundingVolume};
use parry3d::math::Pose as ParryPose;
use parry3d::partitioning::{BvhLeafCost, BvhNode};
use parry3d::query::{self, Ray, RayCast, RayIntersection, sat};
use parry3d::shape::{Cuboid, FeatureId, Shape as ParryShape, TriMesh, Triangle};
use sapphire_colliders::{CollisionGroups, Group, GroupMask};

use crate::narrow::{self, Contact, Core, Sweep, SweepMode};
use crate::shape::{Convex, Pose, Shape};
use crate::stats::Counters;
use crate::world::{BodyEntry, BodyId, ColliderId, HitTarget, PhysicsWorld, StaticEntry, StaticGeometry};

/// What a query may hit: colliders and bodies in `groups`, except `exclude_body`, the run of IDs in
/// `exclude_bodies`, bodies in any of `exclude_groups` and colliders in any of `exclude_colliders`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryFilter {
    pub groups: GroupMask,
    /// Normally the body asking.
    pub exclude_body: Option<BodyId>,
    /// The first and last IDs of a run of bodies, both included. An excluded body takes no test and
    /// no room in a result list, which filtering a list afterward can't promise.
    pub exclude_bodies: Option<(BodyId, BodyId)>,
    /// Bodies in any of these are left out the same way, whatever else they're in. Colliders aren't
    /// asked: this is for a mark on some of the bodies of a group, as a fight marks a faction's hurtboxes.
    pub exclude_groups: GroupMask,
    /// Static colliders in any of these are left out, whatever else they're in: a tag on some scenery, as the
    /// water's floor ray leaves out a frozen surface ([`Group::Ice`], M6 V6b). Bodies aren't asked.
    pub exclude_colliders: GroupMask,
}

impl QueryFilter {
    pub const fn new(groups: GroupMask) -> Self {
        Self {
            groups,
            exclude_body: None,
            exclude_bodies: None,
            exclude_groups: GroupMask::NONE,
            exclude_colliders: GroupMask::NONE,
        }
    }

    pub const fn excluding(self, body: BodyId) -> Self {
        Self { exclude_body: Some(body), ..self }
    }

    /// Excludes every body from `first` to `last`, as when one actor owns several hurtboxes.
    pub const fn excluding_bodies(self, first: BodyId, last: BodyId) -> Self {
        Self { exclude_bodies: Some((first, last)), ..self }
    }

    /// Excludes every body in any of `groups`.
    pub const fn excluding_groups(self, groups: GroupMask) -> Self {
        Self { exclude_groups: groups, ..self }
    }

    /// Excludes every static collider in any of `groups`.
    pub const fn excluding_colliders(self, groups: GroupMask) -> Self {
        Self { exclude_colliders: groups, ..self }
    }

    fn excludes(&self, body: &BodyEntry) -> bool {
        self.exclude_body == Some(body.id)
            || self.exclude_bodies.is_some_and(|(first, last)| first <= body.id && body.id <= last)
            || self.exclude_groups.intersects(body.groups.memberships)
    }
}

/// A ray's first hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub target: HitTarget,
    /// Metres along the ray. Zero if it starts inside the target.
    pub distance: f32,
    pub point: Vec3,
    /// Against the ray, or straight back along it if it starts inside.
    pub normal: Vec3,
}

/// A shape cast's hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeHit {
    pub target: HitTarget,
    /// Metres the shape travels before it touches. Zero if it starts overlapping.
    pub distance: f32,
    /// [`Self::distance`] as a share of the cast's length.
    pub fraction: f32,
    /// On the target's surface.
    pub point: Vec3,
    /// Away from the target. For a box that starts overlapping, back along the cast: with no core
    /// to measure from, a real normal would take EPA.
    pub normal: Vec3,
    pub started_overlapping: bool,
}

impl ShapeHit {
    /// A hit nothing can have: the buffers `cast_shape_all` fills start as this.
    pub const NONE: Self = Self {
        target: HitTarget::Static(ColliderId(u32::MAX)),
        distance: f32::MAX,
        fraction: f32::MAX,
        point: Vec3::ZERO,
        normal: Vec3::Y,
        started_overlapping: false,
    };
}

/// How many results a list-filling query found, and how many fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overlaps {
    pub found: usize,
    pub written: usize,
}

/// How deep a shape sits in something, and the way out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Penetration {
    pub target: HitTarget,
    /// Away from the target: moving along this by [`Self::depth`] separates them.
    pub normal: Vec3,
    /// Metres, always positive.
    pub depth: f32,
    /// On the target's surface, or as near as an overlap has one.
    pub point: Vec3,
}

/// Which colliders and bodies a walk considers.
#[derive(Clone, Copy)]
pub(crate) enum Selector {
    Query(QueryFilter),
    Mover { id: BodyId, groups: CollisionGroups },
}

impl Selector {
    fn takes_static(self, entry: &StaticEntry) -> bool {
        match self {
            Self::Query(filter) => {
                filter.groups.intersects(entry.memberships)
                    && !filter.exclude_colliders.intersects(entry.memberships)
            }
            Self::Mover { groups, .. } => groups.filter.intersects(entry.memberships),
        }
    }

    fn takes_body(self, body: &BodyEntry) -> bool {
        match self {
            Self::Query(filter) => {
                filter.groups.intersects(body.groups.memberships) && !filter.excludes(body)
            }
            Self::Mover { id, groups } => id != body.id && groups.interacts_with(body.groups),
        }
    }
}

/// A sweep's hit in a tree's leaf, so `parry3d`'s best-first walk can rank it.
struct LeafSweep(Sweep);

impl BvhLeafCost for LeafSweep {
    fn cost(&self) -> f32 {
        self.0.distance
    }
}

/// The same for a ray: what the walk ranks it by, how far along the ray it lies, the normal against it, and whether
/// it met what it hit from behind ([`facing_away`]). The rank is the distance, but for ground's ray
/// ([`Exits::Ground`]) a hit at the start met on its front ranks a hair past it, so ground met at the start wins the
/// tie whatever order the tree holds them in (M6 W2b: a deck flush with a water's surface on a piling whose top is
/// at it).
struct LeafRay {
    rank: f32,
    distance: f32,
    normal: Vec3,
    away: bool,
}

/// What a ray does with a box it starts on the face of, within [`flush`] ([`PhysicsWorld::first_static_on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exits {
    /// Meets it as parry does, at its start, never asking whether the start is on a face: a plain cast's.
    Plain,
    /// Meets it, and tells the face the ray enters it through, which faces the start, from the one it leaves
    /// through: ground's ray up ([`PhysicsWorld::ground_over`], M6 W2b).
    Ground,
    /// Passes it if the ray leaves it through that face at once: the floor's ray down
    /// ([`PhysicsWorld::floor_below`], M6 W2b).
    Pass,
}

impl BvhLeafCost for LeafRay {
    fn cost(&self) -> f32 {
        self.rank
    }
}

/// How near a box's face a ray's start may lie and count as on it near the origin (M6 W2b): 0.1 mm, far under
/// anything authored and far over the error of an authored height less a box's centre in f32 (a dock centred at
/// 0.7 with a half-height of 0.2 has its underside a hair inside 0.5 there). Farther out, past about 200 m, [`flush`]
/// scales it with the start. The flush rule is a box's alone: a ball's or a capsule's underside is a point, and
/// parry tells a start inside them apart in ways of its own.
const FLUSH: f32 = 1e-4;

/// How near a box's face a ray's start at `origin` may lie and count as on it (M6 W2b): [`FLUSH`], or four ulps of
/// the start's largest coordinate where that is more, since an authored height and a box's centre each round by
/// half an ulp there and the box's frame by about as much again (at 2048 m an ulp is 0.24 mm; at 16 km, a zone's
/// farthest, the tolerance is 7.8 mm). Plain arithmetic on the start, so every platform agrees.
fn flush(origin: Vec3) -> f32 {
    FLUSH.max(origin.abs().max_element() * 4.0 * f32::EPSILON)
}

/// Where a ray's start lies on a solid box it meets at once ([`flush_on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flush {
    /// Within [`flush`] of the face the ray enters the box through: the face faces the start (a dock's underside,
    /// seen from the water's surface by the ray up).
    Enters,
    /// Within [`flush`] of the face the ray leaves through (the same underside, seen by the ray down).
    Leaves,
}

/// Whether a ray meeting `convex` at once (`hit`, a solid cast) starts on one of its faces, within [`flush`]: for
/// a box only, else none. Parry gives a start exactly on the face it enters through that face's normal, and any
/// other start inside no normal; the hollow casts each way from there then say how far the faces lie.
fn flush_on(convex: &Convex, pose: &ParryPose, ray: &Ray, hit: &RayIntersection) -> Option<Flush> {
    if !matches!(convex, Convex::Box(_)) || hit.time_of_impact != 0.0 {
        return None;
    }
    if hit.normal != Vec3::ZERO {
        return Some(Flush::Enters);
    }
    let flush = flush(ray.origin);
    let exit = |ray: &Ray| convex.shape().cast_ray(pose, ray, f32::MAX, false).filter(|&toi| toi <= flush);
    // Both faces of a thin box can be within tolerance. The nearer one wins from
    // either direction. Halfway between them, the point is inside the solid.
    match (exit(ray), exit(&Ray::new(ray.origin, -ray.dir))) {
        (Some(leaves), Some(enters)) if enters < leaves => Some(Flush::Enters),
        (Some(leaves), Some(enters)) if enters == leaves => None,
        (Some(_), _) => Some(Flush::Leaves),
        (None, Some(_)) => Some(Flush::Enters),
        (None, None) => None,
    }
}

/// Whether a ray met `geometry` from behind (M6 W2b): a triangle of a mesh or a height field facing the way the ray
/// runs, so its front faces away from where the ray started (parry's [`FeatureId::Face`] 1 for a triangle; a
/// field's and a mesh's triangles face up, counter-clockwise seen from above), or a solid it started in. A solid
/// met from outside is met on its front, and so is a box whose face the ray starts on (within [`flush`]) and enters
/// it through: met at once, but through a face that faces the start (a dock's underside flush with a water's
/// surface, `flush` [`Flush::Enters`]).
fn facing_away(geometry: &StaticGeometry, hit: &RayIntersection, flush: Option<Flush>) -> bool {
    match geometry {
        StaticGeometry::Convex(_) => hit.time_of_impact == 0.0 && flush != Some(Flush::Enters),
        StaticGeometry::Mesh(_) | StaticGeometry::Field(_) => hit.feature == FeatureId::Face(1),
    }
}

fn valid_range(range: f32) -> bool {
    range.is_finite() && range >= 0.0
}

fn query_shape(shape: &Shape, pose: Pose) -> Option<(Convex, ParryPose)> {
    (shape.is_valid() && pose.is_valid()).then(|| (shape.to_convex(), pose.to_parry()))
}

/// What to start a best-first walk's bound at for a query's range to include its end. A walk keeps only
/// what's strictly nearer than its bound, which is right for what it has already found, so a tie stays
/// with whatever it reached first, and a float past the end is the one bound that also takes in the end.
pub(crate) fn past(range: f32) -> f32 {
    range.next_up()
}

/// The time a ray from the origin along `direction` takes to reach `node` grown by a shape's box
/// (its Minkowski sum), or `f32::MAX`: a shape reaching the node can't happen sooner.
fn sweep_cost(node: &BvhNode, shape_box: &Aabb, direction: &Ray, best: f32) -> f32 {
    let shift = -shape_box.center();
    let margin = shape_box.half_extents();
    let sum = Aabb { mins: node.mins() + shift - margin, maxs: node.maxs() + shift + margin };
    sum.cast_local_ray(direction, best, true).unwrap_or(f32::MAX)
}

/// A ray as the walks down a tree read it against each node's box, its direction inverted once for all of them.
struct RayWalk {
    origin: Vec3,
    /// One over the direction. Along an axis the ray doesn't move on it's positive infinity, so a box beside the
    /// ray there is never reached, and one the ray runs in the face of gives `NaN`, which bounds nothing.
    inverse: Vec3,
}

impl RayWalk {
    /// How much later a ray may seem to enter a box than leave it and still meet it. Each time along the ray
    /// takes three roundings, so two that are equal can come out seven half steps of a float apart.
    const ROUNDING: f32 = 1.0 + 4.0 * f32::EPSILON;

    fn new(ray: &Ray) -> Self {
        let over = |d: f32| if d == 0.0 { f32::INFINITY } else { d.recip() };
        Self { origin: ray.origin, inverse: Vec3::new(over(ray.dir.x), over(ray.dir.y), over(ray.dir.z)) }
    }

    /// How far along the ray it reaches `node`, or `f32::MAX` if not by `best`. A ray through an edge or corner
    /// of a box rounds to either side of it, and past the box beside it the other way, so it gets the benefit of
    /// the doubt: a ray through a shared edge must reach one of its triangles.
    fn cost(&self, node: &BvhNode, best: f32) -> f32 {
        let (mins, maxs) = (node.mins(), node.maxs());
        let (mut enter, mut leave) = (0.0_f32, best);
        for axis in 0..3 {
            let (from, over) = (self.origin[axis], self.inverse[axis]);
            let (near, far) = if over < 0.0 { (maxs[axis], mins[axis]) } else { (mins[axis], maxs[axis]) };
            enter = enter.max((near - from) * over);
            leave = leave.min((far - from) * over);
        }
        if enter > leave * Self::ROUNDING {
            return f32::MAX;
        }
        // A walk takes only what's under `best`, which one at the very end of the ray can round past.
        enter.min(best * (1.0 - f32::EPSILON))
    }
}

/// What ray casts made through [`PhysicsWorld::cast_ray_tallied`] have done, counted by whoever holds
/// it rather than by the world: presentation casting between fixed steps (the stage's occlusion rays,
/// M6 U6) keeps its work out of [`PhysicsWorld::take_stats`], so the simulation's per-step tally reads
/// the same with it or without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RayTally {
    /// Ray casts, a zero direction's included, as [`PhysicsStats::ray_casts`] counts them.
    ///
    /// [`PhysicsStats::ray_casts`]: crate::PhysicsStats::ray_casts
    pub rays: u32,
    /// Shapes those rays tested past the broadphase, as [`PhysicsStats::narrow_tests`] counts them.
    ///
    /// [`PhysicsStats::narrow_tests`]: crate::PhysicsStats::narrow_tests
    pub narrow_tests: u32,
}

impl PhysicsWorld {
    /// The first thing a ray hits within `max_distance`, what it reaches at exactly that distance
    /// included, as in every query here. `direction` needn't be unit length; a zero one hits nothing.
    /// Counted in the world's [`take_stats`](Self::take_stats).
    pub fn cast_ray(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
        filter: &QueryFilter,
    ) -> Option<RayHit> {
        let mut tally = RayTally::default();
        let hit = self.cast_ray_tallied(origin, direction, max_distance, filter, &mut tally);
        Counters::add(&self.counters.ray_casts, tally.rays);
        Counters::add(&self.counters.narrow_tests, tally.narrow_tests);
        hit
    }

    /// [`cast_ray`](Self::cast_ray)'s walk, hit for hit, counted into `tally` and never into the
    /// world's [`take_stats`](Self::take_stats): for casts between fixed steps that the simulation's
    /// tally mustn't see. Allocates nothing, as every query here.
    pub fn cast_ray_tallied(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
        filter: &QueryFilter,
        tally: &mut RayTally,
    ) -> Option<RayHit> {
        profiling::scope!("PhysicsWorld::cast_ray");
        tally.rays += 1;
        if !origin.is_finite() || !valid_range(max_distance) {
            return None;
        }
        let direction = direction.try_normalize()?;
        let ray = Ray::new(origin, direction);
        let selector = Selector::Query(*filter);
        let tests = Cell::new(0u32);
        let limit = past(max_distance);

        let mut best = self
            .first_static_on(&ray, limit, selector, Exits::Plain, &tests)
            .map(|(leaf, hit)| (HitTarget::Static(self.statics[leaf as usize].id), hit.distance, hit.normal));

        let mut reach = best.map_or(limit, |hit| hit.1);
        for body in self.body_candidates(selector) {
            if !selector.takes_body(body) {
                continue;
            }
            tests.set(tests.get() + 1);
            if let Some(hit) = body.shape.to_convex().shape().cast_ray_and_get_normal(
                &body.pose().to_parry(),
                &ray,
                reach,
                true,
            ) && hit.time_of_impact < reach
            {
                reach = hit.time_of_impact;
                best = Some((HitTarget::Body(body.id), hit.time_of_impact, hit.normal));
            }
        }
        tally.narrow_tests += tests.get();

        best.map(|(target, distance, normal)| RayHit {
            target,
            distance,
            point: origin + direction * distance,
            normal: normal.try_normalize().unwrap_or(-direction),
        })
    }

    /// The height of the first scenery straight down from `origin` within `reach` metres, its end included: the floor
    /// under a water body's surface, which `sapphire_zone`'s water query measures depth to (M6 W2). Only static
    /// colliders in [`Group::World`] count, never a body, so a swimmer under the surface doesn't stand in for the bed,
    /// and never a frozen surface ([`Group::Ice`], M6 V6b), which lies at the surface's own height: the floor under ice
    /// is the bed under it. A ray that starts inside a solid collider meets it at `origin`; one that starts on a box's
    /// underside, within 0.1 mm of it (more past about 200 m from the origin, where f32 rounds coarser), leaving it at
    /// once (a dock or a raft whose bottom lies at the surface, M6 W2b), passes it, so the floor under it is the bed, as
    /// [`ground_over`](Self::ground_over) leaves the water there alone. Both queries use the nearer face when
    /// both are within tolerance, treating a start exactly between the faces as inside.
    /// It's counted in [`take_stats`](Self::take_stats) as one ray, as a [`cast_ray`](Self::cast_ray) is. Allocates
    /// nothing.
    pub fn floor_below(&self, origin: Vec3, reach: f32) -> Option<f32> {
        profiling::scope!("PhysicsWorld::floor_below");
        Counters::add(&self.counters.ray_casts, 1);
        if !origin.is_finite() || !valid_range(reach) {
            return None;
        }
        let scenery = Selector::Query(
            QueryFilter::new(Group::World.mask())
                .excluding_groups(GroupMask::ALL)
                .excluding_colliders(Group::Ice.mask()),
        );
        let tests = Cell::new(0u32);
        let ray = Ray::new(origin, Vec3::NEG_Y);
        let floor = self.first_static_on(&ray, past(reach), scenery, Exits::Pass, &tests);
        Counters::add(&self.counters.narrow_tests, tests.get());
        floor.map(|(_, hit)| origin.y - hit.distance)
    }

    /// Whether `origin` lies under ground (M6 W2b): whether the first scenery straight up from it within `reach`
    /// metres, its end included, faces away from it, the underside of one-sided ground: a mesh's or a height field's
    /// triangle seen from below, or a solid collider it starts inside. The water query asks it of a body's surface,
    /// since a ray down from inside open mesh ground meets nothing and can't say so. A solid's underside and a
    /// downward-facing triangle (a ceiling, a closed mesh's underside) are scenery over it, not ground, a box's
    /// underside flush with the point too, within 0.1 mm of it (more past about 200 m from the origin; a dock or a raft
    /// whose bottom lies at the surface; the flush rule is a box's alone); so is nothing at all. A point on ground's top
    /// (on an upward triangle, or a solid's top face) is under it, as a ray from there meets it at once, and that ground
    /// wins over a box's underside flush with the same point (a deck on a piling whose top is at the surface). As
    /// [`floor_below`](Self::floor_below), only static
    /// colliders in [`Group::World`] count, never a frozen surface ([`Group::Ice`], M6 V6b), which lies at its water's
    /// surface where the water query starts this ray: ice is no ground over its own water. It's counted in
    /// [`take_stats`](Self::take_stats) as one ray. Allocates nothing.
    pub fn ground_over(&self, origin: Vec3, reach: f32) -> bool {
        profiling::scope!("PhysicsWorld::ground_over");
        Counters::add(&self.counters.ray_casts, 1);
        if !origin.is_finite() || !valid_range(reach) {
            return false;
        }
        let scenery =
            Selector::Query(QueryFilter::new(Group::World.mask()).excluding_colliders(Group::Ice.mask()));
        let tests = Cell::new(0u32);
        let over =
            self.first_static_on(&Ray::new(origin, Vec3::Y), past(reach), scenery, Exits::Ground, &tests);
        Counters::add(&self.counters.narrow_tests, tests.get());
        over.is_some_and(|(_, hit)| hit.away)
    }

    /// A ray's first hit among the statics `selector` takes, strictly nearer than `limit`, by its leaf: the walk
    /// every ray here shares, each shape it tests past the broadphase counted in `tests`; `exits` says what the ray
    /// does with a box it starts on the face of ([`Exits`]).
    fn first_static_on(
        &self,
        ray: &Ray,
        limit: f32,
        selector: Selector,
        exits: Exits,
        tests: &Cell<u32>,
    ) -> Option<(u32, LeafRay)> {
        let walk = RayWalk::new(ray);
        self.tree.find_best(
            limit,
            |node: &BvhNode, best| walk.cost(node, best),
            |leaf, best| {
                let entry = &self.statics[leaf as usize];
                if !selector.takes_static(entry) {
                    return None;
                }
                tests.set(tests.get() + 1);
                let (hit, flush) = match &entry.geometry {
                    StaticGeometry::Convex(convex) => {
                        let hit = convex.shape().cast_ray_and_get_normal(&entry.pose, ray, best, true)?;
                        let flush = match exits {
                            Exits::Plain => None,
                            Exits::Ground | Exits::Pass => flush_on(convex, &entry.pose, ray, &hit),
                        };
                        // A box the ray starts on the face of and leaves through at once.
                        if exits == Exits::Pass && flush == Some(Flush::Leaves) {
                            return None;
                        }
                        (hit, flush)
                    }
                    StaticGeometry::Mesh(mesh) => {
                        let local = ray.inverse_transform_by(&entry.pose);
                        let walk = RayWalk::new(&local);
                        let (_, hit) = mesh.bvh().find_best(
                            best,
                            |node: &BvhNode, bound| walk.cost(node, bound),
                            |index, bound| ray_triangle(&local, &mesh.triangle(index), bound),
                        )?;
                        (hit.transform_by(&entry.pose), None)
                    }
                    StaticGeometry::Field(field) => (field.cast_ray(&entry.pose, ray, best)?, None),
                };
                let distance = hit.time_of_impact;
                let away = facing_away(&entry.geometry, &hit, flush);
                let rank = if exits == Exits::Ground && distance == 0.0 && !away {
                    f32::MIN_POSITIVE
                } else {
                    distance
                };
                Some(LeafRay { rank, distance, normal: hit.normal, away })
            },
        )
    }

    /// The first thing `shape` hits, swept from `pose` along `direction` for `max_distance`. A
    /// shape starting in or touching something hits it at distance zero, whichever way it's headed.
    /// `direction` needn't be unit length; a zero one hits nothing.
    pub fn cast_shape(
        &self,
        shape: &Shape,
        pose: Pose,
        direction: Vec3,
        max_distance: f32,
        filter: &QueryFilter,
    ) -> Option<ShapeHit> {
        profiling::scope!("PhysicsWorld::cast_shape");
        Counters::add(&self.counters.shape_casts, 1);
        let direction = direction.try_normalize()?;
        let (convex, start) = query_shape(shape, pose)?;
        let bounds = convex.checked_bounds(&start)?;
        self.first_sweep(
            &convex,
            (&start, &bounds),
            direction,
            max_distance,
            Selector::Query(*filter),
            SweepMode::Query,
        )
        .map(|(target, sweep)| shape_hit(target, sweep, max_distance))
    }

    /// Everything `shape` hits along a sweep, nearest first (ties by [`HitTarget`]), into `out`:
    /// each collider or body once. A mesh or height field collider reports its first triangle hit, so
    /// terrain reports once a cell. A negative range hits nothing, as with [`Self::cast_shape`], even in
    /// something a shape starts inside.
    pub fn cast_shape_all(
        &self,
        shape: &Shape,
        pose: Pose,
        direction: Vec3,
        max_distance: f32,
        filter: &QueryFilter,
        out: &mut [ShapeHit],
    ) -> Overlaps {
        profiling::scope!("PhysicsWorld::cast_shape_all");
        Counters::add(&self.counters.shape_casts, 1);
        // A sweep asks whether cores overlap before it looks at its range.
        if !valid_range(max_distance) {
            return Overlaps::default();
        }
        let Some(direction) = direction.try_normalize() else {
            return Overlaps::default();
        };
        let Some((convex, start)) = query_shape(shape, pose) else {
            return Overlaps::default();
        };
        let Some(bounds) = convex.checked_bounds(&start) else {
            return Overlaps::default();
        };
        let swept = swept_box(&convex, &start, &bounds, direction, max_distance);
        let selector = Selector::Query(*filter);
        let mut tests = 0;
        let mut results = Overlaps::default();
        let mut keep = |hit: ShapeHit| {
            results.found += 1;
            insert_sorted(out, &mut results.written, hit, |a, b| {
                a.distance.total_cmp(&b.distance).then(a.target.cmp(&b.target))
            });
        };

        // Most combat sweeps ask for hurtboxes alone, with no scenery in that group.
        if filter.groups.intersects(self.static_groups) {
            for leaf in self.tree.leaves(|node: &BvhNode| node.aabb().intersects(&swept)) {
                let entry = &self.statics[leaf as usize];
                if !selector.takes_static(entry) {
                    continue;
                }
                tests += 1;
                let target = HitTarget::Static(entry.id);
                if let Some(sweep) =
                    entry.sweep(&convex, &start, direction, max_distance, SweepMode::Query, &mut tests)
                {
                    keep(shape_hit(target, sweep, max_distance));
                }
            }
        }
        for body in self.body_candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(&swept) {
                continue;
            }
            tests += 1;
            let target = body.shape.to_convex().core();
            if let Some(sweep) = narrow::sweep(
                &target,
                &body.pose().to_parry(),
                &convex.core(),
                &start,
                direction,
                max_distance,
                SweepMode::Query,
            ) {
                keep(shape_hit(HitTarget::Body(body.id), sweep, max_distance));
            }
        }

        Counters::add(&self.counters.narrow_tests, tests);
        Counters::add(&self.counters.results_dropped, (results.found - results.written) as u32);
        results
    }

    /// Everything `shape` overlaps at `pose`, sorted by [`HitTarget`], into `out`.
    pub fn overlap(
        &self,
        shape: &Shape,
        pose: Pose,
        filter: &QueryFilter,
        out: &mut [HitTarget],
    ) -> Overlaps {
        profiling::scope!("PhysicsWorld::overlap");
        Counters::add(&self.counters.overlap_queries, 1);
        let Some((convex, at)) = query_shape(shape, pose) else {
            return Overlaps::default();
        };
        let Some(area) = convex.checked_bounds(&at) else {
            return Overlaps::default();
        };
        let selector = Selector::Query(*filter);
        let mut tests = 0;
        let mut results = Overlaps::default();
        let mut keep = |target: HitTarget| {
            results.found += 1;
            insert_sorted(out, &mut results.written, target, |a, b| a.cmp(b));
        };

        for leaf in self.tree.leaves(|node: &BvhNode| node.aabb().intersects(&area)) {
            let entry = &self.statics[leaf as usize];
            if !selector.takes_static(entry) {
                continue;
            }
            tests += 1;
            let meets = match &entry.geometry {
                StaticGeometry::Convex(target) => overlaps(&at, convex.shape(), &entry.pose, target.shape()),
                StaticGeometry::Mesh(mesh) => overlaps(&at, convex.shape(), &entry.pose, mesh.as_ref()),
                StaticGeometry::Field(field) => field.intersects(&entry.pose, &at, convex.shape()),
            };
            if meets {
                keep(HitTarget::Static(entry.id));
            }
        }
        for body in self.body_candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(&area) {
                continue;
            }
            tests += 1;
            if overlaps(&at, convex.shape(), &body.pose().to_parry(), body.shape.to_convex().shape()) {
                keep(HitTarget::Body(body.id));
            }
        }

        Counters::add(&self.counters.narrow_tests, tests);
        Counters::add(&self.counters.results_dropped, (results.found - results.written) as u32);
        results
    }

    /// The deepest thing a sphere or capsule at `pose` overlaps, and the way out of it. `None` if
    /// it overlaps nothing, or for a box, whose depth would take EPA.
    pub fn penetration(&self, shape: &Shape, pose: Pose, filter: &QueryFilter) -> Option<Penetration> {
        profiling::scope!("PhysicsWorld::penetration");
        Counters::add(&self.counters.penetration_queries, 1);
        let (convex, at) = query_shape(shape, pose)?;
        let area = convex.checked_bounds(&at)?;
        self.deepest_overlap(&convex, &at, &area, Selector::Query(*filter))
    }

    /// The nearest hit of a sweep over statics and bodies. The caller has checked the starting bounds.
    pub(crate) fn first_sweep(
        &self,
        mover: &Convex,
        (start, box_at_start): (&ParryPose, &Aabb),
        direction: Vec3,
        max_distance: f32,
        selector: Selector,
        mode: SweepMode,
    ) -> Option<(HitTarget, Sweep)> {
        let tests = Cell::new(0u32);
        if !valid_range(max_distance) {
            return None;
        }
        let limit = past(max_distance);
        // The tree's boxes are in world space: a ray from the origin measures how far `mover`
        // travels before its box reaches theirs, as `parry3d`'s own composite cast does.
        let ray = Ray::new(Vec3::ZERO, direction);
        let mut best = self
            .tree
            .find_best(
                limit,
                |node: &BvhNode, best| sweep_cost(node, box_at_start, &ray, best),
                |leaf, best| {
                    let entry = &self.statics[leaf as usize];
                    if !selector.takes_static(entry) {
                        return None;
                    }
                    let mut count = tests.get() + 1;
                    let sweep = entry.sweep(mover, start, direction, best, mode, &mut count);
                    tests.set(count);
                    sweep.map(LeafSweep)
                },
            )
            .map(|(leaf, hit)| (HitTarget::Static(self.statics[leaf as usize].id), hit.0));

        let mut reach = best.map_or(limit, |hit| hit.1.distance);
        // The strict comparison bound can be infinity at f32::MAX. Only the finite path
        // belongs in the swept box, where a stationary axis would multiply infinity by zero.
        let swept = swept_box(mover, start, box_at_start, direction, reach.min(f32::MAX));
        for body in self.body_candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(&swept) {
                continue;
            }
            tests.set(tests.get() + 1);
            let target = body.shape.to_convex().core();
            let core = mover.core();
            if let Some(sweep) =
                narrow::sweep(&target, &body.pose().to_parry(), &core, start, direction, reach, mode)
                && sweep.distance < reach
            {
                reach = sweep.distance;
                best = Some((HitTarget::Body(body.id), sweep));
            }
        }
        Counters::add(&self.counters.narrow_tests, tests.get());
        best
    }

    /// The deepest overlap of a sphere or capsule over statics and bodies. Ties go to whichever
    /// the walk reaches first, which a world's contents alone decide.
    pub(crate) fn deepest_overlap(
        &self,
        mover: &Convex,
        at: &ParryPose,
        area: &Aabb,
        selector: Selector,
    ) -> Option<Penetration> {
        if !mover.is_round() {
            return None;
        }
        let core = mover.core();
        let mut tests = 0;
        let mut deepest: Option<Penetration> = None;
        let mut consider = |target: HitTarget, contact: Option<Contact>| {
            if let Some(contact) = contact
                && contact.separation < 0.0
                && deepest.is_none_or(|known| -contact.separation > known.depth)
            {
                deepest = Some(Penetration {
                    target,
                    normal: contact.normal,
                    depth: -contact.separation,
                    point: contact.point,
                });
            }
        };

        for leaf in self.tree.leaves(|node: &BvhNode| node.aabb().intersects(area)) {
            let entry = &self.statics[leaf as usize];
            if !selector.takes_static(entry) {
                continue;
            }
            let target = HitTarget::Static(entry.id);
            match &entry.geometry {
                StaticGeometry::Convex(convex) => {
                    tests += 1;
                    consider(target, narrow::contact(&convex.core(), &entry.pose, &core, at, 0.0));
                }
                StaticGeometry::Mesh(mesh) => {
                    let contact = deepest_in_mesh(mesh, &entry.pose, mover, &core, at, &mut tests);
                    consider(target, contact);
                }
                StaticGeometry::Field(field) => {
                    consider(target, field.deepest(&entry.pose, mover, &core, at, &mut tests));
                }
            }
        }
        for body in self.body_candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(area) {
                continue;
            }
            tests += 1;
            let contact =
                narrow::contact(&body.shape.to_convex().core(), &body.pose().to_parry(), &core, at, 0.0);
            consider(HitTarget::Body(body.id), contact);
        }
        Counters::add(&self.counters.narrow_tests, tests);
        deepest
    }
}

impl StaticEntry {
    /// Sweeps `mover` against this collider, up to `reach`.
    fn sweep(
        &self,
        mover: &Convex,
        start: &ParryPose,
        direction: Vec3,
        reach: f32,
        mode: SweepMode,
        tests: &mut u32,
    ) -> Option<Sweep> {
        match &self.geometry {
            StaticGeometry::Convex(convex) => {
                narrow::sweep(&convex.core(), &self.pose, &mover.core(), start, direction, reach, mode)
            }
            StaticGeometry::Mesh(mesh) => {
                sweep_mesh(mesh, &self.pose, mover, start, direction, reach, mode, tests)
            }
            StaticGeometry::Field(field) => {
                field.sweep(&self.pose, mover, start, direction, reach, mode, tests)
            }
        }
    }
}

/// A ray this near a triangle's own plane, by the sine of the angle between them, runs in it but for rounding.
const EDGE_ON: f32 = 1e-6;

/// A local ray against one triangle. Project along the ray onto the plane perpendicular to
/// its largest component. A shared edge uses the same two products in either triangle,
/// subtracted in reverse order. Independent barycentric sums can round both sides out.
/// Keep the usual single-precision plane distance and facing for the replay and ground tests.
pub(crate) fn ray_triangle(ray: &Ray, triangle: &Triangle, bound: f32) -> Option<RayIntersection> {
    let Triangle { a, b, c } = *triangle;
    let normal = (b - a).cross(c - a);
    let facing = normal.dot(ray.dir);
    // Edge on, what's left of the facing is rounding, and dividing by it would put a hit anywhere along the ray.
    if facing * facing <= EDGE_ON * EDGE_ON * normal.length_squared() {
        return None;
    }
    let offset = (a - ray.origin).dot(normal);
    let distance = offset * facing.recip();
    if !(distance >= 0.0 && distance < bound) {
        return None;
    }

    // The common scale dir[k] avoids division. Widen before the translation so a
    // grazing ray can still distinguish either side without expanding the perimeter.
    let k = ray.dir.abs().max_position();
    let (i, j) = ((k + 1) % 3, (k + 2) % 3);
    let dir = ray.dir.as_dvec3();
    let project = |vertex: Vec3| {
        let v = vertex.as_dvec3() - ray.origin.as_dvec3();
        [v[i] * dir[k] - v[k] * dir[i], v[j] * dir[k] - v[k] * dir[j]]
    };
    let [a, b, c] = [a, b, c].map(project);
    let edge = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - q[0] * p[1];
    let sides = [edge(a, b), edge(b, c), edge(c, a)];
    if sides.iter().any(|&s| s < 0.0) && sides.iter().any(|&s| s > 0.0) {
        return None;
    }
    let back = facing > 0.0;
    let normal = if back { -normal } else { normal }.normalize();
    Some(RayIntersection::new(distance, normal, FeatureId::Face(u32::from(back))))
}

/// A sweep over a mesh's triangles, best first. Everything's in the mesh's space until the end.
#[expect(clippy::too_many_arguments, reason = "the one sweep with a mesh's tree to walk")]
fn sweep_mesh(
    mesh: &TriMesh,
    mesh_pose: &ParryPose,
    mover: &Convex,
    start: &ParryPose,
    direction: Vec3,
    reach: f32,
    mode: SweepMode,
    tests: &mut u32,
) -> Option<Sweep> {
    let local_start = mesh_pose.inv_mul(start);
    let local_direction = mesh_pose.rotation.inverse() * direction;
    let box_at_start = mover.aabb(&local_start);
    let ray = Ray::new(Vec3::ZERO, local_direction);
    let core = mover.core();
    let count = Cell::new(*tests);
    let hit = mesh.bvh().find_best(
        past(reach),
        |node: &BvhNode, best| sweep_cost(node, &box_at_start, &ray, best),
        |triangle, best| {
            count.set(count.get() + 1);
            let triangle = Core::triangle(mesh.triangle(triangle));
            narrow::sweep(&triangle, &ParryPose::IDENTITY, &core, &local_start, local_direction, best, mode)
                .map(LeafSweep)
        },
    );
    *tests = count.get();
    let (_, LeafSweep(sweep)) = hit?;
    Some(Sweep {
        normal: mesh_pose.rotation * sweep.normal,
        point: mesh_pose.transform_point(sweep.point),
        ..sweep
    })
}

/// The deepest overlap among the triangles a sphere or capsule's box reaches.
fn deepest_in_mesh(
    mesh: &TriMesh,
    mesh_pose: &ParryPose,
    mover: &Convex,
    core: &Core,
    at: &ParryPose,
    tests: &mut u32,
) -> Option<Contact> {
    let local = mesh_pose.inv_mul(at);
    let area = mover.aabb(&local);
    let mut deepest: Option<Contact> = None;
    for triangle in mesh.bvh().leaves(|node: &BvhNode| node.aabb().intersects(&area)) {
        *tests += 1;
        let triangle = Core::triangle(mesh.triangle(triangle));
        if let Some(contact) = narrow::contact(&triangle, &ParryPose::IDENTITY, core, &local, 0.0)
            && deepest.is_none_or(|known| contact.separation < known.separation)
        {
            deepest = Some(contact);
        }
    }
    let deepest = deepest?;
    Some(Contact {
        normal: mesh_pose.rotation * deepest.normal,
        point: mesh_pose.transform_point(deepest.point),
        separation: deepest.separation,
    })
}

fn overlaps(pose1: &ParryPose, shape1: &dyn ParryShape, pose2: &ParryPose, shape2: &dyn ParryShape) -> bool {
    if let (Some(box1), Some(box2)) = (shape1.as_cuboid(), shape2.as_cuboid()) {
        return boxes_overlap(box1, box2, &pose1.inv_mul(pose2));
    }
    query::intersection_test(pose1, shape1, pose2, shape2).is_ok_and(|result| result.intersecting)
}

/// Whether two boxes meet, the second at `pose12` in the first's space, by the axes parry's own test takes. That
/// one asserts that a box past two of the other's faces is past the edge between them, which rounding breaks when
/// the two stand edge to edge.
fn boxes_overlap(box1: &Cuboid, box2: &Cuboid, pose12: &ParryPose) -> bool {
    sat::cuboid_support_map_find_local_separating_normal_oneway(box1, box2, pose12).0 <= 0.0
        && sat::cuboid_support_map_find_local_separating_normal_oneway(box2, box1, &pose12.inverse()).0 <= 0.0
        && sat::cuboid_cuboid_find_local_separating_edge_twoway(box1, box2, pose12).0 <= 0.0
}

fn swept_box(shape: &Convex, start: &ParryPose, bounds: &Aabb, direction: Vec3, distance: f32) -> Aabb {
    let end = ParryPose::from_parts(start.translation + direction * distance, start.rotation);
    bounds.merged(&shape.aabb(&end))
}

pub(crate) fn shape_hit(target: HitTarget, sweep: Sweep, max_distance: f32) -> ShapeHit {
    ShapeHit {
        target,
        distance: sweep.distance,
        fraction: if max_distance > 0.0 { sweep.distance / max_distance } else { 0.0 },
        point: sweep.point,
        normal: sweep.normal,
        started_overlapping: sweep.overlapping,
    }
}

/// Keeps `out` sorted while it fills, dropping whichever sorts last once it's full.
pub(crate) fn insert_sorted<T: Copy>(
    out: &mut [T],
    written: &mut usize,
    value: T,
    order: impl Fn(&T, &T) -> std::cmp::Ordering,
) {
    let place = out[..*written].partition_point(|known| order(known, &value).is_lt());
    if place == out.len() {
        return;
    }
    if *written < out.len() {
        *written += 1;
    }
    out[place..*written].rotate_right(1);
    out[place] = value;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::BodyDesc;

    #[test]
    fn body_candidates_preserve_the_full_scan_as_slots_and_groups_change() {
        // The simulation reserves 18 slots per actor, even in a nearly empty world.
        assert!(size_of::<BodyEntry>() <= 80, "{}", size_of::<BodyEntry>());
        let character = CollisionGroups::new(Group::Character.mask(), Group::Character.mask());
        let side = GroupMask::mark(3);
        let passive = CollisionGroups::new(Group::Hurtbox.mask() | side, GroupMask::NONE);
        let blocker = CollisionGroups::new(Group::World | Group::CharacterBlocker, side);
        let body = |id, groups| BodyDesc {
            id: BodyId(id),
            groups,
            shape: Shape::Sphere { radius: 0.5 },
            pose: Pose::IDENTITY,
        };
        let mover = Selector::Mover { id: BodyId(0), groups: character };
        let query = |groups| Selector::Query(QueryFilter::new(groups));
        let check = |world: &PhysicsWorld| {
            for selector in [
                mover,
                Selector::Mover { id: BodyId(0), groups: CollisionGroups::new(side, Group::World.mask()) },
                query(character.memberships),
                query(passive.memberships),
                query(side),
                query(GroupMask::ALL),
                Selector::Query(QueryFilter::new(Group::Hurtbox | Group::World).excluding_groups(side)),
                Selector::Query(QueryFilter::new(side).excluding_groups(side)),
            ] {
                let accepts = |body: &&BodyEntry| selector.takes_body(body);
                let expected = world.bodies.iter().filter(accepts).map(|body| body.id);
                let found = world.body_candidates(selector).iter().filter(accepts).map(|body| body.id);
                assert!(found.eq(expected));
            }
        };
        let mut world = PhysicsWorld::new(vec![], 4).unwrap();
        world.add_body(body(3, character)).unwrap();
        world.set_body(body(5, passive)).unwrap();
        assert!(world.body_candidates(query(Group::World.mask())).is_empty());
        assert_eq!(world.body_candidates(mover).len(), 1);
        world.add_body(body(2, passive)).unwrap();
        world.add_body(body(1, character)).unwrap();
        check(&world);
        world.set_body_groups(BodyId(5), character).unwrap();
        check(&world);
        world.set_body(body(3, passive)).unwrap();
        world.remove_body(BodyId(2));
        check(&world);
        world.set_body(body(6, passive)).unwrap();
        world.set_body(body(6, character)).unwrap();
        check(&world);
        world.set_body(body(5, blocker)).unwrap();
        world.set_body_groups(BodyId(6), passive).unwrap();
        check(&world);

        let mut changed = body(6, passive);
        changed.pose.position.x = -0.0;
        changed.pose.rotation.y = -0.0;
        world.set_body(changed).unwrap();
        let pose = world.body_pose(BodyId(6)).unwrap();
        assert!(pose.position.x.is_sign_negative() && pose.rotation.y.is_sign_negative());
    }

    #[test]
    fn insert_sorted_keeps_the_smallest() {
        let mut out = [0; 3];
        let mut written = 0;
        for value in [5, 1, 4, 3, 2] {
            insert_sorted(&mut out, &mut written, value, |a, b| a.cmp(b));
        }
        assert_eq!(written, 3);
        assert_eq!(out, [1, 2, 3]);
    }

    #[test]
    fn insert_sorted_fits_an_empty_buffer() {
        let mut out: [i32; 0] = [];
        let mut written = 0;
        insert_sorted(&mut out, &mut written, 1, |a, b| a.cmp(b));
        assert_eq!(written, 0);
    }
}
