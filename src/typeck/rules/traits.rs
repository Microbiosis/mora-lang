//! Trait coherence and receiver-sensitive method-resolution rules.

use std::collections::BTreeSet;

use crate::common::Span;
use crate::common::method_dispatch::{
    TraitMethodDispatch, TraitMethodKind, select_most_derived, trait_chain_contains,
    trait_dispatch_order,
};
use crate::common::types::{GenericParamKind, Type, TypeHint};
use crate::hir::walk::{HirChildRef, children_of_stmt};
use crate::hir::{HirProgram, HirStmt, HirStmtKind};

/// One impl declaration as seen by the coherence checker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplRecord {
    pub key: String,
    pub trait_name: String,
    pub target_type: String,
    /// Receiver shape used to select this impl for a concrete instantiation.
    pub receiver_ty: Type,
    /// Trait arguments are retained alongside the receiver for identity-aware dispatch.
    pub trait_generics: Vec<Type>,
    /// Declared generic binders in alpha-renaming order.
    pub binders: Vec<String>,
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

pub use crate::common::results::{ImplMethodKey, MethodEffectKey};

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
            let receiver_ty = impl_receiver_type(target_type, target_generics);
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
                receiver_ty,
                trait_generics: trait_generics
                    .iter()
                    .map(|hint| hint.to_type().clone())
                    .collect(),
                binders,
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

/// Find structurally overlapping coherence identities deterministically.
///
/// Repeated projections of the same module through a diamond import share an
/// origin and are deduplicated. Distinct declarations remain visible even when
/// they occur in the same module, and generic patterns are compared by
/// satisfiable structural overlap rather than canonical-key equality alone.
pub(crate) fn duplicate_impls(records: impl IntoIterator<Item = ImplRecord>) -> Vec<DuplicateImpl> {
    let mut records = records.into_iter().collect::<Vec<_>>();
    records.sort_by(|left, right| (&left.key, &left.origin).cmp(&(&right.key, &right.origin)));
    let mut unique = Vec::new();
    for record in records {
        if unique.iter().any(|existing: &ImplRecord| {
            existing.key == record.key && existing.origin == record.origin
        }) {
            continue;
        }
        unique.push(record);
    }

    let mut duplicates = Vec::new();
    for (index, second) in unique.iter().enumerate() {
        let Some(first) = unique[..index]
            .iter()
            .find(|first| super::trait_coherence::impls_overlap(first, second))
        else {
            continue;
        };
        duplicates.push(DuplicateImpl {
            first: first.clone(),
            second: second.clone(),
        });
    }
    duplicates
}

pub(crate) fn impl_receiver_type(target_type: &str, target_generics: &[TypeHint]) -> Type {
    if target_generics.is_empty() && Type::is_builtin_type_name(target_type) {
        return Type::from_hint(target_type);
    }
    let generics = target_generics
        .iter()
        .map(|hint| hint.to_type().clone())
        .collect::<Vec<_>>();
    match target_type.to_ascii_lowercase().as_str() {
        "list" => Type::List(Box::new(
            generics
                .into_iter()
                .next()
                .unwrap_or_else(|| Type::Union(Vec::new())),
        )),
        "dict" => {
            let mut generics = generics.into_iter();
            Type::Dict(
                Box::new(generics.next().unwrap_or_else(|| Type::Union(Vec::new()))),
                Box::new(generics.next().unwrap_or_else(|| Type::Union(Vec::new()))),
            )
        }
        "channel" => Type::Channel(Box::new(
            generics
                .into_iter()
                .next()
                .unwrap_or_else(|| Type::Union(Vec::new())),
        )),
        "task_handle" | "taskhandle" => Type::TaskHandle(Box::new(
            generics
                .into_iter()
                .next()
                .unwrap_or_else(|| Type::Union(Vec::new())),
        )),
        _ => Type::Concrete {
            name: target_type.to_string(),
            generics,
            traits: Vec::new(),
        },
    }
}

/// Match an impl receiver or trait argument against a concrete type.
///
/// Rigid variables are wildcards for dispatch selection; concrete generic
/// arguments must match structurally. The rank prefers an exact instantiation
/// over a generic fallback when both apply.
pub(crate) fn impl_type_match_rank(registered: &Type, actual: &Type) -> Option<u8> {
    match (registered, actual) {
        _ if registered == actual => Some(0),
        (Type::Any, _) | (_, Type::Any) => Some(2),
        (Type::TypeVar(_), _) | (_, Type::TypeVar(_)) => Some(1),
        (Type::Union(members), _) if members.is_empty() => Some(2),
        (Type::Union(members), _) => members
            .iter()
            .filter_map(|member| impl_type_match_rank(member, actual))
            .min()
            .map(|rank| rank + 1),
        (
            Type::Concrete {
                name: left,
                generics: left_generics,
                ..
            },
            Type::Concrete {
                name: right,
                generics: right_generics,
                ..
            },
        ) => {
            if !left.eq_ignore_ascii_case(right) || left_generics.len() != right_generics.len() {
                return None;
            }
            let mut rank = 0;
            for (left, right) in left_generics.iter().zip(right_generics) {
                rank = rank.max(impl_type_match_rank(left, right)?);
            }
            Some(rank)
        }
        (Type::List(left), Type::List(right))
        | (Type::Channel(left), Type::Channel(right))
        | (Type::TaskHandle(left), Type::TaskHandle(right)) => impl_type_match_rank(left, right),
        (Type::Dict(lk, lv), Type::Dict(rk, rv)) => {
            let key_rank = impl_type_match_rank(lk, rk)?;
            let value_rank = impl_type_match_rank(lv, rv)?;
            Some(key_rank.max(value_rank))
        }
        (Type::Result_(lok, le), Type::Result_(rok, re)) => {
            let ok_rank = impl_type_match_rank(lok, rok)?;
            let err_rank = impl_type_match_rank(le, re)?;
            Some(ok_rank.max(err_rank))
        }
        (Type::Tuple(left), Type::Tuple(right)) => {
            if left.len() != right.len() {
                return None;
            }
            let mut rank = 0;
            for (left, right) in left.iter().zip(right) {
                rank = rank.max(impl_type_match_rank(left, right)?);
            }
            Some(rank)
        }
        _ if registered == actual => Some(0),
        _ => None,
    }
}

pub(crate) fn impl_type_matches(registered: &Type, actual: &Type) -> bool {
    impl_type_match_rank(registered, actual).is_some()
}

/// Retain every most-specific applicable impl identity instead of breaking ties
/// by declaration key. Distinct trait generic arguments can share one receiver
/// shape; callers must report that tie as ambiguous.
pub(crate) fn most_specific_matches<T>(
    candidates: impl IntoIterator<Item = T>,
    receiver: &Type,
    receiver_ty: impl Fn(&T) -> &Type,
    identity: impl Fn(&T) -> &str,
) -> Vec<T> {
    let mut ranked = candidates
        .into_iter()
        .filter_map(|candidate| {
            impl_type_match_rank(receiver_ty(&candidate), receiver).map(|rank| (rank, candidate))
        })
        .collect::<Vec<_>>();
    let Some(best_rank) = ranked.iter().map(|(rank, _)| *rank).min() else {
        return Vec::new();
    };
    ranked.retain(|(rank, _)| *rank == best_rank);
    ranked.sort_by(|left, right| identity(&left.1).cmp(identity(&right.1)));
    let mut selected: Vec<T> = Vec::new();
    for (_, candidate) in ranked {
        if selected
            .last()
            .is_none_or(|previous| identity(previous) != identity(&candidate))
        {
            selected.push(candidate);
        }
    }
    selected
}

pub(crate) fn trait_roots_for_receiver(records: &[ImplRecord], receiver: &Type) -> Vec<String> {
    let mut roots = records
        .iter()
        .filter(|record| impl_type_matches(&record.receiver_ty, receiver))
        .map(|record| record.trait_name.clone())
        .collect::<Vec<_>>();
    roots.sort();
    roots.dedup();
    roots
}

struct ImplMethodCandidate<T> {
    trait_name: String,
    method: T,
    kind: TraitMethodKind,
}

struct ImplMethodCandidates<T> {
    root_trait: String,
    candidates: Vec<ImplMethodCandidate<T>>,
}

/// Resolve concrete trait methods per full impl identity.
///
/// Each applicable impl first selects its own explicit method or inherited
/// declaration. Only then are identities combined across traits, so an explicit
/// method for one generic instantiation cannot hide another instantiation's
/// default. Distinct roots that reach the same default declaration through a
/// diamond share that declaration instead of creating a false ambiguity.
pub(crate) fn resolve_concrete_trait_method<T: Clone>(
    receiver: &Type,
    method: &str,
    impl_records: &[ImplRecord],
    mut parents: impl FnMut(&str) -> Vec<String>,
    mut explicit: impl FnMut(&ImplRecord, &str) -> Vec<T>,
    mut default: impl FnMut(&str) -> Option<T>,
) -> TraitMethodDispatch<T> {
    let roots = impl_records
        .iter()
        .filter(|record| impl_type_matches(&record.receiver_ty, receiver))
        .map(|record| record.trait_name.clone())
        .collect::<BTreeSet<_>>();
    let mut groups = Vec::new();
    for root in roots {
        let records = most_specific_matches(
            impl_records.iter().filter(|record| {
                record.trait_name == root && impl_type_matches(&record.receiver_ty, receiver)
            }),
            receiver,
            |record| &record.receiver_ty,
            |record| record.key.as_str(),
        );
        let mut candidates = Vec::new();
        for record in records {
            let order =
                trait_dispatch_order(std::slice::from_ref(&record.trait_name), &mut parents);
            for trait_name in order {
                let explicit_methods = explicit(record, &trait_name);
                if !explicit_methods.is_empty() {
                    candidates.extend(explicit_methods.into_iter().map(|method| {
                        ImplMethodCandidate {
                            trait_name: trait_name.clone(),
                            method,
                            kind: TraitMethodKind::Explicit,
                        }
                    }));
                    break;
                }
                if let Some(method) = default(&trait_name) {
                    candidates.push(ImplMethodCandidate {
                        trait_name: trait_name.clone(),
                        method,
                        kind: TraitMethodKind::Default,
                    });
                    break;
                }
            }
        }
        if !candidates.is_empty() {
            groups.push(ImplMethodCandidates {
                root_trait: root,
                candidates,
            });
        }
    }

    let explicit_groups = groups
        .iter()
        .filter(|group| {
            group
                .candidates
                .iter()
                .any(|candidate| matches!(candidate.kind, TraitMethodKind::Explicit))
        })
        .collect::<Vec<_>>();
    let (phase_groups, kind) = if explicit_groups.is_empty() {
        (groups.iter().collect::<Vec<_>>(), TraitMethodKind::Default)
    } else {
        (explicit_groups, TraitMethodKind::Explicit)
    };

    let active_groups = phase_groups
        .iter()
        .copied()
        .filter(|group| {
            !phase_groups.iter().any(|other| {
                other.root_trait != group.root_trait
                    && group.candidates.iter().all(|candidate| {
                        other.candidates.iter().any(|other_candidate| {
                            other_candidate.trait_name != candidate.trait_name
                                && trait_chain_contains(
                                    &mut parents,
                                    &other_candidate.trait_name,
                                    &candidate.trait_name,
                                )
                        })
                    })
            })
        })
        .collect::<Vec<_>>();
    let active_groups = if active_groups.is_empty() {
        phase_groups
    } else {
        active_groups
    };

    if let Some(group) = active_groups
        .iter()
        .find(|group| group.candidates.len() > 1)
    {
        let mut traits = group
            .candidates
            .iter()
            .map(|candidate| candidate.trait_name.clone())
            .collect::<Vec<_>>();
        traits.sort();
        traits.dedup();
        return TraitMethodDispatch::Ambiguous { traits };
    }

    let mut candidates = active_groups
        .into_iter()
        .filter_map(|group| group.candidates.first())
        .map(|candidate| (candidate.trait_name.clone(), candidate.method.clone()))
        .collect::<Vec<_>>();
    if matches!(kind, TraitMethodKind::Default) {
        let mut seen = BTreeSet::new();
        candidates.retain(|(trait_name, _)| seen.insert((trait_name.clone(), method.to_string())));
    }
    if candidates.is_empty() {
        TraitMethodDispatch::Missing
    } else {
        select_most_derived(candidates, kind, &mut parents)
    }
}

/// Resolve user-trait methods according to the receiver surface.
///
/// Static trait contracts select the most-derived declaration first. Concrete
/// receivers consider all visible impl exports, with explicit methods before
/// defaults. The shared neutral dispatcher supplies deterministic ordering and
/// ambiguity handling; this owner chooses the applicable receiver semantics.
pub(crate) fn resolve_trait_method<T>(
    static_trait: Option<&str>,
    receiver: Option<&Type>,
    impl_records: &[ImplRecord],
    mut parents: impl FnMut(&str) -> Vec<String>,
    mut declares: impl FnMut(&str) -> bool,
    mut explicit: impl FnMut(&str) -> Vec<T>,
    mut default: impl FnMut(&str) -> Option<T>,
) -> TraitMethodDispatch<T> {
    let roots = if let Some(trait_name) = static_trait {
        vec![trait_name.to_string()]
    } else {
        receiver
            .map(|receiver| trait_roots_for_receiver(impl_records, receiver))
            .unwrap_or_default()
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
