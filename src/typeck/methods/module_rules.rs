//! 模块方法（`math` / `linalg` / `stats`）在 Tensor / 硬件标量接收者上的类型规则。
//!
//! 事实来源是旧检查器 `hm/infer.rs::try_infer_module_tensor_method`：
//! - `math`：一元函数保持张量三元组（bool dtype 拒绝），二元函数按逐元素规则；
//!   低位宽标量保持同一 dtype；`abs`/`sign`/`floor`/`ceil`/`round`/`trunc` 是
//!   类型保持族（返回实参类型，数值塔约束），这条对普通 int/float 也适用；
//! - `linalg`：Tensor 上的 `matmul` / `dot` / `cross` / `transpose` / `norm` 走
//!   与张量运算相同的规则（`@` 的规则仍是 tensor_rules 唯一实现）；
//! - `stats`：Tensor 上的统计量返回 float（histogram 返回 bin 列表）。
//!
//! 只处理「实参里含 Tensor 或硬件标量」的调用；其余形态返回 `None`，由
//! `methods` 的签名表兜底（模块方法签名数据仍只有一份）。

use crate::common::Span;
use crate::common::types::{DeviceType, ShapeType, Type};
use crate::typeck::solver::error::TypeError;
use crate::typeck::tensor_rules::{self, MethodOutcome};

/// 类型保持族：`Int` 进 `Int` 出、`Float` 进 `Float` 出（数值塔过近似）。
const MATH_PRESERVE: [&str; 6] = ["abs", "sign", "floor", "ceil", "round", "trunc"];

const MATH_UNARY_FLOAT: [&str; 17] = [
    "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "exp", "log", "log2",
    "log10", "log1p", "sqrt", "cbrt", "fract",
];

const MATH_BINARY_FLOAT: [&str; 3] = ["pow", "hypot", "atan2"];

/// 模块方法规则入口；`None` 表示本规则不覆盖（调用方继续签名表路径）。
pub(crate) fn module_method_rule(
    module: &str,
    method: &str,
    arg_types: &[Type],
    span: Span,
) -> Option<MethodOutcome> {
    // math 类型保持族对普通数值同样成立（旧 HM 在方法签名路径之前短路）。
    if module == "math"
        && MATH_PRESERVE.contains(&method)
        && arg_types.len() == 1
        && !matches!(arg_types[0], Type::Error)
    {
        return Some(MethodOutcome::Known(arg_types[0].clone()));
    }
    if module == "file" {
        return file_rule(method, arg_types, span);
    }
    let has_tensor = arg_types.iter().any(|ty| matches!(ty, Type::Tensor { .. }));
    let has_scalar = arg_types.iter().any(|ty| matches!(ty, Type::Scalar(_)));
    if !has_tensor && !has_scalar {
        return None;
    }
    match module {
        "math" => math_rule(method, arg_types, span),
        "linalg" if has_tensor => linalg_rule(method, arg_types, span),
        "stats" if has_tensor => stats_rule(method, arg_types, span),
        _ => None,
    }
}

fn arity(expected: usize, actual: usize, span: Span) -> MethodOutcome {
    MethodOutcome::Invalid(TypeError::ArityMismatch {
        expected,
        actual,
        span,
    })
}

fn invalid(expected: impl Into<String>, got: impl Into<String>, span: Span) -> MethodOutcome {
    MethodOutcome::Invalid(TypeError::UnificationFailure {
        expected: expected.into(),
        got: got.into(),
        span: Some(span),
    })
}

fn tensor_parts(ty: &Type) -> Option<(&Type, &ShapeType, &DeviceType)> {
    match ty {
        Type::Tensor {
            dtype,
            shape,
            device,
        } => Some((dtype.as_ref(), shape, device)),
        _ => None,
    }
}

/// math：一元保持张量 / 二元逐元素 / 硬件标量规则。
fn math_rule(method: &str, arg_types: &[Type], span: Span) -> Option<MethodOutcome> {
    let is_unary = MATH_UNARY_FLOAT.contains(&method) || MATH_PRESERVE.contains(&method);
    let is_binary = MATH_BINARY_FLOAT.contains(&method);
    if is_unary && arg_types.len() == 1 {
        if let Some((dtype, shape, device)) = tensor_parts(&arg_types[0]) {
            if dtype.as_dtype().is_some_and(|dtype| dtype.is_bool()) {
                return Some(invalid(
                    format!("numeric tensor for math.{method}"),
                    arg_types[0].name(),
                    span,
                ));
            }
            return Some(MethodOutcome::Known(Type::Tensor {
                dtype: Box::new(dtype.clone()),
                shape: shape.clone(),
                device: device.clone(),
            }));
        }
        if let Type::Scalar(dtype) = &arg_types[0] {
            let result = if dtype.is_float() || MATH_PRESERVE.contains(&method) {
                Type::Scalar(*dtype)
            } else {
                Type::Float
            };
            return Some(MethodOutcome::Known(result));
        }
        return None;
    }
    if is_binary && arg_types.len() == 2 {
        if arg_types.iter().any(|ty| matches!(ty, Type::Tensor { .. })) {
            return match tensor_rules::tensor_binary_rule(&arg_types[0], &arg_types[1]) {
                tensor_rules::RuleOutcome::NotApplicable => None,
                outcome => Some(MethodOutcome::from_rule_outcome(outcome, span)),
            };
        }
        if let (Type::Scalar(left), Type::Scalar(right)) = (&arg_types[0], &arg_types[1])
            && left == right
            && left.is_float()
        {
            return Some(MethodOutcome::Known(Type::Scalar(*left)));
        }
    }
    None
}

/// linalg：Tensor 上的线性代数规则（matmul/dot 复用 `@` 的缩并规则）。
fn linalg_rule(method: &str, arg_types: &[Type], span: Span) -> Option<MethodOutcome> {
    match method {
        "matmul" | "dot" => {
            if arg_types.len() != 2 {
                return Some(arity(2, arg_types.len(), span));
            }
            if method == "dot" {
                for ty in arg_types {
                    if let Some((_dtype, ShapeType::Ranked(dims), _device)) = tensor_parts(ty)
                        && dims.len() != 1
                    {
                        return Some(invalid(
                            "1D tensors for linalg.dot".to_string(),
                            shape_of(ty),
                            span,
                        ));
                    }
                }
            }
            Some(
                match tensor_rules::tensor_matmul_rule(&arg_types[0], &arg_types[1]) {
                    tensor_rules::RuleOutcome::NotApplicable => invalid(
                        "two Tensor operands for linalg matrix contraction".to_string(),
                        format!("{} and {}", arg_types[0].name(), arg_types[1].name()),
                        span,
                    ),
                    outcome => MethodOutcome::from_rule_outcome(outcome, span),
                },
            )
        }
        "transpose" => {
            if arg_types.len() != 1 {
                return Some(arity(1, arg_types.len(), span));
            }
            Some(tensor_rules::tensor_method_rule(
                &arg_types[0],
                "transpose",
                &[],
                span,
            ))
        }
        "norm" => {
            if arg_types.is_empty() || arg_types.len() > 2 {
                return Some(arity(1, arg_types.len(), span));
            }
            if let Some((dtype, _shape, _device)) = tensor_parts(&arg_types[0])
                && dtype.as_dtype().is_some_and(|dtype| dtype.is_bool())
            {
                return Some(invalid(
                    "numeric tensor for linalg.norm".to_string(),
                    arg_types[0].name(),
                    span,
                ));
            }
            Some(MethodOutcome::Known(Type::Float))
        }
        "cross" => {
            if arg_types.len() != 2 {
                return Some(arity(2, arg_types.len(), span));
            }
            let (
                Some((left_dtype, left_shape, left_device)),
                Some((right_dtype, right_shape, right_device)),
            ) = (tensor_parts(&arg_types[0]), tensor_parts(&arg_types[1]))
            else {
                return Some(invalid(
                    "two 1D tensors of shape [3] for linalg.cross".to_string(),
                    format!("{} and {}", arg_types[0].name(), arg_types[1].name()),
                    span,
                ));
            };
            let expected = ShapeType::Ranked(vec![crate::common::types::DimExpr::Known(3)]);
            if left_shape != &expected || right_shape != &expected {
                return Some(invalid(
                    "1D tensors of shape [3] for linalg.cross".to_string(),
                    format!("{left_shape} and {right_shape}"),
                    span,
                ));
            }
            let constraints = vec![
                tensor_rules::dtype_equality(left_dtype, right_dtype),
                tensor_rules::device_equality(left_device, right_device),
            ];
            Some(MethodOutcome::Constrained {
                result: Type::Tensor {
                    dtype: Box::new(left_dtype.clone()),
                    shape: expected,
                    device: left_device.clone(),
                },
                constraints,
            })
        }
        _ => None,
    }
}

fn shape_of(ty: &Type) -> String {
    match tensor_parts(ty) {
        Some((_dtype, shape, _device)) => shape.to_string(),
        None => ty.name(),
    }
}

/// stats：Tensor 上的统计量。
fn stats_rule(method: &str, arg_types: &[Type], span: Span) -> Option<MethodOutcome> {
    for ty in arg_types {
        if let Some((dtype, _shape, _device)) = tensor_parts(ty)
            && dtype.as_dtype().is_some_and(|dtype| dtype.is_bool())
        {
            return Some(invalid(
                format!("numeric tensor for stats.{method}"),
                ty.name(),
                span,
            ));
        }
    }
    match method {
        "sum" | "mean" | "median" | "var" | "stddev" | "min" | "max" => {
            if arg_types.len() != 1 {
                return Some(arity(1, arg_types.len(), span));
            }
            Some(MethodOutcome::Known(Type::Float))
        }
        "quantile" | "corr" | "cov" => {
            if arg_types.len() != 2 {
                return Some(arity(2, arg_types.len(), span));
            }
            Some(MethodOutcome::Known(Type::Float))
        }
        "histogram" => {
            if arg_types.len() != 2 {
                return Some(arity(2, arg_types.len(), span));
            }
            Some(MethodOutcome::Known(Type::List(Box::new(Type::Dict(
                Box::new(Type::String),
                Box::new(Type::Float),
            )))))
        }
        _ => None,
    }
}

/// `file` 模块的二进制读写：字节流参数/返回类型必须是一维 u8 CPU 张量。
fn file_rule(method: &str, arg_types: &[Type], span: Span) -> Option<MethodOutcome> {
    let byte_tensor = || Type::Tensor {
        dtype: Box::new(Type::Scalar(crate::common::DType::U8)),
        shape: ShapeType::Ranked(vec![crate::common::types::DimExpr::Symbolic(
            "_".to_string(),
        )]),
        device: DeviceType::Concrete(crate::common::Device::Cpu),
    };
    match method {
        "read_binary" | "read_binary_range" => {
            let expected_arity = if method == "read_binary_range" { 3 } else { 1 };
            if arg_types.len() != expected_arity {
                return Some(arity(expected_arity, arg_types.len(), span));
            }
            for index in 1..expected_arity {
                if let Some(ty) = arg_types.get(index)
                    && is_concrete_type(ty)
                    && !matches!(ty, Type::Int | Type::Float)
                {
                    return Some(invalid(
                        "integer byte range for file.read_binary_range".to_string(),
                        ty.name(),
                        span,
                    ));
                }
            }
            Some(MethodOutcome::Known(byte_tensor()))
        }
        "write_binary" => {
            if arg_types.len() != 2 {
                return Some(arity(2, arg_types.len(), span));
            }
            if let Some(path) = arg_types.first()
                && is_concrete_type(path)
                && !matches!(path, Type::String | Type::Any)
            {
                return Some(invalid(
                    "string path for file.write_binary".to_string(),
                    path.name(),
                    span,
                ));
            }
            if let Some(data) = arg_types.get(1) {
                if let Type::Tensor { dtype, .. } = data {
                    if dtype
                        .as_dtype()
                        .is_some_and(|dtype| dtype != crate::common::DType::U8)
                    {
                        return Some(invalid(
                            "u8 byte tensor for file.write_binary".to_string(),
                            data.name(),
                            span,
                        ));
                    }
                } else if is_concrete_type(data) {
                    return Some(invalid(
                        "u8 byte tensor for file.write_binary".to_string(),
                        data.name(),
                        span,
                    ));
                }
            }
            Some(MethodOutcome::Known(Type::Nil))
        }
        _ => None,
    }
}

/// 该类型是否是可用于静态判定的具体类型（Unknown/any/元变量不参与）。
fn is_concrete_type(ty: &Type) -> bool {
    !matches!(
        ty,
        Type::Unknown | Type::Any | Type::Error | Type::TypeVar(_)
    )
}
