//! HIR 程序容器：语句序列 + 展开表 + 卫生作用域表。
//!
//! **不持有 `NodeIdGen`**：分配器属于编译单元，由 `parse_hir` / 宏展开等阶段显式接收。
//! 因此 `HirProgram` 无法自行铸造身份，§0.5 #5 的保证由「构造不出」承担。

use super::node::HirStmt;
use super::scope::MacroScopeTable;
use super::span::ExpansionTable;

/// 一个编译单元的 HIR 所有权树。
pub struct HirProgram {
    pub stmts: Vec<HirStmt>,
    pub expansions: ExpansionTable,
    pub macro_scopes: MacroScopeTable,
}

impl HirProgram {
    pub fn new(stmts: Vec<HirStmt>) -> Self {
        Self {
            stmts,
            expansions: ExpansionTable::default(),
            macro_scopes: MacroScopeTable::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.stmts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stmts.is_empty()
    }
}
