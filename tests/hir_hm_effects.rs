//! 构造族 5b（HIR 效果行推断）的集成测试。
//!
//! 覆盖从旧管线迁移过来的效果行算法在 HIR 上的行为：
//! - `Perform` 收集标签、`Handle` 吸收被捕获标签并合并 handler 行、直接调用
//!   合并被调函数行、互递归迭代到共同不动点；
//! - 有 `!` 注解时以注解为声明行，并检查体推断行 ⊆ 注解（与旧管线同文案）；
//! - 无效果的函数保持 `EffectRow::Empty`（`pure`）；
//! - import 投影：导出 task 的效果行来自 HIR 体推断，并传播到调用方。

use std::collections::HashMap;

use mora::common::types::EffectRow;
use mora::common::types::Type;
use mora::hir::{HirProgram, HirStmtKind, NodeIdGen, parse_hir};
use mora::typeck::hir_hm::{HirInferOutput, infer_program, infer_program_with_modules};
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

/// 顶层 FnDef 的绑定类型（export 包裹时下潜一层）。
fn fn_binding_ty<'a>(output: &'a HirInferOutput, program: &'a HirProgram) -> &'a Type {
    let decl = match &program.stmts[0].kind {
        HirStmtKind::Export { decl, .. } => decl.as_ref(),
        _ => &program.stmts[0],
    };
    output
        .results
        .binding(decl.id())
        .expect("FnDef 必须登记绑定结论")
}

/// 从函数类型里取效果行：跳过 ForAll 后取第一层 Arrow 的行（柯里化各层同源）。
fn arrow_effect_row(ty: &Type) -> Option<&EffectRow> {
    let mut current = ty;
    loop {
        match current {
            Type::ForAll(_, inner) => current = inner,
            Type::Arrow(_, _, row) => return Some(row),
            _ => return None,
        }
    }
}

/// FnDef 名对应的最终效果行标签（按登记顺序）。
fn row_labels(output: &HirInferOutput, name: &str) -> Vec<String> {
    output
        .fn_effect_rows
        .get(name)
        .map(|row| row.labels().into_iter().map(String::from).collect())
        .unwrap_or_default()
}

fn error_texts(output: &HirInferOutput) -> Vec<String> {
    output
        .errors
        .iter()
        .map(|error| error.message.clone())
        .collect()
}

// ----------------------------------------------------------------------
// 基本收集：Perform / Handle / 调用点 / 互递归不动点
// ----------------------------------------------------------------------

#[test]
fn perform_label_lands_in_function_effect_row() {
    let (output, program) = infer("task f(): int\n  return perform Eff()\nend\n");
    assert!(
        output.errors.is_empty(),
        "无注解的 perform 定义不得报错: {:?}",
        error_texts(&output)
    );
    assert_eq!(
        row_labels(&output, "f"),
        vec!["Eff"],
        "perform 的标签必须进入函数行"
    );
    assert_eq!(
        arrow_effect_row(fn_binding_ty(&output, &program))
            .expect("函数绑定必须带效果行")
            .labels(),
        vec!["Eff"],
        "登记签名（箭头）必须携带同一效果行"
    );
}

#[test]
fn handle_absorbs_captured_label() {
    let source =
        "task f(): int\n  return handle Eff {\n    perform Eff()\n  } {\n    1\n  }\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(
        output.fn_effect_rows.get("f"),
        Some(&EffectRow::Empty),
        "被 handle 吸收的标签不得残留在函数行里"
    );
}

#[test]
fn handle_merges_handler_row_into_enclosing_row() {
    let source = "task f(): int\n  return handle Eff {\n    perform Eff()\n  } {\n    perform Log()\n    1\n  }\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(
        row_labels(&output, "f"),
        vec!["Log"],
        "handler 体的效果必须上浮到外层行"
    );
}

#[test]
fn handle_only_absorbs_matching_label() {
    let source = "task f(): int\n  return handle Fs {\n    perform Eff()\n  } {\n    1\n  }\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(
        row_labels(&output, "f"),
        vec!["Eff"],
        "标签不匹配的 handle 不得吸收"
    );
}

#[test]
fn nested_handles_absorb_their_own_labels() {
    let source = "task f(): int\n  return handle Ai {\n    handle Fs {\n      perform Fs()\n    } {\n      1\n    }\n  } {\n    2\n  }\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(
        output.fn_effect_rows.get("f"),
        Some(&EffectRow::Empty),
        "嵌套 handle 各吸收各的标签"
    );
}

#[test]
fn call_site_merges_callee_effect_row() {
    let source =
        "task eff(): int\n  return perform Eff()\nend\ntask outer(): int\n  return eff()\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(row_labels(&output, "eff"), vec!["Eff"]);
    assert_eq!(
        row_labels(&output, "outer"),
        vec!["Eff"],
        "调用点必须合并被调函数的行"
    );
}

#[test]
fn annotated_call_chain_keeps_declared_row() {
    let source = "task eff(): int ! Eff\n  return perform Eff()\nend\ntask outer(): int ! Eff\n  return eff()\nend\n";
    let (output, _program) = infer(source);
    assert!(
        output.errors.is_empty(),
        "被注解覆盖的调用链不得报错: {:?}",
        error_texts(&output)
    );
    assert_eq!(row_labels(&output, "eff"), vec!["Eff"]);
    assert_eq!(row_labels(&output, "outer"), vec!["Eff"]);
}

#[test]
fn mutual_recursion_reaches_common_fixpoint() {
    // a 与 b 互递归，只有 a 的分支 perform X：不动点后 a、b 的行都含 X。
    let source = "task a(n: int): int\n  if n == 0\n    return perform X()\n  end\n  return b(n - 1)\nend\ntask b(n: int): int\n  return a(n - 1)\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(row_labels(&output, "a"), vec!["X"]);
    assert_eq!(
        row_labels(&output, "b"),
        vec!["X"],
        "互递归必须迭代到共同不动点"
    );
}

#[test]
fn forward_reference_effect_row_is_visible() {
    // 先定义的 outer 调用后定义的 eff：顺序推断看不到，不动点必须补上。
    let source =
        "task outer(): int\n  return eff()\nend\ntask eff(): int\n  return perform Eff()\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(
        row_labels(&output, "outer"),
        vec!["Eff"],
        "前向引用必须靠不动点看见效果"
    );
}

// ----------------------------------------------------------------------
// 注解检查口径
// ----------------------------------------------------------------------

#[test]
fn closed_annotation_rejects_forbidden_body_effect() {
    let (output, _program) = infer("task f(): int ! pure\n  return perform Eff()\nend\n");
    let texts = error_texts(&output);
    assert_eq!(texts.len(), 1, "闭注解拒绝体效果时只报一条: {texts:?}");
    assert!(
        texts[0].contains("fn 'f' declared effect row `! pure`"),
        "诊断口径必须与旧管线一致: {}",
        texts[0]
    );
    assert!(
        texts[0].contains("body performs forbidden effect(s): Eff"),
        "诊断必须点名越界标签: {}",
        texts[0]
    );
    assert_eq!(
        output.errors[0].expected.as_deref(),
        Some("fn 'f' declared effect row `! pure`")
    );
    assert_eq!(
        output.errors[0].actual.as_deref(),
        Some("body performs forbidden effect(s): Eff")
    );
}

#[test]
fn closed_annotation_accepts_covered_effect() {
    let (output, program) = infer("task f(): int ! Eff\n  return perform Eff()\nend\n");
    assert!(
        output.errors.is_empty(),
        "被注解覆盖的体效果不得报错: {:?}",
        error_texts(&output)
    );
    assert_eq!(row_labels(&output, "f"), vec!["Eff"]);
    assert_eq!(
        arrow_effect_row(fn_binding_ty(&output, &program))
            .expect("函数绑定必须带效果行")
            .labels(),
        vec!["Eff"],
        "注解是调用点可见的声明行"
    );
}

#[test]
fn open_annotation_merges_body_labels() {
    let (output, _program) = infer("task f(): int ! {io, ..r}\n  return perform Eff()\nend\n");
    assert!(
        output.errors.is_empty(),
        "开注解不做子集检查: {:?}",
        error_texts(&output)
    );
    assert_eq!(
        row_labels(&output, "f"),
        vec!["io", "Eff"],
        "开注解行取声明标签与体标签的并集"
    );
}

#[test]
fn pure_and_brace_empty_annotations_mean_empty_row() {
    let source = "task f(): int ! pure\n  return 1\nend\ntask g(): int ! {}\n  return 2\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    for name in ["f", "g"] {
        let row = output
            .fn_effect_rows
            .get(name)
            .unwrap_or_else(|| panic!("{name} 必须有行"));
        assert!(
            row.is_empty(),
            "`! pure` 与 `! {{}}` 都必须是空行，实际 {row:?}"
        );
        assert_eq!(row.to_string(), "pure");
    }
}

#[test]
fn unannotated_pure_function_keeps_empty_row() {
    let (output, _program) = infer("task f(x: int): int\n  return x + 1\nend\n");
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(output.fn_effect_rows.get("f"), Some(&EffectRow::Empty));
}

#[test]
fn impl_method_annotation_is_checked() {
    let source = "struct S\n  x: int\nend\nimpl S\n  task bad(self): int ! pure\n    return perform Eff()\n  end\nend\n";
    let (output, _program) = infer(source);
    let texts = error_texts(&output);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("method 'S::bad' declared effect row `! pure`")),
        "impl 方法注解检查必须报与旧管线同名的上下文: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text.contains("body performs forbidden effect(s): Eff"))
    );
}

#[test]
fn trait_default_method_annotation_is_checked() {
    let source = "trait T\n  task bad(self): int ! pure\n    return perform Eff()\n  end\nend\n";
    let (output, _program) = infer(source);
    let texts = error_texts(&output);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("trait method 'T::bad' declared effect row `! pure`")),
        "trait 默认体注解检查必须报与旧管线同名的上下文: {texts:?}"
    );
}

#[test]
fn nested_definition_body_does_not_leak_into_enclosing_row() {
    // v0.113.0 按 spec 收紧：具名定义只能出现在顶层，嵌套 task 是语法错误。
    // 原语义（定义体的 perform 只属于定义自己的行）改由**闭包体**承担：
    // 闭包体里的 perform 不进外层函数的行。
    let source =
        "task outer(): int\n  let inner = fn() return perform Eff() end\n  return 1\nend\n";
    let (output, _program) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", error_texts(&output));
    assert_eq!(output.fn_effect_rows.get("outer"), Some(&EffectRow::Empty));

    // 嵌套具名定义本身现在必须在翻译层被拒（ErrorNode → HIR 缺口）。
    let nested = "task outer(): int\n  task inner(): int\n    return 1\n  end\n  return 1\nend\n";
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(nested, &mut ids)
        .err()
        .expect("嵌套具名定义必须被拒（spec：具名定义只能顶层）");
    assert!(!errors.is_empty());
}

// ----------------------------------------------------------------------
// import 投影
// ----------------------------------------------------------------------

#[test]
fn imported_function_effect_row_is_projected() {
    let modules = virtual_modules(&[(
        "mod_eff.mora",
        "export task eff(): int\n  return perform Eff()\nend\n",
    )]);
    let root = lower("import \"mod_eff.mora\"\n");
    let (symbols, errors) = collect_imported_symbols_hir(&root, Some(&modules));
    assert!(errors.is_empty(), "导入预扫描不应报错: {errors:?}");
    let row = symbols
        .fn_effect_rows
        .get("eff")
        .expect("导出 task 的效果行必须投影");
    assert_eq!(
        row.labels(),
        vec!["Eff"],
        "导入行必须来自 HIR 体推断（该 task 没有注解），实际 {row:?}"
    );

    // 调用方注解检查能用上导入行：`! pure` 拒绝被导入函数的效果。
    let call_site = "import \"mod_eff.mora\"\ntask main(): int ! pure\n  return eff()\nend\n";
    let program = lower(call_site);
    let output = infer_program_with_modules(&program, Some(&modules));
    assert!(
        error_texts(&output)
            .iter()
            .any(|text| text.contains("fn 'main'") && text.contains("Eff")),
        "导入函数的效果必须传播到调用方的注解检查: {:?}",
        error_texts(&output)
    );
}

#[test]
fn imported_effect_signature_projection_is_available() {
    // effect 契约不受 export 限制：模块声明了 effect 即可随 import 传播。
    let modules = virtual_modules(&[("mod_ask.mora", "effect Ask(string): string\n")]);
    let root = lower("import \"mod_ask.mora\"\n");
    let (symbols, errors) = collect_imported_symbols_hir(&root, Some(&modules));
    assert!(errors.is_empty(), "{errors:?}");
    let (name, signature) = symbols
        .effect_signatures
        .first()
        .expect("effect 签名必须投影进导入符号表");
    assert_eq!(name, "Ask");
    assert_eq!(signature.params, vec![Type::String]);
    assert_eq!(signature.result, Type::String);
}

// ----------------------------------------------------------------------
// 差分方向：旧管线判合法的效果样例，新推断器不得报错
// ----------------------------------------------------------------------

/// 效果样例：(名字, 源码)。全部是旧管线判合法的程序。
const LEGAL_EFFECT_SAMPLES: &[(&str, &str)] = &[
    (
        "perform_in_definition",
        "task f(): int\n  return perform Eff()\nend\n",
    ),
    (
        "handle_absorbs",
        "task f(): int\n  return handle Eff {\n    perform Eff()\n  } {\n    1\n  }\nend\n",
    ),
    (
        "handler_effect_escapes",
        "task f(): int\n  return handle Eff {\n    perform Eff()\n  } {\n    perform Log()\n    1\n  }\nend\n",
    ),
    (
        "call_propagation",
        "task eff(): int\n  return perform Eff()\nend\ntask outer(): int\n  return eff()\nend\n",
    ),
    (
        "mutual_recursion",
        "task a(n: int): int\n  if n == 0\n    return perform X()\n  end\n  return b(n - 1)\nend\ntask b(n: int): int\n  return a(n - 1)\nend\n",
    ),
    (
        "annotation_accepts",
        "task f(): int ! Eff\n  return perform Eff()\nend\n",
    ),
    (
        "open_annotation",
        "task f(): int ! {io, ..r}\n  return perform Eff()\nend\n",
    ),
    (
        "pure_annotation_pure_body",
        "task f(): int ! pure\n  return 1\nend\n",
    ),
    (
        "impl_annotation_covered",
        "struct S\n  x: int\nend\nimpl S\n  task touch(self): int ! io\n    return perform io()\n  end\nend\n",
    ),
    (
        "nested_handles",
        "task f(): int\n  return handle Ai {\n    handle Fs {\n      perform Fs()\n    } {\n      1\n    }\n  } {\n    2\n  }\nend\n",
    ),
];

#[test]
fn legal_effect_samples_are_legal_in_old_pipeline() {
    for (name, source) in LEGAL_EFFECT_SAMPLES {
        assert!(
            old_pipeline_is_legal(source),
            "样例 '{name}' 必须被旧检查器判为合法，否则差分方向失去意义"
        );
    }
}

/// 真实标准库代码上的注解检查：`std/io.mora` 与 `std/os.mora` 的 `!` 注解
/// 必须通过 HIR 效果行检查，且注解声明行原样成为调用点可见的行。
#[test]
fn std_library_effect_annotations_are_checked_on_hir() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases = [
        (
            "std/io.mora",
            vec![
                ("read_text", vec!["io"]),
                ("read_text_async", vec!["io", "async"]),
                ("read_lines", vec!["io"]),
            ],
        ),
        ("std/os.mora", vec![("cwd", vec!["io"])]),
        // 进程执行已从 `std/os` 拆到 `std/proc`（基础库不许依赖特化库 exec）。
        ("std/proc.mora", vec![("run_cmds", vec!["io"])]),
    ];
    for (relative, expected) in cases {
        let source = std::fs::read_to_string(root.join(relative)).expect("读取标准库源文件");
        let program = lower(&source);
        let output = infer_program(&program);
        assert!(
            output.errors.is_empty(),
            "{relative} 的注解检查不得误报: {:?}",
            error_texts(&output)
        );
        for (name, labels) in expected {
            let actual = row_labels(&output, name);
            let actual: Vec<&str> = actual.iter().map(String::as_str).collect();
            assert_eq!(
                actual, labels,
                "{relative} 的 {name} 效果行必须等于注解声明行"
            );
        }
    }
}

#[test]
fn effect_row_differential_legal_samples_have_no_hir_errors() {
    let mut checked = 0usize;
    let mut false_positives: Vec<(&str, Vec<String>)> = Vec::new();
    for (name, source) in LEGAL_EFFECT_SAMPLES {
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
        LEGAL_EFFECT_SAMPLES.len(),
        "全部样例都必须可做差分"
    );
    assert!(
        false_positives.is_empty(),
        "旧管线合法的效果程序不得被 HIR 效果行推断误报: {false_positives:?}"
    );
}
