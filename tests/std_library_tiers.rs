//! 标准库分层门禁：**清单完整性 + 字段校验政策 + 依赖方向 + 适配库版本矩阵**。
//!
//! 规范见 `docs/standard-library-tiers.md` 与 `docs/std-library-spec.md`。
//! 共用件（清单加载、仓库侧事实、声明判定）在 `tests/common/stdlib.rs`。

use std::collections::BTreeMap;

mod common;
use common::stdlib::*;

// ── 门禁 ───────────────────────────────────────────────────────────────────

#[test]
fn manifest_is_complete_and_decision_fields_are_rejected() {
    let (by_spec, libs) = load_manifest();
    let on_disk = std_modules_on_disk();
    let mut problems = Vec::new();

    // 1. 磁盘上的每个 std 模块都必须登记；登记的必须真实存在。
    for spec in &on_disk {
        if !by_spec.contains_key(spec) {
            problems.push(format!("std 模块未在 std/manifest.json 登记: {spec}"));
        }
    }
    for spec in by_spec.keys() {
        if spec.starts_with("std/") && !on_disk.contains(spec) {
            problems.push(format!("清单登记了不存在的 std 模块: {spec}"));
        }
    }
    // 2. 内建模块必须全部登记（MODULE_OBJECTS 是内建模块的单一事实源）。
    for (name, _) in mora::common::builtins::MODULE_OBJECTS {
        if !by_spec.contains_key(*name) {
            problems.push(format!("内建模块未在 std/manifest.json 登记: {name}"));
        }
    }
    // 3. 命名空间不得冲突（决策字段 → 拒绝）。
    let mut namespaces: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for lib in &libs {
        namespaces
            .entry(lib.namespace.as_str())
            .or_default()
            .push(lib.id.as_str());
    }
    for (ns, ids) in &namespaces {
        if ids.len() > 1 {
            problems.push(format!("命名空间冲突 {ns}: {}", ids.join(", ")));
        }
    }
    // 4. 决策字段违规一律拒绝。
    for lib in &libs {
        problems.extend(lib.rejected.iter().cloned());
    }
    // 5. 依赖范围：语法、目标存在、版本可解析（决策字段 → 拒绝）。
    let interfaces: BTreeMap<&str, &str> = libs
        .iter()
        .map(|l| (l.id.as_str(), l.interface.as_str()))
        .collect();
    for lib in &libs {
        for (dep, range) in &lib.deps {
            let Some(dep_interface) = interfaces.get(dep.as_str()) else {
                problems.push(format!("库 {} 的依赖目标不存在: {dep}", lib.id));
                continue;
            };
            let Some(parsed) = parse_range(range) else {
                problems.push(format!("库 {} 的依赖范围语法错: {dep} = {range}", lib.id));
                continue;
            };
            let Some(version) = parse_interface(dep_interface) else {
                problems.push(format!("依赖目标 {dep} 的接口版本无法解析"));
                continue;
            };
            if !range_satisfies(&parsed, version) {
                problems.push(format!(
                    "库 {} 的依赖 {dep} = {range} 无法解析到已发布版本 {dep_interface}",
                    lib.id
                ));
            }
        }
    }
    // 6. 官方库的依赖必须是清单登记的官方库（官方不依赖社区）。
    for spec in by_spec.keys() {
        for imported in imports_of(spec) {
            if !by_spec.contains_key(&imported) {
                problems.push(format!(
                    "官方库 {spec} 依赖未登记的模块 {imported}——官方库只依赖官方库"
                ));
            }
        }
    }
    // 7. 索引发布：全字段严格、缺一不可；降级只对本地安装开放。
    for lib in &libs {
        if !lib.publish {
            continue;
        }
        if !lib.missing.is_empty() {
            problems.push(format!(
                "库 {} 标记为发布到索引，但缺字段（{}）——索引发布全字段严格、缺一不可",
                lib.id,
                lib.missing.join(", ")
            ));
        }
        if !lib.degraded.is_empty() {
            problems.push(format!(
                "库 {} 标记为发布到索引，但处于降级状态（{}）——降级只对本地安装开放",
                lib.id,
                lib.degraded.join("; ")
            ));
        }
    }

    assert!(
        problems.is_empty(),
        "标准库分层门禁失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn base_libraries_never_import_specialized_or_adapted() {
    let (by_spec, _) = load_manifest();
    let mut problems = Vec::new();
    let mut advisories = Vec::new();
    for (spec, (kind, lib)) in &by_spec {
        if kind != "base" {
            continue;
        }
        for imported in imports_of(spec) {
            let Some((dep_kind, dep_lib)) = by_spec.get(&imported) else {
                problems.push(format!("基础库 {spec} 依赖未登记的模块 {imported}"));
                continue;
            };
            if dep_kind != "base" {
                // 官方库之间严格校验；官方之外只提示（kind 是社区侧自述）。
                match reverse_dependency_severity(true, true) {
                    Severity::Reject => problems.push(format!(
                        "基础库 {spec}（{lib}）不得依赖 {dep_kind} 库 {imported}（{dep_lib}）"
                    )),
                    Severity::Warn => advisories.push(format!(
                        "基础库 {spec}（{lib}）依赖 {dep_kind} 库 {imported}（{dep_lib}）"
                    )),
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "依赖方向门禁失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// 报告项（不阻断）：把降级与结构性张力显式打印，避免被默默忘掉。
#[test]
fn tier_coupling_report() {
    let (by_spec, libs) = load_manifest();
    let mut notes = Vec::new();
    for lib in &libs {
        for d in &lib.degraded {
            notes.push(format!(
                "[降级] {d}（警告后继续，需记入构建日志与 lockfile）"
            ));
        }
        if lib.modules.len() > 1 {
            notes.push(format!(
                "[分层报告] 库 {} 有多份实现（{}）——需在 note 里写明收敛计划",
                lib.id,
                lib.modules.join(", ")
            ));
        }
    }
    for (spec, (kind, lib)) in &by_spec {
        if kind != "specialized" {
            continue;
        }
        for imported in imports_of(spec) {
            if let Some((dep_kind, dep_lib)) = by_spec.get(&imported)
                && dep_kind == "adapted"
            {
                notes.push(format!(
                    "[分层报告] 特化库 {spec}（{lib}）直接依赖适配库 {imported}（{dep_lib}）——领域层被外部格式/协议绑死"
                ));
            }
        }
    }
    for note in &notes {
        println!("{note}");
    }
}

/// 政策本身的可判定性：严重度分级、反向依赖的官方/社区差别、范围语法。
#[test]
fn field_policy_is_enforced_as_specified() {
    // 决策字段 → 拒绝；提示字段 → 警告。
    for field in ["namespace", "interface", "deps", "bridge", "stability"] {
        assert_eq!(
            field_severity(field),
            Severity::Reject,
            "{field} 是管理器要靠它做决定的字段，应当拒绝"
        );
    }
    for field in ["kind", "platform", "license"] {
        assert_eq!(
            field_severity(field),
            Severity::Warn,
            "{field} 只用来显示，应当警告后继续"
        );
    }
    // kind 只是提示：官方↔官方严查，一侧在官方之外则只警告。
    assert_eq!(reverse_dependency_severity(true, true), Severity::Reject);
    assert_eq!(reverse_dependency_severity(true, false), Severity::Warn);
    assert_eq!(reverse_dependency_severity(false, true), Severity::Warn);
    assert_eq!(reverse_dependency_severity(false, false), Severity::Warn);
    // 依赖范围语法：合法 / 非法。
    assert!(parse_range(">=0.1 <0.2").is_some());
    assert!(parse_range("*").is_some());
    assert!(parse_range("0.1").is_none(), "缺比较符应判语法错");
    assert!(parse_range(">=x.y").is_none(), "版本不可解析应判语法错");
    assert!(parse_range("").is_none());
    // 接口版本解析。
    assert_eq!(parse_interface("0.1"), Some((0, 1)));
    assert_eq!(parse_interface("0"), None);
    assert_eq!(parse_interface("a.b"), None);
    // 范围满足性。
    let r = parse_range(">=0.1 <0.2").unwrap();
    assert!(range_satisfies(&r, (0, 1)));
    assert!(!range_satisfies(&r, (0, 2)));
}

/// ADR-freeze-pseudo-bootstrapping（AGENTS.md §0.8）：
/// 冻结一切「为去 Rust 化而重写底层库」的伪自举动作——禁止自依赖混装、禁止登记伪自举限期例外、
/// 禁止在清单与规范中重新写入「重写为纯 Mora / 纯 Mora 实现接管 / 只留 stage0」指令。
#[test]
fn pseudo_bootstrapping_rewrites_and_exceptions_are_frozen() {
    let (_, libs) = load_manifest();
    let mut violations = Vec::new();

    for lib in &libs {
        if lib.deps.contains_key(&lib.id) {
            violations.push(format!(
                "库 {} 存在自依赖（{} -> {}）：宿主内建与纯 Mora 高层封装必须按实际职责分库登记",
                lib.id, lib.id, lib.id
            ));
        }
        for (clause, reason, expires) in &lib.conformance_exceptions {
            violations.push(format!(
                "官方库 {} 存在未清零的符合性例外 {}: {}（到期 {}）",
                lib.id, clause, reason, expires
            ));
        }
    }

    let manifest_text = std::fs::read_to_string(manifest_dir().join("std").join("manifest.json"))
        .expect("读取 std/manifest.json");
    for forbidden in ["重写为纯 Mora", "纯 Mora 实现接管", "自举后", "只留 stage0"] {
        if manifest_text.contains(forbidden) {
            violations.push(format!(
                "std/manifest.json 包含已冻结的伪自举指令: {forbidden}"
            ));
        }
    }

    assert!(
        violations.is_empty(),
        "伪自举冻结门禁失败 {} 项：\n{}",
        violations.len(),
        violations.join("\n")
    );
}
