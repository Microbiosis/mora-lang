//! Owned HIR macro templates and deterministic template collection.

use std::collections::BTreeMap;
use std::mem;

use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::span::SourceSpan;
use crate::hir::{HirStmt, HirStmtKind, MacroScopeSet, NodeIdRef};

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
    let mut executable = Vec::with_capacity(stmts.len());
    let mut templates: BTreeMap<String, MacroTemplate> = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for mut stmt in stmts {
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
        let template = MacroTemplate {
            name: name.clone(),
            params: params.clone(),
            body,
            def_site,
            definition,
            definition_scope,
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
