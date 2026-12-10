//! Compile-time macro expansion over owned HIR.

pub mod expand;
pub mod hygiene;
pub mod template;

pub(crate) use expand::expand_macros_with_imports;
pub use expand::{MAX_RECURSION_DEPTH, MAX_TOTAL_EXPANSIONS, expand_macros};
