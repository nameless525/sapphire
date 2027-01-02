//! Ray, shape and overlap queries over the whole world.

use glam::Vec3;
use sapphire_colliders::{CollisionGroups, Group, GroupMask};
use sapphire_jolt_sys as sys;
use sapphire_math::det;

use crate::bounds::Aabb;
use crate::narrow::{Hit, Place, SweepMode, stops};
use crate::native::{self, Cast};
use crate::ray::{Met, Ray};
use crate::rigid::RigidId;
use crate::shape::{Pose, Shape};
use crate::stats::Counters;
use crate::world::{BodyEntry, BodyId, ColliderId, HitTarget, PhysicsWorld, StaticEntry};

/// What a query may hit: colliders and bodies in `groups`, except `exclude_body`, the run of IDs in
/// `exclude_bodies`, bodies in any of `exclude_groups` and colliders in any of `exclude_colliders`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryFilter {
    pub groups: GroupMask,
    /// Normally the body asking. A [`RigidId::body`] leaves out every part of the rigid body, and a later part's own ID that
    /// part alone.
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
        self.exclude_body.is_some_and(|out| {
            out == body.id || RigidId::from_body(body.id).is_some_and(|whole| out == whole.body())
        }) || self.exclude_bodies.is_some_and(|(first, last)| first <= body.id && body.id <= last)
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
    /// On the target's surface, to a millimetre. Where the two touch along a line or over a face, the middle of it: of one
    /// triangle, on a mesh or a height field.
    pub point: Vec3,
    /// Away from the target. For a box that starts overlapping, back along the cast: it has no thin core
    /// to measure a way out from.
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
    /// On the target's surface, or as near as an overlap has one: the middle, as for [`ShapeHit::point`].
    pub point: Vec3,
}

/// Which colliders and bodies a walk considers.
#[derive(Clone, Copy)]
pub(crate) enum Selector {
    Query(QueryFilter),
    Mover { id: BodyId, groups: CollisionGroups },
}

impl Selector {
    /// The groups it takes a static collider in any of, and those it leaves one in any of out for.
    fn static_groups(self) -> (GroupMask, GroupMask) {
        match self {
            Self::Query(filter) => (filter.groups, filter.exclude_colliders),
            Self::Mover { groups, .. } => (groups.filter, GroupMask::NONE),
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

/// What a ray does with a box it starts on the face of, within [`flush`] ([`PhysicsWorld::first_static_on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exits {
    /// Meets it at its start, never asking whether the start is on a face: a plain cast's.
    Plain,
    /// Meets it, and tells the face the ray enters it through, which faces the start, from the one it leaves
    /// through: ground's ray up ([`PhysicsWorld::ground_over`], M6 W2b).
    Ground,
    /// Passes it if the ray leaves it through that face at once: the floor's ray down
    /// ([`PhysicsWorld::floor_below`], M6 W2b).
    Pass,
}

/// How near a box's face a ray's start may lie and count as on it near the origin (M6 W2b): 0.1 mm, far under
/// anything authored and far over the error of an authored height less a box's centre in f32 (a dock centred at
/// 0.7 with a half-height of 0.2 has its underside a hair inside 0.5 there). Farther out, past about 200 m, [`flush`]
/// scales it with the start. The flush rule is a box's alone: a ball's or a capsule's underside is a point.
const FLUSH: f32 = 1e-4;

/// How near a box's face a ray's start at `origin` may lie and count as on it (M6 W2b): [`FLUSH`], or four ulps of
/// the start's largest coordinate where that is more, since an authored height and a box's centre each round by
/// half an ulp there (at 2048 m an ulp is 0.24 mm; at 16 km, a zone's farthest, the tolerance is 7.8 mm). Plain
/// arithmetic on the start, so every platform agrees.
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

/// Whether a ray meeting a solid at once starts on one of its faces, within [`flush`]: for a box only, else none.
fn flush_on(shape: &Shape, origin: Vec3, met: &Met) -> Option<Flush> {
    if !matches!(shape, Shape::Box { .. }) || met.distance != 0.0 {
        return None;
    }
    let Some((behind, ahead)) = met.inside else {
        return Some(Flush::Enters);
    };
    let flush = f64::from(flush(origin));
    // Both faces of a thin box can be within tolerance. The nearer one wins from
    // either direction. Halfway between them, the point is inside the solid.
    match (ahead <= flush, behind <= flush) {
        (true, true) if behind < ahead => Some(Flush::Enters),
        (true, true) if behind == ahead => None,
        (true, _) => Some(Flush::Leaves),
        (false, true) => Some(Flush::Enters),
        (false, false) => None,
    }
}

/// A ray's best hit yet among the statics.
#[derive(Clone, Copy)]
struct RayFound {
    /// What it's chosen by, least first: its distance, but for ground's ray ([`Exits::Ground`]) a hit at the start
    /// met on its front ranks a hair past it, so ground met at the start wins the tie (M6 W2b: a deck flush with a
    /// water's surface on a piling whose top is at it). Then its place among the colliders, then its triangle.
    rank: (f32, usize, u32),
    distance: f32,
    /// `None` where the ray starts inside what it hit.
    normal: Option<Vec3>,
    /// Whether it was met from behind (M6 W2b): a triangle of a mesh or a height field facing the way the ray runs,
    /// so its front faces away from where the ray started (a field's and a mesh's triangles face up,
    /// counter-clockwise seen from above), or a solid it started in. A solid met from outside is met on its front,
    /// and so is a box whose face the ray starts on (within [`flush`]) and enters it through: met at once, but
    /// through a face that faces the start (a dock's underside flush with a water's surface, [`Flush::Enters`]).
    away: bool,
}

fn valid_range(range: f32) -> bool {
    range.is_finite() && range >= 0.0
}

/// A query's shape where it starts, and its bounds there, if they're all of use.
fn query_shape(shape: &Shape, pose: &Pose) -> Option<Aabb> {
    if shape.is_valid() && pose.is_valid() { shape.bounds(pose) } else { None }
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
        let selector = Selector::Query(*filter);

        let ray = Ray::new(origin, direction);
        let mut best = self
            .first_static_on(&ray, max_distance, selector, Exits::Plain, &mut tally.narrow_tests)
            .map(|(entry, found)| (HitTarget::Static(entry.id), found.distance, found.normal));

        let start = Pose::at(origin);
        for body in self.candidates(selector) {
            if !selector.takes_body(body) {
                continue;
            }
            tally.narrow_tests += 1;
            let reach = best.map_or(max_distance, |(_, distance, _)| distance);
            if let Some((met, normal)) = ray_on(body, &ray, &start, reach, selector)
                && met <= max_distance
                && best.is_none_or(|(_, distance, _)| met < distance)
            {
                best = Some((HitTarget::Body(body.id), met, normal));
            }
        }

        best.map(|(target, distance, normal)| RayHit {
            target,
            distance,
            point: origin + direction * distance,
            normal: normal.unwrap_or(-direction),
        })
    }

    /// What [`Self::cast_ray_tallied`] would meet with body `id` alone in the world, whatever groups it's in: for a
    /// caller with many bodies that knows which few the ray comes near, where that call tests each. Counted as a test,
    /// and not as another ray. Allocates nothing.
    pub fn cast_ray_on_body(
        &self,
        id: BodyId,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
        tally: &mut RayTally,
    ) -> Option<RayHit> {
        if !origin.is_finite() || !valid_range(max_distance) {
            return None;
        }
        let direction = direction.try_normalize()?;
        let body = self.body(id)?;
        tally.narrow_tests += 1;
        let everything = Selector::Query(QueryFilter::new(GroupMask::ALL));
        let (distance, normal) =
            ray_on(body, &Ray::new(origin, direction), &Pose::at(origin), max_distance, everything)?;
        (distance <= max_distance).then(|| RayHit {
            target: HitTarget::Body(id),
            distance,
            point: origin + direction * distance,
            normal: normal.unwrap_or(-direction),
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
        let mut tests = 0;
        let ray = Ray::new(origin, Vec3::NEG_Y);
        let floor = self.first_static_on(&ray, reach, scenery, Exits::Pass, &mut tests);
        Counters::add(&self.counters.narrow_tests, tests);
        floor.map(|(_, found)| origin.y - found.distance)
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
        let mut tests = 0;
        let ray = Ray::new(origin, Vec3::Y);
        let over = self.first_static_on(&ray, reach, scenery, Exits::Ground, &mut tests);
        Counters::add(&self.counters.narrow_tests, tests);
        over.is_some_and(|(_, found)| found.away)
    }

    /// A ray's first hit among the statics `selector` takes, up to `reach` and at it, and the collider it's on: what
    /// every ray here shares, each collider it tests past the broadphase counted in `tests`; `exits` says what the
    /// ray does with a box it starts on the face of ([`Exits`]).
    fn first_static_on(
        &self,
        ray: &Ray,
        reach: f32,
        selector: Selector,
        exits: Exits,
        tests: &mut u32,
    ) -> Option<(&StaticEntry, RayFound)> {
        let start = Pose::at(ray.origin);
        let cast = point(&start, ray.direction, reach, selector);
        let mut best: Option<RayFound> = None;
        // The last collider with triangles, and the ray in its space.
        let mut last: Option<(usize, Ray)> = None;
        *tests += self.statics.set.cast(&cast, |slot, triangle| {
            let entry = &self.statics.entries[slot];
            let found = if let Some(index) = triangle {
                let local = match last {
                    Some((held, local)) if held == slot => local,
                    _ => ray.seen_from(&entry.pose),
                };
                last = Some((slot, local));
                local.meet_triangle(entry.triangle(index)).map(|(distance, normal, back)| {
                    (distance, Some(det::quat_rotate(entry.pose.rotation, normal)), back)
                })
            } else if exits == Exits::Plain && matches!(entry.convex(), Shape::Box { .. }) {
                cast.meet(entry.convex(), &entry.pose)
                    .map(|hit| (hit.distance, Some(hit.normal.into()), false))
            } else {
                let shape = entry.convex();
                ray.meet(shape, &entry.place).and_then(|met| {
                    let flush = flush_on(shape, ray.origin, &met);
                    // A box the ray starts on the face of and leaves through at once.
                    let passed = exits == Exits::Pass && flush == Some(Flush::Leaves);
                    let away = met.distance == 0.0 && flush != Some(Flush::Enters);
                    (!passed).then_some((met.distance, met.normal, away))
                })
            };
            if let Some((distance, normal, away)) = found
                && distance <= reach
            {
                let front = exits == Exits::Ground && distance == 0.0 && !away;
                let rank =
                    (if front { f32::MIN_POSITIVE } else { distance }, slot, triangle.unwrap_or_default());
                if best.is_none_or(|known| rank < known.rank) {
                    best = Some(RayFound { rank, distance, normal, away });
                }
            }
            best.map_or(reach, |known| known.distance)
        });
        best.map(|found| (&self.statics.entries[found.rank.1], found))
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
        let bounds = query_shape(shape, &pose)?;
        let selector = Selector::Query(*filter);
        self.first_sweep(shape, (&pose, &bounds), direction, max_distance, selector, SweepMode::Query)
            .map(|(target, hit)| self.shape_hit(shape, &pose, target, &hit, max_distance))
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
        if !valid_range(max_distance) {
            return Overlaps::default();
        }
        let Some(direction) = direction.try_normalize() else {
            return Overlaps::default();
        };
        let Some(bounds) = query_shape(shape, &pose) else {
            return Overlaps::default();
        };
        let selector = Selector::Query(*filter);
        let mut tests = 0;
        let mut results = Overlaps::default();
        let mut keep = |target: HitTarget, hit: &sys::Hit| {
            results.found += 1;
            let hit = Hit::new(hit, shape, SweepMode::Query);
            let hit = self.shape_hit(shape, &pose, target, &hit, max_distance);
            insert_sorted(out, &mut results.written, hit, |a, b| {
                a.distance.total_cmp(&b.distance).then(a.target.cmp(&b.target))
            });
        };

        let (take, leave) = selector.static_groups();
        let cast = Cast {
            shape: Some(shape),
            pose: &pose,
            direction,
            reach: max_distance,
            take,
            leave,
            all: true,
            depth: false,
        };
        // Most combat sweeps ask for hurtboxes alone, with no scenery in that group.
        if take.intersects(self.statics.groups) {
            // The collider the hits are in and its nearest triangle, kept once they go on to the next.
            let mut nearest: Option<sys::Hit> = None;
            let id = |hit: &sys::Hit| HitTarget::Static(self.statics.entries[hit.entry as usize].id);
            tests += self.statics.set.meet(&cast, |hit| {
                if let Some(known) = nearest
                    && known.entry != hit.entry
                {
                    keep(id(&known), &known);
                    nearest = None;
                }
                if hit.distance <= max_distance
                    && nearest
                        .is_none_or(|known| (hit.distance, hit.triangle) < (known.distance, known.triangle))
                {
                    nearest = Some(*hit);
                }
                nearest.map_or(max_distance, |known| known.distance)
            });
            if let Some(hit) = nearest {
                keep(id(&hit), &hit);
            }
        }
        let swept = swept_box(shape, &pose, &bounds, direction, max_distance);
        for body in self.candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(&swept) {
                continue;
            }
            tests += 1;
            if let Some(hit) = cast.meet(&body.shape, &body.pose())
                && hit.distance <= max_distance
            {
                keep(HitTarget::Body(body.id), &hit);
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
        let Some(area) = query_shape(shape, &pose) else {
            return Overlaps::default();
        };
        let selector = Selector::Query(*filter);
        let mut results = Overlaps::default();
        let mut keep = |target: HitTarget| {
            results.found += 1;
            insert_sorted(out, &mut results.written, target, |a, b| a.cmp(b));
        };

        let cast = in_place(shape, &pose, selector, false);
        let mut last = None;
        let mut tests = self.statics.set.meet(&cast, |hit| {
            if last != Some(hit.entry) {
                last = Some(hit.entry);
                keep(HitTarget::Static(self.statics.entries[hit.entry as usize].id));
            }
            // Its other triangles say no more.
            -1.0
        });
        for body in self.candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(&area) {
                continue;
            }
            tests += 1;
            if cast.meet(&body.shape, &body.pose()).is_some() {
                keep(HitTarget::Body(body.id));
            }
        }

        Counters::add(&self.counters.narrow_tests, tests);
        Counters::add(&self.counters.results_dropped, (results.found - results.written) as u32);
        results
    }

    /// The deepest thing a sphere or capsule at `pose` overlaps, and the way out of it. `None` if
    /// it overlaps nothing, or for a box, which has no thin core to measure from.
    pub fn penetration(&self, shape: &Shape, pose: Pose, filter: &QueryFilter) -> Option<Penetration> {
        profiling::scope!("PhysicsWorld::penetration");
        Counters::add(&self.counters.penetration_queries, 1);
        let area = query_shape(shape, &pose)?;
        self.deepest_overlap(shape, &pose, &area, Selector::Query(*filter)).map(|(target, hit)| Penetration {
            target,
            normal: hit.normal.into(),
            depth: hit.depth,
            point: self.point_of(shape, &pose, target, &hit),
        })
    }

    /// Where `mover`, cast from `start`, touches what it met. Asked only of the hits that are answered: a sweep over a mesh
    /// meets more triangles than it stops at.
    pub(crate) fn point_of(&self, mover: &Shape, start: &Pose, target: HitTarget, hit: &sys::Hit) -> Vec3 {
        match target {
            HitTarget::Static(_) => self.statics.set.point(mover, start, hit),
            HitTarget::Body(id) => {
                let body = self.body(id).expect("a body it met");
                native::point_on(&body.shape, &body.pose(), mover, start, hit)
            }
        }
    }

    pub(crate) fn shape_hit(
        &self,
        mover: &Shape,
        start: &Pose,
        target: HitTarget,
        hit: &Hit,
        max_distance: f32,
    ) -> ShapeHit {
        ShapeHit {
            target,
            distance: hit.distance,
            fraction: if max_distance > 0.0 { hit.distance / max_distance } else { 0.0 },
            point: self.point_of(mover, start, target, &hit.met),
            normal: hit.normal,
            started_overlapping: hit.overlapping,
        }
    }

    /// The nearest hit of a sweep over statics and bodies. The caller has checked the starting bounds.
    pub(crate) fn first_sweep(
        &self,
        mover: &Shape,
        (start, box_at_start): (&Pose, &Aabb),
        direction: Vec3,
        max_distance: f32,
        selector: Selector,
        mode: SweepMode,
    ) -> Option<(HitTarget, Hit)> {
        if !valid_range(max_distance) {
            return None;
        }
        let (take, leave) = selector.static_groups();
        let cast = Cast {
            shape: Some(mover),
            pose: start,
            direction,
            reach: max_distance,
            take,
            leave,
            all: false,
            depth: false,
        };
        // The nearest, then the lowest collider, then the lowest triangle.
        let mut best: Option<sys::Hit> = None;
        let mut tests = self.statics.set.meet(&cast, |hit| {
            let order = |hit: &sys::Hit| (hit.distance, hit.entry, hit.triangle);
            if stops(hit, direction, max_distance, mode)
                && best.is_none_or(|known| order(hit) < order(&known))
            {
                best = Some(*hit);
            }
            best.map_or(max_distance, |known| known.distance)
        });
        let mut best = best.map(|hit| (HitTarget::Static(self.statics.entries[hit.entry as usize].id), hit));

        let reach = |best: &Option<(HitTarget, sys::Hit)>| best.map_or(max_distance, |(_, hit)| hit.distance);
        let swept = swept_box(mover, start, box_at_start, direction, reach(&best));
        for body in self.candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(&swept) {
                continue;
            }
            tests += 1;
            let cast = Cast { reach: reach(&best), ..cast };
            if let Some(hit) = cast.meet(&body.shape, &body.pose())
                && stops(&hit, direction, max_distance, mode)
                && best.is_none_or(|(_, known)| hit.distance < known.distance)
            {
                best = Some((HitTarget::Body(body.id), hit));
            }
        }
        Counters::add(&self.counters.narrow_tests, tests);
        best.map(|(target, hit)| (target, Hit::new(&hit, mover, mode)))
    }

    /// The deepest overlap of a sphere or capsule over statics and bodies. A tie goes to the lower
    /// [`HitTarget`], then the lower triangle.
    pub(crate) fn deepest_overlap(
        &self,
        mover: &Shape,
        at: &Pose,
        area: &Aabb,
        selector: Selector,
    ) -> Option<(HitTarget, sys::Hit)> {
        if matches!(mover, Shape::Box { .. }) {
            return None;
        }
        let cast = in_place(mover, at, selector, true);
        let mut deepest: Option<(HitTarget, sys::Hit)> = None;
        let mut tests = self.statics.set.meet(&cast, |hit| {
            let target = HitTarget::Static(self.statics.entries[hit.entry as usize].id);
            if hit.depth > 0.0
                && deepest.is_none_or(|(_, known)| {
                    hit.depth > known.depth
                        || (hit.depth == known.depth
                            && (hit.entry, hit.triangle) < (known.entry, known.triangle))
                })
            {
                deepest = Some((target, *hit));
            }
            0.0
        });
        for body in self.candidates(selector) {
            if !selector.takes_body(body) || !body.aabb.intersects(area) {
                continue;
            }
            tests += 1;
            if let Some(hit) = cast.meet(&body.shape, &body.pose())
                && hit.depth > 0.0
                && deepest.is_none_or(|(_, known)| hit.depth > known.depth)
            {
                deepest = Some((HitTarget::Body(body.id), hit));
            }
        }
        Counters::add(&self.counters.narrow_tests, tests);
        deepest
    }
}

/// Where a ray meets a body, and the normal there, if it doesn't start inside: `start` is the ray's own.
fn ray_on(
    body: &BodyEntry,
    ray: &Ray,
    start: &Pose,
    reach: f32,
    selector: Selector,
) -> Option<(f32, Option<Vec3>)> {
    if let Shape::Box { .. } = body.shape {
        let hit = point(start, ray.direction, reach, selector).meet(&body.shape, &body.pose());
        hit.map(|hit| (hit.distance, Some(hit.normal.into())))
    } else {
        ray.meet(&body.shape, &Place::from(&body.pose())).map(|met| (met.distance, met.normal))
    }
}

/// A point moving in a straight line: a ray.
fn point(start: &Pose, direction: Vec3, reach: f32, selector: Selector) -> Cast<'_> {
    let (take, leave) = selector.static_groups();
    Cast { shape: None, pose: start, direction, reach, take, leave, all: false, depth: false }
}

/// What a shape where it is reaches, every part of it.
fn in_place<'a>(shape: &'a Shape, pose: &'a Pose, selector: Selector, depth: bool) -> Cast<'a> {
    let (take, leave) = selector.static_groups();
    Cast { shape: Some(shape), pose, direction: Vec3::ZERO, reach: 0.0, take, leave, all: true, depth }
}

/// `direction` times `distance` can round past what a float holds, which leaves the box without an end that way.
fn swept_box(shape: &Shape, start: &Pose, bounds: &Aabb, direction: Vec3, distance: f32) -> Aabb {
    let end = Pose::new(start.position + direction * distance, start.rotation);
    bounds.merged(&shape.aabb(&end))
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

    /// Jolt's search for the triangles a ray may meet leaves none out: every ray hits what a test of all of them hits.
    /// Half of the rays are aimed at an edge or a corner, where what a triangle is told by is all rounding.
    #[test]
    fn a_ray_is_told_of_every_triangle_it_meets() {
        /// At each grid.
        const RAYS: u32 = 300;

        let mut state = 0x9e37_79b9_u32;
        let mut unit = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        for (square, rough, at) in [
            (0.05_f32, 0.02_f32, Vec3::ZERO),
            (0.5, 0.0, Vec3::ZERO),
            (1.0, 0.4, Vec3::new(8000.0, 100.0, -6000.0)),
            (20.0, 6.0, Vec3::ZERO),
            (200.0, 30.0, Vec3::new(3.0, 1.0, 2.0)),
            (700.0, 90.0, Vec3::ZERO),
        ] {
            let side = 24_u32;
            let vertices: Vec<Vec3> = (0..side * side)
                .map(|k| {
                    Vec3::new((k % side) as f32, 0.0, (k / side) as f32) * square + Vec3::Y * rough * unit()
                })
                .collect();
            let indices = (0..(side - 1) * (side - 1))
                .flat_map(|k| {
                    let a = k / (side - 1) * side + k % (side - 1);
                    [[a, a + side, a + side + 1], [a, a + side + 1, a + 1]]
                })
                .collect();
            let rotation = glam::Quat::from_xyzw(unit(), unit(), unit(), unit());
            let rotation = det::quat_normalize(rotation);
            let pose = Pose::new(at, rotation);
            let (id, memberships) = (ColliderId(1), Group::World.mask());
            let shape = crate::StaticShape::Mesh { vertices, indices };
            let collider = crate::StaticCollider { id, shape, pose, memberships };
            let world = PhysicsWorld::new(vec![collider], 0).unwrap();
            let entry = &world.statics.entries[0];
            let crate::world::StaticGeometry::Mesh(mesh) = &entry.geometry else { panic!("a mesh") };
            for k in 0..RAYS {
                let [a, b, c] = mesh.triangle(
                    ((unit() * mesh.triangles.len() as f32) as u32).min(mesh.triangles.len() as u32 - 1),
                );
                let aim = match k % 4 {
                    0 => a,
                    1 => a.lerp(b, unit()),
                    _ => a + (b - a) * unit() * 0.5 + (c - a) * unit() * 0.5,
                };
                let far = square * 30.0 * unit() * unit();
                let away = Vec3::new(
                    unit() - 0.5,
                    (unit() - 0.5) * if k % 3 == 0 { 0.02 } else { 1.0 },
                    unit() - 0.5,
                );
                let origin = pose.position + pose.rotation * (aim + away * far);
                let toward = pose.position + pose.rotation * aim - origin;
                let Some(direction) = toward.try_normalize() else { continue };
                let reach = toward.length() * 1.5 + 1.0;
                let local = Ray::new(origin, direction.normalize()).seen_from(&pose);
                let scan = (0..mesh.triangles.len() as u32)
                    .filter_map(|index| Some((local.meet_triangle(mesh.triangle(index))?.0, index)))
                    .filter(|&(distance, _)| distance <= reach)
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                let hit = world.cast_ray(origin, direction, reach, &QueryFilter::new(GroupMask::ALL));
                assert_eq!(
                    hit.map(|hit| hit.distance),
                    scan.map(|(distance, _)| distance),
                    "{square} m squares, ray {k} from {origin} along {direction}: triangle {scan:?}"
                );
            }
        }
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
