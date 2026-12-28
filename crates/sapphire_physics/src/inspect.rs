//! What a world holds, for tools that look at it, such as the sandbox's collider view (M2 T1), and for
//! presentation that reads the scenery near a box, such as M6 A10's ragdolls.
//!
//! These only read, past the work counters as well as the state, so looking can't move a checksum or
//! a stat. No iterator here allocates.

use glam::Vec3;
use parry3d::bounding_volume::{Aabb, BoundingVolume};
use parry3d::math::Pose as ParryPose;
use parry3d::partitioning::BvhNode;
use sapphire_colliders::GroupMask;

use crate::field::HeightField;
use crate::query::insert_sorted;
use crate::shape::{Convex, Pose, Shape};
use crate::world::{BodyDesc, ColliderId, PhysicsWorld, StaticEntry, StaticGeometry};

/// A static collider as the world holds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticView<'a> {
    pub id: ColliderId,
    pub geometry: StaticGeometryView<'a>,
    pub pose: Pose,
    pub memberships: GroupMask,
}

/// A static collider's geometry, in its own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StaticGeometryView<'a> {
    Convex(Shape),
    Mesh {
        vertices: &'a [Vec3],
        triangles: &'a [[u32; 3]],
    },
    /// The field as built: a tool draws it by its squares ([`HeightField::square`]), as every query meets it.
    HeightField(&'a HeightField),
}

/// How many statics [`PhysicsWorld::statics_meeting`] puts in ID order at once, on the stack (256 bytes):
/// room for what a ragdoll's box meets among a zone's statics, so one walk of the tree is the rule and a
/// box meeting more takes one more walk for each 64.
const MEETING_BATCH: usize = 64;

impl PhysicsWorld {
    /// Every static collider, in ID order.
    pub fn statics(&self) -> impl ExactSizeIterator<Item = StaticView<'_>> {
        self.statics.iter().map(static_view)
    }

    /// Hands `visit` each static collider whose world box meets the box from `low` to `high`, in ID order,
    /// as [`Self::statics`] would have reached them, but found through the statics' tree rather than by
    /// walking them all (M6 A10's ragdolls gather their ground this way, and the order they are offered in
    /// moves where a ragdoll comes to rest). The tree finds them in its own order, so they are put in ID
    /// order 64 at a time (`MEETING_BATCH`) on the stack: past that many, the tree is walked again for the
    /// next batch. Returns how many were visited. Counts nothing and allocates nothing.
    pub fn statics_meeting<'a>(
        &'a self,
        low: Vec3,
        high: Vec3,
        mut visit: impl FnMut(StaticView<'a>),
    ) -> u32 {
        let area = Aabb { mins: low, maxs: high };
        let mut visited = 0;
        // The last static visited, by its place in the sorted list: the next batch starts past it.
        let mut after = None;
        loop {
            let mut batch = [0_u32; MEETING_BATCH];
            let (mut held, mut found) = (0, 0);
            for leaf in self.tree.leaves(|node: &BvhNode| node.aabb().intersects(&area)) {
                if after.is_some_and(|after| leaf <= after) {
                    continue;
                }
                found += 1;
                insert_sorted(&mut batch, &mut held, leaf, |a, b| a.cmp(b));
            }
            for &leaf in &batch[..held] {
                visit(static_view(&self.statics[leaf as usize]));
            }
            visited += held as u32;
            if found <= held {
                return visited;
            }
            after = Some(batch[held - 1]);
        }
    }

    /// Every body as it stands now, in ID order.
    pub fn bodies(&self) -> impl ExactSizeIterator<Item = BodyDesc> + '_ {
        self.bodies.iter().map(|body| BodyDesc {
            id: body.id,
            shape: body.shape,
            pose: body.pose(),
            groups: body.groups,
        })
    }
}

fn static_view(entry: &StaticEntry) -> StaticView<'_> {
    let geometry = match &entry.geometry {
        StaticGeometry::Convex(convex) => StaticGeometryView::Convex(shape_of(convex)),
        StaticGeometry::Mesh(mesh) => {
            StaticGeometryView::Mesh { vertices: mesh.vertices(), triangles: mesh.indices() }
        }
        StaticGeometry::Field(field) => StaticGeometryView::HeightField(field.shape()),
    };
    StaticView { id: entry.id, geometry, pose: pose_of(entry.pose), memberships: entry.memberships }
}

/// [`Shape::to_convex`] undone. A capsule's segment runs along +Y, as that made it.
fn shape_of(convex: &Convex) -> Shape {
    match convex {
        Convex::Box(cuboid) => Shape::Box { half_extents: cuboid.half_extents },
        Convex::Sphere(ball) => Shape::Sphere { radius: ball.radius },
        Convex::Capsule(capsule) => {
            Shape::Capsule { half_height: capsule.half_height(), radius: capsule.radius }
        }
    }
}

fn pose_of(pose: ParryPose) -> Pose {
    Pose::new(pose.translation, pose.rotation)
}
