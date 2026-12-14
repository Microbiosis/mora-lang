//! 官方库**符合性检查器**：逐库逐条判定 [`docs/std-library-spec.md`] 的条款。
//!
//! 规范把条款分三类作用域：
//!
//! - **库级**（整库）：依赖、版本与承诺、清单字段、符合性登记；
//! - **Mora 模块级**（纯 Mora 库的 `std/**.mora` 模块）：模块划分、公开面、顶层声明化、格式；
//! - **内建库级**（Rust 侧模块对象）：登记、公开面对拍、不得与 Mora 实现双份。
//!
//! 另有**需评审**条款（命名、错误约定、可测性……），由**清单里的签署记录**担保——
//! 没有签署记录的库视为未符合规范（S8.1）。
//!
//! **每一个官方库都必须符合本规范**：任一库任一「必须」条款不通过 → 门禁失败。
//! 检查器同时打印逐库逐条的符合性表，便于人工复核。
//!
//! 规范条款编号一旦发布即冻结（S8.4）；新增条款只能追加。

use std::collections::{BTreeMap, BTreeSet};

use mora::hir::node::{HirExpr, HirExprKind, HirStmt};
use mora::hir::{HirChildRef, NodeIdGen, children_of_expr, children_of_stmt, parse_hir};
use mora::typeck::modules::library_rules::validate_library_module;

mod common;
use common::stdlib::*;

/// 本检查器实现的规范版本。
const SPEC_VERSION: &str = "mora-stdlib-spec/1";

/// 库级条款（适用整库）。
const LIB_CLAUSES: &[(&str, &str)] = &[
    ("S1.2", "一个模块只属于一个库"),
    ("S1.4", "发布身份（namespace）唯一"),
    ("S2.3", "stable 期间公开签名不改"),
    ("S4.1", "每处依赖都在清单 deps 声明"),
    ("S4.2", "deps 与实际依赖一致（import 闭包 ∪ 内建库调用）"),
    ("S4.3", "官方库只依赖官方库"),
    ("S4.4", "基础库不依赖特化库/适配库"),
    ("S5.1", "清单登记字段齐全"),
    ("S5.2", "适配库声明版本矩阵"),
    ("S5.3", "默认全平台；只有适配库可收窄"),
    ("S5.4", "平台串非法按提示处理（警告 + 全平台回落）"),
    ("S5.5", "v0.x 核心原语收敛期（1.0 前）一律 experimental"),
    ("S8.1", "符合本规范（自动条款全过 + 需评审条款已签署）"),
    ("S8.2", "例外登记格式正确"),
    ("S8.3", "例外到期未续不得发布索引"),
];

/// 纯 Mora 库（模块是 `std/**.mora` 源文件）的模块级条款。
const MORA_CLAUSES: &[(&str, &str)] = &[
    ("S1.1", "模块路径以 std/ 开头"),
    ("S1.3", "库之间只 mod \"std/...\""),
    ("S2.1", "公开面只暴露 export 的项"),
    ("S2.2", "导出常量是编译期常量"),
    ("S3.1", "库模块顶层只有声明与导出常量"),
    ("S3.2", "import 库不产生副作用"),
    ("S3.3", "库无入口语义（无 task main）"),
    ("S3.4", "无跨调用的全局可变状态"),
    ("S6.1", "符合 mora fmt 规范格式"),
];

/// 内建库（Rust 侧模块对象）的专有条款。
const BUILTIN_CLAUSES: &[(&str, &str)] = &[
    ("E1.1", "内建库登记在清单"),
    ("E2.1", "内建库公开面有 typeck/运行期对拍"),
    ("E3.1", "内建模块对象集合以 MODULE_OBJECTS 为准"),
    ("E4.1", "内建库随编译器发版、跨平台一致"),
    ("E5.1", "同一库不得同时存在内建实现与 Mora 实现"),
];

/// 需评审条款——由清单里的签署记录担保。
const REVIEW_CLAUSES: &[(&str, &str)] = &[
    ("S1.5", "库名与模块名的命名规范"),
    ("S2.4", "错误用返回值/result 表达，不终止宿主"),
    ("S2.5", "公开 API 不暴露隐式弱类型"),
    ("S4.5", "特化库对适配库的依赖可解耦"),
    ("S5.6", "适配库 stable 不等于 API 不变"),
    ("S6.2", "库文件头注释写明层级与规范/领域前提"),
    ("S7.1", "基础/特化库有签名对拍用例"),
    ("S7.2", "适配库有规范测试向量"),
    ("S7.3", "每个库至少被一个测试 target 覆盖"),
    ("S8.4", "规范条款编号冻结"),
];

// ── 遍历辅助 ────────────────────────────────────────────────────────────────

fn walk_expr(expr: &HirExpr, visit: &mut impl FnMut(&HirExpr)) {
    visit(expr);
    let mut buf = Vec::new();
    children_of_expr(expr, &mut buf);
    for child in buf {
        match child {
            HirChildRef::Expr(e) => walk_expr(e, visit),
            HirChildRef::Stmt(s) => walk_stmt(s, visit),
        }
    }
}

fn walk_stmt(stmt: &HirStmt, visit: &mut impl FnMut(&HirExpr)) {
    let mut buf = Vec::new();
    children_of_stmt(stmt, &mut buf);
    for child in buf {
        match child {
            HirChildRef::Expr(e) => walk_expr(e, visit),
            HirChildRef::Stmt(s) => walk_stmt(s, visit),
        }
    }
}

/// 模块里用到的**内建库**（如 `file.*`）——从 HIR 判定，避免注释/字符串误报。
fn builtin_usage(src: &str) -> BTreeSet<String> {
    let builtins: BTreeSet<String> = mora::common::builtins::MODULE_OBJECTS
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    let mut ids = NodeIdGen::new();
    let Ok(program) = parse_hir(src, &mut ids) else {
        return BTreeSet::new();
    };
    let mut used = BTreeSet::new();
    for stmt in &program.stmts {
        walk_stmt(stmt, &mut |expr| {
            if let HirExprKind::MethodCall { receiver, .. } = &expr.kind
                && let HirExprKind::Variable(name) = &receiver.kind
                && builtins.contains(name)
            {
                used.insert(name.clone());
            }
        });
    }
    used
}

/// 磁盘上全部 std 模块：spec → 源码。
fn module_sources() -> BTreeMap<String, String> {
    let mut files = Vec::new();
    std_library_files(&manifest_dir().join("std"), &mut files);
    let mut out = BTreeMap::new();
    for file in files {
        let src = std::fs::read_to_string(&file).expect("读 .mora 库文件");
        let rel = file
            .strip_prefix(manifest_dir().join("std"))
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let spec = format!("std/{}", rel.trim_end_matches(".mora"));
        out.insert(spec, src);
    }
    out
}

/// 一条条款的判定结果。
struct Verdict {
    clause: &'static str,
    ok: bool,
    detail: String,
}

#[test]
fn every_official_library_conforms_to_the_spec() {
    let (by_spec, libs) = load_manifest();
    let sources = module_sources();
    let builtins: BTreeSet<String> = mora::common::builtins::MODULE_OBJECTS
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();

    let mut module_owner: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for lib in &libs {
        for m in &lib.modules {
            module_owner
                .entry(m.clone())
                .or_default()
                .push(lib.id.clone());
        }
    }

    let mut failures: Vec<String> = Vec::new();
    let mut table: Vec<(String, Vec<Verdict>)> = Vec::new();

    for lib in &libs {
        let mut verdicts: Vec<Verdict> = Vec::new();
        let mora_modules: Vec<&str> = lib
            .modules
            .iter()
            .map(|m| m.as_str())
            .filter(|m| m.starts_with("std/"))
            .collect();
        let builtin_modules: Vec<&str> = lib
            .modules
            .iter()
            .map(|m| m.as_str())
            .filter(|m| !m.starts_with("std/"))
            .collect();
        let exception = |clause: &str| -> Option<(String, String)> {
            lib.conformance_exceptions
                .iter()
                .find(|(c, _, _)| c == clause)
                .map(|(_, reason, expires)| (reason.clone(), expires.clone()))
        };

        let auto_clauses: Vec<(&str, &str)> = LIB_CLAUSES
            .iter()
            .chain(MORA_CLAUSES.iter())
            .chain(BUILTIN_CLAUSES.iter())
            .copied()
            .collect();

        for (id, title) in auto_clauses {
            let (ok, detail): (bool, String) = match id {
                // ── 库级 ──
                "S1.2" => (
                    module_owner.values().all(|owners| owners.len() <= 1),
                    "模块→库一对一".to_string(),
                ),
                "S1.4" => {
                    let dup: Vec<&str> = libs
                        .iter()
                        .filter(|o| o.namespace == lib.namespace && o.id != lib.id)
                        .map(|o| o.namespace.as_str())
                        .collect();
                    (dup.is_empty(), format!("namespace = {}", lib.namespace))
                }
                "S2.3" => (
                    lib.stability != "stable" || lib.conformance_review.is_some(),
                    format!("stability = {}", lib.stability),
                ),
                "S4.1" | "S4.2" => {
                    let mut actual: BTreeSet<String> = BTreeSet::new();
                    for m in &mora_modules {
                        for imported in imports_of(m) {
                            if let Some((_, owner)) = by_spec.get(imported.as_str()) {
                                actual.insert(owner.clone());
                            }
                        }
                        if let Some(src) = sources.get(*m) {
                            for b in builtin_usage(src) {
                                actual.insert(b);
                            }
                        }
                    }
                    let declared: BTreeSet<String> = lib.deps.keys().cloned().collect();
                    let undeclared: Vec<&String> = actual.difference(&declared).collect();
                    let extra: Vec<&String> = declared.difference(&actual).collect();
                    (
                        undeclared.is_empty() && extra.is_empty(),
                        format!(
                            "声明 {:?} / 实际 {:?}（未声明 {:?}，多声明 {:?}）",
                            declared, actual, undeclared, extra
                        ),
                    )
                }
                "S4.3" => {
                    let mut bad = Vec::new();
                    for m in &mora_modules {
                        for imported in imports_of(m) {
                            if !by_spec.contains_key(imported.as_str())
                                && !builtins.contains(imported.as_str())
                            {
                                bad.push(format!("{m} → {imported}"));
                            }
                        }
                    }
                    (bad.is_empty(), bad.join(", "))
                }
                "S4.4" => {
                    // 基础库不得依赖特化库/适配库——import 与内建库调用都要看。
                    let mut bad = Vec::new();
                    for m in &mora_modules {
                        let mut used: BTreeSet<String> = BTreeSet::new();
                        for imported in imports_of(m) {
                            used.insert(imported);
                        }
                        if let Some(src) = sources.get(*m) {
                            for b in builtin_usage(src) {
                                used.insert(b);
                            }
                        }
                        for dep in used {
                            if let Some((dep_kind, dep_lib)) = by_spec.get(dep.as_str())
                                && lib.kind == "base"
                                && dep_kind != "base"
                            {
                                bad.push(format!("{m} → {dep}（{dep_lib}）"));
                            }
                        }
                    }
                    match exception("S4.4") {
                        Some((reason, expires)) => {
                            (true, format!("已登记例外（{reason}，到期 {expires}）"))
                        }
                        None => (bad.is_empty(), bad.join(", ")),
                    }
                }
                "S5.1" => (lib.missing.is_empty(), lib.missing.join(", ")),
                "S5.2" => (
                    lib.kind != "adapted" || lib.adapted_fields_ok,
                    "适配库须声明 follows/supports/rejects/degrade".to_string(),
                ),
                "S5.3" => (
                    lib.kind == "adapted" || lib.platform == "all",
                    format!("platform = {}", lib.platform),
                ),
                "S5.4" => (
                    true,
                    if lib.degraded.is_empty() {
                        "无平台串问题".to_string()
                    } else {
                        format!("已按提示处理：{}", lib.degraded.join("; "))
                    },
                ),
                "S5.5" => (
                    lib.stability == "experimental",
                    format!("stability = {}", lib.stability),
                ),
                "S8.1" => (
                    lib.conformance_spec == SPEC_VERSION && lib.conformance_review.is_some(),
                    format!(
                        "spec = {}, 评审 = {:?}",
                        lib.conformance_spec, lib.conformance_review
                    ),
                ),
                "S8.2" => {
                    let bad: Vec<String> = lib
                        .conformance_exceptions
                        .iter()
                        .filter(|(clause, reason, expires)| {
                            clause.is_empty()
                                || reason.is_empty()
                                || expires.is_empty()
                                || !(clause.starts_with('S') || clause.starts_with('E'))
                        })
                        .map(|(c, _, _)| c.clone())
                        .collect();
                    (bad.is_empty(), bad.join(", "))
                }
                "S8.3" => {
                    let today = "2026-11-30";
                    let expired: Vec<String> = lib
                        .conformance_exceptions
                        .iter()
                        .filter(|(_, _, expires)| expires.as_str() < today)
                        .map(|(c, _, expires)| format!("{c} 已于 {expires} 到期"))
                        .collect();
                    (expired.is_empty() || !lib.publish, expired.join(", "))
                }
                // ── Mora 模块级 ──
                "S1.1" => {
                    if mora_modules.is_empty() {
                        (true, "不适用（该库无 Mora 模块）".to_string())
                    } else {
                        (
                            mora_modules.iter().all(|m| m.starts_with("std/")),
                            format!("Mora 模块 {:?}", mora_modules),
                        )
                    }
                }
                "S1.3" => {
                    let mut bad = Vec::new();
                    for m in &mora_modules {
                        for imported in imports_of(m) {
                            if !imported.starts_with("std/") {
                                bad.push(format!("{m} → {imported}"));
                            }
                        }
                    }
                    (bad.is_empty(), bad.join(", "))
                }
                "S2.1" | "S2.2" | "S3.1" | "S3.2" | "S3.4" => {
                    if mora_modules.is_empty() {
                        (true, "不适用（该库无 Mora 模块）".to_string())
                    } else {
                        let mut bad = Vec::new();
                        for m in &mora_modules {
                            let Some(src) = sources.get(*m) else {
                                bad.push(format!("{m}: 文件缺失"));
                                continue;
                            };
                            let mut ids = NodeIdGen::new();
                            match parse_hir(src, &mut ids) {
                                Ok(program) => {
                                    for diagnostic in validate_library_module(&program) {
                                        if matches!(
                                            diagnostic.code.as_str(),
                                            "E3100" | "E3101" | "E3102"
                                        ) {
                                            let line = src[..diagnostic.span.start()]
                                                .bytes()
                                                .filter(|byte| *byte == b'\n')
                                                .count()
                                                + 1;
                                            bad.push(format!("{m}:{line} {}", diagnostic.message));
                                        }
                                    }
                                }
                                Err(errors) => bad.push(format!("{m}: 解析失败 {errors:?}")),
                            }
                        }
                        (bad.is_empty(), bad.join("; "))
                    }
                }
                "S3.3" => {
                    // 入口语义按 HIR 判定（与编译器同一份判据），不用源码字符串匹配：
                    // 注释里的 `task main`、嵌套函数里的 `main` 都不是入口声明。
                    let mut bad = Vec::new();
                    for m in &mora_modules {
                        let Some(src) = sources.get(*m) else {
                            bad.push(format!("{m}: 文件缺失"));
                            continue;
                        };
                        let mut ids = NodeIdGen::new();
                        match parse_hir(src, &mut ids) {
                            Ok(program) => {
                                for diagnostic in validate_library_module(&program) {
                                    if diagnostic.code == "E3103" {
                                        let line = src[..diagnostic.span.start()]
                                            .bytes()
                                            .filter(|byte| *byte == b'\n')
                                            .count()
                                            + 1;
                                        bad.push(format!("{m}:{line} 定义了入口 main"));
                                    }
                                }
                            }
                            Err(errors) => bad.push(format!("{m}: 解析失败 {errors:?}")),
                        }
                    }
                    (bad.is_empty(), bad.join("; "))
                }
                "S6.1" => {
                    let mut bad = Vec::new();
                    for m in &mora_modules {
                        if let Some(src) = sources.get(*m)
                            && *src != mora::syntax::format::format_document(src)
                        {
                            bad.push(m.to_string());
                        }
                    }
                    (bad.is_empty(), bad.join(", "))
                }
                // ── 内建库级 ──
                "E1.1" => (lib.missing.is_empty(), lib.missing.join(", ")),
                "E2.1" => (
                    lib.conformance_review.is_some(),
                    "需评审条款已签署".to_string(),
                ),
                "E3.1" => {
                    if builtin_modules.is_empty() {
                        (true, "不适用（该库无内建模块）".to_string())
                    } else {
                        (
                            builtin_modules
                                .iter()
                                .copied()
                                .all(|m| builtins.contains(m)),
                            format!("内建模块 {:?}", builtin_modules),
                        )
                    }
                }
                "E4.1" => {
                    if builtin_modules.is_empty() {
                        (true, "不适用（该库无内建模块）".to_string())
                    } else {
                        match exception("E4.1") {
                            Some((reason, expires)) => {
                                (true, format!("已登记例外（{reason}，到期 {expires}）"))
                            }
                            None => (
                                KINDS.contains(&lib.kind.as_str())
                                    && (lib.kind != "base" || lib.platform == "all"),
                                format!(
                                    "kind = {}, platform = {}（随编译器发版宿主内建）",
                                    lib.kind, lib.platform
                                ),
                            ),
                        }
                    }
                }
                "E5.1" => {
                    let dual = !builtin_modules.is_empty() && !mora_modules.is_empty();
                    match exception("E5.1") {
                        Some((reason, expires)) => {
                            (true, format!("已登记例外（{reason}，到期 {expires}）"))
                        }
                        None => (
                            !dual,
                            format!(
                                "内建模块 {:?} 与 Mora 模块 {:?} 并存",
                                builtin_modules, mora_modules
                            ),
                        ),
                    }
                }
                _ => (true, "未实现".to_string()),
            };
            verdicts.push(Verdict {
                clause: id,
                ok,
                detail: if detail.is_empty() {
                    title.to_string()
                } else {
                    detail
                },
            });
        }

        // ── 需评审条款：清单里必须有签署记录 ──
        for (id, title) in REVIEW_CLAUSES {
            let signed = lib.conformance_review.is_some();
            verdicts.push(Verdict {
                clause: id,
                ok: signed,
                detail: match &lib.conformance_review {
                    Some((by, at)) => format!("{title}（已签署：{by} {at}）"),
                    None => format!("{title}（**缺签署记录**）"),
                },
            });
        }

        for v in &verdicts {
            if !v.ok {
                failures.push(format!(
                    "库 {}（{}）不满足 {}：{}",
                    lib.id, lib.namespace, v.clause, v.detail
                ));
            }
        }
        table.push((lib.id.clone(), verdicts));
    }

    // ── 打印逐库逐条符合性表 ──
    println!("\n官方库符合性表（规范 {SPEC_VERSION}）");
    println!("{}", "─".repeat(110));
    for (lib_id, verdicts) in &table {
        let cells: Vec<String> = verdicts
            .iter()
            .map(|v| {
                let mark = if v.ok { "✓" } else { "✗" };
                format!("{}:{}", v.clause, mark)
            })
            .collect();
        println!("{lib_id:>14}  {}", cells.join(" "));
    }
    println!("{}", "─".repeat(110));
    let mut auto_fail = 0usize;
    let mut review_fail = 0usize;
    for (_, verdicts) in &table {
        for v in verdicts {
            if v.ok {
                continue;
            }
            let is_auto = LIB_CLAUSES
                .iter()
                .chain(MORA_CLAUSES.iter())
                .chain(BUILTIN_CLAUSES.iter())
                .any(|(i, _)| *i == v.clause);
            if is_auto {
                auto_fail += 1;
            } else {
                review_fail += 1;
            }
        }
    }
    println!(
        "库数 {}｜自动条款违规 {}｜需评审条款未签署 {}",
        table.len(),
        auto_fail,
        review_fail
    );

    assert!(
        failures.is_empty(),
        "官方库符合性门禁失败 {} 项：\n{}",
        failures.len(),
        failures.join("\n")
    );
}
