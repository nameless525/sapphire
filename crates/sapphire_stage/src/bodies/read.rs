//! What a frame made of everyone, for whoever reads a drawn pose: a hand, a foot's step, a count.
//!
//! A pose isn't what's drawn until its springs and all that joins characters are done with it, and nothing about it
//! shows whether they are. So each reader here takes a [`Finished`], and there's none while anyone's still posed.

use std::time::Duration;

use sapphire_anim::{AnimStats, GraphPlayer, SpringWork};
use sapphire_ecs::prelude::*;
use sapphire_math::Mat4;
use sapphire_ragdoll::RagdollWork;

use super::clip::ClipPlayer;
use super::finish::FinishWork;
use super::graph::GraphDriver;
use super::list::{Listed, line_of};
use crate::extract::RenderTransform;
use crate::ragdolls::count_work;

/// What one character's frame did, for the frame's statistics and for what follows its pose.
#[derive(Clone, Copy, Debug, Default)]
pub struct Outcome {
    /// Whether its source moved its pose.
    pub evaluated: bool,
    /// Whether anything did: its source, its ragdoll, or whatever came between its pose and its finish. What's held
    /// by a joint follows this.
    pub moved: bool,
    pub springs: SpringWork,
    pub spring_time: Duration,
    pub ragdoll: RagdollWork,
    pub ragdoll_time: Duration,
    /// Whether its ragdoll wrote the pose, and whether it holds it still: what a graph last sent isn't shown then.
    pub ragdoll_wrote: bool,
    pub ragdoll_holds: bool,
}

impl Outcome {
    /// Adds what finishing it did.
    pub(super) fn finished(&mut self, done: FinishWork) {
        (self.moved, self.springs, self.spring_time) = (done.moved, done.springs, done.spring_time);
    }

    /// Counts its springs and its ragdoll into `stats`.
    pub fn count_in(&self, stats: &mut AnimStats) {
        stats.count_springs(self.springs, self.spring_time);
        count_work(&self.ragdoll, stats, self.ragdoll_time);
    }
}

/// Everyone's posed and finished: what's in the world is what this frame draws. Made once a frame, by
/// [`Posed::finish`](super::Posed::finish), and gone as the next frame starts.
#[derive(Debug)]
pub struct Finished(Vec<Listed>);

impl Finished {
    pub(super) fn new(everyone: Vec<Listed>) -> Self {
        Self(everyone)
    }

    /// The lines back, for the next frame.
    pub(crate) fn lines_mut(&mut self) -> &mut Vec<Listed> {
        &mut self.0
    }

    /// Draws `entity` where it stands, for a pass whose characters are placed after everyone is posed, and says
    /// where that is.
    pub fn draw_at_root(&self, world: &mut World, entity: Entity) -> Option<Mat4> {
        let listed = line_of(&self.0, entity)?;
        if let Some(mut transform) = world.get_mut::<RenderTransform>(entity) {
            listed.draw_at_root(&mut transform);
        }
        Some(listed.root)
    }

    /// `entity`'s line: `None` for whoever wasn't in the frame.
    pub(super) fn of(&self, entity: Entity) -> Option<&Listed> {
        line_of(&self.0, entity)
    }

    /// Whether `entity` was to be posed at all, rather than to hold the pose it has.
    #[must_use]
    pub fn paced(&self, entity: Entity) -> bool {
        line_of(&self.0, entity).is_some_and(|listed| listed.pace.updates())
    }

    /// Where `entity` stands: `None` for whoever wasn't in the frame.
    #[must_use]
    pub fn root_of(&self, entity: Entity) -> Option<Mat4> {
        line_of(&self.0, entity).map(|listed| listed.root)
    }

    /// What `entity`'s frame did: nothing, for one that held its pose.
    #[must_use]
    pub fn outcome(&self, entity: Entity) -> Outcome {
        line_of(&self.0, entity).map_or_else(Outcome::default, |listed| listed.outcome)
    }

    /// What `entity`'s graph played, with the pose drawn: `None` for one with no graph.
    #[must_use]
    pub fn graph<'w>(&self, world: &'w World, entity: Entity) -> Option<&'w GraphPlayer> {
        world.get::<GraphDriver>(entity).map(|driver| &driver.player)
    }

    /// `entity`'s `joint` as drawn, in its own space: `None` before anything has posed it.
    #[must_use]
    pub fn joint(&self, world: &World, entity: Entity, joint: usize) -> Option<Mat4> {
        let (clip, graph) = (world.get::<ClipPlayer>(entity), world.get::<GraphDriver>(entity));
        clip.and_then(|clip| clip.joint(joint)).or_else(|| graph.and_then(|graph| graph.joint(joint)))
    }

    /// The same of the joint its kind holds a weapon by, for a rig that names one.
    #[must_use]
    pub fn right_hand(&self, world: &World, entity: Entity) -> Option<Mat4> {
        let (clip, graph) = (world.get::<ClipPlayer>(entity), world.get::<GraphDriver>(entity));
        clip.and_then(ClipPlayer::right_hand).or_else(|| graph.and_then(GraphDriver::right_hand))
    }
}
