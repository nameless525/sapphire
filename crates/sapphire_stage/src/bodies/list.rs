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

use std::sync::Arc;

use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_math::{Mat4, Vec3};

use super::joined::Joins;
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
    /// Its own clock's time this frame, in ticks, whether or not it's posed. None for whoever plays on no clock.
    pub ticks: Option<f64>,
    /// Whether a ragdoll has it or is to have it from this frame on. Then nobody else moves it.
    pub falls: bool,
    /// Whether it lies where it fell, and keeps that pose whatever its pace: so nobody else can go by that.
    pub lies: bool,
    /// Whether its pass has stood it somewhere else at once, or started it afresh. Its graph hears of that with its next
    /// pose, but whoever it's joined with can't wait for that.
    pub cut: bool,
    /// What its frame did, once it's posed. Read from a [`Finished`](super::Finished) frame, as its pose is.
    pub(super) outcome: Outcome,
}

impl Listed {
    /// `entity` standing at `root`, holding the pose it has until its pass says more of it.
    #[must_use]
    pub fn standing(entity: Entity, root: Mat4) -> Self {
        let pace = AnimPace::Hold { off_screen: false };
        Self {
            entity,
            root,
            pace,
            ticks: None,
            falls: false,
            lies: false,
            cut: false,
            outcome: Outcome::default(),
        }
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

/// Everyone in a frame, and the ground they're on. The lines' room is kept from one frame to the next, so listing
/// allocates nothing once it has held them.
#[derive(Debug, Default)]
pub struct List {
    lines: Vec<Listed>,
    /// The scene's own, shared for as long as anyone's listed or posed: it can't change under them.
    ground: Arc<Ground>,
    world_ticks: Option<f64>,
}

impl List {
    /// Starts a frame on `ground` with nobody listed, in the room `lines` has.
    pub(crate) fn new(mut lines: Vec<Listed>, ground: Arc<Ground>) -> Self {
        lines.clear();
        Self { lines, ground, world_ticks: None }
    }

    /// Everyone's lines, once they're posed: the ground is the scene's alone again.
    pub(super) fn into_lines(self) -> Vec<Listed> {
        self.lines
    }

    /// Everyone's lines to change, and the ground they're on.
    pub(super) fn parts(&mut self) -> (&mut [Listed], &Ground) {
        (&mut self.lines, &self.ground)
    }

    /// The ground everyone in the frame is on.
    #[must_use]
    pub fn ground(&self) -> &Ground {
        &self.ground
    }

    /// Says what the world's clock presents this frame, in ticks, as each line has its character's own: what goes on where
    /// everybody's stands still goes by it.
    pub fn set_world_ticks(&mut self, ticks: f64) {
        self.world_ticks = Some(ticks);
    }

    /// The world's time this frame. None if nobody said it, and then none goes by.
    pub(super) fn world_ticks(&self) -> Option<f64> {
        self.world_ticks
    }

    /// Lists a character, by the pass that poses it. Nobody has two: the first stands, since a second would drop
    /// what the first said of it. A pass that only knows where a character is says so with [`Self::stand`].
    pub fn add(&mut self, listed: Listed) {
        let there = self.of(listed.entity);
        debug_assert!(there.is_none(), "listed twice, as {there:?} and as {listed:?}");
        if there.is_none() {
            self.lines.push(listed);
        }
    }

    /// Says where `entity` stands, for whoever places a character that another pass may pose: its line keeps the
    /// rest of what it says, and one who has none holds the pose it has, there.
    pub fn stand(&mut self, entity: Entity, root: Mat4) {
        match self.of_mut(entity) {
            Some(listed) => listed.root = root,
            None => self.lines.push(Listed::standing(entity, root)),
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
        line_of(&self.lines, entity)
    }

    fn of_mut(&mut self, entity: Entity) -> Option<&mut Listed> {
        line_of_mut(&mut self.lines, entity)
    }
}

/// `entity`'s line in `lines`, to change.
pub(super) fn line_of_mut(lines: &mut [Listed], entity: Entity) -> Option<&mut Listed> {
    lines.iter_mut().find(|listed| listed.entity == entity)
}

/// `entity`'s line in `lines`.
pub(super) fn line_of(lines: &[Listed], entity: Entity) -> Option<&Listed> {
    lines.iter().find(|listed| listed.entity == entity)
}

/// Everyone in a frame while their poses move. Who's here and where each stands is settled: a pose is solved for a
/// place, so nobody is added or moved from now on. What posing each of them did is noted here.
pub struct Posing {
    list: List,
    /// The groups, while the frame has them: nobody joins or leaves one from here until everyone's finished.
    joins: Option<Box<Joins>>,
}

impl Posing {
    /// Every pass has listed whom it has in `everyone`, so who's joined with whom this frame is settled.
    pub(crate) fn new(mut everyone: List, mut joins: Option<Box<Joins>>, world: &mut World) -> Self {
        if let Some(joins) = &mut joins {
            joins.settle(world, &mut everyone);
        }
        Self { list: everyone, joins }
    }

    pub(super) fn into_parts(self) -> (List, Option<Box<Joins>>) {
        (self.list, self.joins)
    }

    /// `entity`'s line: `None` for whoever isn't in the frame.
    #[must_use]
    pub fn of(&self, entity: Entity) -> Option<&Listed> {
        self.list.of(entity)
    }

    /// The ground everyone in the frame is on, whichever job asks.
    #[must_use]
    pub fn ground(&self) -> &Ground {
        self.list.ground()
    }

    /// Notes what posing `entity` did, for whoever reads the frame once it's finished.
    pub fn note(&mut self, entity: Entity, outcome: Outcome) {
        if let Some(listed) = self.list.of_mut(entity) {
            listed.outcome = outcome;
        }
    }

    /// Moves `entity` to `root`, for the one pose that ends somewhere else than it was listed: a clip whose fall
    /// was lost in the air.
    pub(crate) fn hand_back(&mut self, entity: Entity, root: Mat4) {
        if let Some(listed) = self.list.of_mut(entity) {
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
        let lines: Vec<_> = list.lines.iter().map(|line| (line.entity, line.root, line.pace)).collect();
        assert_eq!(lines, [(entity, first.root, first.pace)]);
    }
}
