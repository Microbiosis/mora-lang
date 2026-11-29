//! 规则共用的判定原语。
//!
//! 这里只保留三类内容：
//!
//! 1. **静态相容性判定复用合一器**：dtype/device 在两侧都不含推断元变量时，直接用
//!    合一器的单次求解判定是否相容，不再逐分支镜像 `unify_at` / `unify_device_at`；
//! 2. **规则约束产生**：dtype/device 的相等要求、bool dtype 禁令的放置；
//! 3. **标量数值规则**：`int`/`float` 提升与低位宽标量的静态子集（非 Tensor 代数）。
//!
//! 含推断元变量的 dtype/device 不在这里判定，而是由调用方产出 `RuleConstraint`，
//! 交给 `hm::infer` 的求解器应用。

use crate::common::Span;
use crate::common::types::{DeviceType, DimExpr, ShapeType, Type, TypeVarId};
use crate::typeck::solver::unify::{Constraint, SpannedConstraint, Substitution};

use super::rule::{self, ArithmeticContext, RuleConstraint, RuleViolation};

/// 类型里是否含推断元变量 `TypeVarId::Meta`。
pub(super) fn contains_inference_meta(ty: &Type) -> bool {
    match ty {
        Type::TypeVar(TypeVarId::Meta(_)) => true,
        Type::List(elem) | Type::Channel(elem) | Type::TaskHandle(elem) => {
            contains_inference_meta(elem)
        }
        Type::Dict(key, value) | Type::Result_(key, value) => {
            contains_inference_meta(key) || contains_inference_meta(value)
        }
        Type::Tuple(elems) => elems.iter().any(|elem| contains_inference_meta(elem)),
        Type::Cons(head, tail) => contains_inference_meta(head) || contains_inference_meta(tail),
        Type::Union(members) => members.iter().any(contains_inference_meta),
        Type::Trait { generics, .. }
        | Type::Concrete { generics, .. }
        | Type::TraitObject { generics, .. } => generics.iter().any(contains_inference_meta),
        Type::ForAll(_, inner) => contains_inference_meta(inner),
        Type::Arrow(input, output, _) => {
            contains_inference_meta(input) || contains_inference_meta(output)
        }
        Type::Tensor {
            dtype,
            shape,
            device,
        } => {
            contains_inference_meta(dtype)
                || shape_has_meta_var(shape)
                || device_has_meta_var(device)
        }
        _ => false,
    }
}

/// 维度表达式里是否含推断元变量 `DimExpr::Var`。
pub(super) fn dim_has_meta_var(dim: &DimExpr) -> bool {
    match dim {
        DimExpr::Known(_) | DimExpr::Symbolic(_) => false,
        DimExpr::Var(_) => true,
        DimExpr::BinOp(_, left, right) => dim_has_meta_var(left) || dim_has_meta_var(right),
    }
}

/// shape 里是否含推断维度变量。
pub(super) fn shape_has_meta_var(shape: &ShapeType) -> bool {
    match shape {
        ShapeType::Ranked(dims) => dims.iter().any(dim_has_meta_var),
        ShapeType::Unranked(Some(TypeVarId::Meta(_))) => true,
        ShapeType::Unranked(_) => false,
    }
}

/// device 是否是推断元变量。
pub(super) fn device_has_meta_var(device: &DeviceType) -> bool {
    matches!(device, DeviceType::Var(TypeVarId::Meta(_)))
}

/// 两个类型在空替换表下能否合一。静态 dtype 相容性直接复用合一器判定。
pub(super) fn types_unify_statically(left: &Type, right: &Type) -> bool {
    let constraint = SpannedConstraint::new(
        Constraint::Eq(Box::new(left.clone()), Box::new(right.clone())),
        Span::default(),
    );
    crate::typeck::solver::unify::solve_spanned(&constraint, &Substitution::new()).is_ok()
}

/// 应用一条约束到空替换表，判定它是否静态成立。
fn constraint_holds_statically(constraint: &RuleConstraint) -> bool {
    match constraint {
        RuleConstraint::TypeEq { left, right, .. } => types_unify_statically(left, right),
        RuleConstraint::RejectBoolArithmetic { dtype, .. } => !rule::dtype_is_bool(dtype),
    }
}

/// 两个 device 在空替换表下能否合一（通过规则给出的无内容 Tensor 载体）。
pub(super) fn devices_unify_statically(left: &DeviceType, right: &DeviceType) -> bool {
    constraint_holds_statically(&rule::device_equality(left, right))
}

/// dtype 规则：两侧 dtype 必须一致，并（算术运算时）拒绝 bool dtype。
///
/// 返回结果 dtype 模板：静态情形是左侧 dtype，含元变量时仍是左侧（求解器在应用
/// `TypeEq` 约束后用替换表求值）。
pub(super) fn dtype_requirement(
    left: &Type,
    right: &Type,
    bool_check: Option<ArithmeticContext>,
    constraints: &mut Vec<RuleConstraint>,
) -> Result<Type, RuleViolation> {
    if !contains_inference_meta(left) && !contains_inference_meta(right) {
        if !types_unify_statically(left, right) {
            return Err(RuleViolation::DTypeMismatch {
                left: Box::new(left.clone()),
                right: Box::new(right.clone()),
            });
        }
        if let Some(context) = bool_check
            && rule::dtype_is_bool(left)
        {
            return Err(rule::bool_dtype_violation(left, context));
        }
        Ok(left.clone())
    } else {
        constraints.push(rule::dtype_equality(left, right));
        if let Some(context) = bool_check {
            constraints.push(rule::reject_bool_arithmetic(left, context));
        }
        Ok(left.clone())
    }
}

/// device 规则：两侧 device 必须一致，结果 device 按 `device_merge` 规则取模板。
pub(super) fn device_requirement(
    left: &DeviceType,
    right: &DeviceType,
    constraints: &mut Vec<RuleConstraint>,
) -> Result<DeviceType, RuleViolation> {
    let merged = rule::device_merge(left, right);
    if !device_has_meta_var(left) && !device_has_meta_var(right) {
        if !devices_unify_statically(left, right) {
            return Err(RuleViolation::DeviceMismatch {
                left: Box::new(left.clone()),
                right: Box::new(right.clone()),
            });
        }
        Ok(merged)
    } else {
        constraints.push(rule::device_equality(left, right));
        Ok(merged)
    }
}

/// 普通 `int`/`float` 的静态数值提升。
pub(super) fn promote_numeric_static(left: &Type, right: &Type) -> Option<Type> {
    match (left, right) {
        (Type::Int, Type::Int) => Some(Type::Int),
        (Type::Float, Type::Float) | (Type::Float, Type::Int) | (Type::Int, Type::Float) => {
            Some(Type::Float)
        }
        _ => None,
    }
}

/// `is_numeric` 的静态子集：`int`/`float` 或全部由它们组成的非空 `Union`。
pub(super) fn is_numeric(ty: &Type) -> bool {
    match ty {
        Type::Int | Type::Float => true,
        Type::Union(members) if !members.is_empty() => members.iter().all(is_numeric),
        _ => false,
    }
}

/// Tensor 与标量逐元素运算时，标量操作数是否被规则接受。
///
/// 数值类型、低位宽标量、推断元变量与 `Any` 都接受；其余类型不接受。
pub(super) fn scalar_operand_allowed(scalar: &Type) -> bool {
    is_numeric(scalar) || matches!(scalar, Type::Scalar(_) | Type::TypeVar(_) | Type::Any)
}
