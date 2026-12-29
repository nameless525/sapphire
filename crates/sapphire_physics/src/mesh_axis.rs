//! A private-mesh query that returns a conservative separation or a geometric witness.

use glam::{DVec3, Vec3};

use crate::bounds::Aabb;
use crate::closest::{Closest, segment_to_triangle};
use crate::shape::Pose;
use crate::stats::Counters;
use crate::tree::Tree;
use crate::world::{ColliderId, Mesh, PhysicsWorld, StaticGeometry};

const MAX_AXIS_COORDINATE: f32 = 64.0;
const MAX_MESH_COORDINATE: f32 = 2.0;
// This covers the basic f64 support and witness arithmetic in the admitted socket-local domain.
const METRE_SLACK: f64 = 1e-9;

/// A validated identity-space triangle mesh in an immutable physics world.
#[derive(Clone, Copy)]
pub struct MeshAxisBinding {
    id: ColliderId,
    statics_digest: u64,
}

/// A shape-probe result. Only Witness is an actual raw-radius overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MeshAxisProbe {
    Separated,
    Possible,
    Witness(MeshAxisWitness),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshAxisWitness {
    pub triangle: u32,
    pub axis: [f64; 3],
    pub mesh: [f64; 3],
    pub distance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MeshAxisError {
    #[error("mesh-axis probe requires a compatible bounded identity-space triangle mesh")]
    Mesh,
    #[error("mesh-axis probe exceeds its supported coordinate or radius domain")]
    Domain,
}

impl PhysicsWorld {
    /// Bind an immutable private mesh before using it for certified axis probes.
    pub fn bind_mesh_axis(&self, id: ColliderId) -> Result<MeshAxisBinding, MeshAxisError> {
        self.axis_mesh(id).ok_or(MeshAxisError::Mesh)?;
        Ok(MeshAxisBinding { id, statics_digest: self.statics_digest() })
    }

    /// Read an axis against the bound mesh. The larger radius is only for certifying separation.
    /// An actual witness is always within the smaller radius, with numerical slack.
    pub fn probe_mesh_axis(
        &self,
        binding: MeshAxisBinding,
        axis: [Vec3; 2],
        radius: f64,
        separation_radius: f64,
    ) -> Result<MeshAxisProbe, MeshAxisError> {
        if binding.statics_digest != self.statics_digest() {
            return Err(MeshAxisError::Mesh);
        }
        let (mesh, tree) = self.axis_mesh(binding.id).ok_or(MeshAxisError::Mesh)?;
        if !axis.into_iter().all(|p| p.is_finite() && p.abs().max_element() <= MAX_AXIS_COORDINATE)
            || !radius.is_finite()
            || radius <= 0.0
            || !(radius..=f64::from(MAX_AXIS_COORDINATE)).contains(&separation_radius)
        {
            return Err(MeshAxisError::Domain);
        }
        let axis = axis.map(Vec3::as_dvec3);
        let pad = DVec3::splat(separation_radius + METRE_SLACK);
        let mins = (axis[0].min(axis[1]) - pad).as_vec3().to_array().map(f32::next_down);
        let maxs = (axis[0].max(axis[1]) + pad).as_vec3().to_array().map(f32::next_up);
        let area = Aabb::new(Vec3::from_array(mins), Vec3::from_array(maxs));
        let mut possible = false;
        let mut witness: Option<MeshAxisWitness> = None;
        let mut tested = 0;
        Counters::add(&self.counters.penetration_queries, 1);
        for index in tree.meeting(area) {
            tested += 1;
            let triangle = mesh.triangle(index).map(Vec3::as_dvec3);
            let points = segment_to_triangle(axis, triangle);
            let distance = points.distance_squared().sqrt();
            if distance + METRE_SLACK < radius {
                if witness.is_none_or(|hit| (distance, index) < (hit.distance, hit.triangle)) {
                    witness = Some(MeshAxisWitness {
                        triangle: index,
                        axis: points.axis.to_array(),
                        mesh: points.other.to_array(),
                        distance,
                    });
                }
            } else if support_gap(axis, triangle, points) <= separation_radius + METRE_SLACK {
                possible = true;
            }
        }
        Counters::add(&self.counters.narrow_tests, tested);
        Ok(match witness {
            Some(hit) => MeshAxisProbe::Witness(hit),
            None if possible => MeshAxisProbe::Possible,
            None => MeshAxisProbe::Separated,
        })
    }

    /// The mesh a probe binds, with its tree: only a mesh collider at the identity. A convex collider has no
    /// triangles to witness, and a height field is never one of these meshes: they are a few metres of steel in a
    /// socket's space, bounded within `MAX_MESH_COORDINATE`, and a field is ground, built in the world.
    fn axis_mesh(&self, id: ColliderId) -> Option<(&Mesh, &Tree)> {
        let entries = &self.statics.entries;
        let index = entries.binary_search_by_key(&id, |entry| entry.id).ok()?;
        match &entries[index].geometry {
            StaticGeometry::Mesh(mesh) => Some((mesh, mesh.axis_tree.as_ref()?)),
            _ => None,
        }
    }
}

/// The tree a probe finds a mesh's triangles by, for one it can bind.
pub(crate) fn axis_tree(pose: &Pose, vertices: &[Vec3], triangles: &[[u32; 3]]) -> Option<Tree> {
    let bound =
        *pose == Pose::IDENTITY && vertices.iter().all(|v| v.abs().max_element() <= MAX_MESH_COORDINATE);
    bound.then(|| {
        let boxes = triangles.iter().map(|corners| Aabb::of(corners.map(|at| vertices[at as usize])));
        Tree::new(&boxes.collect::<Vec<_>>())
    })
}

// The candidate only selects a direction. A support gap in any direction is a lower bound
// on distance, even when the candidate is not the exact nearest pair of features.
fn support_gap(axis: [DVec3; 2], triangle: [DVec3; 3], pair: Closest) -> f64 {
    let direction = pair.axis - pair.other;
    let length = direction.length();
    if length < 1e-12 {
        return 0.0;
    }
    let axis_support = axis.map(|point| (point - triangle[0]).dot(direction));
    let steel_support = triangle.map(|point| (point - triangle[0]).dot(direction));
    (axis_support[0].min(axis_support[1]) - steel_support[0].max(steel_support[1]).max(steel_support[2]))
        / length
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Group, Pose, StaticCollider, StaticShape};

    #[test]
    fn bound_mesh_separates_expanded_only_and_witnessed_probes() {
        let id = ColliderId(3);
        let world = PhysicsWorld::new(
            vec![StaticCollider {
                id,
                shape: StaticShape::Mesh {
                    vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
                    indices: vec![[0, 1, 2]],
                },
                pose: Pose::IDENTITY,
                memberships: Group::World.mask(),
            }],
            0,
        )
        .unwrap();
        let binding = world.bind_mesh_axis(id).unwrap();
        let axis = [Vec3::new(0.2, 0.2, 0.3), Vec3::new(0.4, 0.2, 0.6)];
        assert_eq!(world.probe_mesh_axis(binding, axis, 0.1, 0.2), Ok(MeshAxisProbe::Separated));
        assert_eq!(world.probe_mesh_axis(binding, axis, 0.1, 0.4), Ok(MeshAxisProbe::Possible));
        let MeshAxisProbe::Witness(hit) = world.probe_mesh_axis(binding, axis, 0.4, 0.4).unwrap() else {
            panic!("expected real contact");
        };
        assert!(DVec3::from_array(hit.mesh).abs_diff_eq(v(0.2, 0.2, 0.0), 1e-7));
        assert_eq!(world.probe_mesh_axis(binding, axis, 0.1, f64::INFINITY), Err(MeshAxisError::Domain));
    }

    const TRIANGLE: [DVec3; 3] = [DVec3::ZERO, DVec3::X, DVec3::Y];
    const fn v(x: f64, y: f64, z: f64) -> DVec3 {
        DVec3::new(x, y, z)
    }

    #[test]
    fn through_face_uses_the_axis_intersection_instead_of_projecting_its_midpoint() {
        let axis = [v(-2.0, 0.35, 2.0), v(0.6, 0.35, -0.1)];
        let result = segment_to_triangle(axis, TRIANGLE);
        assert!(result.distance_squared() < 1e-25);
        assert!(result.other.abs_diff_eq(v(0.476_190_476, 0.35, 0.0), 1e-9));
        assert!((axis[0] + axis[1]).x < 0.0, "the old midpoint projection lies off the steel");
    }

    #[test]
    fn shared_nearest_edge_can_be_interior_to_both_segments() {
        let axis = [v(0.3, -0.3, -0.2), v(0.7, -0.3, 0.2)];
        let hit = segment_to_triangle(axis, TRIANGLE);
        assert!(hit.axis.abs_diff_eq(v(0.5, -0.3, 0.0), 1e-10));
        assert!(hit.other.abs_diff_eq(v(0.5, 0.0, 0.0), 1e-10));
        assert!((hit.distance_squared() - 0.09).abs() < 1e-10);
    }

    #[test]
    fn the_axis_support_gap_remains_conservative_with_a_bad_candidate() {
        let axis = [v(0.2, 0.2, 0.3), v(0.4, 0.2, 0.6)];
        let nearest = segment_to_triangle(axis, TRIANGLE);
        let exact = nearest.distance_squared().sqrt();
        assert!((exact - 0.3).abs() < 1e-10);
        assert!((support_gap(axis, TRIANGLE, nearest) - exact).abs() < 1e-10);
        let biased = Closest { axis: axis[1], other: TRIANGLE[2] };
        assert!(support_gap(axis, TRIANGLE, biased) <= exact);
    }

    #[test]
    fn coplanar_crossing_and_degenerate_axis_keep_real_witnesses() {
        let crossing = segment_to_triangle([v(-0.2, 0.2, 0.0), v(1.1, 0.2, 0.0)], TRIANGLE);
        assert!(crossing.distance_squared() < 1e-24);
        let point = segment_to_triangle([v(0.2, 0.2, 0.3); 2], TRIANGLE);
        assert!(point.other.abs_diff_eq(v(0.2, 0.2, 0.0), 1e-10));
        assert!((point.distance_squared() - 0.09).abs() < 1e-10);
    }
}
