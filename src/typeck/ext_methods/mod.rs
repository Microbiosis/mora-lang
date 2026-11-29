//! 容器/运行时类型与模块命名空间的方法表。
//!
//! 覆盖 `builtin_methods` 四类接收者（string/list/dict/Tensor）之外、
//! 但 `src/typeck/dispatch.rs` 已登记签名的接收者：`Result_` / `Channel` / `TaskHandle` /
//! `Context` / `CheckedPath` / `ProcessGroup` / `ComputeDag` / `MemoryPool` / `KVAllocator` /
//! `TraceProfiler`，以及模块命名空间调用（`json.stringify(...)` 这类以模块名为接收者的方法调用）。
//!
//! 纯函数：不读环境、不改状态。只登记现有实现里**已有**的签名；未知返回 `None`。
//!
//! 与相邻方法表的分工：
//! - `crate::typeck::builtin_methods::builtin_method_type`：string/list/dict/Tensor 四类接收者；
//! - 本模块 [`ext_method_type`]：上述十个容器/运行时接收者；
//! - 本模块 [`module_method_type`]：以模块名（`json` / `file` / `math` / `stats` /
//!   `linalg` / `exec` / `random`）为接收者的成员方法。
//!
//! 三个入口互不转调，调用方按接收者形态选择入口：`Type::BuiltinModule(name)` 与
//! `Type::RandomModule` 不在这里按类型分派，模块方法一律走 [`module_method_type`]；
//! 这两个类型变体送入 [`ext_method_type`] 时返回 `None`。
//!
//! 表内只表达「接收者类型变体 + 方法名」能决定的返回类型。运行期与 `hm` 在调用点做的
//! 实参校验、依赖实参的精化（例如 `Context.spawn` 按闭包返回类型特化 `task_handle<T>`、
//! `math.abs` 保持实参数值类型、`linalg.matmul` 对张量实参给出张量类型）不在本表表达；
//! 本表给出的是 `dispatch` 签名表的投影，调用方保留各自的精化分支。

use crate::common::types::{DeviceType, DimExpr, ShapeType, Type};

mod checked_path;
mod concurrency;
mod modules;
mod resource;
mod runtime;

/// 容器/运行时类型上的方法返回类型。
///
/// 按接收者的类型变体分派；返回类型中依赖接收者类型参数的
/// （`Result_<T, E>.unwrap`、`Channel<T>.recv`、`TaskHandle<T>.join`）从接收者取实参类型。
/// 未登记的接收者或方法返回 `None`。
pub fn ext_method_type(receiver: &Type, method: &str) -> Option<Type> {
    match receiver {
        Type::Result_(ok_ty, err_ty) => concurrency::result_method_type(ok_ty, err_ty, method),
        Type::Channel(elem) => concurrency::channel_method_type(elem, method),
        Type::TaskHandle(result) => concurrency::task_handle_method_type(result, method),
        Type::Context => concurrency::context_method_type(method),
        Type::CheckedPath => checked_path::method_type(method),
        Type::ComputeDag => resource::compute_dag_method_type(method),
        Type::KVAllocator => resource::kv_allocator_method_type(method),
        Type::MemoryPool => resource::memory_pool_method_type(method),
        Type::ProcessGroup => runtime::process_group_method_type(method),
        Type::TraceProfiler => runtime::trace_profiler_method_type(method),
        _ => None,
    }
}

/// 模块命名空间方法（`json` / `file` / `math` / `stats` / `linalg` / `exec` / `random`）的返回类型。
///
/// 未登记的模块名或方法名返回 `None`；模块名与方法名都区分大小写。
///
/// 模块方法的实际返回类型在 `hm` 里可能被实参进一步精化（张量/标量实参走
/// `try_infer_module_tensor_method`），本表给出的是实参无法静态确定时的签名投影。
pub fn module_method_type(module: &str, method: &str) -> Option<Type> {
    modules::method_type(module, method)
}

/// 已覆盖的模块名（诊断用）。
///
/// 返回顺序固定：`json` / `file` / `math` / `stats` / `linalg` / `exec` / `random`，
/// 与 [`module_method_type`] 的登记分组一致。
pub fn known_modules() -> Vec<&'static str> {
    modules::KNOWN_MODULES.to_vec()
}

/// 一维 `u8` 字节张量（`file.read_binary` / `checked_path.read_binary` 的返回类型）。
///
/// 与 `dispatch.rs` 的 `Ret::ByteTensor` 逐字段一致：`Tensor<u8, [_], cpu>`。
fn byte_tensor() -> Type {
    Type::Tensor {
        dtype: Box::new(Type::Scalar(crate::common::DType::U8)),
        shape: ShapeType::Ranked(vec![DimExpr::Symbolic("_".to_string())]),
        device: DeviceType::Concrete(crate::common::Device::Cpu),
    }
}

/// `list<elem>`。
fn list_of(elem: Type) -> Type {
    Type::List(Box::new(elem))
}

/// `dict<key, value>`。
fn dict_of(key: Type, value: Type) -> Type {
    Type::Dict(Box::new(key), Box::new(value))
}

#[cfg(test)]
mod tests;
