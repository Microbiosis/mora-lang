//! D2 强类型收口的负例语料（ADR `strong-typing-policy`）。
//!
//! 每个负例都必须是**编译期**拒绝：静态已知类型之间的赋值/参数/返回/运算/方法名
//! 检查一律执行，只有操作数含开放成分（Any/Unknown/TypeVar）时才允许静默。
//! 文件同时包含「保留项」正例（`any` 显式逃逸、`dyn Trait` 运行期分派、
//! Bool/Nil/Char 空方法集、数值标量与 dict 的动态语义），证明保留边界被精确执行，
//! 不是靠漏检查通过。

use std::collections::HashMap;

use mora::mir::control::OptLevel;
use mora::pipeline::{self, PipelineError};
use mora::test_support::pipeline as test_pipeline;

/// 编译并返回类型诊断消息。语法层必须可编译（负例都是类型错误，不是语法错误）。
fn diagnostics(source: &str) -> Vec<String> {
    let (_prog, errors) = test_pipeline::compile(source)
        .unwrap_or_else(|error| panic!("负例必须是语法合法的程序: {error}\n---\n{source}"));
    errors.iter().map(|error| error.message.clone()).collect()
}

/// 断言被拒绝，且至少一条诊断包含 `needle`。
fn assert_rejected(name: &str, source: &str, needle: &str) {
    let messages = diagnostics(source);
    assert!(
        !messages.is_empty(),
        "[{name}] 必须被编译期拒绝; src={source:?}"
    );
    assert!(
        messages.iter().any(|message| message.contains(needle)),
        "[{name}] 诊断应包含 {needle:?}; 实际: {messages:?}\n  src={source:?}"
    );
}

/// 断言编译通过（保留项正例）。
fn assert_accepted(name: &str, source: &str) {
    let messages = diagnostics(source);
    assert!(
        messages.is_empty(),
        "[{name}] 应通过编译; 实际诊断: {messages:?}\n  src={source:?}"
    );
}

// ─────────────────────────────────────────────────────────────────────
// 1. 赋值方向：显式类型标注不得隐式放宽
// ─────────────────────────────────────────────────────────────────────

#[test]
fn assignment_to_annotation_is_checked() {
    assert_rejected(
        "string_from_int",
        "let x: string = 1\nx\n",
        "expected string",
    );
    assert_rejected("int_from_float", "let x: int = 1.5\nx\n", "expected int");
    assert_rejected(
        "list_of_number_from_string",
        "let x: list<number> = \"text\"\nx\n",
        "expected list",
    );
    // Int -> Float 是语言数值塔允许的拓宽，不是放宽。
    assert_accepted("int_widens_to_float", "let x: float = 1\nx\n");
}

// ─────────────────────────────────────────────────────────────────────
// 2. 参数方向：本地函数与具名实参
// ─────────────────────────────────────────────────────────────────────

#[test]
fn function_argument_types_are_checked() {
    assert_rejected(
        "positional_arg",
        "task f(x: int): int\n  return x\nend\nf(\"s\")\n",
        "expected int",
    );
    assert_rejected(
        "named_arg",
        "task g(a: int): int\n  return a\nend\ng(a = \"s\")\n",
        "expected int",
    );
}

// ─────────────────────────────────────────────────────────────────────
// 3. 返回方向：return 值与体值都要相容
// ─────────────────────────────────────────────────────────────────────

#[test]
fn return_types_are_checked() {
    assert_rejected(
        "return_statement",
        "task f(): string\n  return 1\nend\nf()\n",
        "expected string",
    );
    assert_rejected(
        "body_value",
        "task f(): int\n  1.5\nend\nf()\n",
        "expected int",
    );
}

// ─────────────────────────────────────────────────────────────────────
// 4. 泛型不变性：channel<T> 不协变
// ─────────────────────────────────────────────────────────────────────

#[test]
fn channel_element_type_is_invariant() {
    assert_rejected(
        "channel_int_to_float",
        "let a: channel<int> = channel(0)\nlet b: channel<float> = a\nb\n",
        "expected int",
    );
    // 同一元素类型可以赋值（正例，防「把不变性实现成谁也不相容」）。
    assert_accepted(
        "channel_same_int",
        "let a: channel<int> = channel(0)\nlet b: channel<int> = a\nb\n",
    );
}

// ─────────────────────────────────────────────────────────────────────
// 5. 容器同质：list / dict 字面量
// ─────────────────────────────────────────────────────────────────────

#[test]
fn container_literals_must_be_homogeneous() {
    assert_rejected(
        "list_hetero",
        "let xs: list<number> = [1, \"a\"]\nxs\n",
        "下标 1",
    );
    assert_rejected("dict_hetero", "let d = {a: 1, b: \"x\"}\nd\n", "键 'b'");
}

// ─────────────────────────────────────────────────────────────────────
// 6. 算术/比较类型不匹配
// ─────────────────────────────────────────────────────────────────────

#[test]
fn arithmetic_operand_types_are_checked() {
    assert_rejected("int_plus_string", "1 + \"x\"\n", "numeric or string type");
    assert_rejected("string_minus_int", "\"a\" - 1\n", "numeric type");
    assert_rejected("int_plus_nil", "let n = nil\n1 + n\n", "");
}

// ─────────────────────────────────────────────────────────────────────
// 7. 未知方法：静态已知接收者上的方法名封闭
// ─────────────────────────────────────────────────────────────────────

#[test]
fn unknown_method_on_static_receiver_is_rejected() {
    let cases: &[(&str, &str)] = &[
        ("list", "let xs = [1]\nxs.bogus()\n"),
        ("string", "\"abc\".bogus()\n"),
        ("tensor", "Tensor::ones([2], \"f32\", \"cpu\").bogus()\n"),
        ("channel", "let c = channel(1)\nc.bogus()\n"),
        ("result", "let r = Ok(1)\nr.bogus()\n"),
        (
            "struct",
            "struct P\n  a: int\nend\nlet p = P(a = 1)\np.bogus()\n",
        ),
        ("enum", "enum E\n  A\nend\nlet e = E::A\ne.bogus()\n"),
        ("tuple", "let t = (1, \"x\")\nt.bogus()\n"),
    ];
    for (name, source) in cases {
        assert_rejected(name, source, "unknown method");
    }
    // 诊断必须点名接收者类型，供用户定位（不是泛泛的「类型不匹配」）。
    let messages = diagnostics("let xs = [1]\nxs.bogus()\n");
    assert!(
        messages.iter().any(|message| message.contains("list<int>")),
        "未知方法诊断应点名接收者类型: {messages:?}"
    );
}

/// JSON 投影 / 数值转换 / 列表统计这些运行期已实现的方法，必须在静态层可解析，
/// 且错误标注被拒绝（补齐规则后双向闭合）。
#[test]
fn runtime_methods_are_resolvable_and_typed() {
    assert_accepted(
        "list_stats_and_sort",
        "let xs = [3, 1, 2]\nlet a = xs.sum()\nlet b = xs.sort()\nlet c = xs.mean()\n",
    );
    assert_accepted(
        "json_projections",
        "let d = \"{\\\"a\\\": 1}\"\nlet p = d.json()\nlet q = {a: 1}.json()\n",
    );
    assert_accepted(
        "numeric_math_methods",
        "let f = 2.5\nlet a = f.abs()\nlet b = f.sqrt()\nlet c = f.to_int()\n",
    );
    assert_rejected(
        "list_sum_misannotated",
        "let xs = [1, 2]\nlet bad: string = xs.sum()\nbad\n",
        "expected string",
    );
    assert_rejected(
        "json_misannotated",
        "let d = {a: 1}\nlet bad: string = d.json()\nbad\n",
        "expected string",
    );
}

// ─────────────────────────────────────────────────────────────────────
// 8. 导入模块：模块体错误必须被报出（与根程序同一口径）
// ─────────────────────────────────────────────────────────────────────

/// 导入模块体的类型错误出现在根程序诊断里，并带 `in imported module` 前缀。
///
/// 这是「移除 imported_module 宽松模式」的行为判据：模块体不再豁免。
#[test]
fn imported_module_body_errors_are_reported() {
    let mut modules: HashMap<String, String> = HashMap::new();
    modules.insert(
        "badmod".to_string(),
        "export task g(): int\n  let x: string = 1\n  return 0\nend\n".to_string(),
    );
    let error = pipeline::compile_source_with_diagnostics(
        "import \"badmod\"\ng()\n",
        Some(&modules),
        OptLevel::default(),
    )
    .expect_err("导入模块体内的类型错误必须让根程序编译失败");
    match error {
        PipelineError::Typeck(errors) => {
            assert!(
                errors
                    .iter()
                    .any(|error| error.message.contains("in imported module 'badmod'")),
                "模块体诊断应带导入模块前缀: {errors:?}"
            );
            assert!(
                errors
                    .iter()
                    .any(|error| error.message.contains("expected string")),
                "模块体诊断应保留原始类型错误: {errors:?}"
            );
        }
        other => panic!("期望 Typeck 分类，实际 {other}"),
    }
}

/// 导入模块的导出函数按箭头签名检查实参（不是「导入即 Any」）。
#[test]
fn imported_function_arguments_are_checked() {
    let mut modules: HashMap<String, String> = HashMap::new();
    modules.insert(
        "negmod".to_string(),
        "export task f(x: int): int\n  return x\nend\n".to_string(),
    );
    let error = pipeline::compile_source_with_diagnostics(
        "import \"negmod\"\nf(\"s\")\n",
        Some(&modules),
        OptLevel::default(),
    )
    .expect_err("导入函数实参类型不匹配必须被拒绝");
    match error {
        PipelineError::Typeck(errors) => assert!(
            errors
                .iter()
                .any(|error| error.message.contains("expected int")),
            "应报实参方向错误: {errors:?}"
        ),
        other => panic!("期望 Typeck 分类，实际 {other}"),
    }
    // 同一模块的正确调用必须通过（防「导入函数一律拒绝」）。
    let ok = pipeline::compile_source_with_diagnostics(
        "import \"negmod\"\nf(1)\n",
        Some(&modules),
        OptLevel::default(),
    );
    assert!(ok.is_ok(), "导入函数的正确调用应通过: {ok:?}");
}

/// 注解里的 `unknown` / 残缺类型语法不能当「跳过初始化值检查」的逃逸口。
///
/// R1-5 把恢复值拦截前移到 HIR 类型语法边界：两者都产生稳定的 `E2001` 语法诊断，
/// 不再进入类型检查；`any` 仍是语言显式动态逃逸。
#[test]
fn unknown_annotation_is_not_a_skip_hatch() {
    for source in ["let x: unknown = 1\nx\n", "let x: list<> = [1]\nx\n"] {
        let error = pipeline::compile_source_with_diagnostics(source, None, OptLevel::default())
            .expect_err("recovery type syntax must fail at the HIR boundary");
        match error {
            PipelineError::Syntax(message) => {
                assert!(
                    message.contains("recovery value") || message.contains("generic argument list"),
                    "unexpected HIR boundary diagnostic: {message}"
                );
            }
            other => panic!("expected syntax boundary diagnostic, got {other:?}"),
        }
    }
    assert_accepted("any_annotation", "let x: any = 1\nx\n");
}

// ─────────────────────────────────────────────────────────────────────
// 9. 保留项正例：这些是语言语义，不是漏检查
// ─────────────────────────────────────────────────────────────────────

/// `any` 是显式动态逃逸：`any` 接收者上的任意方法、任意字段都按动态值处理。
#[test]
fn explicit_any_is_a_dynamic_escape() {
    assert_accepted("any_method", "let x: any = 1\nx.bogus()\n");
    assert_accepted("any_field", "let x: any = 1\nlet y = x.whatever\n");
    assert_accepted(
        "any_call_param",
        "task f(v: any): any\n  return v\nend\nf(1)\n",
    );
}

/// `dyn Trait` 的方法集在运行期按实际 impl 分派，静态层保持开放。
#[test]
fn dyn_trait_dispatch_stays_runtime() {
    assert_accepted("dyn_method", "let x: dyn Foo = 1\nx.anything()\n");
}

/// Bool / Char / Nil 的方法集为空，运行期以「Can only call methods on …」报错。
///
/// 证据：tests/value_methods_census.rs 的 D171 护栏把这一形态钉成运行期错误。
#[test]
fn empty_method_set_receivers_stay_runtime_errors() {
    assert_accepted("bool_method", "true.anything()\n");
    assert_accepted("nil_method", "nil.anything()\n");
    assert_accepted("char_method", "'c'.anything()\n");
}

/// 数值标量可能来自数值塔对未定元变量的收窄（trace_dag 泛型闭包），
/// 静态无法区分「真标量」与「运行期为 Tensor」，故方法名保持运行期解析。
#[test]
fn scalar_receiver_method_names_stay_runtime() {
    assert_accepted("scalar_method", "let n = 1\nn.run()\n");
}

/// 显式 `dict<any, any>` 保留运行期键分派；静态键类型不开放任意方法名。
#[test]
fn dict_key_method_dispatch_stays_runtime() {
    assert_accepted(
        "dict_closure_field_call",
        "let ops: dict<any, any> = {\"add\": fn(a, b) a + b end}\nops.add(2, 3)\n",
    );
    // 但 dict 的已登记方法仍受类型约束。
    assert_rejected(
        "dict_len_misannotated",
        "let d = {a: 1}\nlet bad: string = d.len()\nbad\n",
        "expected string",
    );
}

/// 名义 struct 的字段可以当 0 实参方法读、可调用字段可以带实参调用（运行期语义）。
#[test]
fn struct_field_call_stays_runtime() {
    assert_accepted(
        "struct_callable_field",
        "struct S\n  f: any\nend\nlet s = S(f = fn(x) x end)\ns.f(1)\n",
    );
    assert_accepted(
        "struct_value_field",
        "struct S\n  n: int\nend\nlet s = S(n = 1)\nlet v = s.n()\n",
    );
}
