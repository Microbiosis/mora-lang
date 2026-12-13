//! Owned HIR macro templates and deterministic template collection.

use std::collections::{BTreeMap, HashSet};
use std::mem;
use std::sync::{Arc, RwLock};

use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::span::SourceSpan;
use crate::hir::clone::{CloneCtx, clone_stmt};
use crate::hir::{
    HirCallee, HirChildRef, HirExprKind, HirSpawnTarget, HirStmt, HirStmtKind, MacroScopeSet,
    MacroScopeTable, NodeIdGen, NodeIdRef, children_of_expr, children_of_stmt,
};

/// Maximum owned-HIR template depth accepted before macro validation fails.
pub(crate) const MAX_TEMPLATE_DEPTH: usize = 512;

/// Neutral macro namespace shared by templates from one definition module.
pub type MacroEnvironment = Arc<RwLock<BTreeMap<String, Arc<MacroTemplate>>>>;

/// Neutral template table keyed by source-visible macro name.
pub type MacroTemplateMap = BTreeMap<String, MacroTemplate>;

/// A macro body retained as owned HIR. Parameter occurrences remain ordinary
/// `HirExprKind::Variable` placeholders until a call is instantiated.
pub struct MacroTemplate {
    pub name: String,
    pub params: Vec<String>,
    pub body: HirStmt,
    pub def_site: SourceSpan,
    pub definition: NodeIdRef,
    pub definition_scope: MacroScopeSet,
    pub definition_bindings: HashSet<String>,
    /// Definition-site name -> declaring node, preserving sequential shadowing.
    pub definition_binding_ids: BTreeMap<String, NodeIdRef>,
    /// Definition-site name -> published runtime or helper-macro name.
    pub binding_renames: BTreeMap<String, String>,
    /// Local top-level runtime bindings visible at this definition, whether
    /// private or exported, that an imported macro must capture module-locally.
    pub closure_bindings: HashSet<String>,
    pub exported: bool,
    /// All macros visible in the definition module, including private helpers and
    /// macros imported before this definition. The environment is shared so every
    /// template observes the same completed lexical macro namespace.
    pub definition_macros: MacroEnvironment,
}

impl Clone for MacroTemplate {
    fn clone(&self) -> Self {
        let mut ids = NodeIdGen::new();
        let mut scopes = MacroScopeTable::default();
        let mut ctx = CloneCtx::new(&mut ids, &mut scopes, None, None);
        let body = clone_stmt(&self.body, &mut ctx);
        Self {
            name: self.name.clone(),
            params: self.params.clone(),
            definition: body.id(),
            definition_scope: self.definition_scope,
            def_site: self.def_site,
            body,
            definition_bindings: self.definition_bindings.clone(),
            definition_binding_ids: self.definition_binding_ids.clone(),
            binding_renames: self.binding_renames.clone(),
            closure_bindings: self.closure_bindings.clone(),
            exported: self.exported,
            definition_macros: self.definition_macros.clone(),
        }
    }
}

impl MacroTemplate {
    pub(crate) fn macro_names(&self) -> HashSet<String> {
        self.definition_macros
            .read()
            .expect("macro environment lock must not be poisoned")
            .keys()
            .cloned()
            .collect()
    }

    pub(crate) fn closure_targets(&self) -> HashSet<String> {
        let mut targets = HashSet::new();
        let mut visited = HashSet::new();
        let mut stack = vec![self.clone()];
        while let Some(template) = stack.pop() {
            if !visited.insert(template.def_site) {
                continue;
            }
            targets.extend(
                template
                    .binding_renames
                    .values()
                    .filter(|name| name.starts_with("$mora_macro_closure_"))
                    .cloned(),
            );
            let environment = template
                .definition_macros
                .read()
                .expect("macro environment lock must not be poisoned");
            stack.extend(environment.values().map(|template| (**template).clone()));
        }
        targets
    }

    pub(crate) fn referenced_bindings(&self, candidates: &HashSet<String>) -> HashSet<String> {
        let mut found = HashSet::new();
        let mut record = |name: &str| {
            if candidates.contains(name) && !self.params.iter().any(|param| param == name) {
                found.insert(name.to_string());
            }
        };
        let mut stack = vec![HirChildRef::Stmt(&self.body)];
        let mut children = Vec::new();
        while let Some(node) = stack.pop() {
            match node {
                HirChildRef::Expr(expr) => match &expr.kind {
                    HirExprKind::Variable(name) => record(name),
                    HirExprKind::Call { callee, .. } => match callee {
                        HirCallee::Name(name)
                        | HirCallee::GenericName { name, .. }
                        | HirCallee::Var(name) => record(name),
                        HirCallee::Method(_, _)
                        | HirCallee::Evaluated(_)
                        | HirCallee::Builtin(_) => {}
                    },
                    HirExprKind::Spawn {
                        target: HirSpawnTarget::Call { callee, .. },
                    } => match callee {
                        HirCallee::Name(name)
                        | HirCallee::GenericName { name, .. }
                        | HirCallee::Var(name) => record(name),
                        HirCallee::Method(_, _)
                        | HirCallee::Evaluated(_)
                        | HirCallee::Builtin(_) => {}
                    },
                    _ => {}
                },
                HirChildRef::Stmt(stmt) => {
                    if let HirStmtKind::Assign { target, .. } = &stmt.kind {
                        record(target.root_name());
                    }
                }
            }
            children.clear();
            match node {
                HirChildRef::Expr(expr) => children_of_expr(expr, &mut children),
                HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut children),
            }
            stack.extend(children.drain(..).rev());
        }
        found
    }

    pub(crate) fn add_imported_macros(
        &self,
        imported: &BTreeMap<String, MacroTemplate>,
        local_names: &HashSet<String>,
    ) {
        let mut environment = self
            .definition_macros
            .write()
            .expect("macro environment lock must not be poisoned");
        for (name, template) in imported {
            if !local_names.contains(name) {
                environment.insert(name.clone(), Arc::new(template.clone()));
            }
        }
    }

    pub(crate) fn extend_definition_bindings_for(
        &self,
        names: &HashSet<String>,
        local_names: &HashSet<String>,
    ) {
        let mut environment = self
            .definition_macros
            .write()
            .expect("macro environment lock must not be poisoned");
        for (name, template) in environment.iter_mut() {
            if local_names.contains(name) {
                let referenced = template.referenced_bindings(names);
                Arc::make_mut(template)
                    .definition_bindings
                    .extend(referenced);
            }
        }
    }

    pub(crate) fn refresh_from_environment(&mut self) {
        let updated = self
            .definition_macros
            .read()
            .expect("macro environment lock must not be poisoned")
            .get(&self.name)
            .map(|template| (**template).clone());
        if let Some(updated) = updated {
            *self = updated;
        }
    }
}

/// Remove macro definitions from executable HIR while retaining their owned
/// bodies for deterministic, forward-reference-aware expansion.
pub(crate) fn collect_templates(
    stmts: Vec<HirStmt>,
    binding_renames: BTreeMap<String, String>,
) -> (
    Vec<HirStmt>,
    BTreeMap<String, MacroTemplate>,
    Vec<Diagnostic>,
) {
    let mut visible_bindings: BTreeMap<String, (bool, bool, NodeIdRef)> = BTreeMap::new();
    let mut executable = Vec::with_capacity(stmts.len());
    let mut templates: BTreeMap<String, MacroTemplate> = BTreeMap::new();
    let definition_macros: MacroEnvironment = Arc::new(RwLock::new(BTreeMap::new()));
    let mut diagnostics = Vec::new();
    for mut stmt in stmts {
        let binding_name = stmt_binding_name(&stmt).map(str::to_string);
        let exported = matches!(&stmt.kind, HirStmtKind::Public { .. });
        let is_macro_def = matches!(&stmt.kind, HirStmtKind::MacroDef { .. })
            || matches!(
                &stmt.kind,
                HirStmtKind::Public { decl, .. } if matches!(&decl.kind, HirStmtKind::MacroDef { .. })
            );
        let definition_bindings: HashSet<String> = visible_bindings.keys().cloned().collect();
        let definition_binding_ids: BTreeMap<String, NodeIdRef> = visible_bindings
            .iter()
            .filter_map(|(name, (_, is_macro, id))| (!is_macro).then_some((name.clone(), *id)))
            .collect();
        let closure_bindings: HashSet<String> = visible_bindings
            .iter()
            .filter_map(|(name, (_, is_macro, _))| (!is_macro).then_some(name.clone()))
            .collect();
        if !is_macro_def && let Some(name) = &binding_name {
            visible_bindings.insert(name.clone(), (exported, false, stmt.id()));
        }
        let def_site = stmt.span.source_span;
        let definition = stmt.id();
        let definition_scope = stmt.scopes;
        let kind = mem::replace(&mut stmt.kind, HirStmtKind::Commit);
        let extracted = match kind {
            HirStmtKind::MacroDef { name, params, body } => Some((name, params, *body)),
            HirStmtKind::Public { names, mut decl } => {
                let decl_kind = mem::replace(&mut decl.kind, HirStmtKind::Commit);
                match decl_kind {
                    HirStmtKind::MacroDef { name, params, body } => Some((name, params, *body)),
                    other => {
                        decl.kind = other;
                        stmt.kind = HirStmtKind::Public { names, decl };
                        None
                    }
                }
            }
            other => {
                stmt.kind = other;
                None
            }
        };
        let Some((name, params, body)) = extracted else {
            executable.push(stmt);
            continue;
        };
        visible_bindings.insert(name.clone(), (exported, true, definition));
        let template = MacroTemplate {
            name: name.clone(),
            params: params.clone(),
            body,
            def_site,
            definition,
            definition_scope,
            definition_bindings,
            definition_binding_ids,
            binding_renames: binding_renames.clone(),
            closure_bindings,
            exported,
            definition_macros: definition_macros.clone(),
        };
        if let Some(previous) = templates.get(&name) {
            diagnostics.push(with_labels(
                Diagnostic::new(
                    "E3200",
                    Severity::Error,
                    format!("duplicate macro definition '{name}'"),
                    def_site,
                ),
                vec![
                    Label::primary(def_site, "duplicate macro definition"),
                    Label::secondary(previous.def_site, "first macro definition"),
                ],
            ));
            continue;
        }
        if let Some(error) = validate_template(&template) {
            diagnostics.push(error);
            continue;
        }
        templates.insert(name, template);
    }
    let macros = templates
        .iter()
        .map(|(name, template)| (name.clone(), Arc::new(template.clone())))
        .collect();
    *definition_macros
        .write()
        .expect("macro environment lock must not be poisoned") = macros;
    (executable, templates, diagnostics)
}

fn with_labels(mut diagnostic: Diagnostic, labels: Vec<Label>) -> Diagnostic {
    diagnostic.labels = labels;
    diagnostic
}

fn stmt_binding_name(stmt: &HirStmt) -> Option<&str> {
    match &stmt.kind {
        HirStmtKind::Let { name, .. }
        | HirStmtKind::FnDef { name, .. }
        | HirStmtKind::StructDef { name, .. }
        | HirStmtKind::EnumDef { name, .. }
        | HirStmtKind::TraitDef { name, .. }
        | HirStmtKind::TypeAlias { name, .. }
        | HirStmtKind::EffectSig { name, .. }
        | HirStmtKind::Worker { name, .. }
        | HirStmtKind::KernelDef { name, .. }
        | HirStmtKind::MacroDef { name, .. } => Some(name),
        HirStmtKind::Public { decl, .. } => stmt_binding_name(decl),
        _ => None,
    }
}

fn validate_template(template: &MacroTemplate) -> Option<Diagnostic> {
    let mut seen = std::collections::BTreeSet::new();
    for param in &template.params {
        if !seen.insert(param) {
            return Some(with_labels(
                Diagnostic::new(
                    "E3203",
                    Severity::Error,
                    format!(
                        "macro '{}' has duplicate parameter '{param}'",
                        template.name
                    ),
                    template.def_site,
                ),
                vec![Label::primary(
                    template.def_site,
                    "invalid macro parameter list",
                )],
            ));
        }
    }
    let mut stack = vec![(&template.body, 0usize)];
    while let Some((stmt, depth)) = stack.pop() {
        if depth > MAX_TEMPLATE_DEPTH {
            return Some(with_labels(
                Diagnostic::new(
                    "E3203",
                    Severity::Error,
                    format!(
                        "macro '{}' template exceeds the maximum depth {MAX_TEMPLATE_DEPTH}",
                        template.name
                    ),
                    template.def_site,
                ),
                vec![Label::primary(template.def_site, "template is too deep")],
            ));
        }
        if matches!(&stmt.kind, HirStmtKind::MacroDef { .. }) {
            return Some(with_labels(
                Diagnostic::new(
                    "E3203",
                    Severity::Error,
                    format!(
                        "macro '{}' contains a nested macro definition",
                        template.name
                    ),
                    stmt.span.source_span,
                ),
                vec![
                    Label::primary(stmt.span.source_span, "nested macro definition"),
                    Label::secondary(template.def_site, "outer macro definition"),
                ],
            ));
        }
        let mut children = Vec::new();
        crate::hir::walk::children_of_stmt(stmt, &mut children);
        for child in children.into_iter().rev() {
            match child {
                crate::hir::walk::HirChildRef::Stmt(child) => stack.push((child, depth + 1)),
                crate::hir::walk::HirChildRef::Expr(_) => {}
            }
        }
    }
    None
}
