//! What of Jolt's answers for a pair stops a sweep, by who's asking, and where a collider stands in `f64`.
//!
//! The distances, normals and ways out themselves are Jolt's, with the repairs `sapphire_jolt_sys` puts on them; the
//! tests here hold one pair at a time to the rules the mover and the queries rest on.

use glam::{DMat3, DQuat, DVec3, Vec3};
use sapphire_jolt_sys as sys;

use crate::shape::{Pose, Shape};

/// A surface a sweep meets at less than this cosine (about 0.06°) doesn't block a moving body: at
/// that angle the slope is mostly rounding, and a body stopped by one would stop for no visible
/// reason.
pub(crate) const GRAZE: f32 = 1e-3;

/// A static collider's place.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    turn: DMat3,
    position: DVec3,
}

impl From<&Pose> for Place {
    fn from(pose: &Pose) -> Self {
        // A pose's rotation is a unit quaternion to `f32`, which over a kilometre would be centimetres.
        Self {
            turn: DMat3::from_quat(DQuat::normalize(pose.rotation.as_dquat())),
            position: pose.position.as_dvec3(),
        }
    }
}

impl Place {
    /// A world point in this one's space.
    pub(crate) fn point_inverse(&self, point: DVec3) -> DVec3 {
        self.turn.transpose() * (point - self.position)
    }

    /// A direction in this one's space, in the world.
    pub(crate) fn direction(&self, local: DVec3) -> DVec3 {
        self.turn * local
    }

    /// A world direction in this one's space.
    pub(crate) fn direction_inverse(&self, direction: DVec3) -> DVec3 {
        self.turn.transpose() * direction
    }
}

/// Queries report even a separating contact. Bodies pass those contacts and
/// may include a clearance radius beyond the one used to report overlaps.
#[derive(Clone, Copy)]
pub(crate) enum SweepMode {
    Query,
    Blocking,
    Clearance { body_radius: f32 },
}

/// One pair's hit, in the world.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub(crate) distance: f32,
    /// Away from the target, toward the moving shape.
    pub(crate) normal: Vec3,
    /// It started inside the target. Touching isn't inside.
    pub(crate) overlapping: bool,
    /// As it was met, which `PhysicsWorld::point_of` takes.
    pub(crate) met: sys::Hit,
}

impl Hit {
    pub(crate) fn new(hit: &sys::Hit, mover: &Shape, mode: SweepMode) -> Self {
        let clearance = match (mode, mover) {
            (
                SweepMode::Clearance { body_radius },
                Shape::Sphere { radius } | Shape::Capsule { radius, .. },
            ) => radius - body_radius,
            _ => 0.0,
        };
        Self {
            distance: hit.distance,
            normal: hit.normal.into(),
            overlapping: hit.depth > clearance,
            met: *hit,
        }
    }
}

/// Whether a hit is within a sweep's reach and stops it. A body overlapping or touching something may move away from it;
/// a query still reports what it starts in, whichever way it's headed. A box that slides flush along one side isn't stopped
/// by the end of it, as at the seam of two level tiles.
pub(crate) fn stops(hit: &sys::Hit, direction: Vec3, reach: f32, mode: SweepMode) -> bool {
    hit.distance <= reach
        && (matches!(mode, SweepMode::Query)
            || (-Vec3::from(hit.normal).dot(direction)).min(hit.pressed) >= GRAZE)
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;
    use crate::closest::segment_to_triangle;
    use crate::query::Selector;
    use crate::{
        ColliderId, Group, GroupMask, PhysicsWorld, QueryFilter, ShapeHit, StaticCollider, StaticShape,
    };

    const ALL: Selector = Selector::Query(QueryFilter::new(GroupMask::ALL));

    fn capsule() -> Shape {
        Shape::Capsule { half_height: 0.5, radius: 0.25 }
    }

    fn cube(half_extents: Vec3) -> Shape {
        Shape::Box { half_extents }
    }

    fn ball(radius: f32) -> Shape {
        Shape::Sphere { radius }
    }

    fn pose_at(x: f32, y: f32, z: f32) -> Pose {
        Pose::at(Vec3::new(x, y, z))
    }

    fn triangle(corners: [Vec3; 3]) -> StaticShape {
        StaticShape::Mesh { vertices: corners.to_vec(), indices: vec![[0, 1, 2]] }
    }

    fn alone(target: &StaticShape, pose: &Pose) -> PhysicsWorld {
        let (shape, memberships) = (target.clone(), Group::World.mask());
        PhysicsWorld::new(vec![StaticCollider { id: ColliderId(1), shape, pose: *pose, memberships }], 0)
            .expect("a valid collider")
    }

    /// One shape's sweep onto one other, both in the world.
    fn sweep_onto(
        target: &StaticShape,
        at: &Pose,
        mover: &Shape,
        start: &Pose,
        direction: Vec3,
        reach: f32,
        mode: SweepMode,
    ) -> Option<ShapeHit> {
        let bounds = mover.aabb(start);
        let world = alone(target, at);
        let (target, hit) = world.first_sweep(mover, (start, &bounds), direction, reach, ALL, mode)?;
        Some(world.shape_hit(mover, start, target, &hit, reach))
    }

    fn sweep(
        target: &Shape,
        at: &Pose,
        mover: &Shape,
        start: &Pose,
        direction: Vec3,
        reach: f32,
        mode: SweepMode,
    ) -> Option<ShapeHit> {
        sweep_onto(&StaticShape::Convex(*target), at, mover, start, direction, reach, mode)
    }

    /// The way out of one other, how deep, and where.
    fn contact_with(
        target: &StaticShape,
        at: &Pose,
        mover: &Shape,
        start: &Pose,
    ) -> Option<(Vec3, f32, Vec3)> {
        let world = alone(target, at);
        let (target, hit) = world.deepest_overlap(mover, start, &mover.aabb(start), ALL)?;
        Some((hit.normal.into(), hit.depth, world.point_of(mover, start, target, &hit)))
    }

    fn contact(target: &Shape, at: &Pose, mover: &Shape, start: &Pose) -> Option<(Vec3, f32, Vec3)> {
        contact_with(&StaticShape::Convex(*target), at, mover, start)
    }

    #[track_caller]
    fn assert_near(a: Vec3, b: Vec3) {
        assert!((a - b).length() < 1e-4, "{a} is not {b}");
    }

    #[test]
    fn a_capsule_core_outside_a_box_leaves_along_the_line_between_them() {
        // The capsule's lower cap center is 0.5 under its origin: at y = 1.75 it's 0.25 over the
        // box's top at 1, so its radius of 0.25 just touches. 0.1 lower overlaps by 0.1.
        let (normal, depth, point) =
            contact(&cube(Vec3::ONE), &Pose::IDENTITY, &capsule(), &pose_at(0.0, 1.65, 0.0)).unwrap();
        assert_near(normal, Vec3::Y);
        assert!((depth - 0.1).abs() < 1e-5, "{depth}");
        assert_near(point, Vec3::new(0.0, 1.0, 0.0));
    }

    #[test]
    fn a_capsule_core_inside_a_box_leaves_by_the_nearest_face() {
        // Core from y = -0.5 to 0.5, 0.4 toward +z of the box's center: the nearest face is +z,
        // 0.1 away for the core, plus the capsule's radius.
        let target = cube(Vec3::new(2.0, 2.0, 0.5));
        let (normal, depth, point) =
            contact(&target, &Pose::IDENTITY, &capsule(), &pose_at(0.0, 0.0, 0.4)).unwrap();
        assert_near(normal, Vec3::Z);
        assert!((depth - 0.35).abs() < 1e-5, "{depth}");
        assert_near(point, Vec3::new(0.0, 0.0, 0.5));
    }

    #[test]
    fn a_turned_box_turns_its_answer() {
        // A half turn about Y: the box's +z face looks along world -z.
        let turned = Pose::new(Vec3::ZERO, Quat::from_xyzw(0.0, 1.0, 0.0, 0.0));
        let target = cube(Vec3::new(2.0, 2.0, 0.5));
        let (normal, depth, _) = contact(&target, &turned, &capsule(), &pose_at(0.0, 0.0, -0.4)).unwrap();
        assert_near(normal, Vec3::NEG_Z);
        assert!((depth - 0.35).abs() < 1e-5, "{depth}");
    }

    #[test]
    fn capsules_on_one_line_separate_off_it() {
        // Same place: nothing to tell them apart, so off to the side, by both radii. Straight up would
        // take both lengths as well.
        let (normal, depth, _) = contact(&capsule(), &Pose::IDENTITY, &capsule(), &Pose::IDENTITY).unwrap();
        assert_near(normal, Vec3::X);
        assert!((depth - 0.5).abs() < 1e-5, "{depth}");
    }

    #[test]
    fn crossing_capsules_separate_across_both() {
        // One upright through the middle of one lying along X, and a little in front of its center: out
        // along Z, away from the other, by both radii.
        let lying = Pose::new(
            Vec3::new(0.1, 0.2, 0.0),
            Quat::from_xyzw(0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2),
        );
        let (normal, depth, _) = contact(&capsule(), &lying, &capsule(), &Pose::IDENTITY).unwrap();
        assert!(normal.dot(Vec3::Z).abs() > 0.9999, "{}", normal);
        assert!((depth - 0.5).abs() < 1e-5, "{depth}");
    }

    /// The side a way across goes is the one with less to clear, so a mover a hair past a core's line
    /// doesn't go back through it.
    #[test]
    fn a_way_across_goes_to_the_near_side() {
        let thin = Shape::Capsule { half_height: 1.0, radius: 0.1 };
        for (x, side) in [(2e-7, Vec3::X), (-2e-7, Vec3::NEG_X)] {
            let (normal, depth, _) = contact(&thin, &Pose::IDENTITY, &thin, &pose_at(x, 0.0, 0.0)).unwrap();
            assert_near(normal, side);
            assert!((depth - 0.2 + x.abs()).abs() < 1e-7, "{depth}");
        }
    }

    #[test]
    fn a_way_across_never_lies_along_a_core() {
        let toward = |along: Vec3| {
            let turn = Vec3::Y.cross(along.normalize()).extend(1.0 + along.normalize().y);
            Pose::new(Vec3::ZERO, sapphire_math::det::quat_normalize(Quat::from_vec4(turn)))
        };
        let long = |along: Vec3| Shape::Capsule { half_height: along.length(), radius: 0.1 };
        let slants = [Vec3::new(0.6, 0.8, 0.0), Vec3::new(0.95, 0.2, 0.2)];
        for along in Vec3::AXES.into_iter().chain(slants) {
            for other in [along, along * 0.5, along + Vec3::splat(1e-5)] {
                let (way, depth, _) =
                    contact(&long(along), &toward(along), &long(other), &toward(other)).unwrap();
                assert!((way.length() - 1.0).abs() < 1e-5 && (depth - 0.2).abs() < 1e-4, "{way}, {depth}");
                assert!(way.dot(along).abs() < 1e-3, "{way} along {along}");
            }
            let (way, _, _) = contact(&long(along), &toward(along), &ball(0.1), &Pose::IDENTITY).unwrap();
            assert!(way.dot(along).abs() < 1e-3, "{way} along {along}, from a ball on it");
        }
        // Across two that truly cross, and by the line between them for two points.
        let (across, _, _) =
            contact(&long(Vec3::X), &toward(Vec3::X), &long(Vec3::Y), &Pose::IDENTITY).unwrap();
        assert!(across.dot(Vec3::Z).abs() > 0.9999, "{across}");
        let (up, _, _) = contact(&ball(0.1), &Pose::IDENTITY, &ball(0.1), &Pose::IDENTITY).unwrap();
        assert_near(up, Vec3::Y);
    }

    #[test]
    fn a_core_through_a_triangle_leaves_toward_its_center() {
        let triangle =
            triangle([Vec3::new(-5.0, 0.0, -5.0), Vec3::new(-5.0, 0.0, 5.0), Vec3::new(5.0, 0.0, 0.0)]);
        // Center 0.2 above the plane, core down to -0.3: out upward by 0.3, plus the radius.
        let (normal, depth, _) =
            contact_with(&triangle, &Pose::IDENTITY, &capsule(), &pose_at(0.0, 0.2, 0.0)).unwrap();
        assert_near(normal, Vec3::Y);
        assert!((depth - 0.55).abs() < 1e-5, "{depth}");
    }

    #[test]
    fn apart_is_no_contact() {
        assert!(contact(&cube(Vec3::ONE), &Pose::IDENTITY, &capsule(), &pose_at(9.0, 0.0, 0.0)).is_none());
    }

    /// A character that stands in a corner of something, its core on an edge or a hair off it, is pushed clear in one go,
    /// and a cast from there says the same way out.
    #[test]
    fn a_core_a_hair_off_an_edge_is_pushed_clear() {
        let mut state = 0x9e37_79b9_u32;
        let mut range = move |low: f32, high: f32| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            low + (high - low) * (state >> 8) as f32 / (1u32 << 24) as f32
        };
        for (hair, longest) in [0.0, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2]
            .into_iter()
            .flat_map(|hair| [(hair, 0.9), (hair, 12.0), (hair, 60.0)])
        {
            for case in 0..600 {
                // An edge along Z and what's under it: a box's, or a triangle's.
                let half = Vec3::new(range(0.2, 1.5), range(0.2, 1.5), range(0.2, 1.5));
                let (target, triangles, edge, middle) = if case % 2 == 0 {
                    let corner = |k: usize| {
                        half * Vec3::from_array(
                            [0, 1, 2].map(|axis| if k >> axis & 1 == 0 { -1.0 } else { 1.0 }),
                        )
                    };
                    let faces =
                        [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
                    let triangles = faces.map(|[a, b, c, d]| [[a, b, c], [a, c, d]].map(|t| t.map(corner)));
                    let edge = Vec3::new(half.x, half.y, half.z * range(-0.8, 0.8));
                    (StaticShape::Convex(cube(half)), triangles.concat(), edge, core::f32::consts::FRAC_PI_4)
                } else {
                    let corners =
                        [Vec3::new(0.0, 0.0, -2.0), Vec3::new(0.0, 0.0, 2.0), Vec3::new(-2.0, 0.0, 0.0)];
                    (triangle(corners), vec![corners], Vec3::Z * range(-1.5, 1.5), 0.0)
                };
                let (sine, cosine) = sapphire_math::det::sin_cos(middle + range(-0.7, 0.7));
                let (out, across) = (Vec3::new(cosine, sine, 0.0), Vec3::new(-sine, cosine, 0.0));
                let along = (across * range(-1.0, 1.0) + Vec3::Z * range(-0.6, 0.6)).normalize();
                let half_height = longest * range(0.3, 1.0);
                let mover = Shape::Capsule { half_height, radius: range(0.1, 0.5) };
                let Shape::Capsule { radius, .. } = mover else { unreachable!() };
                let turn = Vec3::Y.cross(along).extend(1.0 + along.y);
                let place = Pose::new(
                    edge + out * hair + along * half_height * range(-0.9, 0.9),
                    sapphire_math::det::quat_normalize(Quat::from_vec4(turn)),
                );
                let what = format!("{hair} m off, case {case}: {mover:?} at {place:?} by {target:?}");

                let (normal, depth, _) = contact_with(&target, &Pose::IDENTITY, &mover, &place)
                    .unwrap_or_else(|| panic!("{what}: it says it's clear"));
                let clear = (place.position + normal * depth).as_dvec3();
                let end = (place.rotation * Vec3::Y * half_height).as_dvec3();
                let left = triangles
                    .iter()
                    .map(|t| segment_to_triangle([clear + end, clear - end], t.map(|p| p.as_dvec3())))
                    .map(|nearest| nearest.distance_squared().sqrt())
                    .fold(f64::MAX, f64::min);
                // To a tenth of a millimetre, and what the far end of a long one turns by in single precision.
                let near = 1e-4 + 2e-6 * f64::from(half_height);
                assert!(
                    left > f64::from(radius) - near,
                    "{what}: {left} m off, pushed {depth} along {normal}"
                );
                let hit =
                    sweep_onto(&target, &Pose::IDENTITY, &mover, &place, Vec3::NEG_X, 1.0, SweepMode::Query)
                        .unwrap_or_else(|| panic!("{what}: a cast from there met nothing"));
                assert!(
                    hit.started_overlapping && hit.distance == 0.0 && hit.normal.dot(normal) > 0.999,
                    "{what}: a cast says {hit:?}, not {normal}"
                );
            }
        }
    }

    #[test]
    fn a_sweep_starting_in_overlap_reports_it_or_lets_go() {
        // Overlapping the box's top by 0.1.
        let target = cube(Vec3::ONE);
        let at = Pose::IDENTITY;
        let start = pose_at(0.0, 1.65, 0.0);
        let hit = sweep(&target, &at, &capsule(), &start, Vec3::NEG_Y, 5.0, SweepMode::Blocking)
            .expect("moving in is blocked");
        assert_eq!(hit.distance, 0.0);
        assert!(hit.started_overlapping);
        assert_near(hit.normal, Vec3::Y);
        // Moving out isn't, for a body; a query still reports what it started in.
        assert!(sweep(&target, &at, &capsule(), &start, Vec3::Y, 5.0, SweepMode::Blocking).is_none());
        let hit = sweep(&target, &at, &capsule(), &start, Vec3::Y, 5.0, SweepMode::Query)
            .expect("a query reports it");
        assert!(hit.started_overlapping);
    }

    /// A capsule whose surface is a hair from a wall a hundred metres across, headed straight at it.
    #[test]
    fn a_sweep_near_a_huge_thin_wall_still_hits() {
        let wall = cube(Vec3::new(0.01, 50.0, 50.0));
        let at = pose_at(3.0, 0.0, 0.0);
        let mover = Shape::Capsule { half_height: 1.0, radius: 0.5 };
        for x in [0.0, 2.0, 2.4, 2.47, 2.48, 2.485, 2.489, 2.4899] {
            let hit = sweep(&wall, &at, &mover, &pose_at(x, 0.0, 0.0), Vec3::X, 3.0, SweepMode::Blocking)
                .unwrap_or_else(|| panic!("a sweep from x = {x} must hit"));
            assert!((hit.distance - (2.49 - x)).abs() < 1e-4, "from {x}: {}", hit.distance);
            assert_near(hit.normal, Vec3::NEG_X);
        }
    }

    /// A step a hair too long would land past a wall this thin and see it as behind: from nearly over its diagonal,
    /// aimed well away from there.
    #[test]
    fn a_tiny_shape_finds_a_thin_wall_from_far_away() {
        let mut state = 0x2545_f491_u32;
        let mut unit = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        let half_thickness = 0.002;
        let radius = 0.002;
        let wall = cube(Vec3::new(100.0, 100.0, half_thickness));
        let mover = ball(radius);
        for case in 0..4000 {
            #[allow(
                clippy::disallowed_methods,
                reason = "a test's random turn: its last bit matters to nothing"
            )]
            let rotation =
                Quat::from_xyzw(unit() - 0.5, unit() - 0.5, unit() - 0.5, unit() - 0.5).normalize();
            let (across, up, face) = (rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z);
            let center = Vec3::new(unit() * 20.0, unit() * 20.0, unit() * 20.0);
            let height = 20.0 + unit() * 380.0;
            let start = center + face * height + across * (unit() - 0.5) * 4.0 + up * (unit() - 0.5) * 4.0;
            let aim = center + across * (unit() - 0.5) * 180.0 + up * (unit() - 0.5) * 180.0;
            let direction = (aim - start).normalize();
            let approach = -face.dot(direction);
            let exact = (height - half_thickness - radius) / approach;

            let at = Pose::new(center, rotation);
            let hit = sweep(&wall, &at, &mover, &Pose::at(start), direction, 1000.0, SweepMode::Query)
                .unwrap_or_else(|| panic!("case {case}: {height} m up, at a cosine of {approach}: no hit"));
            assert!(
                hit.normal.dot(face) > 0.999 && (hit.distance - exact).abs() < 0.02,
                "case {case}: {height} m up: stopped at {}, not {exact}, facing {}",
                hit.distance,
                hit.normal.dot(face)
            );
        }
    }

    #[test]
    fn a_box_stops_on_wide_ground_and_faces_it() {
        let mut state = 0x2545_f491_u32;
        let mut unit = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        let half = 60.0;
        let slab = StaticShape::Convex(cube(Vec3::new(half, 0.5, half)));
        let triangle =
            triangle([Vec3::new(-half, 0.0, -half), Vec3::new(0.0, 0.0, half), Vec3::new(half, 0.0, -half)]);
        for case in 0..4000 {
            let (ground, name, top) =
                if case % 2 == 0 { (&slab, "slab", 0.5) } else { (&triangle, "triangle", 0.0) };
            let half_extents = Vec3::new(0.1 + unit() * 0.5, 0.1 + unit() * 0.5, 0.1 + unit() * 0.5);
            #[allow(
                clippy::disallowed_methods,
                reason = "a test's random turn: its last bit matters to nothing"
            )]
            let rotation =
                Quat::from_xyzw(unit() - 0.5, unit() - 0.5, unit() - 0.5, unit() - 0.5).normalize();
            let start = Vec3::new((unit() - 0.5) * 15.0, 1.1 + top + unit() * 3.0, (unit() - 0.5) * 15.0);
            let direction = Vec3::new(unit() - 0.5, -0.3 - unit(), unit() - 0.5).normalize();
            let below = Vec3::AXES
                .iter()
                .zip(half_extents.to_array())
                .map(|(&axis, half)| (rotation * axis).y.abs() * half);
            let height = start.y - top - below.sum::<f32>();

            let hit = sweep_onto(
                ground,
                &Pose::IDENTITY,
                &cube(half_extents),
                &Pose::new(start, rotation),
                direction,
                50.0,
                SweepMode::Query,
            )
            .unwrap_or_else(|| panic!("case {case}: a box {height} m over the {name} went through it"));
            let left = height + direction.y * hit.distance;
            // The box is no more than a millimetre over where it touches, since what's as near as that counts.
            let within =
                rotation.inverse() * (hit.point + Vec3::Y * 1.1e-3 - start - direction * hit.distance);
            assert!(
                (within.abs() - half_extents).max_element() < 1e-4 && (hit.point.y - top).abs() < 1e-3,
                "case {case}: over the {name} it touched at {}, which isn't under it: {within}",
                hit.point
            );
            assert!(
                left.abs() < 1e-3 && hit.normal.y > 0.9999 && !hit.started_overlapping,
                "case {case}: over the {name} it stopped with {left} m left, facing {}",
                hit.normal
            );
        }
    }

    #[test]
    fn a_box_says_where_it_touches() {
        let onto = |target: &StaticShape, half_extents: Vec3, start: Vec3, turn: Quat, direction: Vec3| {
            let pose = Pose::new(start, turn);
            sweep_onto(target, &Pose::IDENTITY, &cube(half_extents), &pose, direction, 50.0, SweepMode::Query)
        };
        let check = |hit: Option<ShapeHit>, distance: f32, normal: Vec3, point: Vec3| {
            let hit = hit.expect("they meet");
            assert!((hit.distance - distance).abs() < 1e-3, "{hit:?}, not after {distance}");
            assert!(
                hit.normal.dot(normal) > 0.9999 && hit.point.distance(point) < 1e-3,
                "{hit:?}, not {point}"
            );
        };
        let level = Quat::IDENTITY;
        // A turned box's lower edge, on the crest of a wall 120 m long.
        let wall =
            triangle([Vec3::new(0.0, 0.0, -60.0), Vec3::new(0.0, 0.0, 60.0), Vec3::new(0.0, -60.0, 0.0)]);
        let (sine, cosine) = sapphire_math::det::sin_cos(core::f32::consts::FRAC_PI_8);
        let turned = Quat::from_xyzw(sine, 0.0, 0.0, cosine);
        let slant = Vec3::new(0.6, -0.8, 0.0);
        let reach = core::f32::consts::SQRT_2 * 0.5;
        check(
            onto(&wall, Vec3::splat(0.5), Vec3::new(-3.0, 4.0 + reach, 20.0), turned, slant),
            5.0,
            Vec3::Y,
            Vec3::new(0.0, 0.0, 20.0),
        );
        // The top of a post, in the middle of a wide box's face: level, they touch all over it.
        let post = StaticShape::Convex(cube(Vec3::new(0.1, 1.0, 0.1)));
        let hit = onto(&post, Vec3::new(5.0, 0.5, 5.0), Vec3::new(1.0, 4.5, 1.0), level, Vec3::NEG_Y)
            .expect("they meet");
        let point = hit.point;
        assert!(hit.distance == 3.0 && point.y == 1.0, "{hit:?}");
        assert!(point.x.abs().max(point.z.abs()) < 1e-5, "{hit:?}");
        // Two planks laid across each other, from square to nearly along: no corner of either is on the other.
        let plank = StaticShape::Convex(cube(Vec3::new(4.0, 0.5, 0.25)));
        for degrees in [90.0_f32, 45.0, 20.0, 10.0, 8.0] {
            let (sine, cosine) = sapphire_math::det::sin_cos(degrees.to_radians() * 0.5);
            let turned = Quat::from_xyzw(0.0, sine, 0.0, cosine);
            let hit = onto(&plank, Vec3::new(4.0, 0.5, 0.25), Vec3::new(0.0, 3.0, 0.0), turned, Vec3::NEG_Y)
                .expect("they meet");
            assert!((hit.distance - 2.0).abs() < 1e-6 && hit.normal == Vec3::Y, "{degrees}: {hit:?}");
            let on_other = turned.inverse() * (hit.point - Vec3::Y);
            for on in [hit.point, on_other] {
                assert!(on.x.abs() < 1e-3 && on.z.abs() < 1e-3, "{degrees}: {hit:?}, {on} on one of them");
            }
        }
        // Just over it, sliding along, it touches nothing.
        assert!(onto(&plank, Vec3::splat(0.5), Vec3::new(-6.0, 1.001, 0.0), level, Vec3::X).is_none());
    }

    #[test]
    fn a_box_passes_what_it_only_grazes_and_a_query_reports_it() {
        let target = cube(Vec3::ONE);
        // Edge to edge, so it touches along two axes at once: flush over the top, and away from it.
        let grazing = [
            (Vec3::new(2.0, 2.0, 0.0), Vec3::NEG_X),
            (Vec3::new(0.0, 2.0, 2.0), Vec3::NEG_Z),
            (Vec3::new(2.0, 2.0, 0.0), Vec3::new(-0.8, 0.6, 0.0)),
            (Vec3::new(0.0, 2.0, 0.0), Vec3::X),
        ];
        for (start, direction) in grazing {
            let pose = Pose::new(start, Quat::IDENTITY);
            let go = |mode| sweep(&target, &Pose::IDENTITY, &cube(Vec3::ONE), &pose, direction, 5.0, mode);
            assert!(go(SweepMode::Blocking).is_none(), "{start} along {direction}");
            let hit = go(SweepMode::Query).unwrap_or_else(|| panic!("{start} along {direction}: a touch"));
            assert!(hit.distance == 0.0 && !hit.started_overlapping, "{start} along {direction}: {hit:?}");
        }
        let into = Pose::new(Vec3::new(2.0, 2.0, 0.0), Quat::IDENTITY);
        let direction = Vec3::new(-0.6, -0.8, 0.0);
        let hit =
            sweep(&target, &Pose::IDENTITY, &cube(Vec3::ONE), &into, direction, 5.0, SweepMode::Blocking);
        assert!(hit.is_some_and(|hit| hit.distance == 0.0), "{hit:?}");
        // Flush over the top from further off, as over the seam of two level tiles.
        let off = Pose::new(Vec3::new(3.0, 2.0, 0.0), Quat::IDENTITY);
        let hit =
            sweep(&target, &Pose::IDENTITY, &cube(Vec3::ONE), &off, Vec3::NEG_X, 5.0, SweepMode::Blocking);
        assert!(hit.is_none(), "{hit:?}");
    }

    #[test]
    fn a_sweep_decides_a_near_miss_exactly() {
        // Spheres of radius 0.5 and 0.5 pass 1.001 apart: a miss. 0.999 apart: a hit, just.
        let target = ball(0.5);
        let mover = ball(0.5);
        let at = Pose::IDENTITY;
        assert!(
            sweep(&target, &at, &mover, &pose_at(-5.0, 1.001, 0.0), Vec3::X, 10.0, SweepMode::Query)
                .is_none()
        );
        let hit = sweep(&target, &at, &mover, &pose_at(-5.0, 0.999, 0.0), Vec3::X, 10.0, SweepMode::Query)
            .expect("a hit");
        // √(1 − 0.999²) ≈ 0.0447 short of passing overhead. A stop this glancing counts as touching
        // up to `TOUCHING / 0.0447`, about 2 mm, early: never late.
        let exact = 5.0 - 0.0447;
        assert!(hit.distance <= exact + 1e-4 && hit.distance >= exact - 3e-3, "{}", hit.distance);
    }

    #[test]
    fn a_sweep_stops_at_its_range() {
        let target = cube(Vec3::ONE);
        let at = Pose::IDENTITY;
        let start = pose_at(5.0, 0.0, 0.0);
        let mover = ball(0.5);
        // The face is 4 away, the sphere's surface reaching it after 3.5.
        assert!(sweep(&target, &at, &mover, &start, Vec3::NEG_X, 3.0, SweepMode::Query).is_none());
        let hit = sweep(&target, &at, &mover, &start, Vec3::NEG_X, 4.0, SweepMode::Query).expect("a hit");
        assert!((hit.distance - 3.5).abs() < 1e-4, "{}", hit.distance);
    }
}
