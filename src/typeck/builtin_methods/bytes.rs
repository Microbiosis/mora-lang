//! `bytes` 接收者的内置方法返回类型。
//!
//! 规则与 `crate::typeck::methods::method_signature_builtin` 的 `(Type::Bytes, …)`
//! 分支及运行期 `crate::runtime::builtins::bytes::BYTES_METHOD_NAMES` 严格一一对齐。

use crate::common::types::Type;

/// 已登记的 `bytes` 方法名（诊断与完备性核对用）。
pub(super) const METHOD_NAMES: &[&str] = &[
    "len",
    "is_empty",
    "get",
    "at",
    "slice",
    "push",
    "set",
    "concat",
    "find",
    "starts_with",
    "ends_with",
    "contains",
    "split",
    "to_utf8",
    "try_to_utf8",
    "to_utf8_lossy",
    "to_hex",
    "to_list",
    "read_u16_le",
    "read_i16_le",
    "read_u32_le",
    "read_i32_le",
    "read_i64_le",
    "read_f32_le",
    "read_f64_le",
    "push_u16_le",
    "push_i16_le",
    "push_u32_le",
    "push_i32_le",
    "push_i64_le",
    "push_f32_le",
    "push_f64_le",
];

/// 求 `bytes` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(method: &str) -> Option<Type> {
    Some(match method {
        "len" | "at" | "find" | "read_u16_le" | "read_i16_le" | "read_u32_le" | "read_i32_le"
        | "read_i64_le" => Type::Int,
        "read_f32_le" | "read_f64_le" => Type::Float,
        "is_empty" | "starts_with" | "ends_with" | "contains" => Type::Bool,
        "get" => Type::Union(vec![Type::Int, Type::Nil]),
        "slice" | "push" | "set" | "concat" | "push_u16_le" | "push_i16_le" | "push_u32_le"
        | "push_i32_le" | "push_i64_le" | "push_f32_le" | "push_f64_le" => Type::Bytes,
        "split" => Type::List(Box::new(Type::Bytes)),
        "to_utf8" | "to_utf8_lossy" | "to_hex" => Type::String,
        "try_to_utf8" => Type::Result_(Box::new(Type::String), Box::new(Type::String)),
        "to_list" => Type::List(Box::new(Type::Int)),
        _ => return None,
    })
}
