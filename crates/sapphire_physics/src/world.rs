//! The world's contents: static colliders under a tree, and bodies sorted by ID.

use std::sync::Arc;

use glam::{Quat, Vec3};
use sapphire_colliders::document::{check_mesh, check_position};
use sapphire_colliders::{ArchivedColliderSet, ArchivedCookedShape, CollisionGroups, GroupMask};
use sapphire_jolt_sys::Status;
use sapphire_math::float_state::DefaultFloats;
use xxhash_rust::xxh3::Xxh3;

use crate::bounds::Aabb;
use crate::field::HeightField;
use crate::mesh_axis::axis_tree;
use crate::narrow::Place;
use crate::native::{self, NativeSet, NativeShape};
use crate::query::Selector;
use crate::rigid::{Rigid, RigidId, RigidLimits};
use crate::shape::{Pose, Shape};
use crate::stats::{Counters, PhysicsStats};
use crate::tree::Tree;

/// The deepest tree of statics: a million colliders, the most a native set holds.
const MAX_TREE_DEPTH: u32 = 21;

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
    /// This machine or this build lacks something the physics needs.
    #[error("no collision world can be built here: {0}")]
    Unsupported(&'static str),
    #[error("two static colliders have ID {}", .0.0)]
    DuplicateCollider(ColliderId),
    #[error("static collider {}: {problem}", id.0)]
    InvalidCollider { id: ColliderId, problem: String },
    /// More static colliders than a world holds.
    #[error("the static colliders' tree is {depth} deep, past the {MAX_TREE_DEPTH} a world holds")]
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
    #[error("body ID {} is one a rigid body has, from 2^30 to 2^31", .0.0)]
    ReservedBody(BodyId),
    /// See [`PhysicsWorld::with_rigid_bodies`].
    #[error("the world was made without room for rigid bodies")]
    NoRigidBodies,
    /// A second room would come without what's in the first.
    #[error("the world has room for rigid bodies already")]
    HasRigidBodies,
    #[error("a world can't have these limits for rigid bodies, on as many static colliders: {0:?}")]
    InvalidRigidLimits(RigidLimits),
    #[error("the world's rigid bodies are numbered from 0 to under {capacity}")]
    TooManyRigidBodies { capacity: u32 },
    /// [`RigidDesc`](crate::rigid::RigidDesc) has the ranges.
    #[error("rigid body {}'s shape, pose, mass or surface is out of range, or it's too small to turn", .0.0)]
    InvalidRigidBody(RigidId),
    /// Its parts would each do, and not together or for a body like this.
    #[error("rigid body {}: {problem}", id.0)]
    InvalidRigidParts { id: RigidId, problem: &'static str },
    #[error("the world's rigid bodies of several parts have up to {capacity} together")]
    TooManyRigidParts { capacity: u32 },
    #[error("a push of rigid body {} isn't finite or is out of range", .0.0)]
    InvalidPush(RigidId),
    #[error("the world holds at most {capacity} characters among its rigid bodies")]
    TooManyCharacters { capacity: u32 },
    #[error("a step is 0 or from 0.0001 to 0.1 seconds, not {0}")]
    InvalidStep(f32),
    /// Only spheres and capsules can move: see [`PhysicsWorld::move_and_collide`].
    #[error("body {} is a box, which `move_and_collide` can't resolve overlaps for", .0.0)]
    CannotMove(BodyId),
}

#[derive(Clone)]
pub(crate) enum StaticGeometry {
    Convex(Shape),
    Mesh(Arc<Mesh>),
    Field(HeightField),
}

/// A triangle mesh as it was given, for rays and for what shows it: Jolt's own copy is rounded.
pub(crate) struct Mesh {
    pub(crate) vertices: Vec<Vec3>,
    pub(crate) triangles: Vec<[u32; 3]>,
    /// For a mesh an axis probe can bind ([`crate::mesh_axis`]).
    pub(crate) axis_tree: Option<Tree>,
}

impl Mesh {
    pub(crate) fn triangle(&self, index: u32) -> [Vec3; 3] {
        self.triangles[index as usize].map(|corner| self.vertices[corner as usize])
    }
}

#[derive(Clone)]
pub(crate) struct StaticEntry {
    pub(crate) id: ColliderId,
    pub(crate) geometry: StaticGeometry,
    pub(crate) pose: Pose,
    /// [`Self::pose`], as a ray that looks for water's surface is measured by it.
    pub(crate) place: Place,
    pub(crate) memberships: GroupMask,
    pub(crate) aabb: Aabb,
    native: NativeShape,
}

impl StaticEntry {
    pub(crate) fn native(&self) -> &NativeShape {
        &self.native
    }

    pub(crate) fn triangle(&self, index: u32) -> [Vec3; 3] {
        match &self.geometry {
            StaticGeometry::Mesh(mesh) => mesh.triangle(index),
            StaticGeometry::Field(field) => field.triangle(index),
            StaticGeometry::Convex(_) => unreachable!("a convex shape has no triangles to visit"),
        }
    }

    pub(crate) fn convex(&self) -> &Shape {
        match &self.geometry {
            StaticGeometry::Convex(shape) => shape,
            _ => unreachable!("a mesh and a field are visited by triangle"),
        }
    }
}

/// The static colliders. They never change: an edit builds others.
pub(crate) struct Statics {
    /// Sorted by ID.
    pub(crate) entries: Vec<StaticEntry>,
    /// Every group one of them is in.
    pub(crate) groups: GroupMask,
    /// The least height of their bounds.
    lowest: Option<f32>,
    /// Over their bounds, for the views of them. Queries go through [`Self::set`].
    pub(crate) tree: Tree,
    /// The same colliders in Jolt, each by its place in [`Self::entries`].
    pub(crate) set: NativeSet,
    digest: u64,
}

impl Statics {
    fn new(entries: Vec<StaticEntry>, digest: u64) -> Result<Self, WorldError> {
        let boxes: Vec<Aabb> = entries.iter().map(|entry| entry.aabb).collect();
        let tree = Tree::new(&boxes);
        let depth = tree.depth();
        if depth > MAX_TREE_DEPTH {
            return Err(WorldError::TreeTooDeep { depth });
        }
        let set = NativeSet::new(entries.iter().map(|entry| (&entry.native, &entry.pose, entry.memberships)));
        Ok(Self {
            lowest: boxes.iter().map(|bounds| bounds.mins.y).min_by(f32::total_cmp),
            groups: entries.iter().fold(GroupMask::NONE, |all, entry| all | entry.memberships),
            tree,
            set: set.expect("each shape and place was checked as its entry was built"),
            entries,
            digest,
        })
    }
}

/// Queries scan slices of bodies. Keep the bounds, but work out a body's place only for
/// candidates. Separate position and rotation also avoid a pose's trailing padding.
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
        self.aabb = self.shape.bounds(&pose).ok_or(WorldError::InvalidBody(self.id))?;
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
    pub(crate) statics: Arc<Statics>,
    /// Sorted by ID. Holds at most `body_capacity` entries, within its reserved space.
    pub(crate) bodies: Vec<BodyEntry>,
    body_index: BodyIndex,
    /// Where there's room for any.
    pub(crate) rigid: Option<Box<Rigid>>,
    pub(crate) counters: Counters,
    body_capacity: usize,
}

/// Its size and its statics' digest, for whatever holds a world by reference and prints itself (M6 U6: the
/// stage's audio frame): its trees and shapes are its own.
impl std::fmt::Debug for PhysicsWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicsWorld")
            .field("statics", &self.statics.entries.len())
            .field("bodies", &self.bodies.len())
            .field("body_capacity", &self.body_capacity)
            .field("rigid_bodies", &self.rigid_bodies().len())
            .field("statics_digest", &format_args!("{:016x}", self.statics.digest))
            .finish_non_exhaustive()
    }
}

impl PhysicsWorld {
    /// Builds a world from static colliders, in any order, with room for `body_capacity` bodies. A process's first
    /// starts Jolt, and refuses with [`WorldError::Unsupported`] where it can't run.
    pub fn new(mut statics: Vec<StaticCollider>, body_capacity: usize) -> Result<Self, WorldError> {
        profiling::scope!("PhysicsWorld::new");
        // Trees and height fields round as they're built, on whichever thread loads them.
        let _floats = DefaultFloats::hold();
        native::start().map_err(WorldError::Unsupported)?;
        statics.sort_by_key(|collider| collider.id);
        if let Some(pair) = statics.windows(2).find(|pair| pair[0].id == pair[1].id) {
            return Err(WorldError::DuplicateCollider(pair[0].id));
        }

        // Everything below is built from the sorted list, so the same colliders give the same world.
        let mut digest = Xxh3::new();
        let entries = statics
            .into_iter()
            .map(|collider| build_static(collider, &mut digest))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            statics: Arc::new(Statics::new(entries, digest.digest())?),
            bodies: Vec::with_capacity(body_capacity),
            body_index: BodyIndex::default(),
            rigid: None,
            counters: Counters::default(),
            body_capacity,
        })
    }

    /// Builds a world from a cooked set, which `ColliderSet::read` has checked: [`StaticCollider::from_cooked`]'s
    /// colliders.
    pub fn from_cooked(set: &ArchivedColliderSet, body_capacity: usize) -> Result<Self, WorldError> {
        Self::new(StaticCollider::from_cooked(set)?, body_capacity)
    }

    /// How deep the tree over its statics goes: past `MAX_TREE_DEPTH`, [`Self::new`] would have refused it.
    pub fn tree_depth(&self) -> u32 {
        self.statics.tree.depth()
    }

    pub fn static_count(&self) -> usize {
        self.statics.entries.len()
    }

    /// The tags on a static hit, even when the ray had to meet all solid scenery.
    pub fn collider_memberships(&self, id: ColliderId) -> Option<GroupMask> {
        let entries = &self.statics.entries;
        Some(entries[entries.binary_search_by_key(&id, |entry| entry.id).ok()?].memberships)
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
        if RigidId::from_body(desc.id).is_some() {
            return Err(WorldError::ReservedBody(desc.id));
        }
        if slot.is_err() && self.bodies.len() >= self.body_capacity {
            return Err(WorldError::TooManyBodies { capacity: self.body_capacity });
        }
        let aabb = desc.shape.bounds(&desc.pose).ok_or(WorldError::InvalidBody(desc.id))?;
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
                if let Some(rigid) = &mut self.rigid {
                    rigid.forget_character(id);
                }
                true
            }
            Err(_) => false,
        }
    }

    /// Where a body is, a rigid one's part too. Where a rigid one itself is, is [`Self::rigid_body`]'s to say.
    pub fn body_pose(&self, id: BodyId) -> Option<Pose> {
        Some(self.body(id)?.pose())
    }

    /// A body's shape, or that of a rigid one's part.
    pub fn body_shape(&self, id: BodyId) -> Option<Shape> {
        Some(self.body(id)?.shape)
    }

    /// What a body belongs to and what it may touch, a rigid one too.
    pub fn body_groups(&self, id: BodyId) -> Option<CollisionGroups> {
        Some(self.body(id)?.groups)
    }

    /// Changes what a body belongs to and what it may touch, and leaves it where it is.
    pub fn set_body_groups(&mut self, id: BodyId, groups: CollisionGroups) -> Result<(), WorldError> {
        let slot = self.body_slot(id).map_err(|_| WorldError::UnknownBody(id))?;
        self.bodies[slot].groups = groups;
        self.body_index.include(slot, groups);
        Ok(())
    }

    /// Asks `groups` for each body in ID order, all but the rigid ones, and changes what it belongs to and what it may
    /// touch to the answer. It's handed those it has.
    pub fn regroup_bodies(&mut self, mut groups: impl FnMut(BodyId, CollisionGroups) -> CollisionGroups) {
        for (slot, body) in self.bodies.iter_mut().enumerate() {
            body.groups = groups(body.id, body.groups);
            self.body_index.include(slot, body.groups);
        }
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
        let rigid = self.rigid.as_deref().map_or((0, 0), Rigid::count);
        self.counters.take(self.statics.entries.len() as u32, self.bodies.len() as u32, rigid)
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
        struct Restore<'a>(&'a Counters, [u32; 12]);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.restore(self.1);
            }
        }
        let _restore = Restore(&self.counters, self.counters.snapshot());
        queries(self)
    }

    /// Trades its static colliders for `other`'s, bodies staying where they are: a change of zone between
    /// two steps, which asks whatever's overlapping anything new to sort that out by moving. Rigid bodies go with the
    /// colliders they lie on, each as it is, and the room for them does too. No character is one in either world until
    /// [`Self::set_character`] says so again. Allocates nothing.
    pub fn swap_statics(&mut self, other: &mut Self) {
        let _floats = DefaultFloats::hold();
        std::mem::swap(&mut self.statics, &mut other.statics);
        std::mem::swap(&mut self.rigid, &mut other.rigid);
        for world in [self, other] {
            if let Some(rigid) = &mut world.rigid {
                rigid.forget_characters();
            }
        }
    }

    /// A world of its static colliders alone, as they stand now, its tree and digest with them, holding no body,
    /// with room for none and its counters at zero (M6 W14d): for whoever stands on another's scenery, as
    /// `sapphire_ground`'s `Ground` does on a fight's. The colliders are shared, not copied, until one of the two is
    /// edited, and neither sees what the other changes.
    #[must_use]
    pub fn statics_copy(&self) -> Self {
        self.statics_with_room(0)
    }

    /// The same, with room for `body_capacity` bodies, which a world is only given as it's made.
    #[must_use]
    pub fn statics_with_room(&self, body_capacity: usize) -> Self {
        Self {
            statics: Arc::clone(&self.statics),
            bodies: Vec::with_capacity(body_capacity),
            body_index: BodyIndex::default(),
            rigid: None,
            counters: Counters::default(),
            body_capacity,
        }
    }

    /// Goes back to the static colliders of `copy`, a [`Self::statics_copy`] made before [`Self::replace_height_fields`]
    /// edited some of them, and keeps the rigid bodies, which [`Self::swap_statics`] would trade for the copy's none. The
    /// solver is given the fields that differ, and what sleeps near them wakes. Refused, changing nothing, if it's another
    /// world's copy.
    pub fn retake_statics(&mut self, copy: &Self) -> Result<(), WorldError> {
        let _floats = DefaultFloats::hold();
        let (now, then) = (&self.statics.entries, &copy.statics.entries);
        let same = |(a, b): (&StaticEntry, &StaticEntry)| a.id == b.id && a.memberships == b.memberships;
        if now.len() != then.len() || !now.iter().zip(then).all(same) {
            return Err(WorldError::Unsupported("these are another world's static colliders"));
        }
        let now = std::mem::replace(&mut self.statics, Arc::clone(&copy.statics));
        if let Some(rigid) = &mut self.rigid {
            for (slot, (was, entry)) in now.entries.iter().zip(&self.statics.entries).enumerate() {
                let (StaticGeometry::Field(was), StaticGeometry::Field(field)) =
                    (&was.geometry, &entry.geometry)
                else {
                    continue;
                };
                if was != field {
                    rigid.set_static(slot, entry);
                }
            }
        }
        Ok(())
    }

    /// Takes `field` for the height field static collider `id` is, its pose and groups kept (M6 W14b: a terrain's
    /// cell edited as a game runs, in a `dev` build, between steps), as [`Self::replace_height_fields`] takes one.
    pub fn replace_height_field(&mut self, id: ColliderId, field: HeightField) -> Result<(), WorldError> {
        self.replace_height_fields(vec![(id, field)])
    }

    /// Takes each `(id, field)` for the height field static collider `id` is, its pose and groups kept (M6 W14b: a
    /// brush's dab over a terrain's cells, edited as a game runs, in a `dev` build, between steps). The statics' trees
    /// are built again once, over every static, as [`Self::new`] builds them, and the digest folds each new field in
    /// after the old digest, in the order given, so a world edited this way digests as no world built from
    /// colliders does; none given changes nothing, the digest included. Rigid bodies asleep near one wake,
    /// and one whose middle ends up under it falls. All or none: refused, changing nothing, for an ID no height field
    /// has, one named twice or a field that isn't valid. Allocates: never in a step.
    pub fn replace_height_fields(
        &mut self,
        fields: Vec<(ColliderId, HeightField)>,
    ) -> Result<(), WorldError> {
        let _floats = DefaultFloats::hold();
        if fields.is_empty() {
            return Ok(());
        }
        let mut digest = Xxh3::new();
        digest.update(&self.statics.digest.to_le_bytes());
        let mut edited: Vec<(usize, StaticEntry)> = Vec::with_capacity(fields.len());
        for (id, field) in fields {
            let invalid = |problem: &str| WorldError::InvalidCollider { id, problem: problem.to_owned() };
            let held = &self.statics.entries;
            let slot = held.binary_search_by_key(&id, |entry| entry.id).map_err(|_| invalid("isn't held"))?;
            if !matches!(held[slot].geometry, StaticGeometry::Field(_)) {
                return Err(invalid("isn't a height field, the only static an edit replaces"));
            }
            if edited.iter().any(|(taken, _)| *taken == slot) {
                return Err(invalid("is named twice"));
            }
            let collider = StaticCollider {
                id,
                shape: StaticShape::HeightField(field),
                pose: held[slot].pose,
                memberships: held[slot].memberships,
            };
            edited.push((slot, build_static(collider, &mut digest)?));
        }
        let slots: Vec<usize> = edited.iter().map(|&(slot, _)| slot).collect();
        let mut entries = self.statics.entries.clone();
        for (slot, entry) in edited {
            entries[slot] = entry;
        }
        self.statics = Arc::new(Statics::new(entries, digest.digest())?);
        if let Some(rigid) = &mut self.rigid {
            for slot in slots {
                rigid.set_static(slot, &self.statics.entries[slot]);
            }
        }
        Ok(())
    }

    /// The height of the lowest point of any static collider, or a little under it, if there's one.
    pub fn lowest_static(&self) -> Option<f32> {
        self.statics.lowest
    }

    /// A digest of every static collider, in ID order.
    pub fn statics_digest(&self) -> u64 {
        self.statics.digest
    }

    /// Writes the world's state as canonical bytes for a simulation checksum: floats by their bits
    /// (one NaN for all), integers little-endian, no padding, bodies in ID order. Static colliders
    /// go in as [`Self::statics_digest`], since they never change. Rigid bodies come last, and a world without any writes
    /// nothing for them; [`rigid`](crate::rigid#what-a-step-depends-on) says what of them isn't in it. Allocates
    /// nothing.
    ///
    /// ```
    /// # use sapphire_physics::PhysicsWorld;
    /// # let world = PhysicsWorld::new(Vec::new(), 0).unwrap();
    /// let mut bytes = Vec::new();
    /// world.write_canonical(&mut |chunk| bytes.extend_from_slice(chunk));
    /// ```
    pub fn write_canonical(&self, sink: &mut impl FnMut(&[u8])) {
        sink(&self.statics.digest.to_le_bytes());
        sink(&(self.bodies.len() as u32).to_le_bytes());
        for body in &self.bodies {
            sink(&body.id.0.to_le_bytes());
            write_shape(&body.shape, sink);
            write_floats(&body.position.to_array(), sink);
            write_floats(&body.rotation.to_array(), sink);
            sink(&body.groups.memberships.bits().to_le_bytes());
            sink(&body.groups.filter.bits().to_le_bytes());
        }
        if let Some(rigid) = self.rigid.as_deref().filter(|rigid| rigid.has_bodies()) {
            rigid.write_canonical(sink);
        }
    }

    /// A body, rigid or not.
    pub(crate) fn body(&self, id: BodyId) -> Option<&BodyEntry> {
        let among = match RigidId::from_body(id) {
            Some(_) => self.rigid.as_deref()?.entries(),
            None => &self.bodies,
        };
        Some(&among[among.binary_search_by_key(&id, |body| body.id).ok()?])
    }

    pub(crate) fn body_slot(&self, id: BodyId) -> Result<usize, usize> {
        self.bodies.binary_search_by_key(&id, |body| body.id)
    }

    /// The bodies a walk may take, in ID order: characters, then rigid bodies, then hurtboxes.
    pub(crate) fn candidates(&self, selector: Selector) -> impl Iterator<Item = &BodyEntry> {
        let bodies = self.body_candidates(selector);
        let wanted = match selector {
            Selector::Query(filter) => filter.groups,
            Selector::Mover { groups, .. } => groups.filter,
        };
        let (first, rigid, last) = match self.rigid.as_deref() {
            Some(rigid) if wanted.intersects(rigid.groups()) => {
                let (first, last) =
                    bodies.split_at(bodies.partition_point(|body| body.id < RigidId(0).body()));
                (first, rigid.entries(), last)
            }
            _ => (bodies, &[][..], &[][..]),
        };
        first.iter().chain(rigid).chain(last)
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

    let pose = collider.pose;
    // The checks here leave only a mesh Jolt can't index, past any size a document takes.
    let unbuilt = |status: Status| invalid(format!("the physics library can't hold it: {status:?}"));
    let (geometry, aabb, native) = match collider.shape {
        StaticShape::Convex(shape) => {
            if !shape.is_valid() {
                return Err(invalid(format!("{shape:?} isn't finite or is too small")));
            }
            write_shape(&shape, &mut sink);
            let native = NativeShape::convex(&shape).map_err(unbuilt)?;
            (StaticGeometry::Convex(shape), shape.aabb(&pose), native)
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
            drop(flat);
            // The immutable mesh doesn't need caller spare capacity.
            vertices.shrink_to_fit();
            indices.shrink_to_fit();
            let native = NativeShape::mesh(&vertices, &indices).map_err(unbuilt)?;
            // Of the corners its triangles use, as a spare vertex touches nothing.
            let used = indices.iter().flatten().map(|&corner| vertices[corner as usize]);
            let aabb = Aabb::of(used).transform_by(&pose);
            let axis_tree = axis_tree(&pose, &vertices, &indices);
            (StaticGeometry::Mesh(Arc::new(Mesh { vertices, triangles: indices, axis_tree })), aabb, native)
        }
        StaticShape::HeightField(field) => {
            field.check().map_err(invalid)?;
            sink(&3_000u32.to_le_bytes());
            write_floats(&[field.spacing], &mut sink);
            sink(&field.columns.to_le_bytes());
            sink(&field.rows.to_le_bytes());
            write_floats(&[field.height_min, field.height_max], &mut sink);
            // Feed the digest whole slices where the native values already match the replay format.
            if cfg!(target_endian = "little") {
                sink(bytemuck::cast_slice(&field.heights));
                sink(bytemuck::cast_slice(&field.holes));
            } else {
                for height in field.heights.iter() {
                    sink(&height.to_le_bytes());
                }
                for word in field.holes.iter() {
                    sink(&word.to_le_bytes());
                }
            }
            let native = NativeShape::field(&field).map_err(unbuilt)?;
            let aabb = field.bounds().transform_by(&pose);
            (StaticGeometry::Field(field), aabb, native)
        }
    };
    if !aabb.is_finite() {
        return Err(invalid("world bounds aren't finite".to_owned()));
    }
    let place = Place::from(&pose);
    Ok(StaticEntry { id, geometry, pose, place, memberships: collider.memberships, aabb, native })
}

pub(crate) fn write_f64s(values: &[f64], sink: &mut dyn FnMut(&[u8])) {
    for value in values {
        let bits = if value.is_nan() { f64::NAN.to_bits() } else { value.to_bits() };
        sink(&bits.to_le_bytes());
    }
}

pub(crate) fn write_floats(values: &[f32], sink: &mut dyn FnMut(&[u8])) {
    for value in values {
        // Rust doesn't promise a NaN's payload, so every NaN writes as one.
        let bits = if value.is_nan() { f32::NAN.to_bits() } else { value.to_bits() };
        sink(&bits.to_le_bytes());
    }
}

pub(crate) fn write_shape(shape: &Shape, sink: &mut dyn FnMut(&[u8])) {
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
