//! `dict<K, V>` 接收者的内置方法返回类型。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `(Type::Dict(k, v), …)` 分支。`get` 返回值与 `nil` 的并集（缺键时为 `nil`）；
//! `set` 允许写入异质值，新字典的值类型取接收者值类型与本次写入的新鲜类型变量之并集。

use crate::common::types::Type;
use crate::typeck::rules::builtins::dict_index_type;
use crate::typeck::solver::HMInference;

/// 已登记的 `dict` 方法名（诊断用）。
pub(super) const METHOD_NAMES: &[&str] = &[
    "get", "set", "remove", "keys", "values", "len",
    // 运行期 dict JSON 投影（call_method_dict_pure 的 "json" 分支读 "body" 键）。
    "json",
];

/// 求 `dict<key, value>` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(
    key: &Type,
    value: &Type,
    method: &str,
    hm: &mut HMInference,
) -> Option<Type> {
    Some(match method {
        "get" => dict_index_type(value),
        // 写入值可以是与接收者不同的类型：新 dict 的值类型取接收者值类型与本次
        // 写入类型的新鲜并集分量，让旧键仍按 V 读取、新键可由使用点收窄。
        "set" => Type::Dict(
            Box::new(key.clone()),
            Box::new(Type::Union(vec![value.clone(), hm.fresh_type_var()])),
        ),
        "remove" => Type::Dict(Box::new(key.clone()), Box::new(value.clone())),
        "keys" => Type::List(Box::new(key.clone())),
        "values" => Type::List(Box::new(value.clone())),
        "len" => Type::Int,
        "json" => json_result_type(),
        _ => return None,
    })
}

/// JSON 投影方法（`dict.json` / `string.json`）的唯一显式动态边界返回类型。
///
/// 成功给 `{ok: 解析值}`，失败给 `{err: string}`；解析值是动态 JSON 值，
/// 两类值不同质，故值类型保留为显式 `any` 契约。
pub(crate) fn json_result_type() -> Type {
    Type::Dict(Box::new(Type::String), Box::new(Type::Any))
}
