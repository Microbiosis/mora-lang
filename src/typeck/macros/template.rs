//! Owned HIR macro templates and deterministic template collection.

use std::collections::{BTreeMap, HashSet};
use std::mem;

use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::span::SourceSpan;
use crate::hir::clone::{CloneCtx, clone_stmt};
use crate::hir::{
    HirProgram, HirStmt, HirStmtKind, MacroScopeSet, MacroScopeTable, NodeIdGen, NodeIdRef,
};

use super::hygiene::MAX_TEMPLATE_DEPTH;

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
}

/// Remove macro definitions from executable HIR while retaining their owned
/// bodies for deterministic, forward-reference-aware expansion.
pub fn collect_templates(
    stmts: Vec<HirStmt>,
) -> (
    Vec<HirStmt>,
    BTreeMap<String, MacroTemplate>,
    Vec<Diagnostic>,
) {
    let mut visible_bindings = HashSet::new();
    let mut executable = Vec::with_capacity(stmts.len());
    let mut templates: BTreeMap<String, MacroTemplate> = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for mut stmt in stmts {
        let binding_name = stmt_binding_name(&stmt).map(str::to_string);
        let is_macro_def = matches!(&stmt.kind, HirStmtKind::MacroDef { .. })
            || matches!(
                &stmt.kind,
                HirStmtKind::Export { decl, .. } if matches!(&decl.kind, HirStmtKind::MacroDef { .. })
            );
        let definition_bindings = visible_bindings.clone();
        if !is_macro_def && let Some(name) = &binding_name {
            visible_bindings.insert(name.clone());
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
        visible_bindings.insert(name.clone());
        let template = MacroTemplate {
            name: name.clone(),
            params: params.clone(),
            body,
            def_site,
            definition,
            definition_scope,
            definition_bindings: definition_bindings.clone(),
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

/// Clone exported macro templates into graph-owned storage without executing or
/// expanding them. The source module keeps its original HIR for symbol projection.
pub(crate) fn collect_exported_templates(
    program: &HirProgram,
    ids: &mut NodeIdGen,
    scopes: &mut MacroScopeTable,
) -> BTreeMap<String, MacroTemplate> {
    let mut visible_bindings = HashSet::new();
    let mut templates = BTreeMap::new();
    for stmt in &program.stmts {
        let HirStmtKind::Export { decl, .. } = &stmt.kind else {
            if let Some(name) = stmt_binding_name(stmt) {
                visible_bindings.insert(name.to_string());
            }
            continue;
        };
        let HirStmtKind::MacroDef { name, params, body } = &decl.kind else {
            if let Some(name) = stmt_binding_name(stmt) {
                visible_bindings.insert(name.to_string());
            }
            continue;
        };
        let mut ctx = CloneCtx::new(ids, scopes, None, None);
        let body = clone_stmt(body, &mut ctx);
        templates.insert(
            name.clone(),
            MacroTemplate {
                name: name.clone(),
                params: params.clone(),
                definition: body.id(),
                definition_scope: stmt.scopes,
                def_site: stmt.span.source_span,
                body,
                definition_bindings: visible_bindings.clone(),
            },
        );
        visible_bindings.insert(name.clone());
    }
    templates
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
