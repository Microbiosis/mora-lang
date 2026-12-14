//! Lexical type environments for the bidirectional core.

use std::collections::HashMap;

use crate::common::ids::{SymbolId, SymbolTable};
use crate::common::types::{Type, TypeArena, TypeVarId};
use crate::typeck::solver::env::{TypeEnv, collect_type_vars};

use super::Callable;

/// Per-binding lexical metadata alongside its interned type.
#[derive(Debug, Clone, Default)]
pub(super) struct BindingMeta {
    pub(super) mutable: bool,
    pub(super) callable: Option<Callable>,
}

/// A stack of lexical type scopes.
///
/// Each scope reuses the solver's [`TypeEnv`] (`HashMap<SymbolId, TypeId>`)
/// binding model against a shared [`SymbolTable`] and [`TypeArena`]; the stack
/// adds lexical pop semantics and mutability/callable metadata.
#[derive(Debug, Clone)]
pub struct Env {
    symbols: SymbolTable,
    arena: TypeArena,
    scopes: Vec<TypeEnv>,
    metas: Vec<HashMap<SymbolId, BindingMeta>>,
}

impl Env {
    pub fn new() -> Self {
        Self {
            symbols: SymbolTable::new(),
            arena: TypeArena::new(),
            scopes: vec![TypeEnv::new()],
            metas: vec![HashMap::new()],
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(TypeEnv::new());
        self.metas.push(HashMap::new());
    }

    pub(super) fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
            self.metas.pop();
        }
    }

    pub(super) fn scope_depth(&self) -> usize {
        self.scopes.len()
    }

    pub fn define(&mut self, name: String, ty: Type) {
        self.define_binding(name, ty, false, None);
    }

    pub(super) fn define_binding(
        &mut self,
        name: String,
        ty: Type,
        mutable: bool,
        callable: Option<Callable>,
    ) {
        let sym = self.symbols.intern(&name);
        self.scopes
            .last_mut()
            .expect("type environment always has a root scope")
            .add(&mut self.symbols, &mut self.arena, name, ty);
        self.metas
            .last_mut()
            .expect("type environment always has root metadata")
            .insert(sym, BindingMeta { mutable, callable });
    }

    pub(super) fn define_base(
        &mut self,
        name: String,
        ty: Type,
        mutable: bool,
        callable: Option<Callable>,
    ) {
        let sym = self.symbols.intern(&name);
        self.scopes
            .first_mut()
            .expect("type environment always has a root scope")
            .add(&mut self.symbols, &mut self.arena, name, ty);
        self.metas
            .first_mut()
            .expect("type environment always has root metadata")
            .insert(sym, BindingMeta { mutable, callable });
    }

    pub(super) fn update_root_type(&mut self, name: &str, ty: Type) {
        let Some(sym) = self.symbols.lookup(name) else {
            return;
        };
        if self.scopes[0].get_id(sym).is_none() {
            return;
        }
        let ty_id = self.arena.intern(ty);
        self.scopes[0].add_id(sym, ty_id);
    }

    pub(super) fn lookup(&self, name: &str) -> Option<&Type> {
        let sym = self.symbols.lookup(name)?;
        let ty_id = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get_id(sym))?;
        Some(self.arena.resolve(ty_id))
    }

    pub(super) fn lookup_binding(&self, name: &str) -> Option<(&Type, BindingMeta)> {
        let sym = self.symbols.lookup(name)?;
        for (scope, meta) in self.scopes.iter().zip(&self.metas).rev() {
            if let Some(ty_id) = scope.get_id(sym) {
                let info = meta.get(&sym).cloned().unwrap_or_default();
                return Some((self.arena.resolve(ty_id), info));
            }
        }
        None
    }

    pub(super) fn lookup_root(&self, name: &str) -> Option<&Type> {
        let sym = self.symbols.lookup(name)?;
        let ty_id = self.scopes.first()?.get_id(sym)?;
        Some(self.arena.resolve(ty_id))
    }

    /// True if `name` is bound in the root scope and not shadowed in any inner scope.
    pub(super) fn is_root_only(&self, name: &str) -> bool {
        let Some(sym) = self.symbols.lookup(name) else {
            return false;
        };
        if !self.scopes.first().is_some_and(|s| s.get_id(sym).is_some()) {
            return false;
        }
        self.scopes
            .iter()
            .rev()
            .position(|scope| scope.get_id(sym).is_some())
            == Some(self.scopes.len() - 1)
    }

    /// Snapshot all visible bindings (innermost shadowing outer) for effect-row receiver resolution.
    pub(super) fn visible_bindings(&self, apply: &dyn Fn(&Type) -> Type) -> Vec<(String, Type)> {
        let mut locals: HashMap<String, Type> = HashMap::new();
        for scope in &self.scopes {
            for (sym, ty_id) in scope.all_binding_ids() {
                let name = self.symbols.resolve(sym);
                let ty = apply(self.arena.resolve(ty_id));
                if super::type_util::is_open_operand(&ty) && !super::type_util::is_meta(&ty) {
                    locals.remove(name);
                } else {
                    locals.insert(name.to_string(), ty);
                }
            }
        }
        locals.into_iter().collect()
    }

    /// Every binding held in the outermost `depth` scopes.
    ///
    /// Used by `unpack` escape checking: a Skolem introduced inside the block
    /// must not have unified with any variable that existed before it.
    pub(super) fn bindings_in_outer_scopes(&self, depth: usize) -> Vec<(String, Type)> {
        let mut bindings = Vec::new();
        for scope in &self.scopes[..depth.min(self.scopes.len())] {
            for (sym, ty_id) in scope.all_binding_ids() {
                bindings.push((
                    self.symbols.resolve(sym).to_string(),
                    self.arena.resolve(ty_id).clone(),
                ));
            }
        }
        bindings
    }

    pub(super) fn symbols(&self) -> &SymbolTable {
        &self.symbols
    }

    /// Free type variables of every visible binding.
    ///
    /// `apply` is the substitution the caller wants the bindings read through;
    /// this is the single environment free-variable computation, so public
    /// generalization and the internal scheme rule can never disagree about
    /// which variables the environment still binds. `excluded` drops one name
    /// (used when a function generalizes over its own provisional signature).
    pub(super) fn free_variables_with(
        &self,
        excluded: Option<&str>,
        apply: &dyn Fn(&Type) -> Type,
    ) -> Vec<TypeVarId> {
        let excluded_sym = excluded.and_then(|name| self.symbols.lookup(name));
        let mut vars = Vec::new();
        for scope in &self.scopes {
            for (sym, ty_id) in scope.all_binding_ids() {
                if excluded_sym == Some(sym) {
                    continue;
                }
                vars.extend(collect_type_vars(&apply(self.arena.resolve(ty_id))));
            }
        }
        vars.sort();
        vars.dedup();
        vars
    }
}

impl Default for Env {
    fn default() -> Self {
        Self::new()
    }
}
