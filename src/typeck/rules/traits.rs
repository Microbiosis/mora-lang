//! Trait coherence and receiver-sensitive method-resolution rules.

use std::collections::BTreeMap;

use crate::common::Span;
use crate::common::method_dispatch::{TraitMethodDispatch, target_key_matches};
use crate::common::types::TypeHint;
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

/// Build the coherence identity of an impl, including generic arguments.
pub(crate) fn impl_key(
    trait_name: &str,
    target_type: &str,
    trait_generics: &[TypeHint],
    target_generics: &[TypeHint],
) -> String {
    let trait_args = trait_generics
        .iter()
        .map(|hint| hint.to_type().name())
        .collect::<Vec<_>>()
        .join(",");
    let target_args = target_generics
        .iter()
        .map(|hint| hint.to_type().name())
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
            trait_name: Some(trait_name),
            trait_generics,
            target_type,
            target_generics,
            ..
        } = &decl.kind
        {
            records.push(ImplRecord {
                key: impl_key(trait_name, target_type, trait_generics, target_generics),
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
