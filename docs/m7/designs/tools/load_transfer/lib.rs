#![forbid(unsafe_code)]
//! M7 contact mechanics control. All runtime state has fixed capacity.
//! Compile this crate separately to audit symbols without the I/O harness.
pub mod certify;
pub mod dynamics;
pub mod episode;
pub mod grip_limit;
pub mod math;
pub mod scene;
pub mod search;
#[cfg(test)]
mod tests;
