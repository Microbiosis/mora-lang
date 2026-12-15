//! Effect-row domain rules, receiver environment resolution, and fixed-point analysis.
//!
//! Shared single owner for row algebra, namespace collision rules, receiver
//! type projection, ambient effect rules, and whole-program effect-row
//! fixed-point inference.

mod fixed_point;
mod receiver;
mod row;

pub(crate) use fixed_point::{
    EffectImplMethod, RowTables, collect_effect_defs, effect_row_only, precompute_fn_effect_rows,
    top_level_decl, walk_stmts,
};
pub(crate) use receiver::{
    EffectReceiverTables, closure_receiver_types, collect_effect_receiver_tables,
    collect_nominal_names, let_binding_type,
};
pub(crate) use row::{
    declaration_kinds_collide, name_collisions, normalize, program_type_and_effect_names,
    replace_arrow_effect_rows, visible_name_collisions,
};
