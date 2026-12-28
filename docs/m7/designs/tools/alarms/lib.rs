#![no_std]
#![forbid(unsafe_code)]

//! D24 private projections for groups with distinct opening bars.
//! See README.md for the caller's cut, admission and replay obligations.
extern crate life_time;

mod group;
pub use group::*;
mod index;
pub use index::*;
