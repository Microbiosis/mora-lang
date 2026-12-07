//! 类型数据模型的算法层：兼容 / 子类型 / 显示 / hint 解析 / 维度与设备兼容判定。
//!
//! 数据定义唯一位于 crate::common::types；本模块提供同一批类型的 impl 块与
//! 纯函数（Rust 允许 impl 与类型定义跨模块，同属一个 crate）。

pub mod device;
pub mod dim;
pub mod effect_row;
pub mod hint;
pub mod shape;
pub mod type_def;

use crate::common::types::Type;

/// v0.13: 判断类型是否是空 Union (即原 Any 占位)
pub fn is_empty_union(ty: &Type) -> bool {
    matches!(ty, Type::Union(m) if m.is_empty())
}

/// 检查是否是已知的内置类型名（大小写不敏感）
pub fn is_known_type(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        "string"
            | "char"
            | "int"
            | "i4"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "float"
            | "f16"
            | "bf16"
            | "fp8"
            | "f32"
            | "f64"
            | "number"
            | "bool"
            | "nil"
            | "list"
            | "dict"
            | "tensor"
            | "task"
            | "closure"
            | "result"
            | "casterror"
            | "atom"
            | "compose"
            | "partial"
            | "macro"
            | "any"
    ) || lower.starts_with("list<")
        || lower.starts_with("dict<")
        || lower.starts_with("tensor<")
        || lower.starts_with("result<")
        || lower.starts_with("dyn ")
}
