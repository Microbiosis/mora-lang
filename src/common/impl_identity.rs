//! Neutral identity rules for impl declarations.
//!
//! Coherence keys are consumed by type checking, module import projection, and
//! MIR lowering. Keeping the rules here lets every consumer derive the same
//! identity without depending on the type checker.

use crate::common::types::{GenericParamKind, Type, TypeHint};

/// Binder order used by alpha-equivalence. `param_kinds` is the declaration
/// order when present; the split vectors are the fallback for older HIR.
pub(crate) fn impl_binders(
    type_params: &[String],
    const_params: &[String],
    param_kinds: &[(String, GenericParamKind)],
) -> Vec<String> {
    if param_kinds.is_empty() {
        type_params
            .iter()
            .chain(const_params)
            .cloned()
            .collect::<Vec<_>>()
    } else {
        param_kinds.iter().map(|(name, _)| name.clone()).collect()
    }
}

/// Build the coherence identity of an impl, including generic arguments.
/// Rigid variables are renamed by declared binder position, not source spelling.
pub(crate) fn impl_key(
    trait_name: &str,
    target_type: &str,
    trait_generics: &[TypeHint],
    target_generics: &[TypeHint],
    binders: &[String],
) -> String {
    let trait_args = trait_generics
        .iter()
        .map(|hint| canonical_type_name(hint.to_type(), binders))
        .collect::<Vec<_>>()
        .join(",");
    let target_args = target_generics
        .iter()
        .map(|hint| canonical_type_name(hint.to_type(), binders))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{}<{}>::{}<{}>",
        trait_name.to_ascii_lowercase(),
        trait_args.to_ascii_lowercase(),
        target_type.to_ascii_lowercase(),
        target_args.to_ascii_lowercase(),
    )
    .to_ascii_lowercase()
}

fn canonical_type_name(ty: &Type, binders: &[String]) -> String {
    let mut rendered = ty.name();
    for (index, binder) in binders.iter().enumerate() {
        rendered = replace_rigid_name(&rendered, binder, &format!("'$binder{index}"));
    }
    rendered
}

fn replace_rigid_name(rendered: &str, binder: &str, replacement: &str) -> String {
    let needle = format!("'{binder}");
    let mut out = String::new();
    let mut rest = rendered;
    while let Some(position) = rest.find(&needle) {
        let after = &rest[position + needle.len()..];
        out.push_str(&rest[..position]);
        if after
            .chars()
            .next()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
        {
            out.push_str(&rest[..position + needle.len()]);
        } else {
            out.push_str(replacement);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}
