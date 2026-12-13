//! Deterministic compile-time expansion of macro calls over owned HIR.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::mem;
use std::sync::Arc;

use crate::common::Literal;
use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::ids::ModuleId;
use crate::hir::clone::{CloneCtx, clone_expr, clone_stmt};
use crate::hir::scope::MacroScopeSet;
use crate::hir::span::{ExpansionFrame, ExpansionId};
use crate::hir::{
    HirCallee, HirExpr, HirExprKind, HirPlace, HirProgram, HirSelectArm, HirSliceAxis,
    HirSpawnTarget, HirStmt, HirStmtKind, NodeIdGen,
};

use super::hygiene::{Hygiene, deconflict_caller};
use super::template::{MacroEnvironment, MacroTemplate, collect_templates};

/// Maximum number of nested macro expansions along one expansion chain.
pub const MAX_RECURSION_DEPTH: usize = 64;
/// Maximum total expansions in one compilation unit, preventing exponential
/// template blow-up while keeping the limit deterministic.
pub const MAX_TOTAL_EXPANSIONS: usize = 4096;

/// A deconflicted program and the macro environments prepared for it.
pub(crate) struct MacroPreparation {
    pub program: HirProgram,
    pub local_templates: BTreeMap<String, MacroTemplate>,
    pub templates: BTreeMap<String, MacroTemplate>,
}

/// Expand all macro calls in `hir` and remove macro definitions from the
/// executable tree. Non-macro nodes retain their original identities.
pub fn expand_macros(hir: HirProgram, ids: &mut NodeIdGen) -> Result<HirProgram, Vec<Diagnostic>> {
    expand_macros_with_imports(hir, ids, &BTreeMap::new(), &HashSet::new())
}

/// Expand local and graph-imported macro templates in one deterministic
/// environment. Imported templates retain their definition-module bindings.
pub(crate) fn expand_macros_with_imports(
    hir: HirProgram,
    ids: &mut NodeIdGen,
    imported_templates: &BTreeMap<String, &MacroTemplate>,
    imported_bindings: &HashSet<String>,
) -> Result<HirProgram, Vec<Diagnostic>> {
    let prepared = prepare_macros_with_imports(hir, imported_templates, imported_bindings, None)?;
    expand_prepared_program(prepared.program, ids, &prepared.templates)
}

/// Collect templates, alpha-rename caller binders, and publish module-local
/// closure identities without expanding any calls yet.
pub(crate) fn prepare_macros_with_imports(
    mut hir: HirProgram,
    imported_templates: &BTreeMap<String, &MacroTemplate>,
    imported_bindings: &HashSet<String>,
    closure_namespace: Option<ModuleId>,
) -> Result<MacroPreparation, Vec<Diagnostic>> {
    if let Some(module) = closure_namespace {
        forward_imported_macro_closures(&mut hir, imported_templates, module);
    }
    let stmts = mem::take(&mut hir.stmts);
    let (mut stmts, mut local_templates, diagnostics) =
        collect_templates(stmts, hir.closure_exports().clone());
    if let Some(template) = local_templates.values().next() {
        let imported_macros = imported_templates
            .iter()
            .map(|(name, template)| (name.clone(), (*template).clone()))
            .collect();
        let local_names = local_templates.keys().cloned().collect::<HashSet<_>>();
        template.add_imported_macros(&imported_macros, &local_names);
        let mut definition_bindings = imported_bindings.clone();
        definition_bindings.extend(imported_templates.keys().cloned());
        template.extend_definition_bindings_for(&definition_bindings, &local_names);
        for template in local_templates.values_mut() {
            template.refresh_from_environment();
        }
    }
    if let Some(module) = closure_namespace {
        capture_imported_bindings(&mut stmts, &mut local_templates, imported_bindings, module);
    }

    let imported_names = imported_templates.keys().cloned().collect::<HashSet<_>>();
    let mut templates = BTreeMap::new();
    for (name, template) in &local_templates {
        templates.insert(name.clone(), template.clone());
    }
    for (name, template) in imported_templates {
        templates
            .entry(name.clone())
            .or_insert_with(|| (*template).clone());
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    if templates.is_empty() {
        hir.stmts = stmts;
        return Ok(MacroPreparation {
            program: hir,
            local_templates,
            templates,
        });
    }

    let mut protected = HashSet::new();
    let mut top_level_renames = imported_bindings.clone();
    for template in templates.values() {
        protected.extend(template.definition_bindings.iter().cloned());
        if imported_names.contains(&template.name) {
            top_level_renames.extend(template.definition_bindings.iter().cloned());
        }
    }
    protected.extend(templates.keys().cloned());
    let builtin_names = crate::common::builtins::builtin_signatures()
        .into_iter()
        .map(|(name, _)| name)
        .collect::<HashSet<_>>();
    protected.extend(builtin_names.iter().cloned());
    top_level_renames.extend(builtin_names);
    top_level_renames.extend(templates.keys().cloned());
    let caller_scope = hir.macro_scopes.push(None);
    let deconfliction = deconflict_caller(&mut stmts, protected, top_level_renames, caller_scope);
    for (internal, public) in &deconfliction.export_aliases {
        hir.record_export_alias(internal.clone(), public.clone());
    }

    let mut closure_exports = hir.closure_exports().clone();
    for (original, internal) in deconfliction.binding_renames.values() {
        if let Some(runtime) = closure_exports.remove(original) {
            closure_exports.insert(internal.clone(), runtime);
        }
    }
    if let Some(module) = closure_namespace {
        for template in local_templates.values() {
            for original in &template.closure_bindings {
                let internal = template
                    .definition_binding_ids
                    .get(original)
                    .and_then(|id| deconfliction.binding_renames.get(id))
                    .map(|(_, internal)| internal.clone())
                    .unwrap_or_else(|| original.clone());
                let runtime = format!("$mora_macro_closure_{}_{}", module.get(), internal);
                closure_exports.insert(internal, runtime);
            }
        }
    }
    hir.closure_exports = closure_exports;

    if let Some(shared) = local_templates.values().next() {
        let mut environment = shared
            .definition_macros
            .write()
            .expect("macro environment lock must not be poisoned");
        for (name, template) in &local_templates {
            let renames = template
                .definition_binding_ids
                .iter()
                .map(|(original, id)| {
                    let internal = deconfliction
                        .binding_renames
                        .get(id)
                        .map(|(_, internal)| internal.as_str())
                        .unwrap_or(original);
                    let target = hir
                        .closure_exports
                        .get(internal)
                        .cloned()
                        .unwrap_or_else(|| internal.to_string());
                    (original.clone(), target)
                })
                .collect::<BTreeMap<_, _>>();
            if let Some(environment_template) = environment.get_mut(name) {
                Arc::make_mut(environment_template)
                    .binding_renames
                    .extend(renames);
            }
        }
    }
    for template in local_templates.values_mut() {
        template.refresh_from_environment();
    }
    for (name, template) in &local_templates {
        templates.insert(name.clone(), template.clone());
    }
    hir.stmts = stmts;
    Ok(MacroPreparation {
        program: hir,
        local_templates,
        templates,
    })
}

fn forward_imported_macro_closures(
    hir: &mut HirProgram,
    imported_templates: &BTreeMap<String, &MacroTemplate>,
    module: ModuleId,
) {
    let targets = imported_templates
        .values()
        .filter(|template| template.exported)
        .flat_map(|template| template.closure_targets())
        .collect::<BTreeSet<_>>();
    if targets.is_empty() {
        return;
    }
    let import_index = hir
        .stmts
        .iter()
        .rposition(|stmt| matches!(&stmt.kind, HirStmtKind::Module(_) | HirStmtKind::Use(_)))
        .expect("imported macro closures require an import statement");
    let anchor = &hir.stmts[import_index];
    let span = anchor.span;
    let scopes = anchor.scopes;
    let insert_at = import_index + 1;
    let mut ids = NodeIdGen::new();
    for (index, target) in targets.into_iter().enumerate() {
        let internal = format!("$mora_forward_{}_{}", module.get(), index);
        let value = HirExpr::new(
            ids.alloc(),
            span,
            scopes,
            HirExprKind::Variable(target.clone()),
        );
        let stmt = HirStmt::new(
            ids.alloc(),
            span,
            scopes,
            HirStmtKind::Let {
                mutable: false,
                name: internal.clone(),
                type_hint: None,
                value: Some(value),
                init_body: None,
            },
        );
        hir.closure_exports.insert(internal, target);
        hir.stmts.insert(insert_at + index, stmt);
    }
}

fn capture_imported_bindings(
    stmts: &mut Vec<HirStmt>,
    local_templates: &mut BTreeMap<String, MacroTemplate>,
    imported_bindings: &HashSet<String>,
    module: ModuleId,
) {
    let mut captured = BTreeSet::new();
    for template in local_templates.values() {
        captured.extend(
            template
                .definition_bindings
                .intersection(imported_bindings)
                .cloned(),
        );
    }
    if captured.is_empty() {
        return;
    }

    let import_index = stmts
        .iter()
        .rposition(|stmt| matches!(&stmt.kind, HirStmtKind::Module(_) | HirStmtKind::Use(_)))
        .expect("imported macro bindings require an import statement");
    let anchor = &stmts[import_index];
    let span = anchor.span;
    let scopes = anchor.scopes;
    let insert_at = import_index + 1;
    let mut ids = NodeIdGen::new();
    let mut aliases = BTreeMap::new();
    for original in captured {
        let internal = format!("$mora_import_{}_{}", module.get(), original);
        let value = HirExpr::new(
            ids.alloc(),
            span,
            scopes,
            HirExprKind::Variable(original.clone()),
        );
        let stmt = HirStmt::new(
            ids.alloc(),
            span,
            scopes,
            HirStmtKind::Let {
                mutable: false,
                name: internal,
                type_hint: None,
                value: Some(value),
                init_body: None,
            },
        );
        aliases.insert(original, stmt.id());
        stmts.insert(insert_at + aliases.len() - 1, stmt);
    }

    if let Some(shared) = local_templates.values().next() {
        let mut environment = shared
            .definition_macros
            .write()
            .expect("macro environment lock must not be poisoned");
        for (name, template) in local_templates.iter() {
            let captured: Vec<String> = aliases
                .keys()
                .filter(|original| {
                    template.definition_bindings.contains(*original)
                        && !template.definition_binding_ids.contains_key(*original)
                })
                .cloned()
                .collect();
            if captured.is_empty() {
                continue;
            }
            if let Some(environment_template) = environment.get_mut(name) {
                let environment_template = Arc::make_mut(environment_template);
                for original in captured {
                    if let Some(id) = aliases.get(&original) {
                        environment_template
                            .closure_bindings
                            .insert(original.clone());
                        environment_template
                            .definition_binding_ids
                            .insert(original, *id);
                    }
                }
            }
        }
    }
    for template in local_templates.values_mut() {
        template.refresh_from_environment();
    }
}

/// Expand a program whose caller binders and macro environments are already
/// prepared. Graph-resolved imported modules use this to keep one identity map.
pub(crate) fn expand_prepared_program(
    mut hir: HirProgram,
    ids: &mut NodeIdGen,
    templates: &BTreeMap<String, MacroTemplate>,
) -> Result<HirProgram, Vec<Diagnostic>> {
    let templates = templates
        .iter()
        .map(|(name, template)| (name.clone(), Arc::new(template.clone())))
        .collect::<BTreeMap<_, _>>();
    if templates.is_empty() {
        return Ok(hir);
    }
    let mut expander = Expander {
        ids,
        expansions: &mut hir.expansions,
        scopes: &mut hir.macro_scopes,
        templates,
        macro_environments: Vec::new(),
        diagnostics: Vec::new(),
        total_expansions: 0,
    };
    let mut stack: Vec<(NodeMut<'_>, usize)> = hir
        .stmts
        .iter_mut()
        .rev()
        .map(|stmt| (NodeMut::Stmt(stmt), 0usize))
        .collect();
    expander.run(&mut stack);
    if expander.diagnostics.is_empty() {
        Ok(hir)
    } else {
        Err(expander.diagnostics)
    }
}

#[derive(Debug)]
enum NodeMut<'a> {
    Expr(&'a mut HirExpr),
    Stmt(&'a mut HirStmt),
}

struct Expander<'a> {
    ids: &'a mut NodeIdGen,
    expansions: &'a mut crate::hir::ExpansionTable,
    scopes: &'a mut crate::hir::MacroScopeTable,
    templates: BTreeMap<String, Arc<MacroTemplate>>,
    macro_environments: Vec<MacroEnvironment>,
    diagnostics: Vec<Diagnostic>,
    total_expansions: usize,
}

impl Expander<'_> {
    fn resolve_template(&self, name: &str) -> Option<Arc<MacroTemplate>> {
        if let Some(environment) = self.macro_environments.last() {
            environment
                .read()
                .expect("macro environment lock must not be poisoned")
                .get(name)
                .cloned()
        } else {
            self.templates.get(name).cloned()
        }
    }

    fn run<'a>(&mut self, stack: &mut Vec<(NodeMut<'a>, usize)>) {
        while let Some((node, depth)) = stack.pop() {
            match node {
                NodeMut::Expr(expr) => {
                    if self.is_macro_call(expr) {
                        self.expand_call(expr, depth);
                    } else {
                        self.normalize_macro_spawn_target(expr);
                        push_expr_children(expr, stack, depth);
                    }
                }
                NodeMut::Stmt(stmt) => {
                    if matches!(&stmt.kind, HirStmtKind::MacroDef { .. }) {
                        let mut diagnostic = with_labels(
                            Diagnostic::new(
                                "E3203",
                                Severity::Error,
                                "macro definitions are only allowed at program top level",
                                stmt.span.source_span,
                            ),
                            vec![Label::primary(
                                stmt.span.source_span,
                                "nested macro definition",
                            )],
                        );
                        Self::attach_expansion_backtrace(
                            self.expansions,
                            &mut diagnostic,
                            stmt.span.expansion,
                        );
                        self.diagnostics.push(diagnostic);
                        stmt.kind = HirStmtKind::Commit;
                    } else {
                        push_stmt_children(stmt, stack, depth);
                    }
                }
            }
        }
    }

    fn normalize_macro_spawn_target(&mut self, expr: &mut HirExpr) {
        let is_macro_target = matches!(
            &expr.kind,
            HirExprKind::Spawn {
                target: HirSpawnTarget::Call {
                    callee: HirCallee::Name(name),
                    ..
                }
            } if self.resolve_template(name).is_some()
        );
        if !is_macro_target {
            return;
        }
        let HirExprKind::Spawn { target } = &mut expr.kind else {
            unreachable!("spawn target shape checked above");
        };
        let span = expr.span;
        let scopes = expr.scopes;
        let call = HirExpr::new(
            self.ids.alloc(),
            span,
            scopes,
            HirExprKind::Literal(Literal::Nil(span.span)),
        );
        let previous = mem::replace(target, HirSpawnTarget::Expr(Box::new(call)));
        let HirSpawnTarget::Call {
            callee,
            args,
            named_args,
        } = previous
        else {
            unreachable!("macro spawn target was a direct call");
        };
        let HirSpawnTarget::Expr(call) = target else {
            unreachable!("macro spawn target was normalized to an expression");
        };
        call.kind = HirExprKind::Call {
            callee,
            args,
            named_args,
        };
    }

    fn is_macro_call(&self, expr: &HirExpr) -> bool {
        matches!(
            &expr.kind,
            HirExprKind::Call {
                callee: HirCallee::Name(name),
                ..
            } if self.resolve_template(name).is_some()
        )
    }

    fn expand_call(&mut self, expr: &mut HirExpr, depth: usize) {
        if depth >= MAX_RECURSION_DEPTH {
            let (name, def_site) = self.call_name_and_def(expr);
            let mut diagnostic = with_labels(
                Diagnostic::new(
                    "E3202",
                    Severity::Error,
                    format!("macro '{name}' exceeded the recursion limit {MAX_RECURSION_DEPTH}"),
                    expr.span.source_span,
                ),
                vec![
                    Label::primary(expr.span.source_span, "recursive macro expansion"),
                    Label::secondary(def_site, "macro definition"),
                ],
            );
            diagnostic
                .notes
                .push(format!("maximum recursion depth is {MAX_RECURSION_DEPTH}"));
            Self::attach_expansion_backtrace(self.expansions, &mut diagnostic, expr.span.expansion);
            self.diagnostics.push(diagnostic);
            expr.kind = HirExprKind::Literal(Literal::Nil(expr.span.span));
            return;
        }
        if self.total_expansions >= MAX_TOTAL_EXPANSIONS {
            let (name, def_site) = self.call_name_and_def(expr);
            let mut diagnostic = with_labels(
                Diagnostic::new(
                    "E3204",
                    Severity::Error,
                    format!(
                        "macro '{name}' exceeded the total expansion limit {MAX_TOTAL_EXPANSIONS}"
                    ),
                    expr.span.source_span,
                ),
                vec![
                    Label::primary(expr.span.source_span, "expansion budget exceeded"),
                    Label::secondary(def_site, "macro definition"),
                ],
            );
            diagnostic.notes.push(format!(
                "total expansion budget is {MAX_TOTAL_EXPANSIONS}; compilation fails closed"
            ));
            Self::attach_expansion_backtrace(self.expansions, &mut diagnostic, expr.span.expansion);
            self.diagnostics.push(diagnostic);
            expr.kind = HirExprKind::Literal(Literal::Nil(expr.span.span));
            return;
        }

        let HirExprKind::Call {
            callee,
            mut args,
            mut named_args,
        } = mem::replace(
            &mut expr.kind,
            HirExprKind::Literal(Literal::Nil(expr.span.span)),
        )
        else {
            unreachable!("macro call shape checked before expansion");
        };
        let HirCallee::Name(name) = callee else {
            unreachable!("macro calls use a direct name callee");
        };
        let template = self
            .resolve_template(&name)
            .expect("macro call name was checked against the template table");
        let (def_site, params) = (template.def_site, template.params.clone());
        let call_site = expr.span.source_span;
        let parent = expr.span.expansion;
        let parent_scope = expr.scopes.head();

        // Arguments expand in the caller's lexical context before splicing.
        for arg in &mut args {
            let mut arg_stack = vec![(NodeMut::Expr(arg), depth)];
            self.run(&mut arg_stack);
        }
        for (_, arg) in &mut named_args {
            let mut arg_stack = vec![(NodeMut::Expr(arg), depth)];
            self.run(&mut arg_stack);
        }

        let diagnostic_start = self.diagnostics.len();
        let slots =
            match self.align_arguments(&name, &params, args, named_args, call_site, def_site) {
                Some(slots) => slots,
                None => {
                    for diagnostic in &mut self.diagnostics[diagnostic_start..] {
                        Self::attach_expansion_backtrace(self.expansions, diagnostic, parent);
                    }
                    expr.kind = HirExprKind::Literal(Literal::Nil(expr.span.span));
                    return;
                }
            };
        let expansion = self.expansions.push(ExpansionFrame {
            call_site,
            def_site,
            macro_name: name.clone(),
            parent,
        });
        self.total_expansions += 1;
        let mut clone_ctx = CloneCtx::new_expansion(self.ids, self.scopes, expansion, parent_scope);
        let mut body = clone_stmt(&template.body, &mut clone_ctx);
        let body_scope = body
            .scopes
            .head()
            .expect("template clone receives a fresh scope");
        let definition_macro_names = template.macro_names();
        let mut hygiene = Hygiene::new(
            &params,
            body_scope,
            template.definition_bindings.clone(),
            template.binding_renames.clone(),
            definition_macro_names,
        );
        hygiene.stmt(&mut body);
        substitute_parameters(&mut body, &slots, self.ids, self.scopes, expansion);

        let wrapper_span = expr.span.with_expansion(expansion);
        let wrapper_scopes = MacroScopeSet::from_head(body_scope);
        let wrapper = HirExpr::new(
            self.ids.alloc(),
            wrapper_span,
            wrapper_scopes,
            HirExprKind::Block(Box::new(body)),
        );
        *expr = wrapper;
        self.macro_environments
            .push(template.definition_macros.clone());
        let mut body_stack = vec![(NodeMut::Expr(expr), depth + 1)];
        self.run(&mut body_stack);
        self.macro_environments.pop();
    }

    fn attach_expansion_backtrace(
        expansions: &crate::hir::ExpansionTable,
        diagnostic: &mut Diagnostic,
        parent: Option<ExpansionId>,
    ) {
        let Some(parent) = parent else {
            return;
        };
        let frames = expansions.backtrace(parent);
        if frames.is_empty() {
            return;
        }
        diagnostic.notes.push("expansion backtrace:".to_string());
        for (depth, frame) in frames.iter().enumerate() {
            diagnostic.labels.push(Label::secondary(
                frame.call_site,
                format!("expansion call {} ({})", depth + 1, frame.macro_name),
            ));
            diagnostic.labels.push(Label::secondary(
                frame.def_site,
                format!("expansion definition {} ({})", depth + 1, frame.macro_name),
            ));
            diagnostic.notes.push(format!(
                "  {}: {} call at {} {}..{}; definition at {} {}..{}",
                depth + 1,
                frame.macro_name,
                frame.call_site.source_id().get(),
                frame.call_site.start(),
                frame.call_site.end(),
                frame.def_site.source_id().get(),
                frame.def_site.start(),
                frame.def_site.end()
            ));
        }
    }

    fn call_name_and_def(&self, expr: &HirExpr) -> (String, crate::common::span::SourceSpan) {
        match &expr.kind {
            HirExprKind::Call {
                callee: HirCallee::Name(name),
                ..
            } => {
                let def = self
                    .resolve_template(name)
                    .map(|template| template.def_site)
                    .unwrap_or(expr.span.source_span);
                (name.clone(), def)
            }
            _ => unreachable!("macro call shape checked before expansion"),
        }
    }

    fn align_arguments(
        &mut self,
        name: &str,
        params: &[String],
        args: Vec<HirExpr>,
        named_args: Vec<(String, HirExpr)>,
        call_site: crate::common::span::SourceSpan,
        def_site: crate::common::span::SourceSpan,
    ) -> Option<Vec<Option<HirExpr>>> {
        let mut slots: Vec<Option<HirExpr>> = (0..params.len()).map(|_| None).collect();
        let mut valid = true;
        for (index, arg) in args.into_iter().enumerate() {
            if let Some(slot) = slots.get_mut(index) {
                *slot = Some(arg);
            } else {
                valid = false;
                self.diagnostics.push(arity_diagnostic(
                    name,
                    params.len(),
                    index + 1 + named_args.len(),
                    call_site,
                    def_site,
                    "too many positional arguments",
                ));
            }
        }
        for (key, arg) in named_args {
            match params.iter().position(|param| param == &key) {
                Some(index) if slots[index].replace(arg).is_some() => {
                    valid = false;
                    self.diagnostics.push(with_labels(
                        Diagnostic::new(
                            "E3201",
                            Severity::Error,
                            format!("macro '{name}' received duplicate argument '{key}'"),
                            call_site,
                        ),
                        vec![
                            Label::primary(call_site, "duplicate macro argument"),
                            Label::secondary(def_site, "macro definition"),
                        ],
                    ));
                }
                Some(_) => {}
                None => {
                    valid = false;
                    self.diagnostics.push(with_labels(
                        Diagnostic::new(
                            "E3201",
                            Severity::Error,
                            format!("macro '{name}' has no parameter named '{key}'"),
                            call_site,
                        ),
                        vec![
                            Label::primary(call_site, "unknown macro argument"),
                            Label::secondary(def_site, "macro definition"),
                        ],
                    ));
                }
            }
        }
        let missing: Vec<_> = params
            .iter()
            .zip(&slots)
            .filter_map(|(param, slot)| slot.is_none().then_some(param.clone()))
            .collect();
        if !missing.is_empty() {
            valid = false;
            self.diagnostics.push(with_labels(
                Diagnostic::new(
                    "E3201",
                    Severity::Error,
                    format!(
                        "macro '{name}' expects {} arguments, missing {}",
                        params.len(),
                        missing.join(", ")
                    ),
                    call_site,
                ),
                vec![
                    Label::primary(call_site, "missing macro arguments"),
                    Label::secondary(def_site, "macro definition"),
                ],
            ));
        }
        valid.then_some(slots)
    }
}

fn with_labels(mut diagnostic: Diagnostic, labels: Vec<Label>) -> Diagnostic {
    diagnostic.labels = labels;
    diagnostic
}

fn arity_diagnostic(
    name: &str,
    expected: usize,
    actual: usize,
    call_site: crate::common::span::SourceSpan,
    def_site: crate::common::span::SourceSpan,
    detail: &str,
) -> Diagnostic {
    let mut diagnostic = with_labels(
        Diagnostic::new(
            "E3201",
            Severity::Error,
            format!("macro '{name}' expects {expected} arguments, got {actual}: {detail}"),
            call_site,
        ),
        vec![
            Label::primary(call_site, "invalid macro arity"),
            Label::secondary(def_site, "macro definition"),
        ],
    );
    diagnostic
        .notes
        .push(format!("expected {expected} arguments, got {actual}"));
    diagnostic
}

fn substitute_parameters(
    body: &mut HirStmt,
    slots: &[Option<HirExpr>],
    ids: &mut NodeIdGen,
    scopes: &mut crate::hir::MacroScopeTable,
    expansion: ExpansionId,
) {
    let mut stack = vec![(NodeMut::Stmt(body), 0usize)];
    while let Some((node, _)) = stack.pop() {
        match node {
            NodeMut::Stmt(stmt) => push_stmt_children(stmt, &mut stack, 0),
            NodeMut::Expr(expr) => {
                let placeholder = std::mem::replace(
                    &mut expr.kind,
                    HirExprKind::Literal(Literal::Nil(expr.span.span)),
                );
                match placeholder {
                    HirExprKind::Variable(name) => {
                        if let Some(index) = super::hygiene::Hygiene::param_index(&name) {
                            let arg = slots[index].as_ref().expect("aligned macro argument");
                            let mut ctx = CloneCtx::new_splice(ids, scopes, expansion);
                            *expr = clone_expr(arg, &mut ctx);
                        } else {
                            expr.kind = HirExprKind::Variable(name);
                            push_expr_children(expr, &mut stack, 0);
                        }
                    }
                    HirExprKind::Call {
                        callee,
                        args,
                        named_args,
                    } => {
                        let callee = substitute_callee(callee, slots, ids, scopes, expansion);
                        expr.kind = HirExprKind::Call {
                            callee,
                            args,
                            named_args,
                        };
                        push_expr_children(expr, &mut stack, 0);
                    }
                    other => {
                        expr.kind = other;
                        push_expr_children(expr, &mut stack, 0);
                    }
                }
            }
        }
    }
}

fn substitute_callee(
    callee: HirCallee,
    slots: &[Option<HirExpr>],
    ids: &mut NodeIdGen,
    scopes: &mut crate::hir::MacroScopeTable,
    expansion: ExpansionId,
) -> HirCallee {
    let index = match &callee {
        HirCallee::Name(name) | HirCallee::GenericName { name, .. } | HirCallee::Var(name) => {
            super::hygiene::Hygiene::param_index(name)
        }
        _ => None,
    };
    if let Some(index) = index {
        let arg = slots[index].as_ref().expect("aligned macro argument");
        let mut ctx = CloneCtx::new_splice(ids, scopes, expansion);
        HirCallee::Evaluated(Box::new(clone_expr(arg, &mut ctx)))
    } else {
        callee
    }
}

fn push_expr_children<'a>(
    expr: &'a mut HirExpr,
    stack: &mut Vec<(NodeMut<'a>, usize)>,
    depth: usize,
) {
    match &mut expr.kind {
        HirExprKind::Literal(_) | HirExprKind::Variable(_) => {}
        HirExprKind::Binary { left, right, .. }
        | HirExprKind::Or { left, right }
        | HirExprKind::And { left, right }
        | HirExprKind::Pipe { left, right } => {
            stack.push((NodeMut::Expr(right), depth));
            stack.push((NodeMut::Expr(left), depth));
        }
        HirExprKind::Call {
            callee,
            args,
            named_args,
        } => {
            for (_, arg) in named_args.iter_mut().rev() {
                stack.push((NodeMut::Expr(arg), depth));
            }
            for arg in args.iter_mut().rev() {
                stack.push((NodeMut::Expr(arg), depth));
            }
            if let HirCallee::Evaluated(callee) = callee {
                stack.push((NodeMut::Expr(callee), depth));
            }
        }
        HirExprKind::MethodCall {
            receiver,
            args,
            named_args,
            ..
        } => {
            for (_, arg) in named_args.iter_mut().rev() {
                stack.push((NodeMut::Expr(arg), depth));
            }
            for arg in args.iter_mut().rev() {
                stack.push((NodeMut::Expr(arg), depth));
            }
            stack.push((NodeMut::Expr(receiver), depth));
        }
        HirExprKind::Closure { params, body, .. } => {
            stack.push((NodeMut::Stmt(body), depth));
            for param in params.iter_mut().rev() {
                if let Some(default) = &mut param.default {
                    stack.push((NodeMut::Expr(default), depth));
                }
            }
        }
        HirExprKind::Match { scrutinee, arms } => {
            for arm in arms.iter_mut().rev() {
                stack.push((NodeMut::Stmt(&mut arm.body), depth));
                if let Some(guard) = &mut arm.guard {
                    stack.push((NodeMut::Expr(guard), depth));
                }
            }
            stack.push((NodeMut::Expr(scrutinee), depth));
        }
        HirExprKind::Unpack {
            bindings,
            body,
            else_branch,
        } => {
            if let Some(branch) = else_branch {
                stack.push((NodeMut::Stmt(branch), depth));
            }
            stack.push((NodeMut::Stmt(body), depth));
            for binding in bindings.iter_mut().rev() {
                stack.push((NodeMut::Expr(&mut binding.scrutinee), depth));
            }
        }
        HirExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            if let Some(branch) = else_branch {
                stack.push((NodeMut::Stmt(branch), depth));
            }
            stack.push((NodeMut::Stmt(then_branch), depth));
            stack.push((NodeMut::Expr(cond), depth));
        }
        HirExprKind::List(items) | HirExprKind::Tuple(items) => {
            for item in items.iter_mut().rev() {
                stack.push((NodeMut::Expr(item), depth));
            }
        }
        HirExprKind::Dict(entries) => {
            for (key, value) in entries.iter_mut().rev() {
                stack.push((NodeMut::Expr(value), depth));
                stack.push((NodeMut::Expr(key), depth));
            }
        }
        HirExprKind::Index { object, index } => {
            stack.push((NodeMut::Expr(index), depth));
            stack.push((NodeMut::Expr(object), depth));
        }
        HirExprKind::Field { object, .. } => stack.push((NodeMut::Expr(object), depth)),
        HirExprKind::DynTrait { expr, .. }
        | HirExprKind::NumericCast { expr, .. }
        | HirExprKind::Try { expr } => stack.push((NodeMut::Expr(expr), depth)),
        HirExprKind::TensorSlice { target, axes } => {
            for axis in axes.iter_mut().rev() {
                match axis {
                    HirSliceAxis::Index(index) => stack.push((NodeMut::Expr(index), depth)),
                    HirSliceAxis::Range { start, stop, step } => {
                        if let Some(step) = step {
                            stack.push((NodeMut::Expr(step), depth));
                        }
                        if let Some(stop) = stop {
                            stack.push((NodeMut::Expr(stop), depth));
                        }
                        if let Some(start) = start {
                            stack.push((NodeMut::Expr(start), depth));
                        }
                    }
                    HirSliceAxis::Ellipsis | HirSliceAxis::NewAxis => {}
                }
            }
            stack.push((NodeMut::Expr(target), depth));
        }
        HirExprKind::Perform { args, .. } => {
            for arg in args.iter_mut().rev() {
                stack.push((NodeMut::Expr(arg), depth));
            }
        }
        HirExprKind::Handle { body, handler, .. } => {
            stack.push((NodeMut::Stmt(handler), depth));
            stack.push((NodeMut::Stmt(body), depth));
        }
        HirExprKind::Quasiquote { segments } => {
            for segment in segments.iter_mut().rev() {
                stack.push((NodeMut::Expr(segment), depth));
            }
        }
        HirExprKind::Spawn { target } => match target {
            HirSpawnTarget::Call {
                callee,
                args,
                named_args,
            } => {
                for (_, arg) in named_args.iter_mut().rev() {
                    stack.push((NodeMut::Expr(arg), depth));
                }
                for arg in args.iter_mut().rev() {
                    stack.push((NodeMut::Expr(arg), depth));
                }
                if let HirCallee::Evaluated(callee) = callee {
                    stack.push((NodeMut::Expr(callee), depth));
                }
            }
            HirSpawnTarget::MethodCall {
                receiver,
                args,
                named_args,
                ..
            } => {
                for (_, arg) in named_args.iter_mut().rev() {
                    stack.push((NodeMut::Expr(arg), depth));
                }
                for arg in args.iter_mut().rev() {
                    stack.push((NodeMut::Expr(arg), depth));
                }
                stack.push((NodeMut::Expr(receiver), depth));
            }
            HirSpawnTarget::Expr(expr) => stack.push((NodeMut::Expr(expr), depth)),
        },
        HirExprKind::Block(body) => stack.push((NodeMut::Stmt(body), depth)),
    }
}

fn push_place_children<'a>(
    place: &'a mut HirPlace,
    stack: &mut Vec<(NodeMut<'a>, usize)>,
    depth: usize,
) {
    match place {
        HirPlace::Local(_) => {}
        HirPlace::Field { object, .. } => push_place_children(object, stack, depth),
        HirPlace::Index { object, index } => {
            stack.push((NodeMut::Expr(index), depth));
            push_place_children(object, stack, depth);
        }
    }
}

fn push_stmt_children<'a>(
    stmt: &'a mut HirStmt,
    stack: &mut Vec<(NodeMut<'a>, usize)>,
    depth: usize,
) {
    match &mut stmt.kind {
        HirStmtKind::Block(stmts) => {
            for stmt in stmts.iter_mut().rev() {
                stack.push((NodeMut::Stmt(stmt), depth));
            }
        }
        HirStmtKind::Let {
            mutable: _,
            value,
            init_body,
            ..
        } => {
            if let Some(body) = init_body {
                stack.push((NodeMut::Stmt(body), depth));
            }
            if let Some(value) = value {
                stack.push((NodeMut::Expr(value), depth));
            }
        }
        HirStmtKind::Assign { target, value } => {
            stack.push((NodeMut::Expr(value), depth));
            push_place_children(target, stack, depth);
        }
        HirStmtKind::FnDef { params, body, .. } => {
            stack.push((NodeMut::Stmt(body), depth));
            for param in params.iter_mut().rev() {
                if let Some(default) = &mut param.default {
                    stack.push((NodeMut::Expr(default), depth));
                }
            }
        }
        HirStmtKind::Loop { iterable, body, .. } => {
            stack.push((NodeMut::Stmt(body), depth));
            stack.push((NodeMut::Expr(iterable), depth));
        }
        HirStmtKind::While { cond, body, .. } => {
            stack.push((NodeMut::Stmt(body), depth));
            stack.push((NodeMut::Expr(cond), depth));
        }
        HirStmtKind::Return(value) => {
            if let Some(value) = value {
                stack.push((NodeMut::Expr(value), depth));
            }
        }
        HirStmtKind::StructDef { fields, .. } => {
            for field in fields.iter_mut().rev() {
                if let Some(default) = &mut field.default {
                    stack.push((NodeMut::Expr(default), depth));
                }
            }
        }
        HirStmtKind::TraitDef { methods, .. } => {
            for method in methods.iter_mut().rev() {
                if let Some(body) = &mut method.default_body {
                    stack.push((NodeMut::Stmt(body), depth));
                }
                for param in method.params.iter_mut().rev() {
                    if let Some(default) = &mut param.default {
                        stack.push((NodeMut::Expr(default), depth));
                    }
                }
            }
        }
        HirStmtKind::ImplDef { methods, .. } => {
            for method in methods.iter_mut().rev() {
                stack.push((NodeMut::Stmt(&mut method.body), depth));
                for param in method.params.iter_mut().rev() {
                    if let Some(default) = &mut param.default {
                        stack.push((NodeMut::Expr(default), depth));
                    }
                }
            }
        }
        HirStmtKind::KernelDef { body, .. } => {
            for stmt in body.iter_mut().rev() {
                stack.push((NodeMut::Stmt(stmt), depth));
            }
        }
        HirStmtKind::NoGrad { body }
        | HirStmtKind::Defer { body }
        | HirStmtKind::MacroDef { body, .. }
        | HirStmtKind::Parallel { body }
        | HirStmtKind::Worker { body, .. } => stack.push((NodeMut::Stmt(body), depth)),
        HirStmtKind::Public { decl, .. } => stack.push((NodeMut::Stmt(decl), depth)),
        HirStmtKind::Transaction { body, compensation } => {
            stack.push((NodeMut::Stmt(compensation), depth));
            stack.push((NodeMut::Stmt(body), depth));
        }
        HirStmtKind::Eval { given, expects, .. } => {
            for expected in expects.iter_mut().rev() {
                stack.push((NodeMut::Expr(expected), depth));
            }
            stack.push((NodeMut::Expr(given), depth));
        }
        HirStmtKind::Aggregate { value, .. } => stack.push((NodeMut::Expr(value), depth)),
        HirStmtKind::Select { arms } => {
            for arm in arms.iter_mut().rev() {
                match arm {
                    HirSelectArm::Recv { channel, body, .. } => {
                        stack.push((NodeMut::Stmt(body), depth));
                        stack.push((NodeMut::Expr(channel), depth));
                    }
                    HirSelectArm::Send {
                        channel,
                        value,
                        body,
                        ..
                    } => {
                        stack.push((NodeMut::Stmt(body), depth));
                        stack.push((NodeMut::Expr(value), depth));
                        stack.push((NodeMut::Expr(channel), depth));
                    }
                    HirSelectArm::Timeout { ms, body, .. } => {
                        stack.push((NodeMut::Stmt(body), depth));
                        stack.push((NodeMut::Expr(ms), depth));
                    }
                    HirSelectArm::Default { body, .. } => {
                        stack.push((NodeMut::Stmt(body), depth));
                    }
                }
            }
        }
        HirStmtKind::Expr(expr) => stack.push((NodeMut::Expr(expr), depth)),
        HirStmtKind::Break { .. }
        | HirStmtKind::Continue { .. }
        | HirStmtKind::TypeAlias { .. }
        | HirStmtKind::EnumDef { .. }
        | HirStmtKind::Module(_)
        | HirStmtKind::Use(_)
        | HirStmtKind::EffectSig { .. }
        | HirStmtKind::Commit
        | HirStmtKind::Rollback => {}
    }
}
