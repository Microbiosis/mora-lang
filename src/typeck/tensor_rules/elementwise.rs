//! 数值二元运算（`+` / `-` / `*` / `/` / `%` / `**`）的结果类型规则。
//!
//! 两个入口共用同一份 Tensor 规则：
//!
//! - [`tensor_binary_rule`]：至少一侧是 Tensor 时给出结果类型模板与待求解约束
//!   （HM 推断使用，约束由 `hm::infer` 的求解器应用）；
//! - [`binary_numeric_type`]：静态结果类型（HIR 检查器使用；规则需要求解时返回
//!   `None`）。
//!
//! 非 Tensor 的标量规则（低位宽标量精确匹配、普通 `int`/`float` 提升、
//! `string + string` 拼接）只服务于静态入口，HM 推断对非 Tensor 操作数走自己的
//! 数值约束路径。

use crate::common::BinaryOp;
use crate::common::types::Type;

use super::dim;
use super::rule::{self, ArithmeticContext, RuleOutcome, RuleViolation};
use super::shared;

/// 是否为算术运算（比较/位运算/MatMul 不属于本规则）。
fn is_arithmetic(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Mod
            | BinaryOp::Pow
    )
}

/// 静态结果类型；规则不能静态决定时返回 `None`。
pub(super) fn binary_numeric_type(op: BinaryOp, lhs: &Type, rhs: &Type) -> Option<Type> {
    if !is_arithmetic(op) {
        return None;
    }
    if matches!(lhs, Type::Tensor { .. }) || matches!(rhs, Type::Tensor { .. }) {
        return tensor_binary_rule(lhs, rhs).static_type();
    }
    if matches!(lhs, Type::Scalar(_)) || matches!(rhs, Type::Scalar(_)) {
        return low_bit_scalar(lhs, rhs);
    }
    plain_scalar(op, lhs, rhs)
}

/// 至少一侧为 Tensor 时的逐元素规则。
pub(super) fn tensor_binary_rule(lhs: &Type, rhs: &Type) -> RuleOutcome {
    match (lhs, rhs) {
        (Type::Tensor { .. }, Type::Tensor { .. }) => tensor_tensor_rule(lhs, rhs),
        (Type::Tensor { .. }, _) | (_, Type::Tensor { .. }) => tensor_scalar_rule(lhs, rhs),
        _ => RuleOutcome::NotApplicable,
    }
}

/// Tensor 与 Tensor：dtype 一致、device 一致、shape 广播。
fn tensor_tensor_rule(lhs: &Type, rhs: &Type) -> RuleOutcome {
    let (
        Type::Tensor {
            dtype: left_dtype,
            shape: left_shape,
            device: left_device,
        },
        Type::Tensor {
            dtype: right_dtype,
            shape: right_shape,
            device: right_device,
        },
    ) = (lhs, rhs)
    else {
        return RuleOutcome::NotApplicable;
    };

    let mut constraints = Vec::new();
    let out_dtype = match shared::dtype_requirement(
        left_dtype,
        right_dtype,
        Some(ArithmeticContext::BinaryOperator),
        &mut constraints,
    ) {
        Ok(dtype) => dtype,
        Err(violation) => return RuleOutcome::Mismatch(violation),
    };
    let out_device = match shared::device_requirement(left_device, right_device, &mut constraints) {
        Ok(device) => device,
        Err(violation) => return RuleOutcome::Mismatch(violation),
    };
    let shape = match dim::broadcast_shapes(left_shape, right_shape) {
        Ok(shape) => shape,
        Err(violation) => return RuleOutcome::Mismatch(violation),
    };
    constraints.extend(shape.constraints);
    rule::finish(
        Type::Tensor {
            dtype: Box::new(out_dtype),
            shape: shape.result,
            device: out_device,
        },
        constraints,
    )
}

/// Tensor 与标量：dtype 与标量一致，结果保持 Tensor 的 shape/device。
///
/// 标量分支没有 bool dtype 禁令：历史实现只在 Tensor-Tensor 分支检查（bool 标量在
/// 标量操作数判定里已经被拒绝）。
fn tensor_scalar_rule(lhs: &Type, rhs: &Type) -> RuleOutcome {
    let ((
        Type::Tensor {
            dtype,
            shape,
            device,
        },
        scalar,
    )
    | (
        scalar,
        Type::Tensor {
            dtype,
            shape,
            device,
        },
    )) = (lhs, rhs)
    else {
        return RuleOutcome::NotApplicable;
    };

    if !shared::scalar_operand_allowed(scalar) {
        return RuleOutcome::Mismatch(RuleViolation::ScalarOperand {
            scalar: Box::new(scalar.clone()),
            dtype: Box::new(dtype.as_ref().clone()),
            left: Box::new(lhs.clone()),
            right: Box::new(rhs.clone()),
        });
    }
    let mut constraints = Vec::new();
    let out_dtype = match shared::dtype_requirement(dtype, scalar, None, &mut constraints) {
        Ok(dtype) => dtype,
        Err(violation) => return RuleOutcome::Mismatch(violation),
    };
    rule::finish(
        Type::Tensor {
            dtype: Box::new(out_dtype),
            shape: shape.clone(),
            device: device.clone(),
        },
        constraints,
    )
}

/// 低位宽标量规则：只允许 dtype 精确一致；`Scalar` 与 `Any` 保持该 dtype。
fn low_bit_scalar(lhs: &Type, rhs: &Type) -> Option<Type> {
    match (lhs, rhs) {
        (Type::Scalar(left), Type::Scalar(right)) if left == right => Some(Type::Scalar(*left)),
        (Type::Scalar(dtype), Type::Any) | (Type::Any, Type::Scalar(dtype)) => {
            Some(Type::Scalar(*dtype))
        }
        _ => None,
    }
}

/// 普通 `int`/`float` 的数值提升与 `Add` 的字符串拼接。
fn plain_scalar(op: BinaryOp, lhs: &Type, rhs: &Type) -> Option<Type> {
    if shared::is_numeric(lhs) && shared::is_numeric(rhs) {
        return shared::promote_numeric_static(lhs, rhs);
    }
    if matches!(op, BinaryOp::Add) && matches!((lhs, rhs), (Type::String, Type::String)) {
        return Some(Type::String);
    }
    if matches!(op, BinaryOp::Add) && matches!((lhs, rhs), (Type::Bytes, Type::Bytes)) {
        return Some(Type::Bytes);
    }
    None
}
