//! 构造族 3（FnDef 体推断）的公开入口集成测试。
//!
//! 每个样例同时跑两条管线：
//! - 旧管线：旧前端 compile + 旧类型检查器；
//! - 新管线：parse_hir + hir_hm::infer_program。
//!
//! 硬门禁方向与 tests/hir_hm_differential.rs 一致：旧检查器判合法 ⇒ 新推断器
//! 必须无错（允许漏报、禁止误报）。样例全部是「旧判合法」的、带函数体的程序，
//! 覆盖构造族 3 的验收点：形参/返回约束、泛型两阶段签名、递归与互递归、
//! while/for、赋值、条件里的 and/or/!、export 透明遍历、Unknown 守卫。

use mora::common::types::Type;
use mora::hir::{HirStmtKind, NodeIdGen, parse_hir};
use mora::typeck::hir_hm::infer_program;

/// 旧管线是否判为合法（解析失败按不合法计）。
fn old_pipeline_is_legal(source: &str) -> bool {
    match mora::test_support::pipeline::compile(source) {
        Ok((_program, witnesses)) => mora::test_support::pipeline::errors_of(&witnesses).is_empty(),
        Err(_) => false,
    }
}

/// 新管线（parse_hir + hir_hm）的诊断文本。
fn new_pipeline_errors(source: &str) -> Vec<String> {
    let mut ids = NodeIdGen::new();
    let (program, lower_errors) = parse_hir(source, &mut ids);
    assert!(
        lower_errors.is_empty(),
        "CST→HIR 翻译必须成功: {lower_errors:?}"
    );
    infer_program(&program)
        .errors
        .iter()
        .map(|error| format!("{}:{}: {}", error.line, error.column, error.message))
        .collect()
}

/// 构造族 3 的样例：(名字, 源码)。
const FAMILY3_SAMPLES: &[(&str, &str)] = &[
    (
        "annotated_params",
        "task add(a: int, b: int): int\nreturn a + b\nend\nlet r = add(1, 2)\n",
    ),
    (
        "generic_identity",
        "task identity<T>(x: T): T\nreturn x\nend\n\
         let a = identity(1)\nlet b = identity(\"s\")\n",
    ),
    (
        "inferred_return",
        "task answer()\nreturn 42\nend\nlet a = answer()\n",
    ),
    (
        "inferred_param",
        "task double(x)\nreturn x + 1\nend\nlet a = double(1)\n",
    ),
    (
        "recursive_factorial",
        "task fact(n: int): int\nif n <= 1\nreturn 1\nend\n\
         return n * fact(n - 1)\nend\nlet r = fact(5)\n",
    ),
    (
        "mutual_recursion",
        "task even(n: int): bool\nif n == 0\nreturn true\nend\nreturn odd(n - 1)\nend\n\
         task odd(n: int): bool\nif n == 0\nreturn false\nend\nreturn even(n - 1)\nend\n\
         let r = even(10)\n",
    ),
    (
        "while_and_assign",
        "task sum_upto(n: int): int\nlet total = 0\nlet i = 0\n\
         while i < n\ntotal = total + i\ni = i + 1\nend\nreturn total\nend\n",
    ),
    (
        "for_loop",
        "task count(xs: list<int>): int\nlet total = 0\n\
         for x in xs\ntotal = total + x\nend\nreturn total\nend\n",
    ),
    (
        "nested_blocks",
        "task f(x: int): int\nif x > 0\nlet y = x + 1\nreturn y\nend\n\
         let y = x - 1\nreturn y\nend\n",
    ),
    (
        "export_task",
        "export task inc(x: int): int\nreturn x + 1\nend\n",
    ),
    (
        "unknown_guard",
        "task f(): int\nreturn \"abc\".len()\nend\n",
    ),
    (
        "logic_operators",
        "task both(a: bool, b: bool): bool\nreturn a and b\nend\n\
         task neg(a: bool): bool\nreturn !a\nend\n",
    ),
];

#[test]
fn family3_samples_are_legal_in_old_pipeline() {
    // 差分门禁的前提：旧检查器判这些样例合法。若不成立，样例本身要换。
    for (name, source) in FAMILY3_SAMPLES {
        assert!(
            old_pipeline_is_legal(source),
            "样例 '{name}' 必须被旧检查器判为合法，否则差分方向失去意义"
        );
    }
}

#[test]
fn family3_legal_samples_have_no_hir_hm_errors() {
    let mut checked = 0usize;
    let mut false_positives: Vec<(&str, Vec<String>)> = Vec::new();
    for (name, source) in FAMILY3_SAMPLES {
        if !old_pipeline_is_legal(source) {
            continue;
        }
        checked += 1;
        let errors = new_pipeline_errors(source);
        if !errors.is_empty() {
            false_positives.push((name, errors));
        }
    }
    println!(
        "构造族 3 合成差分：样例 {}，旧判合法 {}，误报 {}",
        FAMILY3_SAMPLES.len(),
        checked,
        false_positives.len()
    );
    for (name, errors) in &false_positives {
        println!("误报 '{name}': {errors:?}");
    }
    assert_eq!(
        checked,
        FAMILY3_SAMPLES.len(),
        "全部样例都必须被旧检查器判合法"
    );
    assert_eq!(
        false_positives.len(),
        0,
        "新推断器不得拒绝旧检查器判为合法的函数体（允许漏报，禁止误报）"
    );
}

#[test]
fn family3_inferred_types_are_visible_through_public_results() {
    let source = "task identity<T>(x: T): T\nreturn x\nend\n\
                  let a = identity(1)\nlet b = identity(\"s\")\n\
                  task answer()\nreturn 42\nend\nlet c = answer()\n";
    let mut ids = NodeIdGen::new();
    let (program, lower_errors) = parse_hir(source, &mut ids);
    assert!(
        lower_errors.is_empty(),
        "CST→HIR 翻译必须成功: {lower_errors:?}"
    );
    let output = infer_program(&program);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let mut findings: Vec<(String, Type)> = Vec::new();
    for stmt in &program.stmts {
        if let HirStmtKind::Let { name, .. } = &stmt.kind {
            let ty = output
                .results
                .binding(stmt.id)
                .cloned()
                .unwrap_or(Type::Unknown);
            findings.push((name.clone(), ty));
        }
    }
    let by_name = |name: &str| {
        findings
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, ty)| ty.clone())
            .unwrap_or(Type::Unknown)
    };
    assert_eq!(by_name("a"), Type::Int, "泛型调用点 #1 必须是 int");
    assert_eq!(by_name("b"), Type::String, "泛型调用点 #2 必须是 string");
    assert_eq!(
        by_name("c"),
        Type::Int,
        "体推断出的返回类型必须对后续调用可见"
    );
}
