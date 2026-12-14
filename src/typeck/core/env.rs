//! Lexical type environments for the bidirectional core.

use crate::common::ids::SymbolTable;
use crate::common::types::{Type, TypeArena, TypeVarId};
use crate::typeck::solver::env::{TypeEnv, collect_type_vars};

/// A stack of lexical type scopes.
///
/// Each scope reuses the solver's [`TypeEnv`] (`HashMap<SymbolId, TypeId>`)
/// binding model against a shared [`SymbolTable`] and [`TypeArena`]; the stack
/// adds the removal semantics that the solver's depth-only environment
/// intentionally does not provide.
#[derive(Debug, Clone)]
pub struct Env {
    symbols: SymbolTable,
    arena: TypeArena,
    scopes: Vec<TypeEnv>,
}

impl Env {
    pub fn new() -> Self {
        Self {
            symbols: SymbolTable::new(),
            arena: TypeArena::new(),
            scopes: vec![TypeEnv::new()],
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(TypeEnv::new());
    }

    pub(super) fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    pub fn define(&mut self, name: String, ty: Type) {
        self.scopes
            .last_mut()
            .expect("type environment always has a root scope")
            .add(&mut self.symbols, &mut self.arena, name, ty);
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
