//! LSP folding ranges projected from HIR during document updates.

use std::collections::{BTreeMap, HashMap};

use super::hir_tree;
use crate::common::json::JsonValue as Value;
use crate::hir::{HirExpr, HirExprKind, HirProgram, HirStmt, HirStmtKind};
use crate::lsp::server::DocumentState;

pub fn folding_range_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
    else {
        return Value::Array(Vec::new());
    };
    let Some(document) = docs.get(uri) else {
        return Value::Array(Vec::new());
    };
    Value::Array(
        document
            .tree
            .snapshot
            .folds()
            .iter()
            .map(|(start, end)| {
                let mut range = BTreeMap::new();
                range.insert("startLine".to_string(), Value::Number(*start as f64));
                range.insert("endLine".to_string(), Value::Number(*end as f64));
                Value::Object(range)
            })
            .collect(),
    )
}

#[derive(Clone, Copy)]
enum Node<'a> {
    Stmt(&'a HirStmt),
    Expr(&'a HirExpr),
}

pub(crate) fn fold_ranges(program: &HirProgram) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut stack: Vec<Node<'_>> = program.stmts.iter().rev().map(Node::Stmt).collect();
    while let Some(node) = stack.pop() {
        match node {
            Node::Stmt(stmt) => match &stmt.kind {
                HirStmtKind::Block(items) => {
                    for item in items.iter().rev() {
                        stack.push(Node::Stmt(item));
                    }
                }
                HirStmtKind::FnDef { body, .. }
                | HirStmtKind::Loop { body, .. }
                | HirStmtKind::While { body, .. }
                | HirStmtKind::MacroDef { body, .. }
                | HirStmtKind::Parallel { body } => {
                    push_fold(
                        stmt.span.span.line,
                        hir_tree::body_end_line(body),
                        &mut ranges,
                    );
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
                    let end = else_branch
                        .as_ref()
                        .map(|branch| hir_tree::body_end_line(branch))
                        .unwrap_or_else(|| hir_tree::body_end_line(then_branch));
                    push_fold(expr.span.span.line, end, &mut ranges);
                    if let Some(branch) = else_branch {
                        stack.push(Node::Stmt(branch));
                    }
                    stack.push(Node::Stmt(then_branch));
                }
                HirExprKind::Match { arms, .. } => {
                    let end = arms
                        .iter()
                        .map(|arm| hir_tree::body_end_line(&arm.body))
                        .max()
                        .unwrap_or(expr.span.span.line);
                    push_fold(expr.span.span.line, end, &mut ranges);
                    for arm in arms.iter().rev() {
                        stack.push(Node::Stmt(&arm.body));
                    }
                }
                HirExprKind::Unpack {
                    body, else_branch, ..
                } => {
                    let end = else_branch
                        .as_ref()
                        .map(|branch| hir_tree::body_end_line(branch))
                        .unwrap_or_else(|| hir_tree::body_end_line(body));
                    push_fold(expr.span.span.line, end, &mut ranges);
                    if let Some(branch) = else_branch {
                        stack.push(Node::Stmt(branch));
                    }
                    stack.push(Node::Stmt(body));
                }
                HirExprKind::Closure { body, .. } => {
                    push_fold(
                        expr.span.span.line,
                        hir_tree::body_end_line(body),
                        &mut ranges,
                    );
                    stack.push(Node::Stmt(body));
                }
                HirExprKind::Handle { body, handler, .. } => {
                    let end = hir_tree::body_end_line(body).max(handler.span.span.line);
                    push_fold(expr.span.span.line, end, &mut ranges);
                    stack.push(Node::Stmt(handler));
                    stack.push(Node::Stmt(body));
                }
                HirExprKind::Block(stmt) => stack.push(Node::Stmt(stmt)),
                _ => {}
            },
        }
    }
    ranges
}

fn push_fold(start: usize, end: usize, ranges: &mut Vec<(usize, usize)>) {
    if end > start {
        ranges.push((start, end));
    }
}
