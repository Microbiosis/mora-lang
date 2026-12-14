//! Whole-program effect-row fixed-point solver and HIR body walk.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::common::Span;
use crate::common::type_error::TypeError;
use crate::common::types::{EffectRow, Type, TypeVarId};
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{
    HirCallee, HirExpr, HirExprKind, HirParam, HirProgram, HirStmt, HirStmtKind, NodeIdRef,
};
use crate::typeck::core::diagnostics::externalize_hm_error;
use crate::typeck::core::type_util::receiver_target_key;
use crate::typeck::rules::traits::{ImplMethodKey, ImplRecord, MethodEffectKey};
use crate::typeck::solver::error::{TypeError as HmTypeError, to_external};

use super::receiver::{
    EffectReceiverTables, ambient_method_row, builtin_call_ambient_row, collect_nominal_names,
    effect_receiver_key, let_binding_type, module_method_ambient_row, param_receiver_types,
    receiver_type_for_expr, tracked_receiver_key,
};
use super::row::{
    effective_row, forbidden_labels, label_row, merge_dispatch_row, merge_row_into, residual,
    union_effect_rows,
};

/// Read-only tables consulted during an effect-row body walk.
pub(crate) struct RowTables<'a> {
    pub(crate) fn_rows: &'a HashMap<String, EffectRow>,
    /// Explicit/inherent method rows retaining their canonical impl identity.
    pub(crate) impl_methods: &'a [EffectImplMethod],
    pub(crate) trait_defaults: &'a HashMap<(String, String), EffectRow>,
    pub(crate) impl_records: &'a [ImplRecord],
    pub(crate) trait_parents: &'a HashMap<String, Vec<String>>,
    /// Observable dispatch conclusions, recorded from the same identity-aware lookup.
    pub(crate) dispatch_rows: &'a RefCell<HashMap<(String, String), EffectRow>>,
    /// Nominal type names declared in the program for recognizing constructors.
    pub(crate) nominal_names: &'a HashSet<String>,
    /// Receiver-type tables shared across pre-pass and post-inference refresh.
    pub(crate) receivers: &'a EffectReceiverTables,
}

#[derive(Debug, Clone)]
pub(crate) struct EffectImplMethod {
    pub(crate) key: ImplMethodKey,
    pub(crate) receiver_ty: Type,
    pub(crate) row: EffectRow,
}

/// Output of the HIR effect-row fixed-point analysis.
#[derive(Debug, Default)]
pub(crate) struct EffectAnalysis {
    /// Function name -> converged effect row.
    pub(crate) fn_rows: HashMap<String, EffectRow>,
    /// Impl method & trait default method -> converged effect row.
    pub(crate) method_rows: HashMap<MethodEffectKey, EffectRow>,
    /// Trait default method body rows keyed by `(trait_name, method_name)`.
    pub(crate) trait_default_rows: HashMap<(String, String), EffectRow>,
    /// Final identity-aware method rows used by boundary and conclusion walks.
    pub(crate) impl_methods: Vec<EffectImplMethod>,
    /// Observable method dispatch rows keyed by `(receiver_key, method)`.
    pub(crate) dispatch_rows: HashMap<(String, String), EffectRow>,
    /// Per-expression direct effect contribution.
    pub(crate) expr_rows: HashMap<NodeIdRef, EffectRow>,
    /// Diagnostics produced when a body violates a closed effect annotation.
    pub(crate) errors: Vec<TypeError>,
}

/// One function definition participating in effect-row fixed-point iteration.
pub(crate) struct EffectDef<'a> {
    pub(crate) name: &'a str,
    pub(crate) params: &'a [HirParam],
    span: Span,
    body: &'a HirStmt,
    annotation: Option<&'a EffectRow>,
}

/// One impl method body or trait declaration participating in fixed-point iteration.
struct MethodEffectDef<'a> {
    params: &'a [HirParam],
    trait_name: Option<&'a str>,
    target_type: &'a str,
    impl_key: String,
    method: &'a str,
    is_trait_declaration: bool,
    span: Span,
    body: Option<&'a HirStmt>,
    annotation: Option<&'a EffectRow>,
    self_ty: Type,
}

impl MethodEffectDef<'_> {
    fn method_key(&self) -> ImplMethodKey {
        match self.trait_name {
            Some(trait_name) => {
                ImplMethodKey::trait_impl(trait_name, self.target_type, self.method, &self.impl_key)
            }
            None => ImplMethodKey::inherent(self.target_type, self.method, &self.impl_key),
        }
    }
}

enum RowUpdate {
    Fn(String, EffectRow),
    Impl(ImplMethodKey, EffectRow),
    TraitDefault((String, String), EffectRow),
}

enum RowTask<'a> {
    Stmt(&'a HirStmt),
    Expr(&'a HirExpr),
    FinishHandle {
        saved: EffectRow,
        effect: String,
        handler: &'a HirStmt,
        expr: &'a HirExpr,
        was_present: bool,
    },
    RestoreLocals(HashMap<String, Type>),
    BindLet {
        name: String,
        ty: Option<Type>,
    },
    ClosureBody {
        body: &'a HirStmt,
        params: &'a [HirParam],
        isolate: bool,
    },
    FinishClosure {
        saved: EffectRow,
        saved_ambient: HashSet<String>,
    },
}

fn push_row_children<'a>(stack: &mut Vec<RowTask<'a>>, children: &mut Vec<HirChildRef<'a>>) {
    for child in children.drain(..).rev() {
        stack.push(match child {
            HirChildRef::Stmt(stmt) => RowTask::Stmt(stmt),
            HirChildRef::Expr(expr) => RowTask::Expr(expr),
        });
    }
}

/// Compute the effect row of a statement body and report each expression's
/// direct effect contribution to `sink`.
pub(crate) fn effect_row_of_body(
    root: &HirStmt,
    ambient: &mut HashSet<String>,
    tables: &RowTables<'_>,
    implicit_locals: &[(String, Type)],
    sink: &mut dyn FnMut(&HirExpr, EffectRow),
) -> EffectRow {
    let mut stack: Vec<RowTask<'_>> = vec![RowTask::Stmt(root)];
    let mut cur = EffectRow::Empty;
    let mut children: Vec<HirChildRef<'_>> = Vec::new();
    let mut locals: HashMap<String, Type> = implicit_locals
        .iter()
        .map(|(name, ty)| (name.clone(), ty.clone()))
        .collect();
    while let Some(task) = stack.pop() {
        match task {
            RowTask::RestoreLocals(saved) => locals = saved,
            RowTask::BindLet { name, ty } => match ty {
                Some(ty) => {
                    locals.insert(name, ty);
                }
                None => {
                    locals.remove(&name);
                }
            },
            RowTask::FinishClosure {
                saved,
                saved_ambient,
            } => {
                cur = saved;
                *ambient = saved_ambient;
            }
            RowTask::ClosureBody {
                body,
                params,
                isolate,
            } => {
                let saved_locals = locals.clone();
                for param in params {
                    locals.remove(&param.name);
                }
                for (name, ty) in param_receiver_types(params) {
                    locals.insert(name, ty);
                }
                if isolate {
                    let saved = std::mem::take(&mut cur);
                    let saved_ambient = std::mem::take(ambient);
                    stack.push(RowTask::FinishClosure {
                        saved,
                        saved_ambient,
                    });
                }
                stack.push(RowTask::RestoreLocals(saved_locals));
                stack.push(RowTask::Stmt(body));
            }
            RowTask::FinishHandle {
                saved,
                effect,
                handler,
                expr,
                was_present,
            } => {
                let absorbed = residual(&cur, &BTreeSet::from([effect.clone()]));
                if !was_present {
                    ambient.remove(&effect);
                }
                sink(expr, absorbed.clone());
                cur = union_effect_rows(&saved, &absorbed);
                stack.push(RowTask::Stmt(handler));
            }
            RowTask::Stmt(stmt) => match &stmt.kind {
                HirStmtKind::FnDef { .. }
                | HirStmtKind::ImplDef { .. }
                | HirStmtKind::TraitDef { .. }
                | HirStmtKind::KernelDef { .. }
                | HirStmtKind::MacroDef { .. } => {}
                HirStmtKind::Block(stmts) => {
                    stack.push(RowTask::RestoreLocals(locals.clone()));
                    for child in stmts.iter().rev() {
                        stack.push(RowTask::Stmt(child));
                    }
                }
                HirStmtKind::Let {
                    mutable: _,
                    name,
                    value,
                    init_body,
                    ..
                } => {
                    let ty = let_binding_type(stmt, &locals, tables);
                    stack.push(RowTask::BindLet {
                        name: name.clone(),
                        ty,
                    });
                    if let Some(body) = init_body {
                        stack.push(RowTask::Stmt(body));
                    }
                    if let Some(value) = value {
                        stack.push(RowTask::Expr(value));
                    }
                }
                _ => {
                    children.clear();
                    children_of_stmt(stmt, &mut children);
                    push_row_children(&mut stack, &mut children);
                }
            },
            RowTask::Expr(expr) => {
                let mut direct = EffectRow::Empty;
                let mut defer_sink = false;
                match &expr.kind {
                    HirExprKind::Perform { effect, args } => {
                        if !ambient.contains(effect) {
                            direct = union_effect_rows(&direct, &label_row(effect));
                        }
                        for arg in args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                    }
                    HirExprKind::Handle {
                        effect,
                        body,
                        handler,
                        ..
                    } => {
                        let was_present = !ambient.insert(effect.clone());
                        let saved = std::mem::take(&mut cur);
                        defer_sink = true;
                        stack.push(RowTask::FinishHandle {
                            saved,
                            effect: effect.clone(),
                            handler,
                            expr,
                            was_present,
                        });
                        stack.push(RowTask::Stmt(body));
                    }
                    HirExprKind::Call {
                        callee,
                        args,
                        named_args,
                    } => {
                        for (_name, arg) in named_args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        for arg in args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        match callee {
                            HirCallee::Name(name)
                            | HirCallee::Var(name)
                            | HirCallee::GenericName { name, .. } => {
                                if let Some(row) = tables.fn_rows.get(name) {
                                    direct = union_effect_rows(&direct, row);
                                }
                                direct =
                                    union_effect_rows(&direct, &builtin_call_ambient_row(name));
                            }
                            HirCallee::Evaluated(evaluated) => match &evaluated.kind {
                                HirExprKind::Closure { params, body, .. } => {
                                    for param in params {
                                        if let Some(default) = &param.default {
                                            stack.push(RowTask::Expr(default));
                                        }
                                    }
                                    stack.push(RowTask::ClosureBody {
                                        body,
                                        params,
                                        isolate: false,
                                    });
                                }
                                _ => stack.push(RowTask::Expr(evaluated)),
                            },
                            HirCallee::Builtin(_) | HirCallee::Method(_, _) => {}
                        }
                    }
                    HirExprKind::MethodCall {
                        receiver,
                        method,
                        args,
                        named_args,
                    } => {
                        for (_name, arg) in named_args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        for arg in args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        if matches!(method.as_str(), "fill_" | "add_" | "mul_") {
                            direct = union_effect_rows(
                                &direct,
                                &label_row(crate::common::types::ambient::TENSOR_MUTATE_LABEL),
                            );
                        }
                        let module = match &receiver.kind {
                            HirExprKind::Variable(name) if name == "random" => Some("random"),
                            HirExprKind::Variable(name)
                                if crate::common::builtins::MODULE_OBJECTS
                                    .iter()
                                    .any(|(module, _)| *module == name.as_str()) =>
                            {
                                Some(name.as_str())
                            }
                            _ => None,
                        };
                        if let Some(module) = module {
                            direct = union_effect_rows(
                                &direct,
                                &module_method_ambient_row(module, method),
                            );
                            stack.push(RowTask::Expr(receiver));
                        } else {
                            let receiver_ty = receiver_type_for_expr(receiver, &locals, tables);
                            if let Some(ty) = &receiver_ty
                                && let Some(row) = effect_method_row(tables, ty, method)
                            {
                                direct = union_effect_rows(&direct, &row);
                            }
                            let receiver_key = receiver_ty.as_ref().and_then(tracked_receiver_key);
                            direct = union_effect_rows(
                                &direct,
                                &ambient_method_row(receiver_key.as_deref(), method),
                            );
                            stack.push(RowTask::Expr(receiver));
                        }
                    }
                    HirExprKind::Closure { params, body, .. } => {
                        for param in params {
                            if let Some(default) = &param.default {
                                stack.push(RowTask::Expr(default));
                            }
                        }
                        stack.push(RowTask::ClosureBody {
                            body,
                            params,
                            isolate: true,
                        });
                    }
                    _ => {
                        children.clear();
                        children_of_expr(expr, &mut children);
                        push_row_children(&mut stack, &mut children);
                    }
                }
                cur = union_effect_rows(&cur, &direct);
                if !defer_sink {
                    sink(expr, direct);
                }
            }
        }
    }
    cur
}

/// Compute only the aggregate effect row of a statement body without recording per-node rows.
pub(crate) fn effect_row_only(
    root: &HirStmt,
    ambient: &mut HashSet<String>,
    tables: &RowTables<'_>,
    implicit_locals: &[(String, Type)],
) -> EffectRow {
    effect_row_of_body(
        root,
        ambient,
        tables,
        implicit_locals,
        &mut |_expr, _row| {},
    )
}

fn record_expr_effect_rows(
    program: &HirProgram,
    tables: &RowTables<'_>,
    defs: &[EffectDef<'_>],
    method_defs: &[MethodEffectDef<'_>],
) -> HashMap<NodeIdRef, EffectRow> {
    let mut rows: HashMap<NodeIdRef, EffectRow> = HashMap::new();
    let mut sink = |expr: &HirExpr, row: EffectRow| {
        rows.entry(expr.id()).or_insert(row);
    };
    let mut locals: HashMap<String, Type> = HashMap::new();
    for stmt in &program.stmts {
        let target = top_level_decl(stmt);
        if is_effect_definition_container(target) {
            continue;
        }
        let implicit: Vec<(String, Type)> = locals
            .iter()
            .map(|(name, ty)| (name.clone(), ty.clone()))
            .collect();
        let _ = effect_row_of_body(target, &mut HashSet::new(), tables, &implicit, &mut sink);
        if let HirStmtKind::Let { name, .. } = &target.kind {
            match let_binding_type(target, &locals, tables) {
                Some(ty) => {
                    locals.insert(name.clone(), ty);
                }
                None => {
                    locals.remove(name);
                }
            }
        }
    }
    for def in defs {
        let implicit = param_receiver_types(def.params);
        let _ = effect_row_of_body(def.body, &mut HashSet::new(), tables, &implicit, &mut sink);
    }
    for def in method_defs {
        let Some(body) = def.body else {
            continue;
        };
        let mut implicit = param_receiver_types(def.params);
        implicit.push(("self".to_string(), def.self_ty.clone()));
        let _ = effect_row_of_body(body, &mut HashSet::new(), tables, &implicit, &mut sink);
    }
    rows
}

/// Unwrap an outer `Public` export wrapper to its underlying declaration statement.
pub(crate) fn top_level_decl(stmt: &HirStmt) -> &HirStmt {
    match &stmt.kind {
        HirStmtKind::Public { decl, .. } => decl.as_ref(),
        _ => stmt,
    }
}

fn is_effect_definition_container(stmt: &HirStmt) -> bool {
    matches!(
        stmt.kind,
        HirStmtKind::FnDef { .. }
            | HirStmtKind::ImplDef { .. }
            | HirStmtKind::TraitDef { .. }
            | HirStmtKind::KernelDef { .. }
            | HirStmtKind::MacroDef { .. }
    )
}

fn effect_method_row(tables: &RowTables<'_>, receiver: &Type, method: &str) -> Option<EffectRow> {
    receiver_target_key(receiver)?;
    let selected = match receiver {
        Type::Trait { name, generics }
        | Type::TraitObject {
            trait_name: name,
            generics,
        } => {
            let default = tables
                .trait_defaults
                .iter()
                .find(|((trait_name, candidate), _)| {
                    trait_name.eq_ignore_ascii_case(name) && candidate.eq_ignore_ascii_case(method)
                })
                .map(|(_, row)| row.clone());
            let implied = tables
                .impl_methods
                .iter()
                .filter(|entry| {
                    effect_impl_matches_trait_object(tables, entry, name, generics, method)
                })
                .map(|entry| entry.row.clone())
                .reduce(|left, right| union_effect_rows(&left, &right));
            match (default, implied) {
                (Some(default), Some(implied)) => Some(union_effect_rows(&default, &implied)),
                (default, implied) => default.or(implied),
            }
        }
        _ => {
            let inherent = crate::typeck::rules::traits::most_specific_matches(
                tables.impl_methods.iter().filter(|entry| {
                    entry.key.trait_name.is_empty()
                        && entry.key.method.eq_ignore_ascii_case(method)
                        && crate::typeck::rules::traits::impl_type_matches(
                            &entry.receiver_ty,
                            receiver,
                        )
                }),
                receiver,
                |entry| &entry.receiver_ty,
                |entry| entry.key.impl_key.as_str(),
            );
            if !inherent.is_empty() {
                Some(
                    inherent
                        .iter()
                        .map(|entry| entry.row.clone())
                        .reduce(|left, right| union_effect_rows(&left, &right))
                        .expect("non-empty inherent candidates"),
                )
            } else {
                let dispatch = crate::typeck::rules::traits::resolve_concrete_trait_method(
                    receiver,
                    method,
                    tables.impl_records,
                    |trait_name| {
                        tables
                            .trait_parents
                            .get(trait_name)
                            .cloned()
                            .unwrap_or_default()
                    },
                    |record, trait_name| {
                        tables
                            .impl_methods
                            .iter()
                            .filter(|entry| {
                                entry.key.impl_key == record.key
                                    && entry.key.trait_name.eq_ignore_ascii_case(trait_name)
                                    && entry.key.method.eq_ignore_ascii_case(method)
                                    && crate::typeck::rules::traits::impl_type_matches(
                                        &entry.receiver_ty,
                                        receiver,
                                    )
                            })
                            .map(|entry| entry.row.clone())
                            .collect()
                    },
                    |trait_name| {
                        tables
                            .trait_defaults
                            .iter()
                            .find_map(|((candidate, name), row)| {
                                (candidate.eq_ignore_ascii_case(trait_name)
                                    && name.eq_ignore_ascii_case(method))
                                .then(|| row.clone())
                            })
                    },
                );
                match dispatch {
                    crate::common::method_dispatch::TraitMethodDispatch::Explicit {
                        method: row,
                        ..
                    }
                    | crate::common::method_dispatch::TraitMethodDispatch::Default {
                        method: row,
                        ..
                    } => Some(row),
                    crate::common::method_dispatch::TraitMethodDispatch::Ambiguous { .. }
                    | crate::common::method_dispatch::TraitMethodDispatch::Missing => None,
                }
            }
        }
    };
    if let Some(row) = &selected {
        let key = (effect_receiver_key(receiver), method.to_ascii_lowercase());
        merge_dispatch_row(&mut tables.dispatch_rows.borrow_mut(), key, row);
    }
    selected
}

fn effect_impl_matches_trait_object(
    tables: &RowTables<'_>,
    entry: &EffectImplMethod,
    trait_name: &str,
    generics: &[Type],
    method: &str,
) -> bool {
    if !entry.key.trait_name.eq_ignore_ascii_case(trait_name)
        || !entry.key.method.eq_ignore_ascii_case(method)
    {
        return false;
    }
    if generics.is_empty() {
        return true;
    }
    let Some(record) = tables
        .impl_records
        .iter()
        .find(|record| record.key == entry.key.impl_key)
    else {
        return true;
    };
    record.trait_generics.len() == generics.len()
        && record
            .trait_generics
            .iter()
            .zip(generics)
            .all(|(registered, actual)| {
                crate::typeck::rules::traits::impl_type_matches(registered, actual)
            })
}

/// Compute whole-program function, impl method, trait default, and per-expression
/// effect rows to a fixed point.
pub(crate) fn precompute_fn_effect_rows(
    program: &HirProgram,
    seed: &HashMap<String, EffectRow>,
    imported_method_rows: &HashMap<MethodEffectKey, EffectRow>,
    imported_effect_methods: &[EffectImplMethod],
    imported_trait_parents: &HashMap<String, Vec<String>>,
    receivers: &EffectReceiverTables,
    imported_impl_records: &[ImplRecord],
) -> EffectAnalysis {
    let defs = collect_effect_defs(program);
    let method_defs = collect_method_effect_defs(program);
    let nominal_names = collect_nominal_names(program);
    let mut impl_records = imported_impl_records.to_vec();
    impl_records.extend(crate::typeck::rules::traits::local_impl_records(program));
    let mut trait_parents = imported_trait_parents.clone();
    walk_stmts(program, &mut |stmt| {
        if let HirStmtKind::TraitDef { name, parents, .. } = &stmt.kind {
            trait_parents.insert(name.clone(), parents.clone());
        }
    });
    let imported_trait_defaults = imported_method_rows
        .iter()
        .filter_map(|(key, row)| match key {
            MethodEffectKey::TraitDefault { trait_name, method } => {
                Some(((trait_name.clone(), method.clone()), row.clone()))
            }
            MethodEffectKey::Impl(_) => None,
        })
        .collect::<HashMap<_, _>>();
    let mut fn_table: HashMap<String, EffectRow> = seed.clone();
    let mut impl_rows: HashMap<ImplMethodKey, EffectRow> = HashMap::new();
    let mut trait_default_rows: HashMap<(String, String), EffectRow> = HashMap::new();
    let dispatch_rows = RefCell::new(HashMap::new());
    const MAX_ROUNDS: usize = 64;
    for _round in 0..MAX_ROUNDS {
        let mut round_impl_methods = imported_effect_methods.to_vec();
        for def in method_defs.iter().filter(|def| !def.is_trait_declaration) {
            if let Some(row) = impl_rows.get(&def.method_key()) {
                round_impl_methods.push(EffectImplMethod {
                    key: def.method_key(),
                    receiver_ty: def.self_ty.clone(),
                    row: row.clone(),
                });
            }
        }
        let mut round_trait_defaults = imported_trait_defaults.clone();
        round_trait_defaults.extend(trait_default_rows.clone());
        let mut updates: Vec<RowUpdate> = Vec::new();
        {
            let tables = RowTables {
                fn_rows: &fn_table,
                impl_methods: &round_impl_methods,
                trait_defaults: &round_trait_defaults,
                impl_records: &impl_records,
                trait_parents: &trait_parents,
                dispatch_rows: &dispatch_rows,
                nominal_names: &nominal_names,
                receivers,
            };
            for def in &defs {
                let implicit = param_receiver_types(def.params);
                let body_row = effect_row_only(def.body, &mut HashSet::new(), &tables, &implicit);
                let row = effective_row(def.annotation, &body_row);
                let merged = match fn_table.get(def.name) {
                    Some(previous) => union_effect_rows(previous, &row),
                    None => row,
                };
                if fn_table.get(def.name) != Some(&merged) {
                    updates.push(RowUpdate::Fn(def.name.to_string(), merged));
                }
            }
            for def in &method_defs {
                let mut implicit = param_receiver_types(def.params);
                implicit.push(("self".to_string(), def.self_ty.clone()));
                let body_row = def.body.map_or(EffectRow::Empty, |body| {
                    effect_row_only(body, &mut HashSet::new(), &tables, &implicit)
                });
                let row = effective_row(def.annotation, &body_row);
                if def.is_trait_declaration {
                    let key = (def.target_type.to_string(), def.method.to_string());
                    let merged = match trait_default_rows.get(&key) {
                        Some(previous) => union_effect_rows(previous, &row),
                        None => row,
                    };
                    if trait_default_rows.get(&key) != Some(&merged) {
                        updates.push(RowUpdate::TraitDefault(key, merged));
                    }
                } else {
                    let key = def.method_key();
                    let merged = match impl_rows.get(&key) {
                        Some(previous) => union_effect_rows(previous, &row),
                        None => row,
                    };
                    if impl_rows.get(&key) != Some(&merged) {
                        updates.push(RowUpdate::Impl(key, merged));
                    }
                }
            }
        }
        let mut changed = false;
        for update in updates {
            changed = true;
            match update {
                RowUpdate::Fn(key, row) => merge_row_into(&mut fn_table, key, row),
                RowUpdate::Impl(key, row) => merge_row_into(&mut impl_rows, key, row),
                RowUpdate::TraitDefault(key, row) => {
                    merge_row_into(&mut trait_default_rows, key, row);
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut final_impl_methods = imported_effect_methods.to_vec();
    for def in method_defs.iter().filter(|def| !def.is_trait_declaration) {
        if let Some(row) = impl_rows.get(&def.method_key()) {
            final_impl_methods.push(EffectImplMethod {
                key: def.method_key(),
                receiver_ty: def.self_ty.clone(),
                row: row.clone(),
            });
        }
    }
    let mut final_trait_defaults = imported_trait_defaults.clone();
    final_trait_defaults.extend(trait_default_rows.clone());
    let mut errors = Vec::new();
    {
        let tables = RowTables {
            fn_rows: &fn_table,
            impl_methods: &final_impl_methods,
            trait_defaults: &final_trait_defaults,
            impl_records: &impl_records,
            trait_parents: &trait_parents,
            dispatch_rows: &dispatch_rows,
            nominal_names: &nominal_names,
            receivers,
        };
        let implicit_pure = EffectRow::Empty;
        for def in &defs {
            let annotation = def.annotation.unwrap_or(&implicit_pure);
            let context = format!("fn '{}'", def.name);
            let implicit = param_receiver_types(def.params);
            if let Some(error) = check_body_row_against_annotation(
                annotation, def.body, &context, def.span, &tables, &implicit,
            ) {
                errors.push(error);
            }
        }
        for def in &method_defs {
            let Some(body) = def.body else {
                continue;
            };
            let annotation = def.annotation.unwrap_or(&implicit_pure);
            let context = if def.is_trait_declaration {
                format!("trait method '{}::{}'", def.target_type, def.method)
            } else {
                format!("method '{}::{}'", def.target_type, def.method)
            };
            let mut implicit = param_receiver_types(def.params);
            implicit.push(("self".to_string(), def.self_ty.clone()));
            if let Some(error) = check_body_row_against_annotation(
                annotation, body, &context, def.span, &tables, &implicit,
            ) {
                errors.push(error);
            }
        }
    }
    let expr_rows = {
        let tables = RowTables {
            fn_rows: &fn_table,
            impl_methods: &final_impl_methods,
            trait_defaults: &final_trait_defaults,
            impl_records: &impl_records,
            trait_parents: &trait_parents,
            dispatch_rows: &dispatch_rows,
            nominal_names: &nominal_names,
            receivers,
        };
        record_expr_effect_rows(program, &tables, &defs, &method_defs)
    };
    let defined: HashSet<&str> = defs.iter().map(|def| def.name).collect();
    let fn_rows = fn_table
        .into_iter()
        .filter(|(name, _row)| defined.contains(name.as_str()))
        .collect();
    let mut method_rows = impl_rows
        .into_iter()
        .map(|(key, row)| (MethodEffectKey::Impl(key), row))
        .collect::<HashMap<_, _>>();
    for ((trait_name, method), row) in trait_default_rows {
        method_rows.insert(MethodEffectKey::trait_default(&trait_name, &method), row);
    }
    EffectAnalysis {
        fn_rows,
        method_rows,
        trait_default_rows: final_trait_defaults,
        impl_methods: final_impl_methods,
        dispatch_rows: dispatch_rows.into_inner(),
        expr_rows,
        errors,
    }
}

/// Collect all `FnDef` definitions (including nested ones) for effect-row analysis.
pub(crate) fn collect_effect_defs(program: &HirProgram) -> Vec<EffectDef<'_>> {
    let mut defs = Vec::new();
    walk_stmts(program, &mut |stmt| {
        if let HirStmtKind::FnDef {
            name,
            params,
            effect_annotation,
            body,
            ..
        } = &stmt.kind
        {
            defs.push(EffectDef {
                name,
                params,
                span: stmt.span.span,
                body,
                annotation: effect_annotation.as_ref(),
            });
        }
    });
    defs
}

fn collect_method_effect_defs(program: &HirProgram) -> Vec<MethodEffectDef<'_>> {
    let mut out = Vec::new();
    walk_stmts(program, &mut |stmt| match &stmt.kind {
        HirStmtKind::TraitDef {
            name,
            type_params,
            methods,
            ..
        } => {
            let self_ty = Type::TraitObject {
                trait_name: name.clone(),
                generics: type_params
                    .iter()
                    .map(|param| Type::TypeVar(TypeVarId::Rigid(param.clone())))
                    .collect(),
            };
            for method in methods {
                out.push(MethodEffectDef {
                    params: &method.params,
                    trait_name: Some(name),
                    target_type: name,
                    impl_key: String::new(),
                    method: &method.name,
                    is_trait_declaration: true,
                    span: stmt.span.span,
                    body: method.default_body.as_deref(),
                    annotation: method.effect_annotation.as_ref(),
                    self_ty: self_ty.clone(),
                });
            }
        }
        HirStmtKind::ImplDef {
            type_params,
            const_params,
            param_kinds,
            trait_name,
            trait_generics,
            target_type,
            target_generics,
            methods,
            ..
        } => {
            let binders =
                crate::typeck::rules::traits::impl_binders(type_params, const_params, param_kinds);
            let impl_key = crate::typeck::rules::traits::impl_key(
                trait_name.as_deref().unwrap_or_default(),
                target_type,
                trait_generics,
                target_generics,
                &binders,
            );
            let self_ty =
                crate::typeck::rules::traits::impl_receiver_type(target_type, target_generics);
            for method in methods {
                out.push(MethodEffectDef {
                    params: &method.params,
                    trait_name: trait_name.as_deref(),
                    target_type,
                    impl_key: impl_key.clone(),
                    method: &method.name,
                    is_trait_declaration: false,
                    span: stmt.span.span,
                    body: Some(&method.body),
                    annotation: method.effect_annotation.as_ref(),
                    self_ty: self_ty.clone(),
                });
            }
        }
        _ => {}
    });
    out
}

/// Check that a callable body's inferred effect row is accepted by a closed annotation.
pub(crate) fn check_body_row_against_annotation(
    annotation: &EffectRow,
    body: &HirStmt,
    context: &str,
    span: Span,
    tables: &RowTables<'_>,
    implicit_locals: &[(String, Type)],
) -> Option<TypeError> {
    if annotation.is_open() {
        return None;
    }
    let body_row = effect_row_only(body, &mut HashSet::new(), tables, implicit_locals);
    let forbidden = forbidden_labels(annotation, &body_row);
    if forbidden.is_empty() {
        return None;
    }
    Some(to_external(externalize_hm_error(
        HmTypeError::EffectRowMismatch {
            expected: format!("{context} declared effect row `! {annotation}`"),
            got: format!(
                "body performs forbidden effect(s): {}",
                forbidden.join(", ")
            ),
            span: Some(span),
        },
    )))
}

/// Pre-order traversal over all statements in `program`.
pub(crate) fn walk_stmts<'a>(program: &'a HirProgram, visit: &mut impl FnMut(&'a HirStmt)) {
    let mut stack: Vec<HirChildRef<'a>> =
        program.stmts.iter().rev().map(HirChildRef::Stmt).collect();
    let mut buffer = Vec::new();
    while let Some(node) = stack.pop() {
        match node {
            HirChildRef::Stmt(stmt) => {
                visit(stmt);
                children_of_stmt(stmt, &mut buffer);
            }
            HirChildRef::Expr(expr) => children_of_expr(expr, &mut buffer),
        }
        for child in buffer.drain(..).rev() {
            stack.push(child);
        }
    }
}
