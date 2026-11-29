//! 数值标量接收者（`int` / `float` / `Type::Scalar(_)`）的内置方法返回类型。
//!
//! 事实来源：运行期 `runtime/builtins/numeric.rs` 的方法分派 —— 数值接收者只有一条
//! 分派路径：五个类型转换（dtype / to_dtype / to / to_float / to_int）之外全部转交
//! `math.*`（`runtime/builtins/math.rs`）。按 math.rs 的三族结果形态投影：
//! - `unary_preserve`（abs / sign / floor / ceil / round / trunc）：保持接收者数值类型；
//!   Int 在 i64 域上算并保持 Int，Float 保持 Float，低位宽 Scalar 保持自身 dtype；
//! - `unary_float`（fract / sqrt / cbrt / 三角函数 / 指数对数）：Int/Float 输入结果
//!   都是 Float；浮点 dtype 的 Scalar 保持自身 dtype，整数 dtype 的 Scalar 升级 Float；
//! - `binary_float`（pow / hypot / atan2）：Int/Float 结果 Float；只有两个同 dtype
//!   浮点 Scalar 才保持 Scalar，本表只有接收者信息，故浮点 Scalar 接收者回落 `any`。
//!
//! 本表头两版（迁移期）刻意留空标量数值方法，理由是「HM 没有返回类型事实」——那是
//! 迁移期的缺口，不是设计：运行期一直支持这些方法，缺规则会让错标注与未知方法名
//! 都静默通过。强类型收口后按运行期事实补齐。

use crate::common::types::Type;

/// 已登记的数值标量方法名（诊断用）。
pub(super) const METHOD_NAMES: &[&str] = &[
    "dtype",
    "to_dtype",
    "to",
    "to_float",
    "to_int",
    "abs",
    "sign",
    "floor",
    "ceil",
    "round",
    "trunc",
    "fract",
    "sqrt",
    "cbrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "sinh",
    "cosh",
    "tanh",
    "exp",
    "log",
    "log2",
    "log10",
    "log1p",
    "pow",
    "hypot",
    "atan2",
    "is_nan",
    "is_inf",
    "is_finite",
];

/// 求数值标量接收者上 `method` 的返回类型；未登记返回 `None`。
pub(super) fn method_type(receiver: &Type, method: &str) -> Option<Type> {
    let ret = match method {
        "dtype" => Type::String,
        // 目标 dtype 由实参决定；表无实参信息，按 Tensor.to_dtype/to 的既有口径给出 `any`。
        "to_dtype" | "to" => Type::Any,
        "to_float" => Type::Float,
        "to_int" => Type::Int,
        "abs" | "sign" | "floor" | "ceil" | "round" | "trunc" => receiver.clone(),
        "fract" | "sqrt" | "cbrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh"
        | "cosh" | "tanh" | "exp" | "log" | "log2" | "log10" | "log1p" => float_result(receiver),
        // 结果 dtype 还取决于第二个实参；浮点 Scalar 接收者回落 `any`。
        "pow" | "hypot" | "atan2" => match receiver {
            Type::Scalar(dtype) if dtype.is_float() => Type::Any,
            _ => Type::Float,
        },
        "is_nan" | "is_inf" | "is_finite" => Type::Bool,
        _ => return None,
    };
    Some(ret)
}

/// `unary_float` 族结果：浮点 dtype 的 Scalar 保持自身 dtype，其余都是 Float。
fn float_result(receiver: &Type) -> Type {
    match receiver {
        Type::Scalar(dtype) if dtype.is_float() => receiver.clone(),
        _ => Type::Float,
    }
}
