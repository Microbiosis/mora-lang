//! 用户显式类型注解边界类型 [TypeHint]。
//!
//! 透明包装 [Type]，用于在 HIR / TypedHIR 中区分「源码显式书写的类型注解」
//! 与 HM 约束求解器的推断产物。构造与显示算法位于 crate::typeck::model::hint。

use super::Type;

/// 用户显式类型注解包装类型。
#[derive(Debug, Clone, PartialEq)]
pub struct TypeHint(pub Type);
