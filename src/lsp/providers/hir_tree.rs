//! HIR 上的 LSP 侧投影：定义 / 引用 / 符号分类 / 折叠范围 / 内建类型。
//!
//! 全部遍历使用显式栈（O(1) OS 栈深度），与 hir::walk 的子节点顺序一致。
//! 请求期只读 CachedDocumentTree::hir，不重新解析。

use crate::common::Span;
use crate::common::types::Type;
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{HirExpr, HirExprKind, HirProgram, HirStmt, HirStmtKind};

/// 遍历节点：语句与表达式两类引用。
#[derive(Clone, Copy)]
enum Node<'a> {
    Stmt(&'a HirStmt),
    Expr(&'a HirExpr),
}

/// 先序遍历整棵程序：语句回调在表达式回调之前，子节点按 HIR 声明顺序。
pub fn walk_program<FS, FE>(program: &HirProgram, mut on_stmt: FS, mut on_expr: FE)
where
    FS: FnMut(&HirStmt),
    FE: FnMut(&HirExpr),
{
    let mut stack: Vec<Node<'_>> = program.stmts.iter().rev().map(Node::Stmt).collect();
    let mut buf: Vec<HirChildRef<'_>> = Vec::new();
    while let Some(node) = stack.pop() {
        buf.clear();
        match node {
            Node::Stmt(stmt) => {
                on_stmt(stmt);
                children_of_stmt(stmt, &mut buf);
            }
            Node::Expr(expr) => {
                on_expr(expr);
                children_of_expr(expr, &mut buf);
            }
        }
        for child in buf.drain(..).rev() {
            stack.push(match child {
                HirChildRef::Stmt(stmt) => Node::Stmt(stmt),
                HirChildRef::Expr(expr) => Node::Expr(expr),
            });
        }
    }
}

/// 收集 let / fn 声明：`(名字, 声明语句 span)`，按先序出现顺序。
pub fn collect_definitions(program: &HirProgram) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    walk_program(
        program,
        |stmt| match &stmt.kind {
            HirStmtKind::Let { name, .. } | HirStmtKind::FnDef { name, .. } => {
                out.push((name.clone(), stmt.span.span));
            }
            _ => {}
        },
        |_| {},
    );
    out
}

/// 收集 `name` 的全部读点 span（`Variable` 表达式），按先序出现顺序。
pub fn collect_references(program: &HirProgram, name: &str) -> Vec<Span> {
    let mut out = Vec::new();
    walk_program(
        program,
        |_| {},
        |expr| {
            if let HirExprKind::Variable(found) = &expr.kind
                && found == name
            {
                out.push(expr.span.span);
            }
        },
    );
    out
}

/// 光标符号类别：fn / let / builtin / module / variable。
pub fn classify_symbol_kind(program: &HirProgram, ident: &str) -> &'static str {
    let mut is_fn = false;
    let mut is_let = false;
    walk_program(
        program,
        |stmt| match &stmt.kind {
            HirStmtKind::FnDef { name, .. } if name == ident => is_fn = true,
            HirStmtKind::Let { name, .. } if name == ident => is_let = true,
            _ => {}
        },
        |_| {},
    );
    if is_fn {
        "fn"
    } else if is_let {
        "let"
    } else if crate::runtime::builtins::RUNTIME_BUILTIN_NAMES.contains(&ident) {
        "builtin"
    } else if ident == "random" || crate::flow::is_builtin_object(ident) {
        "module"
    } else {
        "variable"
    }
}

/// 一个语句体（块）最后一层语句所在的行；非块就是它自己的 span 行。
///
/// 只沿块结构下降（嵌套块展开），不进入表达式内部 —— 与旧 witness 路径的
/// body_end_line 同口径：折叠范围结束在体内最后一条语句，而非最深子表达式。
pub fn body_end_line(root: &HirStmt) -> usize {
    let mut best = root.span.span.line;
    let mut stack: Vec<&HirStmt> = vec![root];
    while let Some(stmt) = stack.pop() {
        match &stmt.kind {
            HirStmtKind::Block(items) => {
                if items.is_empty() {
                    best = best.max(stmt.span.span.line);
                } else {
                    stack.extend(items.iter());
                }
            }
            _ => best = best.max(stmt.span.span.line),
        }
    }
    best
}

/// 内建函数 / 模块对象的静态类型（LSP 悬停与补全的 detail 用）。
///
/// 数据来自 typeck::methods 的签名表，不再有第二份名字表。
pub fn builtin_or_module_type(name: &str) -> Option<Type> {
    if name == "random" {
        return Some(Type::RandomModule);
    }
    if crate::flow::is_builtin_object(name) {
        return Some(Type::BuiltinModule(name.to_string()));
    }
    let mut fresh = 0u32;
    let spec = crate::typeck::methods::builtin_call_spec(name, || {
        fresh += 1;
        Type::TypeVar(crate::common::types::TypeVarId::Meta(fresh))
    })?;
    if spec.variadic {
        return Some(Type::Arrow(
            Box::new(Type::Any),
            Box::new(spec.return_type),
            crate::common::types::EffectRow::Empty,
        ));
    }
    Some(Type::curried_arrow(
        &spec.params,
        spec.return_type,
        &crate::common::types::EffectRow::Empty,
    ))
}
