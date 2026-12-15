//! 名义类型定义的数据模型（struct/enum 的编译期布局）。
//!
//! 这些定义由 HIR 预扫描产出、由 HM/Trait/Omega 求解器消费，也随 \
//! TypeckResults 侧表跨阶段传递；放在中立数据层避免 hir/runtime 依赖 typeck。

use super::{GenericParamKind, NominalId, Type};

/// 名义 struct 的一个字段：名字 + 字段类型 + 默认值标记 + 编译期 @tag 元数据。
#[derive(Debug, Clone)]
pub struct StructFieldTypeDef {
    pub name: String,
    pub ty: Type,
    pub has_default: bool,
    pub tags: Vec<(String, String)>,
}

/// 名义泛型 struct 的完整编译期布局。
#[derive(Debug, Clone)]
pub struct StructTypeDef {
    pub name: String,
    /// Interned nominal identity when produced by a checker with a `TypeArena`.
    pub nominal_id: Option<NominalId>,
    pub type_params: Vec<String>,
    pub const_params: Vec<String>,
    pub param_kinds: Vec<(String, GenericParamKind)>,
    pub fields: Vec<StructFieldTypeDef>,
}

/// 名义泛型 enum 的完整编译期布局（载荷类型逐变体保存）。
#[derive(Debug, Clone)]
pub struct EnumTypeDef {
    pub name: String,
    /// Interned nominal identity when produced by a checker with a `TypeArena`.
    pub nominal_id: Option<NominalId>,
    pub type_params: Vec<String>,
    pub const_params: Vec<String>,
    pub param_kinds: Vec<(String, GenericParamKind)>,
    pub variants: Vec<(String, Vec<Type>)>,
}
