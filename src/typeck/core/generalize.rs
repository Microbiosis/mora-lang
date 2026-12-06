//! Generalization rules for rigid schemes and Hindley-Milner inference.

use std::collections::HashSet;

use crate::common::types::{Type, TypeVarId};
use crate::typeck::solver::generalize::{collect_free_vars, generalize as generalize_hm};

use super::env::Env;

/// Quantify free rigid variables that are not bound by the environment.
///
/// This is the public scheme-level rule requested by the frontend rewrite:
/// inference metavariables are deliberately left untouched. HM `let` and
/// callable generalization uses [`generalize_scheme`], which delegates the
/// metavariable rule to the existing solver before adding explicit rigids.
pub use generalize_env as generalize;

pub fn generalize_env(env: &Env, ty: &Type) -> Type {
    generalize_rigids(ty, &env.free_variables())
}

pub(super) fn generalize_rigids(ty: &Type, free_in_env: &[TypeVarId]) -> Type {
    let env_set: HashSet<&TypeVarId> = free_in_env.iter().collect();
    let mut vars: Vec<TypeVarId> = collect_free_vars(ty)
        .into_iter()
        .filter(|var| matches!(var, TypeVarId::Rigid(_)) && !env_set.contains(var))
        .collect();
    vars.sort();
    vars.dedup();

    wrap_forall(vars, ty.clone())
}

/// Generalize both solver-owned metavariables and explicit rigid variables.
pub(super) fn generalize_scheme(ty: &Type, free_in_env: &[TypeVarId]) -> Type {
    let hm = generalize_hm(ty, free_in_env);
    let (mut vars, inner) = match hm {
        Type::ForAll(vars, inner) => (vars, *inner),
        other => (Vec::new(), other),
    };
    let env_set: HashSet<&TypeVarId> = free_in_env.iter().collect();
    vars.extend(
        collect_free_vars(&inner)
            .into_iter()
            .filter(|var| matches!(var, TypeVarId::Rigid(_)) && !env_set.contains(var)),
    );
    vars.sort();
    vars.dedup();

    wrap_forall(vars, inner)
}

fn wrap_forall(vars: Vec<TypeVarId>, ty: Type) -> Type {
    if vars.is_empty() {
        ty
    } else {
        Type::ForAll(vars, Box::new(ty))
    }
}
