//! 范式一致性矩阵：对 tests/conformance/ 下的 10 个范式 fixture 做分层断言。
//!
//! 分层口径与树架构计划的最终六段一致（不再使用多阶段编号）：
//!   CST -> HIR -> elaborate -> lower -> VM -> LSP
//! 当前矩阵可断言的层：
//! - CST：parse_green(source).to_text() == source（无损）；
//! - HIR：parse_hir 为已定稿签名，Ok 即零翻译错误；
//! - elaborate：过渡推断器 hir_hm::infer_program 之后每个 HIR 表达式节点都有
//!   类型结论（本层不判诊断为零，故标记为过渡断言；fixture 的类型修正属于 R4-3）；
//! - lower：每个 fixture 都经生产 `lower_typed` 降低为 `ControlProgram`，并由
//!   `verify_program` 校验 CFG/SSA 不变量；类型结论经测试专用宽松装配桥提供，
//!   lowering 一旦退化本层立即失败；
//! - VM / LSP：当前矩阵不依赖过渡入口 旧前端 的编译执行能力，跳过并在报告里列出原因。
//!
//! 此外每个 fixture 还断言「真的覆盖了该范式的主要构造」：HIR 构造计数下限 +
//! 源码关键记号必须出现，防止 fixture 退化成一段语法同义反复。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use mora::hir::node::HirExprKind;
use mora::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use mora::hir::{HirStmtKind, NodeIdGen, expression_nodes, parse_hir};
use mora::mir::control::{FunctionKind, lower_typed, verify_program};
use mora::syntax::parse_green;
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
            Stage::Elaborate => "elaborate 类型结论",
            Stage::Lower => "lower 单向降级",
            Stage::Vm => "VM 执行",
            Stage::Lsp => "LSP 缓存通道",
        }
    }
}

/// 矩阵对该段的当前状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StageState {
    /// 已按锁死契约断言（入口已落地）。
    Asserted,
    /// 过渡实现可断言，锁死入口未实现；断言口径记录在案。
    AssertedTransitional,
    /// 本段尚未实现，跳过并记录原因（不得静默跳过）。
    Skipped(&'static str),
}

/// 六段的当前状态表：exhaustive match 保证新增段必须显式表态。
fn stage_state(stage: Stage) -> StageState {
    match stage {
        Stage::Cst => StageState::Asserted,
        Stage::Hir => StageState::Asserted,
        Stage::Elaborate => StageState::AssertedTransitional,
        Stage::Lower => StageState::Asserted,
        Stage::Vm => StageState::Skipped(
            "矩阵不依赖迁移期 旧前端 编译执行入口；堆帧 VM 由 runtime 测试套件覆盖",
        ),
        Stage::Lsp => StageState::Skipped("CachedDocumentTree / elaborate_for_lsp 尚未实现"),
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
    ("kernels_shared", &["KernelDef", "IndexAssign", "If"]),
];

/// 每个 fixture 源码必须出现的关键记号（结构性证据：防止范式被掏空）。
const REQUIRED_SOURCE: &[(&str, &[&str])] = &[
    ("functions_closures", &["task ", "fn(", "factor: int = 2"]),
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
        &["effect Ask", "perform Ask", "handle Ask", "! pure"],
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
        &["spawn ", "channel(", "select", "context()"],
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
        HirStmtKind::IndexAssign { .. } => "IndexAssign",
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

/// 取某个 fixture 的必需构造清单。
fn required_constructs(fixture: &str) -> &'static [&'static str] {
    REQUIRED_CONSTRUCTS
        .iter()
        .find(|(name, _)| *name == fixture)
        .map(|(_, required)| *required)
        .unwrap_or(&[])
}

/// 取某个 fixture 的必需源码记号清单。
fn required_source_fragments(fixture: &str) -> &'static [&'static str] {
    REQUIRED_SOURCE
        .iter()
        .find(|(name, _)| *name == fixture)
        .map(|(_, required)| *required)
        .unwrap_or(&[])
}

/// 每个 fixture 的分层断言 + 范式覆盖锚点断言。
#[test]
fn conformance_matrix_parse_lower_and_type_coverage() {
    let dir = fixture_dir();
    let mut failures: Vec<String> = Vec::new();
    let mut report: Vec<String> = Vec::new();
    let mut asserted_stages = 0usize;
    let mut skipped_stages = 0usize;

    assert_eq!(
        FIXTURES.len(),
        10,
        "范式矩阵固定 10 个 fixture（当前 {} 个）",
        FIXTURES.len()
    );
    assert_eq!(
        stage_state(Stage::Lower),
        StageState::Asserted,
        "lower 层必须由 conformance matrix 实际执行并校验"
    );

    for fixture in FIXTURES {
        let path = dir.join(format!("{fixture}.mora"));
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("读取 fixture 失败: {}: {error}", path.display()));

        // ---- CST 层：无损 ----
        assert_eq!(
            stage_state(Stage::Cst),
            StageState::Asserted,
            "CST 层必须由 parse_green 断言"
        );
        let cst = parse_green(&source);
        let reparsed = cst.to_text();
        if reparsed != source {
            let (line, column) = first_difference_line(&source, &reparsed);
            failures.push(format!(
                "{}: CST 无损失败，首个差异在 {line}:{column}",
                fixture
            ));
            continue;
        }
        asserted_stages += 1;

        // ---- HIR 层：CST -> HIR 翻译零缺口 ----
        let parsed_stage = match stage_state(Stage::Hir) {
            StageState::Asserted | StageState::AssertedTransitional => stage_state(Stage::Hir),
            StageState::Skipped(reason) => {
                failures.push(format!(
                    "{fixture}: HIR 层被跳过但仍是后续断言前提: {reason}"
                ));
                continue;
            }
        };
        assert!(
            matches!(
                parsed_stage,
                StageState::Asserted | StageState::AssertedTransitional
            ),
            "HIR 层必须可断言"
        );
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

        // ---- elaborate 层：过渡推断器给出全量类型结论 ----
        match stage_state(Stage::Elaborate) {
            StageState::Asserted | StageState::AssertedTransitional => {}
            StageState::Skipped(reason) => {
                failures.push(format!(
                    "{fixture}: elaborate 层被跳过，但类型结论是矩阵核心判据: {reason}"
                ));
                continue;
            }
        }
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
        asserted_stages += 1;

        // ---- 范式覆盖锚点：HIR 构造下限 + 源码记号 ----
        let counts = census(&program);
        for construct in required_constructs(fixture) {
            if counts.get(construct).copied().unwrap_or(0) == 0 {
                failures.push(format!(
                    "{fixture}: 范式构造 {construct} 缺失（fixture 没有真正覆盖该范式）"
                ));
            }
        }
        for needle in required_source_fragments(fixture) {
            if !source.contains(needle) {
                failures.push(format!(
                    "{fixture}: 源码缺少记号 {needle:?}（fixture 与范式声明不一致）"
                ));
            }
        }

        // ---- lower 层：结论驱动的 HIR -> ControlProgram，并校验结构化 SSA 结果 ----
        //
        // elaborate 层是过渡断言（只判类型覆盖，不判诊断为零），所以这里经由测试专用的
        // 宽松装配桥拿到 `TypedHirProgram`：`lower_typed` / `verify_program` 本身是生产
        // 实现，lowering 一旦退化本层立即失败。fixture 源码不做任何为了让 lowering 通过
        // 而做的删改（范式语料迁移属于 R4-3）。
        match stage_state(Stage::Lower) {
            StageState::Asserted | StageState::AssertedTransitional => {}
            StageState::Skipped(reason) => {
                failures.push(format!("{fixture}: lower 层被跳过: {reason}"));
                continue;
            }
        }
        let typed = match mora::test_support::elaborate_lenient(program) {
            Ok(typed) => typed,
            Err(error) => {
                failures.push(format!("{fixture}: 宽松装配失败: {error}"));
                continue;
            }
        };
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

        report.push(format!(
            "{fixture}: 表达式 {}，类型结论 {}，构造 {:?}，SSA 函数 {}，基本块 {}",
            nodes.len(),
            nodes.len(),
            counts,
            function_count,
            block_count
        ));
    }

    // 跳过的层必须在报告里逐条列出原因（不得静默跳过）。
    let mut stage_report: Vec<String> = Vec::new();
    for stage in ALL_STAGES {
        match stage_state(*stage) {
            StageState::Asserted => stage_report.push(format!("{}: 已断言", stage.label())),
            StageState::AssertedTransitional => {
                stage_report.push(format!("{}: 过渡断言", stage.label()));
            }
            StageState::Skipped(reason) => {
                skipped_stages += 1;
                stage_report.push(format!("{}: 跳过（{reason}）", stage.label()));
            }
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
        "  统计：已断言层 {} 次，跳过层 {} 段",
        asserted_stages, skipped_stages
    );

    assert!(
        failures.is_empty(),
        "范式矩阵失败 {} 项：\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        asserted_stages >= FIXTURES.len() * 4,
        "每枚 fixture 至少要有 CST / HIR / elaborate / lower 四层断言，当前 {asserted_stages} 次"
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
