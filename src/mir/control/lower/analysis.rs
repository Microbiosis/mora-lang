//! Pure HIR identifier and handler-argument scan helpers used by lowering.

use crate::hir::{
    HirCallee, HirChildRef, HirExpr, HirExprKind, HirStmt, HirStmtKind, children_of_expr,
    children_of_stmt,
};

use super::state::ChildBody;

/// 判断函数体中是否出现 target 标识符。
///
/// 不跨越遮蔽 target 的形参/闭包/嵌套 handler 边界。
pub(super) fn uses_identifier(body: &ChildBody<'_>, target: &str) -> bool {
    match body {
        ChildBody::Stmt(stmt) => uses_identifier_stmt(stmt, target),
        ChildBody::Expr(expr) => uses_identifier_expr(expr, target),
    }
}

fn uses_identifier_stmt(stmt: &HirStmt, target: &str) -> bool {
    match &stmt.kind {
        HirStmtKind::FnDef { params, body, .. } => {
            if params.iter().any(|p| p.name == target) {
                false
            } else {
                uses_identifier_stmt(body, target)
            }
        }
        HirStmtKind::Loop {
            var,
            iterable,
            body,
            ..
        } => {
            uses_identifier_expr(iterable, target)
                || (var != target && uses_identifier_stmt(body, target))
        }
        HirStmtKind::MacroDef { params, body, .. } => {
            if params.iter().any(|p| p == target) {
                false
            } else {
                uses_identifier_stmt(body, target)
            }
        }
        HirStmtKind::Assign { target: t, value } => {
            t.root_name() == target || uses_identifier_expr(value, target)
        }
        _ => {
            let mut children = Vec::new();
            children_of_stmt(stmt, &mut children);
            children_any(children, target)
        }
    }
}

fn uses_identifier_expr(expr: &HirExpr, target: &str) -> bool {
    match &expr.kind {
        HirExprKind::Variable(name) => name == target,
        HirExprKind::Call {
            callee,
            args,
            named_args,
        } => {
            let hit = match callee {
                HirCallee::Name(n) | HirCallee::GenericName { name: n, .. } | HirCallee::Var(n) => {
                    n == target
                }
                HirCallee::Method(obj, _) => obj == target,
                HirCallee::Evaluated(e) => uses_identifier_expr(e, target),
                HirCallee::Builtin(_) => false,
            };
            hit || args.iter().any(|a| uses_identifier_expr(a, target))
                || named_args
                    .iter()
                    .any(|(_, a)| uses_identifier_expr(a, target))
        }
        HirExprKind::Closure { params, body, .. } => {
            if params.iter().any(|p| p.name == target) {
                false
            } else {
                uses_identifier_stmt(body, target)
            }
        }
        HirExprKind::Handle {
            k_param,
            body,
            handler,
            ..
        } => {
            uses_identifier_stmt(body, target)
                || (k_param != target && uses_identifier_stmt(handler, target))
        }
        _ => {
            let mut children = Vec::new();
            children_of_expr(expr, &mut children);
            children_any(children, target)
        }
    }
}

fn children_any(children: Vec<HirChildRef<'_>>, target: &str) -> bool {
    children.into_iter().any(|child| match child {
        HirChildRef::Expr(expr) => uses_identifier_expr(expr, target),
        HirChildRef::Stmt(stmt) => uses_identifier_stmt(stmt, target),
    })
}

/// 返回 handler 体中引用的最大 __arg<N> 的 N + 1（handler 形参个数探测）。
pub(super) fn scan_max_handler_arg(body: &HirStmt) -> usize {
    let mut max_plus_one = 0usize;
    scan_handler_args_stmt(body, &mut max_plus_one);
    max_plus_one
}

fn scan_handler_args_stmt(stmt: &HirStmt, max_p1: &mut usize) {
    match &stmt.kind {
        HirStmtKind::Assign { target, value } => {
            record_handler_arg(target.root_name(), max_p1);
            scan_handler_args_expr(value, max_p1);
        }
        HirStmtKind::FnDef { .. } | HirStmtKind::MacroDef { .. } => {}
        _ => {
            let mut children = Vec::new();
            children_of_stmt(stmt, &mut children);
            for child in children {
                match child {
                    HirChildRef::Expr(expr) => scan_handler_args_expr(expr, max_p1),
                    HirChildRef::Stmt(stmt) => scan_handler_args_stmt(stmt, max_p1),
                }
            }
        }
    }
}

fn scan_handler_args_expr(expr: &HirExpr, max_p1: &mut usize) {
    match &expr.kind {
        HirExprKind::Variable(name) => record_handler_arg(name, max_p1),
        HirExprKind::Closure { .. } | HirExprKind::Handle { .. } => {}
        _ => {
            let mut children = Vec::new();
            children_of_expr(expr, &mut children);
            for child in children {
                match child {
                    HirChildRef::Expr(expr) => scan_handler_args_expr(expr, max_p1),
                    HirChildRef::Stmt(stmt) => scan_handler_args_stmt(stmt, max_p1),
                }
            }
        }
    }
}

fn record_handler_arg(name: &str, max_p1: &mut usize) {
    if let Some(suffix) = name.strip_prefix("__arg")
        && let Ok(idx) = suffix.parse::<usize>()
    {
        *max_p1 = (*max_p1).max(idx + 1);
    }
}
