//! `tls_listener` / `tls_stream` 接收者的方法表。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `── v0.110.1: Native Async TLS 1.2/1.3 Listener / Stream methods ──` 段。

use crate::common::types::Type;

/// `tls_listener` 上的方法。
pub(super) fn listener_method_type(method: &str) -> Option<Type> {
    Some(match method {
        // 接受一个 TLS 握手完成的连接，返回 TLS 流。
        "accept" => Type::TlsStream,
        "local_addr" => Type::String,
        "close" => Type::Nil,
        "is_closed" => Type::Bool,
        _ => return None,
    })
}

/// `tls_stream` 上的方法。
pub(super) fn stream_method_type(method: &str) -> Option<Type> {
    Some(match method {
        // 读取解密后的文本；read_line 只读到换行为止。
        "read" | "read_line" => Type::String,
        // 读取解密后的原始字节，返回零拷贝 bytes。
        "read_bytes" => Type::Bytes,
        // 写入明文并返回实际写入的字节数。
        "write" | "write_bytes" => Type::Int,
        "shutdown" | "close" => Type::Nil,
        "is_closed" => Type::Bool,
        // 地址与协商结果（协议版本、密码套件、ALPN 协议）都以字符串返回。
        "local_addr" | "peer_addr" | "tls_version" | "cipher_suite" | "alpn_protocol" => {
            Type::String
        }
        _ => return None,
    })
}
