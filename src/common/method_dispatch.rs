//! Authoritative user-trait method dispatch order.
//!
//! Type checking and runtime resolution both call [`resolve_trait_method`] so a
//! checked method owner cannot diverge from the implementation selected at run
//! time. Explicit impl methods precede defaults. Within either group, a
//! most-derived trait precedes its supertraits; independent applicable traits
//! are ambiguous instead of being chosen by hash or registration order.

/// Match a registered impl target against the receiver's canonical key.
/// Exact spelling wins over case-insensitive spelling, which wins over the
/// generic `number` target for `int`/`float` receivers.
pub(crate) fn target_key_matches(registered: &str, actual: &str) -> bool {
    target_match_rank(registered, actual).is_some()
}

/// Select one registered target deterministically. This is shared by inherent
/// and trait-impl lookup so type checking and runtime cannot disagree when both
/// a concrete target and the generic `number` target apply.
pub(crate) fn select_target_method<'a, T>(
    actual: &str,
    candidates: impl IntoIterator<Item = (&'a str, T)>,
) -> Option<T> {
    let mut selected: Option<(u8, String, T)> = None;
    for (target, method) in candidates {
        let Some(rank) = target_match_rank(target, actual) else {
            continue;
        };
        let replace = selected
            .as_ref()
            .is_none_or(|(current_rank, current_target, _)| {
                rank < *current_rank || (rank == *current_rank && target < current_target.as_str())
            });
        if replace {
            selected = Some((rank, target.to_string(), method));
        }
    }
    selected.map(|(_, _, method)| method)
}

fn target_match_rank(registered: &str, actual: &str) -> Option<u8> {
    if registered == actual {
        Some(0)
    } else if registered.eq_ignore_ascii_case(actual) {
        Some(1)
    } else if registered.eq_ignore_ascii_case("number")
        && (actual.eq_ignore_ascii_case("int") || actual.eq_ignore_ascii_case("float"))
    {
        Some(2)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TraitMethodDispatch<T> {
    Explicit { trait_name: String, method: T },
    Default { trait_name: String, method: T },
    Ambiguous { traits: Vec<String> },
    Missing,
}

/// Resolve one user-trait method through the shared dispatch order.
///
/// `roots` contains the traits directly implemented by the receiver. Parent
/// lookup and method lookup are supplied by the caller because type checking and
/// runtime store their registries separately; the ordering and ambiguity rules
/// themselves live here.
pub(crate) fn resolve_trait_method<T, I>(
    roots: &[String],
    mut parents: impl FnMut(&str) -> Vec<String>,
    mut explicit: impl FnMut(&str) -> I,
    mut default: impl FnMut(&str) -> Option<T>,
) -> TraitMethodDispatch<T>
where
    I: IntoIterator<Item = T>,
{
    let order = trait_dispatch_order(roots, &mut parents);
    let explicit_candidates: Vec<(String, T)> = order
        .iter()
        .flat_map(|trait_name| {
            explicit(trait_name)
                .into_iter()
                .map(move |method| (trait_name.clone(), method))
        })
        .collect();
    if !explicit_candidates.is_empty() {
        return select_most_derived(explicit_candidates, TraitMethodKind::Explicit, parents);
    }

    let default_candidates: Vec<(String, T)> = order
        .iter()
        .filter_map(|trait_name| default(trait_name).map(|method| (trait_name.clone(), method)))
        .collect();
    if default_candidates.is_empty() {
        TraitMethodDispatch::Missing
    } else {
        select_most_derived(default_candidates, TraitMethodKind::Default, parents)
    }
}

/// Resolve a method through a static trait contract, as used by `dyn Trait`.
///
/// The most-derived trait that declares the method owns the call. Only that
/// trait's explicit impl may override its default; an explicit impl of a
/// supertrait must not replace a more-derived trait's declaration. Concrete
/// receivers keep using [`resolve_trait_method`], where explicit impl methods
/// precede defaults across all implemented traits.
pub(crate) fn resolve_trait_object_method<T, I>(
    roots: &[String],
    mut parents: impl FnMut(&str) -> Vec<String>,
    mut declares: impl FnMut(&str) -> bool,
    mut explicit: impl FnMut(&str) -> I,
    mut default: impl FnMut(&str) -> Option<T>,
) -> TraitMethodDispatch<T>
where
    I: IntoIterator<Item = T>,
{
    let order = trait_dispatch_order(roots, &mut parents);
    let declarations: Vec<(String, ())> = order
        .iter()
        .filter(|trait_name| declares(trait_name))
        .map(|trait_name| (trait_name.clone(), ()))
        .collect();
    if declarations.is_empty() {
        return TraitMethodDispatch::Missing;
    }
    let selected = select_most_derived(declarations, TraitMethodKind::Default, &mut parents);
    match selected {
        TraitMethodDispatch::Default { trait_name, .. } => {
            let mut explicit_methods = explicit(&trait_name).into_iter().collect::<Vec<_>>();
            if explicit_methods.len() > 1 {
                TraitMethodDispatch::Ambiguous {
                    traits: vec![trait_name],
                }
            } else if let Some(explicit_method) = explicit_methods.pop() {
                TraitMethodDispatch::Explicit {
                    trait_name,
                    method: explicit_method,
                }
            } else if let Some(default_method) = default(&trait_name) {
                TraitMethodDispatch::Default {
                    trait_name,
                    method: default_method,
                }
            } else {
                TraitMethodDispatch::Missing
            }
        }
        TraitMethodDispatch::Ambiguous { traits } => TraitMethodDispatch::Ambiguous { traits },
        TraitMethodDispatch::Missing => TraitMethodDispatch::Missing,
        TraitMethodDispatch::Explicit { .. } => {
            unreachable!("trait declaration selection cannot produce an explicit impl")
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TraitMethodKind {
    Explicit,
    Default,
}

pub(crate) fn select_most_derived<T>(
    candidates: Vec<(String, T)>,
    kind: TraitMethodKind,
    mut parents: impl FnMut(&str) -> Vec<String>,
) -> TraitMethodDispatch<T> {
    let keep: Vec<bool> = candidates
        .iter()
        .enumerate()
        .map(|(index, (trait_name, _))| {
            !candidates
                .iter()
                .enumerate()
                .any(|(other_index, (other, _))| {
                    index != other_index
                        && other != trait_name
                        && trait_chain_contains(&mut parents, other, trait_name)
                })
        })
        .collect();
    let mut maximal: Vec<(String, T)> = candidates
        .into_iter()
        .zip(keep)
        .filter_map(|(candidate, keep)| keep.then_some(candidate))
        .collect();
    if maximal.len() == 1 {
        let (trait_name, method) = maximal.remove(0);
        return match kind {
            TraitMethodKind::Explicit => TraitMethodDispatch::Explicit { trait_name, method },
            TraitMethodKind::Default => TraitMethodDispatch::Default { trait_name, method },
        };
    }

    let mut traits: Vec<String> = maximal
        .into_iter()
        .map(|(trait_name, _)| trait_name)
        .collect();
    traits.sort();
    traits.dedup();
    TraitMethodDispatch::Ambiguous { traits }
}

/// Cycle-safe preorder: each implemented trait precedes its declared supertraits.
pub(crate) fn trait_dispatch_order(
    roots: &[String],
    parents: &mut impl FnMut(&str) -> Vec<String>,
) -> Vec<String> {
    let mut roots = roots.to_vec();
    roots.sort();
    roots.dedup();
    let mut order = Vec::new();
    let mut visited = std::collections::BTreeSet::new();
    for root in roots {
        visit_trait(&root, parents, &mut visited, &mut order);
    }
    order
}

fn visit_trait(
    trait_name: &str,
    parents: &mut impl FnMut(&str) -> Vec<String>,
    visited: &mut std::collections::BTreeSet<String>,
    order: &mut Vec<String>,
) {
    if !visited.insert(trait_name.to_string()) {
        return;
    }
    order.push(trait_name.to_string());
    for parent in parents(trait_name) {
        visit_trait(&parent, parents, visited, order);
    }
}

pub(crate) fn trait_chain_contains(
    parents: &mut impl FnMut(&str) -> Vec<String>,
    start: &str,
    wanted: &str,
) -> bool {
    let mut pending = vec![start.to_string()];
    let mut visited = std::collections::BTreeSet::new();
    while let Some(current) = pending.pop() {
        if current == wanted {
            return true;
        }
        if visited.insert(current.clone()) {
            pending.extend(parents(&current));
        }
    }
    false
}
