//! Compile-time macro expansion over owned HIR.

pub mod expand;
pub mod hygiene;
pub mod template;

pub use expand::{MAX_RECURSION_DEPTH, expand_macros};
