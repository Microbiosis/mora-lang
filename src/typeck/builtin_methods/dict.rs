//! `dict<K, V>` 接收者的内置方法返回类型。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `(Type::Dict(k, v), …)` 分支。`get` 返回值与 `nil` 的并集（缺键时为 `nil`）；
//! `set` 允许写入异质值，故返回 `dict<K, any>`（HM 在 v0.104.6 D127 已放宽）。

use crate::common::types::Type;
use crate::typeck::rules::builtins::dict_index_type;

/// 已登记的 `dict` 方法名（诊断用）。
pub(super) const METHOD_NAMES: &[&str] = &[
    "get", "set", "remove", "keys", "values", "len",
    // 运行期 dict JSON 投影（call_method_dict_pure 的 "json" 分支读 "body" 键）。
    "json",
];

/// 求 `dict<key, value>` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(key: &Type, value: &Type, method: &str) -> Option<Type> {
    Some(match method {
        "get" => dict_index_type(value),
        "set" => Type::Dict(Box::new(key.clone()), Box::new(Type::Any)),
        "remove" => Type::Dict(Box::new(key.clone()), Box::new(value.clone())),
        "keys" => Type::List(Box::new(key.clone())),
        "values" => Type::List(Box::new(value.clone())),
        "len" => Type::Int,
        // 成功给 {ok: 解析值}，失败给 {err: string}；两类值不同质，故值类型为 any。
        "json" => Type::Dict(Box::new(Type::String), Box::new(Type::Any)),
        _ => return None,
    })
}
