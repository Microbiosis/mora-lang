//! Authoritative lexical boundaries for labeled jumps.
//!
//! HIR resolves labels before MIR lowering. Every construct listed here is lowered
//! by MIR into a separate [`crate::mir::control::ir::ControlFunction`] (or a
//! kernel program), so a label outside the construct is not a visible loop target.

use crate::hir::{HirExprKind, HirStmt, HirStmtKind};
use crate::syntax::{SyntaxElement, SyntaxKind, SyntaxNode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlFunctionBoundary {
    Function,
    Closure,
    Kernel,
    Macro,
    NoGrad,
    Defer,
    Handle,
    Select,
    Worker,
    Transaction,
    ParallelSequence,
}

pub(crate) fn syntax_boundary(node: &SyntaxNode) -> Option<ControlFunctionBoundary> {
    match node.kind() {
        SyntaxKind::FnDef => Some(ControlFunctionBoundary::Function),
        SyntaxKind::ClosureExpr => Some(ControlFunctionBoundary::Closure),
        SyntaxKind::KernelDef => Some(ControlFunctionBoundary::Kernel),
        SyntaxKind::MacroDef => Some(ControlFunctionBoundary::Macro),
        SyntaxKind::NoGradStmt => Some(ControlFunctionBoundary::NoGrad),
        SyntaxKind::DeferStmt => Some(ControlFunctionBoundary::Defer),
        SyntaxKind::HandleExpr => Some(ControlFunctionBoundary::Handle),
        SyntaxKind::SelectStmt => Some(ControlFunctionBoundary::Select),
        SyntaxKind::TransactionStmt => Some(ControlFunctionBoundary::Transaction),
        SyntaxKind::BlockStmt => match direct_keyword(node)?.as_str() {
            "no_grad" => Some(ControlFunctionBoundary::NoGrad),
            "defer" => Some(ControlFunctionBoundary::Defer),
            "worker" => Some(ControlFunctionBoundary::Worker),
            // MIR inlines worker-free parallel bodies. Once a worker is present,
            // sequential segments become ParallelSeq control functions.
            "parallel" if syntax_parallel_has_worker(node) => {
                Some(ControlFunctionBoundary::ParallelSequence)
            }
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn stmt_boundary(kind: &HirStmtKind) -> Option<ControlFunctionBoundary> {
    match kind {
        HirStmtKind::FnDef { .. } => Some(ControlFunctionBoundary::Function),
        HirStmtKind::KernelDef { .. } => Some(ControlFunctionBoundary::Kernel),
        HirStmtKind::MacroDef { .. } => Some(ControlFunctionBoundary::Macro),
        HirStmtKind::NoGrad { .. } => Some(ControlFunctionBoundary::NoGrad),
        HirStmtKind::Defer { .. } => Some(ControlFunctionBoundary::Defer),
        HirStmtKind::Select { .. } => Some(ControlFunctionBoundary::Select),
        HirStmtKind::Worker { .. } => Some(ControlFunctionBoundary::Worker),
        HirStmtKind::Transaction { .. } => Some(ControlFunctionBoundary::Transaction),
        HirStmtKind::Parallel { body } if stmt_has_worker(body) => {
            Some(ControlFunctionBoundary::ParallelSequence)
        }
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

/// Mirrors MIR's worker detection: only the parallel body's block statements are
/// flattened; nested control constructs keep their own lowering semantics.
pub(crate) fn stmt_has_worker(stmt: &HirStmt) -> bool {
    match &stmt.kind {
        HirStmtKind::Worker { .. } => true,
        HirStmtKind::Block(items) => items.iter().any(stmt_has_worker),
        _ => false,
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

fn syntax_parallel_has_worker(node: &SyntaxNode) -> bool {
    node.children().into_iter().any(|element| {
        matches!(element, SyntaxElement::Node(child)
            if child.kind() == SyntaxKind::BlockStmt
                && direct_keyword(&child).as_deref() == Some("worker"))
    })
}
