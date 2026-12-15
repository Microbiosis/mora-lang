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
use crate::typeck::solver::HMInference;
use crate::typeck::solver::error::TypeError;

use super::assoc::StaticValue;
use super::rule::{self, RuleConstraint};

/// 一个方法/关联函数实参：已解出的类型 + 可静态读出的字面量 + 可读出的维度 + 静态 dtype/device 见证。
#[derive(Debug, Clone)]
pub struct MethodArg {
    pub ty: Type,
    pub value: Option<StaticValue>,
    /// 实参表达式可读出的单个维度表达式（整数、形状符号、四则组合）。
    pub dim: Option<DimExpr>,
    /// 列表字面量形态的维度列表（reshape/cat 的目标形状）。
    pub dims: Option<Vec<DimExpr>>,
    /// 静态 dtype 见证（如 `unpack` 绑定的 `D` 或 `x.dtype()`）。
    pub dtype_override: Option<Type>,
    /// 静态 device 见证（如 `unpack` 绑定的 `Dev` 或 `x.device()`）。
    pub device_override: Option<DeviceType>,
}

impl MethodArg {
    pub fn new(ty: Type) -> Self {
        Self {
            ty,
            value: None,
            dim: None,
            dims: None,
            dtype_override: None,
            device_override: None,
        }
    }

    pub fn literal(ty: Type, value: StaticValue) -> Self {
        Self {
            ty,
            value: Some(value),
            dim: None,
            dims: None,
            dtype_override: None,
            device_override: None,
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

    pub fn with_dtype_override(mut self, dtype: Type) -> Self {
        self.dtype_override = Some(dtype);
        self
    }

    pub fn with_device_override(mut self, device: DeviceType) -> Self {
        self.device_override = Some(device);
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

/// `Tensor<dtype, shape, _>.to_list()` 的嵌套列表类型。
///
/// 按已知秩逐层套 `list<>`；元素标量类型由 dtype 导出（`f64 -> float`、
/// `i64 -> int`、`bool -> bool`，其余窄位宽 dtype 保持硬件标量）。
/// 秩未知（`Unranked`）时退化为单层 `list<element>`。
pub fn to_list_type(dtype: &Type, shape: &ShapeType) -> Type {
    let element = match dtype.as_dtype() {
        Some(dt) => Type::from_dtype(dt),
        None => dtype.clone(),
    };
    let depth = match shape {
        ShapeType::Ranked(dims) => dims.len(),
        ShapeType::Unranked(_) => 1,
    };
    let mut ty = element;
    for _ in 0..depth {
        ty = Type::List(Box::new(ty));
    }
    ty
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

/// 解析 dtype 字面量或静态见证（如 `D` / `x.dtype()`）；非字面量视为不可静态判定。
fn literal_dtype(arg: Option<&MethodArg>) -> LiteralParse<Type> {
    let Some(arg) = arg else {
        return LiteralParse::Parsed(None);
    };
    if let Some(override_dt) = &arg.dtype_override {
        return LiteralParse::Parsed(Some(override_dt.clone()));
    }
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

/// 解析 device 字面量或静态见证（如 `Dev` / `x.device()`）；非字面量视为不可静态判定。
fn literal_device(arg: Option<&MethodArg>) -> LiteralParse<DeviceType> {
    let Some(arg) = arg else {
        return LiteralParse::Parsed(None);
    };
    if let Some(override_dev) = &arg.device_override {
        return LiteralParse::Parsed(Some(override_dev.clone()));
    }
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
/// 运行时才确定的 dtype/device 实参通过 `hm` 铸造新的推断元变量。
pub fn tensor_method_rule(
    receiver: &Type,
    method: &str,
    args: &[MethodArg],
    span: Span,
    hm: &mut HMInference,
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
        "into_dyn" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            known(Type::DynTensor)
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
            known(to_list_type(&dtype, &shape))
        }
        "to_bytes" => {
            if !args.is_empty() {
                return arity(0, args.len(), span);
            }
            known(Type::Bytes)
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
        "split" | "chunk" => split_chunk_rule(&dtype, &shape, &device, method, args, span),
        "transpose" => transpose_rule(&dtype, &shape, &device, args, span),
        "index_select" => index_select_rule(&dtype, &shape, &device, args, span),
        "rope" => rope_rule(&dtype, &shape, &device, args, span),
        "to_dtype" => {
            if args.len() != 1 {
                return arity(1, args.len(), span);
            }
            match literal_dtype(args.first()) {
                LiteralParse::Parsed(Some(dtype_arg)) => known(tensor(dtype_arg, shape, device)),
                LiteralParse::Parsed(None) => known(tensor(hm.fresh_type_var(), shape, device)),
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
                LiteralParse::Parsed(Some(device_arg)) => known(tensor(dtype, shape, device_arg)),
                LiteralParse::Parsed(None) => known(tensor(
                    dtype,
                    shape,
                    DeviceType::Var(hm.fresh_type_var_id()),
                )),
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
                if let Some(override_dt) = &arg.dtype_override {
                    next_dtype = override_dt.clone();
                } else if let Some(override_dev) = &arg.device_override {
                    next_device = override_dev.clone();
                } else if let Some(text) = arg.as_str() {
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

/// 方法实参中的已知非正整数维度。
fn method_arg_dimension_violation(arg: &MethodArg) -> Option<super::rule::RuleViolation> {
    if let Some(dims) = &arg.dims
        && let Some(violation) = super::dim::shape_violation(&ShapeType::Ranked(dims.clone()))
    {
        return Some(violation);
    }
    if let Some(dim) = &arg.dim
        && let Some(violation) = super::dim::dim_expr_violation(dim)
    {
        return Some(violation);
    }
    match &arg.value {
        Some(value) => super::dim::static_value_dimension_violation(value),
        None => None,
    }
}

/// `reshape`：目标维度可读时检查正整数域与体积守恒并给出精确形状。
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
    for arg in args {
        if let Some(violation) = method_arg_dimension_violation(arg) {
            return MethodOutcome::Invalid(violation.into_type_error(span));
        }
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

/// `split(axis, count)` / `chunk(axis, count)`: equal chunks along `axis`,
/// requiring the static extent `D` to be divisible by `count` (`D / K`).
fn split_chunk_rule(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    method: &str,
    args: &[MethodArg],
    span: Span,
) -> MethodOutcome {
    if args.len() != 2 {
        return arity(2, args.len(), span);
    }
    let count_dim = match &args[1].dim {
        Some(dim) => dim.clone(),
        None => match args[1].as_int() {
            Some(count) if count > 0 => DimExpr::Known(count as usize),
            Some(count) => {
                return invalid(
                    format!("positive chunk count for {method}()"),
                    format!("{count}"),
                    span,
                );
            }
            None => {
                return known(Type::List(Box::new(tensor(
                    dtype.clone(),
                    ShapeType::Unranked(None),
                    device.clone(),
                ))));
            }
        },
    };
    let count = match &count_dim {
        DimExpr::Known(count) if *count > 0 => Some(*count),
        DimExpr::Known(count) => {
            return invalid(
                format!("positive chunk count for {method}()"),
                format!("{count}"),
                span,
            );
        }
        _ => None,
    };
    let ShapeType::Ranked(dims) = shape else {
        return known(Type::List(Box::new(tensor(
            dtype.clone(),
            ShapeType::Unranked(None),
            device.clone(),
        ))));
    };
    let Some(raw_axis) = args[0].as_int() else {
        return known(Type::List(Box::new(tensor(
            dtype.clone(),
            shape.clone(),
            device.clone(),
        ))));
    };
    let rank = dims.len() as i64;
    let adjusted = if raw_axis < 0 {
        raw_axis + rank
    } else {
        raw_axis
    };
    if adjusted < 0 || adjusted >= rank {
        return MethodOutcome::Invalid(TypeError::UnsatisfiedDimConstraint {
            constraint: format!("0 <= axis < {rank}"),
            context: format!("{method} axis {raw_axis} is out of bounds for rank {rank}"),
            span: Some(span),
        });
    }
    let axis = adjusted as usize;
    let out_dim = match (&dims[axis], count) {
        (DimExpr::Known(dim), Some(count)) => {
            if !dim.is_multiple_of(count) {
                return MethodOutcome::Invalid(TypeError::UnsatisfiedDimConstraint {
                    constraint: format!("{} % {count} == 0", dims[axis]),
                    context: format!(
                        "{method} along axis {axis} requires dimension {dim} divisible by {count}"
                    ),
                    span: Some(span),
                });
            }
            DimExpr::Known(dim / count)
        }
        (other, _) => {
            // A symbolic extent stays the exact quotient `D / K`; `where D % K == 0`
            // guards are checked at the call/instantiation boundary.
            DimExpr::BinOp(
                DimOp::Div,
                Box::new(other.clone()),
                Box::new(count_dim.clone()),
            )
            .simplify()
        }
    };
    let mut out_dims = dims.clone();
    out_dims[axis] = out_dim;
    known(Type::List(Box::new(tensor(
        dtype.clone(),
        ShapeType::Ranked(out_dims),
        device.clone(),
    ))))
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

fn is_int_type(ty: &Type) -> bool {
    matches!(ty, Type::Int) || ty.as_dtype().is_some_and(|dt| dt.is_int())
}

fn is_numeric_type(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Float)
        || ty.as_dtype().is_some_and(|dt| dt.is_float() || dt.is_int())
}

fn static_float_value(arg: &MethodArg) -> Option<f64> {
    match arg.value {
        Some(StaticValue::Float(v)) | Some(StaticValue::ScalarFloat(v, _)) => Some(v),
        Some(StaticValue::Int(n)) | Some(StaticValue::ScalarInt(n, _)) => Some(n as f64),
        _ => None,
    }
}

/// Infer rectangular dimensions of a nested `StaticValue::List(...)` literal.
fn static_nested_list_dims(value: &StaticValue, depth: usize) -> Option<Vec<DimExpr>> {
    if depth == 0 {
        return Some(Vec::new());
    }
    let StaticValue::List(items) = value else {
        return Some(vec![dim_placeholder(); depth]);
    };
    if items.is_empty() {
        return None;
    }
    let mut dims = Vec::with_capacity(depth);
    dims.push(DimExpr::Known(items.len()));
    if depth > 1 {
        let mut inner: Option<Vec<DimExpr>> = None;
        for item in items {
            let sub = static_nested_list_dims(item, depth - 1)?;
            match &inner {
                None => inner = Some(sub),
                Some(prev) if *prev == sub => {}
                Some(_) => {
                    // Ragged or partially dynamic nested literals fall back to placeholders.
                    inner = Some(vec![dim_placeholder(); depth - 1]);
                    break;
                }
            }
        }
        if let Some(sub) = inner {
            dims.extend(sub);
        }
    }
    Some(dims)
}

/// Validate `indices` for `index_select` (`allow_nd = false`) or `Tensor::embedding` (`allow_nd = true`),
/// returning the inferred index dimensions (`None` when the index shape is unranked/open).
fn extract_index_dims(
    arg: &MethodArg,
    allow_nd: bool,
    op_name: &str,
    span: Span,
) -> Result<Option<Vec<DimExpr>>, MethodOutcome> {
    match &arg.ty {
        Type::Tensor {
            dtype: idx_dt,
            shape: idx_shape,
            ..
        } => {
            if !is_open_dtype(idx_dt) && !idx_dt.as_dtype().is_some_and(|dt| dt.is_int()) {
                return Err(invalid(
                    format!("integer index tensor for {op_name}"),
                    idx_dt.name(),
                    span,
                ));
            }
            match idx_shape {
                ShapeType::Ranked(idims) => {
                    if allow_nd {
                        if idims.is_empty() {
                            return Err(invalid(
                                format!("index tensor with rank >= 1 for {op_name}"),
                                "0-D scalar tensor".to_string(),
                                span,
                            ));
                        }
                        Ok(Some(idims.clone()))
                    } else if idims.len() != 1 {
                        Err(invalid(
                            format!("1D index tensor for {op_name}"),
                            format!("rank-{} tensor {idx_shape}", idims.len()),
                            span,
                        ))
                    } else {
                        Ok(Some(idims.clone()))
                    }
                }
                ShapeType::Unranked(_) => Ok(None),
            }
        }
        Type::List(_) => {
            let mut cur = &arg.ty;
            let mut depth = 0usize;
            while let Type::List(inner) = cur {
                depth += 1;
                cur = inner.as_ref();
            }
            if !allow_nd && depth > 1 {
                return Err(invalid(
                    format!("1D list<int> for {op_name}"),
                    arg.ty.name(),
                    span,
                ));
            }
            if !is_open_dtype(cur) && !is_int_type(cur) {
                return Err(invalid(
                    format!("list of integer indices for {op_name}"),
                    arg.ty.name(),
                    span,
                ));
            }
            if let Some(val) = &arg.value {
                if let StaticValue::List(items) = val
                    && items.is_empty()
                {
                    return Err(invalid(
                        format!("non-empty indices for {op_name}"),
                        "empty list []".to_string(),
                        span,
                    ));
                }
                if let Some(dims) = static_nested_list_dims(val, depth) {
                    return Ok(Some(dims));
                }
                return Err(invalid(
                    format!("non-empty indices for {op_name}"),
                    "empty nested list".to_string(),
                    span,
                ));
            }
            Ok(Some(vec![dim_placeholder(); depth]))
        }
        other if is_open_dtype(other) => Ok(None),
        other => Err(invalid(
            format!("list<int> or integer Tensor for {op_name}"),
            other.name(),
            span,
        )),
    }
}

/// `t.index_select(axis, indices)`：沿给定轴抽取切片，保留 DType/Device 并精确替换该轴维度。
fn index_select_rule(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    args: &[MethodArg],
    span: Span,
) -> MethodOutcome {
    if args.len() != 2 {
        return arity(2, args.len(), span);
    }
    let axis_arg = &args[0];
    if !is_open_dtype(&axis_arg.ty) && !is_int_type(&axis_arg.ty) {
        return invalid(
            "integer axis for index_select()".to_string(),
            axis_arg.ty.name(),
            span,
        );
    }
    let idx_dims = match extract_index_dims(&args[1], false, "index_select()", span) {
        Ok(dims) => dims,
        Err(outcome) => return outcome,
    };
    let ShapeType::Ranked(dims) = shape else {
        return known(tensor(
            dtype.clone(),
            ShapeType::Unranked(None),
            device.clone(),
        ));
    };
    if dims.is_empty() {
        return invalid(
            "tensor with rank >= 1 for index_select()".to_string(),
            "0-D scalar tensor".to_string(),
            span,
        );
    }
    let Some(raw_axis) = axis_arg.as_int() else {
        return known(tensor(
            dtype.clone(),
            ShapeType::Unranked(None),
            device.clone(),
        ));
    };
    let rank = dims.len() as i64;
    let norm_axis = if raw_axis < 0 {
        raw_axis + rank
    } else {
        raw_axis
    };
    if norm_axis < 0 || norm_axis >= rank {
        return MethodOutcome::Invalid(TypeError::UnsatisfiedDimConstraint {
            constraint: format!("0 <= axis < {rank}"),
            context: format!("index_select axis {raw_axis} is out of bounds for rank {rank}"),
            span: Some(span),
        });
    }
    let mut out_dims = dims.clone();
    out_dims[norm_axis as usize] = idx_dims
        .and_then(|v| v.into_iter().next())
        .unwrap_or_else(dim_placeholder);
    known(tensor(
        dtype.clone(),
        ShapeType::Ranked(out_dims),
        device.clone(),
    ))
}

/// `Tensor::embedding(weight, indices)`：`weight: [V, E]` + `indices: [...idx_shape]` -> `[...idx_shape, E]`。
pub fn tensor_embedding_rule(args: &[MethodArg], span: Span) -> MethodOutcome {
    if args.len() != 2 {
        return arity(2, args.len(), span);
    }
    let weight = &args[0];
    let idx_dims = match extract_index_dims(&args[1], true, "Tensor::embedding()", span) {
        Ok(dims) => dims,
        Err(outcome) => return outcome,
    };
    match &weight.ty {
        Type::Tensor {
            dtype,
            shape,
            device,
        } => {
            let ShapeType::Ranked(wdims) = shape else {
                return known(tensor(
                    dtype.as_ref().clone(),
                    ShapeType::Unranked(None),
                    device.clone(),
                ));
            };
            if wdims.len() != 2 {
                return invalid(
                    "2D weight tensor [vocab_size, embed_dim] for Tensor::embedding()".to_string(),
                    format!("rank-{} tensor {shape}", wdims.len()),
                    span,
                );
            }
            let out_shape = match idx_dims {
                Some(mut idims) => {
                    idims.push(wdims[1].clone());
                    ShapeType::Ranked(idims)
                }
                None => ShapeType::Unranked(None),
            };
            known(tensor(dtype.as_ref().clone(), out_shape, device.clone()))
        }
        other if is_open_dtype(other) => known(Type::any_tensor()),
        other => invalid(
            "2D weight Tensor<DType, [V, E], Device> for Tensor::embedding()".to_string(),
            other.name(),
            span,
        ),
    }
}

/// Validate `rope(pos_offset?, theta?)` receiver & optional arguments (shared by method & assoc).
fn check_rope_args(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    pos_arg: Option<&MethodArg>,
    theta_arg: Option<&MethodArg>,
    op_name: &str,
    span: Span,
) -> MethodOutcome {
    if !is_float_dtype(dtype) && !is_open_dtype(dtype) {
        return invalid(
            format!("floating-point tensor DType for {op_name}"),
            dtype.name(),
            span,
        );
    }
    if let ShapeType::Ranked(dims) = shape {
        if dims.len() < 2 {
            return invalid(
                format!("tensor with rank >= 2 ([..., seq_len, head_dim]) for {op_name}"),
                format!("rank-{} tensor {shape}", dims.len()),
                span,
            );
        }
        if let Some(DimExpr::Known(d)) = dims.last()
            && (*d == 0 || !d.is_multiple_of(2))
        {
            return invalid(
                format!("even head_dim (last dimension) for {op_name}"),
                format!("head_dim={d} in shape {shape}"),
                span,
            );
        }
    }
    if let Some(pos) = pos_arg
        && !matches!(pos.ty, Type::Nil)
        && !is_open_dtype(&pos.ty)
        && !is_int_type(&pos.ty)
    {
        return invalid(
            format!("integer pos_offset for {op_name}"),
            pos.ty.name(),
            span,
        );
    }
    if let Some(theta) = theta_arg
        && !matches!(theta.ty, Type::Nil)
    {
        if !is_open_dtype(&theta.ty) && !is_numeric_type(&theta.ty) {
            return invalid(
                format!("numeric theta for {op_name}"),
                theta.ty.name(),
                span,
            );
        }
        if let Some(v) = static_float_value(theta)
            && (!v.is_finite() || v <= 0.0)
        {
            return MethodOutcome::Invalid(TypeError::InvalidLiteral {
                what: format!("{op_name} theta (must be > 0)"),
                value: format!("{v}"),
                span: Some(span),
            });
        }
    }
    known(keep_receiver(dtype, shape, device))
}

/// `x.rope(pos_offset?, theta?)`：交错成对旋转位置编码，保持精确 DType/Shape/Device。
fn rope_rule(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    args: &[MethodArg],
    span: Span,
) -> MethodOutcome {
    if args.len() > 2 {
        return arity(2, args.len(), span);
    }
    check_rope_args(
        dtype,
        shape,
        device,
        args.first(),
        args.get(1),
        "rope()",
        span,
    )
}

/// `Tensor::rope(x, pos_offset?, theta?)` 关联函数静态规则。
pub fn tensor_rope_rule(slots: &[Option<MethodArg>], span: Span) -> MethodOutcome {
    let Some(Some(x)) = slots.first() else {
        return arity(1, 0, span);
    };
    let pos_arg = slots.get(1).and_then(Option::as_ref);
    let theta_arg = slots.get(2).and_then(Option::as_ref);
    match &x.ty {
        Type::Tensor {
            dtype,
            shape,
            device,
        } => check_rope_args(
            dtype,
            shape,
            device,
            pos_arg,
            theta_arg,
            "Tensor::rope()",
            span,
        ),
        other if is_open_dtype(other) => {
            if let Some(pos) = pos_arg
                && !matches!(pos.ty, Type::Nil)
                && !is_open_dtype(&pos.ty)
                && !is_int_type(&pos.ty)
            {
                return invalid(
                    "integer pos_offset for Tensor::rope()".to_string(),
                    pos.ty.name(),
                    span,
                );
            }
            if let Some(theta) = theta_arg
                && !matches!(theta.ty, Type::Nil)
            {
                if !is_open_dtype(&theta.ty) && !is_numeric_type(&theta.ty) {
                    return invalid(
                        "numeric theta for Tensor::rope()".to_string(),
                        theta.ty.name(),
                        span,
                    );
                }
                if let Some(v) = static_float_value(theta)
                    && (!v.is_finite() || v <= 0.0)
                {
                    return MethodOutcome::Invalid(TypeError::InvalidLiteral {
                        what: "Tensor::rope() theta (must be > 0)".to_string(),
                        value: format!("{v}"),
                        span: Some(span),
                    });
                }
            }
            known(Type::any_tensor())
        }
        other => invalid(
            "floating-point Tensor for Tensor::rope()".to_string(),
            other.name(),
            span,
        ),
    }
}
