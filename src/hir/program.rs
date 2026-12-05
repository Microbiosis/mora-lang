//! HIR 程序容器：语句序列 + 展开表 + 卫生作用域表 + 生产诊断。
//!
//! **不持有 `NodeIdGen`**：分配器属于编译单元，由 `parse_hir` / 宏展开等阶段显式接收。
//! 因此 `HirProgram` 无法自行铸造身份，§0.5 #5 的保证由「构造不出」承担。

use crate::common::diagnostic::Diagnostic;

use super::node::HirStmt;
use super::scope::MacroScopeTable;
use super::span::ExpansionTable;
use super::walk::{HirChildRef, children_of_expr, children_of_stmt};

/// 一个编译单元的 HIR 所有权树。
pub struct HirProgram {
    pub stmts: Vec<HirStmt>,
    pub expansions: ExpansionTable,
    pub macro_scopes: MacroScopeTable,
    diagnostics: Vec<Diagnostic>,
}

impl HirProgram {
    pub fn new(stmts: Vec<HirStmt>) -> Self {
        Self {
            stmts,
            expansions: ExpansionTable::default(),
            macro_scopes: MacroScopeTable::default(),
            diagnostics: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.stmts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stmts.is_empty()
    }

    /// 生产入口必须清零的诊断；LSP 可读取它们并保留部分分析结果。
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn has_diagnostics(&self) -> bool {
        !self.diagnostics.is_empty()
    }

    pub(crate) fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    /// 先序遍历整棵程序（显式栈，无递归）。
    pub fn walk(&self) -> impl Iterator<Item = HirChildRef<'_>> {
        let mut stack: Vec<HirChildRef<'_>> =
            self.stmts.iter().rev().map(HirChildRef::Stmt).collect();
        let mut children = Vec::new();
        std::iter::from_fn(move || {
            let node = stack.pop()?;
            children.clear();
            match node {
                HirChildRef::Expr(expr) => children_of_expr(expr, &mut children),
                HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut children),
            }
            stack.extend(children.drain(..).rev());
            Some(node)
        })
    }
}
