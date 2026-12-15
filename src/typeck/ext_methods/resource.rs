//! Wave 4 资源接收者：`ComputeDag` / `KVAllocator` / `MemoryPool`。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `── Wave 4: TensorComputeDag & KVPageAllocator methods ──` 与
//! `── Wave 4 P1: General Tensor MemoryPool methods ──` 两段。
//!
//! 返回张量一律是 `Type::any_tensor()`（dtype/形状/设备由实参或先前计算决定，
//! `dispatch` 的签名投影同样给未约束张量）；统计类方法返回 `dict<string, number>`
//! 或 `dict<string, any>`，与运行期各方法组装字典的字面量类型一致。
//!
//! 本表只有「接收者 + 方法名」两个输入，实参校验（`alloc` 的形状、`write_kv` 的
//! `k`/`v` 张量、`on_watermark` 的阈值范围与回调元数）不在这里表达。

use super::{dict_of, list_of, profiler_events_type};
use crate::common::types::Type;

/// Exact value union of `ComputeDag.cost_report()` keys produced at runtime.
pub(crate) fn cost_report_type() -> Type {
    dict_of(
        Type::String,
        Type::Union(vec![
            Type::Int,
            Type::Float,
            Type::String,
            list_of(dict_of(
                Type::String,
                Type::Union(vec![Type::Int, Type::Float, Type::String]),
            )),
        ]),
    )
}

/// Exact `ComputeDag.run_profiled()` report dictionary type produced at runtime.
pub(crate) fn run_profiled_type() -> Type {
    dict_of(
        Type::String,
        Type::Union(vec![
            Type::DynTensor,
            Type::Int,
            Type::Float,
            Type::String,
            profiler_events_type(),
        ]),
    )
}

/// `ComputeDag` 上的方法。
pub(super) fn compute_dag_method_type(method: &str) -> Option<Type> {
    Some(match method {
        // 融合/编译/微分/检查点：返回新的计算图。
        "fuse"
        | "compile"
        | "vjp"
        | "grad"
        | "jvp"
        | "autodiff"
        | "autodiff_checkpointed"
        | "checkpoint" => Type::ComputeDag,
        // 前向执行：单输出返回张量，多输出返回张量列表。
        "run" => Type::any_tensor(),
        "run_multi" => list_of(Type::any_tensor()),
        "run_profiled" => run_profiled_type(),
        "node_count" | "fused_count" | "output_count" => Type::Int,
        "is_fused" => Type::Bool,
        "op_names" => list_of(Type::String),
        "to_dot" | "cache_key" => Type::String,
        "memory_plan" | "cache_stats" => dict_of(Type::String, Type::Int),
        "cost_report" => cost_report_type(),
        "backend_info" => dict_of(Type::String, Type::String),
        _ => return None,
    })
}

/// `KVAllocator` 上的方法。
pub(super) fn kv_allocator_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "alloc_seq" => Type::Bool,
        "set_priority" | "set_quota" | "on_watermark" | "clear_watermarks" | "write_kv" => {
            Type::Nil
        }
        "append_tokens" | "fork_seq" => list_of(Type::Int),
        "read_kv" => list_of(Type::any_tensor()),
        "free_seq" | "seq_tokens" | "seq_priority" => Type::Int,
        "seq_pages" => list_of(Type::Int),
        "evict_preempt" => Type::Int,
        "reclaim_for" => list_of(Type::Int),
        "swap_out" => Type::Int,
        "swap_in" => list_of(Type::Int),
        "is_swapped" => Type::Bool,
        "cache_prefix" | "match_prefix" | "attach_prefix" => Type::Int,
        "evict_lru" | "free_pages" | "used_pages" | "total_pages" | "bytes_used"
        | "quota_bytes" => Type::Int,
        "utilization" => Type::Float,
        "stats" => dict_of(Type::String, Type::Int),
        _ => return None,
    })
}

/// `MemoryPool` 上的方法。
pub(super) fn memory_pool_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "alloc" | "zeros" | "full" => Type::any_tensor(),
        "release" => Type::Int,
        "set_quota" | "on_watermark" | "clear_watermarks" => Type::Nil,
        "trim" | "active_bytes" | "cached_bytes" | "max_bytes" => Type::Int,
        "utilization" => Type::Float,
        "stats" => dict_of(Type::String, Type::Int),
        _ => return None,
    })
}
