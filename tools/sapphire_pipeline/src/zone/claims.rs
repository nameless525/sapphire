//! A zone's colliders held to what stands for them (M4 X1).
//!
//! A zone's colliders are a document of their own (`.colliders.ron`), written apart from what's drawn: a
//! box per building, wall or post, cheaper to walk on than the meshes and free to leave out what a body
//! should pass through. A placement or an instance names the colliders that stand for what it draws
//! (`colliders`), and a cook holds each of those to it: every side of the collider a body meets, along X
//! and Z in its own space, has something that names it drawn within [`TOLERANCE`] of it, inside the box or
//! just past it. So moving, turning or shrinking a placement without its colliders, or a collider without
//! what it stands for, is refused, naming both, where it used to leave a post drawn in one place and solid
//! in another.
//!
//! What it can't see: something drawn past its colliders' sides, as a placement scaled up leaves, since a
//! side only has to have something at it; a collider nothing names, such as the ground, a ramp or a plant's
//! trunk; and what isn't an assembly, which has no triangles here. `tests/zone_ward.rs` holds the Lantern
//! Ward both ways, through its navmesh.

use std::collections::BTreeMap;

use glam::{Mat4, Quat, Vec3};
use sapphire_colliders::{ColliderSet, CookedShape, Group};
use sapphire_math::det;

use super::{ZoneCookError, ZonePlan, placement_transform};

/// How far a collider's side may stand from what's drawn there: a little under half a character's radius,
/// past which an invisible wall starts to show, as the arena's and the ward's tests hold.
pub const TOLERANCE: f32 = 0.12;

/// A collider as a box in its own space.
struct Volume {
    center: Vec3,
    rotation: Quat,
    half: Vec3,
}

impl Volume {
    fn local(&self, point: Vec3) -> Vec3 {
        det::quat_rotate(det::quat_conjugate(self.rotation), point - self.center)
    }

    fn contains_anchor(&self, position: Vec3, shape: CookedShape) -> bool {
        let local = self.local(position);
        // Subtracting the world origin of a shape and rotating into its frame can put a point
        // authored on its face just inside. Allow a few rounding steps, capped at 4 mm and
        // one percent of the radius so even tiny colliders still have an interior.
        let world = self.center.abs().max(position.abs()).max_element();
        let tolerance = (f32::EPSILON * (2.0 * world + 4.0 * local.abs().max_element())).min(0.004);
        let inset = |radius: f32| radius - tolerance.min(radius * 0.01);
        let square = |value: f32| value * value;
        match shape {
            CookedShape::Box { half_extents } => local.abs().cmplt(Vec3::from(half_extents.map(inset))).all(),
            CookedShape::Capsule { half_height, radius } => {
                let along = local.y.clamp(-half_height, half_height);
                (local - Vec3::Y * along).length_squared() < square(inset(radius))
            }
            CookedShape::Sphere { radius } => local.length_squared() < square(inset(radius)),
            CookedShape::Mesh { .. } => false,
        }
    }
}

/// What names a collider: a placement or an instance, by its field and its transform.
struct Claimant {
    field: String,
    prefab: sapphire_assets::AssetId,
    transform: Mat4,
}

/// Finds every collider the zone's `surfaces` give a kind of ground (M6 A6) in its cooked collider set, or fails on
/// the first that isn't there, by the row's field. A kind the rows name is the document's check's to find.
pub fn surfaces(plan: &ZonePlan, colliders: &[u8]) -> Result<(), ZoneCookError> {
    let Some(surfaces) = &plan.document().surfaces else { return Ok(()) };
    let set = ColliderSet::from_cooked(colliders)
        .map_err(|error| ZoneCookError::invalid("colliders", format!("it doesn't read: {error}")))?;
    for (index, row) in surfaces.colliders.iter().enumerate() {
        if !set.colliders.iter().any(|collider| collider.name == row.collider) {
            let problem = format!("`{}` isn't one of the zone's colliders", row.collider);
            return Err(ZoneCookError::invalid(format!("surfaces.colliders[{index}].collider"), problem));
        }
    }
    Ok(())
}

/// Finds no grapple anchor of the zone's (M6 A18) inside a cooked World collider, or fails on the first that
/// is, by the anchor's field and the collider's name: an anchor inside a wall is one no line reaches, which the
/// simulation would refuse on every press, unseen. A point on a collider's face is outside it, so an anchor on a
/// beam's underside cooks. A mesh collider has no inside, so nothing is held to one.
pub fn anchors(plan: &ZonePlan, colliders: &[u8]) -> Result<(), ZoneCookError> {
    let document = plan.document();
    let set = ColliderSet::from_cooked(colliders)
        .map_err(|error| ZoneCookError::invalid("colliders", format!("it doesn't read: {error}")))?;
    for (index, anchor) in document.anchors.iter().enumerate() {
        let position = Vec3::from(anchor.position);
        for collider in &set.colliders {
            if collider.memberships & Group::World.mask().bits() == 0 {
                continue;
            }
            let volume = Volume {
                center: Vec3::from(collider.position),
                rotation: Quat::from_array(collider.rotation),
                half: Vec3::ZERO,
            };
            if volume.contains_anchor(position, collider.shape) {
                let problem = format!(
                    "anchor `{}` at ({:.2}, {:.2}, {:.2}) is inside collider `{}`, where no grapple's line reaches it: \
                     move it onto the collider's face or past it",
                    anchor.name, position.x, position.y, position.z, collider.name
                );
                return Err(ZoneCookError::invalid(format!("anchors[{index}].position"), problem));
            }
        }
    }
    Ok(())
}

/// Holds every collider a placement or an instance names to what those draw, from the zone's cooked
/// collider set (see the [module docs](self)). Fails on the first collider that disagrees, or that the set
/// doesn't have, by the field that names it.
pub fn check(plan: &ZonePlan, colliders: &[u8]) -> Result<(), ZoneCookError> {
    let document = plan.document();
    let set = ColliderSet::from_cooked(colliders)
        .map_err(|error| ZoneCookError::invalid("colliders", format!("it doesn't read: {error}")))?;
    let placements = document.placements.iter().enumerate().map(|(index, placement)| {
        let transform = placement_transform(placement.at, placement.orientation(), placement.scale);
        (format!("placements[{index}]"), placement.prefab, transform, &placement.colliders)
    });
    let instances = document.instances.iter().enumerate().map(|(index, instance)| {
        let transform = placement_transform(instance.at, instance.orientation(), instance.scale);
        (format!("instances[{index}]"), instance.mesh, transform, &instance.colliders)
    });
    // By collider, in name order, so the first refused is the same every cook.
    let mut claimed: BTreeMap<&str, Vec<Claimant>> = BTreeMap::new();
    for (field, prefab, transform, claims) in placements.chain(instances) {
        for (index, claim) in claims.iter().enumerate() {
            let Some(collider) = set.colliders.iter().find(|collider| collider.name == *claim) else {
                let problem = format!("`{claim}` isn't one of the zone's colliders");
                return Err(ZoneCookError::invalid(format!("{field}.colliders[{index}]"), problem));
            };
            let entry = claimed.entry(collider.name.as_str()).or_default();
            entry.push(Claimant { field: field.clone(), prefab, transform });
        }
    }
    // Each plane adds at most one vertex to a convex polygon. Reuse both buffers
    // across all six planes, every claimant's triangles and all claimed volumes.
    let mut polygon = Vec::with_capacity(3 + 6);
    let mut clipped = Vec::with_capacity(3 + 6);
    for (name, claimants) in &claimed {
        let collider = set.colliders.iter().find(|collider| collider.name == *name).expect("found above");
        // Each by the document that holds it (M6 T8b).
        let names =
            claimants.iter().map(|claimant| plan.spell(&claimant.field)).collect::<Vec<_>>().join(", ");
        let field = format!("{}.colliders", claimants[0].field);
        let half = match collider.shape {
            CookedShape::Box { half_extents } => Vec3::from(half_extents),
            CookedShape::Capsule { half_height, radius } => Vec3::new(radius, half_height + radius, radius),
            CookedShape::Sphere { radius } => Vec3::splat(radius),
            CookedShape::Mesh { .. } => {
                let problem = format!("`{name}` is a mesh, which has no sides to hold to what's drawn");
                return Err(ZoneCookError::invalid(field, problem));
            }
        };
        let volume = Volume {
            center: Vec3::from(collider.position),
            rotation: Quat::from_array(collider.rotation),
            half,
        };
        let reach = volume.half + Vec3::splat(TOLERANCE);
        let (mut least, mut most) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for claimant in claimants {
            let triangles = plan.triangles(claimant.prefab, &claimant.field)?;
            for triangle in triangles.iter() {
                polygon.clear();
                polygon.extend(
                    triangle.iter().map(|&corner| volume.local(claimant.transform.transform_point3(corner))),
                );
                for axis in 0..3 {
                    clip_plane(&polygon, &mut clipped, |point| point[axis] + reach[axis]);
                    clip_plane(&clipped, &mut polygon, |point| reach[axis] - point[axis]);
                    if polygon.is_empty() {
                        break;
                    }
                }
                for &point in &polygon {
                    least = least.min(point);
                    most = most.max(point);
                }
            }
        }
        for (axis, letter) in [(0, "x"), (2, "z")] {
            for (side, gap) in [("-", least[axis] + volume.half[axis]), ("+", volume.half[axis] - most[axis])]
            {
                // Nothing within reach at all leaves both infinite.
                if gap > TOLERANCE {
                    let at = volume.center;
                    let gap = if gap.is_finite() { format!("{gap:.3} m") } else { "far".to_owned() };
                    let problem = format!(
                        "collider `{name}` at ({:.2}, {:.2}, {:.2}) has its {side}{letter} side {gap} from \
                         anything {names} draws, past the {TOLERANCE} m it may be: move the two together",
                        at.x, at.y, at.z
                    );
                    return Err(ZoneCookError::invalid(field, problem));
                }
            }
        }
    }
    Ok(())
}

/// Sutherland–Hodgman against one plane: what of `polygon` has `distance(point) >= 0`.
fn clip_plane(polygon: &[Vec3], out: &mut Vec<Vec3>, distance: impl Fn(Vec3) -> f32) {
    out.clear();
    for k in 0..polygon.len() {
        let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
        let (da, db) = (distance(a), distance(b));
        if da >= 0.0 {
            out.push(a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            out.push(a + (b - a) * (da / (da - db)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_faces_allow_anchors_but_the_interior_does_not() {
        for rotation in [Quat::IDENTITY, det::quat_from_rotation_z(0.7)] {
            for half in [0.2, 0.25, 0.3] {
                let center = Vec3::new(0.0, 2.0 + half, 0.0);
                let volume = Volume { center, rotation, half: Vec3::ZERO };
                for (shape, extent) in [
                    (CookedShape::Box { half_extents: [1.0, half, 1.0] }, half),
                    (CookedShape::Sphere { radius: half }, half),
                    (CookedShape::Capsule { radius: half, half_height: 1.0 }, half + 1.0),
                ] {
                    for side in [-1.0, 1.0] {
                        for offset in [-0.01, 0.0, 0.01] {
                            let point =
                                center + det::quat_rotate(rotation, Vec3::Y * (side * (extent + offset)));
                            assert_eq!(
                                volume.contains_anchor(point, shape),
                                offset < 0.0,
                                "{point:?} on {shape:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
