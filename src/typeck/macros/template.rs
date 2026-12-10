//! Owned HIR macro templates and deterministic template collection.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::mem;
use std::sync::{Arc, RwLock};

use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::span::SourceSpan;
use crate::hir::clone::{CloneCtx, clone_stmt};
use crate::hir::{
    HirProgram, HirStmt, HirStmtKind, MacroScopeSet, MacroScopeTable, NodeIdGen, NodeIdRef,
};

use super::hygiene::MAX_TEMPLATE_DEPTH;

pub(super) type MacroEnvironment = Arc<RwLock<BTreeMap<String, Arc<MacroTemplate>>>>;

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
    /// Definition-site name -> published runtime or helper-macro name.
    pub binding_renames: BTreeMap<String, String>,
    /// Private top-level bindings visible at this definition.
    pub private_bindings: HashSet<String>,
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
            binding_renames: self.binding_renames.clone(),
            private_bindings: self.private_bindings.clone(),
            exported: self.exported,
            definition_macros: self.definition_macros.clone(),
        }
    }
}

impl MacroTemplate {
    pub(super) fn macro_names(&self) -> HashSet<String> {
        self.definition_macros
            .read()
            .expect("macro environment lock must not be poisoned")
            .keys()
            .cloned()
            .collect()
    }

    pub(crate) fn add_imported_macros(&self, imported: &BTreeMap<String, MacroTemplate>) {
        let mut environment = self
            .definition_macros
            .write()
            .expect("macro environment lock must not be poisoned");
        for (name, template) in imported {
            environment
                .entry(name.clone())
                .or_insert_with(|| Arc::new(template.clone()));
        }
    }

    pub(crate) fn extend_definition_bindings(&self, names: &HashSet<String>) {
        let mut environment = self
            .definition_macros
            .write()
            .expect("macro environment lock must not be poisoned");
        for template in environment.values_mut() {
            Arc::make_mut(template)
                .definition_bindings
                .extend(names.iter().cloned());
        }
    }

    pub(crate) fn apply_binding_renames(&self, renames: &BTreeMap<String, String>) {
        let mut environment = self
            .definition_macros
            .write()
            .expect("macro environment lock must not be poisoned");
        for template in environment.values_mut() {
            Arc::make_mut(template)
                .binding_renames
                .extend(renames.clone());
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
pub fn collect_templates(
    stmts: Vec<HirStmt>,
    binding_renames: BTreeMap<String, String>,
) -> (
    Vec<HirStmt>,
    BTreeMap<String, MacroTemplate>,
    Vec<Diagnostic>,
) {
    let mut visible_bindings: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    let mut executable = Vec::with_capacity(stmts.len());
    let mut templates: BTreeMap<String, MacroTemplate> = BTreeMap::new();
    let definition_macros: MacroEnvironment = Arc::new(RwLock::new(BTreeMap::new()));
    let mut diagnostics = Vec::new();
    for mut stmt in stmts {
        let binding_name = stmt_binding_name(&stmt).map(str::to_string);
        let exported = matches!(&stmt.kind, HirStmtKind::Export { .. });
        let is_macro_def = matches!(&stmt.kind, HirStmtKind::MacroDef { .. })
            || matches!(
                &stmt.kind,
                HirStmtKind::Export { decl, .. } if matches!(&decl.kind, HirStmtKind::MacroDef { .. })
            );
        let definition_bindings: HashSet<String> = visible_bindings.keys().cloned().collect();
        let private_bindings: HashSet<String> = visible_bindings
            .iter()
            .filter_map(|(name, (exported, is_macro))| {
                (!exported && !is_macro).then_some(name.clone())
            })
            .collect();
        if !is_macro_def && let Some(name) = &binding_name {
            visible_bindings.insert(name.clone(), (exported, false));
        }
        let def_site = stmt.span.source_span;
        let definition = stmt.id();
        let definition_scope = stmt.scopes;
        let kind = mem::replace(&mut stmt.kind, HirStmtKind::Commit);
        let extracted = match kind {
            HirStmtKind::MacroDef { name, params, body } => Some((name, params, *body)),
            HirStmtKind::Export { names, mut decl } => {
                let decl_kind = mem::replace(&mut decl.kind, HirStmtKind::Commit);
                match decl_kind {
                    HirStmtKind::MacroDef { name, params, body } => Some((name, params, *body)),
                    other => {
                        decl.kind = other;
                        stmt.kind = HirStmtKind::Export { names, decl };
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
        visible_bindings.insert(name.clone(), (exported, true));
        let template = MacroTemplate {
            name: name.clone(),
            params: params.clone(),
            body,
            def_site,
            definition,
            definition_scope,
            definition_bindings,
            binding_renames: binding_renames.clone(),
            private_bindings,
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
        HirStmtKind::Export { decl, .. } => stmt_binding_name(decl),
        _ => None,
    }
}

fn prepare_exported_macro_closures(
    program: &mut HirProgram,
    templates: &mut BTreeMap<String, MacroTemplate>,
) {
    let mut private_bindings = BTreeSet::new();
    for template in templates.values().filter(|template| template.exported) {
        private_bindings.extend(template.private_bindings.iter().cloned());
    }
    let renames = private_bindings
        .into_iter()
        .map(|name| {
            let runtime = format!("$mora_macro_closure_{name}");
            (name, runtime)
        })
        .collect::<BTreeMap<_, _>>();
    if renames.is_empty() {
        return;
    }
    if let Some(template) = templates.values().next() {
        template.apply_binding_renames(&renames);
    }
    for template in templates.values_mut() {
        template.refresh_from_environment();
    }
    for (private, runtime) in renames {
        program.record_closure_export(private, runtime);
    }
}

/// Clone exported macro templates into graph-owned storage without executing or
/// expanding them. The source module keeps its original HIR for symbol projection.
pub(crate) fn collect_exported_templates(
    program: &mut HirProgram,
    ids: &mut NodeIdGen,
    scopes: &mut MacroScopeTable,
) -> BTreeMap<String, MacroTemplate> {
    let mut ctx = CloneCtx::new(ids, scopes, None, None);
    let stmts = program
        .stmts
        .iter()
        .map(|stmt| clone_stmt(stmt, &mut ctx))
        .collect();
    let (_, mut templates, _) = collect_templates(stmts, program.closure_exports().clone());
    prepare_exported_macro_closures(program, &mut templates);
    templates
        .into_iter()
        .filter(|(_, template)| template.exported)
        .collect()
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
