//! hir_hm 构造族 6 回归：收口剩余构造。
//!
//! 语料可达的构造（lowering 会产出）：Match / Spawn / Perform / Handle，
//! 以及语句侧的 StructDef 字段默认值 / Defer / Select。
//!
//! HIR 变体已定义、lowering 尚未产出的构造（前端能力缺口，见任务报告）：
//! Try / DynTrait / TensorSlice / Pipe / Quasiquote / 表达式位置 Block。
//! 这些分支用合成 HIR 直接调用 check_program 覆盖：断言各自的类型规则与
//! 「进入子节点」的遍历义务。
//!
//! 硬方向：本文件所有合法程序都不得产生诊断（允许漏报，禁止误报）；所有程序
//! 里每个 HIR 表达式节点都必须有类型结论（构造族 6 的遍历义务）。

use mora::common::types::Type;
use mora::common::types::TypeHint;
use mora::common::{BinaryOp, Literal, Span};
use mora::hir::{
    HirChildRef, HirExpr, HirExprKind, HirMatchArm, HirParam, HirPattern, HirProgram, HirSliceAxis,
    HirSpan, HirStmt, HirStmtKind, MacroScopeSet, NodeIdGen, children_of_expr, children_of_stmt,
    expression_nodes, parse_hir,
};
use mora::typeck::core::{CoreCheckOutput, check_program};

// ----------------------------------------------------------------------
// 公共辅助
// ----------------------------------------------------------------------

fn lower(source: &str) -> (HirProgram, NodeIdGen) {
    let mut ids = NodeIdGen::new();
    let program =
        parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("HIR 翻译必须成功: {errors:?}"));
    (program, ids)
}

/// 先序收集整棵 HIR 的全部表达式节点（显式栈）。
fn all_exprs<'a>(program: &'a HirProgram) -> Vec<&'a HirExpr> {
    let mut out = Vec::new();
    let mut stack: Vec<HirChildRef<'a>> =
        program.stmts.iter().rev().map(HirChildRef::Stmt).collect();
    let mut buffer = Vec::new();
    while let Some(node) = stack.pop() {
        buffer.clear();
        match node {
            HirChildRef::Expr(expr) => {
                out.push(expr);
                children_of_expr(expr, &mut buffer);
            }
            HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut buffer),
        }
        stack.extend(buffer.drain(..).rev());
    }
    out
}

fn find_expr(program: &HirProgram, predicate: impl Fn(&HirExpr) -> bool) -> &HirExpr {
    all_exprs(program)
        .into_iter()
        .find(|expr| predicate(expr))
        .expect("没有找到目标表达式")
}

fn top_let_type(output: &CoreCheckOutput, program: &HirProgram, index: usize) -> Type {
    let stmt = &program.stmts[index];
    assert!(
        matches!(&stmt.kind, HirStmtKind::Let { .. }),
        "第 {index} 条语句必须是 let: {:?}",
        stmt.kind
    );
    output
        .results
        .binding(stmt.id())
        .cloned()
        .expect("let 必须登记绑定结论")
}

/// 构造族 6 的遍历义务：整棵 HIR 的每个表达式节点都必须有类型结论。
fn assert_every_expression_has_conclusion(output: &CoreCheckOutput, program: &HirProgram) {
    let missing: Vec<_> = expression_nodes(program)
        .into_iter()
        .filter(|(id, _)| output.results.expr_type(*id).is_none())
        .collect();
    assert!(
        missing.is_empty(),
        "以下表达式节点没有类型结论（构造族 6 要求进入所有子节点）: {missing:?}"
    );
}

fn assert_no_errors(output: &CoreCheckOutput) {
    assert!(
        output.errors.is_empty(),
        "合法程序不得产生诊断: {:?}",
        output.errors
    );
}

// ----------------------------------------------------------------------
// 合成 HIR 构造辅助（lowering 未产出这些变体，只能直接建节点）
// ----------------------------------------------------------------------

fn hir_span() -> HirSpan {
    HirSpan::new(Span::new(1, 1))
}

fn new_expr(ids: &mut NodeIdGen, kind: HirExprKind) -> HirExpr {
    HirExpr::new(ids.alloc(), hir_span(), MacroScopeSet::empty(), kind)
}

fn int_lit(ids: &mut NodeIdGen, value: i64) -> HirExpr {
    new_expr(
        ids,
        HirExprKind::Literal(Literal::Int(value, Span::new(1, 1))),
    )
}

fn bool_lit(ids: &mut NodeIdGen, value: bool) -> HirExpr {
    new_expr(
        ids,
        HirExprKind::Literal(Literal::Bool(value, Span::new(1, 1))),
    )
}

fn expr_stmt(ids: &mut NodeIdGen, expr: HirExpr) -> HirStmt {
    HirStmt::new(
        ids.alloc(),
        hir_span(),
        MacroScopeSet::empty(),
        HirStmtKind::Expr(expr),
    )
}

fn block(ids: &mut NodeIdGen, stmts: Vec<HirStmt>) -> HirStmt {
    HirStmt::new(
        ids.alloc(),
        hir_span(),
        MacroScopeSet::empty(),
        HirStmtKind::Block(stmts),
    )
}

fn let_stmt(ids: &mut NodeIdGen, name: &str, value: HirExpr) -> HirStmt {
    HirStmt::new(
        ids.alloc(),
        hir_span(),
        MacroScopeSet::empty(),
        HirStmtKind::Let {
            mutable: false,
            name: name.to_string(),
            type_hint: None,
            value: Some(value),
            init_body: None,
        },
    )
}

// ----------------------------------------------------------------------
// 语料可达构造：Match
// ----------------------------------------------------------------------

#[test]
fn match_pattern_variable_is_bound_and_arms_merge() {
    // 第二臂的模式变量 n 从 scrutinee `v: int` 继承类型 `int`（Foundation #2 补齐自顶向下
    // 模式定型后，不再用无约束元变量吞掉 scrutinee 类型），两臂同为 `int` 合并为 `int`。
    let (program, _ids) = lower("let v = 3\nlet m = match v {\n  1 -> 10\n  n -> n\n}\n");
    assert_eq!(program.stmts.len(), 2);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(top_let_type(&output, &program, 1), Type::Int);
    let body_n = find_expr(
        &program,
        |expr| matches!(&expr.kind, HirExprKind::Variable(name) if name == "n"),
    );
    assert_eq!(
        output.results.expr_type(body_n.id()),
        Some(&Type::Int),
        "模式变量 n 必须继承 scrutinee 的 int 类型"
    );

    // 反向回归：若第一臂返回 string、第二臂返回 scrutinee 绑定的 int 变量 n，
    // 必须静态拒绝分支类型不一致，而非把 n 误合一成 string。
    let (bad_program, _ids) = lower("let v = 3\nlet m = match v {\n  1 -> \"one\"\n  n -> n\n}\n");
    let bad_output = check_program(&bad_program);
    assert!(
        !bad_output.errors.is_empty(),
        "scrutinee 为 int 时，arm1=string 与 arm2=n(int) 必须静态报错"
    );
}

#[test]
fn synthetic_match_guard_is_constrained_to_bool_and_arms_merge() {
    // lowering 目前不产出 when 守卫（复合模式直接报错），守卫分支用合成 HIR
    // 覆盖：守卫必须约束成 bool，两臂结果合并为 int。
    let mut ids = NodeIdGen::new();
    let scrutinee = int_lit(&mut ids, 3);
    let guard_left = new_expr(&mut ids, HirExprKind::Variable("n".to_string()));
    let guard_right = int_lit(&mut ids, 1);
    let guard = new_expr(
        &mut ids,
        HirExprKind::Binary {
            left: Box::new(guard_left),
            op: BinaryOp::Greater,
            right: Box::new(guard_right),
        },
    );
    let arm_body_value = new_expr(&mut ids, HirExprKind::Variable("n".to_string()));
    let arm_body_value_stmt = expr_stmt(&mut ids, arm_body_value);
    let arm_body = block(&mut ids, vec![arm_body_value_stmt]);
    let first_arm = HirMatchArm {
        pattern: HirPattern::Variable("n".to_string()),
        guard: Some(guard),
        body: arm_body,
    };
    let zero = int_lit(&mut ids, 0);
    let zero_stmt = expr_stmt(&mut ids, zero);
    let zero_body = block(&mut ids, vec![zero_stmt]);
    let second_arm = HirMatchArm {
        pattern: HirPattern::Wildcard,
        guard: None,
        body: zero_body,
    };
    let match_expr = new_expr(
        &mut ids,
        HirExprKind::Match {
            scrutinee: Box::new(scrutinee),
            arms: vec![first_arm, second_arm],
        },
    );
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "m", match_expr);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(top_let_type(&output, &program, 0), Type::Int);
    let guard = find_expr(&program, |expr| {
        matches!(&expr.kind, HirExprKind::Binary { .. })
    });
    assert_eq!(
        output.results.expr_type(guard.id()),
        Some(&Type::Bool),
        "匹配守卫必须被约束为 bool"
    );
}

#[test]
fn match_with_dynamic_field_arm_stays_dynamic() {
    // 第二臂对动态接收者取字段必须保持动态；整体不能拿第一臂的 int 猜结果。
    let (program, _ids) = lower(
        "let v = 3\nlet dynamic_value: any = v\nlet m = match v {\n  _ -> 1\n  _ -> dynamic_value.field\n}\n",
    );
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(top_let_type(&output, &program, 1), Type::Any);
}

// ----------------------------------------------------------------------
// 语料可达构造：Spawn
// ----------------------------------------------------------------------

#[test]
fn spawn_closure_target_yields_task_handle_of_body_type() {
    let (program, _ids) = lower("let t = spawn fn() { 1 }\n");
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 0),
        Type::TaskHandle(Box::new(Type::Int)),
        "spawn 闭包目标的结果是 task_handle<闭包返回类型>"
    );
}

#[test]
fn spawn_call_target_uses_callee_return_type() {
    let (program, _ids) = lower("fn work(x: int) -> int {\n  return x\n}\nlet t = spawn work(1)\n");
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 1),
        Type::TaskHandle(Box::new(Type::Int)),
        "spawn 直接调用目标取被调函数返回类型"
    );
}

#[test]
fn spawn_method_call_target_is_traversed_without_false_positive() {
    let (program, _ids) = lower("let obj = 1\nlet t = spawn obj.run(2)\n");
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
}

// ----------------------------------------------------------------------
// 语料可达构造：Perform / Handle
// ----------------------------------------------------------------------

#[test]
fn perform_uses_declared_effect_signature_result() {
    let (program, _ids) = lower("effect Ask(string): string\nlet r = perform Ask(\"q\")\n");
    let output = check_program(&program);
    // 行为变化（C2a）：根边界的裸 `perform` 按旧 HM 同口径报 EffectRowMismatch
    // （旧 `hm::check_program` 的 unhandled-effect 分支）。本测试只验 perform 的
    // 类型结论，边界诊断由 tests/algebraic_effect_runtime.rs 覆盖。
    assert!(
        output
            .errors
            .iter()
            .all(|error| error.message.contains("Effect row mismatch")),
        "perform 不应产生除边界外的诊断: {:?}",
        output.errors
    );
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 1),
        Type::String,
        "perform 的结果类型取 effect 签名声明的结果类型"
    );
}

#[test]
fn perform_without_signature_gets_fresh_result_and_traversed_args() {
    let (program, _ids) = lower("let r = perform Mystery(1 + 2)\n");
    let output = check_program(&program);
    // 同上的 C2a 行为变化：只允许根边界 EffectRowMismatch。
    assert!(
        output
            .errors
            .iter()
            .all(|error| error.message.contains("Effect row mismatch")),
        "perform 不应产生除边界外的诊断: {:?}",
        output.errors
    );
    assert_every_expression_has_conclusion(&output, &program);
    let binary = find_expr(&program, |expr| {
        matches!(&expr.kind, HirExprKind::Binary { .. })
    });
    assert_eq!(
        output.results.expr_type(binary.id()),
        Some(&Type::Int),
        "perform 的实参必须被推断"
    );
}

#[test]
fn handle_returns_body_value_type_and_handler_is_lenient() {
    let (program, _ids) = lower(
        "effect Ask(string): string\nlet r = handle Ask {\n  perform Ask(\"q\")\n} {\n  resume(\"answer\")\n}\n",
    );
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 1),
        Type::String,
        "handle 的结果取 body 的值类型"
    );
}

#[test]
fn handle_handler_unknown_names_do_not_leak_errors() {
    // 无 effect 签名时 handler 体的 __argN 词法环境未接入：必须宽松遍历，
    // 不能把 __arg7 报成未绑定（旧检查器对同一形状有它自己的位点规则）。
    let (program, _ids) =
        lower("let r = handle Mystery {\n  perform Mystery()\n} {\n  __arg7\n}\n");
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
}

// ----------------------------------------------------------------------
// 语料可达语句侧：StructDef 默认值 / Defer / Select
// ----------------------------------------------------------------------

#[test]
fn struct_field_defaults_are_inferred() {
    let (program, _ids) = lower(
        "struct Config {\n  retries: int = 1 + 2\n  label: string = \"cfg\"\n  enabled: bool = true\n}\n",
    );
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    let sum = find_expr(&program, |expr| {
        matches!(&expr.kind, HirExprKind::Binary { .. })
    });
    assert_eq!(output.results.expr_type(sum.id()), Some(&Type::Int));
    let label = find_expr(
        &program,
        |expr| matches!(&expr.kind, HirExprKind::Literal(Literal::String(text, _)) if text == "cfg"),
    );
    assert_eq!(output.results.expr_type(label.id()), Some(&Type::String));
}

#[test]
fn defer_body_is_traversed() {
    let (program, _ids) = lower("fn cleanup() -> nil {\n  defer print(\"bye\")\n  return nil\n}\n");
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    let byebye = find_expr(
        &program,
        |expr| matches!(&expr.kind, HirExprKind::Literal(Literal::String(text, _)) if text == "bye"),
    );
    assert_eq!(output.results.expr_type(byebye.id()), Some(&Type::String));
}

#[test]
fn select_arms_and_recv_bindings_are_inferred() {
    let (program, _ids) = lower(
        "let ch = channel(1)\nwhile true {\n  select {\n    case msg = ch.recv() => print(\"recv:\", msg)\n  }\n}\n",
    );
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    let msg = find_expr(
        &program,
        |expr| matches!(&expr.kind, HirExprKind::Variable(name) if name == "msg"),
    );
    assert!(
        output.results.expr_type(msg.id()).is_some(),
        "select recv 绑定名在臂体里必须有结论"
    );
}

// ----------------------------------------------------------------------
// 合成 HIR：Try / DynTrait / TensorSlice / Pipe / Quasiquote / Block
// ----------------------------------------------------------------------

#[test]
fn synthetic_try_unwraps_union_with_nil() {
    let mut ids = NodeIdGen::new();
    let one = int_lit(&mut ids, 1);
    let one_stmt = expr_stmt(&mut ids, one);
    let then_branch = block(&mut ids, vec![one_stmt]);
    let cond = bool_lit(&mut ids, true);
    let if_expr = new_expr(
        &mut ids,
        HirExprKind::If {
            cond: Box::new(cond),
            then_branch: Box::new(then_branch),
            else_branch: None,
        },
    );
    let try_expr = new_expr(
        &mut ids,
        HirExprKind::Try {
            expr: Box::new(if_expr),
        },
    );
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "x", try_expr);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 0),
        Type::Int,
        "问号运算符对 T | nil 必须去掉 nil 成员"
    );
}

#[test]
fn synthetic_try_unknown_inner_is_unknown_without_errors() {
    let mut ids = NodeIdGen::new();
    // 旧行为证据：迁移期用未定义调用 `mystery()` 当 Unknown 来源；P1-3 起未定义
    // 自由函数调用必须静态拒绝，改用预登记内建名字 `print`（绑定类型 Unknown，
    // 合法程序）作为 `?` 的未知来源。
    let inner = new_expr(&mut ids, HirExprKind::Variable("print".to_string()));
    let try_expr = new_expr(
        &mut ids,
        HirExprKind::Try {
            expr: Box::new(inner),
        },
    );
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "x", try_expr);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(top_let_type(&output, &program, 0), Type::Unknown);
}

#[test]
fn synthetic_dyn_trait_produces_trait_object_type() {
    let mut ids = NodeIdGen::new();
    let inner = int_lit(&mut ids, 7);
    let dyn_expr = new_expr(
        &mut ids,
        HirExprKind::DynTrait {
            expr: Box::new(inner),
            trait_name: "Display".to_string(),
            generics: vec![TypeHint::from_type(Type::Int)],
        },
    );
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "d", dyn_expr);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 0),
        Type::TraitObject {
            trait_name: "Display".to_string(),
            generics: vec![Type::Int],
        },
        "dyn Trait 表达式的结果是 trait object 类型"
    );
}

#[test]
fn synthetic_tensor_slice_keeps_list_type_and_traverses_axes() {
    let mut ids = NodeIdGen::new();
    let first = int_lit(&mut ids, 1);
    let second = int_lit(&mut ids, 2);
    let target = new_expr(&mut ids, HirExprKind::List(vec![first, second]));
    let start = int_lit(&mut ids, 0);
    let stop = int_lit(&mut ids, 1);
    let slice = new_expr(
        &mut ids,
        HirExprKind::TensorSlice {
            target: Box::new(target),
            axes: vec![HirSliceAxis::Range {
                start: Some(Box::new(start)),
                stop: Some(Box::new(stop)),
                step: None,
            }],
        },
    );
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "s", slice);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 0),
        Type::List(Box::new(Type::Int)),
        "list 的单区间切片保持接收者类型"
    );
}

#[test]
fn synthetic_pipe_calls_named_callee() {
    let (mut program, mut ids) = lower("fn inc(x: int) -> int {\n  return x\n}\n");
    let one = int_lit(&mut ids, 1);
    let callee = new_expr(&mut ids, HirExprKind::Variable("inc".to_string()));
    let pipe = new_expr(
        &mut ids,
        HirExprKind::Pipe {
            left: Box::new(one),
            right: Box::new(callee),
        },
    );
    let stmt = let_stmt(&mut ids, "p", pipe);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 1),
        Type::Int,
        "管道左侧值必须作为右侧名字调用的唯一实参"
    );
}

#[test]
fn synthetic_pipe_value_rhs_applies_closure() {
    let mut ids = NodeIdGen::new();
    let body_var = new_expr(&mut ids, HirExprKind::Variable("x".to_string()));
    let body_stmt = expr_stmt(&mut ids, body_var);
    let body = block(&mut ids, vec![body_stmt]);
    let closure = new_expr(
        &mut ids,
        HirExprKind::Closure {
            type_params: Vec::new(),
            params: vec![HirParam {
                name: "x".to_string(),
                type_hint: Some(TypeHint::from_type(Type::Int)),
                default: None,
                span: HirSpan::new(Span::new(0, 0)),
            }],
            body: Box::new(body),
        },
    );
    let one = int_lit(&mut ids, 1);
    let pipe = new_expr(
        &mut ids,
        HirExprKind::Pipe {
            left: Box::new(one),
            right: Box::new(closure),
        },
    );
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "p", pipe);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 0),
        Type::Int,
        "右侧是值时必须按箭头值调用并取输出位"
    );
}

#[test]
fn synthetic_quasiquote_returns_string_and_traverses_segments() {
    let mut ids = NodeIdGen::new();
    let segment = int_lit(&mut ids, 7);
    let quote = new_expr(
        &mut ids,
        HirExprKind::Quasiquote {
            segments: vec![segment],
        },
    );
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "q", quote);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(
        top_let_type(&output, &program, 0),
        Type::String,
        "quasiquote 的结果是源码字符串"
    );
    let segment = find_expr(&program, |expr| {
        matches!(&expr.kind, HirExprKind::Literal(_))
    });
    assert_eq!(output.results.expr_type(segment.id()), Some(&Type::Int));
}

#[test]
fn synthetic_block_expression_yields_block_value() {
    let mut ids = NodeIdGen::new();
    let five = int_lit(&mut ids, 5);
    let inner_stmt = expr_stmt(&mut ids, five);
    let inner = block(&mut ids, vec![inner_stmt]);
    let block_expr = new_expr(&mut ids, HirExprKind::Block(Box::new(inner)));
    let mut program = HirProgram::new(Vec::new());
    let stmt = let_stmt(&mut ids, "b", block_expr);
    program.stmts.push(stmt);
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
    assert_eq!(top_let_type(&output, &program, 0), Type::Int);
}

// ----------------------------------------------------------------------
// 未覆盖守卫：把全部「前端未产出」的合成构造放进同一程序
// ----------------------------------------------------------------------

#[test]
fn synthetic_unreachable_constructs_all_get_conclusions() {
    let mut ids = NodeIdGen::new();
    let mut program = HirProgram::new(Vec::new());

    // `1?` 自 P1-3 起是静态错误（`?` 只接受 result/Option）；这里用类型 Unknown 的
    // 内建名字 `print` 作为「可达但无结论」的 Try 载荷，保持本用例只验证遍历覆盖。
    let try_inner = new_expr(&mut ids, HirExprKind::Variable("print".to_string()));
    let try_expr = new_expr(
        &mut ids,
        HirExprKind::Try {
            expr: Box::new(try_inner),
        },
    );
    let try_stmt = let_stmt(&mut ids, "t", try_expr);
    program.stmts.push(try_stmt);

    let dyn_inner = int_lit(&mut ids, 2);
    let dyn_expr = new_expr(
        &mut ids,
        HirExprKind::DynTrait {
            expr: Box::new(dyn_inner),
            trait_name: "T".to_string(),
            generics: Vec::new(),
        },
    );
    let dyn_stmt = let_stmt(&mut ids, "d", dyn_expr);
    program.stmts.push(dyn_stmt);

    let quote_segment = int_lit(&mut ids, 3);
    let quote = new_expr(
        &mut ids,
        HirExprKind::Quasiquote {
            segments: vec![quote_segment],
        },
    );
    let quote_stmt = let_stmt(&mut ids, "q", quote);
    program.stmts.push(quote_stmt);

    let slice_target = int_lit(&mut ids, 4);
    let axis = int_lit(&mut ids, 0);
    let slice = new_expr(
        &mut ids,
        HirExprKind::TensorSlice {
            target: Box::new(slice_target),
            axes: vec![HirSliceAxis::Index(Box::new(axis))],
        },
    );
    let slice_stmt = let_stmt(&mut ids, "s", slice);
    program.stmts.push(slice_stmt);

    let six = int_lit(&mut ids, 6);
    let six_stmt = expr_stmt(&mut ids, six);
    let inner_block = block(&mut ids, vec![six_stmt]);
    let block_expr = new_expr(&mut ids, HirExprKind::Block(Box::new(inner_block)));
    let block_stmt = let_stmt(&mut ids, "b", block_expr);
    program.stmts.push(block_stmt);

    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
}

#[test]
fn mixed_reachable_constructs_have_no_diagnostics() {
    // 语料里的组合形状：struct 默认值 + spawn 闭包 + match + defer 同处一个程序。
    let (program, _ids) = lower(
        "struct Boxed {\n  n: int = 1\n}\nlet t = spawn fn() { 2 }\nlet m = match 3 {\n  n -> n\n}\nfn f() -> nil {\n  defer print(\"done\")\n  return nil\n}\n",
    );
    let output = check_program(&program);
    assert_no_errors(&output);
    assert_every_expression_has_conclusion(&output, &program);
}
