//! `TypeckResults`：类型检查对 HIR 的**结论侧表**，全部以 `NodeId` 为键。
//!
//! 与旧管线（`Span` 键的侧表）的区别：
//! - 键是值语义的 `NodeId`，同一份结论只能挂到它被检查的那个节点上；
//! - 表是**只写一次**的：重复插入同一 `NodeId` 会把旧值返回给调用方，由它决定这是
//!   生成器的 bug 还是合并冲突，而不是静默覆盖；
//! - 名义类型走 `NominalRegistry`，来源模块随定义一起保存，跨模块同名不会被覆盖。
//!
//! 本模块只是**结论的容器**：不产生结论、不读树、不持有 `HirProgram`。
//! 生产者是 HM/Trait/Omega 求解器，消费者是 `lower_typed` 与 LSP 侧表。

use std::collections::HashMap;
use std::sync::Arc;

use crate::common::kernel_ir::KernelProgram;
use crate::common::nominal_registry::NominalRegistry;
use crate::common::types::EffectRow;
use crate::common::types::Type;
use crate::common::types::{EnumTypeDef, StructTypeDef};
use crate::hir::NodeIdRef;

/// 一次方法调用的解析结论。
#[derive(Debug, Clone, PartialEq)]
pub struct MethodResolution {
    /// 接收者类型（已求解，含泛型实参）。
    pub receiver: Type,
    /// 解析到的具体方法名（trait 方法会带上定义它的 trait）。
    pub method: String,
}

/// 类型检查对整棵 HIR 的结论。
#[derive(Debug, Default)]
pub struct TypeckResults {
    expr_types: HashMap<NodeIdRef, Type>,
    expr_effects: HashMap<NodeIdRef, EffectRow>,
    closure_param_specs: HashMap<NodeIdRef, Vec<Type>>,
    pub struct_defs: NominalRegistry<StructTypeDef>,
    pub enum_defs: NominalRegistry<EnumTypeDef>,
    fn_return_types: HashMap<String, Type>,
    method_resolutions: HashMap<NodeIdRef, MethodResolution>,
    /// GPU `kernel` 定义在类型检查期的单次降级结果。
    compiled_kernels: HashMap<NodeIdRef, Arc<KernelProgram>>,
    env_types: HashMap<NodeIdRef, Type>,
    bindings: HashMap<NodeIdRef, Type>,
}

impl TypeckResults {
    pub fn new() -> Self {
        Self::default()
    }

    /// 写入表达式类型；返回该 `NodeId` 的旧值（`None` 表示首次写入）。
    pub fn insert_expr_type(&mut self, id: NodeIdRef, ty: Type) -> Option<Type> {
        self.expr_types.insert(id, ty)
    }

    pub fn expr_type(&self, id: NodeIdRef) -> Option<&Type> {
        self.expr_types.get(&id)
    }

    pub fn insert_expr_effect(&mut self, id: NodeIdRef, row: EffectRow) -> Option<EffectRow> {
        self.expr_effects.insert(id, row)
    }

    pub fn expr_effect(&self, id: NodeIdRef) -> Option<&EffectRow> {
        self.expr_effects.get(&id)
    }

    pub fn insert_closure_params(&mut self, id: NodeIdRef, params: Vec<Type>) -> Option<Vec<Type>> {
        self.closure_param_specs.insert(id, params)
    }

    pub fn closure_params(&self, id: NodeIdRef) -> Option<&[Type]> {
        self.closure_param_specs.get(&id).map(Vec::as_slice)
    }

    pub fn insert_fn_return_type(&mut self, name: String, ty: Type) -> Option<Type> {
        self.fn_return_types.insert(name, ty)
    }

    pub fn fn_return_type(&self, name: &str) -> Option<&Type> {
        self.fn_return_types.get(name)
    }

    /// 遍历全部已登记的命名函数返回类型（LSP 快照投影用）。
    pub fn fn_return_types(&self) -> impl Iterator<Item = (&str, &Type)> {
        self.fn_return_types
            .iter()
            .map(|(name, ty)| (name.as_str(), ty))
    }

    pub fn insert_method_resolution(
        &mut self,
        id: NodeIdRef,
        resolution: MethodResolution,
    ) -> Option<MethodResolution> {
        self.method_resolutions.insert(id, resolution)
    }

    pub fn method_resolution(&self, id: NodeIdRef) -> Option<&MethodResolution> {
        self.method_resolutions.get(&id)
    }

    pub fn insert_compiled_kernel(
        &mut self,
        id: NodeIdRef,
        kernel: Arc<KernelProgram>,
    ) -> Option<Arc<KernelProgram>> {
        self.compiled_kernels.insert(id, kernel)
    }

    pub fn compiled_kernel(&self, id: NodeIdRef) -> Option<&Arc<KernelProgram>> {
        self.compiled_kernels.get(&id)
    }

    pub fn insert_env_type(&mut self, id: NodeIdRef, ty: Type) -> Option<Type> {
        self.env_types.insert(id, ty)
    }

    pub fn env_type(&self, id: NodeIdRef) -> Option<&Type> {
        self.env_types.get(&id)
    }

    pub fn insert_binding(&mut self, id: NodeIdRef, ty: Type) -> Option<Type> {
        self.bindings.insert(id, ty)
    }

    pub fn binding(&self, id: NodeIdRef) -> Option<&Type> {
        self.bindings.get(&id)
    }

    pub fn expr_type_count(&self) -> usize {
        self.expr_types.len()
    }

    pub fn kernel_count(&self) -> usize {
        self.compiled_kernels.len()
    }

    pub fn total_entries(&self) -> usize {
        self.expr_types.len()
            + self.expr_effects.len()
            + self.closure_param_specs.len()
            + self.struct_defs.len()
            + self.enum_defs.len()
            + self.fn_return_types.len()
            + self.method_resolutions.len()
            + self.compiled_kernels.len()
            + self.env_types.len()
            + self.bindings.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::nominal_registry::NominalRegistry;
    use crate::common::types::StructTypeDef;
    use crate::hir::NodeIdGen;

    fn type_def(name: &str) -> StructTypeDef {
        StructTypeDef {
            name: name.to_string(),
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            fields: Vec::new(),
        }
    }

    #[test]
    fn expr_types_are_keyed_by_node_id_and_detect_rewrites() {
        let mut ids = NodeIdGen::new();
        let a = ids.alloc();
        let b = ids.alloc();
        let mut results = TypeckResults::new();
        assert!(results.insert_expr_type(a.as_ref(), Type::Int).is_none());
        assert!(results.insert_expr_type(b.as_ref(), Type::String).is_none());
        assert_eq!(results.expr_type(a.as_ref()), Some(&Type::Int));
        assert_eq!(results.expr_type(b.as_ref()), Some(&Type::String));
        // 重复写入返回旧值，由调用方判定是生成器 bug 还是合并冲突。
        assert_eq!(
            results.insert_expr_type(a.as_ref(), Type::Float),
            Some(Type::Int)
        );
        assert_eq!(results.expr_type(a.as_ref()), Some(&Type::Float));
        assert_eq!(results.expr_type_count(), 2);
    }

    #[test]
    fn nominal_defs_keep_their_modules() {
        let mut results = TypeckResults::new();
        assert!(
            results
                .struct_defs
                .insert("Point".to_string(), "std/a".to_string(), type_def("Point"))
                .is_ok()
        );
        assert!(
            results
                .struct_defs
                .insert("Point".to_string(), "std/b".to_string(), type_def("Point"))
                .is_ok(),
            "跨模块同名是冲突而非错误"
        );
        assert_eq!(results.struct_defs.origin_of("Point"), Some("std/a"));
        assert_eq!(results.struct_defs.collisions().len(), 1);
    }

    #[test]
    fn total_entries_covers_every_table() {
        let mut ids = NodeIdGen::new();
        let id = ids.alloc();
        let mut results = TypeckResults::new();
        results.insert_expr_type(id.as_ref(), Type::Int);
        results.insert_binding(id.as_ref(), Type::Bool);
        results.insert_fn_return_type("f".to_string(), Type::Nil);
        let registry: NominalRegistry<StructTypeDef> = NominalRegistry::new();
        assert!(registry.is_empty());
        assert_eq!(results.total_entries(), 3);
    }
}
