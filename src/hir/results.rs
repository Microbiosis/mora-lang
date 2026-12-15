//! HIR specialization of the neutral typed-result contract.
//!
//! `common` owns the generic `TypeckResults<K>` container; HIR specializes it with its
//! sealed `NodeIdRef` so the neutral layer never depends on `hir` and no module outside
//! `hir` can mint a node identity handle.

pub type TypeckResults = crate::common::results::TypeckResults<crate::hir::id::NodeIdRef>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::nominal_registry::NominalRegistry;
    use crate::common::types::{StructTypeDef, Type};
    use crate::hir::NodeIdGen;

    fn type_def(name: &str) -> StructTypeDef {
        StructTypeDef {
            name: name.to_string(),
            nominal_id: None,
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
        let a_id = results
            .expr_type_id(a.as_ref())
            .expect("interned expr type id");
        assert_eq!(results.resolve_type(a_id), &Type::Int);
        assert_eq!(results.expr_type(a.as_ref()), Some(&Type::Int));
        assert_eq!(results.expr_type(b.as_ref()), Some(&Type::String));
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
        let f_sym = results.symbols().lookup("f").expect("interned fn symbol");
        let f_ret = results
            .fn_return_type_id(f_sym)
            .expect("interned fn return id");
        assert_eq!(results.resolve_symbol(f_sym), "f");
        assert_eq!(results.resolve_type(f_ret), &Type::Nil);
        let registry: NominalRegistry<StructTypeDef> = NominalRegistry::new();
        assert!(registry.is_empty());
        assert_eq!(results.total_entries(), 3);
    }
}
