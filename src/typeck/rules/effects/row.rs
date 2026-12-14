//! Pure effect-row algebra, canonicalization, and type/effect namespace checks.

use std::collections::{BTreeSet, HashMap};

use crate::common::types::{EffectRow, Type};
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
    let mut tail = BTreeSet::new();
    for candidate in row_tail(left).into_iter().chain(row_tail(right)) {
        expand_open_tail(&candidate, &mut tail);
    }
    let tail = match tail.len() {
        0 => EffectRow::Empty,
        1 => EffectRow::Var(tail.into_iter().next().expect("one tail")),
        _ => EffectRow::Var(fresh_open_tail(&tail)),
    };
    labels
        .into_iter()
        .rev()
        .fold(tail, |rest, label| EffectRow::Cons(label, Box::new(rest)))
}

/// Alias for [`union`] used across effect fixed-point and checker paths.
pub(crate) fn union_effect_rows(left: &EffectRow, right: &EffectRow) -> EffectRow {
    union(left, right)
}

/// Construct a singleton effect row containing a single label.
pub(crate) fn label_row(label: &str) -> EffectRow {
    let mut row = EffectRow::Empty;
    row.extend(label);
    row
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
/// by the body's inferred row. ADR §7 defines omission as explicit `pure`.
pub(crate) fn effective_row(annotation: Option<&EffectRow>, body: &EffectRow) -> EffectRow {
    match annotation {
        Some(declaration) if !is_open(declaration) => declaration.clone(),
        Some(declaration) => union(declaration, body),
        None => EffectRow::Empty,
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
            HirStmtKind::Public { decl, .. } => decl.as_ref(),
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

/// Merge an effect row into a table entry by unioning with any existing row.
pub(super) fn merge_row_into<K: std::hash::Hash + Eq>(
    table: &mut HashMap<K, EffectRow>,
    key: K,
    row: EffectRow,
) {
    let merged = match table.get(&key) {
        Some(previous) => union_effect_rows(previous, &row),
        None => row,
    };
    table.insert(key, merged);
}

/// Merge a dispatch row into the observable `(receiver, method)` table.
pub(super) fn merge_dispatch_row(
    rows: &mut HashMap<(String, String), EffectRow>,
    key: (String, String),
    row: &EffectRow,
) {
    let merged = match rows.get(&key) {
        Some(previous) => union_effect_rows(previous, row),
        None => row.clone(),
    };
    rows.insert(key, merged);
}

/// Replace the effect row on the first `layers` curried arrows of a function
/// scheme while leaving any returned function's own effect row intact.
pub(crate) fn replace_arrow_effect_rows(
    ty: &Type,
    row: &EffectRow,
    layers: usize,
) -> Option<Type> {
    match ty {
        Type::ForAll(vars, inner) => replace_arrow_effect_rows(inner, row, layers)
            .map(|inner| Type::ForAll(vars.clone(), Box::new(inner))),
        Type::Arrow(input, output, _) if layers > 0 => {
            let output = if layers == 1 {
                (**output).clone()
            } else {
                replace_arrow_effect_rows(output, row, layers - 1)
                    .unwrap_or_else(|| (**output).clone())
            };
            Some(Type::Arrow(input.clone(), Box::new(output), row.clone()))
        }
        _ => None,
    }
}

/// `$` is not legal in a source-level row identifier. Length-prefixing the
/// unrelated tails makes the generated name deterministic and injective while
/// keeping it disjoint from every user-written row variable.
fn fresh_open_tail(tails: &BTreeSet<String>) -> String {
    let mut fresh = String::from("$mora_row");
    for tail in tails {
        fresh.push_str(&tail.len().to_string());
        fresh.push(':');
        fresh.push_str(tail);
    }
    fresh
}

/// Expand only compiler-generated tails. This keeps repeated fixed-point unions
/// canonical instead of nesting a fresh wrapper around the previous wrapper on
/// every round, while source-level names can never enter this namespace.
fn expand_open_tail(tail: &str, tails: &mut BTreeSet<String>) {
    let Some(mut rest) = tail.strip_prefix("$mora_row") else {
        tails.insert(tail.to_string());
        return;
    };
    let mut pending = Vec::new();
    let mut expanded = false;
    while !rest.is_empty() {
        let Some(separator) = rest.find(':') else {
            break;
        };
        let Ok(len) = rest[..separator].parse::<usize>() else {
            break;
        };
        let name_start = separator + 1;
        let Some(name_end) = name_start.checked_add(len) else {
            break;
        };
        let Some(name) = rest.get(name_start..name_end) else {
            break;
        };
        pending.push(name.to_string());
        rest = &rest[name_end..];
        expanded = true;
    }
    if !expanded || !rest.is_empty() {
        tails.insert(tail.to_string());
        return;
    }
    for name in pending {
        expand_open_tail(&name, tails);
    }
}

fn row_tail(row: &EffectRow) -> Option<String> {
    match row {
        EffectRow::Empty => None,
        EffectRow::Var(name) => Some(name.clone()),
        EffectRow::Cons(_, tail) => row_tail(tail),
    }
}
