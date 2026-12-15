//! Bidirectional type checking over owned HIR.
//!
//! The core keeps the language type model in [`crate::common::types`], uses
//! [`crate::common::types::TypeArena`] for stable conclusions, and delegates
//! unification, substitution, instantiation, and HM metavariable generalization
//! to the existing solver. Unsupported HIR is rejected instead of receiving an
//! implicit dynamic, `Unknown`, or `Error` conclusion.

pub(crate) mod branch;
mod call;
mod call_builtin;
mod call_generic;
mod check;
mod control;
pub(crate) mod diagnostics;
mod env;
mod finish;
mod generalize;
mod infer;
pub(crate) mod method_dispatch;
mod pattern;
mod prelude;
mod prescan;
mod signature;
mod stmt;
#[cfg(test)]
mod tests;
pub(crate) mod type_util;
mod unpack;
mod where_guard;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::common::Span;
use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::ids::SymbolId;
use crate::common::results::{
    CastKind, MethodEffectKey, MethodMember, MethodOwner, MethodReturnKey, TraitDispatchSurface,
};
use crate::common::span::SourceSpan;
use crate::common::type_error::TypeError;
use crate::common::types::{
    DeviceType, DimExpr, EffectRow, EffectRowId, GenericParamKind, ShapeType, Type, TypeArena,
    TypeId, TypeVarId,
};
use crate::hir::results::TypeckResults;
use crate::hir::typed::ImportedModuleInfo;
use crate::hir::where_clause::WherePredicate;
use crate::hir::{
    HirChildRef, HirExpr, HirProgram, HirStmt, HirStmtKind, NodeIdRef, children_of_expr,
    children_of_stmt,
};
use crate::typeck::modules::{ImportedModuleSymbols, VirtualModules};
use crate::typeck::rules::effects::{
    EffectImplMethod, EffectReceiverTables, RowTables, collect_effect_defs,
    collect_effect_receiver_tables, effect_row_only, let_binding_type, precompute_fn_effect_rows,
    replace_arrow_effect_rows, top_level_decl,
};
use crate::typeck::rules::traits::ImplRecord;
use crate::typeck::solver::error::{TypeError as SolverTypeError, to_external};
use crate::typeck::solver::unify::{Constraint, SpannedConstraint, solve_spanned};
use crate::typeck::solver::{EffectSignature, FnParamSpec, HMInference};
use crate::typeck::trait_methods::TraitMethodTable;

use branch::{collect_eq_nil_vars, collect_non_nil_vars, stmt_assigns_var, strip_nil_from_union};
use diagnostics::externalize_hm_error;

pub use env::Env;
pub use generalize::{generalize_env, generalize_id};

/// One lexical binding: its declared type, mutability, and direct-call contract.
#[derive(Debug, Clone)]
pub(super) struct Binding {
    pub(super) mutable: bool,
    pub(super) ty: Type,
    pub(super) callable: Option<Callable>,
}

/// Which callable body produced a return-type constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallableKind {
    ImplMethod,
    TraitDefaultMethod,
}

impl CallableKind {
    /// Diagnostic hint naming the body whose value must fit the return type.
    pub(super) fn return_hint(self) -> &'static str {
        match self {
            Self::ImplMethod => "方法体的值类型必须与返回类型相容",
            Self::TraitDefaultMethod => "trait 默认方法体的值类型必须与返回类型相容",
        }
    }
}

/// What the method dispatch chain resolved a receiver/method pair to.
pub(super) enum DispatchResult {
    /// A registered impl/trait method: the call-site signature can constrain arguments.
    Registered(Box<MethodSignature>),
    /// A pure method table (builtin / ext / net / trait): only the return type is known.
    External(Type),
    /// Several unrelated traits provide the method; the call must disambiguate.
    Ambiguous(Vec<String>),
}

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
    check_program_with_imported(program, &ImportedModuleSymbols::default())
}

/// Check a whole program together with a virtual module table (tests and bundles).
pub fn check_program_with_modules(
    program: &HirProgram,
    virtual_modules: Option<&VirtualModules>,
) -> CoreCheckOutput {
    let (imported, infos, import_errors) =
        crate::typeck::modules::hir::collect_imported_symbols_hir_with_infos(
            program,
            virtual_modules,
        );
    let mut output = check_program_with_imported(program, &imported);
    output.imported_infos = infos;
    if !import_errors.is_empty() {
        // Import diagnostics precede root-program diagnostics, matching the pipeline's
        // error ordering.
        let mut errors = import_errors;
        errors.append(&mut output.errors);
        output.errors = errors;
    }
    output
}

/// Check a whole program against an already resolved import symbol table.
pub fn check_program_with_imported(
    program: &HirProgram,
    imported: &ImportedModuleSymbols,
) -> CoreCheckOutput {
    let mut output = run_inference(program, imported);
    output.known_named_types = crate::typeck::modules::collect_known_named_types(program, imported);
    output
}

/// Check one imported module body against its resolved import symbol table.
pub fn check_module(program: &HirProgram, imported: &ImportedModuleSymbols) -> CoreCheckOutput {
    run_inference(program, imported)
}

/// The single inference run behind every checker entry point.
fn run_inference(program: &HirProgram, imported: &ImportedModuleSymbols) -> CoreCheckOutput {
    let (local_types, local_effects) =
        crate::typeck::rules::effects::program_type_and_effect_names(program);
    let imported_types = imported
        .struct_defs
        .iter()
        .map(|(name, _)| name.clone())
        .chain(imported.enum_defs.iter().map(|(name, _)| name.clone()))
        .chain(imported.trait_defs.keys().cloned())
        .chain(imported.type_alias_names.iter().cloned())
        .collect::<Vec<_>>();
    let imported_effects = imported
        .effect_signatures
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    let collisions = crate::typeck::rules::effects::visible_name_collisions(
        &local_types,
        &local_effects,
        &imported_types,
        &imported_effects,
    );

    let mut arena = TypeArena::new();
    let mut checker = Checker::with_imports(&mut arena, imported);
    checker.run_program_body(program);
    let state = checker.into_finish_state();
    let mut output = finish::build_output(arena, state);
    output.errors.splice(
        0..0,
        collisions
            .into_iter()
            .map(|name| TypeError::new(0, format!("effect/type name collision for `{name}`"))),
    );
    output
        .diagnostics
        .extend(crate::typeck::rules::numeric::lint_untrusted_conversions(
            program,
            &output.results,
        ));
    output
}

impl CoreCheckOutput {
    /// Declared or inferred effect row of a named top-level function.
    pub fn fn_effect_row(&self, name: &str) -> Option<&EffectRow> {
        let sym = self.results.symbols().lookup(name)?;
        let row_id = self.fn_effect_rows.get(&sym)?;
        Some(self.results.resolve_effect_row(*row_id))
    }

    /// Effect row recorded for a method identity key.
    pub fn method_effect_row(&self, key: &MethodEffectKey) -> Option<&EffectRow> {
        let row_id = self.method_effect_rows.get(key)?;
        Some(self.results.resolve_effect_row(*row_id))
    }

    /// Every recorded method effect row, resolved through the result arena.
    pub fn method_effect_rows(&self) -> impl Iterator<Item = (&MethodEffectKey, &EffectRow)> {
        self.method_effect_rows
            .iter()
            .map(|(key, row_id)| (key, self.results.resolve_effect_row(*row_id)))
    }

    /// Dispatch union row for one `(receiver key, method)` pair.
    pub fn method_dispatch_row(&self, key: &(String, String)) -> Option<&EffectRow> {
        let row_id = self.method_dispatch_rows.get(key)?;
        Some(self.results.resolve_effect_row(*row_id))
    }

    /// Top-level binding type of a named declaration.
    pub fn top_binding(&self, name: &str) -> Option<&Type> {
        let sym = self.results.symbols().lookup(name)?;
        self.top_bindings
            .iter()
            .find(|(candidate, _)| *candidate == sym)
            .map(|(_, ty_id)| self.results.resolve_type(*ty_id))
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
    /// Attach a source-aware range when the caller has HIR provenance for this position.
    pub(super) fn with_source_span(mut self, source_span: Option<SourceSpan>) -> Self {
        if self.source_span.is_none() {
            self.source_span = source_span;
        }
        self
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

/// Direct-call contract for a `FnDef` name.
#[derive(Debug, Clone)]
pub(super) struct Callable {
    pub(super) arity: usize,
    pub(super) required: usize,
    pub(super) checked_params: Vec<bool>,
    pub(super) checked_return: bool,
}

/// Two-stage polymorphic signature for a `FnDef`.
#[derive(Debug, Clone)]
pub(super) struct FnSignature {
    pub(super) params: Vec<Type>,
    pub(super) ret: Type,
    pub(super) type_params: Vec<String>,
    pub(super) param_kinds: Vec<(String, GenericParamKind)>,
    pub(super) effect_row: EffectRow,
    /// Direct-call contract captured at prescan and refreshed after body inference.
    pub(super) callable: Callable,
}

/// Nominal `struct` field layout.
#[derive(Debug, Default, Clone)]
pub(super) struct StructLayout {
    pub(super) type_params: Vec<String>,
    pub(super) const_params: Vec<String>,
    pub(super) param_kinds: Vec<(String, GenericParamKind)>,
    pub(super) fields: HashMap<String, Type>,
    pub(super) field_order: Vec<String>,
    pub(super) defaulted_fields: HashSet<String>,
    pub(super) defaults_known: bool,
}

/// Nominal `enum` variant layout.
#[derive(Debug, Default, Clone)]
pub(super) struct EnumLayout {
    pub(super) type_params: Vec<String>,
    pub(super) const_params: Vec<String>,
    pub(super) param_kinds: Vec<(String, GenericParamKind)>,
    pub(super) variants: Vec<(String, Vec<Type>)>,
}

/// Registered impl/trait method signature (polymorphic work & dispatch types; zero implicit `any`).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MethodSignature {
    pub(super) name: String,
    pub(super) trait_name: Option<String>,
    pub(super) target_key: String,
    pub(super) impl_key: String,
    pub(super) method_effect_key: Option<MethodEffectKey>,
    pub(super) receiver_ty: Type,
    pub(super) target_type_params: Vec<String>,
    pub(super) method_type_params: Vec<String>,
    pub(super) params: Vec<Type>,
    pub(super) param_names: Vec<String>,
    pub(super) ret: Type,
    pub(super) has_self: bool,
    pub(super) work_params: Vec<Type>,
    pub(super) work_ret: Type,
}

#[derive(Debug, Clone)]
pub(super) struct PendingMethodResolution {
    pub(super) receiver: Type,
    pub(super) method: String,
    pub(super) owner: MethodOwner,
    pub(super) member: MethodMember,
    pub(super) method_effect_key: Option<MethodEffectKey>,
    pub(super) has_builtin_signature: bool,
}

#[derive(Debug, Clone)]
pub(super) struct PendingTraitResolution {
    pub(super) receiver: Type,
    pub(super) trait_name: String,
    pub(super) method: String,
    pub(super) surface: TraitDispatchSurface,
}

#[derive(Debug, Clone)]
pub(super) struct PendingCastConclusion {
    pub(super) source: Type,
    pub(super) target: Type,
    pub(super) kind: CastKind,
    pub(super) plan: Option<crate::common::CastPlan>,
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
    pub(super) inference: HMInference,
    pub(super) env: Env,
    pub(super) fn_signatures: HashMap<String, FnSignature>,
    pub(super) struct_layouts: HashMap<String, StructLayout>,
    pub(super) enum_layouts: HashMap<String, EnumLayout>,
    pub(super) kernel_programs: HashMap<String, Arc<crate::common::kernel_ir::KernelProgram>>,
    pub(super) effect_signatures: HashMap<String, EffectSignature>,
    pub(super) callable_decls: HashSet<String>,
    pub(super) builtin_value_names: HashSet<String>,
    pub(super) return_targets: Vec<Type>,
    /// `(loop_depth, return_targets.len())` snapshots of enclosing `defer` bodies.
    pub(super) defer_frames: Vec<(usize, usize)>,
    pub(super) loop_depth: usize,
    pub(super) expr_depth: usize,
    pub(super) depth_error_reported: bool,
    /// Caller-supplied `Meta` ids mapped onto checker-internal metavariables.
    foreign_metas: HashMap<TypeVarId, TypeVarId>,
    /// ADR §6.3: user-written explicit `any` annotations are permitted in
    /// whole-program mode (`check_program*`), while strict unit mode
    /// (`Checker::new`) rejects dynamic `any` fail-closed.
    pub(super) allow_explicit_any: bool,
    /// Whole-program recovery mode: accumulate diagnostics and continue with
    /// internal recovery poison so multi-error checking and LSP snapshots work.
    pub(super) recovery_mode: bool,
    pub(super) recorded_exprs: Vec<(NodeIdRef, TypeId)>,
    pub(super) recorded_bindings: Vec<(NodeIdRef, TypeId)>,
    pub(super) recorded_fn_returns: Vec<(String, Type)>,
    pub(super) recorded_method_returns: Vec<(MethodReturnKey, Type)>,
    pub(super) recorded_method_resolutions: Vec<(NodeIdRef, PendingMethodResolution)>,
    pub(super) recorded_trait_resolutions: Vec<(NodeIdRef, PendingTraitResolution)>,
    pub(super) recorded_kernels: Vec<(NodeIdRef, Arc<crate::common::kernel_ir::KernelProgram>)>,
    pub(super) recorded_casts: Vec<(NodeIdRef, PendingCastConclusion)>,
    pub(super) expr_effect_rows: HashMap<NodeIdRef, EffectRow>,
    pub(super) top_level_names: Vec<String>,
    pub(super) effect_rows: HashMap<String, EffectRow>,
    pub(super) imported_effect_rows: HashMap<String, EffectRow>,
    pub(super) imported_method_effect_rows: HashMap<MethodEffectKey, EffectRow>,
    pub(super) imported_effect_methods: Vec<EffectImplMethod>,
    pub(super) imported_impl_records: Vec<ImplRecord>,
    pub(super) visible_impl_records: Vec<ImplRecord>,
    pub(super) inherent_methods: Vec<MethodSignature>,
    pub(super) trait_impl_methods: Vec<MethodSignature>,
    pub(super) trait_method_sigs: Vec<MethodSignature>,
    pub(super) impl_trait_pairs: Vec<(String, String)>,
    pub(super) trait_table: TraitMethodTable,
    pub(super) trait_parents: HashMap<String, Vec<String>>,
    pub(super) method_effect_rows: HashMap<MethodEffectKey, EffectRow>,
    pub(super) trait_default_effect_rows: HashMap<(String, String), EffectRow>,
    pub(super) effect_impl_methods: Vec<EffectImplMethod>,
    pub(super) method_dispatch_rows: RefCell<HashMap<(String, String), EffectRow>>,
    pub(super) nominal_names: HashSet<String>,
    pub(super) effect_receiver_tables: EffectReceiverTables,
    pub(super) active_const_params: HashSet<String>,
    pub(super) grad_tracked_tensors: HashSet<String>,
    pub(super) view_aliased_tensors: HashSet<String>,
    pub(super) aliased_source_tensors: HashSet<String>,
    pub(super) fn_param_specs: HashMap<String, FnParamSpec>,
    pub(super) active_fn_mut_stack: Vec<(Vec<String>, HashSet<usize>)>,
    pub(super) fn_mutates_tensor_params: HashMap<String, HashSet<usize>>,
    pub(super) no_grad_depth: usize,
    pub(super) handler_arg_suppression: usize,
    pub(super) pool_byte_quotas: HashMap<String, usize>,
    pub(super) pending_numerics: Vec<SpannedConstraint>,
    pub(super) unpack_counter: u32,
    pub(super) active_dtype_witnesses: HashMap<String, Type>,
    pub(super) active_device_witnesses: HashMap<String, DeviceType>,
    pub(super) active_dim_aliases: HashMap<String, String>,
    pub(super) outer_const_params: HashSet<String>,
    pub(super) active_unpack_skolems: Vec<HashSet<String>>,
    pub(super) active_dtype_vars: HashSet<String>,
    pub(super) errors: Vec<TypeError>,
    pub(super) diagnostics: Vec<Diagnostic>,
    /// HIR node position (`Span`) → source-aware byte range for emitted diagnostics.
    pub(super) span_sources: HashMap<(usize, usize), SourceSpan>,
    /// Declaration-keyed `where` dimension guards from the checked program.
    pub(super) where_predicates: BTreeMap<String, Vec<WherePredicate>>,
    /// P6-4: trait name -> `out` generic parameter names from the checked program.
    pub(super) trait_out_params: BTreeMap<String, Vec<String>>,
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
        let mut checker = Self {
            arena,
            inference: HMInference::new(),
            env,
            fn_signatures: HashMap::new(),
            struct_layouts: HashMap::new(),
            enum_layouts: HashMap::new(),
            kernel_programs: HashMap::new(),
            effect_signatures: HashMap::new(),
            callable_decls: HashSet::new(),
            builtin_value_names: HashSet::new(),
            return_targets: Vec::new(),
            defer_frames: Vec::new(),
            loop_depth: 0,
            expr_depth: 0,
            depth_error_reported: false,
            foreign_metas: HashMap::new(),
            allow_explicit_any,
            recovery_mode,
            recorded_exprs: Vec::new(),
            recorded_bindings: Vec::new(),
            recorded_fn_returns: Vec::new(),
            recorded_method_returns: Vec::new(),
            recorded_method_resolutions: Vec::new(),
            recorded_trait_resolutions: Vec::new(),
            recorded_kernels: Vec::new(),
            recorded_casts: Vec::new(),
            expr_effect_rows: HashMap::new(),
            top_level_names: Vec::new(),
            effect_rows: HashMap::new(),
            imported_effect_rows: HashMap::new(),
            imported_method_effect_rows: HashMap::new(),
            imported_effect_methods: Vec::new(),
            imported_impl_records: Vec::new(),
            visible_impl_records: Vec::new(),
            inherent_methods: Vec::new(),
            trait_impl_methods: Vec::new(),
            trait_method_sigs: Vec::new(),
            impl_trait_pairs: Vec::new(),
            trait_table: TraitMethodTable::new(),
            trait_parents: HashMap::new(),
            method_effect_rows: HashMap::new(),
            trait_default_effect_rows: HashMap::new(),
            effect_impl_methods: Vec::new(),
            method_dispatch_rows: RefCell::new(HashMap::new()),
            nominal_names: HashSet::new(),
            effect_receiver_tables: EffectReceiverTables::default(),
            active_const_params: HashSet::new(),
            grad_tracked_tensors: HashSet::new(),
            view_aliased_tensors: HashSet::new(),
            aliased_source_tensors: HashSet::new(),
            fn_param_specs: HashMap::new(),
            active_fn_mut_stack: Vec::new(),
            fn_mutates_tensor_params: HashMap::new(),
            no_grad_depth: 0,
            handler_arg_suppression: 0,
            pool_byte_quotas: HashMap::new(),
            pending_numerics: Vec::new(),
            unpack_counter: 0,
            active_dtype_witnesses: HashMap::new(),
            active_device_witnesses: HashMap::new(),
            active_dim_aliases: HashMap::new(),
            outer_const_params: HashSet::new(),
            active_unpack_skolems: Vec::new(),
            active_dtype_vars: HashSet::new(),
            errors: Vec::new(),
            diagnostics: Vec::new(),
            span_sources: HashMap::new(),
            where_predicates: BTreeMap::new(),
            trait_out_params: BTreeMap::new(),
        };
        checker.enum_layouts.insert(
            "CastError".to_string(),
            EnumLayout {
                type_params: Vec::new(),
                const_params: Vec::new(),
                param_kinds: Vec::new(),
                variants: vec![
                    ("NotRepresentable".to_string(), Vec::new()),
                    ("Overflow".to_string(), Vec::new()),
                    ("NonFinite".to_string(), Vec::new()),
                ],
            },
        );
        checker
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

    pub(super) fn record_expr_ty(&mut self, id: NodeIdRef, ty: Type) -> Type {
        let ty_id = self.arena.intern(ty.clone());
        self.record_expr(id, ty_id);
        ty
    }

    pub(super) fn record_binding(&mut self, id: NodeIdRef, ty: TypeId) {
        self.recorded_bindings.push((id, ty));
    }

    /// Index every HIR node's legacy `Span` to its source-aware byte range.
    fn seed_span_sources(&mut self, program: &HirProgram) {
        self.where_predicates = program.where_predicates.clone();
        self.trait_out_params
            .extend(program.trait_out_params.clone());
        let mut stack: Vec<HirChildRef<'_>> =
            program.stmts.iter().rev().map(HirChildRef::Stmt).collect();
        let mut buffer = Vec::new();
        while let Some(node) = stack.pop() {
            let span = node.span();
            self.span_sources
                .entry((span.span.line, span.span.column))
                .or_insert(span.source_span);
            buffer.clear();
            match node {
                HirChildRef::Expr(expr) => children_of_expr(expr, &mut buffer),
                HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut buffer),
            }
            stack.extend(buffer.drain(..).rev());
        }
    }

    pub(super) fn source_span_for(&self, span: Span) -> Option<SourceSpan> {
        self.span_sources.get(&(span.line, span.column)).copied()
    }

    pub(super) fn core_error(&self, error: CoreError, span: Span) -> CoreError {
        error.with_source_span(self.source_span_for(span))
    }

    pub(super) fn attach_hm_diagnostic(&self, external: &mut TypeError, error: &SolverTypeError) {
        if external.diagnostic.is_some() {
            return;
        }
        let Some(source_span) = error.span().and_then(|span| self.source_span_for(span)) else {
            return;
        };
        external.diagnostic = Some(diagnostics::hm_error_diagnostic(
            error,
            external,
            source_span,
        ));
    }

    pub(super) fn push_error(&mut self, error: CoreError) {
        let diag = error.into_diagnostic();
        let type_err = error.into_type_error();
        self.diagnostics.push(diag);
        self.errors.push(type_err);
    }

    pub(super) fn push_hm_error(&mut self, error: SolverTypeError) {
        if self.handler_arg_suppression > 0 {
            if let SolverTypeError::UnboundVariable { name, .. } = &error
                && name.starts_with("__arg")
            {
                return;
            }
            if let SolverTypeError::UnificationFailure { expected, .. } = &error
                && expected == "known operand types"
            {
                return;
            }
        }
        let mut external = to_external(externalize_hm_error(error.clone()));
        self.attach_hm_diagnostic(&mut external, &error);
        self.errors.push(external);
    }

    pub(super) fn constrain_subtype_or_recover(
        &mut self,
        sub: Type,
        sup: Type,
        span: Span,
        hint: Option<String>,
    ) -> Result<bool, CoreError> {
        if !self.recovery_mode {
            self.constrain_subtype(sub, sup, span)?;
            return Ok(true);
        }
        if type_util::is_unknown_like(&sub)
            || !type_util::is_covered_type(&sub)
            || type_util::is_unknown_like(&sup)
            || !type_util::is_covered_type(&sup)
        {
            return Ok(true);
        }
        Ok(self.constrain_subtype_hm(sub, sup, span, hint))
    }

    /// Infer an expression from a walking rule that reports through the checker.
    ///
    /// The call-resolution, dispatch, and statement walks visit every child and
    /// record a conclusion; an inference error must not abort that walk, so the
    /// error is recorded and the child contributes the internal recovery poison.
    /// Strict single-expression entry points never take this path.
    pub(super) fn infer_or_recover(&mut self, expr: &HirExpr) -> Type {
        match self.infer_expr(expr) {
            Ok(ty) => ty,
            Err(error) => {
                self.push_error(error);
                Type::Unknown
            }
        }
    }

    /// Infer a statement from a walking rule that reports through the checker.
    pub(super) fn infer_stmt_or_recover(&mut self, stmt: &HirStmt) -> Type {
        match self.infer_stmt(stmt) {
            Ok(ty) => ty,
            Err(error) => {
                self.push_error(error);
                Type::Unknown
            }
        }
    }

    /// Check an expression from a walking rule that reports through the checker.
    ///
    /// Mirror of [`Self::infer_or_recover`] for checking positions: the expectation
    /// is pushed when possible and a failure is recorded without aborting the walk.
    pub(super) fn check_or_recover(&mut self, expr: &HirExpr, expected: &Type) -> Type {
        match self.check_expr(expr, expected) {
            Ok(ty) => ty,
            Err(error) => {
                self.push_error(error);
                Type::Unknown
            }
        }
    }

    pub(super) fn lookup_recorded_expr_type(&self, id: NodeIdRef) -> Option<Type> {
        self.recorded_exprs
            .iter()
            .rev()
            .find(|(nid, _)| *nid == id)
            .map(|(_, ty_id)| self.arena.resolve(*ty_id).clone())
    }

    pub(super) fn trait_chain_contains(&self, start: &str, wanted: &str) -> bool {
        crate::typeck::solver::trait_chain_contains(&self.trait_parents, start, wanted)
    }

    /// Record the field member selected for `receiver.field`.
    ///
    /// A field declared by a checked nominal struct is an inherent member; every
    /// other receiver (builtin container, module object, explicit dynamic `any`)
    /// has no declaration to point at and stays external. The distinction is
    /// lowering evidence, so it must come from the same layout table the field
    /// type came from.
    pub(super) fn record_field_resolution(
        &mut self,
        field_id: NodeIdRef,
        receiver: &Type,
        field: &str,
    ) {
        let owner = match receiver {
            Type::Concrete { name, .. } if self.struct_layouts.contains_key(name) => {
                MethodOwner::Inherent
            }
            _ => MethodOwner::External,
        };
        self.recorded_method_resolutions.push((
            field_id,
            PendingMethodResolution {
                receiver: receiver.clone(),
                method: field.to_string(),
                owner,
                member: MethodMember::Field,
                method_effect_key: None,
                has_builtin_signature: false,
            },
        ));
    }

    pub(super) fn record_dyn_trait_cast(
        &mut self,
        call_id: NodeIdRef,
        inner: &crate::hir::HirExpr,
        result: &Type,
    ) {
        let Some(source) = self.lookup_recorded_expr_type(inner.id()) else {
            return;
        };
        self.recorded_casts.push((
            call_id,
            PendingCastConclusion {
                source,
                target: result.clone(),
                kind: CastKind::DynTrait,
                plan: None,
            },
        ));
    }

    pub(super) fn ordered_generic_mapping(
        &self,
        param_kinds: &[(String, GenericParamKind)],
        explicit: &[Type],
    ) -> HashMap<String, Type> {
        param_kinds
            .iter()
            .zip(explicit.iter())
            .map(|((pname, _), arg)| (pname.clone(), arg.clone()))
            .collect()
    }

    pub(super) fn fail_or_recover(
        &mut self,
        error: SolverTypeError,
        fallback_span: Span,
        recovery: Type,
    ) -> Result<Type, CoreError> {
        if self.recovery_mode {
            self.push_hm_error(error);
            Ok(recovery)
        } else {
            Err(self.core_error(CoreError::type_error(error, fallback_span), fallback_span))
        }
    }

    /// Bind a name in the innermost lexical scope.
    pub(super) fn bind_current(&mut self, name: String, binding: Binding) {
        if self.env.scope_depth() == 1 {
            self.builtin_value_names.remove(&name);
        }
        self.env
            .define_binding(name, binding.ty, binding.mutable, binding.callable);
    }

    /// Bind a name in the root scope (declarations, imports, builtins).
    pub(super) fn bind_base(&mut self, name: String, binding: Binding) {
        self.builtin_value_names.remove(&name);
        self.env
            .define_base(name, binding.ty, binding.mutable, binding.callable);
    }

    /// Open a nested lexical scope.
    pub(super) fn push_scope(&mut self) {
        self.env.push_scope();
    }

    /// Close the innermost lexical scope.
    pub(super) fn pop_scope(&mut self) {
        self.env.pop_scope();
    }

    /// Look up a lexical binding.
    ///
    /// The binding is cloned out of the environment: every recursive walk reads
    /// bindings while it is still allowed to bind and constrain, so holding a
    /// lexical borrow would not type-check.
    pub(super) fn lookup(&self, name: &str) -> Option<Binding> {
        self.env.lookup_binding(name).map(|(ty, meta)| Binding {
            mutable: meta.mutable,
            ty: ty.clone(),
            callable: meta.callable,
        })
    }

    pub(super) fn is_builtin_value_binding(&self, name: &str) -> bool {
        self.builtin_value_names.contains(name) && self.env.is_root_only(name)
    }

    pub(super) fn row_tables(&self) -> RowTables<'_> {
        RowTables {
            fn_rows: &self.effect_rows,
            impl_methods: &self.effect_impl_methods,
            trait_defaults: &self.trait_default_effect_rows,
            impl_records: &self.visible_impl_records,
            trait_parents: &self.trait_parents,
            dispatch_rows: &self.method_dispatch_rows,
            nominal_names: &self.nominal_names,
            receivers: &self.effect_receiver_tables,
        }
    }

    pub(super) fn effect_locals(&self) -> Vec<(String, Type)> {
        self.env.visible_bindings(&|ty| self.apply(ty))
    }

    pub(super) fn compute_effect_rows(&mut self, program: &HirProgram) {
        self.effect_receiver_tables = collect_effect_receiver_tables(program);
        let analysis = precompute_fn_effect_rows(
            program,
            &self.imported_effect_rows,
            &self.imported_method_effect_rows,
            &self.imported_effect_methods,
            &self.trait_parents,
            &self.effect_receiver_tables,
            &self.imported_impl_records,
        );
        self.effect_rows = analysis.fn_rows;
        self.method_effect_rows = analysis.method_rows;
        self.trait_default_effect_rows = analysis.trait_default_rows;
        self.effect_impl_methods = analysis.impl_methods;
        self.method_dispatch_rows = RefCell::new(analysis.dispatch_rows);
        self.expr_effect_rows = analysis.expr_rows;
    }

    pub(super) fn refresh_effect_rows(&mut self, program: &HirProgram) {
        self.effect_receiver_tables.expr_types = self
            .recorded_exprs
            .iter()
            .map(|(id, ty_id)| (*id, self.apply(self.arena.resolve(*ty_id))))
            .collect();
        self.effect_receiver_tables.binding_types = self
            .recorded_bindings
            .iter()
            .map(|(id, ty_id)| (*id, self.apply(self.arena.resolve(*ty_id))))
            .collect();
        let analysis = precompute_fn_effect_rows(
            program,
            &self.imported_effect_rows,
            &self.imported_method_effect_rows,
            &self.imported_effect_methods,
            &self.trait_parents,
            &self.effect_receiver_tables,
            &self.imported_impl_records,
        );
        self.effect_rows = analysis.fn_rows;
        self.method_effect_rows = analysis.method_rows;
        self.trait_default_effect_rows = analysis.trait_default_rows;
        self.effect_impl_methods = analysis.impl_methods;
        self.method_dispatch_rows = RefCell::new(analysis.dispatch_rows);
        self.expr_effect_rows = analysis.expr_rows;
        for mut error in analysis.errors {
            if error.diagnostic.is_none() && error.line > 0 {
                let span = Span::new(error.line - 1, error.column.saturating_sub(1));
                if let Some(source_span) = self.source_span_for(span) {
                    let message = error.message.clone();
                    let mut diag =
                        Diagnostic::new("E3001", Severity::Error, message.clone(), source_span);
                    diag.labels.push(Label::primary(source_span, message));
                    if let Some(expected) = &error.expected {
                        diag.notes.push(format!("expected: {expected}"));
                    }
                    if let Some(actual) = &error.actual {
                        diag.notes.push(format!("actual: {actual}"));
                    }
                    if let Some(hint) = &error.hint {
                        diag.notes.push(format!("hint: {hint}"));
                    }
                    error.diagnostic = Some(diag);
                }
            }
            self.errors.push(error);
        }
        for def in collect_effect_defs(program) {
            let Some(row) = self.effect_rows.get(def.name).cloned() else {
                continue;
            };
            if let Some(signature) = self.fn_signatures.get_mut(def.name) {
                signature.effect_row = row.clone();
            }
            if let Some(existing) = self.env.lookup_root(def.name).cloned()
                && let Some(updated) =
                    replace_arrow_effect_rows(&existing, &row, def.params.len().max(1))
            {
                self.env.update_root_type(def.name, updated);
            }
        }
    }

    pub(super) fn check_program_effect_boundary(&mut self, program: &HirProgram) {
        let mut errors: Vec<TypeError> = Vec::new();
        {
            let tables = self.row_tables();
            let mut locals: HashMap<String, Type> = HashMap::new();
            for stmt in &program.stmts {
                let target = top_level_decl(stmt);
                let implicit: Vec<(String, Type)> = locals
                    .iter()
                    .map(|(name, ty)| (name.clone(), ty.clone()))
                    .collect();
                let mut ambient: HashSet<String> = HashSet::new();
                let row = effect_row_only(target, &mut ambient, &tables, &implicit);
                if let HirStmtKind::Let { name, .. } = &target.kind {
                    match let_binding_type(target, &locals, &tables) {
                        Some(ty) => {
                            locals.insert(name.clone(), ty);
                        }
                        None => {
                            locals.remove(name);
                        }
                    }
                }
                let offending = row
                    .labels()
                    .into_iter()
                    .find(|label| !crate::common::types::ambient::is_ambient_label(label))
                    .map(|label| label.to_string());
                let Some(label) = offending else {
                    continue;
                };
                let solver_error = SolverTypeError::EffectRowMismatch {
                    expected: "no unhandled effects — wrap in a matching `handle` block"
                        .to_string(),
                    got: format!("{{ {label} }}"),
                    span: Some(stmt.span.span),
                };
                let mut external = to_external(externalize_hm_error(solver_error.clone()));
                self.attach_hm_diagnostic(&mut external, &solver_error);
                errors.push(external);
            }
        }
        self.errors.extend(errors);
    }

    pub(super) fn run_program_body(&mut self, program: &HirProgram) {
        self.seed_span_sources(program);
        self.prescan_program(program);
        for stmt in &program.stmts {
            // Every declaration is visited: struct field defaults/tags, impl method
            // bodies, and trait default bodies all contain expressions whose
            // conclusions the coverage gate requires. Only the pure type-level
            // declarations (enum/alias/effect signature) carry no expressions.
            let target = top_level_decl(stmt);
            if matches!(
                target.kind,
                HirStmtKind::EnumDef { .. }
                    | HirStmtKind::TypeAlias { .. }
                    | HirStmtKind::EffectSig { .. }
            ) {
                continue;
            }
            if let Err(err) = self.infer_stmt(stmt) {
                self.push_error(err);
            }
        }
        self.flush_numerics();
        self.refresh_effect_rows(program);
        self.check_impl_trait_effect_contracts();
        self.check_program_effect_boundary(program);
    }

    /// Rename caller-supplied metavariables onto checker-internal ids.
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
            Type::Fin(dim) => Type::Fin(self.import_dim(dim)),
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
            .map_err(|error| self.core_error(CoreError::type_error(error, span), span))?;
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
            .map_err(|error| self.core_error(CoreError::type_error(error, span), span))?;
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
            .map_err(|error| self.core_error(CoreError::type_error(error, span), span))?;
        Ok(())
    }

    pub(super) fn annotation_type(
        &mut self,
        hint: &crate::common::types::TypeHint,
        span: Span,
    ) -> Result<Type, CoreError> {
        let resolved = self.inference.resolve_type_aliases(hint.to_type());
        let ty = self.import_foreign_type(&resolved);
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
                    Err(self.core_error(
                        CoreError::malformed(
                            span,
                            format!(
                                "recovery type `{}` cannot be a successful conclusion",
                                ty.name()
                            ),
                        ),
                        span,
                    ))
                }
            }
            Type::Any => {
                if self.allow_explicit_any {
                    Ok(())
                } else {
                    Err(self.core_error(
                        CoreError::any_not_allowed(
                            span,
                            "`any` cannot be a checked conclusion: the solver treats it as universally \
                             compatible, so accepting it would silently disable checking",
                        ),
                        span,
                    ))
                }
            }
            Type::Union(members) if members.is_empty() => {
                if self.allow_explicit_any {
                    Ok(())
                } else {
                    Err(self.core_error(
                        CoreError::malformed(
                            span,
                            "empty union is an implicit any and cannot be a successful conclusion",
                        ),
                        span,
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
    pub(super) fn env_free_vars_excluding(&self, excluded: Option<&str>) -> Vec<TypeVarId> {
        self.env
            .free_variables_with(excluded, &|binding: &Type| self.apply(binding))
    }

    /// Flow-sensitive `nil` narrowing bindings for one `if` branch.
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
