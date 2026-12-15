//! Go 式并发原语接收者：`Result_<T, E>` / `Channel<T>` / `TaskHandle<T>` / `Context`。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `── Go-style Channel<T>, TaskHandle<T>, and Context methods ──` 段，以及其上方
//! `(Type::Result_(…), …)` 分支。返回类型里依赖接收者类型参数的方法
//! （`Result.unwrap` / `Result.unwrap_err` / `Channel.recv` / `TaskHandle.join`）
//! 直接取接收者携带的类型；其余为固定类型。
//!
//! 实参校验不在本表表达：`Result.unwrap_or` 的默认值类型、`Channel.send` 的发送值类型、
//! `Context.cancel` 的取消原因等仍由 `dispatch` 的形参表与运行期检查负责。
//! `Context.spawn` 的签名投影以新的类型变量作为 `TaskHandle` 结果分量；`hm` 在调用点
//! 按闭包返回类型特化，该精化分支优先于本表。

use crate::common::types::Type;
use crate::typeck::solver::HMInference;

/// `Result_<ok, err>` 上的方法。
pub(super) fn result_method_type(ok_ty: &Type, err_ty: &Type, method: &str) -> Option<Type> {
    Some(match method {
        "is_ok" | "is_err" => Type::Bool,
        "unwrap" | "unwrap_or" => ok_ty.clone(),
        "unwrap_err" => err_ty.clone(),
        "ok" => union_with_nil(ok_ty),
        "err" => union_with_nil(err_ty),
        _ => return None,
    })
}

/// `Channel<elem>` 上的方法。
pub(super) fn channel_method_type(elem: &Type, method: &str) -> Option<Type> {
    Some(match method {
        "send" | "send_ctx" => Type::Nil,
        "try_send" => Type::Bool,
        "recv" | "recv_ctx" => elem.clone(),
        "try_recv" => union_with_nil(elem),
        "close" => Type::Nil,
        "is_closed" => Type::Bool,
        "len" | "capacity" => Type::Int,
        _ => return None,
    })
}

/// `TaskHandle<result>` 上的方法。
pub(super) fn task_handle_method_type(result: &Type, method: &str) -> Option<Type> {
    Some(match method {
        "join" => result.clone(),
        "abort" => Type::Nil,
        "is_done" => Type::Bool,
        "context" => Type::Context,
        _ => return None,
    })
}

/// `Context` 上的方法。
pub(super) fn context_method_type(method: &str, hm: &mut HMInference) -> Option<Type> {
    Some(match method {
        "child" | "with_timeout" => Type::Context,
        "cancel" => Type::Nil,
        "is_cancelled" => Type::Bool,
        // 签名投影：`hm` 的 Context.spawn 分支按闭包返回类型给出 TaskHandle<T>；
        // 未命中的回落用新的类型变量作为任务结果分量。
        "spawn" => Type::TaskHandle(Box::new(hm.fresh_type_var())),
        _ => return None,
    })
}

/// `Union[t, nil]`：`Result.ok` / `Result.err` / `Channel.try_recv` 的可空结果。
fn union_with_nil(ty: &Type) -> Type {
    Type::Union(vec![ty.clone(), Type::Nil])
}
