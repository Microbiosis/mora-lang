//! Compile-time hygienic macro expansion over owned HIR.
//!
//! Neutral template data lives in [`crate::hir::macros`]. Pipeline and LSP own
//! orchestration; this layer only prepares and expands HIR programs.

mod expand;
mod hygiene;

pub use expand::{
    MAX_RECURSION_DEPTH, MAX_TOTAL_EXPANSIONS, expand_macros, expand_macros_with_imports,
    expand_prepared_program, prepare_macros_with_imports,
};
