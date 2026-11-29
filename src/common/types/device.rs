//! 静态设备位置表示 DeviceType（Tensor<DType, Shape, Device> 的设备参数）。

use super::TypeVarId;

/// Stage 3B: Static tensor device placement representation in `Type::Tensor`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeviceType {
    /// Concrete placement (`cpu`, `cuda:0`, `metal:0`).
    Concrete(crate::common::Device),
    /// Polymorphic device parameter (`Dev` in `Tensor<D, S, Dev>` or meta inference var).
    Var(TypeVarId),
    /// Unconstrained device wildcard (`_` or bare `tensor`).
    Any,
}
