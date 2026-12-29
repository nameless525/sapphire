//! Who's in this frame, where each of them stands, and how much of each is posed.
//!
//! Every pass lists everyone it has before any pass poses anyone. So a root is worked out once, for a character
//! held this frame as for one posed, and its pose, its springs and what's drawn of it can't disagree about where
//! it stands. And whatever is to join characters together finds all of them here, whichever pass they're from,
//! before the first of them moves.
//!
//! The list changes hands as the frame goes on, and each type allows what its part of the frame may do: a [`List`]
//! is added to, a [`Posing`] is read, and noted in, while poses move, and a [`Finished`](super::Finished) is only
//! read.

use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Vec3};

use super::read::Outcome;
use crate::anim_levels::AnimPace;
use crate::extract::RenderTransform;

/// One character's line in a frame's [`List`].
#[derive(Clone, Copy, Debug)]
pub struct Listed {
    pub entity: Entity,
    /// Where it stands this frame, whether or not it's posed.
    pub root: Mat4,
    /// Whether it's posed this frame, and at what level. The one place that says so: whatever is to pace characters
    /// together changes it here, before anything has acted on it.
    pub pace: AnimPace,
    /// What its frame did, once it's posed. Read from a [`Finished`](super::Finished) frame, as its pose is.
    pub(super) outcome: Outcome,
}

impl Listed {
    /// `entity` standing at `root`, holding the pose it has until its pass says more of it.
    #[must_use]
    pub fn standing(entity: Entity, root: Mat4) -> Self {
        Self { entity, root, pace: AnimPace::Hold { off_screen: false }, outcome: Outcome::default() }
    }

    /// Draws it where it stands, by its own `transform`: touched only when it moved, since extraction watches it.
    pub(crate) fn draw_at_root(&self, transform: &mut Mut<'_, RenderTransform>) {
        transform.set_if_neq(RenderTransform(self.root));
    }
}

/// What a character's springs do in one frame. Asked once for each character, as its pass is about to pose it at
/// the pace it's listed at ([`SpringView::turn`](crate::animate::SpringView::turn)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringTurn {
    /// Whether they run.
    pub(crate) run: bool,
    /// Whether they lie on the ground under its feet.
    pub(crate) floor: bool,
    /// The air they lean into: zero while they don't run.
    pub(crate) wind: Vec3,
}

impl SpringTurn {
    /// Springs that don't run, or none at all.
    pub const REST: Self = Self { run: false, floor: false, wind: Vec3::ZERO };
}

/// Everyone in a frame. Kept from one frame to the next, so listing allocates nothing once it has held them.
#[derive(Debug, Default)]
pub struct List(Vec<Listed>);

impl List {
    /// Starts a frame, or ends one: nobody's listed.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Room for `more` without the heap.
    pub(crate) fn reserve(&mut self, more: usize) {
        self.0.reserve(more);
    }

    /// Lists a character, by the pass that poses it. Nobody has two: the first stands, since a second would drop
    /// what the first said of it. A pass that only knows where a character is says so with [`Self::stand`].
    pub fn add(&mut self, listed: Listed) {
        let there = self.of(listed.entity);
        debug_assert!(there.is_none(), "listed twice, as {there:?} and as {listed:?}");
        if there.is_none() {
            self.0.push(listed);
        }
    }

    /// Says where `entity` stands, for whoever places a character that another pass may pose: its line keeps the
    /// rest of what it says, and one who has none holds the pose it has, there.
    pub fn stand(&mut self, entity: Entity, root: Mat4) {
        match self.of_mut(entity) {
            Some(listed) => listed.root = root,
            None => self.0.push(Listed::standing(entity, root)),
        }
    }

    /// Has `entity` posed at `pace` instead of the one it was listed at, for whoever paces characters together once
    /// everyone's listed. Whoever isn't listed is left out.
    pub fn set_pace(&mut self, entity: Entity, pace: AnimPace) {
        if let Some(listed) = self.of_mut(entity) {
            listed.pace = pace;
        }
    }

    /// `entity`'s line: `None` for whoever isn't in the frame.
    #[must_use]
    pub fn of(&self, entity: Entity) -> Option<&Listed> {
        self.0.iter().find(|listed| listed.entity == entity)
    }

    fn of_mut(&mut self, entity: Entity) -> Option<&mut Listed> {
        self.0.iter_mut().find(|listed| listed.entity == entity)
    }
}

/// Everyone in a frame while their poses move. Who's here and where each stands is settled: a pose is solved for a
/// place, so nobody is added or moved from now on. What posing each of them did is noted here.
#[derive(Debug)]
pub struct Posing(List);

impl Posing {
    /// Every pass has listed whom it has in `everyone`.
    pub(crate) fn new(everyone: List) -> Self {
        Self(everyone)
    }

    pub(super) fn into_list(self) -> List {
        self.0
    }

    /// `entity`'s line: `None` for whoever isn't in the frame.
    #[must_use]
    pub fn of(&self, entity: Entity) -> Option<&Listed> {
        self.0.of(entity)
    }

    /// Notes what posing `entity` did, for whoever reads the frame once it's finished.
    pub fn note(&mut self, entity: Entity, outcome: Outcome) {
        if let Some(listed) = self.0.of_mut(entity) {
            listed.outcome = outcome;
        }
    }

    /// Moves `entity` to `root`, for the one pose that ends somewhere else than it was listed: a clip whose fall
    /// was lost in the air.
    pub(crate) fn hand_back(&mut self, entity: Entity, root: Mat4) {
        if let Some(listed) = self.0.of_mut(entity) {
            listed.root = root;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    /// Nobody has two lines. A second is caught in a debug build and refused in any, and the first stands as it was.
    #[test]
    fn a_character_listed_twice_keeps_its_first_line() {
        let entity = World::new().spawn_empty().id();
        let first = Listed { pace: AnimPace::FULL, ..Listed::standing(entity, Mat4::IDENTITY) };
        let second = Listed::standing(entity, Mat4::from_translation(Vec3::X));
        let mut list = List::default();
        list.add(first);
        let caught = catch_unwind(AssertUnwindSafe(|| list.add(second))).is_err();
        assert_eq!(caught, cfg!(debug_assertions));
        let lines: Vec<_> = list.0.iter().map(|line| (line.entity, line.root, line.pace)).collect();
        assert_eq!(lines, [(entity, first.root, first.pace)]);
    }
}
