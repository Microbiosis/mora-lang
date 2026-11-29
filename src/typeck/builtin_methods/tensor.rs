//! `Tensor` 接收者的内置方法返回类型。
//!
//! 规则来源：
//! - `crate::typeck::solver::infer::infer_tensor_method_call`：HM 对 `Tensor` 方法调用的
//!   实际分支（返回类型、接收者保持性、`dtype`/`shape` 派生规则）；
//! - `crate::typeck::methods::method_signature_builtin` 的
//!   `(Type::Tensor { .. }, …)` 分支：同一组规则的规范化签名投影
//!   （其中 `reshape`/`transpose`/`to*` 用 `Type::any_tensor()`，`to_bytes` 用
//!   `Ret::ByteTensor`）。
//!
//! 本函数只有「接收者 + 方法名」两个输入，所以返回类型依赖实参的方法
//! （`reshape`/`transpose`/`to_dtype`/`to_device`/`to`）按 HM 在实参无法静态化简
//! 时的回落给出：已知分量原样保留，未知分量用 `ShapeType::Unranked(None)` 或
//! `DeviceType::Any`/`Type::Any` 标记。HM 在调用点做的校验（`transpose` 的秩、
//! `reshape` 的体积、`softmax`/`log_softmax` 的浮点要求、`to_utf8` 的 `u8` 要求、
//! 原位修改的别名与梯度检查）不在这里表达。

use crate::common::types::{DeviceType, DimExpr, ShapeType, Type};

/// 已登记的 `Tensor` 方法名（诊断用）。
pub(super) const METHOD_NAMES: &[&str] = &[
    // 元数据
    "shape",
    "ndim",
    "rank",
    "numel",
    "nbytes",
    "byte_len",
    "storage_id",
    "len",
    "dtype",
    "device",
    "is_contiguous",
    "requires_grad",
    "is_vram_resident",
    // 返回同 dtype/shape/device 的逐元素与视图操作
    "contiguous",
    "abs",
    "sqrt",
    "exp",
    "ln",
    "log",
    "sin",
    "cos",
    "relu",
    "gelu",
    "silu",
    "tanh",
    "sigmoid",
    "softmax",
    "log_softmax",
    "rms_norm",
    "layer_norm",
    "with_grad",
    "fill_",
    "add_",
    "mul_",
    // 归约
    "sum",
    "max",
    "min",
    "item",
    "mean",
    // 转换
    "to_list",
    "to_bytes",
    "to_utf8",
    "reshape",
    "transpose",
    "to",
    "to_dtype",
    "to_device",
];

/// 求 `Tensor` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    method: &str,
) -> Option<Type> {
    // 保持接收者 dtype/shape/device 的返回类型。
    let keep = || Type::Tensor {
        dtype: Box::new(dtype.clone()),
        shape: shape.clone(),
        device: device.clone(),
    };
    Some(match method {
        "shape" => Type::List(Box::new(Type::Int)),
        "ndim" | "rank" | "numel" | "nbytes" | "byte_len" | "storage_id" | "len" => Type::Int,
        "dtype" | "device" => Type::String,
        "is_contiguous" | "requires_grad" | "is_vram_resident" => Type::Bool,
        "contiguous" | "abs" | "sqrt" | "exp" | "ln" | "log" | "sin" | "cos" | "relu" | "gelu"
        | "silu" | "tanh" | "sigmoid" | "softmax" | "log_softmax" | "rms_norm" | "layer_norm"
        | "with_grad" | "fill_" | "add_" | "mul_" => keep(),
        "sum" | "max" | "min" | "item" => dtype.clone(),
        "mean" => mean_type(dtype),
        "to_list" => Type::List(Box::new(Type::Any)),
        "to_bytes" => byte_tensor(),
        "to_utf8" => Type::String,
        // 结果形状由实参决定：按 HM 无法静态解析目标形状时的 Unranked 回落给出。
        "reshape" | "transpose" => Type::Tensor {
            dtype: Box::new(dtype.clone()),
            shape: ShapeType::Unranked(None),
            device: device.clone(),
        },
        // 结果 dtype 由实参决定：按 HM 非静态 dtype 实参时的 Type::Any 回落给出。
        "to_dtype" => Type::Tensor {
            dtype: Box::new(Type::Any),
            shape: shape.clone(),
            device: device.clone(),
        },
        // 结果 device 由实参决定：按 HM 设备实参无法静态确定时的 DeviceType::Any 回落给出。
        "to_device" => Type::Tensor {
            dtype: Box::new(dtype.clone()),
            shape: shape.clone(),
            device: DeviceType::Any,
        },
        // `to` 的 dtype 与 device 都可能由实参改写，两者都按未知处理。
        "to" => Type::Tensor {
            dtype: Box::new(Type::Any),
            shape: shape.clone(),
            device: DeviceType::Any,
        },
        _ => return None,
    })
}

/// 浮点 dtype 的 `mean` 保持该 dtype，其余 dtype 按 HM 规则提升为 `float`。
fn mean_type(dtype: &Type) -> Type {
    match dtype.as_dtype() {
        Some(dt) if dt.is_float() => Type::from_dtype(dt),
        _ => Type::Float,
    }
}

/// `to_bytes` 的返回类型：64B 对齐 `u8` 字节张量（与 `dispatch::Ret::ByteTensor`
/// 的表示一致：一维、未知长度、CPU）。
fn byte_tensor() -> Type {
    Type::Tensor {
        dtype: Box::new(Type::Scalar(crate::common::DType::U8)),
        shape: ShapeType::Ranked(vec![DimExpr::Symbolic("_".to_string())]),
        device: DeviceType::Concrete(crate::common::Device::Cpu),
    }
}
