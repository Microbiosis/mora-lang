//! Neutral owned-HIR macro template data.
//!
//! Expansion and hygiene algorithms live in `crate::r#macro`; this module only
//! owns the data that type checking, module graphs, pipeline, and LSP exchange.

mod template;

pub(crate) use template::collect_templates;
pub use template::{MacroEnvironment, MacroTemplate, MacroTemplateMap};

/// A deconflicted program and the macro environments prepared for it.
pub struct MacroPreparation {
    pub program: crate::hir::HirProgram,
    pub local_templates: MacroTemplateMap,
    pub templates: MacroTemplateMap,
}
