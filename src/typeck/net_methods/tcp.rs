//! `tcp_listener` / `tcp_stream` 接收者的方法表。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `── Wave 2: AsyncTcpListener / AsyncTcpStream methods ──` 段。

use crate::common::types::Type;

/// `tcp_listener` 上的方法。
pub(super) fn listener_method_type(method: &str) -> Option<Type> {
    Some(match method {
        // 接受一个连接，返回建立后的 TCP 流。
        "accept" => Type::TcpStream,
        // 本端绑定的地址，形如 "127.0.0.1:8080"。
        "local_addr" => Type::String,
        "close" => Type::Nil,
        "is_closed" => Type::Bool,
        _ => return None,
    })
}

/// `tcp_stream` 上的方法。
pub(super) fn stream_method_type(method: &str) -> Option<Type> {
    Some(match method {
        // 读取文本；read_line 只读到换行为止，read 读到 max_bytes 上限。
        "read" | "read_line" => Type::String,
        // 读取原始字节，返回 list<int>（每个元素 0..=255）。
        "read_bytes" => super::byte_list(),
        // 写入并返回实际写入的字节数。
        "write" | "write_bytes" => Type::Int,
        "shutdown" | "close" => Type::Nil,
        "is_closed" => Type::Bool,
        "local_addr" | "peer_addr" => Type::String,
        _ => return None,
    })
}
