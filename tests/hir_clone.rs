//! Stage B / B2 验收：HIR 借用遍历器与 clone_reidentified。

use std::collections::HashSet;

use mora::common::{BinaryOp, Literal, Span};
use mora::hir::{
    CloneCtx, HirChildRef, HirExpr, HirExprKind, HirSpan, HirStmt, HirStmtKind, MacroScopeSet,
    MacroScopeTable, NodeIdGen, clone_expr, walk_expr_preorder,
};

fn span() -> HirSpan {
    HirSpan::new(Span::new(0, 0))
}

fn int(ids: &mut NodeIdGen, value: i64) -> HirExpr {
    HirExpr::new(
        ids.alloc(),
        span(),
        MacroScopeSet::empty(),
        HirExprKind::Literal(Literal::Int(value, Span::new(0, 0))),
    )
}

fn block(ids: &mut NodeIdGen, kind: &str, expr: HirExpr) -> HirExpr {
    let stmt = HirStmt::new(
        ids.alloc(),
        span(),
        MacroScopeSet::empty(),
        HirStmtKind::Expr(expr),
    );
    let _ = kind;
    HirExpr::new(
        ids.alloc(),
        span(),
        MacroScopeSet::empty(),
        HirExprKind::Block(Box::new(stmt)),
    )
}

fn collect_ids(root: &HirExpr) -> HashSet<u32> {
    let mut ids = HashSet::new();
    walk_expr_preorder(root, |node| match node {
        HirChildRef::Expr(expr) => {
            ids.insert(expr.id().get());
        }
        HirChildRef::Stmt(stmt) => {
            ids.insert(stmt.id().get());
        }
    });
    ids
}

fn node_count(root: &HirExpr) -> usize {
    let mut count = 0usize;
    walk_expr_preorder(root, |_| count += 1);
    count
}

fn binary_tree(ids: &mut NodeIdGen, depth: usize) -> HirExpr {
    let mut node = int(ids, 0);
    for _ in 0..depth {
        node = HirExpr::new(
            ids.alloc(),
            span(),
            MacroScopeSet::empty(),
            HirExprKind::Binary {
                left: Box::new(node),
                op: BinaryOp::Add,
                right: Box::new(int(ids, 1)),
            },
        );
    }
    node
}

#[test]
fn clone_reidentifies_every_node() {
    let mut ids = NodeIdGen::new();
    let src = binary_tree(&mut ids, 32);
    let src_ids = collect_ids(&src);
    assert_eq!(src_ids.len(), node_count(&src));

    let mut scopes = MacroScopeTable::default();
    let mut ctx = CloneCtx::new(&mut ids, &mut scopes, None, None);
    let cloned = clone_expr(&src, &mut ctx);
    let cloned_ids = collect_ids(&cloned);

    assert_eq!(cloned_ids.len(), src_ids.len(), "克隆不得增减节点");
    assert!(
        cloned_ids.is_disjoint(&src_ids),
        "克隆必须分配全新 NodeId，不得复用模板身份"
    );
}

#[test]
fn clone_preserves_structure_and_payloads() {
    let mut ids = NodeIdGen::new();
    let src = binary_tree(&mut ids, 3);
    let mut scopes = MacroScopeTable::default();
    let mut ctx = CloneCtx::new(&mut ids, &mut scopes, None, None);
    let cloned = clone_expr(&src, &mut ctx);

    // 沿最左链逐层核对：层数、运算符、字面量都必须一致。
    let mut src_cursor = &src;
    let mut cloned_cursor = &cloned;
    for _ in 0..3 {
        match (&src_cursor.kind, &cloned_cursor.kind) {
            (
                HirExprKind::Binary {
                    op: src_op,
                    left: src_left,
                    right: src_right,
                },
                HirExprKind::Binary {
                    op: cloned_op,
                    left: cloned_left,
                    right: cloned_right,
                },
            ) => {
                assert_eq!(src_op, cloned_op);
                match (&src_right.kind, &cloned_right.kind) {
                    (HirExprKind::Literal(a), HirExprKind::Literal(b)) => assert_eq!(a, b),
                    _ => panic!("右子节点应为字面量"),
                }
                src_cursor = src_left;
                cloned_cursor = cloned_left;
            }
            _ => panic!("克隆后结构错位"),
        }
    }
    assert!(matches!(cloned_cursor.kind, HirExprKind::Literal(_)));
}

#[test]
fn clone_assigns_one_fresh_hygiene_scope() {
    let mut ids = NodeIdGen::new();
    let mut scopes = MacroScopeTable::default();
    let template_scope = scopes.push(None);

    let src = {
        let mut expr = int(&mut ids, 1);
        expr.scopes = MacroScopeSet::from_head(template_scope);
        block(&mut ids, "b", expr)
    };

    let mut ctx = CloneCtx::new(&mut ids, &mut scopes, None, Some(template_scope));
    let cloned = clone_expr(&src, &mut ctx);

    let new_scope = match cloned.scopes.head() {
        Some(scope) => scope,
        None => panic!("实例化后必须带新作用域"),
    };
    assert_ne!(new_scope, template_scope, "必须压入新作用域");
    assert_eq!(
        scopes.parent_of(new_scope),
        Some(template_scope),
        "新作用域的父必须是模板作用域"
    );
    // 子树内所有节点共享同一个实例化作用域。
    walk_expr_preorder(&cloned, |node| match node {
        HirChildRef::Expr(expr) => assert_eq!(expr.scopes.head(), Some(new_scope)),
        HirChildRef::Stmt(stmt) => assert_eq!(stmt.scopes.head(), Some(new_scope)),
    });
}

#[test]
fn clone_marks_expansion_frames() {
    use mora::hir::{ExpansionFrame, ExpansionTable};
    let mut ids = NodeIdGen::new();
    let mut scopes = MacroScopeTable::default();
    let mut expansions = ExpansionTable::default();
    let frame = expansions.push(ExpansionFrame {
        call_site: mora::common::span::SourceSpan::new(mora::common::ids::SourceId::new(1), 0, 4),
        def_site: mora::common::span::SourceSpan::new(mora::common::ids::SourceId::new(2), 5, 9),
        macro_name: "twice".to_string(),
        parent: None,
    });
    let src = binary_tree(&mut ids, 2);
    let mut ctx = CloneCtx::new(&mut ids, &mut scopes, Some(frame), None);
    let cloned = clone_expr(&src, &mut ctx);
    walk_expr_preorder(&cloned, |node| match node {
        HirChildRef::Expr(expr) => assert_eq!(expr.span.expansion, Some(frame)),
        HirChildRef::Stmt(stmt) => assert_eq!(stmt.span.expansion, Some(frame)),
    });
}

#[test]
fn clone_preserves_tuple_and_dict_child_order() {
    let mut ids = NodeIdGen::new();
    let key1 = int(&mut ids, 1);
    let value1 = int(&mut ids, 2);
    let key2 = int(&mut ids, 3);
    let value2 = int(&mut ids, 4);
    let dict = HirExpr::new(
        ids.alloc(),
        span(),
        MacroScopeSet::empty(),
        HirExprKind::Dict(vec![(key1, value1), (key2, value2)]),
    );
    let tuple = HirExpr::new(
        ids.alloc(),
        span(),
        MacroScopeSet::empty(),
        HirExprKind::Tuple(vec![dict, int(&mut ids, 5)]),
    );
    let mut scopes = MacroScopeTable::default();
    let mut ctx = CloneCtx::new(&mut ids, &mut scopes, None, None);
    let cloned = clone_expr(&tuple, &mut ctx);
    match &cloned.kind {
        HirExprKind::Tuple(items) => {
            assert_eq!(items.len(), 2);
            match &items[0].kind {
                HirExprKind::Dict(entries) => {
                    assert_eq!(entries.len(), 2, "字典条目数必须保持");
                    let expected = [1i64, 2, 3, 4];
                    let mut seen = Vec::new();
                    for (key, value) in entries {
                        match (&key.kind, &value.kind) {
                            (
                                HirExprKind::Literal(Literal::Int(k, _)),
                                HirExprKind::Literal(Literal::Int(v, _)),
                            ) => {
                                seen.push(*k);
                                seen.push(*v);
                            }
                            _ => panic!("条目应为整数字面量"),
                        }
                    }
                    assert_eq!(seen, expected, "键值顺序必须原样保留");
                }
                other => panic!("应克隆为 Dict，实得 {other:?}"),
            }
            assert!(matches!(
                items[1].kind,
                HirExprKind::Literal(Literal::Int(5, _))
            ));
        }
        other => panic!("应克隆为 Tuple，实得 {other:?}"),
    }
}

#[test]
fn deep_clone_runs_without_recursion() {
    let handle = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| {
            let mut ids = NodeIdGen::new();
            let seed = HirExpr::new(
                ids.alloc(),
                span(),
                MacroScopeSet::empty(),
                HirExprKind::Variable("x".to_string()),
            );
            let mut node = block(&mut ids, "seed", seed);
            for _ in 0..20_000 {
                node = block(&mut ids, "wrap", node);
            }
            let mut scopes = MacroScopeTable::default();
            let mut ctx = CloneCtx::new(&mut ids, &mut scopes, None, None);
            let cloned = clone_expr(&node, &mut ctx);
            assert_eq!(node_count(&cloned), node_count(&node));
        })
        .expect("spawn");
    handle
        .join()
        .expect("deep clone must not overflow the stack");
}
