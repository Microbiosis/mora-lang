//! Contract tests for checker-internal type provenance.

use super::prelude::*;
use super::*;
use crate::common::types::{Type, TypeArena, TypeVarId};
use crate::common::{Literal, Span};
use crate::hir::{
    HirExpr, HirExprKind, HirSpan, MacroScopeSet, NodeIdGen, expression_nodes, parse_hir,
};

fn expr(ids: &mut NodeIdGen, kind: HirExprKind) -> HirExpr {
    HirExpr::new(
        ids.alloc(),
        HirSpan::new(Span::new(1, 1)),
        MacroScopeSet::empty(),
        kind,
    )
}

fn int_list(ids: &mut NodeIdGen, value: i64) -> HirExpr {
    let item = expr(
        ids,
        HirExprKind::Literal(Literal::Int(value, Span::new(1, 1))),
    );
    expr(ids, HirExprKind::List(vec![item]))
}

#[test]
fn field_access_records_inherent_member_evidence() {
    use crate::common::results::{MethodMember, MethodOwner};
    use crate::hir::NodeIdGen;

    let mut ids = NodeIdGen::new();
    let src = "struct Boxed { value: int }\nfn read(b: Boxed) -> int { b.value }\n";
    let program = crate::hir::parse_hir(src, &mut ids).expect("parse");
    let mut arena = TypeArena::new();
    let mut checker = Checker::new_program(&mut arena);
    checker.run_program_body(&program);
    assert!(checker.errors.is_empty(), "errors: {:?}", checker.errors);
    let field = checker
        .recorded_method_resolutions
        .iter()
        .find(|(_, resolution)| resolution.member == MethodMember::Field)
        .map(|(_, resolution)| resolution.clone())
        .expect("field access must record member evidence");
    assert_eq!(
        field.owner,
        MethodOwner::Inherent,
        "a declared struct field is an inherent member"
    );
    assert_eq!(field.method, "value");
}

#[test]
fn public_check_imports_preinterned_ids_even_after_internal_inference() {
    let foreign_list = Type::List(Box::new(Type::TypeVar(TypeVarId::Meta(0))));
    let mut arena = TypeArena::new();
    let preinterned = arena.intern(foreign_list.clone());
    let mut ids = NodeIdGen::new();
    let empty = expr(&mut ids, HirExprKind::List(Vec::new()));
    let foreign = expr(&mut ids, HirExprKind::Variable("x".to_string()));
    let ints = int_list(&mut ids, 1);
    let string_item = expr(
        &mut ids,
        HirExprKind::Literal(Literal::String("value".to_string(), Span::new(1, 1))),
    );
    let strings = expr(&mut ids, HirExprKind::List(vec![string_item]));
    let mut checker = Checker::new(&mut arena);

    let inferred = checker.infer(&empty).expect("empty list must infer");
    assert_eq!(
        inferred, preinterned,
        "arena interning must collide structurally"
    );
    checker.define("x".to_string(), foreign_list);
    checker
        .check(&foreign, preinterned)
        .expect("the caller variable and expected type must share the imported foreign meta");
    checker
        .check(&ints, preinterned)
        .expect("the imported foreign meta must accept an int list");

    let internal_list = checker.resolve(inferred).clone();
    checker
        .check_expr(&strings, &internal_list)
        .expect("the foreign import must not solve the checker-internal Meta(0)");
}

// ---------------------------------------------------------------------------
// Migrated unit tests from the retired legacy checker (A10 1:1).
// ---------------------------------------------------------------------------

fn infer(source: &str) -> (CoreCheckOutput, HirProgram) {
    let mut ids = NodeIdGen::new();
    let program = parse_hir(source, &mut ids)
        .unwrap_or_else(|lower_errors| panic!("HIR 翻译必须成功: {lower_errors:?}"));
    let output = check_program(&program);
    (output, program)
}

fn let_value_expr(program: &HirProgram, index: usize) -> &HirExpr {
    match &program.stmts[index].kind {
        HirStmtKind::Let {
            mutable: false,
            value: Some(expr),
            ..
        } => expr,
        other => panic!("第 {index} 条语句不是带值的 let: {other:?}"),
    }
}

fn let_value_type(output: &CoreCheckOutput, program: &HirProgram, index: usize) -> Type {
    let expr = let_value_expr(program, index);
    output
        .results
        .expr_type(expr.id())
        .cloned()
        .expect("已遍历的表达式必须有类型结论")
}

/// 取第一个顶层 FnDef 的绑定类型（export 包裹时下潜一层）。
fn fn_def_binding<'a>(output: &'a CoreCheckOutput, program: &'a HirProgram) -> &'a Type {
    let decl = match &program.stmts[0].kind {
        HirStmtKind::Public { decl, .. } => decl.as_ref(),
        _ => &program.stmts[0],
    };
    output
        .results
        .binding(decl.id())
        .expect("FnDef 必须登记绑定结论")
}

#[test]
fn literals_have_precise_types() {
    let source = "let a = 42\nlet b = 1.5\nlet c = \"s\"\nlet d = true\nlet e = nil\nlet f = 'x'\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "不应有错误: {:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 0), Type::Int);
    assert_eq!(let_value_type(&output, &program, 1), Type::Float);
    assert_eq!(let_value_type(&output, &program, 2), Type::String);
    assert_eq!(let_value_type(&output, &program, 3), Type::Bool);
    assert_eq!(let_value_type(&output, &program, 4), Type::Nil);
    assert_eq!(let_value_type(&output, &program, 5), Type::Char);
}

#[test]
fn let_binding_feeds_variable_lookup() {
    let (output, program) = infer("let a = 1\nlet b = a\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
    assert_eq!(
        output.results.binding(program.stmts[0].id()),
        Some(&Type::Int),
        "let 语句的绑定类型必须记录在 NodeId 侧表"
    );
}

#[test]
fn arithmetic_promotes_int_to_float() {
    let (output, program) = infer("let a = 1 + 2\nlet b = 1 + 2.5\nlet c = 3.0 * 2\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 0), Type::Int);
    assert_eq!(let_value_type(&output, &program, 1), Type::Float);
    assert_eq!(let_value_type(&output, &program, 2), Type::Float);
}

#[test]
fn unannotated_fn_return_type_is_concrete_after_body_inference() {
    // 回归：无返回标注的 task 其返回元变量必须在体推断后解成具体类型，
    // 否则函数 scheme 会留下本应早已确定的类型参数（LSP hover 显示
    // forall<'t>. fn (int) -> fn (int) -> 't 而不是 -> int）。
    let (output, program) = infer("fn add(x: Int, y: Int) {\n  return x + y\n}\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let scheme = fn_def_binding(&output, &program);
    assert!(
        !matches!(scheme, Type::ForAll(..)),
        "体推断后返回类型应已具体化，不能留下量化参数: {scheme:?}"
    );
    let Type::Arrow(_, second, _) = scheme else {
        panic!("函数绑定必须是箭头: {scheme:?}");
    };
    let Type::Arrow(_, result, _) = second.as_ref() else {
        panic!("双参数函数必须是柯里化箭头: {scheme:?}");
    };
    assert_eq!(result.as_ref(), &Type::Int, "x + y 的结果必须是 int");
}

#[test]
fn string_concatenation_has_concrete_string_type() {
    let (output, program) = infer("let s = \"a\" + \"b\"\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 0), Type::String);
}

#[test]
fn struct_constructor_rejects_missing_required_field() {
    // 有默认值的字段可省略，无默认值的字段必须给出。
    let (output, _) = infer("struct Pt {\n  x: int\n  y: int = 0\n}\nlet p = Pt()\n");
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("missing required field 'x'")),
        "缺 required field 必须报具体诊断: {:?}",
        output.errors
    );
    let (output, _) = infer("struct Pt {\n  x: int\n  y: int = 0\n}\nlet p = Pt(1)\n");
    assert!(
        !output
            .errors
            .iter()
            .any(|error| error.message.contains("missing required field")),
        "缺省字段有默认值时不得误报: {:?}",
        output.errors
    );
}

#[test]
fn struct_field_default_value_must_match_declared_type() {
    let (output, _) = infer("struct Pt {\n  x: int = \"bad\"\n}\n");
    assert!(
        output.errors.iter().any(|error| error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("default value"))),
        "默认值类型不符必须报默认值诊断: {:?}",
        output.errors
    );
}

#[test]
fn enum_variant_arity_is_static_error() {
    let (output, _) = infer("enum E {\n  A(int)\n}\nlet x = E::A(1, 2)\n");
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("Expected 1 arguments, got 2")),
        "变体载荷元数不符必须报 ArityMismatch: {:?}",
        output.errors
    );
    let (output, _) =
        infer("enum E {\n  A(int)\n}\nlet x = E::A(1)\nmatch x {\n  E::A(a, b) -> a\n}\n");
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("Expected 1 arguments, got 2")),
        "模式载荷元数不符必须报 ArityMismatch: {:?}",
        output.errors
    );
}

#[test]
fn impl_must_provide_required_trait_methods() {
    let (output, _) = infer(
        "trait Foo {\n  fn bar(self) -> int\n}\nstruct S {\n  x: int\n}\nimpl Foo for S {\n}\n",
    );
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("missing method 'bar'")),
        "impl 缺必需方法必须报具体诊断: {:?}",
        output.errors
    );
    // 有默认体的 trait 方法不强制 impl 提供。
    let (output, _) = infer(
        "trait Foo {\n  fn bar(self) -> int {\n    return 1\n  }\n}\nstruct S {\n  x: int\n}\nimpl Foo for S {\n}\n",
    );
    assert!(
        !output
            .errors
            .iter()
            .any(|error| error.message.contains("missing method")),
        "默认方法不得被要求重写: {:?}",
        output.errors
    );
}

#[test]
fn cyclic_supertraits_are_rejected() {
    let (output, _) = infer("trait A: B {\n}\ntrait B: A {\n}\n");
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("cyclic")),
        "循环 supertrait 必须报错: {:?}",
        output.errors
    );
}

#[test]
fn comparisons_return_bool() {
    let (output, program) = infer(
        "let a = 1 < 2\nlet b = 1.0 >= 0.5\nlet c = \"a\" < \"b\"\nlet d = 1 == 2\nlet e = true != false\n",
    );
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    for index in 0..5 {
        assert_eq!(
            let_value_type(&output, &program, index),
            Type::Bool,
            "第 {index} 个比较结果必须是 bool"
        );
    }
}

#[test]
fn if_branches_unify_and_promote() {
    let source = "let a = if true { 1 } else { 2 }\nlet b = if true { 1 } else { 2.5 }\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 0), Type::Int);
    assert_eq!(let_value_type(&output, &program, 1), Type::Float);
}

#[test]
fn if_without_else_is_union_with_nil() {
    let (output, program) = infer("let a = if true { 1 }\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        let_value_type(&output, &program, 0),
        Type::Union(vec![Type::Int, Type::Nil])
    );
}

#[test]
fn spawn_targets_are_inferred_and_undefined_callees_are_rejected() {
    // 旧行为证据：迁移期未定义被调名保持静默（本用例原名 ..._stay_silent）。
    // P1-3 起未定义自由函数调用必须静态拒绝（stage3a track3a2 同一判据），
    // spawn 的直接调用目标不例外；闭包目标仍得到 task_handle<闭包返回类型>。
    let source = "let c = spawn fn() { 1 }\nlet d = spawn missing_call()\n";
    let (output, program) = infer(source);
    assert_eq!(
        output.errors.len(),
        1,
        "未定义被调名应恰好一条诊断: {:?}",
        output.errors
    );
    assert!(
        output.errors[0].message.contains("missing_call"),
        "诊断应点名 missing_call: {:?}",
        output.errors
    );
    assert_eq!(
        let_value_type(&output, &program, 0),
        Type::TaskHandle(Box::new(Type::Int)),
        "闭包目标的 spawn 结果是 task_handle<闭包返回类型>"
    );
    assert_eq!(
        let_value_type(&output, &program, 1),
        Type::Unknown,
        "未定义被调名的 spawn 目标保持 Unknown 结论"
    );
}

#[test]
fn traversed_nodes_all_have_conclusions() {
    let (output, program) = infer("let a = 1 + 2\nlet b = a * 3\nlet c = [a, b]\nlet d = c[0]\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let total = expression_nodes(&program).len();
    assert_eq!(
        output.results.expr_type_count(),
        total,
        "全由构造族 1/2 组成的程序必须覆盖每一个表达式节点"
    );
}

#[test]
fn unbound_variable_is_reported() {
    let (output, _program) = infer("let a = missing\n");
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("Unbound variable 'missing'")),
        "未知变量必须报错: {:?}",
        output.errors
    );
}

#[test]
fn annotated_let_uses_annotation_type() {
    let (output, program) = infer("let a: float = 1\nlet b = a\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        output.results.binding(program.stmts[0].id()),
        Some(&Type::Float),
        "注解是绑定类型的来源"
    );
    assert_eq!(let_value_type(&output, &program, 1), Type::Float);
}

#[test]
fn annotated_let_mismatch_is_reported() {
    let (output, _program) = infer("let a: int = \"s\"\n");
    assert!(!output.errors.is_empty(), "注解与初始值类型不一致必须报错");
}

#[test]
fn direct_call_uses_prescaned_signature() {
    let source = "fn add(a: int, b: int) -> int {\nreturn a + b\n}\nlet x = add(1, 2)\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(program.stmts.len(), 2, "顶层应为 FnDef + let");
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
}

#[test]
fn direct_call_reports_argument_and_arity_errors() {
    let (argument_mismatch, _first) =
        infer("fn add(a: int, b: int) -> int {\nreturn a + b\n}\nlet x = add(1, \"s\")\n");
    assert!(
        !argument_mismatch.errors.is_empty(),
        "实参类型不匹配必须报错"
    );
    let (arity_mismatch, _second) =
        infer("fn add(a: int, b: int) -> int {\nreturn a + b\n}\nlet x = add(1)\n");
    assert!(!arity_mismatch.errors.is_empty(), "实参个数不匹配必须报错");
}

#[test]
fn generic_direct_call_instantiates_signature() {
    let source = "fn identity<T>(x: T) -> T {\nreturn x\n}\nlet y = identity(1)\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(program.stmts.len(), 2, "顶层应为 FnDef + let");
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
}

#[test]
fn function_body_is_inferred() {
    // 构造族 3：函数体必须真的被遍历并推断。体里未绑定的变量必须报错，
    // 体里的每个表达式节点都要有结论。
    let source = "fn f() {\nreturn missing + 1\n}\n";
    let (output, program) = infer(source);
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("Unbound variable 'missing'")),
        "函数体内的未绑定变量必须报错（体真的被推断）: {:?}",
        output.errors
    );
    assert_eq!(
        output.results.expr_type_count(),
        expression_nodes(&program).len(),
        "函数体里的表达式节点都必须有结论"
    );
}

#[test]
fn ambient_builtin_name_is_not_unbound() {
    let source = "let a = print\n";
    let (output, _program) = infer(source);
    assert!(
        output.errors.is_empty(),
        "内建名字作为值不应被误判为未绑定: {:?}",
        output.errors
    );
}
#[test]
fn effect_constructs_are_not_treated_as_variables() {
    // spawn / perform / handle 现在由 CST 与 HIR lowering 建成专门节点，
    // 不再是「裸标识符」。**行为变化（C2a）**：程序边界的未处理 `perform`
    // 现在按旧 HM 同口径报 EffectRowMismatch（旧检查器同样在根边界拒绝
    // 裸 perform，见 `hm::infer_program` 的 unhandled-effect 分支）。因此本
    // 断言拆成两条：① 不得出现「未绑定变量」误报；② 边界诊断只针对 Eff。
    let source =
        "let w1 = spawn fn() { 1 }\nlet r = perform Eff(1)\nlet h = handle Eff { 1 } { 2 }\n";
    let (output, program) = infer(source);
    assert!(
        !output
            .errors
            .iter()
            .any(|error| error.message.contains("Unbound variable")),
        "效果构造不得被当作未绑定变量: {:?}",
        output.errors
    );
    let boundary: Vec<&TypeError> = output
        .errors
        .iter()
        .filter(|error| error.message.contains("Effect row mismatch"))
        .collect();
    assert_eq!(boundary.len(), 1, "裸 perform 应恰好一条边界诊断");
    assert!(
        boundary[0].message.contains("Eff"),
        "边界诊断应点名未处理 effect: {}",
        boundary[0].message
    );
    assert_eq!(program.stmts.len(), 3, "三条 let 都必须翻译成语句");
}

// ------------------------------------------------------------------
// 构造族 2：容器 / 下标 / 字段 / export
// ------------------------------------------------------------------

#[test]
fn list_literal_unifies_element_type() {
    let (output, program) = infer("let a = [1, 2, 3]\nlet b = [1, 2.5, 3]\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        let_value_type(&output, &program, 0),
        Type::List(Box::new(Type::Int)),
        "同质 int 列表应推出 list<int>"
    );
    assert_eq!(
        let_value_type(&output, &program, 1),
        Type::List(Box::new(Type::Float)),
        "int 与 float 混合由既有 Subtype 关系提升为 list<float>"
    );
}

#[test]
fn dict_literal_unifies_key_and_value_types() {
    let (output, program) = infer("let d = { a: 1, b: 2 }\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        let_value_type(&output, &program, 0),
        Type::Dict(Box::new(Type::String), Box::new(Type::Int)),
        "dict 键恒为 string，值收敛成单一类型"
    );
}

#[test]
fn tuple_literal_keeps_position_types() {
    let (output, program) = infer("let t = (1, \"s\", true)\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        let_value_type(&output, &program, 0),
        Type::Tuple(vec![
            Box::new(Type::Int),
            Box::new(Type::String),
            Box::new(Type::Bool),
        ])
    );
}

#[test]
fn list_index_yields_element_type() {
    let (output, program) =
        infer("let xs = [1, 2, 3]\nlet a = xs[0]\nlet ys = [\"a\"]\nlet b = ys[0]\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
    assert_eq!(let_value_type(&output, &program, 3), Type::String);
}

#[test]
fn tuple_constant_index_yields_position_type() {
    let source =
        "let t = (1, \"s\")\nlet a = t[0]\nlet b = t[1]\nlet c = t[9]\nlet i = 1\nlet d = t[i]\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
    assert_eq!(let_value_type(&output, &program, 2), Type::String);
    assert_eq!(
        let_value_type(&output, &program, 3),
        Type::Unknown,
        "越界常量下标不猜类型、也不报错"
    );
    assert_eq!(
        let_value_type(&output, &program, 5),
        Type::Unknown,
        "非常量下标不猜类型、也不报错"
    );
}

#[test]
fn struct_field_access_resolves_field_type() {
    let source = "struct Point {\n  x: int\n  y: int\n}\nlet p = Point(x = 1, y = 2)\nlet a = p.x\nlet b = p.y\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 2), Type::Int);
    assert_eq!(let_value_type(&output, &program, 3), Type::Int);
}

#[test]
fn generic_struct_field_access_infers_type_argument() {
    // 旧行为证据：迁移期此用例断言 `b.value` 为 Unknown（参数代换尚未接入）。
    // 现在构造点按字段值约束类型参数，字段访问给出代换后的 T（= int）。
    let source = "struct Box<T> {\n  value: T\n}\nlet b = Box(value = 1)\nlet v = b.value\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 2), Type::Int);
}

#[test]
fn unknown_receiver_is_unknown_without_errors() {
    // print 是预扫描登记的内建名字（类型 Unknown）：下标/字段访问遇到未知
    // 接收者时返回 Unknown 且不产生诊断。
    let source = "let receiver = print\nlet a = receiver[0]\nlet b = receiver.some_field\n";
    let (output, program) = infer(source);
    assert!(
        output.errors.is_empty(),
        "未知接收者必须沉默: {:?}",
        output.errors
    );
    assert_eq!(let_value_type(&output, &program, 1), Type::Unknown);
    assert_eq!(let_value_type(&output, &program, 2), Type::Unknown);
}

#[test]
fn field_on_non_struct_is_rejected() {
    let (output, _) = infer("let a = 1\nlet b = a.x\n");
    assert!(
        !output.errors.is_empty(),
        "field access on a statically known non-struct receiver must be rejected"
    );
}

#[test]
fn unknown_field_on_struct_is_rejected() {
    let (output, _) = infer("struct S {\n  x: int\n}\nlet s = S(x = 1)\nlet y = s.missing\n");
    assert!(
        !output.errors.is_empty(),
        "unknown field on a statically known struct must be rejected"
    );
}

#[test]
fn export_declaration_is_transparently_inferred() {
    // export 只影响跨模块可见性：被包裹的 let 必须登记绑定并推断其值，
    // 否则后续语句引用该名字会被误报成未绑定。
    let source = "pub let base = 41\nlet answer = base + 1\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(program.stmts.len(), 2, "pub 包裹的 let 必须翻译成一条语句");
    assert_eq!(
        let_value_type(&output, &program, 1),
        Type::Int,
        "exported let 的绑定必须可被后续语句使用"
    );
}

#[test]
fn export_wrapped_fn_body_is_inferred() {
    // export 只影响跨模块可见性：被包裹的 FnDef 体在构造族 3 里照常推断，
    // 函数名也照常登记绑定结论（供 import 投影使用）。
    let source = "pub fn f(x: int) -> int {\nreturn x + 1\n}\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        output.results.expr_type_count(),
        expression_nodes(&program).len(),
        "pub 包裹的函数体表达式节点都要有结论"
    );
    let binding = fn_def_binding(&output, &program);
    assert!(
        matches!(binding, Type::Arrow(..) | Type::ForAll(..)),
        "函数名绑定必须是函数类型: {binding:?}"
    );
}

#[test]
fn incompatible_list_elements_report_mismatch() {
    // **行为变化（C2a）**：不同质 list 字面量恢复旧检查器口径 —— 旧 HM
    // (`hm/infer.rs` list 字面量分支) 报 ListElementTypeMismatch。迁移期这里曾是
    // 未检查的已知缺口，C2a 切换生产入口时已补齐（否则非法程序会静默通过）。
    let (output, program) = infer("let a = [1, \"s\"]\n");
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("List 字面量的元素必须同质")),
        "元素类型不一致必须报 ListElementTypeMismatch: {:?}",
        output.errors
    );
    assert_eq!(let_value_type(&output, &program, 0), Type::Unknown);
}

#[test]
fn dict_index_yields_value_type() {
    let (output, program) = infer("let d = { a: 1, b: 2 }\nlet v = d[\"a\"]\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        let_value_type(&output, &program, 1),
        Type::Union(vec![Type::Int, Type::Nil])
    );
}

#[test]
fn string_index_yields_char() {
    let (output, program) = infer("let s = \"abc\"\nlet c = s[0]\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Char);
}

#[test]
fn empty_container_takes_fresh_element_type() {
    let (output, program) = infer("let xs = []\nlet ys = xs\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert!(
        matches!(let_value_type(&output, &program, 0), Type::List(_)),
        "空列表仍是 list 形状，元素类型用 fresh 元变量占位"
    );
}

#[test]
fn imported_symbols_are_injected_before_inference() {
    // import 预扫描（HIR producer + imports 共享核心）必须把导出符号注入
    // env 与词法基作用域，否则引用 import 的名字会被误报为未绑定。
    let mut modules: HashMap<String, String> = HashMap::new();
    modules.insert(
        "mod_a.mora".to_string(),
        "pub let base = 41\npub fn inc(x: int) -> int {\n  return x\n}\n".to_string(),
    );
    let mut ids = NodeIdGen::new();
    let program = parse_hir("mod \"mod_a.mora\"\nlet a = base\nlet b = inc\n", &mut ids)
        .unwrap_or_else(|lower_errors| panic!("HIR 翻译必须成功: {lower_errors:?}"));
    let output = check_program_with_modules(&program, Some(&modules));
    assert!(
        output.errors.is_empty(),
        "import 符号必须注入 env，否则会误报未绑定: {:?}",
        output.errors
    );
    assert_eq!(
        output.results.binding(program.stmts[1].id()),
        Some(&Type::Int),
        "let a = base 应得到导入 let 的精确类型"
    );
    assert!(
        matches!(
            output.results.binding(program.stmts[2].id()),
            Some(Type::Arrow(..))
        ),
        "let b = inc 应得到导入 task 的函数类型"
    );
}

// ------------------------------------------------------------------
// 构造族 3：FnDef 体推断
// ------------------------------------------------------------------

#[test]
fn fn_body_parameters_feed_return_constraint() {
    // 形参入 env、体里的 a + b 走既有 Numeric 约束；返回注解与体的值类型
    // 相容，整体无诊断。调用点拿到注解的 int 返回类型。
    let source = "fn add(a: int, b: int) -> int {\nreturn a + b\n}\nlet r = add(1, 2)\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
    assert_eq!(
        output.results.expr_type_count(),
        expression_nodes(&program).len(),
        "函数体与实参里的表达式节点都要有结论"
    );
}

#[test]
fn fn_body_return_mismatch_is_reported() {
    // 体返回 true 而注解是 int：Return 约束（return 表达式的类型必须与
    // 返回类型相容）必须报错，而不是被静默吞掉。
    let source = "fn f(x: int) -> int {\nreturn true\n}\n";
    let (output, _program) = infer(source);
    assert!(!output.errors.is_empty(), "返回类型不匹配必须报错");
    assert!(
        output.errors.iter().any(|error| error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("return"))),
        "诊断必须带上 return 约束的来源提示: {:?}",
        output.errors
    );
}

#[test]
fn fn_body_empty_return_must_match_return_type() {
    let ok = infer("fn f() -> nil {\nreturn\n}\n");
    assert!(ok.0.errors.is_empty(), "{:?}", ok.0.errors);
    let bad = infer("fn f() -> int {\nreturn\n}\n");
    assert!(
        !bad.0.errors.is_empty(),
        "空 return 对 int 返回类型必须报错"
    );
}

#[test]
fn polymorphic_fn_body_keeps_two_call_sites_independent() {
    // 第二阶段重新泛化后，函数仍是多态的：两个调用点各自实例化。
    let source =
        "fn identity<T>(x: T) -> T {\nreturn x\n}\nlet a = identity(1)\nlet b = identity(\"s\")\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
    assert_eq!(let_value_type(&output, &program, 2), Type::String);
}

#[test]
fn inferred_return_type_is_visible_to_later_calls() {
    // 未注解的返回类型经体推断收敛成 int，第二阶段回填 scheme 后，后续
    // 调用点必须拿到 int（而不是 Unknown / 自由元变量）。
    let source = "fn answer() {\nreturn 42\n}\nlet a = answer()\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
}

#[test]
fn inferred_parameter_type_is_checked_at_call_site() {
    // 未注解形参经 body 约束落到 int：调用点传 string 必须报错（反例），
    // 传 int 必须无错（正例）。证明重新泛化没有把已约束的形参盲泛化掉。
    let positive = infer("fn double(x) {\nreturn x + 1\n}\nlet a = double(1)\n");
    assert!(positive.0.errors.is_empty(), "{:?}", positive.0.errors);
    let negative = infer("fn double(x) {\nreturn x + 1\n}\nlet a = double(\"s\")\n");
    assert!(
        !negative.0.errors.is_empty(),
        "体推导出形参是 int 后，string 实参必须报错"
    );
}

#[test]
fn recursive_function_body_is_inferred() {
    // 递归调用走预扫描 scheme 的实例化（与旧 HM 一致）；体推断覆盖 if 与
    // return，递归名不会把 body 的元变量带进重新泛化的自由变量集合。
    let source = "fn fact(n: int) -> int {\nif n <= 1 {\nreturn 1\n}\nreturn n * fact(n - 1)\n}\nlet r = fact(5)\n";
    let (output, program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), Type::Int);
    assert!(
        output.results.expr_type_count() > 8,
        "递归函数体必须真的被遍历: {}",
        output.results.expr_type_count()
    );
}

#[test]
fn while_loop_and_assign_are_inferred() {
    // while 条件约束为 bool，循环体在子作用域；Assign 对目标变量施加约束。
    let source = "fn sum_upto(n: int) -> int {\nlet mut total = 0\nlet mut i = 0\nwhile i < n {\ntotal = total + i\ni = i + 1\n}\nreturn total\n}\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);

    let mismatch =
        infer("fn bad(n: int) -> int {\nwhile \"not bool\" {\nreturn 1\n}\nreturn 0\n}\n");
    assert!(!mismatch.0.errors.is_empty(), "while 条件非 bool 必须报错");
}

#[test]
fn assign_type_mismatch_is_reported() {
    let source = "fn f() -> int {\nlet mut x = 1\nx = \"s\"\nreturn x\n}\n";
    let (output, _program) = infer(source);
    assert!(!output.errors.is_empty(), "赋值类型不匹配必须报错");
}

#[test]
fn for_loop_binds_element_type() {
    let source = "fn count(xs: list<int>) -> int {\nlet mut total = 0\nfor x in xs {\ntotal = total + x\n}\nreturn total\n}\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);

    let mismatch = infer(
        "fn bad(xs: list<string>) -> int {\nwhile true {\nreturn 1\n}\nfor x in xs {\nreturn x + 1\n}\nreturn 0\n}\n",
    );
    assert!(
        !mismatch.0.errors.is_empty(),
        "循环变量是 string 时参与算术必须报错"
    );
}

#[test]
fn unknown_body_value_is_guarded() {
    // 未覆盖构造（方法调用）返回 Unknown：Return 不得对返回注解施加约束，
    // 否则合法程序会被误报。这里旧检查器判合法，新推断器也必须沉默。
    let source = "fn f() -> int {\nreturn \"abc\".len()\n}\n";
    let (output, _program) = infer(source);
    assert!(
        output.errors.is_empty(),
        "Unknown 返回类型不得对注解施加约束: {:?}",
        output.errors
    );
}

#[test]
fn body_unknown_value_does_not_leak_annotation_errors() {
    // let 注解参与覆盖类型、初始值 Unknown：不得报错（沿用 Unknown 守卫）。
    let source = "fn f() -> int {\nlet x: int = \"abc\".len()\nreturn 1\n}\n";
    let (output, _program) = infer(source);
    assert!(
        output.errors.is_empty(),
        "Unknown 初始值不得对 let 注解施加约束: {:?}",
        output.errors
    );
}

#[test]
fn nested_blocks_in_body_use_lexical_scopes() {
    let source = "fn f(x: int) -> int {\nif x > 0 {\nlet y = x + 1\nreturn y\n}\nlet y = x - 1\nreturn y\n}\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
}

#[test]
fn logic_operators_and_unary_not_are_covered() {
    let source = "fn f(a: bool, b: bool) -> bool {\nreturn a and b\n}\nfn g(a: bool) -> bool {\nreturn not_marker or !a\n}\n";
    let (output, _program) = infer(source);
    // not_marker 是未绑定变量：旧检查器同样报错；这里只要求 ! 的布尔约束成立。
    assert!(
        output
            .errors
            .iter()
            .any(|error| error.message.contains("Unbound variable 'not_marker'")),
        "or 的操作数必须被遍历: {:?}",
        output.errors
    );
    let bad = infer("fn f(a: int) -> bool {\nreturn !a\n}\n");
    assert!(!bad.0.errors.is_empty(), "! 作用于 int 必须报错");
}

/// `Try` 的 `result<T, E>` 解包路径（旧 HM 口径）：绑定一个 result 类型的
/// 词法变量，在返回目标同为 result 的函数体上下文里解包，应得到 ok 位类型。
#[test]
fn try_unwraps_result_type_per_old_hm() {
    let mut ids = NodeIdGen::new();
    let program = parse_hir("r", &mut ids)
        .unwrap_or_else(|lower_errors| panic!("HIR 翻译必须成功: {lower_errors:?}"));
    let HirStmtKind::Expr(inner) = &program.stmts[0].kind else {
        panic!("`r` 必须翻译成表达式语句");
    };
    let result_ty = Type::Result_(Box::new(Type::Int), Box::new(Type::String));
    let mut arena = TypeArena::new();
    let mut checker = Checker::new(&mut arena);
    checker.push_scope();
    checker.bind_current(
        "r".to_string(),
        Binding {
            mutable: false,
            ty: result_ty.clone(),
            callable: None,
        },
    );
    checker.return_targets.push(result_ty);
    let ty = checker.infer_try(inner, inner.span.span);
    assert_eq!(ty, Type::Int, "`?` 必须解出 result 的 ok 位");
    assert!(
        checker.errors.is_empty(),
        "同族 error 位不得报错: {:?}",
        checker.errors
    );
}

/// `Try` 的名义 Option 枚举解包路径：`Some(T)` / `None` 变体，按接收者泛型
/// 实参代换载荷类型（旧 HM 的 nominal Option-like 分支）。
#[test]
fn try_unwraps_nominal_option_enum() {
    let mut ids = NodeIdGen::new();
    let program = parse_hir("m", &mut ids)
        .unwrap_or_else(|lower_errors| panic!("HIR 翻译必须成功: {lower_errors:?}"));
    let HirStmtKind::Expr(inner) = &program.stmts[0].kind else {
        panic!("`m` 必须翻译成表达式语句");
    };
    let mut arena = TypeArena::new();
    let mut checker = Checker::new(&mut arena);
    checker.enum_layouts.insert(
        "Maybe".to_string(),
        EnumLayout {
            type_params: vec!["T".to_string()],
            const_params: Vec::new(),
            param_kinds: vec![(
                "T".to_string(),
                crate::common::types::GenericParamKind::Type,
            )],
            variants: vec![
                (
                    "Some".to_string(),
                    vec![Type::TypeVar(TypeVarId::Rigid("T".to_string()))],
                ),
                ("None".to_string(), Vec::new()),
            ],
        },
    );
    checker.push_scope();
    checker.bind_current(
        "m".to_string(),
        Binding {
            mutable: false,
            ty: Type::Concrete {
                name: "Maybe".to_string(),
                generics: vec![Type::Int],
                traits: Vec::new(),
            },
            callable: None,
        },
    );
    let ty = checker.infer_try(inner, inner.span.span);
    assert_eq!(ty, Type::Int, "Option 枚举的 `?` 必须解出 Some 载荷类型");
}
// ─────────────────────────────────────────────────────────────────────
// 强类型收口（ADR strong-typing-policy）：判定谓词的语义护栏
// ─────────────────────────────────────────────────────────────────────

/// `is_covered_type` 的唯一语义是「不含 Unknown/Error，可施加子类型约束」。
///
/// `any` / 元变量 / 箭头 / Tensor 都是**可约束**的（不是跳过检查的理由）；
/// 只有含 Unknown/Error 的嵌套类型不可约束。本测试钉住这一语义，防止谓词
/// 被改回「按类型种类跳过」的宽松口径。
#[test]
fn is_covered_type_means_unknown_free() {
    // 可约束：true
    for ty in [
        Type::Any,
        Type::Union(Vec::new()), // 显式 any 注解（空并集 = top）
        Type::Int,
        Type::String,
        Type::List(Box::new(Type::Int)),
        Type::Arrow(Box::new(Type::Int), Box::new(Type::Float), EffectRow::Empty),
        Type::TypeVar(TypeVarId::Meta(0)),
        Type::ForAll(vec![TypeVarId::Meta(1)], Box::new(Type::Int)),
        Type::any_tensor(),
        Type::Concrete {
            name: "Point".to_string(),
            generics: Vec::new(),
            traits: Vec::new(),
        },
    ] {
        assert!(is_covered_type(&ty), "{} 应可施加子类型约束", ty.name());
    }
    // 不可约束：false（Unknown/Error 出现在任意嵌套层）
    for ty in [
        Type::Unknown,
        Type::Error,
        Type::List(Box::new(Type::Unknown)),
        Type::Dict(Box::new(Type::String), Box::new(Type::Unknown)),
        Type::Union(vec![Type::Int, Type::Unknown]),
        Type::Tuple(vec![Box::new(Type::Error)]),
    ] {
        assert!(!is_covered_type(&ty), "{} 不应可施加子类型约束", ty.name());
    }
}

/// `receiver_has_closed_method_set` 的白名单 / 豁免边界。
///
/// 白名单是「方法集合在类型层已建模且封闭」的接收者；豁免参见 ADR
/// strong-typing-policy §6：显式动态值、dyn Trait、模块对象、GpuKernel、
/// Bool/Char/Nil（空方法集且运行期报错）、数值标量（数值塔收窄）与显式 any 键 dict。
#[test]
fn closed_method_set_boundary_is_explicit() {
    let closed = [
        Type::String,
        Type::List(Box::new(Type::Int)),
        Type::Tuple(vec![Box::new(Type::Int)]),
        Type::Result_(Box::new(Type::Int), Box::new(Type::String)),
        Type::Channel(Box::new(Type::Int)),
        Type::TaskHandle(Box::new(Type::Int)),
        Type::any_tensor(),
        Type::Concrete {
            name: "Point".to_string(),
            generics: Vec::new(),
            traits: Vec::new(),
        },
        Type::Context,
        Type::TcpStream,
        Type::TlsStream,
        Type::Dict(Box::new(Type::String), Box::new(Type::Int)),
        Type::Dict(Box::new(Type::String), Box::new(Type::Any)),
        // 并集里每个成员都封闭时才封闭。
        Type::Union(vec![Type::TcpStream, Type::TlsStream]),
    ];
    for ty in closed {
        assert!(
            receiver_has_closed_method_set(&ty),
            "{} 的方法集合应封闭",
            ty.name()
        );
    }
    let open = [
        Type::Any,
        Type::Unknown,
        Type::Error,
        Type::TypeVar(TypeVarId::Meta(0)),
        Type::TraitObject {
            trait_name: "Foo".to_string(),
            generics: Vec::new(),
        },
        Type::BuiltinModule("json".to_string()),
        Type::RandomModule,
        Type::GpuKernel(None),
        Type::Bool,
        Type::Char,
        Type::Nil,
        Type::Int,
        Type::Float,
        Type::Scalar(crate::common::DType::F32),
        Type::Dict(Box::new(Type::Any), Box::new(Type::Any)),
        Type::Dict(Box::new(Type::Union(vec![])), Box::new(Type::Int)),
        // 并集含开放成员 → 不封闭。
        Type::Union(vec![Type::String, Type::Unknown]),
    ];
    for ty in open {
        assert!(
            !receiver_has_closed_method_set(&ty),
            "{} 的方法集合不应封闭",
            ty.name()
        );
    }
}
