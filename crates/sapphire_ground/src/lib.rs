//! What presentation stands on, falls on, hears and sees through: [`Ground`], the scenery round a scene with the props
//! that lie about in it, and the one thing in presentation that's asked about surfaces.
//!
//! A scene owns one. It changes between frames, when a scene stands somewhere else or its terrain is edited, and at the
//! start of a frame, when the props are placed where they're drawn. For the rest of the frame everyone reads the same
//! one, jobs too, so a foot, the camera and a ragdoll can't disagree about where the floor is, and nobody has to be
//! told that it changed.
//!
//! # Asking
//!
//! A question says what it's for, by its [`Purpose`], and that says what it meets: a camera is stopped by what a foot
//! passes through. Nobody writes a filter of their own. [`Ground::ray`], [`Ground::sweep`], [`Ground::push_out`] and
//! [`Ground::overlap`] are physics' questions, and [`Ground::near`] hands over the shapes in a box.
//! [`Ground::floor_below`] and [`Ground::ground_over`] are the two that water asks. [`Touch`] says what was touched,
//! whose it is and how fast that point of it moves, so a foot can ride on what it stands on.
//!
//! A ground with nothing in it, which is what [`Default`] gives, answers that there's nothing, and costs nothing.
//!
//! # Has it changed?
//!
//! Someone who keeps an answer keeps a [`Seen`] with it, and asks [`Ground::moved_since`]. While nothing moves that's
//! one compare of two numbers. It's right however long ago they looked, so nobody has to ask every frame:
//!
//! - It's true if the scenery changed, or a prop moved, turned, changed its shape, came or went, and that prop was in
//!   the box when they looked or is in it now.
//! - **It misses a prop that came into the box after they looked and has left again by the time they ask.** Where a
//!   prop was between two looks isn't kept. So someone whom a passing prop must wake, a ragdoll asleep on the floor
//!   say, asks every frame, and then misses only one that crosses the whole box within a frame. A box with room to
//!   spare makes that a fast prop.
//!
//! A prop put where it lay hasn't moved, and [`Placing::put`] says how near that is.
//!
//! # Props
//!
//! [`Ground::place_props`] takes where every prop is drawn this frame. Whoever isn't placed has gone. Up to
//! [`GROUND_SLOTS`] are bodies in the same physics world as the scenery, so one question answers for both. The first prop
//! ever placed takes the room for all of them, and nothing here allocates after that but a change of the scenery. With
//! no prop there's no room taken, and placing nobody does nothing at all. [`Ground::props_refused`] counts those that
//! weren't placed. Past the room it's whoever is put last, however near or heavy.
//!
//! **What a question costs.** Each first tests its bounds against the props' own, which lie in one flat array, and asks
//! for the scenery alone if they miss. So it costs at most one test of a box against a box for each slot. A ray costs
//! one more test for each prop whose bounds it meets, and a sweep, a push or an overlap that meets any goes through the
//! bodies again, for up to as many more tests of a box, and a test of the shape itself for each that it meets. A purpose
//! that takes no props tests none.
//!
//! # Not for the simulation
//!
//! The simulation has a world of its own and never names this crate outside its tests, which `cargo xtask check-layers`
//! holds: props lie here where they're drawn, between two steps, and two machines draw at different times. Nor does a
//! solver, which is handed what it needs of the ground by whoever runs it.

mod ask;
mod props;
mod purpose;

pub use sapphire_colliders::GROUND_SLOTS;

pub use ask::{Met, Near, PushOut, Touch, Whose};
pub use props::{GroundProp, Placing, PropNumber, PropRefused, Seen, Weight};
pub use purpose::Purpose;
pub use sapphire_physics::{ColliderId, HeightField, Pose, RayTally, Shape, StaticView, WorldError};

use std::sync::atomic::{AtomicU64, Ordering};

use sapphire_physics::PhysicsWorld;

use props::Props;

/// The last revision given.
static REVISIONS: AtomicU64 = AtomicU64::new(0);

/// One that nothing had yet, past all that anything had.
fn next_revision() -> u64 {
    REVISIONS.fetch_add(1, Ordering::Relaxed) + 1
}

/// The surfaces round a scene: see the [crate docs](crate).
#[derive(Debug, Default)]
pub struct Ground {
    /// The scenery, and the props as bodies in it. `None` with nothing anywhere.
    world: Option<PhysicsWorld>,
    /// From the first prop on.
    props: Option<Box<Props>>,
    /// Another once anything changes.
    revision: u64,
    /// What [`Self::revision`] became when the scenery last changed, so it names the scenery: no two have the same, and
    /// no scenery at all is 0.
    scenery_at: u64,
    /// How many the last [`Self::place_props`] refused.
    props_refused: u32,
}

impl Ground {
    /// A ground on `place` ([`Self::stand_on`]).
    #[must_use]
    pub fn on(place: &PhysicsWorld) -> Self {
        let mut ground = Self::default();
        ground.stand_on(place);
        ground
    }

    /// Another ground with this one's scenery, which it shares, and none of its props.
    #[must_use]
    pub fn scenery_copy(&self) -> Self {
        Self {
            world: self.world.as_ref().map(PhysicsWorld::statics_copy),
            props: None,
            revision: self.scenery_at,
            scenery_at: self.scenery_at,
            props_refused: 0,
        }
    }

    /// Stands on `place`'s static colliders. Its bodies stay behind. It shares the colliders rather than copying them,
    /// and neither of the two sees what the other changes later. The props go, until they're placed again.
    pub fn stand_on(&mut self, place: &PhysicsWorld) {
        self.scenery_changed();
        let room = if self.props.is_some() { GROUND_SLOTS } else { 0 };
        self.world = Some(place.statics_with_room(room));
        if let Some(props) = &mut self.props {
            props.clear(self.revision);
        }
    }

    /// Gives each static collider here the height field beside it: a terrain edited as a game runs. All of them or
    /// none, as [`PhysicsWorld::replace_height_fields`]. With none to give, nothing changed. Allocates.
    pub fn edit(&mut self, cells: Vec<(ColliderId, HeightField)>) -> Result<(), WorldError> {
        let Some(&(first, _)) = cells.first() else { return Ok(()) };
        let nobody = || WorldError::InvalidCollider { id: first, problem: "isn't held".to_owned() };
        self.world.as_mut().ok_or_else(nobody)?.replace_height_fields(cells)?;
        self.scenery_changed();
        Ok(())
    }

    fn scenery_changed(&mut self) {
        self.revision = next_revision();
        self.scenery_at = self.revision;
    }

    /// The scenery's colliders in ID order, for a view that draws them and for whoever names one to [`Self::edit`].
    pub fn scenery(&self) -> impl Iterator<Item = StaticView<'_>> {
        self.world.iter().flat_map(PhysicsWorld::statics)
    }

    /// Whether there's any scenery here. Props are none.
    pub fn has_scenery(&self) -> bool {
        self.world.as_ref().is_some_and(|world| world.static_count() > 0)
    }

    /// Which scenery this is, by a number: another once the scenery changes, whatever props do, and no other ground's
    /// unless that has the same scenery ([`Self::scenery_copy`]). Without any it's 0. For whoever takes no props and
    /// keeps many answers: anyone else keeps a [`Seen`].
    pub fn scenery_revision(&self) -> u64 {
        self.scenery_at
    }
}
