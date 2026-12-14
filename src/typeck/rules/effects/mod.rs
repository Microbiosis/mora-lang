//! Effect-row domain rules, receiver environment resolution, and fixed-point analysis.
//!
//! Shared single owner for row algebra, namespace collision rules, receiver
//! type projection, ambient effect rules, and whole-program effect-row
//! fixed-point inference.

mod fixed_point;
mod receiver;
mod row;

pub(crate) use fixed_point::{
    EffectAnalysis, EffectImplMethod, RowTables, check_body_row_against_annotation,
    collect_effect_defs, effect_row_of_body, effect_row_only, precompute_fn_effect_rows,
    top_level_decl, walk_stmts,
};
pub(crate) use receiver::{
    EffectReceiverTables, ambient_method_row, builtin_call_ambient_row, closure_receiver_types,
    collect_effect_receiver_tables, collect_nominal_names, let_binding_type,
    module_method_ambient_row, tracked_receiver_key,
};
pub(crate) use row::{
    declaration_kinds_collide, effective_row, forbidden_labels, is_open, label_row,
    name_collisions, normalize, program_type_and_effect_names, replace_arrow_effect_rows,
    residual, union, union_effect_rows, visible_name_collisions,
};
