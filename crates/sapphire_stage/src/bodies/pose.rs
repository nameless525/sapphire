//! What moves a character's joints: one module a source. The [module above](super) says why in this order.

use sapphire_ecs::prelude::*;

use super::joined::Joins;
use super::list::Posing;
use super::read::Finished;

mod clip;
mod graph;
mod solved;
mod stand;

pub(crate) use clip::ClipEvaluation;
pub use graph::GraphEvaluation;
pub use solved::FixedBodyRenderer;
pub(crate) use stand::StandFrame;

/// Everyone listed is posed. The one thing a frame can be finished from, so nobody's pose is read between the first
/// pose and the last.
#[must_use = "a posed frame is drawn once it's finished"]
pub(crate) struct Posed(Posing);

impl Posed {
    /// Every pass has posed whom it listed.
    pub(crate) fn everyone(everyone: Posing) -> Self {
        Self(everyone)
    }

    /// Solves whoever is joined together and finishes them (the [module above](super) says why only then), on jobs if
    /// they're on. Then it hands the frame to its readers, and the groups back.
    pub(crate) fn finish(self, world: &mut World, jobs: bool) -> (Finished, Option<Box<Joins>>) {
        let (mut list, mut joins) = self.0.into_parts();
        if let Some(joins) = &mut joins {
            let (lines, ground) = list.parts();
            joins.finish(world, lines, ground, jobs);
        }
        (Finished::new(list.into_lines()), joins)
    }
}
