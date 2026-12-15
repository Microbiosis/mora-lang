//! Library-module HIR top-level validation.
//!
//! The production HIR represents visibility with [`HirStmtKind::Public`] and
//! represents both `let` constants and runtime bindings with
//! [`HirStmtKind::Let`]. This module therefore validates the semantic boundary
//! directly from HIR instead of re-parsing source spellings.

use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::span::SourceSpan;
use crate::hir::{HirExpr, HirExprKind, HirProgram, HirStmt, HirStmtKind};

const TOP_LEVEL_STATEMENT: &str = "E3100";
const PRIVATE_TOP_LEVEL_BINDING: &str = "E3101";
const NON_CONSTANT_PUBLIC_BINDING: &str = "E3102";
const LIBRARY_MAIN: &str = "E3103";

/// Validate one library module's real HIR top-level statements.
///
/// Declarations may be private or public. A top-level value binding is allowed
/// only when it is public and its initializer is a compile-time constant. The
/// root executable module is deliberately not passed to this function.
pub fn validate_library_module(program: &HirProgram) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for stmt in &program.stmts {
        let span = stmt.span.source_span;
        let point = SourceSpan::new(span.source_id(), span.start(), span.start());
        validate_top_level(stmt, point, &mut diagnostics);
    }
    diagnostics
}

fn validate_top_level(stmt: &HirStmt, span: SourceSpan, diagnostics: &mut Vec<Diagnostic>) {
    let mut current = stmt;
    let mut public = false;
    while let HirStmtKind::Public { decl, .. } = &current.kind {
        public = true;
        current = decl;
    }

    match &current.kind {
        HirStmtKind::FnDef { name, .. } if name == "main" => diagnostics.push(rule_diagnostic(
            LIBRARY_MAIN,
            "S3.3",
            "library modules must not define the entry point 'main'",
            span,
        )),
        HirStmtKind::FnDef { .. }
        | HirStmtKind::StructDef { .. }
        | HirStmtKind::EnumDef { .. }
        | HirStmtKind::TraitDef { .. }
        | HirStmtKind::ImplDef { .. }
        | HirStmtKind::TypeAlias { .. }
        | HirStmtKind::KernelDef { .. }
        | HirStmtKind::MacroDef { .. }
        | HirStmtKind::EffectSig { .. } => {}
        HirStmtKind::Module(_) | HirStmtKind::Use(_) if !public => {}
        HirStmtKind::Let { name, value, .. } => {
            if !public {
                diagnostics.push(rule_diagnostic(
                    PRIVATE_TOP_LEVEL_BINDING,
                    "S3.4",
                    format!(
                        "library top-level binding '{name}' must be public; private top-level bindings are not allowed"
                    ),
                    span,
                ));
            } else if !value.as_ref().is_some_and(is_compile_time_constant) {
                diagnostics.push(rule_diagnostic(
                    NON_CONSTANT_PUBLIC_BINDING,
                    "S2.2",
                    format!("public library binding '{name}' must be a compile-time constant"),
                    span,
                ));
            }
        }
        _ => diagnostics.push(rule_diagnostic(
            TOP_LEVEL_STATEMENT,
            "S3.1",
            "library module top-level statements must be declarations or public compile-time constants",
            span,
        )),
    }
}

fn is_compile_time_constant(expr: &HirExpr) -> bool {
    let mut pending = vec![expr];
    while let Some(current) = pending.pop() {
        match &current.kind {
            HirExprKind::Literal(_) => {}
            HirExprKind::List(items) | HirExprKind::Tuple(items) => pending.extend(items),
            HirExprKind::Dict(items) => {
                for (key, value) in items {
                    pending.push(key);
                    pending.push(value);
                }
            }
            _ => return false,
        }
    }
    true
}

fn rule_diagnostic(
    code: &str,
    clause: &str,
    message: impl Into<String>,
    span: SourceSpan,
) -> Diagnostic {
    let message = message.into();
    let mut diagnostic = Diagnostic::new(
        code,
        Severity::Error,
        format!("{message} (stdlib spec {clause})"),
        span,
    );
    diagnostic.labels.push(Label::primary(span, message));
    diagnostic
        .notes
        .push(format!("docs/std-library-spec.md clause {clause}"));
    diagnostic
}
