//! 构造族 4（impl/trait 方法体 + 闭包体 + MethodCall 分派）的公开入口集成测试。
//!
//! 每个正向样例同时跑两条管线：
//! - 旧管线：旧前端 compile + 旧类型检查器；
//! - 新管线：parse_hir + hir_hm::infer_program。
//!
//! 硬门禁方向与 tests/hir_hm_differential.rs 一致：旧检查器判合法 ⇒ 新推断器
//! 必须无错（允许漏报、禁止误报）。另外直接断言「查表真的命中并给出精确返回
//! 类型」「方法体真的被推断（体内未绑定名会报）」「impl 方法效果行进入方法
//! 分派与 import 投影」。

use std::collections::HashMap;

use mora::common::types::Type;
use mora::hir::{HirProgram, HirStmtKind, NodeIdGen, parse_hir};
use mora::typeck::hir_hm::{HirInferOutput, infer_program};
use mora::typeck::modules::hir::collect_imported_symbols_hir;

/// 解析并翻译到 HIR；翻译必须无缺口。
fn lower(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("HIR 翻译必须成功: {errors:?}"))
}

fn infer(source: &str) -> (HirInferOutput, HirProgram) {
    let program = lower(source);
    let output = infer_program(&program);
    (output, program)
}

fn virtual_modules(entries: &[(&str, &str)]) -> HashMap<String, String> {
    entries
        .iter()
        .map(|(path, source)| ((*path).to_string(), (*source).to_string()))
        .collect()
}

/// 旧管线是否判为合法（解析失败按不合法计）。
fn old_pipeline_is_legal(source: &str) -> bool {
    match mora::test_support::pipeline::compile(source) {
        Ok((_program, witnesses)) => mora::test_support::pipeline::errors_of(&witnesses).is_empty(),
        Err(_) => false,
    }
}

fn error_texts(output: &HirInferOutput) -> Vec<String> {
    output
        .errors
        .iter()
        .map(|error| error.message.clone())
        .collect()
}

/// 顶层 let 的绑定类型（按名字查找，找不到返回 Unknown）。
fn let_type(output: &HirInferOutput, program: &HirProgram, name: &str) -> Type {
    for stmt in &program.stmts {
        if let HirStmtKind::Let { name: binding, .. } = &stmt.kind
            && binding == name
        {
            return output
                .results
                .binding(stmt.id())
                .cloned()
                .unwrap_or(Type::Unknown);
        }
    }
    Type::Unknown
}

/// FnDef 名对应的最终效果行标签。
fn fn_row_labels(output: &HirInferOutput, name: &str) -> Vec<String> {
    output
        .fn_effect_rows
        .get(name)
        .map(|row| row.labels().into_iter().map(String::from).collect())
        .unwrap_or_default()
}

/// impl 方法名对应的最终效果行标签（按规范身份中的声明字段查询）。
fn method_row_labels(
    output: &HirInferOutput,
    trait_name: &str,
    target: &str,
    method: &str,
) -> Vec<String> {
    output
        .method_effect_rows
        .iter()
        .find_map(|(key, row)| match key {
            mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == trait_name
                    && key.target_type == target
                    && key.method == method =>
            {
                Some(row.labels().into_iter().map(String::from).collect())
            }
            _ => None,
        })
        .unwrap_or_default()
}

fn assert_legal_and_silent(source: &str, label: &str) {
    assert!(
        old_pipeline_is_legal(source),
        "样例 '{label}' 必须被旧检查器判为合法，否则差分方向失去意义"
    );
    let (output, _program) = infer(source);
    assert!(
        output.errors.is_empty(),
        "样例 '{label}' 不得被新推断器误报: {:?}",
        error_texts(&output)
    );
}

// ----------------------------------------------------------------------
// impl 方法体推断
// ----------------------------------------------------------------------

#[test]
fn impl_method_self_field_access_infers_return() {
    let source = "struct Point\n  x: int\n  y: int\nend\n\
                  impl Point\n  task sum(self): int\n    return self.x + self.y\n  end\nend\n\
                  let p = Point(x = 1, y = 2)\nlet total = p.sum()\n";
    assert_legal_and_silent(source, "impl_method_self_field_access");
    let (output, program) = infer(source);
    assert_eq!(
        let_type(&output, &program, "total"),
        Type::Int,
        "impl 方法体的返回注解必须成为调用点返回类型"
    );
}

#[test]
fn impl_method_body_is_really_inferred() {
    // 方法体里的未绑定名字必须报错，证明体真的被遍历（不是只登记签名）。
    let source = "struct S\n  x: int\nend\nimpl S\n  task bad(self): int\n    return missing_value\n  end\nend\n";
    let (output, _program) = infer(source);
    assert!(
        error_texts(&output)
            .iter()
            .any(|text| text.contains("Unbound variable 'missing_value'")),
        "impl 方法体必须真的被推断: {:?}",
        error_texts(&output)
    );
}

#[test]
fn impl_method_call_on_self_dispatches() {
    let source = "struct Counter\n  x: int\nend\n\
                  impl Counter\n  task inc(self): int\n    return self.x + 1\n  end\n\
                  task twice(self): int\n    return self.inc() + self.inc()\n  end\nend\n\
                  let c = Counter(x = 1)\nlet r = c.twice()\n";
    assert_legal_and_silent(source, "self_method_call");
    let (output, program) = infer(source);
    assert_eq!(let_type(&output, &program, "r"), Type::Int);
}

#[test]
fn impl_method_reports_argument_mismatch() {
    let source = "struct S\n  x: int\nend\nimpl S\n  task scale(self, n: int): int\n    return n * 2\n  end\nend\nlet s = S(x = 1)\nlet bad = s.scale(\"oops\")\n";
    let (output, _program) = infer(source);
    assert!(!output.errors.is_empty(), "impl 方法实参类型不匹配必须报错");
}

#[test]
fn generic_impl_substitutes_receiver_type_arguments() {
    let source = "struct Box<T>\n  value: T\nend\n\
                  impl<T> Box<T>\n  task put(self, v: T): T\n    return v\n  end\nend\n\
                  let b = Box(value = 1)\nlet y = b.put(5)\n";
    assert_legal_and_silent(source, "generic_impl");
    let (output, program) = infer(source);
    assert_eq!(
        let_type(&output, &program, "y"),
        Type::Int,
        "泛型 impl 的实参必须把 T 代换成收到的 int"
    );
}

// ----------------------------------------------------------------------
// trait 默认体 / trait impl
// ----------------------------------------------------------------------

#[test]
fn trait_default_body_is_inferred() {
    let source = "trait Labelled\n  task label(self): string\n    return \"item\"\n  end\nend\n\
                  struct S\n  x: int\nend\nimpl Labelled for S\nend\n\
                  let s = S(x = 1)\nlet name = s.label()\n";
    assert_legal_and_silent(source, "trait_default");
    let (output, program) = infer(source);
    assert_eq!(
        let_type(&output, &program, "name"),
        Type::String,
        "trait 默认方法必须能被实现类型分派到并返回声明的 string"
    );
}

#[test]
fn trait_impl_method_body_is_inferred() {
    let source = "trait Measured\n  task size(self): int\nend\n\
                  struct S\n  n: int\nend\n\
                  impl Measured for S\n  task size(self): int\n    return self.n\n  end\nend\n\
                  let s = S(n = 3)\nlet size = s.size()\n";
    assert_legal_and_silent(source, "trait_impl_method");
    let (output, program) = infer(source);
    assert_eq!(let_type(&output, &program, "size"), Type::Int);
}

#[test]
fn trait_default_body_reports_unbound_variable() {
    let source = "trait Broken\n  task bad(self): int\n    return nope\n  end\nend\n";
    let (output, _program) = infer(source);
    assert!(
        error_texts(&output)
            .iter()
            .any(|text| text.contains("Unbound variable 'nope'")),
        "trait 默认体必须真的被推断: {:?}",
        error_texts(&output)
    );
}

// ----------------------------------------------------------------------
// MethodCall 分派：优先本模块方法表，其次复用纯函数表
// ----------------------------------------------------------------------

#[test]
fn method_call_reuses_builtin_pure_table() {
    let source = "let xs = [1, 2, 3]\nlet n = xs.len()\nlet s = \"abc\"\nlet u = s.upper()\n";
    assert_legal_and_silent(source, "builtin_table");
    let (output, program) = infer(source);
    assert_eq!(let_type(&output, &program, "n"), Type::Int);
    assert_eq!(let_type(&output, &program, "u"), Type::String);
}

#[test]
fn method_call_reuses_module_pure_table() {
    let source = "let text = json.stringify(1)\n";
    assert_legal_and_silent(source, "module_table");
    let (output, program) = infer(source);
    assert_eq!(
        let_type(&output, &program, "text"),
        Type::String,
        "模块命名空间方法必须走 module_method_type"
    );
}

#[test]
fn unknown_method_on_static_receiver_is_rejected() {
    // 强类型收口（ADR strong-typing-policy）：查表链未命中、接收者方法集合封闭
    // （这里是名义 struct S）时，未知方法名是静态错误。此前迁移期口径是
    // 「返回 Unknown 且不报错」；本次收口后行为方向反转，旧断言同步改写。
    let source = "struct S\n  x: int\nend\nlet s = S(x = 1)\nlet v = s.definitely_missing()\n";
    let (output, program) = infer(source);
    assert!(
        !output.errors.is_empty(),
        "静态已知接收者上的未知方法必须报错"
    );
    assert!(
        error_texts(&output)
            .iter()
            .any(|text| text.contains("unknown method")),
        "诊断应点名未知方法: {:?}",
        error_texts(&output)
    );
    assert_eq!(let_type(&output, &program, "v"), Type::Unknown);
}

// ----------------------------------------------------------------------
// 闭包体推断与高阶调用
// ----------------------------------------------------------------------

#[test]
fn closure_body_is_inferred_through_arrow_value_call() {
    let source = "let inc = fn(x: int) x + 1 end\nlet y = inc(41)\n";
    assert_legal_and_silent(source, "closure_call");
    let (output, program) = infer(source);
    assert_eq!(
        let_type(&output, &program, "y"),
        Type::Int,
        "闭包体的值类型必须成为箭头返回位并被调用点使用"
    );
}

#[test]
fn closure_parameter_annotation_checks_call_argument() {
    let source = "let id = fn(x: int) x end\nlet ok = id(1)\nlet bad = id(\"s\")\n";
    let (output, program) = infer(source);
    assert_eq!(let_type(&output, &program, "ok"), Type::Int);
    assert!(
        !output.errors.is_empty(),
        "闭包形参注解必须对调用实参施加约束"
    );
}

#[test]
fn two_argument_closure_arrow_is_curried() {
    let source = "let add = fn(a: int, b: int) a + b end\nlet r = add(1, 2)\n";
    assert_legal_and_silent(source, "curried_closure");
    let (output, program) = infer(source);
    assert_eq!(let_type(&output, &program, "r"), Type::Int);
    let closure_ty = let_type(&output, &program, "add");
    assert!(
        matches!(closure_ty, Type::Arrow(..) | Type::ForAll(..)),
        "闭包绑定必须是箭头类型: {closure_ty:?}"
    );
}

// ----------------------------------------------------------------------
// 效果行联动
// ----------------------------------------------------------------------

#[test]
fn method_effect_row_enters_call_site_row() {
    let source = "struct Emitter\n  x: int\nend\n\
                  impl Emitter\n  task emit(self): int ! io\n    return perform io()\n  end\nend\n\
                  task caller(): int\n  let e = Emitter(x = 1)\n  return e.emit()\nend\n";
    assert_legal_and_silent(source, "method_effect_call_site");
    let (output, _program) = infer(source);
    assert_eq!(
        fn_row_labels(&output, "caller"),
        vec!["io"],
        "调用 impl 方法时调用方行必须合并被调方法的行"
    );
}

#[test]
fn self_method_effect_row_flows_inside_impl_body() {
    let source = "struct Emitter\n  x: int\nend\n\
                  impl Emitter\n  task emit(self): int ! io\n    return perform io()\n  end\n\
                  task twice(self): int\n    return self.emit()\n  end\nend\n";
    assert_legal_and_silent(source, "self_method_effect");
    let (output, _program) = infer(source);
    assert_eq!(
        method_row_labels(&output, "", "Emitter", "twice"),
        vec!["io"],
        "impl 方法体里的 self 方法调用必须把效果行带进本方法行"
    );
    assert_eq!(
        method_row_labels(&output, "", "Emitter", "emit"),
        vec!["io"]
    );
}

#[test]
fn impl_method_effect_rows_project_through_imports() {
    let modules = virtual_modules(&[(
        "mod_eff.mora",
        "export struct S\n  x: int\nend\n\
         export impl S\n\
           task emit(self): int ! io\n    return perform io()\n  end\n\
           task twice(self): int\n    return self.emit()\n  end\n\
         end\n",
    )]);
    let root = lower("import \"mod_eff.mora\"\n");
    let (symbols, errors) = collect_imported_symbols_hir(&root, Some(&modules));
    assert!(errors.is_empty(), "导入预扫描不应报错: {errors:?}");
    let emit = symbols
        .inherent_impls
        .iter()
        .find(|(key, _)| key.target_type == "S" && key.method == "emit")
        .map(|(_, signature)| signature)
        .expect("export impl 的方法必须可见");
    assert_eq!(
        emit.effect_row.labels(),
        vec!["io"],
        "impl 方法的效果行必须投影成真实行（注解）"
    );
    let twice = symbols
        .inherent_impls
        .iter()
        .find(|(key, _)| key.target_type == "S" && key.method == "twice")
        .map(|(_, signature)| signature)
        .expect("export impl 的第二个方法必须可见");
    assert_eq!(
        twice.effect_row.labels(),
        vec!["io"],
        "无注解的 impl 方法也必须投影体推断行（经方法分派合并）"
    );
}

#[test]
fn annotated_method_body_effect_mismatch_is_reported() {
    let source = "struct S\n  x: int\nend\nimpl S\n  task bad(self): int ! pure\n    return perform Eff()\n  end\nend\n";
    let (output, _program) = infer(source);
    assert!(
        error_texts(&output)
            .iter()
            .any(|text| text.contains("method 'S::bad'") && text.contains("Eff")),
        "impl 方法闭注解必须拒绝体里的越界标签: {:?}",
        error_texts(&output)
    );
}

// ----------------------------------------------------------------------
// 差分方向：旧合法 ⇒ 新无错
// ----------------------------------------------------------------------

/// 构造族 4 的合法样例集合（全部由上面的正向用例复用）。
const FAMILY4_LEGAL_SAMPLES: &[(&str, &str)] = &[
    (
        "impl_method",
        "struct Point\n  x: int\n  y: int\nend\nimpl Point\n  task sum(self): int\n    return self.x + self.y\n  end\nend\nlet p = Point(x = 1, y = 2)\nlet total = p.sum()\n",
    ),
    (
        "self_method_chain",
        "struct Counter\n  x: int\nend\nimpl Counter\n  task inc(self): int\n    return self.x + 1\n  end\n  task twice(self): int\n    return self.inc() + self.inc()\n  end\nend\nlet c = Counter(x = 1)\nlet r = c.twice()\n",
    ),
    (
        "trait_default",
        "trait Labelled\n  task label(self): string\n    return \"item\"\n  end\nend\nstruct S\n  x: int\nend\nimpl Labelled for S\nend\nlet s = S(x = 1)\nlet name = s.label()\n",
    ),
    (
        "closure",
        "let inc = fn(x: int) x + 1 end\nlet y = inc(41)\n",
    ),
    (
        "builtin_table",
        "let xs = [1, 2, 3]\nlet n = xs.len()\nlet s = \"abc\"\nlet u = s.upper()\n",
    ),
    ("module_table", "let text = json.stringify(1)\n"),
];

#[test]
fn family4_legal_samples_have_no_hir_hm_errors() {
    let mut checked = 0usize;
    let mut false_positives: Vec<(&str, Vec<String>)> = Vec::new();
    for (name, source) in FAMILY4_LEGAL_SAMPLES {
        if !old_pipeline_is_legal(source) {
            continue;
        }
        checked += 1;
        let (output, _program) = infer(source);
        if !output.errors.is_empty() {
            false_positives.push((name, error_texts(&output)));
        }
    }
    assert_eq!(
        checked,
        FAMILY4_LEGAL_SAMPLES.len(),
        "全部样例都必须被旧检查器判合法"
    );
    assert_eq!(
        false_positives.len(),
        0,
        "新推断器不得拒绝旧检查器判为合法的程序: {false_positives:?}"
    );
}

#[test]
fn family4_infer_visits_method_and_closure_bodies() {
    // 可调用体真的被遍历：每个表达式节点都有类型结论（含方法体 / 闭包体）。
    let source = "struct S\n  x: int\nend\nimpl S\n  task get(self): int\n    return self.x\n  end\nend\nlet f = fn(v: int) v * 2 end\nlet s = S(x = 1)\nlet a = s.get()\nlet b = f(a)\n";
    assert_legal_and_silent(source, "coverage");
    let (output, program) = infer(source);
    let total = mora::hir::expression_nodes(&program).len();
    assert_eq!(
        output.results.expr_type_count(),
        total,
        "方法体与闭包体里的表达式节点都必须有结论"
    );
}
