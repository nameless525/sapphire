//! Hurtboxes, and the volumes a perfect dodge is sensed with: bodies in the physics world whose IDs say
//! who owns them.

use sapphire_moves::PathSample;
use sapphire_physics::{
    BodyDesc, BodyId, CollisionGroups, Group, GroupMask, PhysicsWorld, Shape, WorldError,
};

use super::volume::volume_pose;
use crate::ActorTransform;
use crate::actors::ActorId;
use crate::faction::Faction;

/// The most hurtboxes one actor can have: as many as a move set's fighter may list.
pub const MAX_HURTBOXES: u8 = {
    assert!(sapphire_moves::MAX_HURTBOXES <= (INDEX_MASK + 1) as usize);
    sapphire_moves::MAX_HURTBOXES as u8
};

/// Marks a [`BodyId`] as a hurtbox's, above any ID a character's capsule uses.
const HURTBOX_BIT: u32 = 1 << 31;
const INDEX_BITS: u32 = 5;
const INDEX_MASK: u32 = (1 << INDEX_BITS) - 1;
const LARGEST_ACTOR: u32 = (HURTBOX_BIT >> INDEX_BITS) - 1;
/// The place after an actor's hurtboxes: its [`dodge_body`], in the same run of IDs, so what skips its
/// hurtboxes skips that too.
const DODGE_INDEX: u32 = MAX_HURTBOXES as u32;

/// One hurtbox of one actor, by its place in that actor's list. Its [`BodyId`] holds both, so a
/// query's result names its owner with no table to keep, an actor's hurtboxes are a run of IDs a
/// filter can skip, and they sort by actor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HurtboxId {
    actor: ActorId,
    index: u8,
}

impl HurtboxId {
    /// The hurtbox at `index` of `actor`, or `None` if the index is [`MAX_HURTBOXES`] or more, or the
    /// run has spawned 2²⁶ actors, which an ID has no room for.
    #[must_use]
    pub const fn new(actor: ActorId, index: u8) -> Option<Self> {
        if index >= MAX_HURTBOXES || actor.raw() > LARGEST_ACTOR {
            return None;
        }
        Some(Self { actor, index })
    }

    /// Whose it is.
    #[must_use]
    pub const fn actor(self) -> ActorId {
        self.actor
    }

    /// Which of its owner's.
    #[must_use]
    pub const fn index(self) -> u8 {
        self.index
    }

    /// The body it is in the world.
    #[must_use]
    pub const fn body(self) -> BodyId {
        BodyId(HURTBOX_BIT | self.actor.raw() << INDEX_BITS | self.index as u32)
    }

    /// The hurtbox behind a body, or `None` for a body that isn't one.
    #[must_use]
    pub const fn from_body(body: BodyId) -> Option<Self> {
        if body.0 & HURTBOX_BIT == 0 {
            return None;
        }
        let Some(actor) = ActorId::from_raw((body.0 & !HURTBOX_BIT) >> INDEX_BITS) else {
            return None;
        };
        let index = body.0 & INDEX_MASK;
        if index >= DODGE_INDEX {
            return None;
        }
        Some(Self { actor, index: index as u8 })
    }

    /// The first and last bodies an actor's hurtboxes and its perfect-dodge volume can be, for
    /// [`QueryFilter::excluding_bodies`](sapphire_physics::QueryFilter::excluding_bodies).
    #[must_use]
    pub const fn bodies_of(actor: ActorId) -> Option<(BodyId, BodyId)> {
        let (Some(first), Some(last)) = (Self::new(actor, 0), dodge_body(actor)) else {
            return None;
        };
        Some((first.body(), last))
    }

    /// Makes this hurtbox what it is this tick. `Some` puts it in the world in that shape, where its
    /// root and `local`, its transform in the root's space, say, in [`Group::Hurtbox`], which only hit
    /// queries read, marked as `faction`'s, whose own swings pass over it. `None` takes it out, so
    /// nothing can touch it.
    ///
    /// Call it for each of an actor's hurtboxes in
    /// [`CombatSet::Movement`](crate::CombatSet::Movement), after the actor's own movement, so
    /// [`CombatSet::Hits`](crate::CombatSet::Hits) reads this tick's. [`published_hurtbox`] gives
    /// `shape` from what the actor's moves published. Allocates nothing within the world's body
    /// capacity, which has to allow for these besides the capsules. A shape or pose the world refuses
    /// leaves it as it was.
    ///
    /// [`published_hurtbox`]: super::published_hurtbox
    pub fn set(
        self,
        world: &mut PhysicsWorld,
        shape: Option<Shape>,
        root: ActorTransform,
        local: PathSample,
        faction: Faction,
    ) -> Result<(), WorldError> {
        place_body(world, self.body(), shape, root, local, faction)
    }
}

/// Makes a body what it is this tick. See [`HurtboxId::set`].
fn place_body(
    world: &mut PhysicsWorld,
    id: BodyId,
    shape: Option<Shape>,
    root: ActorTransform,
    local: PathSample,
    faction: Faction,
) -> Result<(), WorldError> {
    let Some(shape) = shape else {
        world.remove_body(id);
        return Ok(());
    };
    let pose = volume_pose(root, local);
    let groups = CollisionGroups::new(Group::Hurtbox.mask() | faction.mark(), GroupMask::NONE);
    world.set_body(BodyDesc { id, shape, pose, groups })
}

/// The body an actor's perfect-dodge volume is while one's open, or `None` where a [`HurtboxId`] would
/// have no room. It lies in [`Group::Hurtbox`], so a hit sweep's own casts find it, and its ID keeps it
/// from ever being taken for a hurtbox: a touch notes a dodged swing, and lands nothing.
#[must_use]
pub const fn dodge_body(actor: ActorId) -> Option<BodyId> {
    if actor.raw() > LARGEST_ACTOR {
        return None;
    }
    Some(BodyId(HURTBOX_BIT | actor.raw() << INDEX_BITS | DODGE_INDEX))
}

/// Whose perfect-dodge volume a body is, or `None` for any other body.
#[must_use]
pub const fn dodger_of(body: BodyId) -> Option<ActorId> {
    if body.0 & HURTBOX_BIT == 0 || body.0 & INDEX_MASK != DODGE_INDEX {
        return None;
    }
    ActorId::from_raw((body.0 & !HURTBOX_BIT) >> INDEX_BITS)
}

/// Puts an actor's perfect-dodge volume in the world this tick, or with `None` takes it out, as
/// [`HurtboxId::set`] does a hurtbox. An actor past [`dodge_body`]'s reach is refused.
pub(crate) fn set_dodge_volume(
    world: &mut PhysicsWorld,
    actor: ActorId,
    volume: Option<(Shape, PathSample)>,
    root: ActorTransform,
    faction: Faction,
) -> Result<(), WorldError> {
    let Some(id) = dodge_body(actor) else {
        return Err(WorldError::InvalidBody(BodyId(actor.raw())));
    };
    let (shape, local) = volume.map_or((None, PathSample::IDENTITY), |(shape, local)| (Some(shape), local));
    place_body(world, id, shape, root, local, faction)
}

/// Takes all of an actor's hurtboxes and its perfect-dodge volume out of the world, for a despawn, and
/// returns how many there were.
pub fn remove_hurtboxes(world: &mut PhysicsWorld, actor: ActorId) -> u32 {
    let mut removed = 0;
    for index in 0..MAX_HURTBOXES {
        if let Some(id) = HurtboxId::new(actor, index) {
            removed += u32::from(world.remove_body(id.body()));
        }
    }
    if let Some(id) = dodge_body(actor) {
        removed += u32::from(world.remove_body(id));
    }
    removed
}

#[test]
fn an_overflowing_shape_change_keeps_the_old_hurtbox() {
    use sapphire_math::Vec3;

    let mut world = PhysicsWorld::new(vec![], 1).unwrap();
    let hurtbox = HurtboxId::new(ActorId::from_raw(1).unwrap(), 0).unwrap();
    let place = |world: &mut PhysicsWorld, radius, position| {
        let root = ActorTransform { position, yaw: 0.0 };
        hurtbox.set(world, Some(Shape::Sphere { radius }), root, PathSample::IDENTITY, Faction::NONE)
    };
    place(&mut world, 0.5, Vec3::ZERO).unwrap();
    let original = world.bodies().next();
    assert!(matches!(place(&mut world, f32::MAX, Vec3::X * f32::MAX), Err(WorldError::InvalidBody(_))));
    assert_eq!(world.bodies().next(), original);
    place(&mut world, 1.0, Vec3::Y).unwrap();
    assert_eq!(world.body_shape(hurtbox.body()), Some(Shape::Sphere { radius: 1.0 }));
}

#[test]
fn a_reused_hit_volume_changes_teams_only_on_a_valid_placement() {
    use sapphire_math::Vec3;
    use sapphire_physics::{Pose, QueryFilter};

    let sides = [Faction::new(1).unwrap(), Faction::new(2).unwrap()];
    let actor = ActorId::from_raw(1).unwrap();
    for dodge in [false, true] {
        let mut world = PhysicsWorld::new(vec![], 2).unwrap();
        let mut sample = |faction, position, valid| {
            let root = ActorTransform { position, yaw: 0.0 };
            let shape = Shape::Sphere { radius: 0.3 };
            let result = if dodge {
                set_dodge_volume(&mut world, actor, Some((shape, PathSample::IDENTITY)), root, faction)
            } else {
                HurtboxId::new(actor, 0).unwrap().set(
                    &mut world,
                    Some(shape),
                    root,
                    PathSample::IDENTITY,
                    faction,
                )
            };
            assert_eq!(result.is_ok(), valid);
            sides.map(|side| {
                let filter = QueryFilter::new(Group::Hurtbox.mask()).excluding_groups(side.mark());
                world.cast_shape(&shape, Pose::at(-Vec3::Z), Vec3::Z, 2.0, &filter).is_some()
            })
        };
        assert_eq!(sample(sides[0], Vec3::ZERO, true), [false, true]);
        assert_eq!(sample(sides[1], Vec3::splat(f32::NAN), false), [false, true]);
        assert_eq!(sample(sides[1], Vec3::ZERO, true), [true, false]);
    }
}
