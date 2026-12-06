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

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::common::Span;
use crate::common::types::{
    DeviceType, DimExpr, EffectRow, ShapeType, Type, TypeArena, TypeId, TypeVarId,
};
use crate::typeck::hir_hm::{
    collect_eq_nil_vars, collect_non_nil_vars, stmt_assigns_var, strip_nil_from_union,
};
use crate::typeck::solver::HMInference;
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
    /// `Type::Any` reached a boundary where the core must not accept it.
    ///
    /// Mora's surface syntax has an explicit `any` annotation
    /// (`hir::type_syntax` lowers `any` to `Type::Any`), and the solver treats
    /// `Any` as universally compatible. Accepting it here would silently disable
    /// checking and let `Any` escape as an inferred conclusion, so this core
    /// rejects it with an explicit diagnostic instead. A later task must add an
    /// owned rule for `any` (for example an explicit dynamic boundary) rather
    /// than letting it flow through the checked rules.
    AnyNotAllowed(String),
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

    fn any_not_allowed(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            kind: CoreErrorKind::AnyNotAllowed(detail.into()),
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

/// Which side of an `if` a branch belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BranchSide {
    Then,
    Else,
}

/// Stateful bidirectional checker for one compilation unit.
pub struct Checker<'arena> {
    arena: &'arena mut TypeArena,
    inference: HMInference,
    env: Env,
    functions: HashMap<String, FnSignature>,
    return_targets: Vec<Type>,
    expr_depth: usize,
    /// Caller-supplied `Meta` ids mapped onto checker-internal metavariables.
    foreign_metas: HashMap<TypeVarId, TypeVarId>,
    /// Type ids this checker interned itself; anything else is caller-supplied.
    interned: HashSet<TypeId>,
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
            foreign_metas: HashMap::new(),
            interned: HashSet::new(),
        }
    }

    pub fn resolve(&self, id: TypeId) -> &Type {
        self.arena.resolve(id)
    }

    /// Bind a caller-supplied type in the root scope.
    ///
    /// The type crosses the checker boundary here, so its metavariables are
    /// imported first (see [`Self::import_foreign_type`]).
    pub fn define(&mut self, name: String, ty: Type) {
        let imported = self.import_foreign_type(&ty);
        self.env.define(name, imported);
    }

    /// Rename caller-supplied metavariables onto checker-internal ids.
    ///
    /// Internal fresh metavariables are minted from the same `Meta(0..)` space
    /// that callers can write by hand, so an unimported `Meta(n)` could alias an
    /// unrelated internal variable and let a caller constraint solve it. Every
    /// foreign id is therefore replaced by a fresh internal id on entry. The
    /// mapping is stable for the checker's lifetime, so types that share a
    /// foreign id keep sharing one internal variable.
    pub(super) fn import_foreign_type(&mut self, ty: &Type) -> Type {
        match ty {
            Type::TypeVar(id) => Type::TypeVar(self.import_meta(id)),
            Type::ForAll(vars, inner) => Type::ForAll(
                vars.iter().map(|var| self.import_meta(var)).collect(),
                Box::new(self.import_foreign_type(inner)),
            ),
            Type::List(element) => Type::List(Box::new(self.import_foreign_type(element))),
            Type::Channel(element) => Type::Channel(Box::new(self.import_foreign_type(element))),
            Type::TaskHandle(element) => {
                Type::TaskHandle(Box::new(self.import_foreign_type(element)))
            }
            Type::Dict(key, value) => Type::Dict(
                Box::new(self.import_foreign_type(key)),
                Box::new(self.import_foreign_type(value)),
            ),
            Type::Result_(ok, err) => Type::Result_(
                Box::new(self.import_foreign_type(ok)),
                Box::new(self.import_foreign_type(err)),
            ),
            Type::Tuple(elements) => Type::Tuple(
                elements
                    .iter()
                    .map(|element| Box::new(self.import_foreign_type(element)))
                    .collect(),
            ),
            Type::Union(members) => Type::Union(
                members
                    .iter()
                    .map(|member| self.import_foreign_type(member))
                    .collect(),
            ),
            Type::Cons(head, tail) => Type::Cons(
                Box::new(self.import_foreign_type(head)),
                Box::new(self.import_foreign_type(tail)),
            ),
            Type::Arrow(input, output, row) => Type::Arrow(
                Box::new(self.import_foreign_type(input)),
                Box::new(self.import_foreign_type(output)),
                row.clone(),
            ),
            Type::Trait { name, generics } => Type::Trait {
                name: name.clone(),
                generics: generics
                    .iter()
                    .map(|generic| self.import_foreign_type(generic))
                    .collect(),
            },
            Type::TraitObject {
                trait_name,
                generics,
            } => Type::TraitObject {
                trait_name: trait_name.clone(),
                generics: generics
                    .iter()
                    .map(|generic| self.import_foreign_type(generic))
                    .collect(),
            },
            Type::Concrete {
                name,
                generics,
                traits,
            } => Type::Concrete {
                name: name.clone(),
                generics: generics
                    .iter()
                    .map(|generic| self.import_foreign_type(generic))
                    .collect(),
                traits: traits
                    .iter()
                    .map(|trait_ty| self.import_foreign_type(trait_ty))
                    .collect(),
            },
            Type::Tensor {
                dtype,
                shape,
                device,
            } => Type::Tensor {
                dtype: Box::new(self.import_foreign_type(dtype)),
                shape: self.import_shape(shape),
                device: self.import_device(device),
            },
            other => other.clone(),
        }
    }

    fn import_meta(&mut self, id: &TypeVarId) -> TypeVarId {
        if !matches!(id, TypeVarId::Meta(_)) {
            return id.clone();
        }
        if let Some(internal) = self.foreign_metas.get(id) {
            return internal.clone();
        }
        let internal = self.inference.fresh_type_var_id();
        self.foreign_metas.insert(id.clone(), internal.clone());
        internal
    }

    fn import_shape(&mut self, shape: &ShapeType) -> ShapeType {
        match shape {
            ShapeType::Unranked(Some(id)) => ShapeType::Unranked(Some(self.import_meta(id))),
            ShapeType::Unranked(None) => ShapeType::Unranked(None),
            ShapeType::Ranked(dims) => ShapeType::Ranked(
                dims.iter()
                    .map(|dim| self.import_dim(dim))
                    .collect::<Vec<_>>(),
            ),
        }
    }

    fn import_dim(&mut self, dim: &DimExpr) -> DimExpr {
        match dim {
            DimExpr::Var(id) => match self.import_meta(&TypeVarId::Meta(*id)) {
                TypeVarId::Meta(internal) => DimExpr::Var(internal),
                TypeVarId::Rigid(symbol) => DimExpr::Symbolic(symbol),
            },
            DimExpr::BinOp(op, left, right) => DimExpr::BinOp(
                *op,
                Box::new(self.import_dim(left)),
                Box::new(self.import_dim(right)),
            ),
            other => other.clone(),
        }
    }

    fn import_device(&mut self, device: &DeviceType) -> DeviceType {
        match device {
            DeviceType::Var(id) => DeviceType::Var(self.import_meta(id)),
            other => other.clone(),
        }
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

    /// Solve a numeric constraint whose result is not part of the conclusion.
    pub(super) fn constrain_numeric(
        &mut self,
        left: Type,
        right: Type,
        allow_string: bool,
        span: Span,
    ) -> Result<(), CoreError> {
        Self::validate_success_type(&left, span)?;
        Self::validate_success_type(&right, span)?;
        let constraint = SpannedConstraint::new(
            Constraint::Numeric(crate::typeck::solver::unify::BinaryConstraint {
                left: Box::new(left),
                right: Box::new(right),
                result: None,
                allow_string,
            }),
            span,
        );
        self.inference.subst = solve_spanned(&constraint, &self.inference.subst)
            .map_err(|error| CoreError::type_error(error, span))?;
        Ok(())
    }

    pub(super) fn annotation_type(
        &mut self,
        hint: &crate::common::types::TypeHint,
        span: Span,
    ) -> Result<Type, CoreError> {
        let ty = self.import_foreign_type(hint.to_type());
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
            Type::Any => Err(CoreError::any_not_allowed(
                span,
                "`any` cannot be a checked conclusion: the solver treats it as universally \
                 compatible, so accepting it would silently disable checking",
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

    /// Whether this checker interned `id` itself.
    ///
    /// Ids the checker produced already live in its own metavariable space;
    /// every other id in the shared arena came from the caller and must cross
    /// the import boundary before it can be used in a rule.
    pub(super) fn owns_type_id(&self, id: TypeId) -> bool {
        self.interned.contains(&id)
    }

    pub(super) fn intern_success(&mut self, ty: Type, span: Span) -> Result<TypeId, CoreError> {
        let resolved = self.apply(&ty);
        Self::validate_success_type(&resolved, span)?;
        let id = self.arena.intern(resolved);
        self.interned.insert(id);
        Ok(id)
    }

    /// Free type variables of the environment as currently known.
    ///
    /// Bindings are read through `apply`, so a substitution that renames or
    /// solves an environment variable is reflected here. This is the single
    /// environment free-variable computation shared by public generalization and
    /// the internal scheme rule.
    pub(super) fn env_free_vars_excluding(&self, excluded: Option<&str>) -> Vec<TypeVarId> {
        self.env
            .free_variables_with(excluded, &|binding: &Type| self.apply(binding))
    }

    /// Flow-sensitive `nil` narrowing bindings for one `if` branch.
    ///
    /// `x != nil` narrows `x` in the then branch and `x == nil` narrows it in
    /// the else branch; a branch that assigns the variable is left un-narrowed.
    pub(super) fn narrowed_bindings(
        &mut self,
        cond: &crate::hir::HirExpr,
        branch: &crate::hir::HirStmt,
        side: BranchSide,
    ) -> Vec<(String, Type)> {
        let mut candidates = Vec::new();
        match side {
            BranchSide::Then => collect_non_nil_vars(cond, &mut candidates),
            BranchSide::Else => collect_eq_nil_vars(cond, &mut candidates),
        }
        let mut narrowed = Vec::new();
        for name in candidates {
            if stmt_assigns_var(branch, &name) {
                continue;
            }
            let Some(binding) = self.env.lookup(&name).cloned() else {
                continue;
            };
            let resolved = self.apply(&binding);
            if let Some(narrowed_ty) = strip_nil_from_union(&resolved) {
                narrowed.push((name, narrowed_ty));
            }
        }
        narrowed
    }
}
