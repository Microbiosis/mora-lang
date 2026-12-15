//! 内置方法表：按「接收者类型变体 + 方法名」给出返回类型。
//!
//! 这里是 HIR 类型检查（`typeck::hir_hm`）与 HM 推断共同需要的**规则函数**：
//! 不读环境、不改状态；需要新铸类型变量的方法（如 `Tensor.to_dtype` /
//! `dict.set`）由调用方传入 `&mut HMInference` 提供新鲜元变量。
//!
//! 事实来源是现有 HM 检查器实际使用的三处实现：
//! - `crate::typeck::methods::method_signature_builtin`（规范化方法签名表；HM 的
//!   `infer_method_call_with_recv` 通过 `dispatch::method_signature` 查询它，
//!   `string`/`list`/`dict` 的返回类型规则全部来自这里）；
//! - `crate::typeck::solver::infer::infer_tensor_method_call`（`Tensor` 接收者的实际
//!   推断分支；`dispatch` 里的 `(Type::Tensor { .. }, …)` 分支是同一组规则的
//!   签名投影）；
//! - `crate::typeck::solver::infer::infer_method_call_with_recv` 的标量接收者分支
//!   （`Int | Float | Scalar(_)` 上的 `dtype`/`to_dtype`/`to`；这条分支不在
//!   `dispatch` 里，见 `scalar.rs`）。
//!
//! 覆盖范围只登记上述实现**已存在**的规则。未登记的方法一律返回 `None`，由调用方
//! 记录「方法解析缺口」，而不是在这里补一个没有事实依据的返回类型。数值标量接收者
//! （`int`/`float`/`Type::Scalar`）只登记 HM 标量分支给出返回类型的三条方法
//! （`dtype`/`to_dtype`/`to`）；标量数值方法（`abs`/`sqrt`/`ln` 等）在 HM 与
//! `dispatch` 中都没有返回类型事实，与 HM 中与接收者无关的 `len` 兜底规则一样，
//! 都不在本表范围内，同样返回 `None`。

use crate::common::types::Type;
use crate::typeck::solver::HMInference;

mod bytes;
mod dict;
mod list;
mod scalar;
mod tensor;
mod text;

pub(crate) use dict::json_result_type;
pub(crate) use list::flattened_element;
pub use tensor::is_tensor_only_method;

/// 按接收者类型与方法名求返回类型；未登记返回 `None`。
///
/// 返回类型只由「接收者类型变体 + 方法名」决定，依赖实参结果类型/设备的方法
/// 在实参无法静态化简时通过 `hm` 铸造新的推断元变量（`TypeVarId::Meta` /
/// `DeviceType::Var`），详见 `tensor` 与 `dict` 模块的文档。
pub fn builtin_method_type(receiver: &Type, method: &str, hm: &mut HMInference) -> Option<Type> {
    match receiver {
        Type::String => text::method_type(method),
        Type::Bytes => bytes::method_type(method),
        Type::List(elem) => list::method_type(elem, method),
        Type::Dict(key, value) => dict::method_type(key, value, method, hm),
        Type::Tensor {
            dtype,
            shape,
            device,
        } => tensor::method_type(dtype, shape, device, method, hm),
        Type::DynTensor => tensor::dyn_tensor_method_type(method, hm),
        Type::Int | Type::Float | Type::Scalar(_) => scalar::method_type(receiver, method),
        _ => None,
    }
}

/// 该接收者类型上已登记的方法名（诊断用）。
///
/// 顺序与 `builtin_method_type` 的登记分组一致；未覆盖的接收者返回空表。
pub fn builtin_method_names(receiver: &Type) -> Vec<&'static str> {
    match receiver {
        Type::String => text::METHOD_NAMES.to_vec(),
        Type::Bytes => bytes::METHOD_NAMES.to_vec(),
        Type::List(_) => list::METHOD_NAMES.to_vec(),
        Type::Dict(_, _) => dict::METHOD_NAMES.to_vec(),
        Type::Tensor { .. } => tensor::METHOD_NAMES.to_vec(),
        Type::DynTensor => tensor::DYN_TENSOR_METHOD_NAMES.to_vec(),
        Type::Int | Type::Float | Type::Scalar(_) => scalar::METHOD_NAMES.to_vec(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
