//! 沙箱路径凭证接收者：`CheckedPath`。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `── v0.112.0 (G6): First-class sandboxed CheckedPath capability methods ──` 段，
//! 与运行期 `runtime::builtins::file::call_file_method_on_checked` 的方法实现对应：
//! - `read_text` 返回文件文本（`Value::String`）；
//! - `read_bytes` 返回十六进制编码后的文本（`Value::String(hex_encode(..))`），
//!   不是字节数组；
//! - `read_binary` / `read_binary_range` 返回 `u8` 张量；
//! - `join` 把凭证与路径片段拼接后仍返回凭证（`checked_path`），路径校验不会因拼接丢失。
//!
//! 本表只有「接收者 + 方法名」两个输入，实参校验（`write_text` 的文本、`write_binary` 的
//! `u8` 张量、`read_binary_range` 的偏移与长度）不在这里表达。

use super::{byte_tensor, list_of};
use crate::common::types::Type;

/// `CheckedPath` 上的方法。
pub(super) fn method_type(method: &str) -> Option<Type> {
    Some(match method {
        "as_str" | "to_str" | "basename" | "dirname" | "extname" | "read_text" | "read_bytes" => {
            Type::String
        }
        "join" => Type::CheckedPath,
        "exists" | "is_file" | "is_dir" => Type::Bool,
        "size" => Type::Float,
        "list" => list_of(Type::String),
        "mkdir" | "mkdir_all" | "remove" | "remove_all" | "touch" => Type::Nil,
        "write_text" | "append_text" | "write_bytes" | "write_binary" => Type::Nil,
        "read_binary" | "read_binary_range" => byte_tensor(),
        _ => return None,
    })
}
