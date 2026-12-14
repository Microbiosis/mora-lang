//! Mora 语言类型数据模型（唯一 home）。
//!
//! 本目录只定义类型表示本身：Type / ShapeType / DeviceType / TypeVarId /
//! DimExpr / DimOp / EffectRow / TypeHint，不包含算法。兼容 / 子类型 / 显示 /
//! 维度规范化等算法位于 crate::typeck::model（同 crate 的 impl 块，
//! 按 Rust 规则可跨模块）。
//!
//! 依赖方向：hir / mir / runtime 只依赖本目录，不依赖 typeck；typeck 依赖本目录。

mod arena;
mod device;
mod effect;
mod hint;
mod nominal;
mod shape;
mod type_def;

pub use arena::{DeviceId, EffectRowId, NominalId, ShapeId, TypeArena, TypeId};
pub use device::DeviceType;
pub use effect::{EffectRow, ambient};
pub use hint::TypeHint;
pub use nominal::{EnumTypeDef, StructFieldTypeDef, StructTypeDef};
pub use shape::ShapeType;
pub use type_def::{DimExpr, DimOp, GenericParamKind, Type, TypeVarId};
