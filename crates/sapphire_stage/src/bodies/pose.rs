//! What moves a character's joints: one module a source. The [module above](super) says why in this order.

use sapphire_ecs::prelude::*;

use super::list::{List, Posing};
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
#[derive(Debug)]
#[must_use = "a posed frame is drawn once it's finished"]
pub(crate) struct Posed(List);

impl Posed {
    /// Every pass has posed whom it listed.
    pub(crate) fn everyone(everyone: Posing) -> Self {
        Self(everyone.into_list())
    }

    /// Finishes whoever's own pose didn't (the [module above](super) says who that will be), then hands the frame
    /// to its readers.
    pub(crate) fn finish(self, _world: &mut World) -> Finished {
        Finished::new(self.0.into_lines())
    }
}
