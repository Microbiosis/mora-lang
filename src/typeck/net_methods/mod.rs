//! 网络接收者方法表（`tcp_listener` / `tcp_stream` / `tls_listener` / `tls_stream`）。
//!
//! 这些接收者在 `src/typeck/dispatch.rs` 已有签名，但不在 `builtin_methods`（四类容器）
//! 与 `ext_methods`（容器/运行时类型 + 模块命名空间）的范围内。本表补齐，供 HIR 类型检查使用。
//!
//! 事实来源：`crate::typeck::methods::method_signature_builtin` 里的
//! `── Wave 2: AsyncTcpListener / AsyncTcpStream methods ──` 与
//! `── v0.110.1: Native Async TLS 1.2/1.3 Listener / Stream methods ──` 两段。
//! 逐条对照登记，只表达「接收者类型变体 + 方法名」能决定的返回类型：
//! 形参校验与实参可选性（如 `accept(ctx?)` 的 0..=1 元数）不在本表表达。
//!
//! 纯函数：不读环境、不改状态；只登记现有实现已有的签名，未知返回 `None`。
//!
//! 与相邻方法表的分工：
//! - `crate::typeck::builtin_methods::builtin_method_type`：string/list/dict/Tensor 四类接收者；
//! - `crate::typeck::ext_methods::ext_method_type`：十个容器/运行时接收者；
//! - 本模块 [`net_method_type`]：四个网络接收者。
//!
//! `method_signature` 对任意接收者还有 `len -> int` 的通用兜底，该兜底不属于
//! Tcp*/Tls* 分支，本表不登记，避免把通用兜底误当成网络接收者专属签名。

use crate::common::types::Type;

mod tcp;
mod tls;

/// 网络接收者上的方法返回类型。
///
/// 按接收者的类型变体分派；四个网络接收者都是无类型参数的单位变体，
/// 因此返回类型只由接收者变体与方法名决定。未登记的接收者或方法返回 `None`。
pub fn net_method_type(receiver: &Type, method: &str) -> Option<Type> {
    match receiver {
        Type::TcpListener => tcp::listener_method_type(method),
        Type::TcpStream => tcp::stream_method_type(method),
        Type::TlsListener => tls::listener_method_type(method),
        Type::TlsStream => tls::stream_method_type(method),
        _ => None,
    }
}

/// 已覆盖的接收者类型名（诊断用）。
///
/// 顺序固定为 `tcp_listener` / `tcp_stream` / `tls_listener` / `tls_stream`，
/// 与 [`Type`] 的 `Display` 输出及 `dispatch` 签名表的登记顺序一致。
pub fn known_receivers() -> Vec<&'static str> {
    KNOWN_RECEIVERS.to_vec()
}

const KNOWN_RECEIVERS: [&str; 4] = ["tcp_listener", "tcp_stream", "tls_listener", "tls_stream"];

/// `list<int>`：`read_bytes` 的返回类型，也是 `write_bytes` 的实参类型。
fn byte_list() -> Type {
    Type::List(Box::new(Type::Int))
}

#[cfg(test)]
mod tests;
