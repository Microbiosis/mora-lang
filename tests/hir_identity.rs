//! Stage B / B1 验收：HIR 身份、溯源、卫生作用域与深层析构。

use std::collections::HashSet;

use mora::common::{Literal, Span};
use mora::hir::{
    ExpansionFrame, ExpansionTable, HirExpr, HirExprKind, HirProgram, HirSpan, HirStmt,
    HirStmtKind, MacroScopeSet, MacroScopeTable, NodeIdGen,
};

fn span(line: usize) -> HirSpan {
    HirSpan::new(Span::new(line, 0))
}

/// 展开帧的 source-aware 锚点（来源身份 + 字节区间）。
fn source_span(source: u32, start: usize, end: usize) -> mora::common::span::SourceSpan {
    mora::common::span::SourceSpan::new(mora::common::ids::SourceId::new(source), start, end)
}

#[test]
fn node_ids_are_monotonic_and_unique() {
    let mut ids = NodeIdGen::new();
    let a = ids.alloc();
    let b = ids.alloc();
    let c = ids.alloc();
    assert!(a < b && b < c, "NodeId 必须单调递增");
    assert_eq!(ids.allocated(), 3);
    let mut seen = HashSet::new();
    for id in [a, b, c] {
        assert!(seen.insert(id), "NodeId 必须唯一");
    }
}

#[test]
fn expansion_backtrace_is_outer_to_inner() {
    let mut table = ExpansionTable::default();
    let outer = table.push(ExpansionFrame {
        call_site: source_span(1, 0, 4),
        def_site: source_span(10, 0, 9),
        macro_name: "outer".to_string(),
        parent: None,
    });
    let inner = table.push(ExpansionFrame {
        call_site: source_span(2, 5, 9),
        def_site: source_span(20, 0, 7),
        macro_name: "inner".to_string(),
        parent: Some(outer),
    });
    let names: Vec<&str> = table
        .backtrace(inner)
        .iter()
        .map(|f| f.macro_name.as_str())
        .collect();
    assert_eq!(names, vec!["outer", "inner"], "回溯必须由外向内");
    assert!(table.get(inner).expect("frame").parent == Some(outer));
    assert_eq!(table.len(), 2);
}

#[test]
fn macro_scope_chains_support_hygiene_queries() {
    let mut table = MacroScopeTable::default();
    let root = table.push(None);
    let child = table.push(Some(root));
    let child_set = MacroScopeSet::from_head(child);
    assert!(table.chain_contains(child_set, child));
    assert!(
        table.chain_contains(child_set, root),
        "子作用域链必须包含外层作用域"
    );
    let other = table.push(None);
    assert!(!table.chain_contains(child_set, other), "无关作用域不可见");
    assert!(MacroScopeSet::empty().is_empty());
}

fn deep_chain(depth: usize, ids: &mut NodeIdGen) -> HirExpr {
    let mut expr = HirExpr::new(
        ids.alloc(),
        span(0),
        MacroScopeSet::empty(),
        HirExprKind::Literal(Literal::Int(0, Span::new(0, 0))),
    );
    for _ in 0..depth {
        let stmt = HirStmt::new(
            ids.alloc(),
            span(0),
            MacroScopeSet::empty(),
            HirStmtKind::Expr(expr),
        );
        expr = HirExpr::new(
            ids.alloc(),
            span(0),
            MacroScopeSet::empty(),
            HirExprKind::Block(Box::new(stmt)),
        );
    }
    expr
}

#[test]
fn deep_hir_drops_without_recursion() {
    let handle = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| {
            let mut ids = NodeIdGen::new();
            let tree = deep_chain(20_000, &mut ids);
            assert_eq!(ids.allocated(), 40_001, "每层分配 stmt + expr 两个身份");
            drop(tree);
        })
        .expect("spawn");
    handle
        .join()
        .expect("deep HIR must drop without stack overflow");
}

#[test]
fn program_container_holds_statements_and_tables() {
    let mut ids = NodeIdGen::new();
    let mut program = HirProgram::new(Vec::new());
    assert!(program.is_empty());
    program.stmts.push(HirStmt::new(
        ids.alloc(),
        span(1),
        MacroScopeSet::empty(),
        HirStmtKind::Return(None),
    ));
    program.expansions.push(ExpansionFrame {
        call_site: source_span(1, 0, 3),
        def_site: source_span(1, 4, 7),
        macro_name: "m".to_string(),
        parent: None,
    });
    program.macro_scopes.push(None);
    assert_eq!(program.len(), 1);
    assert_eq!(program.expansions.len(), 1);
    assert_eq!(program.macro_scopes.len(), 1);
}

#[test]
fn hir_span_distinguishes_macro_generated_nodes() {
    let mut table = ExpansionTable::default();
    let id = table.push(ExpansionFrame {
        call_site: source_span(3, 0, 5),
        def_site: source_span(4, 6, 11),
        macro_name: "twice".to_string(),
        parent: None,
    });
    let written = HirSpan::new(Span::new(3, 0));
    let generated = HirSpan::expanded(Span::new(4, 0), id);
    assert!(!written.is_macro_generated());
    assert!(generated.is_macro_generated());
    assert_eq!(
        generated.span,
        Span::new(4, 0),
        "展开节点 span 指向模板位置"
    );
    assert_eq!(table.backtrace(id).len(), 1);
}
