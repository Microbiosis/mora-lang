//! hir_hm 覆盖率诊断：按 HIR 表达式种类统计「有类型结论」的比例，并给出
//! 未覆盖节点的父链归因（哪条构造没有进入子树）。
//!
//! 与 hir_hm_differential 的覆盖计数同源（同一入口），但按构造种类分组，
//! 用来定位迁移还剩哪些构造没有结论，而不是只看一个总数。
//!
//! 基线演进：构造族 4 之后 14660/15233（96.24%）；构造族 6（Match/Spawn/
//! Perform/Handle 根构造 + StructDef 默认值/Defer/Select 等语句子树收口）之后
//! 15233/15233（100%）。下限锁定实测值，防止「只覆盖根构造、不进子树」的退化。

use std::collections::BTreeMap;

use mora::hir::node::HirExprKind;
use mora::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use mora::hir::{HirStmtKind, NodeIdGen, parse_hir};
use mora::typeck::hir_hm::infer_program;

fn kinds_of(kind: &HirExprKind) -> &'static str {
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

/// 语句种类的简写名：未覆盖节点的父链里用来指认「哪条语句没有进入子树」。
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

#[test]
fn coverage_by_construct_kind() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "mora") {
                out.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for sub in ["std", "examples", "test_data"] {
        walk(&root.join(sub), &mut files);
    }
    files.sort();
    let mut totals: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut covered: BTreeMap<&'static str, usize> = BTreeMap::new();
    // 未覆盖归因：(父链, 节点种类) → (出现次数, 最多三个 文件:行:列 例子)。
    let mut attribution: BTreeMap<(String, &'static str), (usize, Vec<String>)> = BTreeMap::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read");
        let mut ids = NodeIdGen::new();
        let program = parse_hir(&source, &mut ids)
            .unwrap_or_else(|errors| panic!("{}: {errors:?}", path.display()));
        let output = infer_program(&program);
        let file_label = path
            .strip_prefix(root)
            .map(|relative| relative.display().to_string())
            .unwrap_or_else(|_| path.display().to_string());
        // 显式栈 + 每节点父链（父链只含构造名，便于按「哪条父构造跳过子树」聚合）。
        let mut stack: Vec<(HirChildRef, Vec<&'static str>)> = program
            .stmts
            .iter()
            .rev()
            .map(|stmt| (HirChildRef::Stmt(stmt), Vec::new()))
            .collect();
        let mut buffer = Vec::new();
        while let Some((node, chain)) = stack.pop() {
            buffer.clear();
            let mut child_chain = chain.clone();
            match node {
                HirChildRef::Stmt(stmt) => {
                    child_chain.push(stmt_kind_name(&stmt.kind));
                    children_of_stmt(stmt, &mut buffer);
                }
                HirChildRef::Expr(expr) => {
                    let kind = kinds_of(&expr.kind);
                    *totals.entry(kind).or_insert(0) += 1;
                    if output.results.expr_type(expr.id()).is_some() {
                        *covered.entry(kind).or_insert(0) += 1;
                    } else {
                        let span = expr.span.span;
                        let key = (chain.join(">"), kind);
                        let entry = attribution.entry(key).or_insert((0, Vec::new()));
                        entry.0 += 1;
                        if entry.1.len() < 3 {
                            entry
                                .1
                                .push(format!("{file_label}:{}:{}", span.line, span.column));
                        }
                    }
                    child_chain.push(kind);
                    children_of_expr(expr, &mut buffer);
                }
            }
            stack.extend(
                buffer
                    .drain(..)
                    .rev()
                    .map(|child| (child, child_chain.clone())),
            );
        }
    }
    let mut uncovered_total = 0usize;
    let mut total_all = 0usize;
    for (kind, total) in &totals {
        let hit = covered.get(kind).copied().unwrap_or(0);
        total_all += total;
        uncovered_total += total - hit;
        println!("{kind}: {hit}/{total}");
    }
    println!("合计：{}/{}", total_all - uncovered_total, total_all);
    let mut ranked: Vec<_> = attribution.into_iter().collect();
    ranked.sort_by_key(|((_, _), (count, _))| std::cmp::Reverse(*count));
    println!("未覆盖归因（父链 > 节点种类：次数，例子）：");
    for ((chain, kind), (count, examples)) in ranked.iter().take(60) {
        let parent = if chain.is_empty() {
            "<顶层>"
        } else {
            chain.as_str()
        };
        println!("  {parent} > {kind}: {count}，例 {}", examples.join(" "));
    }
    let ratio = (total_all - uncovered_total) as f64 / total_all as f64;
    println!(
        "覆盖率：{:.2}%（{}/{}）",
        ratio * 100.0,
        total_all - uncovered_total,
        total_all
    );
    // 下限锁定构造族 6 收口后的实测值：每个 HirExprKind 变体都有分支，且每种
    // 变体都进入子节点。新增语料里若出现「有构造没结论」，这条断言会立刻拦下。
    const COVERAGE_FLOOR: f64 = 1.0;
    assert!(
        ratio >= COVERAGE_FLOOR,
        "覆盖率低于下限 {:.2}%：当前 {:.4}，未覆盖 {uncovered_total} 个",
        COVERAGE_FLOOR * 100.0,
        ratio
    );
    assert_eq!(uncovered_total, 0, "仍有未覆盖表达式：见上方归因");
}
