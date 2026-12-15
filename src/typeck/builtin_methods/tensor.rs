//! `Tensor` 接收者的内置方法返回类型。
//!
//! 规则来源：
//! - `crate::typeck::solver::infer::infer_tensor_method_call`：HM 对 `Tensor` 方法调用的
//!   实际分支（返回类型、接收者保持性、`dtype`/`shape` 派生规则）；
//! - `crate::typeck::methods::method_signature_builtin` 的
//!   `(Type::Tensor { .. }, …)` 分支：同一组规则的规范化签名投影
//!   （其中 `reshape`/`transpose`/`to*` 由规则在实参无法静态判定时铸造新的推断变量，
//!   `to_bytes` 用 `Ret::ByteTensor`）。
//!
//! 本函数只有「接收者 + 方法名」两个输入，所以返回类型依赖实参的方法
//! （`reshape`/`transpose`/`to_dtype`/`to_device`/`to`）按实参无法静态化简时的
//! 精确回落给出：已知分量原样保留，未知 dtype/device 分量用调用方注入的
//! `HMInference` 铸造新的推断元变量（`TypeVarId::Meta` / `DeviceType::Var`），
//! 未知秩维度用 `ShapeType::Unranked(None)` 表示。HM 在调用点做的校验（`transpose` 的秩、
//! `reshape` 的体积、`softmax`/`log_softmax` 的浮点要求、`to_utf8` 的 `u8` 要求、
//! 原位修改的别名与梯度检查）不在这里表达。

use crate::common::types::{DeviceType, ShapeType, Type};
use crate::typeck::solver::HMInference;
use crate::typeck::tensor_rules::to_list_type;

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
    "rope",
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
    "index_select",
    "to",
    "to_dtype",
    "to_device",
    "into_dyn",
];

/// `DynTensor` 存在类型接收者允许的元数据、序列化、设备/精度迁移与打包方法。
/// 形状/数学算子（`reshape`/`rope`/`softmax`/`rms_norm` 等）刻意排除在外，
/// 必须在编译期经 `unpack` 解包为 `Tensor<D, S, Dev>` 后才能调用。
pub(super) const DYN_TENSOR_METHOD_NAMES: &[&str] = &[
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
    "contiguous",
    "with_grad",
    "item",
    "to_list",
    "to_bytes",
    "to_utf8",
    "to",
    "to_dtype",
    "to_device",
    "into_dyn",
];

/// 判断方法名是否属于「需要静态解包为 `Tensor<D, S, Dev>` 才能调用的算子」。
pub fn is_tensor_only_method(method: &str) -> bool {
    METHOD_NAMES.contains(&method) && !DYN_TENSOR_METHOD_NAMES.contains(&method)
}

/// 求 `DynTensor` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn dyn_tensor_method_type(method: &str, hm: &mut HMInference) -> Option<Type> {
    Some(match method {
        "shape" => Type::List(Box::new(Type::Int)),
        "ndim" | "rank" | "numel" | "nbytes" | "byte_len" | "storage_id" | "len" => Type::Int,
        "dtype" | "device" => Type::String,
        "is_contiguous" | "requires_grad" | "is_vram_resident" => Type::Bool,
        "item" => Type::Float,
        // 存在类型的元素 dtype 与秩都未知：结果列表的标量元素类型取本次调用的新鲜元变量，
        // 由使用点在后续约束中收窄。
        "to_list" => Type::List(Box::new(hm.fresh_type_var())),
        "to_bytes" => Type::Bytes,
        "to_utf8" => Type::String,
        "contiguous" | "with_grad" | "to" | "to_dtype" | "to_device" | "into_dyn" => {
            Type::DynTensor
        }
        _ => return None,
    })
}

/// 求 `Tensor` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(
    dtype: &Type,
    shape: &ShapeType,
    device: &DeviceType,
    method: &str,
    hm: &mut HMInference,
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
        | "rope" | "with_grad" | "fill_" | "add_" | "mul_" => keep(),
        "sum" | "max" | "min" | "item" => dtype.clone(),
        "mean" => mean_type(dtype),
        "to_list" => to_list_type(dtype, shape),
        "to_bytes" => Type::Bytes,
        "to_utf8" => Type::String,
        // 结果形状由实参决定：按 HM 无法静态解析目标形状时的 Unranked 回落给出。
        "reshape" | "transpose" | "index_select" => Type::Tensor {
            dtype: Box::new(dtype.clone()),
            shape: ShapeType::Unranked(None),
            device: device.clone(),
        },
        // 结果 dtype 由实参决定：无法静态解析时铸造新的 dtype 推断元变量，shape/device 保持。
        "to_dtype" => Type::Tensor {
            dtype: Box::new(hm.fresh_type_var()),
            shape: shape.clone(),
            device: device.clone(),
        },
        // 结果 device 由实参决定：无法静态解析时铸造新的 device 推断变量，dtype/shape 保持。
        "to_device" => Type::Tensor {
            dtype: Box::new(dtype.clone()),
            shape: shape.clone(),
            device: DeviceType::Var(hm.fresh_type_var_id()),
        },
        // `to` 的 dtype 与 device 都可能由实参改写：两者各自铸造新的推断变量。
        "to" => Type::Tensor {
            dtype: Box::new(hm.fresh_type_var()),
            shape: shape.clone(),
            device: DeviceType::Var(hm.fresh_type_var_id()),
        },
        "into_dyn" => Type::DynTensor,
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
