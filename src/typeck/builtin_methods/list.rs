//! `list<T>` 接收者的内置方法返回类型。
//!
//! 规则来源：`crate::typeck::methods::method_signature_builtin` 的
//! `(Type::List(elem), …)` 分支（HM 的 `infer_method_call_with_recv` 查询该表）。
//! 返回类型尽量保留元素类型 `elem`；`flatten` 递归剥离嵌套的 `list` 类型层，
//! 保留最内层元素类型。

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
    // v0.91 运行期列表统计方法（复用 stats.*）与排序：强类型收口后按运行期事实
    // 补齐（此前缺失会让错标注与未知方法名静默通过）。
    "sum",
    "mean",
    "median",
    "stddev",
    "var",
    "min",
    "max",
    "sort",
];

/// 求 `list<elem>` 接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(elem: &Type, method: &str) -> Option<Type> {
    let of_elem = || Type::List(Box::new(elem.clone()));
    Some(match method {
        "map" | "filter" | "push" | "take" | "drop" | "reshape" | "set" => of_elem(),
        "pop" | "get" | "reduce" => elem.clone(),
        "window" | "batch" | "transpose" => Type::List(Box::new(of_elem())),
        "flatten" => Type::List(Box::new(flattened_element(elem))),
        "shape" => Type::List(Box::new(Type::Int)),
        "len" => Type::Int,
        // 运行期列表统计方法复用 stats.*，结果一律 Float。
        "sum" | "mean" | "median" | "stddev" | "var" | "min" | "max" => Type::Float,
        // 升序排序（数值列表或字符串列表），元素类型不变。
        "sort" => of_elem(),
        _ => return None,
    })
}

/// `flatten()` 的目标元素类型：递归去掉所有嵌套 `list` 层。
pub(crate) fn flattened_element(elem: &Type) -> Type {
    match elem {
        Type::List(inner) => flattened_element(inner),
        Type::Union(members) if !members.is_empty() => {
            let flattened: Vec<Type> = members.iter().map(flattened_element).collect();
            if flattened.len() == 1 {
                flattened
                    .into_iter()
                    .next()
                    .expect("single member union has one flattened element")
            } else {
                Type::Union(flattened)
            }
        }
        other => other.clone(),
    }
}
