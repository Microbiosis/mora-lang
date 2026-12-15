//! HIR 程序容器：语句序列 + 展开表 + 卫生作用域表 + 生产诊断。
//!
//! **不持有 `NodeIdGen`**：分配器属于编译单元，由 `parse_hir` / 宏展开等阶段显式接收。
//! 因此 `HirProgram` 无法自行铸造身份，§0.5 #5 的保证由「构造不出」承担。

use std::collections::BTreeMap;

use crate::common::diagnostic::Diagnostic;

use super::node::HirStmt;
use super::scope::MacroScopeTable;
use super::span::ExpansionTable;
use super::walk::{HirChildRef, children_of_expr, children_of_stmt};
use super::where_clause::WherePredicate;

/// 一个编译单元的 HIR 所有权树。
pub struct HirProgram {
    pub stmts: Vec<HirStmt>,
    pub expansions: ExpansionTable,
    pub macro_scopes: MacroScopeTable,
    /// Internal declaration name -> public export name. Hygiene and macro closure
    /// publication may alpha-rename a declaration without changing its API name.
    pub(crate) export_aliases: BTreeMap<String, String>,
    /// Private declaration name -> source-unspellable runtime export used only by
    /// a macro definition-site closure.
    pub(crate) closure_exports: BTreeMap<String, String>,
    /// P6-3C: declaration-keyed dimension `where` guards (`fn:name`, `struct:name`, ...).
    pub(crate) where_predicates: BTreeMap<String, Vec<WherePredicate>>,
    /// P6-4: trait name -> `out` generic parameter names (declaration order).
    pub(crate) trait_out_params: BTreeMap<String, Vec<String>>,
    diagnostics: Vec<Diagnostic>,
}

impl HirProgram {
    pub fn new(stmts: Vec<HirStmt>) -> Self {
        Self {
            stmts,
            expansions: ExpansionTable::default(),
            macro_scopes: MacroScopeTable::default(),
            export_aliases: BTreeMap::new(),
            closure_exports: BTreeMap::new(),
            where_predicates: BTreeMap::new(),
            trait_out_params: BTreeMap::new(),
            diagnostics: Vec::new(),
        }
    }

    pub(crate) fn record_export_alias(
        &mut self,
        internal: impl Into<String>,
        public: impl Into<String>,
    ) {
        self.export_aliases.insert(internal.into(), public.into());
    }

    pub(crate) fn export_aliases(&self) -> &BTreeMap<String, String> {
        &self.export_aliases
    }

    pub(crate) fn closure_exports(&self) -> &BTreeMap<String, String> {
        &self.closure_exports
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
