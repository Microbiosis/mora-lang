//! 数值标量接收者（`int` / `float` / `Type::Scalar(_)`）的内置方法返回类型。
//!
//! 规则来源：`crate::typeck::solver::infer::infer_method_call_with_recv` 的标量接收者分支
//! （`src/typeck/hm/infer.rs:1743-1769`），只登记该分支给出返回类型的三条方法：
//! - `dtype` → `string`：运行期返回 dtype 短名（`runtime/builtins/numeric.rs:30-38`：
//!   `int` → `"i64"`、`float` → `"f64"`、低位宽标量 → 自身 dtype 名）；
//! - `to_dtype` / `to` → 目标 dtype 类型：HM 仅在实参是静态 dtype 时给出该 dtype，
//!   否则给新的类型变量。本表只有「接收者 + 方法名」两个输入，没有实参信息，
//!   因此按本目录对 `Tensor.to_dtype` / `Tensor.to` 的既有口径给出 `any`
//!   （目标 dtype 未知）——与 HM 非静态实参时的类型变量等价。
//!
//! 两处刻意不登记，理由都是「没有返回类型事实」，而不是漏登记：
//! - 标量数值方法（`abs` / `sqrt` / `ln` / `sin` / ...）：HM 不给返回类型，
//!   直接走 `TypeVar` 兜底；`dispatch::method_signature_builtin` 也没有标量分支。
//!   登记它们会让 HIR 接受把 Tensor 方法误挂在标量接收者上的代码（把上游类型缺陷
//!   掩盖成本表结论），因此一律返回 `None`。
//! - `len`：`dispatch::method_signature` 里有一条与接收者无关的通用兜底
//!   （`src/typeck/dispatch.rs:862-868`：任意接收者 + `len` → `int`），它不是
//!   数值标量专属签名，运行期 `Value::Int` 也没有 `len` 方法，故不投影到本表。
//!
//! `bool` 不在此列：HM 的标量分支只匹配 `Int | Float | Scalar(_)`，且运行期数值方法
//! 分派只对 `Value::Int` / `Value::Float` / `Value::Scalar` 生效
//! （`runtime/builtins/method.rs:694-711`），`Value::Bool` 不经过该分支。

use crate::common::types::Type;

/// 已登记的数值标量方法名（诊断用）。
pub(super) const METHOD_NAMES: &[&str] = &["dtype", "to_dtype", "to"];

/// 求数值标量接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(method: &str) -> Option<Type> {
    Some(match method {
        "dtype" => Type::String,
        // 目标 dtype 由实参决定；表无实参信息，按 HM 非静态实参时的类型变量等价物给出 `any`。
        "to_dtype" | "to" => Type::Any,
        _ => return None,
    })
}
