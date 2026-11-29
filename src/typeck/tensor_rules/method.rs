//! `Tensor` 方法调用与切片的静态规则。
//!
//! 规则来源是旧检查器 `hm/infer.rs::infer_tensor_method_call` 与
//! `hm/stage3c.rs::infer_tensor_slice`：形状/dtype/device 的判定与诊断文案全部
//! 留在本模块，HIR 推断只负责把实参类型、可静态读出的字面量与维度表达式交给
//! 规则，并应用规则给出的约束。
//!
//! 纯函数边界：规则不持有推断状态、不铸造类型变量。需要新推断维度（切片长度
//! 未知、to_bytes 的字节数未知等）时，结果模板里放 `DimExpr::Symbolic("_")`
//! 占位，由调用方替换成新的推断维度变量。

use crate::common::omega::{self, SolveResult, VolumeCheck};
use crate::common::types::{DeviceType, DimExpr, DimOp, ShapeType, Type};
use crate::common::{DType, Device, Span};
use crate::typeck::solver::error::TypeError;

use super::assoc::StaticValue;
use super::rule::{self, RuleConstraint};

/// 一个方法/关联函数实参：已解出的类型 + 可静态读出的字面量 + 可读出的维度。
#[derive(Debug, Clone)]
pub struct MethodArg {
    pub ty: Type,
    pub value: Option<StaticValue>,
    /// 实参表达式可读出的单个维度表达式（整数、形状符号、四则组合）。
    pub dim: Option<DimExpr>,
    /// 列表字面量形态的维度列表（reshape/cat 的目标形状）。
    pub dims: Option<Vec<DimExpr>>,
}

impl MethodArg {
    pub fn new(ty: Type) -> Self {
        Self {
            ty,
            value: None,
            dim: None,
            dims: None,
        }
    }

    pub fn literal(ty: Type, value: StaticValue) -> Self {
        Self {
            ty,
            value: Some(value),
            dim: None,
            dims: None,
        }
    }

    pub fn with_dim(mut self, dim: DimExpr) -> Self {
        self.dim = Some(dim);
        self
    }

    pub fn with_dims(mut self, dims: Vec<DimExpr>) -> Self {
        self.dims = Some(dims);
        self
    }

    /// 静态整数值（普通整数与显式位宽整数都算）。
    pub fn as_int(&self) -> Option<i64> {
        match self.value {
            Some(StaticValue::Int(value)) | Some(StaticValue::ScalarInt(value, _)) => Some(value),
            _ => None,
        }
    }

    /// 静态字符串值。
    pub fn as_str(&self) -> Option<&str> {
        match &self.value {
            Some(StaticValue::String(text)) => Some(text.as_str()),
            _ => None,
        }
    }
}

/// 规则结论。
#[derive(Debug, Clone)]
pub enum MethodOutcome {
    /// 规则直接决定结果类型。
    Known(Type),
    /// 结果模板 + 待求解约束。
    Constrained {
        result: Type,
        constraints: Vec<RuleConstraint>,
    },
    /// 规则静态证明调用不成立。
    Invalid(TypeError),
    /// 该方法不在本规则范围内（调用方继续原有查表链）。
    NotApplicable,
}

impl MethodOutcome {
    /// 由通用规则结论转成本方法结论；`Mismatch` 用调用点 span 生成诊断。
    pub fn from_rule_outcome(outcome: super::RuleOutcome, span: Span) -> Self {
        match outcome {
            super::RuleOutcome::StaticallyKnown(ty) => MethodOutcome::Known(ty),
            super::RuleOutcome::Constrained(rule) => MethodOutcome::Constrained {
                result: rule.result,
                constraints: rule.constraints,
            },
            super::RuleOutcome::Mismatch(violation) => {
                MethodOutcome::Invalid(violation.into_type_error(span))
            }
            super::RuleOutcome::NotApplicable => MethodOutcome::NotApplicable,
        }
    }
}

fn known(ty: Type) -> MethodOutcome {
    MethodOutcome::Known(ty)
}

fn constrained(result: Type, constraints: Vec<RuleConstraint>) -> MethodOutcome {
    if constraints.is_empty() {
        MethodOutcome::Known(result)
    } else {
        MethodOutcome::Constrained {
            result,
            constraints,
        }
    }
}

fn invalid(expected: impl Into<String>, got: impl Into<String>, span: Span) -> MethodOutcome {
    MethodOutcome::Invalid(TypeError::UnificationFailure {
        expected: expected.into(),
        got: got.into(),
        span: Some(span),
    })
}

fn arity(expected: usize, actual: usize, span: Span) -> MethodOutcome {
    MethodOutcome::Invalid(TypeError::ArityMismatch {
        expected,
        actual,
        span,
    })
}

fn tensor(dtype: Type, shape: ShapeType, device: DeviceType) -> Type {
    Type::Tensor {
        dtype: Box::new(dtype),
        shape,
        device,
    }
}

fn dim_placeholder() -> DimExpr {
    DimExpr::Symbolic("_".to_string())
}

/// 无参方法的公共形状：接收者的 dtype/shape/device 原样保持。
fn keep_receiver(dtype: &Type, shape: &ShapeType, device: &DeviceType) -> Type {
    tensor(dtype.clone(), shape.clone(), device.clone())
}

fn is_float_dtype(dtype: &Type) -> bool {
    dtype.as_dtype().is_some_and(|dtype| dtype.is_float())
}

/// 开放 dtype（any / 推断元变量 / 失败哨兵）：静态无法判定，不做 DType 拒绝。
fn is_open_dtype(dtype: &Type) -> bool {
    matches!(
        dtype,
        Type::Any | Type::Unknown | Type::Error | Type::TypeVar(_)
    )
}

/// 字面量解析结论：合法值 / 非法字符串 / 非字面量（无法静态判定）。
#[derive(Debug, Clone)]
enum LiteralParse<T> {
    Parsed(Option<T>),
    Invalid(String),
}

/// 解析 dtype 字面量；非字符串字面量视为不可静态判定。
fn literal_dtype(arg: Option<&MethodArg>) -> LiteralParse<Type> {
    let Some(arg) = arg else {
        return LiteralParse::Parsed(None);
    };
    match &arg.value {
        None => LiteralParse::Parsed(None),
        Some(StaticValue::Nil) => LiteralParse::Parsed(None),
        Some(StaticValue::String(name)) => match DType::from_name(name) {
            Some(dtype) => LiteralParse::Parsed(Some(Type::from_dtype(dtype))),
            None => LiteralParse::Invalid(name.clone()),
        },
        _ => LiteralParse::Parsed(None),
    }
}

/// 解析 device 字面量；非字符串字面量视为不可静态判定。
fn literal_device(arg: Option<&MethodArg>) -> LiteralParse<DeviceType> {
    let Some(arg) = arg else {
        return LiteralParse::Parsed(None);
    };
    match &arg.value {
        None => LiteralParse::Parsed(None),
        Some(StaticValue::Nil) => LiteralParse::Parsed(None),
        Some(StaticValue::String(name)) => match Device::parse(name) {
            Ok(device) => LiteralParse::Parsed(Some(DeviceType::Concrete(device))),
            Err(_) => LiteralParse::Invalid(name.clone()),
        },
        _ => LiteralParse::Parsed(None),
    }
}

/// `Tensor` 方法的静态规则入口。
///
/// 收到的是已解析的接收者三元组（dtype/shape/device 已应用替换表）与实参摘要。
pub fn tensor_method_rule(
    receiver: &Type,
    method: &str,
    args: &[MethodArg],
    span: Span,
) -> MethodOutcome {
    let Type::Tensor {
        dtype,
        shape,
        device,
    } = receiver
    else {
        return MethodOutcome::NotApplicable;
    };
    let dtype = dtype.as_ref().clone();
    let shape = shape.clone();
    let device = device.clone();
    let keep = || keep_receiver(&dtype, &shape, &device);

    match method {
        "shape" | "ndim" | "rank" | "numel" | "nbytes" | "byte_len" | "storage_id" | "len"
        | "dtype" | "device" | "is_contiguous" | "requires_grad" | "is_vram_resident" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            match method {
                "shape" => known(Type::List(Box::new(Type::Int))),
                "dtype" | "device" => known(Type::String),
                "is_contiguous" | "requires_grad" | "is_vram_resident" => known(Type::Bool),
                _ => known(Type::Int),
            }
        }
        "contiguous" | "abs" | "sqrt" | "exp" | "ln" | "log" | "sin" | "cos" | "relu" | "gelu"
        | "silu" | "tanh" | "sigmoid" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            known(keep())
        }
        "softmax" | "log_softmax" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            if !is_float_dtype(&dtype) && !is_open_dtype(&dtype) {
                return invalid(
                    format!("floating-point tensor DType for {method}()"),
                    dtype.name(),
                    span,
                );
            }
            known(keep())
        }
        "rms_norm" | "layer_norm" => {
            if args.len() > 1 {
                return arity(1, args.len(), span);
            }
            if !is_float_dtype(&dtype) && !is_open_dtype(&dtype) {
                return invalid(
                    format!("floating-point tensor DType for {method}()"),
                    dtype.name(),
                    span,
                );
            }
            known(keep())
        }
        "with_grad" => {
            if args.len() > 1 {
                return arity(1, args.len(), span);
            }
            let mut constraints = Vec::new();
            if let Some(arg) = args.first()
                && !matches!(arg.ty, Type::Error)
            {
                constraints.push(RuleConstraint::TypeEq {
                    left: arg.ty.clone(),
                    right: Type::Bool,
                    violation: Box::new(
                        crate::typeck::tensor_rules::RuleViolation::DTypeMismatch {
                            left: Box::new(arg.ty.clone()),
                            right: Box::new(Type::Bool),
                        },
                    ),
                });
            }
            constrained(keep(), constraints)
        }
        "sum" | "max" | "min" | "item" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            if method == "item"
                && let ShapeType::Ranked(dims) = &shape
                && dims.iter().all(|dim| matches!(dim, DimExpr::Known(_)))
            {
                let numel: usize = dims
                    .iter()
                    .map(|dim| match dim {
                        DimExpr::Known(n) => *n,
                        _ => 1,
                    })
                    .product();
                if numel != 1 {
                    return invalid(
                        "1-element tensor for .item()".to_string(),
                        format!("shape {shape} ({numel} elements)"),
                        span,
                    );
                }
            }
            known(dtype)
        }
        "mean" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            known(if is_float_dtype(&dtype) {
                dtype
            } else {
                Type::Float
            })
        }
        "to_list" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            known(Type::List(Box::new(Type::Any)))
        }
        "to_bytes" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            known(tensor(
                Type::Scalar(DType::U8),
                ShapeType::Ranked(vec![dim_placeholder()]),
                DeviceType::Concrete(Device::Cpu),
            ))
        }
        "to_utf8" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            if let Some(dtype) = dtype.as_dtype()
                && dtype != DType::U8
            {
                return invalid(
                    "Tensor<u8> for .to_utf8()".to_string(),
                    format!("Tensor<{}>", dtype.short_name()),
                    span,
                );
            }
            known(Type::String)
        }
        "reshape" => reshape_rule(&dtype, &shape, &device, args, span),
        "transpose" => transpose_rule(&dtype, &shape, &device, args, span),
        "to_dtype" => {
            if args.len() != 1 {
                return arity(1, args.len(), span);
            }
            match literal_dtype(args.first()) {
                LiteralParse::Parsed(dtype_arg) => {
                    known(tensor(dtype_arg.unwrap_or(Type::Any), shape, device))
                }
                LiteralParse::Invalid(value) => MethodOutcome::Invalid(TypeError::InvalidLiteral {
                    what: "tensor dtype".to_string(),
                    value,
                    span: Some(span),
                }),
            }
        }
        "to_device" => {
            if args.len() != 1 {
                return arity(1, args.len(), span);
            }
            match literal_device(args.first()) {
                LiteralParse::Parsed(device_arg) => {
                    known(tensor(dtype, shape, device_arg.unwrap_or(DeviceType::Any)))
                }
                LiteralParse::Invalid(value) => MethodOutcome::Invalid(TypeError::InvalidLiteral {
                    what: "tensor device".to_string(),
                    value,
                    span: Some(span),
                }),
            }
        }
        "to" => {
            if args.is_empty() || args.len() > 2 {
                return arity(1, args.len(), span);
            }
            let mut next_dtype = dtype;
            let mut next_device = device;
            for arg in args {
                if let Some(text) = arg.as_str() {
                    if let Some(parsed) = DType::from_name(text) {
                        next_dtype = Type::from_dtype(parsed);
                    } else if let Ok(parsed) = Device::parse(text) {
                        next_device = DeviceType::Concrete(parsed);
                    } else {
                        return MethodOutcome::Invalid(TypeError::InvalidLiteral {
                            what: "tensor dtype or device".to_string(),
                            value: text.to_string(),
                            span: Some(span),
                        });
                    }
                } else {
                    // 非字面量目标：结果 device 保持开放，交叉设备安全由后续约束保证。
                    next_device = DeviceType::Concrete(Device::Cpu);
                }
            }
            known(tensor(next_dtype, shape, next_device))
        }
        "fill_" => inplace_value_rule(&dtype, &shape, &device, method, args, span),
        "add_" | "mul_" => inplace_value_rule(&dtype, &shape, &device, method, args, span),
        _ => MethodOutcome::NotApplicable,
    }
}

/// `reshape`：目标维度可读时检查体积守恒并给出精确形状。
fn reshape_rule(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    args: &[MethodArg],
    span: Span,
) -> MethodOutcome {
    if args.is_empty() {
        return arity(1, 0, span);
    }
    let target_dims = if args.len() == 1 {
        match (&args[0].dims, &args[0].dim) {
            (Some(dims), _) => Some(dims.clone()),
            (None, Some(dim)) => Some(vec![dim.clone()]),
            (None, None) => None,
        }
    } else {
        let mut dims = Vec::with_capacity(args.len());
        for arg in args {
            match &arg.dim {
                Some(dim) => dims.push(dim.clone()),
                None => return reshape_unknown(dtype, device),
            }
        }
        Some(dims)
    };
    let Some(target_dims) = target_dims else {
        return reshape_unknown(dtype, device);
    };
    if let ShapeType::Ranked(cur_dims) = shape
        && let VolumeCheck::ProvablyUnequal {
            lhs_residual,
            rhs_residual,
        } = omega::check_reshape_volume(cur_dims, &target_dims)
    {
        return MethodOutcome::Invalid(TypeError::UnsatisfiedDimConstraint {
            constraint: format!(
                "volume({shape}) == volume({})",
                ShapeType::Ranked(target_dims)
            ),
            context: format!(
                "reshape volume mismatch (reduced `{lhs_residual}` != `{rhs_residual}`)"
            ),
            span: Some(span),
        });
    }
    known(tensor(
        dtype.clone(),
        ShapeType::Ranked(target_dims),
        device.clone(),
    ))
}

fn reshape_unknown(dtype: &Type, device: &DeviceType) -> MethodOutcome {
    known(tensor(
        dtype.clone(),
        ShapeType::Unranked(None),
        device.clone(),
    ))
}

/// `transpose`：秩 >= 2；轴是静态整数时精确交换两维。
fn transpose_rule(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    args: &[MethodArg],
    span: Span,
) -> MethodOutcome {
    if args.len() > 2 {
        return arity(2, args.len(), span);
    }
    let ShapeType::Ranked(cur_dims) = shape else {
        return known(tensor(dtype.clone(), shape.clone(), device.clone()));
    };
    if cur_dims.len() < 2 {
        return invalid(
            "tensor with rank >= 2 for transpose()".to_string(),
            format!("rank {} ({shape})", cur_dims.len()),
            span,
        );
    }
    let rank = cur_dims.len() as i64;
    let resolve_axis =
        |arg: Option<&MethodArg>, default: usize| -> Result<Option<usize>, MethodOutcome> {
            match arg {
                None => Ok(Some(default)),
                Some(arg) => {
                    let Some(raw) = arg.as_int() else {
                        return Ok(None);
                    };
                    let adjusted = if raw < 0 { raw + rank } else { raw };
                    if adjusted < 0 || adjusted >= rank {
                        return Err(invalid(
                            format!("transpose axis within [-{rank}, {})", rank - 1),
                            format!("axis {raw}"),
                            span,
                        ));
                    }
                    Ok(Some(adjusted as usize))
                }
            }
        };
    let axis0 = match resolve_axis(args.first(), cur_dims.len() - 2) {
        Ok(axis) => axis,
        Err(outcome) => return outcome,
    };
    let axis1 = match resolve_axis(args.get(1), cur_dims.len() - 1) {
        Ok(axis) => axis,
        Err(outcome) => return outcome,
    };
    match (axis0, axis1) {
        (Some(axis0), Some(axis1)) => {
            let mut swapped = cur_dims.clone();
            swapped.swap(axis0, axis1);
            known(tensor(
                dtype.clone(),
                ShapeType::Ranked(swapped),
                device.clone(),
            ))
        }
        _ => known(tensor(
            dtype.clone(),
            ShapeType::Unranked(None),
            device.clone(),
        )),
    }
}

/// 原位修改方法（fill_/add_/mul_）：操作数必须与接收者 dtype（与 device/shape）一致。
fn inplace_value_rule(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    method: &str,
    args: &[MethodArg],
    span: Span,
) -> MethodOutcome {
    if args.len() != 1 {
        return arity(1, args.len(), span);
    }
    let mut constraints = vec![rule::dtype_equality(dtype, &args[0].ty)];
    if method != "fill_"
        && let Type::Tensor {
            dtype: operand_dtype,
            shape: operand_shape,
            device: operand_device,
        } = &args[0].ty
    {
        constraints.push(rule::device_equality(device, operand_device));
        let _ = operand_dtype;
        constraints.push(RuleConstraint::TypeEq {
            left: tensor(dtype.clone(), shape.clone(), device.clone()),
            right: tensor(dtype.clone(), operand_shape.clone(), device.clone()),
            violation: Box::new(crate::typeck::tensor_rules::RuleViolation::ShapeMismatch {
                left: Box::new(shape.clone()),
                right: Box::new(operand_shape.clone()),
            }),
        });
    }
    constrained(keep_receiver(dtype, shape, device), constraints)
}

/// 切片轴（HIR 轴已经翻成维度表达式；无法静态读出时为 None）。
#[derive(Debug, Clone)]
pub enum SliceAxisRule {
    Index {
        dim: Option<DimExpr>,
    },
    Range {
        start: Option<DimExpr>,
        stop: Option<DimExpr>,
        step: Option<i64>,
    },
    Ellipsis,
    NewAxis,
}

/// `t[...]` 的 Tensor 切片规则：索引去轴、区间保留轴、静态越界/空切片报错。
pub fn tensor_slice_rule(receiver: &Type, axes: &[SliceAxisRule], span: Span) -> MethodOutcome {
    let Type::Tensor {
        dtype,
        shape,
        device,
    } = receiver
    else {
        return MethodOutcome::NotApplicable;
    };
    let ShapeType::Ranked(dims) = shape else {
        return known(tensor(
            dtype.as_ref().clone(),
            ShapeType::Unranked(None),
            device.clone(),
        ));
    };
    let mut ellipsis_pos: Option<usize> = None;
    let mut consumed = 0usize;
    for (index, axis) in axes.iter().enumerate() {
        match axis {
            SliceAxisRule::Ellipsis => {
                if ellipsis_pos.is_some() {
                    return invalid(
                        "at most one ellipsis (...) in tensor slice".to_string(),
                        "multiple ellipses".to_string(),
                        span,
                    );
                }
                ellipsis_pos = Some(index);
            }
            SliceAxisRule::NewAxis => {}
            SliceAxisRule::Index { .. } | SliceAxisRule::Range { .. } => consumed += 1,
        }
    }
    if consumed > dims.len() {
        return invalid(
            format!(
                "at most {} slice axes for rank-{} tensor ({shape})",
                dims.len(),
                dims.len()
            ),
            format!("{consumed} slice axes"),
            span,
        );
    }
    let expand_count = if ellipsis_pos.is_some() {
        dims.len() - consumed
    } else {
        0
    };
    let mut out_dims: Vec<DimExpr> = Vec::new();
    let mut src_axis = 0usize;
    for axis in axes {
        match axis {
            SliceAxisRule::Ellipsis => {
                for _ in 0..expand_count {
                    out_dims.push(dims[src_axis].clone());
                    src_axis += 1;
                }
            }
            SliceAxisRule::NewAxis => out_dims.push(DimExpr::Known(1)),
            SliceAxisRule::Index { dim } => {
                let axis_dim = &dims[src_axis];
                if let (DimExpr::Known(n), Some(DimExpr::Known(k))) = (axis_dim, dim) {
                    let n = *n as i64;
                    let k = *k as i64;
                    if k < -n || k >= n {
                        return invalid(
                            format!(
                                "slice index in range -{n}..{n} for axis {src_axis} of size {n}"
                            ),
                            format!("index {k} out of bounds"),
                            span,
                        );
                    }
                }
                if let Some(index_dim) = dim
                    && let Some(context) = symbolic_index_out_of_bounds(axis_dim, index_dim)
                {
                    return MethodOutcome::Invalid(TypeError::UnsatisfiedDimConstraint {
                        constraint: format!("0 <= {index_dim} < {axis_dim}"),
                        context,
                        span: Some(span),
                    });
                }
                src_axis += 1;
            }
            SliceAxisRule::Range { start, stop, step } => {
                let axis_dim = &dims[src_axis];
                match slice_axis_len(axis_dim, start.as_ref(), stop.as_ref(), *step, span) {
                    Ok(dim) => out_dims.push(dim),
                    Err(outcome) => return outcome,
                }
                src_axis += 1;
            }
        }
    }
    while src_axis < dims.len() {
        out_dims.push(dims[src_axis].clone());
        src_axis += 1;
    }
    if out_dims.is_empty() {
        return known(dtype.as_ref().clone());
    }
    known(tensor(
        dtype.as_ref().clone(),
        ShapeType::Ranked(out_dims),
        device.clone(),
    ))
}

/// 符号索引的静态越界判定：在正维度前导下能证明 `index >= dim` 时拒绝。
fn symbolic_index_out_of_bounds(axis_dim: &DimExpr, index: &DimExpr) -> Option<String> {
    let axis_affine = omega::AffineExpr::from_dim(axis_dim)?;
    let index_affine = omega::AffineExpr::from_dim(index)?;
    let context = omega::positive_dim_context(&[axis_dim, index]);
    if context.entails_le(&axis_affine, &index_affine) == SolveResult::True {
        Some(format!(
            "symbolic index `{index}` is provably out of bounds for axis of size `{axis_dim}`"
        ))
    } else {
        None
    }
}

/// 区间切片的输出维度：静态整数按 Python 语义计算，符号边界用 omega 证明后取差。
fn slice_axis_len(
    axis_dim: &DimExpr,
    start: Option<&DimExpr>,
    stop: Option<&DimExpr>,
    step: Option<i64>,
    span: Span,
) -> Result<DimExpr, MethodOutcome> {
    if step == Some(0) {
        return Err(MethodOutcome::Invalid(TypeError::InvalidLiteral {
            what: "slice step (cannot be 0)".to_string(),
            value: "0".to_string(),
            span: Some(span),
        }));
    }
    if step.is_some_and(|step| step != 1) {
        return Ok(dim_placeholder());
    }
    // 轴长与两侧边界都是静态整数（或省略）时按 Python 语义直接算长度。
    let static_int = |dim: Option<&DimExpr>| match dim {
        None => Some(None),
        Some(DimExpr::Known(n)) => Some(Some(*n as i64)),
        _ => None,
    };
    if let DimExpr::Known(n) = axis_dim
        && let (Some(start), Some(stop)) = (static_int(start), static_int(stop))
    {
        return Ok(DimExpr::Known(static_slice_len(*n, start, stop)));
    }
    if start.is_none() && stop.is_none() {
        return Ok(axis_dim.clone());
    }
    // 单侧符号边界（S1: / :S1）的结果长度是 axis_dim 与符号量的差/和，
    // 这里没有可证的静态结论，交给上层保持未定形状。
    let (Some(start), Some(stop)) = (start, stop) else {
        return Ok(dim_placeholder());
    };
    let (Some(axis_affine), Some(start_affine), Some(stop_affine)) = (
        omega::AffineExpr::from_dim(axis_dim),
        omega::AffineExpr::from_dim(start),
        omega::AffineExpr::from_dim(stop),
    ) else {
        return Ok(dim_placeholder());
    };
    let context = omega::positive_dim_context(&[axis_dim, start, stop]);
    // 区间长度 = max(stop - start, 0)：stop <= start 时区间可证为空。
    if context.entails_le(&stop_affine, &start_affine) == SolveResult::True {
        return Err(MethodOutcome::Invalid(
            TypeError::UnsatisfiedDimConstraint {
                constraint: format!("{start} < {stop}"),
                context: format!("tensor slice of axis of size {axis_dim} is provably empty"),
                span: Some(span),
            },
        ));
    }
    if context.entails_in_bounds(&start_affine, &stop_affine) == SolveResult::True
        && context.entails_le(&stop_affine, &axis_affine) == SolveResult::True
    {
        return Ok(
            DimExpr::BinOp(DimOp::Sub, Box::new(stop.clone()), Box::new(start.clone())).simplify(),
        );
    }
    Ok(dim_placeholder())
}

fn static_slice_len(dim_len: usize, start: Option<i64>, stop: Option<i64>) -> usize {
    let n = dim_len as i64;
    let mut start = start.unwrap_or(0);
    let mut stop = stop.unwrap_or(n);
    if start < 0 {
        start += n;
    }
    if stop < 0 {
        stop += n;
    }
    let start = start.clamp(0, n);
    let stop = stop.clamp(0, n);
    stop.saturating_sub(start) as usize
}
/// `Tensor::cat([t0, t1, ...], axis?)` 的静态形状规则。
///
/// 非 cat 轴的维度必须一致（静态可判时直接报 UnsatisfiedDimConstraint，符号维度
/// 产生相等约束）；cat 轴的输出维度是各元素该轴的符号和。
pub fn tensor_cat_rule(elements: &[Type], axis: Option<&MethodArg>, span: Span) -> MethodOutcome {
    if elements.is_empty() {
        return MethodOutcome::Invalid(TypeError::ArityMismatch {
            expected: 1,
            actual: 0,
            span,
        });
    }
    let axis_value = match axis {
        None => 0,
        Some(arg) => match arg.as_int() {
            Some(value) => value,
            None => {
                // 轴不是字面量：结果形状无法静态给出，保留 Unranked。
                let first = &elements[0];
                let Type::Tensor { dtype, device, .. } = first else {
                    return MethodOutcome::NotApplicable;
                };
                return known(tensor(
                    dtype.as_ref().clone(),
                    ShapeType::Unranked(None),
                    device.clone(),
                ));
            }
        },
    };
    let mut tensors = Vec::with_capacity(elements.len());
    let mut indeterminate = None;
    for element in elements {
        let Type::Tensor {
            dtype,
            shape,
            device,
        } = element
        else {
            // 元素类型未知（any / 推断元变量 / 未覆盖构造）：结果形状不可静态给出。
            if matches!(
                element,
                Type::Any | Type::Unknown | Type::Error | Type::TypeVar(_)
            ) {
                indeterminate = Some(element.clone());
                continue;
            }
            return invalid(
                "all Tensor::cat arguments are tensors".to_string(),
                element.name(),
                span,
            );
        };
        tensors.push((dtype.as_ref().clone(), shape.clone(), device.clone()));
    }
    if let Some(unknown) = indeterminate {
        return known(Type::Tensor {
            dtype: Box::new(if matches!(unknown, Type::TypeVar(_)) {
                unknown
            } else {
                Type::Any
            }),
            shape: ShapeType::Unranked(None),
            device: DeviceType::Any,
        });
    }
    let (base_dtype, base_shape, base_device) = tensors[0].clone();
    let mut constraints = Vec::new();
    for (dtype, _shape, device) in tensors.iter().skip(1) {
        constraints.push(rule::dtype_equality(&base_dtype, dtype));
        constraints.push(rule::device_equality(&base_device, device));
    }
    let ShapeType::Ranked(base_dims) = &base_shape else {
        return constrained(
            tensor(base_dtype, ShapeType::Unranked(None), base_device),
            constraints,
        );
    };
    let rank = base_dims.len() as i64;
    let normalized_axis = if axis_value < 0 {
        axis_value + rank
    } else {
        axis_value
    };
    if normalized_axis < 0 || normalized_axis >= rank {
        return MethodOutcome::Invalid(TypeError::UnsatisfiedDimConstraint {
            constraint: format!("0 <= axis < {rank}"),
            context: format!("cat axis {axis_value} is out of bounds for rank {rank}"),
            span: Some(span),
        });
    }
    let axis_index = normalized_axis as usize;
    let mut out_dims = base_dims.clone();
    for (dtype, shape, _device) in tensors.iter().skip(1) {
        let _ = dtype;
        let ShapeType::Ranked(dims) = shape else {
            return constrained(
                tensor(
                    base_dtype.clone(),
                    ShapeType::Unranked(None),
                    base_device.clone(),
                ),
                constraints,
            );
        };
        if dims.len() != base_dims.len() {
            return invalid(
                format!("tensors of equal rank for Tensor::cat (rank {rank})"),
                format!("rank {} vs rank {}", base_dims.len(), dims.len()),
                span,
            );
        }
        for (index, (left, right)) in base_dims.iter().zip(dims.iter()).enumerate() {
            if index == axis_index {
                continue;
            }
            match (left, right) {
                (DimExpr::Known(a), DimExpr::Known(b)) if a != b => {
                    return MethodOutcome::Invalid(TypeError::UnsatisfiedDimConstraint {
                        constraint: format!(
                            "cat axis {axis_index}: non-cat axis {index} must match ({a} == {b})"
                        ),
                        context: format!("Tensor::cat non-cat axis mismatch: {left} != {right}"),
                        span: Some(span),
                    });
                }
                (left, right) if left != right => {
                    constraints.push(super::rule::dim_equality(
                        left,
                        right,
                        super::rule::DimConstraintKind::Broadcast {
                            left: Box::new(base_shape.clone()),
                            right: Box::new(shape.clone()),
                        },
                    ));
                }
                _ => {}
            }
        }
        out_dims[axis_index] = DimExpr::BinOp(
            DimOp::Add,
            Box::new(out_dims[axis_index].clone()),
            Box::new(dims[axis_index].clone()),
        )
        .simplify();
    }
    constrained(
        tensor(base_dtype, ShapeType::Ranked(out_dims), base_device),
        constraints,
    )
}
