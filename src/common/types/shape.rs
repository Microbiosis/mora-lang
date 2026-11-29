//! 静态形状表示 ShapeType（Tensor<DType, Shape, Device> 的形状参数）。

use super::{DimExpr, TypeVarId};

/// Stage 3B: Static tensor shape representation in `Type::Tensor`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ShapeType {
    /// Ranked shape with known rank and per-axis `DimExpr` (e.g., `[B, 128]`).
    Ranked(Vec<DimExpr>),
    /// Unranked / polymorphic shape (`None` = unconstrained wildcard shape, `Some(var)` = generic shape variable `S`).
    Unranked(Option<TypeVarId>),
}
