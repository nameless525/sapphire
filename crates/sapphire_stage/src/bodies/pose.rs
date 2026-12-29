//! What moves a character's joints: one module a source. The [module above](super) says why in this order.

mod clip;
mod graph;
mod solved;
mod stand;

pub(crate) use clip::ClipEvaluation;
pub use graph::GraphEvaluation;
pub use solved::FixedBodyRenderer;
pub(crate) use stand::StandFrame;
