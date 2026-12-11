//! Effect-row domain rules shared by inference, imports, and the bidirectional core.

use std::collections::BTreeSet;

use crate::common::types::EffectRow;
use crate::hir::{HirProgram, HirStmtKind};

/// Union two rows as unordered label sets while retaining a single open tail.
///
/// Mora's wire representation has one row tail. A single tail is therefore
/// preserved exactly; two unrelated open tails collapse to a fresh open row
/// rather than pretending either original variable captures the other.
pub(crate) fn union(left: &EffectRow, right: &EffectRow) -> EffectRow {
    let mut labels = Vec::new();
    for label in left.labels().into_iter().chain(right.labels()) {
        if !labels.iter().any(|existing| existing == label) {
            labels.push(label.to_string());
        }
    }
    let tail = row_tail(left)
        .into_iter()
        .chain(row_tail(right))
        .collect::<BTreeSet<_>>();
    let tail = match tail.len() {
        0 => EffectRow::Empty,
        1 => EffectRow::Var(tail.into_iter().next().expect("one tail")),
        _ => EffectRow::Var("rho".to_string()),
    };
    labels
        .into_iter()
        .rev()
        .fold(tail, |rest, label| EffectRow::Cons(label, Box::new(rest)))
}

/// Compute the residual row after a handler absorbs `handled` labels.
pub(crate) fn residual(row: &EffectRow, handled: &BTreeSet<String>) -> EffectRow {
    let labels = row
        .labels()
        .into_iter()
        .filter(|label| !handled.contains(*label))
        .map(str::to_string)
        .collect::<Vec<_>>();
    let tail = row_tail(row).map_or(EffectRow::Empty, EffectRow::Var);
    labels
        .into_iter()
        .rev()
        .fold(tail, |rest, label| EffectRow::Cons(label, Box::new(rest)))
}

/// A closed annotation is the declared contract; an open annotation is refined
/// by the body's inferred row.
pub(crate) fn effective_row(annotation: Option<&EffectRow>, body: &EffectRow) -> EffectRow {
    match annotation {
        Some(declaration) if !is_open(declaration) => declaration.clone(),
        Some(declaration) => union(declaration, body),
        None => body.clone(),
    }
}

/// Labels performed by `body` but not permitted by a closed annotation.
pub(crate) fn forbidden_labels(annotation: &EffectRow, body: &EffectRow) -> Vec<String> {
    if is_open(annotation) {
        return Vec::new();
    }
    let allowed = annotation.labels();
    body.labels()
        .into_iter()
        .filter(|label| !allowed.contains(label))
        .map(str::to_string)
        .collect()
}

/// Collect module-level type and effect declaration names.
pub(crate) fn program_type_and_effect_names(program: &HirProgram) -> (Vec<String>, Vec<String>) {
    let mut type_names = Vec::new();
    let mut effect_names = Vec::new();
    for stmt in &program.stmts {
        let decl = match &stmt.kind {
            HirStmtKind::Export { decl, .. } => decl.as_ref(),
            _ => stmt,
        };
        match &decl.kind {
            HirStmtKind::StructDef { name, .. }
            | HirStmtKind::EnumDef { name, .. }
            | HirStmtKind::TypeAlias { name, .. }
            | HirStmtKind::TraitDef { name, .. } => type_names.push(name.clone()),
            HirStmtKind::EffectSig { name, .. } => effect_names.push(name.clone()),
            _ => {}
        }
    }
    (type_names, effect_names)
}

/// Whether two exported declaration kinds occupy mutually exclusive namespaces.
pub(crate) fn declaration_kinds_collide(left: &str, right: &str) -> bool {
    matches!(
        (left, right),
        ("effect", "struct" | "enum" | "type_alias" | "trait")
            | ("struct" | "enum" | "type_alias" | "trait", "effect")
    )
}

/// Return type/effect namespace collisions in deterministic order.
pub(crate) fn name_collisions<'a>(
    type_names: impl IntoIterator<Item = &'a str>,
    effect_names: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let types = type_names.into_iter().collect::<BTreeSet<_>>();
    effect_names
        .into_iter()
        .filter(|name| types.contains(name))
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Collisions visible to a module, excluding conflicts wholly inside its imports.
pub(crate) fn visible_name_collisions(
    local_types: &[String],
    local_effects: &[String],
    imported_types: &[String],
    imported_effects: &[String],
) -> Vec<String> {
    let mut collisions = BTreeSet::new();
    collisions.extend(name_collisions(
        local_types.iter().map(String::as_str),
        local_effects.iter().map(String::as_str),
    ));
    collisions.extend(name_collisions(
        local_types.iter().map(String::as_str),
        imported_effects.iter().map(String::as_str),
    ));
    collisions.extend(name_collisions(
        imported_types.iter().map(String::as_str),
        local_effects.iter().map(String::as_str),
    ));
    collisions.into_iter().collect()
}

/// Canonicalize duplicate labels without changing their first-seen order.
pub(crate) fn normalize(row: &EffectRow) -> EffectRow {
    union(row, &EffectRow::Empty)
}

pub(crate) fn is_open(row: &EffectRow) -> bool {
    match row {
        EffectRow::Empty => false,
        EffectRow::Var(_) => true,
        EffectRow::Cons(_, tail) => is_open(tail),
    }
}

fn row_tail(row: &EffectRow) -> Option<String> {
    match row {
        EffectRow::Empty => None,
        EffectRow::Var(name) => Some(name.clone()),
        EffectRow::Cons(_, tail) => row_tail(tail),
    }
}
