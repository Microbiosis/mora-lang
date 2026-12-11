//! Trait coherence and receiver-sensitive method-resolution rules.

use std::collections::BTreeMap;

use crate::common::Span;
use crate::common::method_dispatch::{TraitMethodDispatch, target_key_matches};
use crate::common::types::{GenericParamKind, Type, TypeHint};
use crate::hir::walk::{HirChildRef, children_of_stmt};
use crate::hir::{HirProgram, HirStmt, HirStmtKind};

/// One impl declaration as seen by the coherence checker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplRecord {
    pub key: String,
    pub trait_name: String,
    pub target_type: String,
    /// Module path for imports, or a source position for local declarations.
    pub origin: String,
    /// Source position when the record belongs to the current compilation unit.
    pub span: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateImpl {
    pub first: ImplRecord,
    pub second: ImplRecord,
}

/// Identity of one exported impl method. The plain trait/target/method tuple is
/// insufficient because distinct generic instantiations may share all three.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImplMethodKey {
    pub trait_name: String,
    pub target_type: String,
    pub method: String,
    pub impl_key: String,
}

/// Binder order used by alpha-equivalence. `param_kinds` is the declaration
/// order when present; the split vectors are the fallback for older HIR.
pub(crate) fn impl_binders(
    type_params: &[String],
    const_params: &[String],
    param_kinds: &[(String, GenericParamKind)],
) -> Vec<String> {
    let mut binders = if param_kinds.is_empty() {
        type_params
            .iter()
            .chain(const_params)
            .cloned()
            .collect::<Vec<_>>()
    } else {
        param_kinds.iter().map(|(name, _)| name.clone()).collect()
    };
    binders.sort();
    binders.dedup();
    binders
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

/// Stable identity for a local impl declaration.
pub(crate) fn local_origin(stmt: &HirStmt) -> String {
    let decl = match &stmt.kind {
        HirStmtKind::Export { decl, .. } => decl.as_ref(),
        _ => stmt,
    };
    format!("<local>:{}:{}", decl.span.span.line, decl.span.span.column)
}

/// Collect local trait impls without treating inherent impls as coherence pairs.
pub(crate) fn local_impl_records(program: &HirProgram) -> Vec<ImplRecord> {
    let mut records = Vec::new();
    let mut stack = program.stmts.iter().rev().collect::<Vec<_>>();
    let mut children = Vec::new();
    while let Some(stmt) = stack.pop() {
        let decl = match &stmt.kind {
            HirStmtKind::Export { decl, .. } => decl.as_ref(),
            _ => stmt,
        };
        if let HirStmtKind::ImplDef {
            type_params,
            const_params,
            param_kinds,
            trait_name: Some(trait_name),
            trait_generics,
            target_type,
            target_generics,
            ..
        } = &decl.kind
        {
            let binders = impl_binders(type_params, const_params, param_kinds);
            records.push(ImplRecord {
                key: impl_key(
                    trait_name,
                    target_type,
                    trait_generics,
                    target_generics,
                    &binders,
                ),
                trait_name: trait_name.clone(),
                target_type: target_type.clone(),
                origin: local_origin(stmt),
                span: Some(decl.span.span),
            });
        }
        if matches!(stmt.kind, HirStmtKind::Export { .. }) {
            continue;
        }
        children.clear();
        children_of_stmt(stmt, &mut children);
        for child in children.drain(..).rev() {
            if let HirChildRef::Stmt(child) = child {
                stack.push(child);
            }
        }
    }
    records
}

/// Find duplicate coherence identities deterministically.
///
/// Repeated projections of the same module through a diamond import share an
/// origin and are deduplicated. Distinct declarations remain visible even when
/// they occur in the same module.
pub(crate) fn duplicate_impls(records: impl IntoIterator<Item = ImplRecord>) -> Vec<DuplicateImpl> {
    let mut by_key: BTreeMap<String, BTreeMap<String, ImplRecord>> = BTreeMap::new();
    for record in records {
        by_key
            .entry(record.key.clone())
            .or_default()
            .entry(record.origin.clone())
            .or_insert(record);
    }
    let mut duplicates = Vec::new();
    for (_, origins) in by_key {
        let mut records = origins.values().cloned().collect::<Vec<_>>();
        records.sort_by(|left, right| left.origin.cmp(&right.origin));
        if records.len() < 2 {
            continue;
        }
        let first = records.remove(0);
        for second in records {
            duplicates.push(DuplicateImpl {
                first: first.clone(),
                second,
            });
        }
    }
    duplicates
}

/// Resolve user-trait methods according to the receiver surface.
///
/// Static trait contracts select the most-derived declaration first. Concrete
/// receivers consider all visible impl exports, with explicit methods before
/// defaults. The shared neutral dispatcher supplies deterministic ordering and
/// ambiguity handling; this owner chooses the applicable receiver semantics.
pub(crate) fn resolve_trait_method<T>(
    static_trait: Option<&str>,
    receiver_key: Option<&str>,
    impl_pairs: &[(String, String)],
    mut parents: impl FnMut(&str) -> Vec<String>,
    mut declares: impl FnMut(&str) -> bool,
    mut explicit: impl FnMut(&str) -> Option<T>,
    mut default: impl FnMut(&str) -> Option<T>,
) -> TraitMethodDispatch<T> {
    let roots = if let Some(trait_name) = static_trait {
        vec![trait_name.to_string()]
    } else {
        let mut roots = impl_pairs
            .iter()
            .filter(|(_, target)| {
                receiver_key.is_some_and(|actual| target_key_matches(target, actual))
            })
            .map(|(trait_name, _)| trait_name.clone())
            .collect::<Vec<_>>();
        roots.sort();
        roots.dedup();
        roots
    };
    if static_trait.is_some() {
        crate::common::method_dispatch::resolve_trait_object_method(
            &roots,
            &mut parents,
            &mut declares,
            &mut explicit,
            &mut default,
        )
    } else {
        crate::common::method_dispatch::resolve_trait_method(
            &roots,
            &mut parents,
            &mut explicit,
            &mut default,
        )
    }
}
