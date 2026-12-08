//! 维度与形状代数：逐元素广播、`@` 缩并内维的判定。
//!
//! 规则给出两种结论：静态可直接决定的维度，或需要在求解器里把两侧维度合一的约束。
//! 判定只在这里实现一次——静态检查器与 HM 推断走同一份代码。

use crate::common::types::{DimExpr, DimOp, ShapeType, TypeVarId};

use super::assoc::StaticValue;
use super::rule::{self, DimConstraintKind, RuleConstraint, RuleViolation};
use super::shared::dim_has_meta_var;

/// 单轴广播的判定结论。
enum BroadcastAxis {
    /// 结果轴静态确定。
    Static(DimExpr),
    /// 两侧维度需要由求解器合一，结果轴取左侧（应用替换表后得到）。
    Constrain,
    /// 静态证明不可广播。
    Mismatch,
}

/// 单轴广播规则（逐轴分支顺序与原合一实现一致）：
///
/// 1. 任一侧为 `Known(1)`：取另一侧（不做合一）；
/// 2. 两侧相等或 `omega` 等价：取左侧；
/// 3. 任一侧为通配符号 `"_"`：取另一侧；
/// 4. 含推断元变量或算术表达式：交求解器合一；
/// 5. 其余静态组合不可广播。
fn broadcast_axis(left: &DimExpr, right: &DimExpr) -> BroadcastAxis {
    if matches!(left, DimExpr::Known(1)) {
        return BroadcastAxis::Static(right.clone());
    }
    if matches!(right, DimExpr::Known(1)) {
        return BroadcastAxis::Static(left.clone());
    }
    if left == right || crate::common::omega::dims_equiv(left, right) {
        return BroadcastAxis::Static(left.clone());
    }
    if let (DimExpr::Symbolic(symbol), other) | (other, DimExpr::Symbolic(symbol)) = (left, right)
        && symbol == "_"
    {
        return BroadcastAxis::Static(other.clone());
    }
    if needs_solver_binding(left) || needs_solver_binding(right) {
        return BroadcastAxis::Constrain;
    }
    BroadcastAxis::Mismatch
}

/// 该维度是否需要求解器写回替换表：含元变量或算术表达式。
fn needs_solver_binding(dim: &DimExpr) -> bool {
    matches!(dim, DimExpr::Var(_) | DimExpr::BinOp(..))
}

/// 广播后的结果 shape 与待求解约束。
pub(super) struct ShapeBroadcast {
    /// 结果 shape 模板；含被约束的维度时由求解器应用替换表后求值。
    pub result: ShapeType,
    /// 待求解的维度约束。
    pub constraints: Vec<RuleConstraint>,
}

/// 逐元素广播的 shape 规则。
pub(super) fn broadcast_shapes(
    left: &ShapeType,
    right: &ShapeType,
) -> Result<ShapeBroadcast, RuleViolation> {
    match (left, right) {
        (ShapeType::Ranked(left_dims), ShapeType::Ranked(right_dims)) => {
            let max_rank = left_dims.len().max(right_dims.len());
            let mut out_dims = Vec::with_capacity(max_rank);
            let mut constraints = Vec::new();
            for axis in 0..max_rank {
                let left_dim = if axis < max_rank - left_dims.len() {
                    DimExpr::Known(1)
                } else {
                    left_dims[axis - (max_rank - left_dims.len())].clone()
                };
                let right_dim = if axis < max_rank - right_dims.len() {
                    DimExpr::Known(1)
                } else {
                    right_dims[axis - (max_rank - right_dims.len())].clone()
                };
                match broadcast_axis(&left_dim, &right_dim) {
                    BroadcastAxis::Static(dim) => out_dims.push(dim),
                    BroadcastAxis::Constrain => {
                        constraints.push(rule::dim_equality(
                            &left_dim,
                            &right_dim,
                            DimConstraintKind::Broadcast {
                                left: Box::new(left.clone()),
                                right: Box::new(right.clone()),
                            },
                        ));
                        // 结果轴模板取左侧；约束求解后由替换表求值。
                        out_dims.push(left_dim);
                    }
                    BroadcastAxis::Mismatch => {
                        return Err(RuleViolation::BroadcastShapeMismatch {
                            left: Box::new(left.clone()),
                            right: Box::new(right.clone()),
                        });
                    }
                }
            }
            Ok(ShapeBroadcast {
                result: ShapeType::Ranked(out_dims),
                constraints,
            })
        }
        // 任一侧秩未知：结果取另一侧。
        (ShapeType::Unranked(None), other) | (other, ShapeType::Unranked(None)) => {
            Ok(ShapeBroadcast {
                result: other.clone(),
                constraints: Vec::new(),
            })
        }
        // 同一 shape 变量：保持原样。
        (ShapeType::Unranked(Some(left_var)), ShapeType::Unranked(Some(right_var)))
            if left_var == right_var =>
        {
            Ok(ShapeBroadcast {
                result: left.clone(),
                constraints: Vec::new(),
            })
        }
        // 标量 `[]` 或全单位维 `[1, ..., 1]` 张量与任意刚性秩变量 `S` 广播：
        // 在标准广播语义下对任意形状 `S` 均恒成立，结果保持 `S`。
        (s @ ShapeType::Unranked(Some(TypeVarId::Rigid(_))), ShapeType::Ranked(unit_dims))
        | (ShapeType::Ranked(unit_dims), s @ ShapeType::Unranked(Some(TypeVarId::Rigid(_))))
            if unit_dims.iter().all(|d| matches!(d, DimExpr::Known(1))) =>
        {
            Ok(ShapeBroadcast {
                result: s.clone(),
                constraints: Vec::new(),
            })
        }
        // 一侧是推断形状变量：交求解器把两者合一，结果模板取左侧。
        (ShapeType::Unranked(Some(TypeVarId::Meta(_))), _)
        | (_, ShapeType::Unranked(Some(TypeVarId::Meta(_)))) => {
            let constraint = rule::shape_equality(
                left,
                right,
                RuleViolation::ShapeMismatch {
                    left: Box::new(left.clone()),
                    right: Box::new(right.clone()),
                },
            );
            Ok(ShapeBroadcast {
                result: left.clone(),
                constraints: vec![constraint],
            })
        }
        _ => Err(RuleViolation::ShapeMismatch {
            left: Box::new(left.clone()),
            right: Box::new(right.clone()),
        }),
    }
}

/// 缩并内维的判定结论。
pub(super) enum ContractDim {
    /// 静态相等。
    Static,
    /// 需要求解器合一。
    Constrain,
    /// 静态证明不相等。
    Mismatch,
}

/// `@` 缩并内维规则：
///
/// 先化简再比较；通配符号 `"_"` 与任意维度相容；含推断元变量的维度交求解器合一；
/// 其余静态组合按 `omega` 等价性判定。
pub(super) fn contract_dim(left: &DimExpr, right: &DimExpr) -> ContractDim {
    let left = left.simplify();
    let right = right.simplify();
    if left == right {
        return ContractDim::Static;
    }
    match (&left, &right) {
        (DimExpr::Known(left), DimExpr::Known(right)) => {
            return if left == right {
                ContractDim::Static
            } else {
                ContractDim::Mismatch
            };
        }
        (DimExpr::Symbolic(left), DimExpr::Symbolic(right)) => {
            return if left == right || left == "_" || right == "_" {
                ContractDim::Static
            } else {
                ContractDim::Mismatch
            };
        }
        (DimExpr::Symbolic(symbol), _) | (_, DimExpr::Symbolic(symbol)) if symbol == "_" => {
            return ContractDim::Static;
        }
        // 元变量维度必须绑定，纯规则不接单。
        (DimExpr::Var(_), _) | (_, DimExpr::Var(_)) => return ContractDim::Constrain,
        _ => {}
    }
    if dim_has_meta_var(&left) || dim_has_meta_var(&right) {
        return ContractDim::Constrain;
    }
    if crate::common::omega::dims_equiv(&left, &right) {
        ContractDim::Static
    } else {
        ContractDim::Mismatch
    }
}

/// 已知整数维度是否违反 Mora 的正整数域 `ℤ≥1`。
pub(crate) fn non_positive_dimension_violation(value: i64) -> Option<RuleViolation> {
    (value < 1).then_some(RuleViolation::NonPositiveDimension { value })
}

fn non_positive_float_dimension_violation(value: f64) -> Option<RuleViolation> {
    (value <= 0.0).then(|| RuleViolation::NonPositiveDimension {
        value: if value.is_finite() {
            value.trunc() as i64
        } else {
            0
        },
    })
}

/// 静态字面量维度的正整数域校验；浮点维度也按同一域拒绝。
pub(crate) fn static_value_dimension_violation(value: &StaticValue) -> Option<RuleViolation> {
    match value {
        StaticValue::Int(value) | StaticValue::ScalarInt(value, _) => {
            non_positive_dimension_violation(*value)
        }
        StaticValue::Float(value) | StaticValue::ScalarFloat(value, _) => {
            non_positive_float_dimension_violation(*value)
        }
        StaticValue::List(items) => items.iter().find_map(static_value_dimension_violation),
        _ => None,
    }
}

/// 求出完全由常量构成的维度值；符号/推断维度保持开放。
fn known_dimension_value(dim: &DimExpr) -> Option<i64> {
    match dim {
        DimExpr::Known(value) => i64::try_from(*value).ok(),
        DimExpr::Symbolic(_) | DimExpr::Var(_) => None,
        DimExpr::BinOp(op, left, right) => {
            let left = known_dimension_value(left)?;
            let right = known_dimension_value(right)?;
            match op {
                DimOp::Add => left.checked_add(right),
                DimOp::Sub => left.checked_sub(right),
                DimOp::Mul => left.checked_mul(right),
                DimOp::Div => left.checked_div(right),
            }
        }
    }
}

/// 静态维度表达式的正整数域校验；符号/推断维度保持开放。
pub(crate) fn dim_expr_violation(dim: &DimExpr) -> Option<RuleViolation> {
    let value = known_dimension_value(&dim.simplify())?;
    non_positive_dimension_violation(value)
}

/// 静态 shape 的正整数域校验；首个非法维度拥有诊断。
pub(crate) fn shape_violation(shape: &ShapeType) -> Option<RuleViolation> {
    let ShapeType::Ranked(dims) = shape else {
        return None;
    };
    dims.iter().find_map(dim_expr_violation)
}
