//! 借用遍历器：显式栈、无递归、与 `Drop` 的 `take_children` 结构对称。
//!
//! 这里是「结构边」的**唯一权威描述**之一（另一半是 `node.rs` 的 `take_children`）：
//! 两者必须对同一变体给出同一子节点顺序，否则克隆出的树会静默错位。
//! `pub fn children_of_expr` 与 `node.rs` 的一致性由 `tests/hir_clone.rs` 的结构断言守卫。

use super::id::NodeIdRef;
use super::node::{
    HirCallee, HirExpr, HirExprKind, HirPlace, HirSelectArm, HirSliceAxis, HirSpawnTarget, HirStmt,
    HirStmtKind,
};
use super::span::HirSpan;

/// 借用形态的子节点。
#[derive(Debug, Clone, Copy)]
pub enum HirChildRef<'a> {
    Expr(&'a HirExpr),
    Stmt(&'a HirStmt),
}

impl<'a> HirChildRef<'a> {
    pub fn id(self) -> NodeIdRef {
        match self {
            Self::Expr(expr) => expr.id(),
            Self::Stmt(stmt) => stmt.id(),
        }
    }

    pub fn span(self) -> HirSpan {
        match self {
            Self::Expr(expr) => expr.span,
            Self::Stmt(stmt) => stmt.span,
        }
    }
}

/// 按 `node.rs` 中 `take_children` 的同一顺序收集表达式的子节点。
pub fn children_of_expr<'a>(expr: &'a HirExpr, out: &mut Vec<HirChildRef<'a>>) {
    match &expr.kind {
        HirExprKind::Binary { left, right, .. }
        | HirExprKind::Or { left, right }
        | HirExprKind::And { left, right }
        | HirExprKind::Pipe { left, right } => {
            out.push(HirChildRef::Expr(left));
            out.push(HirChildRef::Expr(right));
        }
        HirExprKind::Call {
            callee,
            args,
            named_args,
        } => {
            if let HirCallee::Evaluated(e) = callee {
                out.push(HirChildRef::Expr(e));
            }
            out.extend(args.iter().map(HirChildRef::Expr));
            out.extend(named_args.iter().map(|(_, e)| HirChildRef::Expr(e)));
        }
        HirExprKind::MethodCall {
            receiver,
            args,
            named_args,
            ..
        } => {
            out.push(HirChildRef::Expr(receiver));
            out.extend(args.iter().map(HirChildRef::Expr));
            out.extend(named_args.iter().map(|(_, e)| HirChildRef::Expr(e)));
        }
        HirExprKind::Closure { params, body, .. } => {
            for param in params {
                if let Some(default) = &param.default {
                    out.push(HirChildRef::Expr(default));
                }
            }
            out.push(HirChildRef::Stmt(body));
        }
        HirExprKind::Match { scrutinee, arms } => {
            out.push(HirChildRef::Expr(scrutinee));
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    out.push(HirChildRef::Expr(guard));
                }
                out.push(HirChildRef::Stmt(&arm.body));
            }
        }
        HirExprKind::Unpack {
            bindings,
            body,
            else_branch,
        } => {
            for binding in bindings {
                out.push(HirChildRef::Expr(&binding.scrutinee));
            }
            out.push(HirChildRef::Stmt(body));
            if let Some(b) = else_branch {
                out.push(HirChildRef::Stmt(b));
            }
        }
        HirExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            out.push(HirChildRef::Expr(cond));
            out.push(HirChildRef::Stmt(then_branch));
            if let Some(b) = else_branch {
                out.push(HirChildRef::Stmt(b));
            }
        }
        HirExprKind::List(items) | HirExprKind::Tuple(items) => {
            out.extend(items.iter().map(HirChildRef::Expr));
        }
        HirExprKind::Index { object, index } => {
            out.push(HirChildRef::Expr(object));
            out.push(HirChildRef::Expr(index));
        }
        HirExprKind::Field { object, .. } => out.push(HirChildRef::Expr(object)),
        HirExprKind::Dict(entries) => {
            for (key, value) in entries {
                out.push(HirChildRef::Expr(key));
                out.push(HirChildRef::Expr(value));
            }
        }
        HirExprKind::DynTrait { expr, .. }
        | HirExprKind::NumericCast { expr, .. }
        | HirExprKind::Try { expr } => {
            out.push(HirChildRef::Expr(expr));
        }
        HirExprKind::TensorSlice { target, axes } => {
            out.push(HirChildRef::Expr(target));
            for axis in axes {
                match axis {
                    HirSliceAxis::Index(e) => out.push(HirChildRef::Expr(e)),
                    HirSliceAxis::Range { start, stop, step } => {
                        for e in [start, stop, step].into_iter().flatten() {
                            out.push(HirChildRef::Expr(e));
                        }
                    }
                    HirSliceAxis::Ellipsis | HirSliceAxis::NewAxis => {}
                }
            }
        }
        HirExprKind::Perform { args, .. } => {
            out.extend(args.iter().map(HirChildRef::Expr));
        }
        HirExprKind::Handle { body, handler, .. } => {
            out.push(HirChildRef::Stmt(body));
            out.push(HirChildRef::Stmt(handler));
        }
        HirExprKind::Quasiquote { segments } => {
            out.extend(segments.iter().map(HirChildRef::Expr));
        }
        HirExprKind::Spawn { target } => match target {
            HirSpawnTarget::Call {
                callee,
                args,
                named_args,
            } => {
                if let HirCallee::Evaluated(e) = callee {
                    out.push(HirChildRef::Expr(e));
                }
                out.extend(args.iter().map(HirChildRef::Expr));
                out.extend(named_args.iter().map(|(_, e)| HirChildRef::Expr(e)));
            }
            HirSpawnTarget::MethodCall {
                receiver,
                args,
                named_args,
                ..
            } => {
                out.push(HirChildRef::Expr(receiver));
                out.extend(args.iter().map(HirChildRef::Expr));
                out.extend(named_args.iter().map(|(_, e)| HirChildRef::Expr(e)));
            }
            HirSpawnTarget::Expr(e) => out.push(HirChildRef::Expr(e)),
        },
        HirExprKind::Block(stmt) => out.push(HirChildRef::Stmt(stmt)),
        HirExprKind::Literal(_) | HirExprKind::Variable(_) => {}
    }
}

/// 按 `node.rs` 中 `take_children` 的同一顺序收集语句的子节点。
pub fn children_of_stmt<'a>(stmt: &'a HirStmt, out: &mut Vec<HirChildRef<'a>>) {
    match &stmt.kind {
        HirStmtKind::Block(stmts) => out.extend(stmts.iter().map(HirChildRef::Stmt)),
        HirStmtKind::Let {
            mutable: _,
            value,
            init_body,
            ..
        } => {
            if let Some(v) = value {
                out.push(HirChildRef::Expr(v));
            }
            if let Some(b) = init_body {
                out.push(HirChildRef::Stmt(b));
            }
        }
        HirStmtKind::Assign { target, value } => {
            children_of_place(target, out);
            out.push(HirChildRef::Expr(value));
        }
        HirStmtKind::FnDef { params, body, .. } => {
            for param in params {
                if let Some(default) = &param.default {
                    out.push(HirChildRef::Expr(default));
                }
            }
            out.push(HirChildRef::Stmt(body));
        }
        HirStmtKind::Loop { iterable, body, .. } => {
            out.push(HirChildRef::Expr(iterable));
            out.push(HirChildRef::Stmt(body));
        }
        HirStmtKind::While { cond, body, .. } => {
            out.push(HirChildRef::Expr(cond));
            out.push(HirChildRef::Stmt(body));
        }
        HirStmtKind::Return(value) => {
            if let Some(v) = value {
                out.push(HirChildRef::Expr(v));
            }
        }
        HirStmtKind::StructDef { fields, .. } => {
            for field in fields {
                if let Some(default) = &field.default {
                    out.push(HirChildRef::Expr(default));
                }
            }
        }
        HirStmtKind::TraitDef { methods, .. } => {
            for method in methods {
                for param in &method.params {
                    if let Some(default) = &param.default {
                        out.push(HirChildRef::Expr(default));
                    }
                }
                if let Some(body) = &method.default_body {
                    out.push(HirChildRef::Stmt(body));
                }
            }
        }
        HirStmtKind::ImplDef { methods, .. } => {
            for method in methods {
                for param in &method.params {
                    if let Some(default) = &param.default {
                        out.push(HirChildRef::Expr(default));
                    }
                }
                out.push(HirChildRef::Stmt(&method.body));
            }
        }
        HirStmtKind::KernelDef { body, .. } => {
            out.extend(body.iter().map(HirChildRef::Stmt));
        }
        HirStmtKind::NoGrad { body }
        | HirStmtKind::Defer { body }
        | HirStmtKind::MacroDef { body, .. }
        | HirStmtKind::Parallel { body }
        | HirStmtKind::Worker { body, .. } => out.push(HirChildRef::Stmt(body)),
        HirStmtKind::Public { decl, .. } => out.push(HirChildRef::Stmt(decl)),
        HirStmtKind::Transaction { body, compensation } => {
            out.push(HirChildRef::Stmt(body));
            out.push(HirChildRef::Stmt(compensation));
        }
        HirStmtKind::Eval { given, expects, .. } => {
            out.push(HirChildRef::Expr(given));
            out.extend(expects.iter().map(HirChildRef::Expr));
        }
        HirStmtKind::Aggregate { value, .. } => out.push(HirChildRef::Expr(value)),
        HirStmtKind::Select { arms } => {
            for arm in arms {
                match arm {
                    HirSelectArm::Recv { channel, body, .. } => {
                        out.push(HirChildRef::Expr(channel));
                        out.push(HirChildRef::Stmt(body));
                    }
                    HirSelectArm::Send {
                        channel,
                        value,
                        body,
                    } => {
                        out.push(HirChildRef::Expr(channel));
                        out.push(HirChildRef::Expr(value));
                        out.push(HirChildRef::Stmt(body));
                    }
                    HirSelectArm::Timeout { ms, body } => {
                        out.push(HirChildRef::Expr(ms));
                        out.push(HirChildRef::Stmt(body));
                    }
                    HirSelectArm::Default { body } => out.push(HirChildRef::Stmt(body)),
                }
            }
        }
        HirStmtKind::Expr(expr) => out.push(HirChildRef::Expr(expr)),
        HirStmtKind::Break { .. }
        | HirStmtKind::Continue { .. }
        | HirStmtKind::TypeAlias { .. }
        | HirStmtKind::EnumDef { .. }
        | HirStmtKind::Module(_)
        | HirStmtKind::Use(_)
        | HirStmtKind::EffectSig { .. }
        | HirStmtKind::Commit
        | HirStmtKind::Rollback => {}
    }
}

/// 先序迭代遍历整棵表达式子树（显式栈，无递归）。
fn children_of_place<'a>(place: &'a HirPlace, out: &mut Vec<HirChildRef<'a>>) {
    match place {
        HirPlace::Local(_) => {}
        HirPlace::Field { object, .. } => children_of_place(object, out),
        HirPlace::Index { object, index } => {
            children_of_place(object, out);
            out.push(HirChildRef::Expr(index));
        }
    }
}

pub fn walk_expr_preorder(root: &HirExpr, mut visit: impl FnMut(HirChildRef<'_>)) {
    let mut stack: Vec<HirChildRef<'_>> = vec![HirChildRef::Expr(root)];
    let mut buf = Vec::new();
    while let Some(node) = stack.pop() {
        visit(node);
        buf.clear();
        match node {
            HirChildRef::Expr(expr) => children_of_expr(expr, &mut buf),
            HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut buf),
        }
        stack.extend(buf.drain(..).rev());
    }
}
