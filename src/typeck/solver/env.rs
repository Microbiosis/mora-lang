//! v0.110.0: Type Environment for HM Inference
//!
//! Manages variable-to-type mappings with let-generalization support

use std::collections::HashMap;

use crate::common::ids::{SymbolId, SymbolTable};
use crate::common::types::{Type, TypeArena, TypeId, TypeVarId};

/// Type environment: maps interned [`SymbolId`] variable identities to interned [`TypeId`]s.
#[derive(Debug, Clone)]
pub struct TypeEnv {
    /// Binding map: `SymbolId -> TypeId` (could be ∀-quantified in the owning [`TypeArena`]).
    bindings: HashMap<SymbolId, TypeId>,

    /// Current level for scoping (higher in nested scopes).
    depth: usize,
}

impl TypeEnv {
    /// Create a new empty type environment
    pub fn new() -> Self {
        Self {
            bindings: HashMap::new(),
            depth: 0,
        }
    }

    /// Add a binding to the environment, interning `name` into `symbols` and `ty` into `arena`.
    pub fn add(
        &mut self,
        symbols: &mut SymbolTable,
        arena: &mut TypeArena,
        name: String,
        ty: Type,
    ) {
        let sym = symbols.intern(&name);
        let ty_id = arena.intern(ty);
        self.bindings.insert(sym, ty_id);
    }

    /// Bind an already-interned symbol to an already-interned type.
    pub(crate) fn add_id(&mut self, sym: SymbolId, ty_id: TypeId) {
        self.bindings.insert(sym, ty_id);
    }

    /// Get the type of a variable by name
    pub fn get<'a>(
        &self,
        symbols: &SymbolTable,
        arena: &'a TypeArena,
        name: &str,
    ) -> Option<&'a Type> {
        let sym = symbols.lookup(name)?;
        let &ty_id = self.bindings.get(&sym)?;
        Some(arena.resolve(ty_id))
    }

    /// Look up the interned [`TypeId`] bound to `sym`.
    pub(crate) fn get_id(&self, sym: SymbolId) -> Option<TypeId> {
        self.bindings.get(&sym).copied()
    }

    /// v0.75.18: 导出全部绑定（跨模块 import 符号表合并用）。
    pub fn all_bindings(&self, symbols: &SymbolTable, arena: &TypeArena) -> Vec<(String, Type)> {
        self.bindings
            .iter()
            .map(|(&sym, &ty_id)| {
                (
                    symbols.resolve(sym).to_string(),
                    arena.resolve(ty_id).clone(),
                )
            })
            .collect()
    }

    /// Iterate over all interned `(SymbolId, TypeId)` pairs without cloning names or types.
    pub(crate) fn all_binding_ids(&self) -> impl Iterator<Item = (SymbolId, TypeId)> + '_ {
        self.bindings.iter().map(|(&sym, &ty_id)| (sym, ty_id))
    }

    /// Check if a variable is bound
    pub fn contains(&self, symbols: &SymbolTable, name: &str) -> bool {
        symbols
            .lookup(name)
            .is_some_and(|sym| self.bindings.contains_key(&sym))
    }

    /// Return free variables in the current environment
    pub fn free_variables(&self, arena: &TypeArena) -> Vec<TypeVarId> {
        let mut free_vars = Vec::new();
        for &ty_id in self.bindings.values() {
            free_vars.extend(collect_type_vars(arena.resolve(ty_id)));
        }
        free_vars.sort();
        free_vars.dedup();
        free_vars
    }

    /// Enter a new scope (e.g., start of function body)
    pub fn enter_scope(&mut self) {
        self.depth += 1;
    }

    /// Exit the current scope
    pub fn exit_scope(&mut self) {
        if self.depth > 0 {
            self.depth -= 1;
        }
    }
}

impl Default for TypeEnv {
    fn default() -> Self {
        Self::new()
    }
}

/// Recursively collect all free type variable identifiers from a type.
pub(crate) fn collect_type_vars(ty: &Type) -> Vec<TypeVarId> {
    match ty {
        Type::TypeVar(id) => vec![id.clone()],
        Type::List(elem_ty) | Type::Channel(elem_ty) | Type::TaskHandle(elem_ty) => {
            collect_type_vars(elem_ty)
        }
        Type::Dict(key_ty, value_ty) => {
            let mut vars = collect_type_vars(key_ty);
            vars.extend(collect_type_vars(value_ty));
            vars
        }
        Type::Result_(ok_ty, err_ty) => {
            let mut vars = collect_type_vars(ok_ty);
            vars.extend(collect_type_vars(err_ty));
            vars
        }
        Type::Tuple(elems) => elems.iter().flat_map(|e| collect_type_vars(e)).collect(),
        Type::Union(members) => members.iter().flat_map(collect_type_vars).collect(),
        Type::Cons(h, t) => {
            let mut vars = collect_type_vars(h);
            vars.extend(collect_type_vars(t));
            vars
        }
        Type::Arrow(input, output, _) => {
            let mut vars = collect_type_vars(input);
            vars.extend(collect_type_vars(output));
            vars
        }
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
            generics.iter().flat_map(collect_type_vars).collect()
        }
        Type::Concrete {
            generics, traits, ..
        } => {
            let mut vars: Vec<TypeVarId> = generics.iter().flat_map(collect_type_vars).collect();
            vars.extend(traits.iter().flat_map(collect_type_vars));
            vars
        }
        Type::ForAll(bound, inner_ty) => collect_type_vars(inner_ty)
            .into_iter()
            .filter(|v| !bound.contains(v))
            .collect(),
        Type::Tensor {
            dtype,
            shape,
            device,
        } => {
            let mut vars = collect_type_vars(dtype);
            match shape {
                crate::common::types::ShapeType::Unranked(Some(var)) => vars.push(var.clone()),
                crate::common::types::ShapeType::Unranked(None) => {}
                crate::common::types::ShapeType::Ranked(dims) => {
                    for d in dims {
                        d.collect_vars(&mut vars);
                    }
                }
            }
            if let crate::common::types::DeviceType::Var(var) = device {
                vars.push(var.clone());
            }
            vars
        }
        Type::Fin(dim) => {
            let mut vars = Vec::new();
            dim.collect_vars(&mut vars);
            vars
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_add_get() {
        let mut symbols = SymbolTable::new();
        let mut arena = TypeArena::new();
        let mut env = TypeEnv::new();
        env.add(&mut symbols, &mut arena, "x".to_string(), Type::Int);
        env.add(&mut symbols, &mut arena, "y".to_string(), Type::String);

        assert_eq!(env.get(&symbols, &arena, "x"), Some(&Type::Int));
        assert_eq!(env.get(&symbols, &arena, "y"), Some(&Type::String));
        assert_eq!(env.get(&symbols, &arena, "z"), None);
        assert!(env.contains(&symbols, "x"));
        assert!(!env.contains(&symbols, "z"));
        assert_eq!(env.all_bindings(&symbols, &arena).len(), 2);
    }

    #[test]
    fn test_free_variables_empty() {
        let arena = TypeArena::new();
        let env = TypeEnv::new();
        assert!(env.free_variables(&arena).is_empty());
    }

    #[test]
    fn test_free_variables_with_typevars() {
        let mut symbols = SymbolTable::new();
        let mut arena = TypeArena::new();
        let mut env = TypeEnv::new();
        env.add(&mut symbols, &mut arena, "f".to_string(), Type::Closure);

        let vars = env.free_variables(&arena);
        assert!(vars.is_empty());
    }
}
