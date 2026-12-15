//! Structural overlap checks for trait impl coherence.
//!
//! Canonical impl keys prove alpha-equivalence, but two differently spelled
//! generic impls can still admit the same concrete instantiation. Coherence
//! therefore unifies the complete trait arguments and receiver shape while
//! treating each declaration's binders as existential variables.

use std::collections::{HashMap, HashSet};

use crate::common::types::{DeviceType, DimExpr, EffectRow, ShapeType, Type, TypeVarId};
use crate::typeck::model::is_empty_union;

use super::traits::ImplRecord;

pub(super) fn impls_overlap(left: &ImplRecord, right: &ImplRecord) -> bool {
    heads_overlap(left, right, &[])
}

/// Overlap of impl heads `(Self, non-out trait params)`, ignoring `out` positions.
pub(super) fn heads_overlap(left: &ImplRecord, right: &ImplRecord, out_indices: &[usize]) -> bool {
    if !left.trait_name.eq_ignore_ascii_case(&right.trait_name)
        || left.trait_generics.len() != right.trait_generics.len()
    {
        return false;
    }

    let mut next_var = 0;
    let left_binders = binder_ids(&left.binders, &mut next_var);
    let right_binders = binder_ids(&right.binders, &mut next_var);
    let left_receiver = rename_type(&left.receiver_ty, &left_binders);
    let right_receiver = rename_type(&right.receiver_ty, &right_binders);
    let left_generics = left
        .trait_generics
        .iter()
        .map(|ty| rename_type(ty, &left_binders))
        .collect::<Vec<_>>();
    let right_generics = right
        .trait_generics
        .iter()
        .map(|ty| rename_type(ty, &right_binders))
        .collect::<Vec<_>>();

    let mut states = vec![PatternState::default()];
    for (index, (left, right)) in left_generics.iter().zip(&right_generics).enumerate() {
        if out_indices.contains(&index) {
            continue;
        }
        states = unify_states(states, left, right);
        if states.is_empty() {
            return false;
        }
    }
    !unify_states(states, &left_receiver, &right_receiver).is_empty()
}

/// Whether two overlapping impl heads synthesize different `out` arguments.
pub(super) fn out_args_differ(
    left: &ImplRecord,
    right: &ImplRecord,
    out_indices: &[usize],
) -> bool {
    let mut next_var = 0;
    let left_binders = binder_ids(&left.binders, &mut next_var);
    let right_binders = binder_ids(&right.binders, &mut next_var);
    for index in out_indices {
        let left_ty = left
            .trait_generics
            .get(*index)
            .map(|ty| rename_type(ty, &left_binders));
        let right_ty = right
            .trait_generics
            .get(*index)
            .map(|ty| rename_type(ty, &right_binders));
        match (left_ty, right_ty) {
            (Some(left_ty), Some(right_ty)) if left_ty.name() != right_ty.name() => {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn binder_ids(binders: &[String], next: &mut u32) -> HashMap<String, u32> {
    binders
        .iter()
        .map(|binder| {
            let id = *next;
            *next += 1;
            (binder.clone(), id)
        })
        .collect()
}

fn rename_type(ty: &Type, binders: &HashMap<String, u32>) -> Type {
    match ty {
        Type::TypeVar(TypeVarId::Rigid(name)) => binders
            .get(name)
            .map_or_else(|| ty.clone(), |id| Type::TypeVar(TypeVarId::Meta(*id))),
        Type::List(element) => Type::List(Box::new(rename_type(element, binders))),
        Type::Channel(element) => Type::Channel(Box::new(rename_type(element, binders))),
        Type::TaskHandle(element) => Type::TaskHandle(Box::new(rename_type(element, binders))),
        Type::Dict(key, value) => Type::Dict(
            Box::new(rename_type(key, binders)),
            Box::new(rename_type(value, binders)),
        ),
        Type::Result_(ok, error) => Type::Result_(
            Box::new(rename_type(ok, binders)),
            Box::new(rename_type(error, binders)),
        ),
        Type::Tuple(elements) => Type::Tuple(
            elements
                .iter()
                .map(|element| Box::new(rename_type(element, binders)))
                .collect(),
        ),
        Type::Trait { name, generics } => Type::Trait {
            name: name.clone(),
            generics: generics
                .iter()
                .map(|generic| rename_type(generic, binders))
                .collect(),
        },
        Type::Concrete {
            name,
            generics,
            traits,
        } => Type::Concrete {
            name: name.clone(),
            generics: generics
                .iter()
                .map(|generic| rename_type(generic, binders))
                .collect(),
            traits: traits
                .iter()
                .map(|trait_ty| rename_type(trait_ty, binders))
                .collect(),
        },
        Type::TraitObject {
            trait_name,
            generics,
        } => Type::TraitObject {
            trait_name: trait_name.clone(),
            generics: generics
                .iter()
                .map(|generic| rename_type(generic, binders))
                .collect(),
        },
        Type::Union(members) => Type::Union(
            members
                .iter()
                .map(|member| rename_type(member, binders))
                .collect(),
        ),
        Type::ForAll(vars, inner) => {
            Type::ForAll(vars.clone(), Box::new(rename_type(inner, binders)))
        }
        Type::Arrow(input, output, row) => Type::Arrow(
            Box::new(rename_type(input, binders)),
            Box::new(rename_type(output, binders)),
            row.clone(),
        ),
        Type::Cons(head, tail) => Type::Cons(
            Box::new(rename_type(head, binders)),
            Box::new(rename_type(tail, binders)),
        ),
        Type::Tensor {
            dtype,
            shape,
            device,
        } => Type::Tensor {
            dtype: Box::new(rename_type(dtype, binders)),
            shape: rename_shape(shape, binders),
            device: rename_device(device, binders),
        },
        other => other.clone(),
    }
}

fn rename_shape(shape: &ShapeType, binders: &HashMap<String, u32>) -> ShapeType {
    match shape {
        ShapeType::Ranked(dims) => {
            ShapeType::Ranked(dims.iter().map(|dim| rename_dim(dim, binders)).collect())
        }
        ShapeType::Unranked(Some(TypeVarId::Rigid(name))) => ShapeType::Unranked(
            binders
                .get(name)
                .map(|id| TypeVarId::Meta(*id))
                .or_else(|| Some(TypeVarId::Rigid(name.clone()))),
        ),
        other => other.clone(),
    }
}

fn rename_device(device: &DeviceType, binders: &HashMap<String, u32>) -> DeviceType {
    match device {
        DeviceType::Var(TypeVarId::Rigid(name)) => DeviceType::Var(
            binders
                .get(name)
                .map_or_else(|| TypeVarId::Rigid(name.clone()), |id| TypeVarId::Meta(*id)),
        ),
        other => other.clone(),
    }
}

fn rename_dim(dim: &DimExpr, binders: &HashMap<String, u32>) -> DimExpr {
    match dim {
        DimExpr::Symbolic(name) => binders
            .get(name)
            .map_or_else(|| dim.clone(), |id| DimExpr::Var(*id)),
        DimExpr::BinOp(op, left, right) => DimExpr::BinOp(
            *op,
            Box::new(rename_dim(left, binders)),
            Box::new(rename_dim(right, binders)),
        ),
        other => other.clone(),
    }
}

#[derive(Clone, Default)]
struct PatternState {
    types: HashMap<TypeVarId, Type>,
    shapes: HashMap<TypeVarId, ShapeType>,
    rows: HashMap<String, EffectRow>,
    dims: HashMap<u32, DimExpr>,
}

fn unify_states(states: Vec<PatternState>, left: &Type, right: &Type) -> Vec<PatternState> {
    let mut output = Vec::new();
    for state in states {
        output.extend(unify_pair(left, right, state));
    }
    output
}

fn unify_pair(left: &Type, right: &Type, state: PatternState) -> Vec<PatternState> {
    let left = resolve_type(&state, left);
    let right = resolve_type(&state, right);
    if matches!(left, Type::Any)
        || matches!(right, Type::Any)
        || is_empty_union(&left)
        || is_empty_union(&right)
    {
        return vec![state];
    }
    match (&left, &right) {
        (Type::TypeVar(left), Type::TypeVar(right)) if left == right => vec![state],
        (Type::TypeVar(variable), _) => bind_type(state, variable, &right).into_iter().collect(),
        (_, Type::TypeVar(variable)) => bind_type(state, variable, &left).into_iter().collect(),
        (Type::Union(left_members), _) => left_members
            .iter()
            .flat_map(|member| unify_pair(member, &right, state.clone()))
            .collect(),
        (_, Type::Union(right_members)) => right_members
            .iter()
            .flat_map(|member| unify_pair(&left, member, state.clone()))
            .collect(),
        (Type::List(left), Type::List(right))
        | (Type::Channel(left), Type::Channel(right))
        | (Type::TaskHandle(left), Type::TaskHandle(right)) => {
            unify_states(vec![state], left, right)
        }
        (Type::Dict(lk, lv), Type::Dict(rk, rv)) => {
            let states = unify_states(vec![state], lk, rk);
            states
                .into_iter()
                .flat_map(|state| unify_states(vec![state], lv, rv))
                .collect()
        }
        (Type::Result_(lok, le), Type::Result_(rok, re)) => {
            let states = unify_states(vec![state], lok, rok);
            states
                .into_iter()
                .flat_map(|state| unify_states(vec![state], le, re))
                .collect()
        }
        (Type::Cons(lh, lt), Type::Cons(rh, rt)) => {
            let states = unify_states(vec![state], lh, rh);
            states
                .into_iter()
                .flat_map(|state| unify_states(vec![state], lt, rt))
                .collect()
        }
        (Type::Tuple(left), Type::Tuple(right)) if left.len() == right.len() => unify_sequence(
            state,
            left.iter()
                .zip(right)
                .map(|(l, r)| (l.as_ref(), r.as_ref())),
        ),
        (
            Type::Trait {
                name: ln,
                generics: lg,
            },
            Type::Trait {
                name: rn,
                generics: rg,
            },
        )
        | (
            Type::TraitObject {
                trait_name: ln,
                generics: lg,
            },
            Type::TraitObject {
                trait_name: rn,
                generics: rg,
            },
        ) if (ln.is_empty() || rn.is_empty() || ln.eq_ignore_ascii_case(rn))
            && lg.len() == rg.len() =>
        {
            unify_sequence(state, lg.iter().zip(rg))
        }
        (
            Type::Concrete {
                name: ln,
                generics: lg,
                ..
            },
            Type::Concrete {
                name: rn,
                generics: rg,
                ..
            },
        ) if ln.eq_ignore_ascii_case(rn) && lg.len() == rg.len() => {
            unify_sequence(state, lg.iter().zip(rg))
        }
        (Type::Arrow(li, lo, lr), Type::Arrow(ri, ro, rr)) => unify_states(vec![state], li, ri)
            .into_iter()
            .flat_map(|state| unify_states(vec![state], lo, ro))
            .filter_map(|mut state| unify_row(&mut state, lr, rr).then_some(state))
            .collect(),
        (
            Type::Tensor {
                dtype: ld,
                shape: ls,
                device: lv,
            },
            Type::Tensor {
                dtype: rd,
                shape: rs,
                device: rv,
            },
        ) => unify_states(vec![state], ld, rd)
            .into_iter()
            .filter_map(|state| unify_shape(state, ls, rs))
            .filter_map(|mut state| unify_device(&mut state, lv, rv).then_some(state))
            .collect(),
        (Type::GpuKernel(None), _) | (_, Type::GpuKernel(None)) => vec![state],
        _ if left == right => vec![state],
        _ => Vec::new(),
    }
}

fn unify_sequence<'a>(
    state: PatternState,
    pairs: impl IntoIterator<Item = (&'a Type, &'a Type)>,
) -> Vec<PatternState> {
    let mut states = vec![state];
    for (left, right) in pairs {
        states = unify_states(states, left, right);
        if states.is_empty() {
            break;
        }
    }
    states
}

fn resolve_type(state: &PatternState, ty: &Type) -> Type {
    let mut current = ty.clone();
    for _ in 0..64 {
        let Type::TypeVar(variable) = &current else {
            break;
        };
        let Some(next) = state.types.get(variable) else {
            break;
        };
        current = next.clone();
    }
    current
}

fn bind_type(state: PatternState, variable: &TypeVarId, ty: &Type) -> Option<PatternState> {
    if occurs_type(&state, variable, ty) {
        return None;
    }
    let mut state = state;
    state.types.insert(variable.clone(), ty.clone());
    Some(state)
}

fn occurs_type(state: &PatternState, variable: &TypeVarId, ty: &Type) -> bool {
    let ty = resolve_type(state, ty);
    match &ty {
        Type::TypeVar(candidate) => candidate == variable,
        Type::List(element) | Type::Channel(element) | Type::TaskHandle(element) => {
            occurs_type(state, variable, element)
        }
        Type::Dict(key, value) => {
            occurs_type(state, variable, key) || occurs_type(state, variable, value)
        }
        Type::Result_(ok, error) => {
            occurs_type(state, variable, ok) || occurs_type(state, variable, error)
        }
        Type::Tuple(elements) => elements
            .iter()
            .any(|element| occurs_type(state, variable, element)),
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => generics
            .iter()
            .any(|generic| occurs_type(state, variable, generic)),
        Type::Concrete { generics, .. } => generics
            .iter()
            .any(|generic| occurs_type(state, variable, generic)),
        Type::Union(members) => members
            .iter()
            .any(|member| occurs_type(state, variable, member)),
        Type::ForAll(_, inner) => occurs_type(state, variable, inner),
        Type::Arrow(input, output, _) => {
            occurs_type(state, variable, input) || occurs_type(state, variable, output)
        }
        Type::Cons(head, tail) => {
            occurs_type(state, variable, head) || occurs_type(state, variable, tail)
        }
        Type::Tensor { dtype, .. } => occurs_type(state, variable, dtype),
        _ => false,
    }
}

fn unify_shape(
    mut state: PatternState,
    left: &ShapeType,
    right: &ShapeType,
) -> Option<PatternState> {
    let left = resolve_shape(&state, left);
    let right = resolve_shape(&state, right);
    match (&left, &right) {
        (ShapeType::Unranked(None), _) | (_, ShapeType::Unranked(None)) => Some(state),
        (ShapeType::Unranked(Some(variable)), _) => {
            if occurs_shape(variable, &right) {
                None
            } else {
                state.shapes.insert(variable.clone(), right.clone());
                Some(state)
            }
        }
        (_, ShapeType::Unranked(Some(variable))) => {
            if occurs_shape(variable, &left) {
                None
            } else {
                state.shapes.insert(variable.clone(), left.clone());
                Some(state)
            }
        }
        (ShapeType::Ranked(left), ShapeType::Ranked(right)) if left.len() == right.len() => {
            for (left, right) in left.iter().zip(right) {
                if !unify_dim(&mut state, left, right) {
                    return None;
                }
            }
            Some(state)
        }
        _ => None,
    }
}

fn resolve_shape(state: &PatternState, shape: &ShapeType) -> ShapeType {
    match shape {
        ShapeType::Unranked(Some(variable)) => state
            .shapes
            .get(variable)
            .map_or_else(|| shape.clone(), |bound| resolve_shape(state, bound)),
        ShapeType::Ranked(dims) => {
            ShapeType::Ranked(dims.iter().map(|dim| resolve_dim(state, dim)).collect())
        }
        other => other.clone(),
    }
}

fn occurs_shape(variable: &TypeVarId, shape: &ShapeType) -> bool {
    match shape {
        ShapeType::Unranked(Some(candidate)) => candidate == variable,
        ShapeType::Ranked(dims) => dims.iter().any(|dim| {
            occurs_dim(
                &DimExpr::Var(match variable {
                    TypeVarId::Meta(id) => *id,
                    TypeVarId::Rigid(_) => return false,
                }),
                dim,
            )
        }),
        _ => false,
    }
}

fn unify_device(state: &mut PatternState, left: &DeviceType, right: &DeviceType) -> bool {
    let left = resolve_device(state, left);
    let right = resolve_device(state, right);
    match (&left, &right) {
        (DeviceType::Any, _) | (_, DeviceType::Any) => true,
        (DeviceType::Var(variable), _) => {
            let ty = match right {
                DeviceType::Concrete(device) => Type::Device(device.clone()),
                DeviceType::Var(other) => Type::TypeVar(other.clone()),
                DeviceType::Any => return true,
            };
            if occurs_type(state, variable, &ty) {
                false
            } else {
                state.types.insert(variable.clone(), ty);
                true
            }
        }
        (_, DeviceType::Var(_)) => unify_device(state, &right, &left),
        _ => left == right,
    }
}

fn resolve_device(state: &PatternState, device: &DeviceType) -> DeviceType {
    let DeviceType::Var(variable) = device else {
        return device.clone();
    };
    match resolve_type(state, &Type::TypeVar(variable.clone())) {
        Type::Device(device) => DeviceType::Concrete(device),
        Type::TypeVar(variable) => DeviceType::Var(variable),
        _ => device.clone(),
    }
}

fn unify_dim(state: &mut PatternState, left: &DimExpr, right: &DimExpr) -> bool {
    let left = resolve_dim(state, left);
    let right = resolve_dim(state, right);
    match (&left, &right) {
        (DimExpr::Var(left), DimExpr::Var(right)) if left == right => true,
        (DimExpr::Var(variable), _) => {
            if occurs_dim(&DimExpr::Var(*variable), &right) {
                false
            } else {
                state.dims.insert(*variable, right.clone());
                true
            }
        }
        (_, DimExpr::Var(_)) => unify_dim(state, &right, &left),
        (DimExpr::BinOp(lo, ll, lr), DimExpr::BinOp(ro, rl, rr)) if lo == ro => {
            unify_dim(state, ll, rl) && unify_dim(state, lr, rr)
        }
        _ => left == right,
    }
}

fn resolve_dim(state: &PatternState, dim: &DimExpr) -> DimExpr {
    let mut current = dim.clone();
    for _ in 0..64 {
        let DimExpr::Var(variable) = &current else {
            break;
        };
        let Some(next) = state.dims.get(variable) else {
            break;
        };
        current = next.clone();
    }
    current
}

fn occurs_dim(variable: &DimExpr, dim: &DimExpr) -> bool {
    match (variable, dim) {
        (DimExpr::Var(left), DimExpr::Var(right)) => left == right,
        (_, DimExpr::BinOp(_, left, right)) => {
            occurs_dim(variable, left) || occurs_dim(variable, right)
        }
        _ => false,
    }
}

fn unify_row(state: &mut PatternState, left: &EffectRow, right: &EffectRow) -> bool {
    let left_row = apply_row(state, left);
    let right_row = apply_row(state, right);
    let (left_labels, left_tail) = row_parts(&left_row);
    let (right_labels, right_tail) = row_parts(&right_row);
    match (left_tail, right_tail) {
        (None, None) => left_labels == right_labels,
        (Some(variable), None) => {
            if !left_labels.is_subset(&right_labels) || row_occurs(&variable, &right_row) {
                false
            } else {
                state.rows.insert(
                    variable,
                    row_from_labels(right_labels.difference(&left_labels).cloned().collect()),
                );
                true
            }
        }
        (None, Some(variable)) => {
            if !right_labels.is_subset(&left_labels) || row_occurs(&variable, &left_row) {
                false
            } else {
                state.rows.insert(
                    variable,
                    row_from_labels(left_labels.difference(&right_labels).cloned().collect()),
                );
                true
            }
        }
        (Some(left_var), Some(right_var)) if left_var == right_var => left_labels == right_labels,
        (Some(left_var), Some(right_var)) => {
            if left_labels == right_labels {
                state.rows.insert(left_var, EffectRow::Var(right_var));
                true
            } else if left_labels.is_subset(&right_labels) {
                if row_occurs(&left_var, &right_row) {
                    false
                } else {
                    state.rows.insert(
                        left_var,
                        row_from_labels_and_tail(
                            right_labels.difference(&left_labels).cloned().collect(),
                            EffectRow::Var(right_var),
                        ),
                    );
                    true
                }
            } else if right_labels.is_subset(&left_labels) {
                if row_occurs(&right_var, &left_row) {
                    false
                } else {
                    state.rows.insert(
                        right_var,
                        row_from_labels_and_tail(
                            left_labels.difference(&right_labels).cloned().collect(),
                            EffectRow::Var(left_var),
                        ),
                    );
                    true
                }
            } else {
                false
            }
        }
    }
}

fn apply_row(state: &PatternState, row: &EffectRow) -> EffectRow {
    match row {
        EffectRow::Var(variable) => state
            .rows
            .get(variable)
            .map_or_else(|| row.clone(), |bound| apply_row(state, bound)),
        EffectRow::Cons(label, tail) => {
            EffectRow::Cons(label.clone(), Box::new(apply_row(state, tail)))
        }
        EffectRow::Empty => EffectRow::Empty,
    }
}

fn row_parts(row: &EffectRow) -> (HashSet<String>, Option<String>) {
    match row {
        EffectRow::Empty => (HashSet::new(), None),
        EffectRow::Var(variable) => (HashSet::new(), Some(variable.clone())),
        EffectRow::Cons(label, tail) => {
            let (mut labels, tail) = row_parts(tail);
            labels.insert(label.clone());
            (labels, tail)
        }
    }
}

fn row_from_labels(labels: HashSet<String>) -> EffectRow {
    labels.into_iter().fold(EffectRow::Empty, |tail, label| {
        EffectRow::Cons(label, Box::new(tail))
    })
}

fn row_from_labels_and_tail(labels: HashSet<String>, tail: EffectRow) -> EffectRow {
    labels
        .into_iter()
        .fold(tail, |tail, label| EffectRow::Cons(label, Box::new(tail)))
}

fn row_occurs(variable: &str, row: &EffectRow) -> bool {
    match row {
        EffectRow::Var(candidate) => candidate == variable,
        EffectRow::Cons(_, tail) => row_occurs(variable, tail),
        EffectRow::Empty => false,
    }
}
