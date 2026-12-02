//! LSP foldingRange provider —— 基于缓存 HIR 给出可折叠区间。
//!
//! 覆盖面：if / match / fn / 闭包 / 循环（for）/ while / macro / parallel / handle 等带
//! body 的构造。结束行取体内最后一层语句所在的行（嵌套块展开），而不是 body 自身的
//! span —— 后者对外层构造没有信息量。请求期只读 CachedDocumentTree。
//!
//! 坐标不变式：HIR span 的 line 与 LSP 的 startLine / endLine 同为 0 基，直接透传。

use std::collections::HashMap;

use super::hir_tree;
use crate::flow::json::JsonValue as Value;
use crate::hir::{HirExpr, HirExprKind, HirStmt, HirStmtKind};
use crate::lsp::server::DocumentState;

pub fn folding_range_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let uri = match params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(|u| u.as_str())
    {
        Some(s) => s,
        None => return Value::Array(vec![]),
    };
    let Some(doc) = docs.get(uri) else {
        return Value::Array(vec![]);
    };

    let mut ranges: Vec<Value> = Vec::new();
    collect_folds(&doc.tree.hir, &mut ranges);
    Value::Array(ranges)
}

/// 折叠遍历节点：语句与表达式。
#[derive(Clone, Copy)]
enum Node<'a> {
    Stmt(&'a HirStmt),
    Expr(&'a HirExpr),
}

fn start_of_stmt(stmt: &HirStmt) -> usize {
    stmt.span.span.line
}

fn start_of_expr(expr: &HirExpr) -> usize {
    expr.span.span.line
}

fn collect_folds(program: &crate::hir::HirProgram, out: &mut Vec<Value>) {
    let mut stack: Vec<Node<'_>> = program.stmts.iter().rev().map(Node::Stmt).collect();
    while let Some(node) = stack.pop() {
        match node {
            Node::Stmt(stmt) => match &stmt.kind {
                HirStmtKind::Block(items) => {
                    for item in items.iter().rev() {
                        stack.push(Node::Stmt(item));
                    }
                }
                HirStmtKind::FnDef { body, .. } => {
                    let start = start_of_stmt(stmt);
                    let end = hir_tree::body_end_line(body);
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    stack.push(Node::Stmt(body));
                }
                HirStmtKind::Loop { body, .. } | HirStmtKind::While { body, .. } => {
                    let start = start_of_stmt(stmt);
                    let end = hir_tree::body_end_line(body);
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    stack.push(Node::Stmt(body));
                }
                HirStmtKind::MacroDef { body, .. } | HirStmtKind::Parallel { body } => {
                    let start = start_of_stmt(stmt);
                    let end = hir_tree::body_end_line(body);
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    stack.push(Node::Stmt(body));
                }
                HirStmtKind::Expr(expr) => stack.push(Node::Expr(expr)),
                _ => {}
            },
            Node::Expr(expr) => match &expr.kind {
                HirExprKind::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    let start = start_of_expr(expr);
                    let end = else_branch
                        .as_ref()
                        .map(|e| hir_tree::body_end_line(e))
                        .unwrap_or_else(|| hir_tree::body_end_line(then_branch));
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    if let Some(e) = else_branch {
                        stack.push(Node::Stmt(e));
                    }
                    stack.push(Node::Stmt(then_branch));
                }
                HirExprKind::Match { arms, .. } => {
                    let start = start_of_expr(expr);
                    let end = arms
                        .iter()
                        .map(|arm| hir_tree::body_end_line(&arm.body))
                        .max()
                        .unwrap_or(start);
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    for arm in arms.iter().rev() {
                        stack.push(Node::Stmt(&arm.body));
                    }
                }
                HirExprKind::Unpack {
                    body, else_branch, ..
                } => {
                    let start = start_of_expr(expr);
                    let end = else_branch
                        .as_ref()
                        .map(|e| hir_tree::body_end_line(e))
                        .unwrap_or_else(|| hir_tree::body_end_line(body));
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    if let Some(e) = else_branch {
                        stack.push(Node::Stmt(e));
                    }
                    stack.push(Node::Stmt(body));
                }
                HirExprKind::Closure { body, .. } => {
                    let start = start_of_expr(expr);
                    let end = hir_tree::body_end_line(body);
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    stack.push(Node::Stmt(body));
                }
                HirExprKind::Handle { body, handler, .. } => {
                    let start = start_of_expr(expr);
                    let end = hir_tree::body_end_line(body).max(start_of_stmt(handler));
                    if end > start {
                        out.push(make_range(start, end));
                    }
                    stack.push(Node::Stmt(handler));
                    stack.push(Node::Stmt(body));
                }
                HirExprKind::Block(stmt) => stack.push(Node::Stmt(stmt)),
                _ => {}
            },
        }
    }
}

fn make_range(start_line: usize, end_line: usize) -> Value {
    let mut m = std::collections::BTreeMap::new();
    m.insert("startLine".to_string(), Value::Number(start_line as f64));
    m.insert("endLine".to_string(), Value::Number(end_line as f64));
    Value::Object(m)
}
