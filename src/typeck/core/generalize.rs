//! Generalization rules for rigid schemes and Hindley-Milner inference.

use std::collections::HashSet;

use crate::common::types::{Type, TypeArena, TypeId, TypeVarId};
use crate::typeck::solver::generalize::{collect_free_vars, generalize as generalize_hm};

use super::env::Env;

/// Quantify free rigid variables that are not bound by the environment.
///
/// This is the public scheme-level rule requested by the frontend rewrite:
/// inference metavariables are deliberately left untouched. HM `let` and
/// callable generalization uses [`generalize_scheme`], which delegates the
/// metavariable rule to the existing solver before adding explicit rigids.
///
/// Both rules read the environment through [`Env::free_variables_with`], the
/// single substitution-aware free-variable computation.
pub use generalize_env as generalize;

pub fn generalize_env(env: &Env, ty: &Type) -> Type {
    let free = env.free_variables_with(None, &|binding: &Type| binding.clone());
    generalize_rigids(ty, &free)
}

/// Quantify free rigid variables on an arena-interned type and re-intern the scheme.
pub fn generalize_id(arena: &mut TypeArena, env: &Env, ty: TypeId) -> TypeId {
    let resolved = arena.resolve(ty).clone();
    let generalized = generalize_env(env, &resolved);
    arena.intern(generalized)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::Span;
    use crate::typeck::solver::unify::{
        Constraint, SpannedConstraint, Substitution, solve_spanned,
    };

    /// A substitution that renames `Meta(from)` to `Meta(to)`.
    fn renaming_substitution(from: u32, to: u32) -> Substitution {
        let constraint = SpannedConstraint::new(
            Constraint::Eq(
                Box::new(Type::TypeVar(TypeVarId::Meta(from))),
                Box::new(Type::TypeVar(TypeVarId::Meta(to))),
            ),
            Span::new(1, 1),
        );
        solve_spanned(&constraint, &Substitution::new()).expect("metavariable renaming must solve")
    }

    #[test]
    fn environment_free_variables_follow_the_substitution() {
        let mut env = Env::new();
        env.define("y".to_string(), Type::TypeVar(TypeVarId::Meta(1)));
        let subst = renaming_substitution(1, 2);
        let ty = Type::TypeVar(TypeVarId::Meta(2));

        let raw = env.free_variables_with(None, &|binding: &Type| binding.clone());
        let aware = env.free_variables_with(None, &|binding: &Type| subst.apply(binding));

        assert_eq!(raw, vec![TypeVarId::Meta(1)]);
        assert_eq!(aware, vec![TypeVarId::Meta(2)]);
        // The environment still binds the renamed variable, so the scheme rule
        // must not quantify it; the raw computation would.
        assert_eq!(generalize_scheme(&ty, &aware), ty);
        assert_eq!(
            generalize_scheme(&ty, &raw),
            Type::ForAll(vec![TypeVarId::Meta(2)], Box::new(ty.clone()))
        );
    }
}
