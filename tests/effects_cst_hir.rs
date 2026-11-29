//! spawn / perform / handle 的 CST 与 HIR 表示回归守卫。
//!
//! 修复前的事实（三类结构性错位，都不产生 ErrorNode，见 C2 判据的盲区）：
//! - `let w1 = spawn fn() ... end` 被拆成 `Variable("spawn")` + 兄弟 `ClosureExpr` 语句；
//! - `perform Eff(1)` 在 CST 没有构造点，被拆成 `Variable("perform")` + 兄弟调用表达式；
//! - `handle` 用的是 `handle <header> ... end` 旧形状，与 `handle Eff { body } { handler }` 不符。
//!
//! 本文件从 CST 与 HIR 两层固定修复后的形状，并覆盖 spawn 目标的三态映射。

use std::sync::Arc;

use mora::common::Literal;
use mora::hir::{
    HirCallee, HirExpr, HirExprKind, HirProgram, HirSpawnTarget, HirStmt, HirStmtKind, NodeIdGen,
    parse_hir,
};
use mora::syntax::red::{SyntaxElement, SyntaxNode};
use mora::syntax::{SyntaxKind, parse};

/// 全部指定种类的节点（先序，显式栈）。
fn nodes_of_kind(root: &Arc<SyntaxNode>, kind: SyntaxKind) -> Vec<Arc<SyntaxNode>> {
    let mut out = Vec::new();
    let mut stack: Vec<Arc<SyntaxNode>> = vec![Arc::clone(root)];
    while let Some(node) = stack.pop() {
        if node.kind() == kind {
            out.push(Arc::clone(&node));
        }
        for element in node.children() {
            if let SyntaxElement::Node(child) = element {
                stack.push(child);
            }
        }
    }
    out
}

fn child_of_kind(node: &Arc<SyntaxNode>, kind: SyntaxKind) -> Option<Arc<SyntaxNode>> {
    node.children()
        .into_iter()
        .find_map(|element| match element {
            SyntaxElement::Node(child) if child.kind() == kind => Some(child),
            _ => None,
        })
}

fn child_kinds(node: &Arc<SyntaxNode>) -> Vec<SyntaxKind> {
    node.children()
        .into_iter()
        .filter_map(|element| match element {
            SyntaxElement::Node(child) => Some(child.kind()),
            SyntaxElement::Token(_) => None,
        })
        .collect()
}

fn significant_tokens(node: &Arc<SyntaxNode>) -> Vec<String> {
    node.descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect()
}

fn let_value(program: &HirProgram, index: usize) -> &HirExpr {
    match &program.stmts[index].kind {
        HirStmtKind::Let {
            value: Some(expr), ..
        } => expr,
        other => panic!("第 {index} 条语句不是带值的 let: {other:?}"),
    }
}

fn last_expr_of_block(block: &HirStmt) -> &HirExpr {
    let HirStmtKind::Block(stmts) = &block.kind else {
        panic!("handle 的 body/handler 在 HIR 里必须是块: {:?}", block.kind);
    };
    let last = stmts.last().expect("块不能为空");
    match &last.kind {
        HirStmtKind::Expr(expr) => expr,
        other => panic!("块的最后一条语句不是表达式: {other:?}"),
    }
}

fn lower(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    let (program, errors) = parse_hir(source, &mut ids);
    assert!(errors.is_empty(), "HIR 翻译必须成功: {errors:?}");
    program
}

#[test]
fn spawn_in_expression_position_is_a_spawn_expr() {
    let source = "let w1 = spawn fn()\n  print(1)\nend\n";
    let root = parse(source);
    assert_eq!(root.to_text(), source, "CST 必须无损");

    let lets = nodes_of_kind(&root, SyntaxKind::LetStmt);
    assert_eq!(lets.len(), 1, "程序只有一条 let");
    let value_expr = child_of_kind(&lets[0], SyntaxKind::Expr).expect("let 的值必须有 Expr 节点");
    let spawn = child_of_kind(&value_expr, SyntaxKind::SpawnExpr).unwrap_or_else(|| {
        panic!(
            "let 的值必须是 SpawnExpr；实际子节点: {:?}",
            child_kinds(&value_expr)
        )
    });
    assert_eq!(significant_tokens(&spawn)[0], "spawn");
    assert_eq!(
        nodes_of_kind(&spawn, SyntaxKind::ClosureExpr).len(),
        1,
        "SpawnExpr 内部必须包住目标闭包"
    );
    assert!(
        !child_kinds(&root).contains(&SyntaxKind::ClosureExpr),
        "spawn 的目标不能成为 let 的兄弟语句；顶层子节点: {:?}",
        child_kinds(&root)
    );

    let program = lower(source);
    let value = let_value(&program, 0);
    let HirExprKind::Spawn { target } = &value.kind else {
        panic!("let 值在 HIR 里必须是 Spawn: {:?}", value.kind);
    };
    let HirSpawnTarget::Expr(target) = target else {
        panic!("spawn fn() ... end 的目标必须是 Expr 形态");
    };
    assert!(
        matches!(&target.kind, HirExprKind::Closure { .. }),
        "spawn 目标是闭包: {:?}",
        target.kind
    );
}

#[test]
fn perform_has_a_dedicated_cst_node_and_hir_variant() {
    let source = "let r = perform Eff(1)\n";
    let root = parse(source);
    let lets = nodes_of_kind(&root, SyntaxKind::LetStmt);
    let value_expr = child_of_kind(&lets[0], SyntaxKind::Expr).expect("let 的值必须有 Expr 节点");
    let perform = child_of_kind(&value_expr, SyntaxKind::PerformExpr).unwrap_or_else(|| {
        panic!(
            "let 的值必须是 PerformExpr；实际子节点: {:?}",
            child_kinds(&value_expr)
        )
    });
    assert_eq!(
        significant_tokens(&perform),
        vec!["perform", "Eff", "(", "1", ")"],
        "perform 必须保留 effect 名与实参表"
    );

    let program = lower(source);
    let value = let_value(&program, 0);
    let HirExprKind::Perform { effect, args } = &value.kind else {
        panic!("let 值在 HIR 里必须是 Perform: {:?}", value.kind);
    };
    assert_eq!(effect, "Eff");
    assert_eq!(args.len(), 1);
    match &args[0].kind {
        HirExprKind::Literal(Literal::Int(value, _)) => assert_eq!(*value, 1),
        other => panic!("perform 的实参应是整数字面量: {other:?}"),
    }
}

#[test]
fn handle_has_body_and_handler_blocks_in_both_layers() {
    let source = "let r = handle Eff {\n  perform Eff(1)\n} {\n  42\n}\n";
    let root = parse(source);
    let lets = nodes_of_kind(&root, SyntaxKind::LetStmt);
    let value_expr = child_of_kind(&lets[0], SyntaxKind::Expr).expect("let 的值必须有 Expr 节点");
    let handle = child_of_kind(&value_expr, SyntaxKind::HandleExpr).unwrap_or_else(|| {
        panic!(
            "let 的值必须是 HandleExpr；实际子节点: {:?}",
            child_kinds(&value_expr)
        )
    });
    let body = child_of_kind(&handle, SyntaxKind::HandleBody)
        .expect("HandleExpr 必须有 HandleBody 子节点");
    let handler = child_of_kind(&handle, SyntaxKind::HandleHandler)
        .expect("HandleExpr 必须有 HandleHandler 子节点");
    assert_eq!(
        nodes_of_kind(&body, SyntaxKind::PerformExpr).len(),
        1,
        "body 里的 perform 必须结构化"
    );
    assert!(
        nodes_of_kind(&handler, SyntaxKind::PerformExpr).is_empty(),
        "handler 里不应出现 perform"
    );

    let program = lower(source);
    let value = let_value(&program, 0);
    let HirExprKind::Handle {
        effect,
        body,
        handler,
        k_param,
    } = &value.kind
    else {
        panic!("let 值在 HIR 里必须是 Handle: {:?}", value.kind);
    };
    assert_eq!(effect, "Eff");
    assert_eq!(k_param, "resume", "k_param 固定为 resume（与 旧前端 一致）");
    let body_last = last_expr_of_block(body);
    assert!(
        matches!(&body_last.kind, HirExprKind::Perform { effect, .. } if *effect == "Eff"),
        "body 末尾应是 perform Eff: {:?}",
        body_last.kind
    );
    match &last_expr_of_block(handler).kind {
        HirExprKind::Literal(Literal::Int(value, _)) => assert_eq!(*value, 42),
        other => panic!("handler 末尾应是 42: {other:?}"),
    }
}

#[test]
fn spawn_target_maps_to_three_hir_states() {
    let source = "let a = spawn foo(1)\nlet b = spawn obj.run(2)\nlet c = spawn fn() 1 end\n";
    let program = lower(source);

    match &let_value(&program, 0).kind {
        HirExprKind::Spawn {
            target:
                HirSpawnTarget::Call {
                    callee: HirCallee::Name(name),
                    args,
                    named_args,
                },
        } => {
            assert_eq!(name, "foo");
            assert_eq!(args.len(), 1);
            assert!(named_args.is_empty());
        }
        other => panic!("`spawn foo(1)` 必须是 Call 目标: {other:?}"),
    }

    match &let_value(&program, 1).kind {
        HirExprKind::Spawn {
            target:
                HirSpawnTarget::MethodCall {
                    method,
                    args,
                    receiver,
                    named_args,
                },
        } => {
            assert_eq!(method, "run");
            assert_eq!(args.len(), 1);
            assert!(named_args.is_empty());
            assert!(
                matches!(&receiver.kind, HirExprKind::Variable(name) if name == "obj"),
                "方法调用接收者应是变量 obj: {:?}",
                receiver.kind
            );
        }
        other => panic!("`spawn obj.run(2)` 必须是 MethodCall 目标: {other:?}"),
    }

    match &let_value(&program, 2).kind {
        HirExprKind::Spawn {
            target: HirSpawnTarget::Expr(target),
        } => assert!(
            matches!(&target.kind, HirExprKind::Closure { .. }),
            "闭包目标应落到 Expr 形态: {:?}",
            target.kind
        ),
        other => panic!("`spawn fn() 1 end` 必须是 Expr 目标: {other:?}"),
    }
}

#[test]
fn statement_position_uses_the_same_constructs() {
    let source = "spawn foo()\nperform Eff(1)\n";
    let root = parse(source);
    let top = child_kinds(&root);
    assert!(
        top.contains(&SyntaxKind::SpawnExpr),
        "语句位置的 spawn 必须落成 SpawnExpr；顶层子节点: {top:?}"
    );
    assert!(
        top.contains(&SyntaxKind::PerformExpr),
        "语句位置的 perform 必须落成 PerformExpr；顶层子节点: {top:?}"
    );

    let program = lower(source);
    assert!(
        matches!(
            &program.stmts[0].kind,
            HirStmtKind::Expr(expr) if matches!(&expr.kind, HirExprKind::Spawn { .. })
        ),
        "语句位置的 spawn 在 HIR 里是 Spawn 表达式语句: {:?}",
        program.stmts[0].kind
    );
    assert!(
        matches!(
            &program.stmts[1].kind,
            HirStmtKind::Expr(expr) if matches!(&expr.kind, HirExprKind::Perform { .. })
        ),
        "语句位置的 perform 在 HIR 里是 Perform 表达式语句: {:?}",
        program.stmts[1].kind
    );
}

#[test]
fn spawn_do_and_brace_forms_are_closures() {
    let source = "let a = spawn do\n  foo()\nend\nlet b = spawn {\n  foo()\n}\n";
    let root = parse(source);
    assert_eq!(root.to_text(), source, "CST 必须无损");
    let program = lower(source);
    for index in 0..2 {
        match &let_value(&program, index).kind {
            HirExprKind::Spawn {
                target: HirSpawnTarget::Expr(target),
            } => assert!(
                matches!(&target.kind, HirExprKind::Closure { .. }),
                "spawn 的 do/花括号形式必须映射为零参闭包目标: {:?}",
                target.kind
            ),
            other => panic!("第 {index} 个 spawn 的目标形态不对: {other:?}"),
        }
    }
}
