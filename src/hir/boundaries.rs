//! Authoritative lexical boundaries for labeled jumps.
//!
//! HIR resolves labels before MIR lowering. Every construct listed here is lowered
//! by MIR into a separate [`crate::mir::control::ir::ControlFunction`] (or a
//! kernel program), so a label outside the construct is not a visible loop target.

use crate::hir::{HirExprKind, HirStmtKind};
use crate::syntax::{SyntaxElement, SyntaxKind, SyntaxNode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlFunctionBoundary {
    Function,
    Closure,
    Kernel,
    NoGrad,
    Defer,
    Handle,
    Select,
}

pub(crate) fn syntax_boundary(node: &SyntaxNode) -> Option<ControlFunctionBoundary> {
    match node.kind() {
        SyntaxKind::FnDef => Some(ControlFunctionBoundary::Function),
        SyntaxKind::ClosureExpr => Some(ControlFunctionBoundary::Closure),
        SyntaxKind::KernelDef => Some(ControlFunctionBoundary::Kernel),
        SyntaxKind::NoGradStmt => Some(ControlFunctionBoundary::NoGrad),
        SyntaxKind::DeferStmt => Some(ControlFunctionBoundary::Defer),
        SyntaxKind::HandleExpr => Some(ControlFunctionBoundary::Handle),
        SyntaxKind::SelectStmt => Some(ControlFunctionBoundary::Select),
        SyntaxKind::BlockStmt => match direct_keyword(node)?.as_str() {
            "no_grad" => Some(ControlFunctionBoundary::NoGrad),
            "defer" => Some(ControlFunctionBoundary::Defer),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn stmt_boundary(kind: &HirStmtKind) -> Option<ControlFunctionBoundary> {
    match kind {
        HirStmtKind::FnDef { .. } => Some(ControlFunctionBoundary::Function),
        HirStmtKind::KernelDef { .. } => Some(ControlFunctionBoundary::Kernel),
        HirStmtKind::NoGrad { .. } => Some(ControlFunctionBoundary::NoGrad),
        HirStmtKind::Defer { .. } => Some(ControlFunctionBoundary::Defer),
        HirStmtKind::Select { .. } => Some(ControlFunctionBoundary::Select),
        _ => None,
    }
}

pub(crate) fn expr_boundary(kind: &HirExprKind) -> Option<ControlFunctionBoundary> {
    match kind {
        HirExprKind::Closure { .. } => Some(ControlFunctionBoundary::Closure),
        HirExprKind::Handle { .. } => Some(ControlFunctionBoundary::Handle),
        _ => None,
    }
}

fn direct_keyword(node: &SyntaxNode) -> Option<String> {
    node.children()
        .into_iter()
        .find_map(|element| match element {
            SyntaxElement::Token(token) if !token.kind().is_trivia() => {
                Some(token.text().to_string())
            }
            _ => None,
        })
}
