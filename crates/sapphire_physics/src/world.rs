//! The world's contents: static colliders under a tree, and bodies sorted by ID.

use glam::{Quat, Vec3};
use parry3d::bounding_volume::Aabb;
use parry3d::math::Pose as ParryPose;
use parry3d::partitioning::{Bvh, BvhBuildStrategy};
use parry3d::shape::{TriMesh, TriMeshFlags};
use sapphire_colliders::document::{check_mesh, check_position};
use sapphire_colliders::{ArchivedColliderSet, ArchivedCookedShape, CollisionGroups, GroupMask};
use xxhash_rust::xxh3::Xxh3;

use crate::field::{Field, HeightField};
use crate::query::Selector;
use crate::shape::{Convex, Pose, Shape};
use crate::stats::{Counters, PhysicsStats};

/// The deepest tree a traversal walks without its stack leaving the stack: `parry3d` keeps 32
/// entries inline, and pushes at most one per level.
const MAX_TREE_DEPTH: u32 = 32;

/// A static collider's stable ID. For a cooked set, its place in the set ([`ColliderSet`]'s
/// colliders are sorted by name, so this doesn't depend on how a document lists them).
///
/// [`ColliderSet`]: sapphire_colliders::ColliderSet
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ColliderId(pub u32);

/// A kinematic body's ID, chosen by whoever adds it, normally the actor's stable ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyId(pub u32);

/// What a query hit. Sorts statics before bodies, then by ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HitTarget {
    Static(ColliderId),
    Body(BodyId),
}

/// A static collider, for building a world from code. Cooked documents go through
/// [`PhysicsWorld::from_cooked`].
#[derive(Clone, Debug, PartialEq)]
pub struct StaticCollider {
    pub id: ColliderId,
    pub shape: StaticShape,
    pub pose: Pose,
    pub memberships: GroupMask,
}

impl StaticCollider {
    /// A cooked set's colliders, which `ColliderSet::read` has checked, in its order: a collider's ID is its
    /// place in the set. What [`PhysicsWorld::from_cooked`] builds, for a caller that adds colliders of its own
    /// after them, as a zone adds its terrain's.
    pub fn from_cooked(set: &ArchivedColliderSet) -> Result<Vec<Self>, WorldError> {
        set.colliders
            .iter()
            .enumerate()
            .map(|(index, collider)| {
                let id = ColliderId(index as u32);
                let shape = match &collider.shape {
                    ArchivedCookedShape::Box { half_extents } => StaticShape::Convex(Shape::Box {
                        half_extents: Vec3::from_array(half_extents.map(|v| v.to_native())),
                    }),
                    ArchivedCookedShape::Sphere { radius } => {
                        StaticShape::Convex(Shape::Sphere { radius: radius.to_native() })
                    }
                    ArchivedCookedShape::Capsule { half_height, radius } => {
                        StaticShape::Convex(Shape::Capsule {
                            half_height: half_height.to_native(),
                            radius: radius.to_native(),
                        })
                    }
                    ArchivedCookedShape::Mesh { mesh } => {
                        let mesh = set.meshes.get(mesh.to_native() as usize).ok_or_else(|| {
                            WorldError::InvalidCollider {
                                id,
                                problem: "names a mesh the set lacks".to_owned(),
                            }
                        })?;
                        StaticShape::Mesh {
                            vertices: (0..mesh.vertices.len())
                                .map(|i| Vec3::from_array(mesh.vertex(i)))
                                .collect(),
                            indices: (0..mesh.indices.len()).map(|i| mesh.triangle(i)).collect(),
                        }
                    }
                };
                Ok(Self {
                    id,
                    shape,
                    pose: Pose::new(
                        Vec3::from_array(collider.position()),
                        Quat::from_array(collider.rotation()),
                    ),
                    memberships: GroupMask::from_bits(collider.memberships.to_native()),
                })
            })
            .collect()
    }
}

/// A static collider's geometry.
#[derive(Clone, Debug, PartialEq)]
pub enum StaticShape {
    Convex(Shape),
    /// A two-sided triangle mesh, in its collider's space.
    Mesh {
        vertices: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
    },
    /// A grid of heights, in its collider's space, its sample (0, 0) at the collider's origin (M6 W12b): see
    /// [`HeightField`].
    HeightField(HeightField),
}

/// A kinematic body to add.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyDesc {
    pub id: BodyId,
    pub shape: Shape,
    pub pose: Pose,
    pub groups: CollisionGroups,
}

/// A world that can't be built, or a body it refuses.
#[derive(Debug, thiserror::Error)]
pub enum WorldError {
    #[error("two static colliders have ID {}", .0.0)]
    DuplicateCollider(ColliderId),
    #[error("static collider {}: {problem}", id.0)]
    InvalidCollider { id: ColliderId, problem: String },
    /// A tree this deep would make its traversals allocate, against R6.
    #[error("the static colliders' tree is {depth} deep, past the {MAX_TREE_DEPTH} that stay off the heap")]
    TreeTooDeep { depth: u32 },
    #[error("a body with ID {} is already in the world", .0.0)]
    DuplicateBody(BodyId),
    #[error("no body has ID {}", .0.0)]
    UnknownBody(BodyId),
    #[error("body {}'s shape or pose isn't finite or is too small", .0.0)]
    InvalidBody(BodyId),
    /// Growing would allocate in the fixed step, so the world refuses instead.
    #[error("the world holds at most {capacity} bodies")]
    TooManyBodies { capacity: usize },
    /// Only spheres and capsules can move: see [`PhysicsWorld::move_and_collide`].
    #[error("body {} is a box, which `move_and_collide` can't resolve overlaps for", .0.0)]
    CannotMove(BodyId),
}

#[derive(Clone)]
pub(crate) enum StaticGeometry {
    Convex(Convex),
    /// Boxed: a mesh's fields are far larger than a convex shape, which most colliders are.
    Mesh(Box<TriMesh>),
    /// Boxed for the same reason.
    Field(Box<Field>),
}

#[derive(Clone)]
pub(crate) struct StaticEntry {
    pub(crate) id: ColliderId,
    pub(crate) geometry: StaticGeometry,
    pub(crate) pose: ParryPose,
    pub(crate) memberships: GroupMask,
    pub(crate) aabb: Aabb,
}

/// Queries scan slices of bodies. Keep the bounds, but build parry's shape and pose only
/// for candidates. Separate position and rotation also avoid a pose's trailing padding.
#[derive(Clone, Copy)]
pub(crate) struct BodyEntry {
    pub(crate) id: BodyId,
    pub(crate) shape: Shape,
    pub(crate) position: Vec3,
    pub(crate) rotation: Quat,
    pub(crate) groups: CollisionGroups,
    pub(crate) aabb: Aabb,
}

impl BodyEntry {
    /// Hurtboxes often move without turning. Reuse the validated rotation only when
    /// every bit matches, since a replay records even the sign of zero.
    fn update_pose(&mut self, pose: Pose) -> Result<(), WorldError> {
        let same_rotation =
            self.rotation.to_array().map(f32::to_bits) == pose.rotation.to_array().map(f32::to_bits);
        if same_rotation
            && self.position.to_array().map(f32::to_bits) == pose.position.to_array().map(f32::to_bits)
        {
            return Ok(());
        }
        let valid = if same_rotation { pose.position.is_finite() } else { pose.is_valid() };
        if !valid {
            return Err(WorldError::InvalidBody(self.id));
        }
        self.set_pose(pose)
    }

    pub(crate) fn pose(&self) -> Pose {
        Pose::new(self.position, self.rotation)
    }

    /// The caller validates the pose's components before deriving geometry. Commit all fields
    /// together only after the derived bounds are checked, reusing those bounds for storage.
    pub(crate) fn set_pose(&mut self, pose: Pose) -> Result<(), WorldError> {
        self.aabb = self
            .shape
            .to_convex()
            .checked_bounds(&pose.to_parry())
            .ok_or(WorldError::InvalidBody(self.id))?;
        self.position = pose.position;
        self.rotation = pose.rotation;
        Ok(())
    }
}

/// A conservative bound on the body scan. A body with an empty filter can be queried but
/// never blocks another body. In a fight these are the hurtboxes, sorted after the capsules.
/// Group changes and removals can leave extra bits set or the prefix longer than necessary.
/// Each candidate still takes the full filter test, so these only cost extra visits.
#[derive(Default)]
struct BodyIndex {
    passive: GroupMask,
    blocking: GroupMask,
    /// All bodies with nonempty filters are in `bodies[..end]`, even after an insertion.
    end: usize,
}

impl BodyIndex {
    fn include(&mut self, slot: usize, groups: CollisionGroups) {
        if groups.filter == GroupMask::NONE {
            self.passive |= groups.memberships;
        } else {
            self.blocking |= groups.memberships;
            self.end = self.end.max(slot + 1);
        }
    }
}

/// The collision world: see the [crate docs](crate).
pub struct PhysicsWorld {
    pub(crate) statics: Vec<StaticEntry>,
    /// Height-field edits preserve membership, so this union holds for the life of the tree.
    pub(crate) static_groups: GroupMask,
    pub(crate) tree: Bvh,
    /// Sorted by ID. Holds at most `body_capacity` entries, within its reserved space.
    pub(crate) bodies: Vec<BodyEntry>,
    body_index: BodyIndex,
    pub(crate) counters: Counters,
    body_capacity: usize,
    statics_digest: u64,
}

/// Its size and its statics' digest, for whatever holds a world by reference and prints itself (M6 U6: the
/// stage's audio frame): its trees and shapes are `parry3d`'s, which no public type here names.
impl std::fmt::Debug for PhysicsWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicsWorld")
            .field("statics", &self.statics.len())
            .field("bodies", &self.bodies.len())
            .field("body_capacity", &self.body_capacity)
            .field("statics_digest", &format_args!("{:016x}", self.statics_digest))
            .finish_non_exhaustive()
    }
}

impl PhysicsWorld {
    /// Builds a world from static colliders, in any order, with room for `body_capacity` bodies.
    pub fn new(mut statics: Vec<StaticCollider>, body_capacity: usize) -> Result<Self, WorldError> {
        profiling::scope!("PhysicsWorld::new");
        statics.sort_by_key(|collider| collider.id);
        if let Some(pair) = statics.windows(2).find(|pair| pair[0].id == pair[1].id) {
            return Err(WorldError::DuplicateCollider(pair[0].id));
        }

        let mut digest = Xxh3::new();
        let mut entries = Vec::with_capacity(statics.len());
        let mut static_groups = GroupMask::NONE;
        let mut aabbs = Vec::with_capacity(statics.len());
        for collider in statics {
            let entry = build_static(collider, &mut digest)?;
            static_groups |= entry.memberships;
            aabbs.push(entry.aabb);
            entries.push(entry);
        }

        // Built from the sorted list, so the same colliders give the same tree. The binned builder
        // needs no optimization pass, the one part of `parry3d`'s trees that takes a logarithm.
        let tree = Bvh::from_leaves(BvhBuildStrategy::Binned, &aabbs);
        check_tree_depth(&tree)?;
        for entry in &entries {
            if let StaticGeometry::Mesh(mesh) = &entry.geometry {
                check_tree_depth(mesh.bvh())?;
            }
        }

        Ok(Self {
            statics: entries,
            static_groups,
            tree,
            bodies: Vec::with_capacity(body_capacity),
            body_index: BodyIndex::default(),
            counters: Counters::default(),
            body_capacity,
            statics_digest: digest.digest(),
        })
    }

    /// Builds a world from a cooked set, which `ColliderSet::read` has checked: [`StaticCollider::from_cooked`]'s
    /// colliders.
    pub fn from_cooked(set: &ArchivedColliderSet, body_capacity: usize) -> Result<Self, WorldError> {
        Self::new(StaticCollider::from_cooked(set)?, body_capacity)
    }

    /// How deep its tree of statics goes: past `MAX_TREE_DEPTH`, [`Self::new`] would have refused it.
    pub fn tree_depth(&self) -> u32 {
        if self.tree.is_empty() { 0 } else { self.tree.subtree_depth(0) }
    }

    pub fn static_count(&self) -> usize {
        self.statics.len()
    }

    /// The tags on a static hit, even when the ray had to meet all solid scenery.
    pub fn collider_memberships(&self, id: ColliderId) -> Option<GroupMask> {
        let at = self.statics.binary_search_by_key(&id, |entry| entry.id).ok()?;
        Some(self.statics[at].memberships)
    }

    pub fn body_count(&self) -> usize {
        self.bodies.len()
    }

    /// The most bodies this world holds.
    pub fn body_capacity(&self) -> usize {
        self.body_capacity
    }

    /// Adds a kinematic body. Allocates nothing: past [`Self::body_capacity`] it refuses instead.
    pub fn add_body(&mut self, desc: BodyDesc) -> Result<(), WorldError> {
        self.place_body(desc, false)
    }

    /// Adds a body or replaces the body with this ID in place, even at capacity. An invalid
    /// placement leaves the old body intact. A hurtbox can change shape, pose and groups in
    /// the same step, so all three take one lookup and one bounds check.
    pub fn set_body(&mut self, desc: BodyDesc) -> Result<(), WorldError> {
        self.place_body(desc, true)
    }

    fn place_body(&mut self, desc: BodyDesc, replace: bool) -> Result<(), WorldError> {
        let slot = self.body_slot(desc.id);
        if replace && let Ok(at) = slot {
            let body = &mut self.bodies[at];
            if body.shape == desc.shape && body.groups == desc.groups {
                return body.update_pose(desc.pose);
            }
        }
        if !desc.shape.is_valid() || !desc.pose.is_valid() {
            return Err(WorldError::InvalidBody(desc.id));
        }
        if slot.is_ok() && !replace {
            return Err(WorldError::DuplicateBody(desc.id));
        }
        if slot.is_err() && self.bodies.len() >= self.body_capacity {
            return Err(WorldError::TooManyBodies { capacity: self.body_capacity });
        }
        let aabb = desc
            .shape
            .to_convex()
            .checked_bounds(&desc.pose.to_parry())
            .ok_or(WorldError::InvalidBody(desc.id))?;
        let entry = BodyEntry {
            id: desc.id,
            shape: desc.shape,
            position: desc.pose.position,
            rotation: desc.pose.rotation,
            groups: desc.groups,
            aabb,
        };
        match slot {
            Ok(slot) => {
                self.bodies[slot] = entry;
                self.body_index.include(slot, desc.groups);
            }
            Err(slot) => {
                self.bodies.insert(slot, entry);
                self.body_index.end += usize::from(slot < self.body_index.end);
                self.body_index.include(slot, desc.groups);
            }
        }
        Ok(())
    }

    /// Removes a body, returning whether it was there.
    pub fn remove_body(&mut self, id: BodyId) -> bool {
        match self.body_slot(id) {
            Ok(slot) => {
                self.bodies.remove(slot);
                self.body_index.end -= usize::from(slot < self.body_index.end);
                if self.bodies.is_empty() {
                    self.body_index = BodyIndex::default();
                }
                true
            }
            Err(_) => false,
        }
    }

    /// Where a body is.
    pub fn body_pose(&self, id: BodyId) -> Option<Pose> {
        Some(self.bodies[self.body_slot(id).ok()?].pose())
    }

    /// A body's shape.
    pub fn body_shape(&self, id: BodyId) -> Option<Shape> {
        Some(self.bodies[self.body_slot(id).ok()?].shape)
    }

    /// What a body belongs to and what it may touch.
    pub fn body_groups(&self, id: BodyId) -> Option<CollisionGroups> {
        Some(self.bodies[self.body_slot(id).ok()?].groups)
    }

    /// Changes what a body belongs to and what it may touch, and leaves it where it is.
    pub fn set_body_groups(&mut self, id: BodyId, groups: CollisionGroups) -> Result<(), WorldError> {
        let slot = self.body_slot(id).map_err(|_| WorldError::UnknownBody(id))?;
        self.bodies[slot].groups = groups;
        self.body_index.include(slot, groups);
        Ok(())
    }

    /// Moves a body without sweeping: a teleport, or a hurtbox following its table.
    pub fn set_body_pose(&mut self, id: BodyId, pose: Pose) -> Result<(), WorldError> {
        if !pose.is_valid() {
            return Err(WorldError::InvalidBody(id));
        }
        let slot = self.body_slot(id).map_err(|_| WorldError::UnknownBody(id))?;
        self.bodies[slot].set_pose(pose)
    }

    /// The world's size and the work done since this was last called, which it resets.
    pub fn take_stats(&self) -> PhysicsStats {
        self.counters.take(self.statics.len() as u32, self.bodies.len() as u32)
    }

    /// Runs `queries` on this world and leaves what [`Self::take_stats`] reports as it was before them: for
    /// presentation that asks the simulation's own probes what they'd find between fixed steps (M6 A20's traversal
    /// views), which casts through [`Self::cast_ray`] and the shape casts rather than a [`crate::RayTally`]. The
    /// counts are put back, not subtracted, so a query made meanwhile by anyone else holding the world goes uncounted
    /// too: call it where nothing else is querying, as between a simulation's steps, which take the world mutably.
    /// They're put back if `queries` unwinds, too.
    ///
    /// Presentation's alone: the simulation never calls it. The benches and tests hold a fixed step's casts to
    /// their budgets by [`PhysicsStats`], so a step that ran its own casts in here would hide them from both.
    pub fn uncounted_for_presentation<R>(&self, queries: impl FnOnce(&Self) -> R) -> R {
        /// Puts the counts back when dropped, on return or unwind.
        struct Restore<'a>(&'a Counters, [u32; 11]);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.restore(self.1);
            }
        }
        let _restore = Restore(&self.counters, self.counters.snapshot());
        queries(self)
    }

    /// Trades its static colliders for `other`'s, bodies staying where they are: a change of zone between
    /// two steps, which asks whatever's overlapping anything new to sort that out by moving. Allocates nothing.
    pub fn swap_statics(&mut self, other: &mut Self) {
        std::mem::swap(&mut self.statics, &mut other.statics);
        std::mem::swap(&mut self.static_groups, &mut other.static_groups);
        std::mem::swap(&mut self.tree, &mut other.tree);
        std::mem::swap(&mut self.statics_digest, &mut other.statics_digest);
    }

    /// A world of its static colliders alone, as they stand now, its tree and digest with them, holding no body,
    /// with room for none and its counters at zero (M6 W14d): what a shared statics-only world (the arena's, which
    /// the camera, IK and ragdolls read through an `Arc`) is copied to when a `dev` build's terrain push must change
    /// it while others hold it, so the copy takes the push and the holders are handed it. A height field's samples
    /// are shared, not copied (`HeightField` holds them in an `Arc`); its entries, its tree and any mesh's triangles
    /// are. Allocates: never in a step.
    #[must_use]
    pub fn statics_copy(&self) -> Self {
        Self {
            statics: self.statics.clone(),
            static_groups: self.static_groups,
            tree: self.tree.clone(),
            bodies: Vec::new(),
            body_index: BodyIndex::default(),
            counters: Counters::default(),
            body_capacity: 0,
            statics_digest: self.statics_digest,
        }
    }

    /// Takes `field` for the height field static collider `id` is, its pose and groups kept (M6 W14b: a terrain's
    /// cell edited as a game runs, in a `dev` build, between steps), as [`Self::replace_height_fields`] takes one.
    pub fn replace_height_field(&mut self, id: ColliderId, field: HeightField) -> Result<(), WorldError> {
        self.replace_height_fields(vec![(id, field)])
    }

    /// Takes each `(id, field)` for the height field static collider `id` is, its pose and groups kept (M6 W14b: a
    /// brush's dab over a terrain's cells, edited as a game runs, in a `dev` build, between steps). The statics' tree
    /// is built again once, over every static, as [`Self::new`] builds it, and the digest folds each new field in
    /// after the old digest, in the order given, so a world edited this way digests as no world built from
    /// colliders does; none given changes nothing, the digest included. All or none: refused, changing nothing, for
    /// an ID no height field has, one named twice or a field that isn't valid. Allocates: never in a step.
    pub fn replace_height_fields(
        &mut self,
        fields: Vec<(ColliderId, HeightField)>,
    ) -> Result<(), WorldError> {
        if fields.is_empty() {
            return Ok(());
        }
        let mut digest = Xxh3::new();
        digest.update(&self.statics_digest.to_le_bytes());
        let mut entries = Vec::with_capacity(fields.len());
        for (id, field) in fields {
            let invalid = |problem: &str| WorldError::InvalidCollider { id, problem: problem.to_owned() };
            let slot = self
                .statics
                .binary_search_by_key(&id, |entry| entry.id)
                .map_err(|_| invalid("isn't held"))?;
            if !matches!(self.statics[slot].geometry, StaticGeometry::Field(_)) {
                return Err(invalid("isn't a height field, the only static an edit replaces"));
            }
            if entries.iter().any(|(taken, _)| *taken == slot) {
                return Err(invalid("is named twice"));
            }
            let view = self.statics().nth(slot).expect("held");
            let collider = StaticCollider {
                id,
                shape: StaticShape::HeightField(field),
                pose: view.pose,
                memberships: view.memberships,
            };
            entries.push((slot, build_static(collider, &mut digest)?));
        }
        let mut aabbs: Vec<Aabb> = self.statics.iter().map(|old| old.aabb).collect();
        for (slot, entry) in &entries {
            aabbs[*slot] = entry.aabb;
        }
        let tree = Bvh::from_leaves(BvhBuildStrategy::Binned, &aabbs);
        check_tree_depth(&tree)?;
        for (slot, entry) in entries {
            self.statics[slot] = entry;
        }
        self.tree = tree;
        self.statics_digest = digest.digest();
        Ok(())
    }

    /// A digest of every static collider, in ID order.
    pub fn statics_digest(&self) -> u64 {
        self.statics_digest
    }

    /// Writes the world's state as canonical bytes for a simulation checksum: floats by their bits
    /// (one NaN for all), integers little-endian, no padding, bodies in ID order. Static colliders
    /// go in as [`Self::statics_digest`], since they never change. Allocates nothing.
    ///
    /// ```
    /// # use sapphire_physics::PhysicsWorld;
    /// # let world = PhysicsWorld::new(Vec::new(), 0).unwrap();
    /// let mut bytes = Vec::new();
    /// world.write_canonical(&mut |chunk| bytes.extend_from_slice(chunk));
    /// ```
    pub fn write_canonical(&self, sink: &mut impl FnMut(&[u8])) {
        sink(&self.statics_digest.to_le_bytes());
        sink(&(self.bodies.len() as u32).to_le_bytes());
        for body in &self.bodies {
            sink(&body.id.0.to_le_bytes());
            write_shape(&body.shape, sink);
            write_floats(&body.position.to_array(), sink);
            write_floats(&body.rotation.to_array(), sink);
            sink(&body.groups.memberships.bits().to_le_bytes());
            sink(&body.groups.filter.bits().to_le_bytes());
        }
    }

    pub(crate) fn body_slot(&self, id: BodyId) -> Result<usize, usize> {
        self.bodies.binary_search_by_key(&id, |body| body.id)
    }

    pub(crate) fn body_candidates(&self, selector: Selector) -> &[BodyEntry] {
        let wanted = match selector {
            Selector::Query(filter) => {
                let wanted = GroupMask::from_bits(filter.groups.bits() & !filter.exclude_groups.bits());
                if wanted.intersects(self.body_index.passive) {
                    return &self.bodies;
                }
                wanted
            }
            Selector::Mover { groups, .. } => groups.filter,
        };
        if wanted.intersects(self.body_index.blocking) { &self.bodies[..self.body_index.end] } else { &[] }
    }
}

fn check_tree_depth(tree: &Bvh) -> Result<(), WorldError> {
    if tree.is_empty() {
        return Ok(());
    }
    let depth = tree.subtree_depth(0);
    if depth > MAX_TREE_DEPTH {
        return Err(WorldError::TreeTooDeep { depth });
    }
    Ok(())
}

fn build_static(collider: StaticCollider, digest: &mut Xxh3) -> Result<StaticEntry, WorldError> {
    let id = collider.id;
    let invalid = |problem: String| WorldError::InvalidCollider { id, problem };
    check_position(collider.pose.position.to_array()).map_err(invalid)?;
    if !collider.pose.is_valid() {
        return Err(invalid(format!("rotation {} isn't a unit quaternion", collider.pose.rotation)));
    }
    if collider.memberships == GroupMask::NONE {
        return Err(invalid("belongs to no group, so nothing could ever hit it".to_owned()));
    }

    digest.update(&id.0.to_le_bytes());
    digest.update(&collider.memberships.bits().to_le_bytes());
    let mut sink = |bytes: &[u8]| digest.update(bytes);
    write_floats(&collider.pose.position.to_array(), &mut sink);
    write_floats(&collider.pose.rotation.to_array(), &mut sink);

    let pose = collider.pose.to_parry();
    let (geometry, aabb) = match collider.shape {
        StaticShape::Convex(shape) => {
            if !shape.is_valid() {
                return Err(invalid(format!("{shape:?} isn't finite or is too small")));
            }
            write_shape(&shape, &mut sink);
            let convex = shape.to_convex();
            let aabb = convex.aabb(&pose);
            (StaticGeometry::Convex(convex), aabb)
        }
        StaticShape::Mesh { mut vertices, mut indices } => {
            let flat: Vec<[f32; 3]> = vertices.iter().map(|v| v.to_array()).collect();
            check_mesh(&flat, &indices).map_err(invalid)?;
            sink(&2_000u32.to_le_bytes());
            sink(&(flat.len() as u32).to_le_bytes());
            sink(&(indices.len() as u32).to_le_bytes());
            for vertex in &flat {
                write_floats(vertex, &mut sink);
            }
            for triangle in &indices {
                for corner in triangle {
                    sink(&corner.to_le_bytes());
                }
            }
            // No flags: pseudo-normals and topology build through hash maps and trigonometry, and
            // only contact manifolds, which nothing here uses, read them.
            drop(flat);
            // The immutable mesh doesn't need caller spare capacity.
            vertices.shrink_to_fit();
            indices.shrink_to_fit();
            let mesh = TriMesh::with_flags(vertices, indices, TriMeshFlags::empty())
                .map_err(|error| invalid(format!("the mesh won't build: {error}")))?;
            let aabb = mesh.aabb(&pose);
            (StaticGeometry::Mesh(Box::new(mesh)), aabb)
        }
        StaticShape::HeightField(field) => {
            let field = Field::new(field).map_err(invalid)?;
            let shape = field.shape();
            sink(&3_000u32.to_le_bytes());
            write_floats(&[shape.spacing], &mut sink);
            sink(&shape.columns.to_le_bytes());
            sink(&shape.rows.to_le_bytes());
            write_floats(&[shape.height_min, shape.height_max], &mut sink);
            // Feed the digest whole slices where the native values already match the replay format.
            if cfg!(target_endian = "little") {
                sink(bytemuck::cast_slice(&shape.heights));
                sink(bytemuck::cast_slice(&shape.holes));
            } else {
                for height in shape.heights.iter() {
                    sink(&height.to_le_bytes());
                }
                for word in shape.holes.iter() {
                    sink(&word.to_le_bytes());
                }
            }
            let aabb = field.aabb(&pose);
            (StaticGeometry::Field(Box::new(field)), aabb)
        }
    };
    if !aabb.mins.is_finite() || !aabb.maxs.is_finite() {
        return Err(invalid("world bounds aren't finite".to_owned()));
    }
    Ok(StaticEntry { id, geometry, pose, memberships: collider.memberships, aabb })
}

fn write_floats(values: &[f32], sink: &mut dyn FnMut(&[u8])) {
    for value in values {
        // Rust doesn't promise a NaN's payload, so every NaN writes as one.
        let bits = if value.is_nan() { f32::NAN.to_bits() } else { value.to_bits() };
        sink(&bits.to_le_bytes());
    }
}

fn write_shape(shape: &Shape, sink: &mut dyn FnMut(&[u8])) {
    match *shape {
        Shape::Box { half_extents } => {
            sink(&1u32.to_le_bytes());
            write_floats(&half_extents.to_array(), sink);
        }
        Shape::Sphere { radius } => {
            sink(&2u32.to_le_bytes());
            write_floats(&[radius], sink);
        }
        Shape::Capsule { half_height, radius } => {
            sink(&3u32.to_le_bytes());
            write_floats(&[half_height, radius], sink);
        }
    }
}
