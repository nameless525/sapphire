//! The headless simulation together with the project's arena and replay registry.
//! Consumers that need only the simulation can depend on `sapphire_simulation` directly.

pub use sapphire_simulation::*;

pub mod arena;
pub mod replay;
