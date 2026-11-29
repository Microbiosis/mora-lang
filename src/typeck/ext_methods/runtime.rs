//! P4-4 运行时服务接收者：`ProcessGroup` / `TraceProfiler`。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `── P4-4: Distributed ProcessGroup collective methods ──` 与
//! `── P4-4: TraceProfiler nanosecond span recorder methods ──` 两段。
//!
//! `ProcessGroup` 的集合通信返回张量（`Type::any_tensor()`）；`all_reduce_async`
//! 返回 `task_handle<tensor>`，与运行期返回的异步句柄一致；`ranks` 返回同组句柄列表。
//! `TraceProfiler` 的事件与汇总返回脚本可直接序列化的字典/字典列表。
//!
//! 本表只有「接收者 + 方法名」两个输入，实参校验（`record` 的分类/名称/时长参数、
//! `split` 的 color/key、`send` 的目标 rank 等）不在这里表达。

use super::{dict_of, list_of};
use crate::common::types::Type;

/// `ProcessGroup` 上的方法。
pub(super) fn process_group_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "rank" | "world_size" => Type::Int,
        "backend" => Type::String,
        "ranks" => list_of(Type::ProcessGroup),
        "all_reduce" | "reduce_scatter" | "recv" | "all_gather" | "broadcast" => Type::any_tensor(),
        "all_reduce_async" => Type::TaskHandle(Box::new(Type::any_tensor())),
        "send" => Type::Nil,
        "split" => Type::ProcessGroup,
        "barrier" => Type::Nil,
        "stats" => dict_of(Type::String, Type::Int),
        _ => return None,
    })
}

/// `TraceProfiler` 上的方法。
pub(super) fn trace_profiler_method_type(method: &str) -> Option<Type> {
    Some(match method {
        "start" | "stop" | "clear" | "record" => Type::Nil,
        "is_active" => Type::Bool,
        "now_ns" => Type::Int,
        "events" => list_of(dict_of(Type::String, Type::Any)),
        "summary" => dict_of(Type::String, Type::Any),
        "to_chrome_json" => Type::String,
        _ => return None,
    })
}
