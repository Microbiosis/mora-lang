//! C2a 验收：单一编译管线（`pipeline::compile_source`）的端到端行为。
//!
//! 覆盖：
//! - examples/ 中不依赖 import 的样例：编译 -> `verify_program` -> VM 执行；
//! - tests/fixtures/e2e 全部 fixture：同一路径执行成功；
//! - `assign` 可变更新、代数效应（perform/handle）、并发（spawn/channel/select）
//!   各至少一条精确末值断言；
//! - 导入模块：`import "std/json"` 的递归编译产物进入 `CompiledProgram.modules`
//!   并在运行时通过预编译模块表加载；
//! - 语法错误 / 类型错误：`compile_source` 返回 Err，分类正确。
//!
//! 本文件只走新管线，不使用旧 witness 栈的任何入口。

use std::sync::Arc;

use mora::common::ids::SourceId;
use mora::mir::control::{OptLevel, verify_program};
use mora::pipeline::{self, PipelineError};
use mora::runtime::value::Value;
use mora::runtime::vm::{execute_program, run_main_task};

/// 编译并执行一段源码，返回 (顶层末值, globals)。
fn compile_and_run(source: &str) -> Result<(Value, mora::runtime::vm::ModuleGlobals), String> {
    let compiled = pipeline::compile_source(source, None, OptLevel::default())
        .map_err(|error| format!("compile: {error}"))?;
    verify_program(&compiled.control).map_err(|error| format!("verify: {error}"))?;
    let (entry, modules) = compiled.into_runtime_parts();
    let mut core = mora::test_support::pipeline::runtime().with_precompiled_modules(modules);
    let prog = Arc::new(entry);
    let (value, globals) =
        execute_program(Arc::clone(&prog), &mut core).map_err(|error| format!("vm: {error}"))?;
    if let Err(error) = run_main_task(prog, globals.clone(), &mut core) {
        return Err(format!("run_main_task: {error}"));
    }
    Ok((value, globals))
}

/// 只取顶层末值的便捷入口。
fn run_value(source: &str) -> Value {
    compile_and_run(source)
        .unwrap_or_else(|error| panic!("源码应编译并执行成功: {error}\n---\n{source}"))
        .0
}

fn int_value(value: Value) -> i64 {
    match value {
        Value::Int(n) => n,
        other => panic!("期望 Int，实际 {other:?}"),
    }
}

// ── 1. examples/ 与 fixtures 的端到端 ─────────────────────────────

/// examples/ 中不依赖 import 的样例：新管线编译、校验、执行全部成功。
#[test]
fn import_free_examples_run_through_pipeline() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut checked = 0usize;
    let mut failures = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("读取 examples/") {
        let path = entry.expect("目录项").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("mora") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("读取 .mora 样例");
        if source
            .lines()
            .any(|line| line.trim_start().starts_with("import "))
        {
            continue;
        }
        match compile_and_run(&source) {
            Ok(_) => checked += 1,
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    assert!(checked > 0, "examples/ 里应至少有一个无 import 样例");
    assert!(
        failures.is_empty(),
        "无 import 样例走新管线失败:\n{}",
        failures.join("\n")
    );
    println!("新管线执行无 import examples: {checked} 个");
}

/// tests/fixtures/e2e 的每个 fixture：新管线编译并执行成功（含花括号 if/match、
/// 字典模式、列表 rest、`when` 守卫等形态）。
#[test]
fn e2e_fixtures_run_through_pipeline() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/e2e");
    // 负例 fixture：类型层必须被拒（与 `tests/nine_layer_unblocked.rs` 的
    // KNOWN_FAILURES 同一份清单）。它们不是「跑不通」，而是**必须失败**。
    let known_negative = ["lisp.mora"];
    let mut checked = 0usize;
    let mut negative = 0usize;
    let mut failures = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("读取 tests/fixtures/e2e")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("mora"))
        .collect();
    entries.sort();
    for path in &entries {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let source = std::fs::read_to_string(path).expect("读取 fixture");
        let is_negative = known_negative.contains(&name.as_str());
        match compile_and_run(&source) {
            Ok(_) if is_negative => {
                failures.push(format!("{name}: 负例 fixture 竟然编译/执行成功"));
            }
            Ok(_) => checked += 1,
            Err(_) if is_negative => negative += 1,
            Err(error) => failures.push(format!("{name}: {error}")),
        }
    }
    assert!(checked > 0, "fixture 目录不能为空");
    assert_eq!(
        negative,
        known_negative.len(),
        "负例 fixture 必须都被类型层拒绝: {failures:?}"
    );
    assert!(
        checked + negative == entries.len(),
        "fixture 走新管线失败:\n{}",
        failures.join("\n")
    );
    println!("新管线执行 fixtures: {checked} 个（另 {negative} 个负例被拒）");
}

// ── 2. 关键语义端到端 ────────────────────────────────────────────

/// `assign` 可变更新：for 循环累加。
#[test]
fn assign_mutation_end_to_end() {
    let value =
        run_value("let mut total = 0\nfor x in [1, 2, 3, 4] {\n  total = total + x\n}\ntotal");
    assert_eq!(int_value(value), 10);
}

/// While + 嵌套赋值：状态在块间传递。
#[test]
fn while_loop_assignment_end_to_end() {
    let value = run_value(
        "let mut total = 0\nlet mut i = 0\nwhile i < 5 {\n  total = total + i\n  i = i + 1\n}\ntotal",
    );
    assert_eq!(int_value(value), 10);
}

/// 代数效应：perform 被 handle 捕获后 handler 的返回值成为表达式结果。
#[test]
fn effects_perform_handle_end_to_end() {
    let value = run_value("let r = handle ask { perform ask(1) } { __arg0 + 1 }\nr");
    assert_eq!(int_value(value), 2);
}

/// 并发：spawn 闭包 + channel 传递。
#[test]
fn concurrency_spawn_and_channel_end_to_end() {
    let source = "let ch = channel(1)\nspawn fn() {\n  ch.send(7)\n}\nch.recv()";
    assert_eq!(int_value(run_value(source)), 7);
}

/// 并发：select 的 recv 臂被选中。
#[test]
fn concurrency_select_receive_end_to_end() {
    let source = "let ch = channel(1)\nch.send(5)\nselect {\n  case v = ch.recv() => v\n}";
    assert_eq!(int_value(run_value(source)), 5);
}

// ── 3. 导入模块 ──────────────────────────────────────────────────

/// `import "std/json"`：模块编译产物进入 CompiledProgram.modules 并被运行时加载。
#[test]
fn std_import_modules_are_compiled_and_loaded() {
    use mora::mir::control::verify_program as verify;
    let source = "mod \"std/json\"\nlet raw = json.stringify(42)\njson.parse(raw)";
    let compiled =
        pipeline::compile_source(source, None, OptLevel::default()).expect("编译 std/json");
    assert!(
        compiled.modules.iter().any(|(path, _)| path == "std/json"),
        "std/json 必须出现在 modules 里: {:?}",
        compiled
            .modules
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>()
    );
    for (path, module) in &compiled.modules {
        verify(&module.control).unwrap_or_else(|error| panic!("模块 {path} 未通过校验: {error}"));
    }
    let (entry, modules) = compiled.into_runtime_parts();
    let mut core = mora::test_support::pipeline::runtime().with_precompiled_modules(modules);
    let (value, _) = execute_program(Arc::new(entry), &mut core).expect("执行导入 std/json 的程序");
    assert_eq!(
        int_value(value),
        42,
        "json.parse(json.stringify(42)) 应回到 42"
    );
}

// ── 4. 错误通道 ──────────────────────────────────────────────────

/// 语法错误：归入 PipelineError::Syntax，消息带位置。
#[test]
fn syntax_errors_are_classified() {
    let error = pipeline::compile_source("let x =\n", None, OptLevel::default())
        .expect_err("缺少右值的 let 必须报错");
    let PipelineError::Syntax(message) = error else {
        panic!("syntax failure must use PipelineError::Syntax: {error:?}");
    };
    assert!(
        message.contains("Unexpected character"),
        "语法错误消息应带位置与原始 token: {message}"
    );
}

#[test]
fn cst_diagnostics_keep_nonzero_source_id() {
    let source_id = SourceId::new(53);
    let cst = mora::syntax::parse_green_with_source_id(source_id, "for x in xs junk end");
    let diagnostics = cst.diagnostics();
    assert!(!diagnostics.is_empty());
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.span.source_id() == source_id)
    );
}

#[test]
fn pipeline_missing_arrow_message_is_contextual() {
    let message = pipeline::syntax_errors("match value { 1 }").join("; ");
    assert!(
        message.contains("expected '->' or '=>' after match arm pattern"),
        "missing-arrow diagnostic must be contextual: {message}"
    );
    assert!(!message.contains("Unexpected character ''"), "{message}");
}

#[test]
fn pipeline_unexpected_token_messages_have_exactly_one_position() {
    assert_eq!(
        pipeline::syntax_errors("for x in xs § ¥ { }"),
        vec![
            "Unexpected character '§' at line 1, column 13".to_string(),
            "Unexpected character '¥' at line 1, column 15".to_string(),
        ]
    );
    assert_eq!(
        pipeline::syntax_errors("let x: §\n"),
        vec!["Unexpected character '§' at line 1, column 8".to_string()]
    );
}

#[test]
fn pipeline_empty_match_arm_body_message_is_exact() {
    let errors = pipeline::syntax_errors("match value { 1 -> }");
    assert!(
        errors.iter().any(|message| {
            message == "expected a match arm body after '->' or '=>' at line 1, column 20"
        }),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .all(|message| !message.contains("Unexpected character ''"))
    );
}

#[test]
fn malformed_recovery_families_are_pipeline_syntax_errors() {
    let cases = [
        ("impl Foo for Bar junk junk {}", "impl header"),
        ("for x {\n}", "expected 'in' after for-loop binding"),
        (
            "struct S {\n  junk junk\n}\n",
            "expected ':' after struct field name",
        ),
        ("let x: foo<\n", "expected '>' to close generic parameters"),
        ("let x: foo<T\n", "expected '>' to close generic parameters"),
        (
            "fn f() -> int io, 123 {\n}\n",
            "expected an effect row label",
        ),
        (
            "struct S {\n  x: int #[tag(buffer=\"true\"\n}\n",
            "expected ')' to close #[tag] decorator",
        ),
        (
            "fn f(+) -> int {\n}\n",
            "expected a parameter name or pattern",
        ),
        (
            "enum E {\n  +\n}\n",
            "expected an enum variant name or '#[tag]' decorator",
        ),
    ];
    for (source, needle) in cases {
        match pipeline::check_source(source, None) {
            Err(PipelineError::Syntax(message)) => {
                assert!(message.contains(needle), "{source}: {message}");
            }
            Err(other) => panic!("{source}: expected syntax error, got {other:?}"),
            Ok(_) => panic!("{source}: malformed input was accepted"),
        }
    }
}

/// 类型错误：归入 PipelineError::Typeck，且位置是 1 基行列。
#[test]
fn type_errors_are_classified_with_positions() {
    let error = pipeline::compile_source_with_diagnostics(
        "let x: int = \"text\"\n",
        None,
        OptLevel::default(),
    )
    .expect_err("类型注解与初始值不一致必须报错");
    match error {
        PipelineError::Typeck(errors) => {
            assert!(!errors.is_empty(), "必须带至少一条诊断");
            assert_eq!(errors[0].line, 1, "诊断行号必须是 1 基: {:?}", errors[0]);
        }
        other => panic!("期望 Typeck 分类，实际 {other}"),
    }
}

/// 未绑定变量在 `--check` 的同一入口（check_source）里被报出。
#[test]
fn check_source_reports_unbound_variable() {
    let error =
        pipeline::check_source("print(missing_name)\n", None).expect_err("未绑定变量必须报错");
    match error {
        PipelineError::Typeck(errors) => {
            assert!(
                errors
                    .iter()
                    .any(|error| error.message.contains("missing_name")),
                "诊断必须点名 missing_name: {errors:?}"
            );
        }
        other => panic!("期望 Typeck 分类，实际 {other}"),
    }
}

// ── 5. 编译期 @tag 反射进入运行期 ─────────────────────────────────

/// struct 字段 `@tag(buffer="true")`：运行期 `Struct::parameters()` 必须排除该字段。
///
/// 端到端钉住 `@tag` 的整条链路：CST 字段装饰器 -> HIR `tags` -> `RegisterStruct`
/// -> 运行时结构体描述符的 buffer 标记。
#[test]
fn struct_field_tag_reaches_runtime_reflection() {
    let source = "struct Layer {\n  w: Tensor<f32, [2, 2], cpu>\n  buf: Tensor<f32, [2], cpu> #[tag(buffer=\"true\")]\n}\nlet m = Layer(w=Tensor::ones([2, 2], \"f32\", \"cpu\"), buf=Tensor::zeros([2], \"f32\", \"cpu\"))\nlen(m.parameters())\n";
    assert_eq!(
        int_value(run_value(source)),
        1,
        "buffer 字段（@tag(buffer)）必须被 parameters() 排除"
    );
    let source = "struct Plain {\n  a: Tensor<f32, [2], cpu>\n  b: Tensor<f32, [2], cpu>\n}\nlet p = Plain(a=Tensor::ones([2], \"f32\", \"cpu\"), b=Tensor::zeros([2], \"f32\", \"cpu\"))\nlen(p.parameters())\n";
    assert_eq!(
        int_value(run_value(source)),
        2,
        "无 @tag 的 Tensor 字段全部计入 parameters()"
    );
}
// ── 6. 花括号循环体 / 语句原语 / 深度上限 / 可调用声明 ─────────────

/// 花括号循环体：`for … { }` / `while … { }` 端到端执行并得出精确末值。
#[test]
fn brace_loop_bodies_execute_end_to_end() {
    let source = "let xs = [1, 2, 3]\nlet mut s = 0\nfor x in xs {\n  s = s + x\n}\nlet mut i = 0\nwhile i < 3 {\n  i = i + 1\n}\ns + i\n";
    // for 求和 6（1+2+3），while 计数 3，末值 6 + 3 = 9。
    assert_eq!(int_value(run_value(source)), 9);
    let source = "let xs = [1, 2, 3]\nlet mut s = 0\nfor x in xs {\n  s = s + x\n}\ns\n";
    assert_eq!(int_value(run_value(source)), 6, "for 花括号体求和");
    let source = "let mut i = 0\nwhile i < 3 {\n  i = i + 1\n}\ni\n";
    assert_eq!(int_value(run_value(source)), 3, "while 花括号体计数");
}

/// `eval` 断言 / `aggregate` 贡献：语句值 = given / value（spec §14.2）。
#[test]
fn eval_assert_and_aggregate_statements_end_to_end() {
    // eval 断言通过：语句值取 given，但整体末值取最后的表达式。
    let source = "eval \"sum\" 1 + 2, 3\naggregate acc, 7\n41\n";
    assert_eq!(int_value(run_value(source)), 41);
    // eval 断言失败：given 与 expect 不等必须报运行期错误。
    let error = compile_and_run("eval \"bad\" 1 + 1, 3\n").expect_err("不一致的 eval 断言必须失败");
    assert!(
        error.to_lowercase().contains("eval"),
        "eval 断言失败应点名 eval: {error}"
    );
    // aggregate 是语句：贡献值表达式被求值后继续执行（语句值不通过赋值捕获）。
    let source = "aggregate acc, 7\n41\n";
    assert_eq!(int_value(run_value(source)), 41);
}

/// 正常深链（200 层一元负号）仍能编译；超限深链给出清晰诊断且不崩溃。
#[test]
fn expression_depth_limit_is_a_clean_diagnostic() {
    // 前端（HIR lowering / HM 推断）是递归实现，深链要按每源码层十几 KiB 的
    // debug 栈开销折算：200 层一元负号需要约 2.5 MiB、450 层约 7 MiB。
    // libtest 给每个用例开的线程用的是 `std::thread` 默认栈（2 MiB，主线程才是
    // 8 MiB），所以两段深链编译都必须放进显式 16 MiB 的线程——与 CLI 工作线程
    // （`src/main.rs` 的 CLI_STACK_BYTES）和 LSP 工作线程同口径。
    const FRONTEND_STACK_BYTES: usize = 16 * 1024 * 1024;

    let normal = format!("let u = {}1i\nprint(u)\n", "- ".repeat(200));
    let compiled = std::thread::Builder::new()
        .stack_size(FRONTEND_STACK_BYTES)
        .spawn(move || pipeline::compile_source(&normal, None, OptLevel::default()))
        .expect("启动正常深链编译线程")
        .join()
        .expect("正常深链编译线程不得 panic")
        .expect("200 层一元表达式应能编译");
    verify_program(&compiled.control).expect("200 层深链产物应通过校验");

    // 3000 层 `|>` 管道：必须返回 Syntax 分类的诊断（含 nesting too deep），
    // 而不是栈溢出/abort。测试线程显式给 16 MiB 栈，与 CLI 工作线程同口径。
    let mut deep = String::from("fn inc(x: int) -> int {\n  return x + 1i\n}\nlet p = 0i");
    for _ in 0..3000 {
        deep.push_str("\n  |> inc");
    }
    deep.push_str("\nprint(p)\n");
    let result = std::thread::Builder::new()
        .stack_size(FRONTEND_STACK_BYTES)
        .spawn(move || pipeline::compile_source_with_diagnostics(&deep, None, OptLevel::default()))
        .expect("启动深链编译线程")
        .join()
        .expect("深链编译线程不得 panic");
    // HIR 翻译层给 Syntax 诊断；HM 推断层（programmatic HIR 深度保护）给 Typeck
    // 诊断 —— 两者都必须是含 nesting too deep 的清晰诊断（不得 abort/栈溢出）。
    let message = match &result {
        Err(error) => format!("{error}"),
        Ok(_) => panic!("3000 层管道必须被拒"),
    };
    assert!(
        message.contains("nesting too deep"),
        "深度超限诊断应含 nesting too deep: {message}"
    );
}

/// 顶层 `kernel` / `macro` 名字进入类型环境：调用点不得误报未绑定。
#[test]
fn kernel_and_macro_names_are_callable_declarations() {
    let source = "kernel scale_add(buf: buf<f32>, n: i32) {\n  buf[0] = 1.0\n}\nmacro emit(x) {\n  print(x)\n}\nlet q = emit(1)\n";
    pipeline::compile_source(source, None, OptLevel::default())
        .expect("kernel/macro 声明与调用应能通过编译");
    let source = "kernel k(buf: buf<f32>) {\n  buf[0] = 1.0\n}\nk(1, 2)\n";
    pipeline::compile_source(source, None, OptLevel::default())
        .expect("kernel 直接调用应能解析到声明名");
}

/// 方法 arity / 未知模块方法：诊断在编译期给出（C2a 恢复旧 HM 口径）。
#[test]
fn method_arity_and_unknown_module_method_are_diagnosed() {
    let err = pipeline::compile_source_with_diagnostics(
        "\"a,b\".split(\",\", 2)\n",
        None,
        OptLevel::default(),
    )
    .expect_err("split 多传实参必须被拒");
    assert!(
        matches!(err, PipelineError::Typeck(_)),
        "应是类型诊断: {err}"
    );
    let err = pipeline::compile_source("let q = random.__nope__\n", None, OptLevel::default())
        .expect_err("未知模块字段必须被拒");
    let message = format!("{err}");
    assert!(
        message.contains("rand_int"),
        "未知模块方法诊断应列出可用方法: {message}"
    );
}
