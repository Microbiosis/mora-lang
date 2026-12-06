//! Bidirectional type checking over owned HIR.
//!
//! The core keeps the language type model in [`crate::common::types`], uses
//! [`crate::common::types::TypeArena`] for stable conclusions, and delegates
//! unification, substitution, instantiation, and HM metavariable generalization
//! to the existing solver. Unsupported HIR is rejected instead of receiving an
//! `Any`, `Unknown`, or `Error` conclusion.

mod check;
mod env;
mod generalize;
mod infer;

use std::collections::HashMap;
use std::fmt;

use crate::common::Span;
use crate::common::types::{EffectRow, Type, TypeArena, TypeId, TypeVarId};
use crate::typeck::solver::HMInference;
use crate::typeck::solver::env::collect_type_vars;
use crate::typeck::solver::error::TypeError as SolverTypeError;
use crate::typeck::solver::unify::{Constraint, SpannedConstraint, solve_spanned};

pub use env::Env;
pub use generalize::generalize;

/// A fail-closed error produced by the bidirectional core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    pub span: Span,
    pub kind: CoreErrorKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreErrorKind {
    /// The HIR uses a construct that this core does not yet define.
    UnsupportedHir(String),
    /// The HIR or an explicit annotation contains a recovery value.
    MalformedHir(String),
    /// A well-formed core construct failed a type rule.
    TypeError(String),
}

impl CoreError {
    fn unsupported_expr(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            kind: CoreErrorKind::UnsupportedHir(detail.into()),
        }
    }

    fn unsupported_stmt(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            kind: CoreErrorKind::UnsupportedHir(detail.into()),
        }
    }

    fn malformed(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            kind: CoreErrorKind::MalformedHir(detail.into()),
        }
    }

    fn type_error(error: SolverTypeError, fallback_span: Span) -> Self {
        Self {
            span: fallback_span,
            kind: CoreErrorKind::TypeError(error.to_string()),
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} at {}:{}",
            self.kind, self.span.line, self.span.column
        )
    }
}

impl std::error::Error for CoreError {}

#[derive(Debug, Clone)]
struct FnSignature {
    params: Vec<Type>,
    ret: Type,
    effect_row: EffectRow,
}

/// Stateful bidirectional checker for one compilation unit.
pub struct Checker<'arena> {
    arena: &'arena mut TypeArena,
    inference: HMInference,
    env: Env,
    functions: HashMap<String, FnSignature>,
    return_targets: Vec<Type>,
    expr_depth: usize,
}

impl<'arena> Checker<'arena> {
    pub fn new(arena: &'arena mut TypeArena) -> Self {
        Self::with_env(arena, Env::new())
    }

    fn with_env(arena: &'arena mut TypeArena, env: Env) -> Self {
        Self {
            arena,
            inference: HMInference::new(),
            env,
            functions: HashMap::new(),
            return_targets: Vec::new(),
            expr_depth: 0,
        }
    }

    pub fn resolve(&self, id: TypeId) -> &Type {
        self.arena.resolve(id)
    }

    pub fn define(&mut self, name: String, ty: Type) {
        self.env.define(name, ty);
    }

    pub(super) fn fresh_meta(&mut self) -> Type {
        self.inference.fresh_type_var()
    }

    pub(super) fn apply(&self, ty: &Type) -> Type {
        self.inference.subst.apply(ty)
    }

    pub(super) fn instantiate(&mut self, ty: &Type) -> Type {
        self.inference.instantiate_if_forall(ty)
    }

    pub(super) fn lookup_type(&mut self, name: &str, span: Span) -> Result<Type, CoreError> {
        let ty = self.env.lookup(name).cloned().ok_or_else(|| {
            CoreError::type_error(
                SolverTypeError::UnboundVariable {
                    name: name.to_string(),
                    span,
                },
                span,
            )
        })?;
        let instantiated = self.instantiate(&ty);
        Ok(self.apply(&instantiated))
    }

    pub(super) fn constrain_subtype(
        &mut self,
        sub: Type,
        sup: Type,
        span: Span,
    ) -> Result<(), CoreError> {
        Self::validate_success_type(&sub, span)?;
        Self::validate_success_type(&sup, span)?;
        let constraint = SpannedConstraint::new(
            Constraint::Subtype {
                sub: Box::new(sub),
                sup: Box::new(sup),
            },
            span,
        );
        self.inference.subst = solve_spanned(&constraint, &self.inference.subst)
            .map_err(|error| CoreError::type_error(error, span))?;
        Ok(())
    }

    pub(super) fn constrain_eq(
        &mut self,
        left: Type,
        right: Type,
        span: Span,
    ) -> Result<(), CoreError> {
        Self::validate_success_type(&left, span)?;
        Self::validate_success_type(&right, span)?;
        let constraint =
            SpannedConstraint::new(Constraint::Eq(Box::new(left), Box::new(right)), span);
        self.inference.subst = solve_spanned(&constraint, &self.inference.subst)
            .map_err(|error| CoreError::type_error(error, span))?;
        Ok(())
    }

    pub(super) fn annotation_type(
        hint: &crate::common::types::TypeHint,
        span: Span,
    ) -> Result<Type, CoreError> {
        let ty = hint.to_type().clone();
        Self::validate_success_type(&ty, span)?;
        Ok(ty)
    }

    pub(super) fn validate_success_type(ty: &Type, span: Span) -> Result<(), CoreError> {
        match ty {
            Type::Unknown | Type::Error => Err(CoreError::malformed(
                span,
                format!(
                    "recovery type `{}` cannot be a successful conclusion",
                    ty.name()
                ),
            )),
            Type::Union(members) if members.is_empty() => Err(CoreError::malformed(
                span,
                "empty union is an implicit any and cannot be a successful conclusion",
            )),
            Type::List(element) | Type::Channel(element) | Type::TaskHandle(element) => {
                Self::validate_success_type(element, span)
            }
            Type::Dict(key, value) => {
                Self::validate_success_type(key, span)?;
                Self::validate_success_type(value, span)
            }
            Type::Result_(ok, err) => {
                Self::validate_success_type(ok, span)?;
                Self::validate_success_type(err, span)
            }
            Type::Tuple(elements) => {
                for element in elements {
                    Self::validate_success_type(element, span)?;
                }
                Ok(())
            }
            Type::Union(members) => {
                for member in members {
                    Self::validate_success_type(member, span)?;
                }
                Ok(())
            }
            Type::Cons(head, tail) => {
                Self::validate_success_type(head, span)?;
                Self::validate_success_type(tail, span)
            }
            Type::Arrow(input, output, _) => {
                Self::validate_success_type(input, span)?;
                Self::validate_success_type(output, span)
            }
            Type::ForAll(_, inner) => Self::validate_success_type(inner, span),
            Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
                for generic in generics {
                    Self::validate_success_type(generic, span)?;
                }
                Ok(())
            }
            Type::Concrete {
                generics, traits, ..
            } => {
                for generic in generics {
                    Self::validate_success_type(generic, span)?;
                }
                for trait_ty in traits {
                    Self::validate_success_type(trait_ty, span)?;
                }
                Ok(())
            }
            Type::Tensor { dtype, .. } => Self::validate_success_type(dtype, span),
            _ => Ok(()),
        }
    }

    pub(super) fn intern_success(&mut self, ty: Type) -> Result<TypeId, CoreError> {
        let resolved = self.apply(&ty);
        Self::validate_success_type(&resolved, Span::default())?;
        Ok(self.arena.intern(resolved))
    }

    pub(super) fn env_free_vars_excluding(&self, excluded: Option<&str>) -> Vec<TypeVarId> {
        let mut vars = Vec::new();
        for (name, ty) in self.env.all_bindings() {
            if excluded.is_some_and(|excluded| excluded == name.as_str()) {
                continue;
            }
            vars.extend(collect_type_vars(&self.apply(&ty)));
        }
        vars.sort();
        vars.dedup();
        vars
    }
}
