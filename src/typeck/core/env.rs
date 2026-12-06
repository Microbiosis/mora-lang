//! Lexical type environments for the bidirectional core.

use crate::common::types::{Type, TypeVarId};
use crate::typeck::solver::env::TypeEnv;

/// A stack of lexical type scopes.
///
/// Each scope reuses the solver's [`TypeEnv`] binding and free-variable model;
/// the stack adds the removal semantics that the solver's depth-only environment
/// intentionally does not provide.
#[derive(Debug, Clone)]
pub struct Env {
    scopes: Vec<TypeEnv>,
}

impl Env {
    pub fn new() -> Self {
        Self {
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
            .add(name, ty);
    }

    pub(super) fn lookup(&self, name: &str) -> Option<&Type> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    pub(super) fn free_variables(&self) -> Vec<TypeVarId> {
        let mut vars = Vec::new();
        for scope in &self.scopes {
            vars.extend(scope.free_variables());
        }
        vars.sort();
        vars.dedup();
        vars
    }

    pub(super) fn all_bindings(&self) -> Vec<(String, Type)> {
        self.scopes.iter().flat_map(TypeEnv::all_bindings).collect()
    }
}

impl Default for Env {
    fn default() -> Self {
        Self::new()
    }
}
