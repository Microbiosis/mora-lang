//! 规则与求解器的接口。
//!
//! 本模块定义 `tensor_rules` 交给 HM 求解器的数据结构：
//!
//! - 规则（`dim` / `elementwise` / `matmul`）负责判定运算是否成立，给出**结果类型模板**
//!   与**约束列表**。结果模板里可以保留尚未求解的推断元变量（`DimExpr::Var`、
//!   含 `TypeVarId::Meta` 的 dtype、`DeviceType::Var(Meta)`）。
//! - 求解器（`hm::infer`）负责把约束逐条应用到替换表，再用替换表求值结果模板。
//!
//! 规则不直接写替换表，求解器不判断形状/广播/缩并/dtype/device 的代数关系；两边的
//! 分工由本模块的类型体现。
//!
//! 约束有两种：
//!
//! 1. `TypeEq`：两个类型必须合一。dtype 相等、device 相等、维度相等、shape 秩变量
//!    相等都通过这条约束表达——device/维度/shape 的相等在现有合一器里必须通过一个
//!    无内容的 Tensor 载体传递，载体由规则构造，求解器只负责调合一。
//! 2. `RejectBoolArithmetic`：结果 dtype 在应用替换表后不得为 bool。算术运算不接受
//!    布尔张量，这条判定属于 dtype 规则，但只能在元变量求解之后才看得到最终 dtype，
//!    因此以“求解后校验”的形式交给求解器执行。
//!
//! 诊断数据（`RuleViolation`）的字段按需装箱：规则结论会以 `Result` 的 `Err` 形式
//! 传播，装箱后枚举保持小尺寸，避免每次判定都搬运大 payload。

use crate::common::Span;
use crate::common::types::{DeviceType, DimExpr, ShapeType, Type};
use crate::typeck::solver::error::TypeError;

/// 规则结论。
#[derive(Debug, Clone)]
pub enum RuleOutcome {
    /// 规则直接决定结果；没有待求解约束。
    StaticallyKnown(Type),
    /// 规则给出结果模板与待求解约束。
    Constrained(TensorRule),
    /// 规则静态证明该运算不成立。
    Mismatch(RuleViolation),
    /// 规则不覆盖该操作数形态（调用方另有回落路径）。
    NotApplicable,
}

impl RuleOutcome {
    /// 只取静态确定的结果；供没有推断元变量的静态检查器使用。
    pub(crate) fn static_type(self) -> Option<Type> {
        match self {
            RuleOutcome::StaticallyKnown(ty) => Some(ty),
            _ => None,
        }
    }
}

/// 规则给出的结果模板与待求解约束。
#[derive(Debug, Clone)]
pub struct TensorRule {
    /// 结果类型模板；应用完全部约束后由求解器用替换表求值。
    pub result: Type,
    /// 约束按规则给出的顺序应用（顺序与运算的分支顺序一致）。
    pub constraints: Vec<RuleConstraint>,
}

/// 求解器需要应用的一条约束。
#[derive(Debug, Clone, PartialEq)]
pub enum RuleConstraint {
    /// 两个类型必须合一；失败时用 `violation` 生成诊断。
    TypeEq {
        left: Type,
        right: Type,
        violation: Box<RuleViolation>,
    },
    /// 结果 dtype 应用替换表后不得为 bool（算术运算的 dtype 规则）。
    RejectBoolArithmetic {
        dtype: Type,
        context: ArithmeticContext,
    },
}

/// 算术运算上下文：决定 bool dtype 诊断的文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArithmeticContext {
    /// 逐元素二元运算（`+` / `-` / `*` / `/` / `%` / `**`）。
    BinaryOperator,
    /// 矩阵缩并 `@`。
    Matmul,
}

/// 规则违例：规则静态判定失败，或求解约束失败时的诊断依据。
///
/// 诊断文案由规则拥有，求解器只把违例转成 `TypeError`。字段装箱以保持枚举小尺寸。
#[derive(Debug, Clone, PartialEq)]
pub enum RuleViolation {
    /// 两侧 dtype 不一致。
    DTypeMismatch { left: Box<Type>, right: Box<Type> },
    /// 两侧 device 不一致。
    DeviceMismatch {
        left: Box<DeviceType>,
        right: Box<DeviceType>,
    },
    /// 逐元素广播的 shape 不相容。
    BroadcastShapeMismatch {
        left: Box<ShapeType>,
        right: Box<ShapeType>,
    },
    /// shape 的秩变量/形状形态不相容。
    ShapeMismatch {
        left: Box<ShapeType>,
        right: Box<ShapeType>,
    },
    /// `@` 的缩并内维不一致。
    ContractDimMismatch {
        left: Box<DimExpr>,
        right: Box<DimExpr>,
        left_shape: Box<ShapeType>,
        right_shape: Box<ShapeType>,
    },
    /// `@` 的秩组合不在规则表内。
    MatmulRankMismatch {
        left: Box<ShapeType>,
        right: Box<ShapeType>,
    },
    /// `@` 的操作数秩为 0。
    MatmulRankZero {
        left: Box<ShapeType>,
        right: Box<ShapeType>,
    },
    /// 算术运算的 dtype 为 bool。
    BoolDType {
        context: ArithmeticContext,
        dtype: Box<Type>,
    },
    /// Tensor 与标量逐元素运算的标量操作数类型不被接受。
    ScalarOperand {
        scalar: Box<Type>,
        dtype: Box<Type>,
        left: Box<Type>,
        right: Box<Type>,
    },
    /// 随机生成器（`randn` / `rand`）的 dtype 不是浮点类型。
    RandomDType {
        constructor: String,
        dtype: Box<Type>,
    },
    /// 已知维度不在 Mora 的正整数域 `ℤ≥1` 内。
    NonPositiveDimension { value: i64 },
}

impl RuleViolation {
    /// 转成 HM 求解器的统一失败诊断。
    pub fn into_type_error(self, span: Span) -> TypeError {
        let (expected, got) = match &self {
            RuleViolation::DTypeMismatch { left, right } => (
                format!(
                    "matching tensor DType '{}' (use .to(\"{}\") for explicit conversion)",
                    left.name(),
                    left.name()
                ),
                format!("{} and {}", left.name(), right.name()),
            ),
            RuleViolation::DeviceMismatch { left, right } => (
                format!(
                    "tensors on same device '{}' (use .to(\"{}\") to transfer explicitly)",
                    left.as_ref(),
                    left.as_ref()
                ),
                format!("'{}' and '{}'", left.as_ref(), right.as_ref()),
            ),
            RuleViolation::BroadcastShapeMismatch { left, right } => (
                format!("broadcast-compatible tensor shapes (got {})", left.as_ref()),
                format!("{} and {}", left.as_ref(), right.as_ref()),
            ),
            RuleViolation::ShapeMismatch { left, right } => (
                format!("compatible tensor shapes (got {})", left.as_ref()),
                format!("{} and {}", left.as_ref(), right.as_ref()),
            ),
            RuleViolation::ContractDimMismatch {
                left,
                right,
                left_shape,
                right_shape,
            } => (
                format!(
                    "matching contraction inner dimension for '@' (left inner dim is {})",
                    left.as_ref()
                ),
                format!(
                    "{} @ {} ({} != {})",
                    left_shape.as_ref(),
                    right_shape.as_ref(),
                    left.as_ref(),
                    right.as_ref()
                ),
            ),
            RuleViolation::MatmulRankMismatch { left, right } => (
                "compatible tensor ranks for '@' (1D, 2D, or batched >=2D)".to_string(),
                format!("{} @ {}", left.as_ref(), right.as_ref()),
            ),
            RuleViolation::MatmulRankZero { left, right } => (
                "tensors with rank >= 1 for '@'".to_string(),
                format!("{} @ {}", left.as_ref(), right.as_ref()),
            ),
            RuleViolation::BoolDType { context, dtype } => (
                match context {
                    ArithmeticContext::BinaryOperator => {
                        "numeric Tensor DType for arithmetic operator".to_string()
                    }
                    ArithmeticContext::Matmul => {
                        "numeric Tensor DType for '@' matrix contraction".to_string()
                    }
                },
                format!("Tensor<{}>", dtype.name()),
            ),
            RuleViolation::ScalarOperand {
                scalar: _,
                dtype,
                left,
                right,
            } => (
                format!("Tensor or scalar matching DType '{}'", dtype.name()),
                format!("{} and {}", left.name(), right.name()),
            ),
            RuleViolation::RandomDType { constructor, dtype } => (
                format!("floating-point tensor DType for Tensor::{constructor}()"),
                format!("Tensor<{}>", dtype.name()),
            ),
            RuleViolation::NonPositiveDimension { value } => (
                "positive tensor dimension (>= 1)".to_string(),
                format!("dimension {value}"),
            ),
        };
        TypeError::UnificationFailure {
            expected,
            got,
            span: Some(span),
        }
    }
}

/// 结果 dtype 是否为 bool（算术运算的 dtype 判定）。
pub fn dtype_is_bool(dtype: &Type) -> bool {
    dtype.as_dtype().is_some_and(|dtype| dtype.is_bool())
}

/// bool dtype 违例（求解后校验用；`dtype` 是应用替换表后的结果 dtype）。
pub fn bool_dtype_violation(dtype: &Type, context: ArithmeticContext) -> RuleViolation {
    RuleViolation::BoolDType {
        context,
        dtype: Box::new(dtype.clone()),
    }
}

/// dtype 相等约束；供 Tensor 构造器/方法检查复用同一份 dtype 规则与诊断。
pub fn dtype_equality(left: &Type, right: &Type) -> RuleConstraint {
    RuleConstraint::TypeEq {
        left: left.clone(),
        right: right.clone(),
        violation: Box::new(RuleViolation::DTypeMismatch {
            left: Box::new(left.clone()),
            right: Box::new(right.clone()),
        }),
    }
}

/// device 合并规则：左侧为通配 `Any` 时取右侧，否则取左侧。
///
/// 这是 `unify_device_at` 成功分支上的结果选择规则：合一本身由求解器完成，这里只
/// 给出结果 device 的模板。
pub fn device_merge(left: &DeviceType, right: &DeviceType) -> DeviceType {
    if matches!(left, DeviceType::Any) {
        right.clone()
    } else {
        left.clone()
    }
}

/// device 相等约束；供 Tensor 构造器/方法检查复用同一份 device 规则与诊断。
pub fn device_equality(left: &DeviceType, right: &DeviceType) -> RuleConstraint {
    RuleConstraint::TypeEq {
        left: device_carrier(left),
        right: device_carrier(right),
        violation: Box::new(RuleViolation::DeviceMismatch {
            left: Box::new(left.clone()),
            right: Box::new(right.clone()),
        }),
    }
}

/// 维度相等的约束类别：决定求解失败时的诊断。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum DimConstraintKind {
    /// 逐元素广播的某一轴；携带完整 shape 供诊断。
    Broadcast {
        left: Box<ShapeType>,
        right: Box<ShapeType>,
    },
    /// `@` 的缩并内维；携带完整 shape 供诊断。
    Contract {
        left: Box<ShapeType>,
        right: Box<ShapeType>,
    },
}

/// 维度相等约束。device/shape 载体无内容，只把维度 equality 交给合一器处理。
pub(super) fn dim_equality(
    left: &DimExpr,
    right: &DimExpr,
    kind: DimConstraintKind,
) -> RuleConstraint {
    let violation = match kind {
        DimConstraintKind::Broadcast {
            left: left_shape,
            right: right_shape,
        } => RuleViolation::BroadcastShapeMismatch {
            left: left_shape,
            right: right_shape,
        },
        DimConstraintKind::Contract {
            left: left_shape,
            right: right_shape,
        } => RuleViolation::ContractDimMismatch {
            left: Box::new(left.clone()),
            right: Box::new(right.clone()),
            left_shape,
            right_shape,
        },
    };
    RuleConstraint::TypeEq {
        left: dim_carrier(left),
        right: dim_carrier(right),
        violation: Box::new(violation),
    }
}

/// shape 秩变量相等的约束（`Unranked(Some(Meta))` 绑定到另一侧 shape）。
pub(super) fn shape_equality(
    left: &ShapeType,
    right: &ShapeType,
    violation: RuleViolation,
) -> RuleConstraint {
    RuleConstraint::TypeEq {
        left: shape_carrier(left),
        right: shape_carrier(right),
        violation: Box::new(violation),
    }
}

/// 规则在求解后校验 dtype 不得为 bool。
pub(super) fn reject_bool_arithmetic(dtype: &Type, context: ArithmeticContext) -> RuleConstraint {
    RuleConstraint::RejectBoolArithmetic {
        dtype: dtype.clone(),
        context,
    }
}

/// 汇总规则结论：没有约束时是静态结果，否则交求解器。
pub(super) fn finish(result: Type, constraints: Vec<RuleConstraint>) -> RuleOutcome {
    if constraints.is_empty() {
        RuleOutcome::StaticallyKnown(result)
    } else {
        RuleOutcome::Constrained(TensorRule {
            result,
            constraints,
        })
    }
}

// ---------------------------------------------------------------------------
// 合一器载体：现有合一器只对 Type 做合一，device / 单维 shape / shape 秩变量
// 的相等必须通过一个 dtype/shape/device 其余分量无内容的 Tensor 类型表达。
// 载体由规则构造，求解器不感知其内容。
// ---------------------------------------------------------------------------

fn dim_carrier(dim: &DimExpr) -> Type {
    Type::Tensor {
        dtype: Box::new(Type::Any),
        shape: ShapeType::Ranked(vec![dim.clone()]),
        device: DeviceType::Any,
    }
}

fn shape_carrier(shape: &ShapeType) -> Type {
    Type::Tensor {
        dtype: Box::new(Type::Any),
        shape: shape.clone(),
        device: DeviceType::Any,
    }
}

fn device_carrier(device: &DeviceType) -> Type {
    Type::Tensor {
        dtype: Box::new(Type::Any),
        shape: ShapeType::Unranked(None),
        device: device.clone(),
    }
}
