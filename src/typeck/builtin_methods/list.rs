//! `list<T>` 接收者的内置方法返回类型。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `(Type::List(elem), …)` 分支（HM 的 `infer_method_call_with_recv` 查询该表）。
//! 返回类型尽量保留元素类型 `elem`；元素类型不可知的 `flatten` 按 HM 规则退化为
//! `list<any>`。

use crate::common::types::Type;

/// 已登记的 `list` 方法名（诊断用）。
pub(super) const METHOD_NAMES: &[&str] = &[
    "map",
    "filter",
    "push",
    "pop",
    "take",
    "drop",
    "window",
    "batch",
    "reduce",
    "reshape",
    "transpose",
    "flatten",
    "shape",
    "get",
    "set",
    "len",
];

/// 求 `list<elem>` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(elem: &Type, method: &str) -> Option<Type> {
    let of_elem = || Type::List(Box::new(elem.clone()));
    Some(match method {
        "map" | "filter" | "push" | "take" | "drop" | "reshape" | "set" => of_elem(),
        "pop" | "get" | "reduce" => elem.clone(),
        "window" | "batch" | "transpose" => Type::List(Box::new(of_elem())),
        "flatten" => Type::List(Box::new(Type::Any)),
        "shape" => Type::List(Box::new(Type::Int)),
        "len" => Type::Int,
        _ => return None,
    })
}
