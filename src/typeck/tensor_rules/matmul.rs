//! `@` 矩阵乘的结果类型规则。
//!
//! - [`tensor_matmul_rule`]：两侧都是 Tensor 时的缩并规则（dtype 一致、device 一致、
//!   缩并内维一致；1D/2D/批量 ≥2D 的秩组合与批量广播），给出结果模板与待求解约束；
//! - [`matmul_type`]：给静态检查器（HIR 检查）的入口，规则需要求解时返回 `None`；
//!   两侧都不是 Tensor 时覆盖列表形式的 `list` 矩阵/向量乘。
//!
//! [`list_matmul_operand`] 是列表形式 list 操作数形态的唯一判定，HM 推断的 list 矩阵乘
//! 分支也使用它。

use crate::common::types::{DimExpr, ShapeType, Type};

use super::dim;
use super::rule::{
    self, ArithmeticContext, DimConstraintKind, RuleConstraint, RuleOutcome, RuleViolation,
};
use super::shared;

/// 静态结果类型；规则不能静态决定时返回 `None`。
pub(super) fn matmul_type(lhs: &Type, rhs: &Type) -> Option<Type> {
    if matches!(lhs, Type::Tensor { .. }) || matches!(rhs, Type::Tensor { .. }) {
        return tensor_matmul_rule(lhs, rhs).static_type();
    }
    list_matmul_type(lhs, rhs)
}

/// 两侧都是 Tensor 时的缩并规则；其余形态返回 `NotApplicable`（调用方另有回落）。
pub(super) fn tensor_matmul_rule(lhs: &Type, rhs: &Type) -> RuleOutcome {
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
        Some(ArithmeticContext::Matmul),
        &mut constraints,
    ) {
        Ok(dtype) => dtype,
        Err(violation) => return RuleOutcome::Mismatch(violation),
    };
    let out_device = match shared::device_requirement(left_device, right_device, &mut constraints) {
        Ok(device) => device,
        Err(violation) => return RuleOutcome::Mismatch(violation),
    };

    // 任一侧 shape 无法排秩时，结果 shape 回落为 `Unranked(None)`（不做形状合一）。
    let (result_shape, shape_constraints) = match (left_shape, right_shape) {
        (ShapeType::Ranked(left_dims), ShapeType::Ranked(right_dims)) => {
            match matmul_ranked(left_dims, right_dims) {
                Ok(ranked) => ranked,
                Err(violation) => return RuleOutcome::Mismatch(violation),
            }
        }
        _ => (Some(ShapeType::Unranked(None)), Vec::new()),
    };
    constraints.extend(shape_constraints);
    let result = match result_shape {
        Some(shape) => Type::Tensor {
            dtype: Box::new(out_dtype),
            shape,
            device: out_device,
        },
        // 1D · 1D 点积：结果就是 dtype 本身。
        None => out_dtype,
    };
    rule::finish(result, constraints)
}

/// 两侧都是 `Ranked` shape 时的秩组合规则。
///
/// 返回 `None` 表示点积（结果就是 dtype），`Some` 表示 Tensor 结果 shape。
fn matmul_ranked(
    left_dims: &[DimExpr],
    right_dims: &[DimExpr],
) -> Result<(Option<ShapeType>, Vec<RuleConstraint>), RuleViolation> {
    let left_shape = ShapeType::Ranked(left_dims.to_vec());
    let right_shape = ShapeType::Ranked(right_dims.to_vec());
    if left_dims.is_empty() || right_dims.is_empty() {
        return Err(RuleViolation::MatmulRankZero {
            left: Box::new(left_shape),
            right: Box::new(right_shape),
        });
    }
    let contract = |left: &DimExpr, right: &DimExpr| {
        contract_dim_constraint(left, right, &left_shape, &right_shape)
    };
    let (left_rank, right_rank) = (left_dims.len(), right_dims.len());
    match (left_rank, right_rank) {
        (1, 1) => {
            let constraints = contract(&left_dims[0], &right_dims[0])?;
            Ok((None, constraints))
        }
        (2, 2) => {
            let constraints = contract(&left_dims[1], &right_dims[0])?;
            let shape = ShapeType::Ranked(vec![left_dims[0].clone(), right_dims[1].clone()]);
            Ok((Some(shape), constraints))
        }
        (2, 1) => {
            let constraints = contract(&left_dims[1], &right_dims[0])?;
            let shape = ShapeType::Ranked(vec![left_dims[0].clone()]);
            Ok((Some(shape), constraints))
        }
        (1, 2) => {
            let constraints = contract(&left_dims[0], &right_dims[0])?;
            let shape = ShapeType::Ranked(vec![right_dims[1].clone()]);
            Ok((Some(shape), constraints))
        }
        // 批量缩并：最后两维是 [m, k1] 与 [k2, n]，前缀批量维按广播规则合并。
        (ra, rb) if ra >= 2 && rb >= 2 => {
            let m = left_dims[ra - 2].clone();
            let k1 = left_dims[ra - 1].clone();
            let k2 = right_dims[rb - 2].clone();
            let n = right_dims[rb - 1].clone();
            let mut constraints = contract(&k1, &k2)?;
            let batch = dim::broadcast_shapes(
                &ShapeType::Ranked(left_dims[..ra - 2].to_vec()),
                &ShapeType::Ranked(right_dims[..rb - 2].to_vec()),
            )?;
            constraints.extend(batch.constraints);
            let ShapeType::Ranked(mut out_dims) = batch.result else {
                unreachable!("批量前缀由 Ranked 构造，广播结果必为 Ranked");
            };
            out_dims.push(m);
            out_dims.push(n);
            Ok((Some(ShapeType::Ranked(out_dims)), constraints))
        }
        _ => Err(RuleViolation::MatmulRankMismatch {
            left: Box::new(left_shape),
            right: Box::new(right_shape),
        }),
    }
}

/// 缩并内维的约束产生：静态相等不产生约束，需要绑定时产生维度相等约束。
fn contract_dim_constraint(
    left: &DimExpr,
    right: &DimExpr,
    left_shape: &ShapeType,
    right_shape: &ShapeType,
) -> Result<Vec<RuleConstraint>, RuleViolation> {
    match dim::contract_dim(left, right) {
        dim::ContractDim::Static => Ok(Vec::new()),
        dim::ContractDim::Constrain => Ok(vec![rule::dim_equality(
            left,
            right,
            DimConstraintKind::Contract {
                left: Box::new(left_shape.clone()),
                right: Box::new(right_shape.clone()),
            },
        )]),
        dim::ContractDim::Mismatch => Err(RuleViolation::ContractDimMismatch {
            left: Box::new(left.clone()),
            right: Box::new(right.clone()),
            left_shape: Box::new(left_shape.clone()),
            right_shape: Box::new(right_shape.clone()),
        }),
    }
}

/// 列表形式 list 矩阵/向量乘的静态结果。
fn list_matmul_type(lhs: &Type, rhs: &Type) -> Option<Type> {
    let (left_rank, left_elem) = list_matmul_operand(lhs)?;
    let (right_rank, right_elem) = list_matmul_operand(rhs)?;
    let scalar = shared::promote_numeric_static(&left_elem, &right_elem)?;
    match (left_rank, right_rank) {
        (1, 1) => Some(scalar),
        (2, 2) => Some(Type::List(Box::new(Type::List(Box::new(scalar))))),
        (2, 1) | (1, 2) => Some(Type::List(Box::new(scalar))),
        _ => None,
    }
}

/// 列表形式 list 矩阵/向量操作数的形态：`list<list<T>>` 是 2 阶，`list<T>` 是 1 阶。
pub(super) fn list_matmul_operand(ty: &Type) -> Option<(usize, Type)> {
    match ty {
        Type::List(inner) => match inner.as_ref() {
            Type::List(elem) => Some((2, (**elem).clone())),
            other => Some((1, other.clone())),
        },
        _ => None,
    }
}
