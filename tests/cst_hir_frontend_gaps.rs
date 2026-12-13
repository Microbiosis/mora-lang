//! C3a 前端缺口回归：语句体闭包 / select 箭头臂与表达式位置 / 泛型闭包 /
//! 花括号块内的 continue/break/return / 泛型构造调用 / 表达式位置 no_grad /
//! import 裸路径；C3a 续作：一元 `not`、幂与一元负号优先级、`fp8_e5m2` 下划线
//! 后缀、一元负号降内建 Neg、字段默认值与 `@tag` 的空格形态、trait 父链、
//! 嵌套具名声明拒绝、裸 `Type::Variant` 零参构造。
//!
//! 每条同时断言三层：CST 形状（节点种类与 token 归属）、HIR 语义（变体与
//! 结构）、以及可执行样例的运行结果。只断言「parse_hir 零错误」不够 ——
//! token 落进错误产生式也可能零错误（历史缺口正是这样漏掉的）。

use std::sync::Arc;

use mora::hir::{
    HirBuiltinOp, HirCallee, HirExprKind, HirSelectArm, HirSpawnTarget, HirStmtKind, NodeIdGen,
    parse_hir,
};
use mora::syntax::red::{SyntaxElement, SyntaxNode};
use mora::syntax::{SyntaxKind, parse};

fn parse_cst(source: &str) -> Arc<SyntaxNode> {
    let root = parse(source);
    assert_eq!(root.to_text(), source, "CST 必须无损");
    root
}

fn lower(source: &str) -> mora::hir::HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids)
        .unwrap_or_else(|errors| panic!("HIR 翻译必须成功: {errors:?}\n{source}"))
}

fn nodes_of_kind(root: &Arc<SyntaxNode>, kind: SyntaxKind) -> Vec<Arc<SyntaxNode>> {
    let mut out = Vec::new();
    let mut stack: Vec<Arc<SyntaxNode>> = vec![Arc::clone(root)];
    while let Some(node) = stack.pop() {
        if node.kind() == kind {
            out.push(Arc::clone(&node));
        }
        let mut children: Vec<Arc<SyntaxNode>> = node
            .children()
            .into_iter()
            .filter_map(|element| match element {
                SyntaxElement::Node(child) => Some(child),
                SyntaxElement::Token(_) => None,
            })
            .collect();
        children.reverse();
        stack.extend(children);
    }
    out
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

fn run(source: &str) -> mora::runtime::value::Value {
    use mora::runtime::vm::{execute_program, run_main_task};
    let (program, witnesses) = mora::test_support::pipeline::compile(source)
        .unwrap_or_else(|e| panic!("compile failed: {e}\n{source}"));
    let errors = mora::test_support::pipeline::errors_of(&witnesses);
    if !errors.is_empty() {
        let rendered: Vec<String> = errors
            .iter()
            .map(mora::common::type_error::format_error)
            .collect();
        panic!("typecheck failed:\n{}\n---\n{source}", rendered.join("\n"));
    }
    let program = Arc::new(program);
    let mut core = mora::test_support::pipeline::runtime();
    let (last, globals) = execute_program(Arc::clone(&program), &mut core)
        .unwrap_or_else(|e| panic!("execute failed: {e}\n{source}"));
    match run_main_task(program, globals, &mut core) {
        Ok(value) if value != mora::runtime::value::Value::Nil => value,
        Ok(_) => last,
        Err(e) => panic!("run_main_task failed: {e}\n{source}"),
    }
}

fn int_value(value: &mora::runtime::value::Value) -> i64 {
    match value {
        mora::runtime::value::Value::Int(n) => *n,
        other => panic!("期望 Int，实得 {other:?}"),
    }
}

#[test]
fn statement_body_closure_cst_and_hir_and_execution() {
    let source = "let double = fn(x) { return x * 2 }\n5 |> double\n";
    let root = parse_cst(source);
    let closures = nodes_of_kind(&root, SyntaxKind::ClosureExpr);
    assert_eq!(closures.len(), 1, "应有一个闭包");
    let returns = nodes_of_kind(&closures[0], SyntaxKind::ReturnStmt);
    assert_eq!(
        returns.len(),
        1,
        "语句体闭包内的 return 必须落成 ReturnStmt"
    );
    assert_eq!(
        significant_tokens(&returns[0]),
        vec!["return", "x", "*", "2"],
        "return 语句必须保留完整表达式"
    );
    assert!(
        !child_kinds(&closures[0]).contains(&SyntaxKind::ErrorNode),
        "闭包体不得含 ErrorNode: {:?}",
        child_kinds(&closures[0])
    );

    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[0].kind
    else {
        panic!("第一条语句应是带值的 let");
    };
    let HirExprKind::Closure { params, body, .. } = &value.kind else {
        panic!("let 右值应是闭包: {:?}", value.kind);
    };
    assert_eq!(params.len(), 1);
    let HirStmtKind::Block(stmts) = &body.kind else {
        panic!("闭包体应是块");
    };
    assert!(
        matches!(
            stmts.last().map(|stmt| &stmt.kind),
            Some(HirStmtKind::Return(Some(_)))
        ),
        "闭包体最后一条应是 return: {:?}",
        body.kind
    );

    assert_eq!(int_value(&run(source)), 10, "语句体闭包必须可执行（5*2）");
}

#[test]
fn multiline_closure_body_with_let_and_return() {
    let source = "let f = fn(x) {\n  let y = x + 1\n  return y * 2\n}\nf(3)\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::LetStmt).len(), 2);
    let closures = nodes_of_kind(&root, SyntaxKind::ClosureExpr);
    assert_eq!(closures.len(), 1);
    assert_eq!(
        significant_tokens(&closures[0])
            .iter()
            .filter(|t| *t == "}")
            .count(),
        1,
        "换行体闭包必须恰好消费一个右花括号"
    );
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[0].kind
    else {
        panic!("第一条语句应是 let");
    };
    let HirExprKind::Closure { body, .. } = &value.kind else {
        panic!("let 右值应是闭包");
    };
    let HirStmtKind::Block(stmts) = &body.kind else {
        panic!("闭包体应是块");
    };
    assert_eq!(stmts.len(), 2, "闭包体应有 let + return 两条语句");
    assert_eq!(int_value(&run(source)), 8, "(3+1)*2 = 8");
}

#[test]
fn select_expression_position_with_arrow_arms() {
    let source = concat!(
        "let c1 = channel(1i)\n",
        "c1.send(42i)\n",
        "let v = select {\n",
        "  case x = c1.recv() -> x + 1i\n",
        "  case timeout(500) -> -1i\n",
        "}\n",
        "v\n",
    );
    let root = parse_cst(source);
    let selects = nodes_of_kind(&root, SyntaxKind::SelectStmt);
    assert_eq!(selects.len(), 1, "select 在表达式位置也必须落成 SelectStmt");
    let arms = nodes_of_kind(&selects[0], SyntaxKind::MatchArm);
    assert_eq!(arms.len(), 2, "两个箭头臂都应落成 MatchArm");
    for arm in &arms {
        assert!(
            significant_tokens(arm).contains(&"->".to_string()),
            "箭头臂必须保留 -> token: {:?}",
            significant_tokens(arm)
        );
    }
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::ErrorNode).len(),
        0,
        "select 不应产生 ErrorNode"
    );

    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[2].kind
    else {
        panic!("第三条语句应是 let");
    };
    let HirExprKind::Block(body) = &value.kind else {
        panic!("表达式位置的 select 应是 Block(Select): {:?}", value.kind);
    };
    let HirStmtKind::Select { arms } = &body.kind else {
        panic!("Block 内应是 Select");
    };
    assert_eq!(arms.len(), 2);
    let HirSelectArm::Recv { binding, .. } = &arms[0] else {
        panic!("第一臂应是绑定 recv: {:?}", arms[0]);
    };
    assert_eq!(binding.as_deref(), Some("x"));
    assert!(matches!(&arms[1], HirSelectArm::Timeout { .. }));

    assert_eq!(int_value(&run(source)), 43, "recv 42 后 +1 = 43");
}

#[test]
fn select_send_and_brace_form_are_expression_parsable() {
    let source = concat!(
        "let c = channel(1i)\n",
        "let v = select {\n",
        "  case c.send(7i) -> 0i,\n",
        "  case timeout(500) -> -2i\n",
        "}\n",
        "v\n",
    );
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[1].kind
    else {
        panic!("第二条语句应是 let");
    };
    let HirExprKind::Block(body) = &value.kind else {
        panic!("select 应是 Block(Select)");
    };
    let HirStmtKind::Select { arms } = &body.kind else {
        panic!("Block 内应是 Select");
    };
    assert!(
        arms.iter()
            .any(|arm| matches!(arm, HirSelectArm::Send { .. }))
    );
    assert!(
        arms.iter()
            .any(|arm| matches!(arm, HirSelectArm::Timeout { .. }))
    );
}

#[test]
fn generic_closure_cst_and_hir() {
    let source = "let id = fn<T>(x: T) { x }\nlet a = id(1)\nlet b = id(\"s\")\nb\n";
    let root = parse_cst(source);
    let closures = nodes_of_kind(&root, SyntaxKind::ClosureExpr);
    assert_eq!(closures.len(), 1);
    assert_eq!(
        nodes_of_kind(&closures[0], SyntaxKind::GenericArgs).len(),
        1,
        "闭包的显式泛型子句必须落成 GenericArgs"
    );
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[0].kind
    else {
        panic!("第一条语句应是 let");
    };
    let HirExprKind::Closure { type_params, .. } = &value.kind else {
        panic!("let 右值应是闭包");
    };
    assert_eq!(type_params, &vec!["T".to_string()], "泛型参数必须进 HIR");

    let fetched = run(source);
    match fetched {
        mora::runtime::value::Value::String(text) => assert_eq!(text, "s"),
        other => panic!("期望 String(s)，实得 {other:?}"),
    }
}

#[test]
fn brace_block_control_keywords_cst_and_execution() {
    let source = concat!(
        "let mut sum = 0i\n",
        "for i in [1i, 2i, 3i] {\n",
        "  if i == 2i { continue }\n",
        "  sum = sum + i\n",
        "}\n",
        "sum\n",
    );
    let root = parse_cst(source);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::ErrorNode).len(),
        0,
        "花括号块结束之后不得有 ErrorNode"
    );
    let continues = nodes_of_kind(&root, SyntaxKind::ContinueStmt);
    assert_eq!(continues.len(), 1, "continue 必须落成 ContinueStmt");
    let program = lower(source);
    let HirStmtKind::Loop { body, .. } = &program.stmts[1].kind else {
        panic!("第二条语句应是 for 循环");
    };
    assert!(matches!(&body.kind, HirStmtKind::Block(_)));
    assert_eq!(int_value(&run(source)), 4, "跳过 2 后 1+3 = 4");
}

#[test]
fn brace_block_return_and_break_parse() {
    let source = concat!(
        "fn f(x: int) -> int {\n",
        "  if x > 0 { return 1 }\n",
        "  return 0\n",
        "}\n",
        "let n = 0i\n",
        "while n < 10i { break }\n",
        "f(5)\n",
    );
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ReturnStmt).len(), 2);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::BreakStmt).len(), 1);
    assert_eq!(int_value(&run(source)), 1);
}

#[test]
fn generic_constructor_call_cst_and_hir() {
    let source = concat!(
        "struct Linear<const IN: int, const OUT: int> {\n",
        "  weight: int\n",
        "}\n",
        "let layer = Linear<4, 3>(weight = 1)\n",
        "layer.weight\n",
    );
    let root = parse_cst(source);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::ErrorNode).len(),
        0,
        "泛型构造调用的实参子句不得落成 ErrorNode"
    );
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::GenericArgs).len(),
        2,
        "声明头与调用点的泛型子句各一个"
    );
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[1].kind
    else {
        panic!("第二条语句应是 let");
    };
    let HirExprKind::Call {
        callee, named_args, ..
    } = &value.kind
    else {
        panic!("let 右值应是调用: {:?}", value.kind);
    };
    let HirCallee::GenericName { name, type_args } = callee else {
        panic!("泛型构造调用必须落成 HirCallee::GenericName: {callee:?}");
    };
    assert_eq!(name, "Linear");
    assert_eq!(type_args.len(), 2, "类型实参必须进 HIR");
    assert_eq!(named_args.len(), 1);
}

#[test]
fn no_grad_block_in_expression_position() {
    let source = "let y = no_grad {\n  1.0 + 2.0\n}\ny\n";
    let root = parse_cst(source);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::ErrorNode).len(),
        0,
        "表达式位置 no_grad 必须被识别"
    );
    assert_eq!(nodes_of_kind(&root, SyntaxKind::BlockStmt).len(), 1);
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[0].kind
    else {
        panic!("第一条语句应是 let");
    };
    let HirExprKind::Block(body) = &value.kind else {
        panic!("no_grad 值应是 Block: {:?}", value.kind);
    };
    assert!(
        matches!(body.kind, HirStmtKind::NoGrad { .. }),
        "Block 内应是 NoGrad: {:?}",
        body.kind
    );
}

#[test]
fn spawn_statement_body_closure_target() {
    let source = "let h = spawn fn() {\n  return 7\n}\nlet v = h.join()\nv\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let spawns = nodes_of_kind(&root, SyntaxKind::SpawnExpr);
    assert_eq!(spawns.len(), 1);
    assert_eq!(nodes_of_kind(&spawns[0], SyntaxKind::ReturnStmt).len(), 1);
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[0].kind
    else {
        panic!("第一条语句应是 let");
    };
    let HirExprKind::Spawn { target } = &value.kind else {
        panic!("let 右值应是 Spawn");
    };
    let HirSpawnTarget::Expr(closure) = target else {
        panic!("spawn 目标应是闭包表达式");
    };
    assert!(matches!(&closure.kind, HirExprKind::Closure { .. }));
}

#[test]
fn bare_import_path_is_not_joined_with_next_line() {
    let source = "mod nosuchmod\nprint(1)\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let program = lower(source);
    let HirStmtKind::Module(path) = &program.stmts[0].kind else {
        panic!("第一条语句应是 Module");
    };
    assert_eq!(path, "nosuchmod", "mod 路径不得跨行拼接");

    let quoted = lower("mod \"std/net/http\"\n");
    let HirStmtKind::Module(path) = &quoted.stmts[0].kind else {
        panic!("引号 mod 应是 Module");
    };
    assert_eq!(path, "std/net/http");
    assert_eq!(path, "std/net/http");
}

// ── 9. 一元 `not` / 幂与一元负号的优先级 ───────────────────────

#[test]
fn unary_not_keyword_is_a_cst_node_and_builtin_call() {
    let source = "let a = not false\nlet b = !true\na and not b\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let unaries = nodes_of_kind(&root, SyntaxKind::UnaryExpr);
    assert_eq!(unaries.len(), 3, "not/not/! 三个一元前缀");
    assert_eq!(
        significant_tokens(&unaries[0]),
        vec!["not", "false"],
        "`not` 必须作为一元前缀 token 留在 UnaryExpr 里"
    );
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[0].kind
    else {
        panic!("第一条语句应是带值 let");
    };
    let HirExprKind::Call { callee, .. } = &value.kind else {
        panic!("`not false` 应降成内建调用: {:?}", value.kind);
    };
    assert!(matches!(callee, HirCallee::Builtin(HirBuiltinOp::Not)));
    assert_eq!(run(source), mora::runtime::value::Value::Bool(true));
}

#[test]
fn power_binds_tighter_than_unary_minus() {
    let source = "let a = -2 ** 2\nlet b = 2 ** 3 ** 2\n[a, b]\n";
    let root = parse_cst(source);
    let unaries = nodes_of_kind(&root, SyntaxKind::UnaryExpr);
    assert_eq!(unaries.len(), 1);
    assert_eq!(
        significant_tokens(&unaries[0]),
        vec!["-", "2", "**", "2"],
        "一元负号的操作数必须把 `2 ** 2` 整段包住"
    );
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[0].kind
    else {
        panic!("第一条语句应是带值 let");
    };
    let HirExprKind::Call { callee, args, .. } = &value.kind else {
        panic!("-2 ** 2 应降成内建 Neg: {:?}", value.kind);
    };
    assert!(matches!(callee, HirCallee::Builtin(HirBuiltinOp::Neg)));
    assert!(matches!(args[0].kind, HirExprKind::Binary { .. }));
    let out = run(source);
    match out {
        mora::runtime::value::Value::List(items) => {
            assert_eq!(items[0], mora::runtime::value::Value::Int(-4));
            assert_eq!(items[1], mora::runtime::value::Value::Int(512));
        }
        other => panic!("期望列表，实得 {other:?}"),
    }
}

// ── 10. 带下划线的数字后缀（fp8_e5m2 / i8_e4m3）────────────────

#[test]
fn numeric_suffix_may_contain_underscores() {
    let source = "let x = 1.0fp8_e5m2\nlet y = -8i4\n[x, y]\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let texts: Vec<String> = root
        .descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect();
    assert!(
        texts.contains(&"1.0fp8_e5m2".to_string()),
        "带下划线的后缀必须是一个 token: {texts:?}"
    );
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[1].kind
    else {
        panic!("第二条语句应是带值 let");
    };
    match &value.kind {
        HirExprKind::Literal(mora::common::Literal::TypedInt(n, dtype, _)) => {
            assert_eq!(*n, -8, "-8i4 必须带符号折叠成 i4 最小值");
            assert_eq!(*dtype, mora::common::DType::I4);
        }
        other => panic!("`-8i4` 应折叠成 TypedInt(-8, i4)，实得 {other:?}"),
    }
    let out = run("[type_of(1.0fp8_e5m2), type_of(-8i4)]\n");
    match out {
        mora::runtime::value::Value::List(items) => {
            assert_eq!(
                items[0],
                mora::runtime::value::Value::String("fp8_e5m2".into())
            );
            assert_eq!(items[1], mora::runtime::value::Value::String("i4".into()));
        }
        other => panic!("期望列表，实得 {other:?}"),
    }
}

// ── 11. 一元负号降成内建 Neg（不是 0 - x）────────────────────

#[test]
fn unary_minus_lowers_to_builtin_neg_not_subtraction() {
    let source = "let x = 1.5f16\nlet y = -x\ny\n";
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[1].kind
    else {
        panic!("第二条语句应是带值 let");
    };
    let HirExprKind::Call { callee, args, .. } = &value.kind else {
        panic!("-x 应降成内建 Neg: {:?}", value.kind);
    };
    assert!(matches!(callee, HirCallee::Builtin(HirBuiltinOp::Neg)));
    assert_eq!(args.len(), 1);
    assert!(
        !matches!(value.kind, HirExprKind::Binary { .. }),
        "一元负号不得再降成 `0 - x`（会引入混合类型减法并绕过 Neg 重载）"
    );
}

// ── 12. 字段默认值与 @tag 的空格形态 ───────────────────────────

#[test]
fn field_default_and_tag_with_spaces_do_not_mix() {
    let source = concat!(
        "struct Config {\n",
        "  host: string = \"localhost\" #[tag(json = \"server_host\")]\n",
        "  port: int = 8080 #[tag(json = \"port,omitempty\")]\n",
        "}\n",
        "let c = Config()\n",
        "[c.host, str(c.port)]\n",
    );
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let fields = nodes_of_kind(&root, SyntaxKind::FieldDef);
    assert_eq!(fields.len(), 2);
    let program = lower(source);
    let HirStmtKind::StructDef { fields, .. } = &program.stmts[0].kind else {
        panic!("第一条语句应是 StructDef");
    };
    assert_eq!(
        fields[0].tags,
        vec![("json".to_string(), "server_host".to_string())]
    );
    assert_eq!(
        fields[1].tags,
        vec![("json".to_string(), "port,omitempty".to_string())]
    );
    let default = fields[1].default.as_ref().expect("port 字段有默认值");
    assert!(
        !matches!(default.kind, HirExprKind::Call { .. }),
        "@tag(...) 不得混进默认值表达式: {:?}",
        default.kind
    );
    let out = run(source);
    match out {
        mora::runtime::value::Value::List(items) => {
            assert_eq!(
                items[0],
                mora::runtime::value::Value::String("localhost".into())
            );
            assert_eq!(items[1], mora::runtime::value::Value::String("8080".into()));
        }
        other => panic!("期望列表，实得 {other:?}"),
    }
}

// ── 13. trait 父链 lowering ────────────────────────────────────

#[test]
fn trait_parent_chain_reaches_hir() {
    let source = concat!(
        "trait Named {\n",
        "  fn label(self) -> string\n",
        "}\n",
        "trait Describable: Named, Comparable {\n",
        "  fn describe(self) -> string\n",
        "}\n",
    );
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let program = lower(source);
    let HirStmtKind::TraitDef { name, parents, .. } = &program.stmts[0].kind else {
        panic!("第一条语句应是 TraitDef");
    };
    assert_eq!(name, "Named");
    assert!(parents.is_empty(), "无父 trait 时应为空");
    let HirStmtKind::TraitDef { name, parents, .. } = &program.stmts[1].kind else {
        panic!("第二条语句应是 TraitDef");
    };
    assert_eq!(name, "Describable");
    assert_eq!(
        parents,
        &vec!["Named".to_string(), "Comparable".to_string()]
    );
}

// ── 14. 嵌套具名声明被拒（spec：只能顶层）──────────────────────

#[test]
fn nested_named_declaration_is_rejected() {
    let source = "fn outer() {\n  fn inner() {\n    1\n  }\n}\nouter()\n";
    let root = parse_cst(source);
    assert!(
        !nodes_of_kind(&root, SyntaxKind::ErrorNode).is_empty(),
        "函数体里的具名 fn 必须落 ErrorNode"
    );
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(source, &mut ids)
        .err()
        .expect("嵌套具名声明必须报翻译错误");
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("错误节点")),
        "翻译层必须报出嵌套声明错误: {errors:?}"
    );
}

// ── 15. 裸 `Type::Variant` 是零参构造调用 ──────────────────────

#[test]
fn bare_enum_variant_is_zero_arg_construction() {
    let source = concat!(
        "enum Maybe<T> {\n",
        "  Just(T)\n",
        "  Nothing\n",
        "}\n",
        "let b = Maybe::Nothing\n",
        "match b {\n",
        "  Maybe::Nothing -> 7\n",
        "  Maybe::Just(v) -> v\n",
        "}\n",
    );
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ErrorNode).len(), 0);
    let program = lower(source);
    let HirStmtKind::Let {
        mutable: false,
        value: Some(value),
        ..
    } = &program.stmts[1].kind
    else {
        panic!("第二条语句应是带值 let");
    };
    let HirExprKind::Call {
        callee,
        args,
        named_args,
    } = &value.kind
    else {
        panic!("裸 `Maybe::Nothing` 应降成零参构造调用: {:?}", value.kind);
    };
    let HirCallee::Name(name) = callee else {
        panic!("零参构造的目标应是名字: {callee:?}");
    };
    assert_eq!(name, "Maybe::Nothing");
    assert!(args.is_empty() && named_args.is_empty());
    assert_eq!(run(source), mora::runtime::value::Value::Int(7));
}
