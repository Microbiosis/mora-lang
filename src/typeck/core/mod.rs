//! Bidirectional type checking over owned HIR.
//!
//! The core keeps the language type model in [`crate::common::types`], uses
//! [`crate::common::types::TypeArena`] for stable conclusions, and delegates
//! unification, substitution, instantiation, and HM metavariable generalization
//! to the existing solver. Unsupported HIR is rejected instead of receiving an
//! implicit dynamic, `Unknown`, or `Error` conclusion.

pub(crate) mod branch;
mod check;
pub(crate) mod diagnostics;
mod env;
mod generalize;
mod infer;
#[cfg(test)]
mod tests;
pub(crate) mod type_util;

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::common::Span;
use crate::common::diagnostic::Diagnostic;
use crate::common::ids::{SymbolId, SymbolTable};
use crate::common::results::MethodEffectKey;
use crate::common::span::SourceSpan;
use crate::common::type_error::TypeError;
use crate::common::types::{
    DeviceType, DimExpr, EffectRow, EffectRowId, ShapeType, Type, TypeArena, TypeId, TypeVarId,
};
use crate::hir::results::TypeckResults;
use crate::hir::{HirProgram, NodeIdRef};
use crate::typeck::modules::ImportedModuleInfo;
use crate::typeck::solver::HMInference;
use crate::typeck::solver::error::TypeError as SolverTypeError;
use crate::typeck::solver::unify::{Constraint, SpannedConstraint, solve_spanned};

use branch::{collect_eq_nil_vars, collect_non_nil_vars, stmt_assigns_var, strip_nil_from_union};

pub use env::Env;
pub use generalize::{generalize, generalize_id};

/// Interned output of whole-program bidirectional type checking.
#[derive(Debug)]
pub struct CoreCheckOutput {
    pub results: TypeckResults,
    pub errors: Vec<TypeError>,
    pub diagnostics: Vec<Diagnostic>,
    pub top_bindings: Vec<(SymbolId, TypeId)>,
    pub fn_effect_rows: HashMap<SymbolId, EffectRowId>,
    pub method_effect_rows: HashMap<MethodEffectKey, EffectRowId>,
    pub method_dispatch_rows: HashMap<(String, String), EffectRowId>,
    pub imported_infos: Vec<ImportedModuleInfo>,
    pub known_named_types: HashSet<String>,
}

/// Check a whole [`HirProgram`] in program mode (explicit user `any` annotations
/// allowed per ADR §6.3, multi-error accumulation with internal recovery).
pub fn check_program(program: &HirProgram) -> CoreCheckOutput {
    let mut arena = TypeArena::new();
    let mut checker = Checker::new_program(&mut arena);
    checker.run_program_body(program);
    let symbols = SymbolTable::new();
    let recorded_exprs = std::mem::take(&mut checker.recorded_exprs);
    let recorded_bindings = std::mem::take(&mut checker.recorded_bindings);
    let errors = std::mem::take(&mut checker.errors);
    let diagnostics = std::mem::take(&mut checker.diagnostics);
    let subst = checker.inference.subst.clone();
    drop(checker);

    let mut results = TypeckResults::with_arena(arena, symbols);
    let mut subst = subst;
    for (id, raw_id) in recorded_exprs {
        let resolved = subst.apply_id(results.arena_mut(), raw_id);
        let _ = results.insert_expr_type_id(id, resolved);
    }
    for (id, raw_id) in recorded_bindings {
        let resolved = subst.apply_id(results.arena_mut(), raw_id);
        let _ = results.insert_binding_id(id, resolved);
    }
    CoreCheckOutput {
        results,
        errors,
        diagnostics,
        top_bindings: Vec::new(),
        fn_effect_rows: HashMap::new(),
        method_effect_rows: HashMap::new(),
        method_dispatch_rows: HashMap::new(),
        imported_infos: Vec::new(),
        known_named_types: HashSet::new(),
    }
}

/// A fail-closed error produced by the bidirectional core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    pub span: Span,
    pub source_span: Option<SourceSpan>,
    pub kind: CoreErrorKind,
    code: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreErrorKind {
    /// The HIR uses a construct that this core does not yet define.
    UnsupportedHir(String),
    /// The HIR or an explicit annotation contains a recovery value.
    MalformedHir(String),
    /// A well-formed core construct failed a type rule.
    TypeError(String),
    /// Dynamic `any` reached a boundary where strict checking must reject it.
    AnyNotAllowed(String),
}

impl CoreError {
    pub(super) fn unsupported_expr(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            source_span: None,
            kind: CoreErrorKind::UnsupportedHir(detail.into()),
            code: "E3004",
        }
    }

    pub(super) fn unsupported_stmt(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            source_span: None,
            kind: CoreErrorKind::UnsupportedHir(detail.into()),
            code: "E3004",
        }
    }

    pub(super) fn malformed(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            source_span: None,
            kind: CoreErrorKind::MalformedHir(detail.into()),
            code: "E3004",
        }
    }

    pub(super) fn any_not_allowed(span: Span, detail: impl Into<String>) -> Self {
        Self {
            span,
            source_span: None,
            kind: CoreErrorKind::AnyNotAllowed(detail.into()),
            code: "E3005",
        }
    }

    pub(super) fn type_error(error: SolverTypeError, fallback_span: Span) -> Self {
        let code = match &error {
            SolverTypeError::UnboundVariable { .. } => "E3002",
            SolverTypeError::ArityMismatch { .. } | SolverTypeError::NotAClosure { .. } => "E3003",
            _ => "E3001",
        };
        Self {
            span: fallback_span,
            source_span: None,
            kind: CoreErrorKind::TypeError(error.to_string()),
            code,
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
    /// ADR §6.3: user-written explicit `any` annotations are permitted in
    /// whole-program mode (`check_program*`), while strict unit mode
    /// (`Checker::new`) rejects dynamic `any` fail-closed.
    allow_explicit_any: bool,
    /// Whole-program recovery mode: accumulate diagnostics and continue with
    /// internal recovery poison so multi-error checking and LSP snapshots work.
    recovery_mode: bool,
    recorded_exprs: Vec<(NodeIdRef, TypeId)>,
    recorded_bindings: Vec<(NodeIdRef, TypeId)>,
    errors: Vec<TypeError>,
    diagnostics: Vec<Diagnostic>,
}

impl<'arena> Checker<'arena> {
    pub fn new(arena: &'arena mut TypeArena) -> Self {
        Self::with_env(arena, Env::new(), false, false)
    }

    pub(super) fn new_program(arena: &'arena mut TypeArena) -> Self {
        Self::with_env(arena, Env::new(), true, true)
    }

    fn with_env(
        arena: &'arena mut TypeArena,
        env: Env,
        allow_explicit_any: bool,
        recovery_mode: bool,
    ) -> Self {
        Self {
            arena,
            inference: HMInference::new(),
            env,
            functions: HashMap::new(),
            return_targets: Vec::new(),
            expr_depth: 0,
            foreign_metas: HashMap::new(),
            allow_explicit_any,
            recovery_mode,
            recorded_exprs: Vec::new(),
            recorded_bindings: Vec::new(),
            errors: Vec::new(),
            diagnostics: Vec::new(),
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

    pub(super) fn record_expr(&mut self, id: NodeIdRef, ty: TypeId) {
        self.recorded_exprs.push((id, ty));
    }

    pub(super) fn record_binding(&mut self, id: NodeIdRef, ty: TypeId) {
        self.recorded_bindings.push((id, ty));
    }

    pub(super) fn push_error(&mut self, error: CoreError) {
        let diag = error.into_diagnostic();
        let type_err = error.into_type_error();
        self.diagnostics.push(diag);
        self.errors.push(type_err);
    }

    pub(super) fn run_program_body(&mut self, program: &HirProgram) {
        if let Err(err) = self.predeclare_program(program) {
            self.push_error(err);
        }
        for stmt in &program.stmts {
            if let Err(err) = self.infer_stmt(stmt) {
                self.push_error(err);
            }
        }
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
                crate::typeck::rules::effects::normalize(row),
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
        self.validate_success_type(&sub, span)?;
        self.validate_success_type(&sup, span)?;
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
        self.validate_success_type(&left, span)?;
        self.validate_success_type(&right, span)?;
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
        self.validate_success_type(&left, span)?;
        self.validate_success_type(&right, span)?;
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
        self.validate_success_type(&ty, span)?;
        Ok(ty)
    }

    pub(super) fn validate_success_type(&self, ty: &Type, span: Span) -> Result<(), CoreError> {
        if self.recovery_mode && matches!(ty, Type::Unknown | Type::Error) {
            return Ok(());
        }
        self.validate_type_inner(ty, span)
    }

    fn validate_type_inner(&self, ty: &Type, span: Span) -> Result<(), CoreError> {
        match ty {
            Type::Unknown | Type::Error => {
                if self.recovery_mode {
                    Ok(())
                } else {
                    Err(CoreError::malformed(
                        span,
                        format!(
                            "recovery type `{}` cannot be a successful conclusion",
                            ty.name()
                        ),
                    ))
                }
            }
            Type::Any => {
                if self.allow_explicit_any {
                    Ok(())
                } else {
                    Err(CoreError::any_not_allowed(
                        span,
                        "`any` cannot be a checked conclusion: the solver treats it as universally \
                         compatible, so accepting it would silently disable checking",
                    ))
                }
            }
            Type::Union(members) if members.is_empty() => {
                if self.allow_explicit_any {
                    Ok(())
                } else {
                    Err(CoreError::malformed(
                        span,
                        "empty union is an implicit any and cannot be a successful conclusion",
                    ))
                }
            }
            Type::List(element) | Type::Channel(element) | Type::TaskHandle(element) => {
                self.validate_type_inner(element, span)
            }
            Type::Dict(key, value) => {
                self.validate_type_inner(key, span)?;
                self.validate_type_inner(value, span)
            }
            Type::Result_(ok, err) => {
                self.validate_type_inner(ok, span)?;
                self.validate_type_inner(err, span)
            }
            Type::Tuple(elements) => {
                for element in elements {
                    self.validate_type_inner(element, span)?;
                }
                Ok(())
            }
            Type::Union(members) => {
                for member in members {
                    self.validate_type_inner(member, span)?;
                }
                Ok(())
            }
            Type::Cons(head, tail) => {
                self.validate_type_inner(head, span)?;
                self.validate_type_inner(tail, span)
            }
            Type::Arrow(input, output, _) => {
                self.validate_type_inner(input, span)?;
                self.validate_type_inner(output, span)
            }
            Type::ForAll(_, inner) => self.validate_type_inner(inner, span),
            Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
                for generic in generics {
                    self.validate_type_inner(generic, span)?;
                }
                Ok(())
            }
            Type::Concrete {
                generics, traits, ..
            } => {
                for generic in generics {
                    self.validate_type_inner(generic, span)?;
                }
                for trait_ty in traits {
                    self.validate_type_inner(trait_ty, span)?;
                }
                Ok(())
            }
            Type::Tensor { dtype, .. } => self.validate_type_inner(dtype, span),
            _ => Ok(()),
        }
    }

    pub(super) fn intern_success(&mut self, ty: Type, span: Span) -> Result<TypeId, CoreError> {
        let raw_id = self.arena.intern(ty);
        let resolved_id = self.inference.subst.apply_id(self.arena, raw_id);
        let resolved = self.arena.resolve(resolved_id).clone();
        self.validate_success_type(&resolved, span)?;
        Ok(resolved_id)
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
