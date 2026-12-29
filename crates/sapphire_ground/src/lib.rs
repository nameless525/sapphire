//! What presentation stands on, falls on, hears and sees through: [`Ground`], the scenery round a scene, and the one
//! thing in presentation that's asked about surfaces.
//!
//! A scene owns one. It changes between frames, when a scene stands somewhere else or its terrain is edited. For a
//! frame everyone reads the same one, jobs too, so a foot, the camera and a ragdoll can't disagree about where the
//! floor is, and nobody has to be told that it changed.
//!
//! # Asking
//!
//! A question says what it's for, by its [`Purpose`], and that says what it meets: a camera is stopped by what a foot
//! passes through. Nobody writes a filter of their own. [`Ground::ray`], [`Ground::sweep`], [`Ground::push_out`] and
//! [`Ground::overlap`] are physics' questions, and [`Ground::near`] hands over the shapes in a box.
//! [`Ground::floor_below`] and [`Ground::ground_over`] are the two that water asks.
//!
//! A ground with nothing in it, which is what [`Default`] gives, answers that there's nothing, and costs nothing.
//!
//! Someone who keeps an answer keeps the [`Ground::scenery_revision`] it was given at too: the answer's good while
//! that's the same.
//!
//! # Not for the simulation
//!
//! The simulation has a world of its own and never names this crate, which `cargo xtask check-layers` holds.

mod ask;
mod purpose;

pub use ask::{Met, PushOut, Touch};
pub use purpose::Purpose;
pub use sapphire_physics::{ColliderId, HeightField, Pose, RayTally, Shape, StaticView, WorldError};

use std::sync::atomic::{AtomicU64, Ordering};

use sapphire_physics::PhysicsWorld;

/// The last revision given.
static REVISIONS: AtomicU64 = AtomicU64::new(0);

/// One that nothing had yet.
fn next_revision() -> u64 {
    REVISIONS.fetch_add(1, Ordering::Relaxed) + 1
}

/// The surfaces round a scene: see the [crate docs](crate).
#[derive(Debug, Default)]
pub struct Ground {
    /// The scenery. `None` with nothing anywhere.
    world: Option<PhysicsWorld>,
    /// Which scenery: no two have the same, and no scenery at all is 0.
    revision: u64,
}

impl Ground {
    /// A ground on `place` ([`Self::stand_on`]).
    #[must_use]
    pub fn on(place: &PhysicsWorld) -> Self {
        let mut ground = Self::default();
        ground.stand_on(place);
        ground
    }

    /// Another ground with this one's scenery, which it shares.
    #[must_use]
    pub fn scenery_copy(&self) -> Self {
        Self { world: self.world.as_ref().map(PhysicsWorld::statics_copy), revision: self.revision }
    }

    /// Stands on `place`'s static colliders. Its bodies stay behind. It shares the colliders rather than copying them,
    /// and neither of the two sees what the other changes later.
    pub fn stand_on(&mut self, place: &PhysicsWorld) {
        self.revision = next_revision();
        self.world = Some(place.statics_copy());
    }

    /// Gives each static collider here the height field beside it: a terrain edited as a game runs. All of them or
    /// none, as [`PhysicsWorld::replace_height_fields`]. With none to give, nothing changed. Allocates.
    pub fn edit(&mut self, cells: Vec<(ColliderId, HeightField)>) -> Result<(), WorldError> {
        let Some(&(first, _)) = cells.first() else { return Ok(()) };
        let nobody = || WorldError::InvalidCollider { id: first, problem: "isn't held".to_owned() };
        self.world.as_mut().ok_or_else(nobody)?.replace_height_fields(cells)?;
        self.revision = next_revision();
        Ok(())
    }

    /// The scenery's colliders in ID order, for a view that draws them and for whoever names one to [`Self::edit`].
    pub fn scenery(&self) -> impl Iterator<Item = StaticView<'_>> {
        self.world.iter().flat_map(PhysicsWorld::statics)
    }

    /// Whether there's any scenery here.
    pub fn has_scenery(&self) -> bool {
        self.world.as_ref().is_some_and(|world| world.static_count() > 0)
    }

    /// Which scenery this is, by a number: another once the scenery changes, and no other ground's unless that has the
    /// same scenery ([`Self::scenery_copy`]). An empty ground's is 0.
    pub fn scenery_revision(&self) -> u64 {
        self.revision
    }
}
