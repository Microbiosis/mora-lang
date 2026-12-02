//! `string` 接收者的内置方法返回类型。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `(Type::String, …)` 分支（HM 的 `infer_method_call_with_recv` 通过
//! `dispatch::method_signature` 查询该表）。运行期实际支持更多字符串方法
//! （如 `to_string` 等），但 HM 尚未登记返回类型，因此这里也不登记。

use crate::common::types::Type;

/// 已登记的 `string` 方法名（诊断用）。
pub(super) const METHOD_NAMES: &[&str] = &[
    "len",
    "byte_len",
    "byte_at",
    "byte_slice",
    "find_byte",
    "to_bytes",
    "upper",
    "lower",
    "trim",
    "replace",
    "starts_with",
    "ends_with",
    "contains",
    "split",
    // 运行期字符串 JSON 投影（call_method_string_pure 的 "json" 分支）。
    "json",
];

/// 求 `string` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(method: &str) -> Option<Type> {
    Some(match method {
        "len" | "byte_len" | "byte_at" | "find_byte" => Type::Int,
        "byte_slice" | "upper" | "lower" | "trim" | "replace" => Type::String,
        "to_bytes" => Type::Bytes,
        "starts_with" | "ends_with" | "contains" => Type::Bool,
        "split" => Type::List(Box::new(Type::String)),
        // 成功给 {ok: 解析值}，失败给 {err: string}；两类值不同质，故值类型为 any。
        "json" => Type::Dict(Box::new(Type::String), Box::new(Type::Any)),
        _ => return None,
    })
}
