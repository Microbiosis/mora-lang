//! 范式一致性矩阵：对 `tests/conformance/` 下的 10 个范式 fixture 做全六段断言。
//!
//! 六段口径与最终前端/类型系统架构一致：
//!   CST -> HIR -> elaborate -> lower -> VM -> LSP
//!
//! 每一段均按锁死生产契约断言（无 `AssertedTransitional`，无整段跳过）：
//! - CST：`parse_green(source).to_text() == source`（无损）；
//! - HIR：`parse_hir` 零翻译缺口；
//! - elaborate：生产 `hir_hm::infer_program` + `typeck::elaborate::elaborate` 零诊断且覆盖
//!   全部 HIR 表达式节点；通过删除/清空类型结论表证明 `lower_typed` fail closed 而非静默降级；
//! - lower：经生产 `lower_typed` 降低为 `ControlProgram`，经 `verify_program` 校验 CFG/SSA；
//! - VM：按逐 fixture 显式分类经生产 `pipeline::compile_source`（含预编译模块闭包，无
//!   `SourceCompiler`）与 v7 堆帧 VM（`execute_program` + `run_main_task`）实际执行并校对返回值；
//! - LSP：经生产 `CachedDocumentTree` 与 `DocumentState` 验证解析/快照零错误、无
//!   `Unknown`/`Error` 泄漏、增量 `did_change` 复用与确定性重建，以及请求期零重解析/零重推断。
//!
//! 此外每个 fixture 还断言「真的覆盖了该范式的主要构造」：HIR 构造计数下限 +
//! 剥离注释后的代码记号（`SyntaxKind::Comment` 不参与匹配），防止注释满足结构检查。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mora::common::json::{JsonParser, JsonValue};
use mora::common::results::TypeckResults;
use mora::common::types::Type;
use mora::hir::node::HirExprKind;
use mora::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use mora::hir::{HirStmtKind, NodeIdGen, expression_nodes, parse_hir};
use mora::lsp::analysis::CachedDocumentTree;
use mora::lsp::document::build_counts;
use mora::lsp::providers::{document_symbol_v3, hover_v3, semantic_tokens_v3};
use mora::lsp::server::DocumentState;
use mora::mir::control::lower::lower_typed;
use mora::mir::control::{FunctionKind, OptLevel, verify_program};
use mora::pipeline::compile_source;
use mora::runtime::value::Value;
use mora::runtime::vm::{execute_program, run_main_task};
use mora::syntax::{SyntaxKind, parse_green, tokenize};
use mora::typeck::elaborate::elaborate;
use mora::typeck::hir_hm::infer_program;

/// 最终六段设计中的一段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Cst,
    Hir,
    Elaborate,
    Lower,
    Vm,
    Lsp,
}

impl Stage {
    fn label(self) -> &'static str {
        match self {
            Stage::Cst => "CST 无损",
            Stage::Hir => "HIR 翻译",
            Stage::Elaborate => "elaborate 类型结论与 fail-closed 消费",
            Stage::Lower => "lower 单向降级",
            Stage::Vm => "v7 VM 预编译执行",
            Stage::Lsp => "LSP 缓存通道与零重解析请求",
        }
    }
}

/// 矩阵对该段的当前状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StageState {
    /// 已按锁死生产契约断言。
    Asserted,
}

/// 六段的当前状态表：exhaustive match 保证新增段必须显式表态。
fn stage_state(stage: Stage) -> StageState {
    match stage {
        Stage::Cst | Stage::Hir | Stage::Elaborate | Stage::Lower | Stage::Vm | Stage::Lsp => {
            StageState::Asserted
        }
    }
}

/// 全部六段（报告按此顺序列出状态）。
const ALL_STAGES: &[Stage] = &[
    Stage::Cst,
    Stage::Hir,
    Stage::Elaborate,
    Stage::Lower,
    Stage::Vm,
    Stage::Lsp,
];

/// 10 个范式 fixture（文件名 = 范式名，顺序稳定；少一个即失败）。
const FIXTURES: &[&str] = &[
    "functions_closures",
    "adts_matching",
    "traits_dyn_overload",
    "generics_const_generics",
    "effects_handlers",
    "tensors_static_checks",
    "compute_dag_autodiff",
    "concurrency",
    "modules_visibility",
    "kernels_shared",
];

/// 每个 fixture 必须出现的 HIR 构造（构造名与 expr_kind_name / stmt_kind_name 一致）。
const REQUIRED_CONSTRUCTS: &[(&str, &[&str])] = &[
    (
        "functions_closures",
        &["FnDef", "Closure", "Call", "If", "Return"],
    ),
    ("adts_matching", &["StructDef", "EnumDef", "Match", "Field"]),
    (
        "traits_dyn_overload",
        &["TraitDef", "ImplDef", "MethodCall"],
    ),
    (
        "generics_const_generics",
        &["StructDef", "EnumDef", "FnDef", "MethodCall"],
    ),
    ("effects_handlers", &["EffectSig", "Perform", "Handle"]),
    (
        "tensors_static_checks",
        &["Call", "MethodCall", "Index", "Literal"],
    ),
    (
        "compute_dag_autodiff",
        &["Call", "Closure", "NoGrad", "MethodCall"],
    ),
    ("concurrency", &["Spawn", "Select", "MethodCall", "Call"]),
    (
        "modules_visibility",
        &["Module", "Public", "StructDef", "FnDef"],
    ),
    ("kernels_shared", &["KernelDef", "Assign", "If"]),
];

/// 每个 fixture 剥离注释后的代码里必须出现的关键记号（结构性证据：防止范式被掏空）。
const REQUIRED_SOURCE: &[(&str, &[&str])] = &[
    (
        "functions_closures",
        &["fn add", "fn(", "factor: int = 2", "factor = 3"],
    ),
    ("adts_matching", &["struct Config", "enum Maybe", "match "]),
    (
        "traits_dyn_overload",
        &[
            "trait Named",
            "impl Named for",
            "dyn Describable",
            "impl Add for",
        ],
    ),
    (
        "generics_const_generics",
        &["const IN: int", "first_of<T>", "Linear<4, 3>"],
    ),
    (
        "effects_handlers",
        &[
            "effect Ask",
            "perform Ask",
            "handle Ask",
            "-> int pure",
            "-> string Ask",
        ],
    ),
    (
        "tensors_static_checks",
        &["Tensor<f32, [2, 2], cpu>", r#"dtype = "f32""#, " @ "],
    ),
    (
        "compute_dag_autodiff",
        &["grad(", "jvp(", "trace_dag(", "no_grad"],
    ),
    (
        "concurrency",
        &[
            "fn work(x: int) -> int async",
            "spawn ",
            "channel(",
            "select",
            "context()",
        ],
    ),
    (
        "modules_visibility",
        &[r#"mod "std/io""#, "pub fn", "pub let"],
    ),
    (
        "kernels_shared",
        &["kernel saxpy", "shared tile: [f32; 256]", "sync_threads()"],
    ),
];

/// 每个 fixture 在 `expr_types` 之外必须由 lowering 消费并在缺失时 fail closed 的结论表。
const REQUIRED_FAIL_CLOSED_TABLES: &[(&str, &[&str])] = &[
    ("functions_closures", &[]),
    ("adts_matching", &[]),
    (
        "traits_dyn_overload",
        &[
            "method_resolutions",
            "trait_resolutions",
            "cast_conclusions",
            "method_effect_rows",
        ],
    ),
    (
        "generics_const_generics",
        &[
            "method_resolutions",
            "tensor_witnesses",
            "tensor_lowering_plans",
            "method_effect_rows",
        ],
    ),
    ("effects_handlers", &[]),
    (
        "tensors_static_checks",
        &[
            "method_resolutions",
            "tensor_witnesses",
            "tensor_lowering_plans",
        ],
    ),
    (
        "compute_dag_autodiff",
        &[
            "method_resolutions",
            "tensor_witnesses",
            "tensor_lowering_plans",
        ],
    ),
    ("concurrency", &["method_resolutions"]),
    ("modules_visibility", &[]),
    (
        "kernels_shared",
        &["method_resolutions", "tensor_witnesses"],
    ),
];

/// 逐 fixture 的 VM 执行分类：禁止整段跳过，每个 fixture 必须显式给出运行期预期。
enum VmClassification {
    /// 可执行程序：在 v7 VM 上执行并校验返回值。
    Runnable(fn(&Value) -> Result<(), String>),
}

fn vm_classification(fixture: &str) -> VmClassification {
    match fixture {
        "functions_closures" => VmClassification::Runnable(|val| {
            let expected = Value::List(
                vec![
                    Value::Int(5),
                    Value::Int(44),
                    Value::Int(3),
                    Value::Int(30),
                    Value::Int(5),
                ]
                .into(),
            );
            if *val == expected {
                Ok(())
            } else {
                Err(format!("expected {expected:?}, got {val:?}"))
            }
        }),
        "adts_matching" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 6)?;
            if items[0] == "12.56"
                && items[1] == "12.0"
                && items[2] == "41"
                && items[3] == "7"
                && items[4] == "nine"
                && items[5] == "localhost"
            {
                Ok(())
            } else {
                Err(format!("unexpected adts_matching output: {items:?}"))
            }
        }),
        "traits_dyn_overload" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 4)?;
            if items[0] == "item:sq" && items[1] == "sq" && items[2] == "-4.0" && items[3] == "64" {
                Ok(())
            } else {
                Err(format!("unexpected traits_dyn_overload output: {items:?}"))
            }
        }),
        "generics_const_generics" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 4)?;
            if items[0] == "10"
                && items[1] == "[4, 3]"
                && items[2].contains("Pair")
                && items[3] == "[2, 3]"
            {
                Ok(())
            } else {
                Err(format!(
                    "unexpected generics_const_generics output: {items:?}"
                ))
            }
        }),
        "effects_handlers" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 5)?;
            // `handle Log` without explicit `resume(...)` uses Mora's auto-resume semantics,
            // so `perform Log("x")` completes and the body evaluates to `"normal"`.
            if items == ["mora!", "normal", "mora", "5", "echo"] {
                Ok(())
            } else {
                Err(format!("unexpected effects_handlers output: {items:?}"))
            }
        }),
        "tensors_static_checks" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 8)?;
            let total: f64 = items[4]
                .parse()
                .map_err(|error| format!("invalid sum '{}': {error}", items[4]))?;
            let row: f64 = items[3]
                .parse()
                .map_err(|error| format!("invalid row '{}': {error}", items[3]))?;
            if items[0] == "[2, 2]"
                && items[1] == "[2, 2]"
                && items[2] == "[2, 2]"
                && (row - 7.0).abs() < 1e-4
                && (total - 30.0).abs() < 1e-4
                && items[5] == "true"
                && items[7] == "f32"
            {
                Ok(())
            } else {
                Err(format!(
                    "unexpected tensors_static_checks output: {items:?}"
                ))
            }
        }),
        "compute_dag_autodiff" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 5)?;
            let node_count: usize = items[2]
                .parse()
                .map_err(|error| format!("invalid node_count '{}': {error}", items[2]))?;
            if items[0] == "[2, 2]"
                && items[1].starts_with("Tensor(")
                && node_count == 3
                && items[3] == "[Input, Mul, Sum]"
                && items[4].starts_with("Tensor(")
            {
                Ok(())
            } else {
                Err(format!("unexpected compute_dag_autodiff output: {items:?}"))
            }
        }),
        "concurrency" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 5)?;
            if items == ["42", "nil", "done", "done", "false"] {
                Ok(())
            } else {
                Err(format!("unexpected concurrency output: {items:?}"))
            }
        }),
        "modules_visibility" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 4)?;
            if items == ["3", "0", "0", "w0"] {
                Ok(())
            } else {
                Err(format!("unexpected modules_visibility output: {items:?}"))
            }
        }),
        "kernels_shared" => VmClassification::Runnable(|val| {
            let items = expect_string_list(val, 4)?;
            if items[0] == "true"
                && items[1] == "true"
                && items[2] == "true"
                && items[3] == "[12.5, 25.0, 37.5, 50.0]"
            {
                Ok(())
            } else {
                Err(format!("unexpected kernels_shared output: {items:?}"))
            }
        }),
        other => panic!("missing VM classification for fixture '{other}'"),
    }
}

fn expect_string_list(val: &Value, expected_len: usize) -> Result<Vec<String>, String> {
    let Value::List(items) = val else {
        return Err(format!("expected Value::List, got {val:?}"));
    };
    if items.len() != expected_len {
        return Err(format!(
            "expected list of length {expected_len}, got {} ({items:?})",
            items.len()
        ));
    }
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => Ok(text.clone()),
            other => Err(format!("expected Value::String element, got {other:?}")),
        })
        .collect()
}

/// 剥离所有 `SyntaxKind::Comment` 词法 token，仅保留真实代码与非注释空白，
/// 确保注释内容永远不能满足 `REQUIRED_SOURCE` 结构检查。
fn code_without_comments(source: &str) -> String {
    let mut code = String::with_capacity(source.len());
    for token in tokenize(source) {
        if token.kind != SyntaxKind::Comment {
            code.push_str(token.text);
        }
    }
    code
}

/// 判断类型树中是否泄漏内部恢复类型 `Unknown` 或 `Error`。
fn has_recovery_type(ty: &Type) -> bool {
    match ty {
        Type::Unknown | Type::Error => true,
        Type::List(inner)
        | Type::Channel(inner)
        | Type::TaskHandle(inner)
        | Type::ForAll(_, inner) => has_recovery_type(inner),
        Type::Dict(key, value) | Type::Result_(key, value) => {
            has_recovery_type(key) || has_recovery_type(value)
        }
        Type::Tuple(items) => items.iter().any(|item| has_recovery_type(item)),
        Type::Union(items) => items.iter().any(has_recovery_type),
        Type::Cons(head, tail) => has_recovery_type(head) || has_recovery_type(tail),
        Type::Arrow(input, output, _) => has_recovery_type(input) || has_recovery_type(output),
        Type::Concrete { generics, .. }
        | Type::Trait { generics, .. }
        | Type::TraitObject { generics, .. } => generics.iter().any(has_recovery_type),
        Type::Tensor { dtype, .. } => has_recovery_type(dtype),
        _ => false,
    }
}

/// fixture 目录：tests/conformance/。
fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance")
}

/// 表达式构造的稳定名字：与 hir_hm_coverage_report 的命名保持一致，便于横向对照。
fn expr_kind_name(kind: &HirExprKind) -> &'static str {
    match kind {
        HirExprKind::Literal(_) => "Literal",
        HirExprKind::Variable(_) => "Variable",
        HirExprKind::Binary { .. } => "Binary",
        HirExprKind::And { .. } | HirExprKind::Or { .. } => "Logic",
        HirExprKind::Call { .. } => "Call",
        HirExprKind::MethodCall { .. } => "MethodCall",
        HirExprKind::Field { .. } => "Field",
        HirExprKind::Index { .. } => "Index",
        HirExprKind::List(_) => "List",
        HirExprKind::Dict(_) => "Dict",
        HirExprKind::Tuple(_) => "Tuple",
        HirExprKind::If { .. } => "If",
        HirExprKind::Match { .. } => "Match",
        HirExprKind::Closure { .. } => "Closure",
        HirExprKind::Try { .. } => "Try",
        HirExprKind::TensorSlice { .. } => "TensorSlice",
        HirExprKind::Spawn { .. } => "Spawn",
        HirExprKind::Perform { .. } => "Perform",
        HirExprKind::Handle { .. } => "Handle",
        HirExprKind::Block(_) => "Block",
        HirExprKind::DynTrait { .. } => "DynTrait",
        HirExprKind::NumericCast { .. } => "NumericCast",
        HirExprKind::Pipe { .. } => "Pipe",
        HirExprKind::Quasiquote { .. } => "Quasiquote",
        HirExprKind::Unpack { .. } => "Unpack",
    }
}

/// 语句构造的稳定名字。
fn stmt_kind_name(kind: &HirStmtKind) -> &'static str {
    match kind {
        HirStmtKind::Block(_) => "Block",
        HirStmtKind::Let { .. } => "Let",
        HirStmtKind::Assign { .. } => "Assign",
        HirStmtKind::FnDef { .. } => "FnDef",
        HirStmtKind::Loop { .. } => "Loop",
        HirStmtKind::While { .. } => "While",
        HirStmtKind::Return(_) => "Return",
        HirStmtKind::Break { .. } => "Break",
        HirStmtKind::Continue { .. } => "Continue",
        HirStmtKind::TypeAlias { .. } => "TypeAlias",
        HirStmtKind::EnumDef { .. } => "EnumDef",
        HirStmtKind::StructDef { .. } => "StructDef",
        HirStmtKind::TraitDef { .. } => "TraitDef",
        HirStmtKind::ImplDef { .. } => "ImplDef",
        HirStmtKind::KernelDef { .. } => "KernelDef",
        HirStmtKind::NoGrad { .. } => "NoGrad",
        HirStmtKind::Defer { .. } => "Defer",
        HirStmtKind::Module(_) => "Module",
        HirStmtKind::Use(_) => "Use",
        HirStmtKind::MacroDef { .. } => "MacroDef",
        HirStmtKind::EffectSig { .. } => "EffectSig",
        HirStmtKind::Parallel { .. } => "Parallel",
        HirStmtKind::Public { .. } => "Public",
        HirStmtKind::Worker { .. } => "Worker",
        HirStmtKind::Transaction { .. } => "Transaction",
        HirStmtKind::Eval { .. } => "Eval",
        HirStmtKind::Aggregate { .. } => "Aggregate",
        HirStmtKind::Select { .. } => "Select",
        HirStmtKind::Expr(_) => "Expr",
        HirStmtKind::Commit => "Commit",
        HirStmtKind::Rollback => "Rollback",
    }
}

/// 整棵 HIR 的构造计数（显式栈，1 MiB 线程栈安全）。
fn census(program: &mora::hir::HirProgram) -> BTreeMap<&'static str, usize> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut stack: Vec<HirChildRef<'_>> =
        program.stmts.iter().rev().map(HirChildRef::Stmt).collect();
    let mut buffer = Vec::new();
    while let Some(node) = stack.pop() {
        buffer.clear();
        match node {
            HirChildRef::Stmt(stmt) => {
                *counts.entry(stmt_kind_name(&stmt.kind)).or_insert(0) += 1;
                children_of_stmt(stmt, &mut buffer);
            }
            HirChildRef::Expr(expr) => {
                *counts.entry(expr_kind_name(&expr.kind)).or_insert(0) += 1;
                children_of_expr(expr, &mut buffer);
            }
        }
        stack.extend(buffer.drain(..).rev());
    }
    counts
}

fn required_constructs(fixture: &str) -> &'static [&'static str] {
    REQUIRED_CONSTRUCTS
        .iter()
        .find(|(name, _)| *name == fixture)
        .map(|(_, required)| *required)
        .unwrap_or(&[])
}

fn required_source_fragments(fixture: &str) -> &'static [&'static str] {
    REQUIRED_SOURCE
        .iter()
        .find(|(name, _)| *name == fixture)
        .map(|(_, required)| *required)
        .unwrap_or(&[])
}

fn required_fail_closed_tables(fixture: &str) -> &'static [&'static str] {
    REQUIRED_FAIL_CLOSED_TABLES
        .iter()
        .find(|(name, _)| *name == fixture)
        .map(|(_, tables)| *tables)
        .unwrap_or(&[])
}

fn lsp_doc_params(uri: &str) -> JsonValue {
    JsonParser::new(&format!(r#"{{"textDocument":{{"uri":"{uri}"}}}}"#))
        .parse_value()
        .expect("document params JSON")
}

fn lsp_position_params(uri: &str, line: i64, character: i64) -> JsonValue {
    JsonParser::new(&format!(
        r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{character}}}}}"#
    ))
    .parse_value()
    .expect("position params JSON")
}

/// 守卫：注释里的旧记号或假记号绝不能满足 `REQUIRED_SOURCE` 检查。
#[test]
fn required_source_matching_ignores_comments() {
    let commented_only = "// task fake_fn() -> int ! pure\n/* task block ! pure */\nlet x = 1\n";
    let code = code_without_comments(commented_only);
    assert!(
        !code.contains("task "),
        "line/block comments must be excluded from structural source checks: {code:?}"
    );
    assert!(
        !code.contains("! pure"),
        "comments must not satisfy effect-row checks: {code:?}"
    );
    assert!(
        code.contains("let x = 1"),
        "real code tokens must be preserved: {code:?}"
    );
}

/// 每个 fixture 的全六段分层断言 + 范式覆盖锚点 + fail-closed 结论消费断言。
#[test]
fn conformance_matrix_parse_lower_and_type_coverage() {
    let dir = fixture_dir();
    let mut failures: Vec<String> = Vec::new();
    let mut report: Vec<String> = Vec::new();
    let mut asserted_stages = 0usize;

    assert_eq!(
        FIXTURES.len(),
        10,
        "范式矩阵固定 10 个 fixture（当前 {} 个）",
        FIXTURES.len()
    );
    for stage in ALL_STAGES {
        assert_eq!(
            stage_state(*stage),
            StageState::Asserted,
            "{:?} 段必须按锁死契约断言",
            stage
        );
    }

    for fixture in FIXTURES {
        let path = dir.join(format!("{fixture}.mora"));
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("读取 fixture 失败: {}: {error}", path.display()));

        // ---- 1. CST 层：无损 ----
        let cst = parse_green(&source);
        let reparsed = cst.to_text();
        if reparsed != source {
            let (line, column) = first_difference_line(&source, &reparsed);
            failures.push(format!(
                "{fixture}: CST 无损失败，首个差异在 {line}:{column}"
            ));
            continue;
        }
        asserted_stages += 1;

        // ---- 2. HIR 层：CST -> HIR 翻译零缺口 ----
        let mut ids = NodeIdGen::new();
        let program = match parse_hir(&source, &mut ids) {
            Ok(program) => program,
            Err(errors) => {
                failures.push(format!(
                    "{fixture}: HIR 翻译缺口 {} 条: {errors:?}",
                    errors.len()
                ));
                continue;
            }
        };
        asserted_stages += 1;

        // ---- 范式覆盖锚点：HIR 构造下限 + 剥离注释后的代码记号 ----
        let counts = census(&program);
        for construct in required_constructs(fixture) {
            if counts.get(construct).copied().unwrap_or(0) == 0 {
                failures.push(format!(
                    "{fixture}: 范式构造 {construct} 缺失（fixture 没有真正覆盖该范式）"
                ));
            }
        }
        let code_only = code_without_comments(&source);
        for needle in required_source_fragments(fixture) {
            if !code_only.contains(needle) {
                failures.push(format!(
                    "{fixture}: 剥离注释后的代码缺少记号 {needle:?}（fixture 与范式声明不一致）"
                ));
            }
        }

        // ---- 3. elaborate 层：生产推断零诊断 + 全节点覆盖 + lowering fail-closed 结论消费 ----
        let output = infer_program(&program);
        let nodes = expression_nodes(&program);
        let missing: Vec<String> = nodes
            .iter()
            .filter(|(id, _)| output.results.expr_type(*id).is_none())
            .map(|(id, span)| {
                format!(
                    "{id:?}@{line}:{column}",
                    line = span.line,
                    column = span.column
                )
            })
            .collect();
        if !missing.is_empty() {
            failures.push(format!(
                "{fixture}: {} / {} 个表达式节点缺少类型结论: {}",
                missing.len(),
                nodes.len(),
                missing.join(", ")
            ));
            continue;
        }
        if !output.errors.is_empty() {
            failures.push(format!(
                "{fixture}: infer_program 产生 {} 条类型诊断: {:?}",
                output.errors.len(),
                output.errors
            ));
            continue;
        }
        let typed = match elaborate(program, None) {
            Ok(typed) => typed,
            Err(errors) => {
                failures.push(format!(
                    "{fixture}: 生产 elaborate 失败 ({} 条诊断): {errors:?}",
                    errors.len()
                ));
                continue;
            }
        };

        // 反证 1：清空全部类型结论时，lower_typed 必须在首批缺失结论表上 fail closed
        // （含声明级 method_effect_rows 或表达式级 expr_types）。
        let empty_results = TypeckResults::new();
        match lower_typed(&typed, &empty_results) {
            Ok(_) => {
                failures.push(format!(
                    "{fixture}: 缺失全部类型结论时 lower_typed 未 fail closed"
                ));
                continue;
            }
            Err(error) => {
                let message = error.message();
                if !message.contains("internal error")
                    || (!message.contains("expr_types") && !message.contains("method_effect_rows"))
                {
                    failures.push(format!(
                        "{fixture}: 缺失全部类型结论时错误不匹配 fail-closed 契约: {message}"
                    ));
                    continue;
                }
            }
        }

        // 反证 2：逐表清除该 fixture 依赖的专项结论表，证明 lowering 均 fail closed。
        let mut fail_closed_tables_verified = 1usize; // expr_types
        let mut table_fail = false;
        for table in required_fail_closed_tables(fixture) {
            let mut probe_ids = NodeIdGen::new();
            let probe_hir = parse_hir(&source, &mut probe_ids)
                .expect("previously parsed fixture must parse cleanly");
            let mut tampered = elaborate(probe_hir, None)
                .expect("previously elaborated fixture must elaborate cleanly");
            mora::test_support::clear_lowering_conclusion(&mut tampered, table);
            match lower_typed(&tampered, tampered.results()) {
                Ok(_) => {
                    failures.push(format!(
                        "{fixture}: 清空 `{table}` 结论表后 lower_typed 未 fail closed"
                    ));
                    table_fail = true;
                    break;
                }
                Err(error) => {
                    let message = error.message();
                    if !message.contains("internal error") || !message.contains(table) {
                        failures.push(format!(
                            "{fixture}: 清空 `{table}` 后错误未指向对应结论表: {message}"
                        ));
                        table_fail = true;
                        break;
                    }
                    fail_closed_tables_verified += 1;
                }
            }
        }
        if table_fail {
            continue;
        }
        asserted_stages += 1;

        // ---- 4. lower 层：结论驱动的 HIR -> ControlProgram，并校验结构化 SSA 结果 ----
        let control = match lower_typed(&typed, typed.results()) {
            Ok(control) => control,
            Err(error) => {
                failures.push(format!("{fixture}: lower_typed 失败: {error}"));
                continue;
            }
        };
        if let Err(error) = verify_program(&control) {
            failures.push(format!("{fixture}: ControlProgram 校验失败: {error}"));
            continue;
        }
        let entry = control.func(control.entry);
        let function_count = control.functions.len();
        let block_count: usize = control
            .functions
            .iter()
            .map(|function| function.blocks.len())
            .sum();
        if entry.kind != FunctionKind::Main
            || entry.blocks.is_empty()
            || control
                .functions
                .iter()
                .any(|function| function.blocks.is_empty())
        {
            failures.push(format!(
                "{fixture}: lower 结果缺少 Main 入口或函数基本块: entry={:?}, functions={function_count}, blocks={block_count}",
                entry.kind
            ));
            continue;
        }
        asserted_stages += 1;

        // ---- 5. VM 层：经生产 compile_source 预编译模块闭包，在 v7 堆帧 VM 上执行并校验结果 ----
        match vm_classification(fixture) {
            VmClassification::Runnable(check_value) => {
                let compiled = match compile_source(&source, None, OptLevel::None) {
                    Ok(compiled) => compiled,
                    Err(error) => {
                        failures.push(format!("{fixture}: compile_source 失败: {error}"));
                        continue;
                    }
                };
                let (vm_control, precompiled_modules) = compiled.into_runtime_parts();
                let mut core = mora::test_support::pipeline::runtime()
                    .with_precompiled_modules(precompiled_modules);
                let prog_arc = Arc::new(vm_control);
                let (last_expr, globals) = match execute_program(Arc::clone(&prog_arc), &mut core) {
                    Ok(result) => result,
                    Err(error) => {
                        failures.push(format!("{fixture}: VM execute_program 失败: {error}"));
                        continue;
                    }
                };
                if let Err(error) = run_main_task(prog_arc, globals, &mut core) {
                    failures.push(format!("{fixture}: VM run_main_task 失败: {error}"));
                    continue;
                }
                if let Err(error) = check_value(&last_expr) {
                    failures.push(format!("{fixture}: VM 返回值不符合预期: {error}"));
                    continue;
                }
            }
        }
        asserted_stages += 1;

        // ---- 6. LSP 层：CachedDocumentTree 构建、增量确定性重建与请求期零重解析 ----
        let uri = format!("file:///conformance/{fixture}.mora");
        let peer_uri = format!("file:///conformance/{fixture}_peer.mora");
        let mut cache = CachedDocumentTree::open(&uri, &source);
        let initial_parse_calls = cache.parse_calls(&uri);
        let (initial_cst, initial_snapshot, initial_entry_count) = {
            let module = cache.module(&uri).expect("opened conformance fixture");
            if !module.tree.syntax_errors.is_empty()
                || !module.tree.cst_diagnostics.is_empty()
                || !module.tree.hir_diagnostics.is_empty()
                || !module.tree.type_errors.is_empty()
            {
                failures.push(format!(
                    "{fixture}: LSP CachedDocumentTree 出现诊断: syntax={:?} cst={:?} hir={:?} type={:?}",
                    module.tree.syntax_errors,
                    module.tree.cst_diagnostics,
                    module.tree.hir_diagnostics,
                    module.tree.type_errors
                ));
                continue;
            }
            if module.tree.snapshot.types.is_empty() {
                failures.push(format!("{fixture}: LSP AnalysisSnapshot 类型结论为空"));
                continue;
            }
            if let Some(leaked) = module
                .tree
                .snapshot
                .types
                .entries()
                .iter()
                .find(|entry| has_recovery_type(&entry.ty))
            {
                failures.push(format!(
                    "{fixture}: LSP 快照泄漏内部恢复类型 {:?} at {}:{}",
                    leaked.ty, leaked.line, leaked.column
                ));
                continue;
            }
            (
                Arc::clone(&module.tree.cst),
                Arc::clone(&module.tree.snapshot),
                module.tree.snapshot.types.entries().len(),
            )
        };

        // 变更无关模块不得重解析当前 fixture，CST 与快照 Arc 指针保持不变。
        cache.did_change(&peer_uri, "let peer_marker = 1\n");
        let unchanged = cache.module(&uri).expect("unchanged conformance fixture");
        if cache.parse_calls(&uri) != initial_parse_calls
            || !Arc::ptr_eq(&initial_cst, &unchanged.tree.cst)
            || !Arc::ptr_eq(&initial_snapshot, &unchanged.tree.snapshot)
        {
            failures.push(format!(
                "{fixture}: 编辑无关模块后触发了当前 fixture 重解析或重建"
            ));
            continue;
        }

        // 增量 did_change：末尾追加注释后与全新打开确定性一致，且复用未变顶层 CST 子树。
        let edited_source = format!("{source}\n// lsp incremental probe\n");
        cache.did_change(&uri, &edited_source);
        let fresh = CachedDocumentTree::open(&uri, &edited_source);
        let rebuilt_module = cache.module(&uri).expect("rebuilt conformance fixture");
        let fresh_module = fresh.module(&uri).expect("fresh conformance fixture");
        let reused_top_level = rebuilt_module
            .tree
            .cst
            .children()
            .iter()
            .filter_map(|child| match child {
                mora::syntax::green::GreenChild::Node(node) => Some(node),
                mora::syntax::green::GreenChild::Token(_) => None,
            })
            .any(|new_node| {
                initial_cst
                    .children()
                    .iter()
                    .any(|old_child| match old_child {
                        mora::syntax::green::GreenChild::Node(old_node) => {
                            Arc::ptr_eq(old_node, new_node)
                        }
                        mora::syntax::green::GreenChild::Token(_) => false,
                    })
            });
        if !reused_top_level {
            failures.push(format!(
                "{fixture}: LSP 增量 did_change 未复用任何未变更顶层 CST 子树"
            ));
            continue;
        }
        if rebuilt_module.tree.snapshot.types.entries().len()
            != fresh_module.tree.snapshot.types.entries().len()
            || rebuilt_module.tree.snapshot.symbols.len()
                != fresh_module.tree.snapshot.symbols.len()
        {
            failures.push(format!(
                "{fixture}: LSP 增量重建快照与全新打开不一致: types {} vs {}, symbols {} vs {}",
                rebuilt_module.tree.snapshot.types.entries().len(),
                fresh_module.tree.snapshot.types.entries().len(),
                rebuilt_module.tree.snapshot.symbols.len(),
                fresh_module.tree.snapshot.symbols.len()
            ));
            continue;
        }

        // 请求期零重解析/零重推断断言。
        let docs = HashMap::from([(uri.clone(), DocumentState::for_test(&uri, &source))]);
        let before = build_counts();
        let _ = document_symbol_v3(&docs, &lsp_doc_params(&uri));
        let _ = hover_v3(&docs, &lsp_position_params(&uri, 0, 0));
        let _ = semantic_tokens_v3(&docs, &lsp_doc_params(&uri));
        let after = build_counts();
        if after != before {
            failures.push(format!(
                "{fixture}: LSP 请求期触发了重建: before={before:?}, after={after:?}"
            ));
            continue;
        }
        asserted_stages += 1;

        report.push(format!(
            "{fixture}: 表达式 {}，结论表 fail-closed {} 项，构造 {:?}，SSA 函数 {}，基本块 {}，VM=PASS，LSP 类型项 {}",
            nodes.len(),
            fail_closed_tables_verified,
            counts,
            function_count,
            block_count,
            initial_entry_count
        ));
    }

    let mut stage_report: Vec<String> = Vec::new();
    for stage in ALL_STAGES {
        match stage_state(*stage) {
            StageState::Asserted => stage_report.push(format!("{}: 已断言", stage.label())),
        }
    }

    println!("范式一致性矩阵（{} 个 fixture）", FIXTURES.len());
    for line in &stage_report {
        println!("  [段] {line}");
    }
    for line in &report {
        println!("  {line}");
    }
    println!(
        "  统计：已断言层 {} / {} 次，跳过层 0 段",
        asserted_stages,
        FIXTURES.len() * ALL_STAGES.len()
    );

    assert!(
        failures.is_empty(),
        "范式矩阵失败 {} 项：\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!(
        asserted_stages,
        FIXTURES.len() * ALL_STAGES.len(),
        "每枚 fixture 必须完整通过全部六段断言（CST/HIR/elaborate/lower/VM/LSP）"
    );
}

/// 基准文件与解析文本的首个差异位置（1 基行列），用于无损失败时定位。
fn first_difference_line(expected: &str, actual: &str) -> (usize, usize) {
    let mut line = 1usize;
    let mut column = 1usize;
    for (left, right) in expected.chars().zip(actual.chars()) {
        if left != right {
            return (line, column);
        }
        if left as u32 == 10 {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}
