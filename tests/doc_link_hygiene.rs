//! Contract guards for normative documentation links and removed runtime features.

use std::path::{Path, PathBuf};

const SPEC: &str = include_str!("../docs/mora-spec.md");
const CONTRACT: &str = include_str!("../docs/core-kernel-contract.md");
const INFLUENCES: &str = include_str!("../docs/influences.md");
const STD_LIBRARY: &str = include_str!("../docs/std-library-spec.md");
const README: &str = include_str!("../README.md");
const ARCHITECTURE: &str = include_str!("../docs/architecture-diagram.md");
const DOCS_INDEX: &str = include_str!("../docs/README.md");
const FRONTEND_ADR: &str = include_str!("../docs/decisions/frontend-type-system-rewrite.md");
const MACRO_ADR: &str = include_str!("../docs/decisions/macro-expansion-phase.md");
const STRONG_TYPING_ADR: &str = include_str!("../docs/decisions/strong-typing-policy.md");

fn assert_no_removed_runtime_features(label: &str, text: &str) {
    for stale in [
        "mora --repl",
        "REPL 驱动开发",
        "src/cli/repl.rs",
        "Value::Code",
        "SourceCompiler",
        "compile_repl_chunk",
        "compile_eval_source",
        "preserve_globals_at_exit",
        "macroexpand",
        "eval(",
        "quote(",
        "read(\"",
    ] {
        assert!(
            !text.contains(stale),
            "{label} still advertises removed runtime feature {stale:?}"
        );
    }
}

fn assert_local_links_exist(relative: &str, text: &str) {
    let source = Path::new(relative);
    let parent = source.parent().expect("document parent");
    let mut remaining = text;
    while let Some(start) = remaining.find("](") {
        let after = &remaining[start + 2..];
        let end = after
            .find(')')
            .unwrap_or_else(|| panic!("unterminated markdown link in {relative}: {after}"));
        let mut target = after[..end].trim();
        if let Some(stripped) = target.strip_prefix('<') {
            target = stripped.strip_suffix('>').unwrap_or(target);
        }
        let target = target.split_whitespace().next().unwrap_or_default();
        if !target.is_empty()
            && !target.starts_with("http://")
            && !target.starts_with("https://")
            && !target.starts_with("mailto:")
            && !target.starts_with('#')
        {
            let path = target.split('#').next().unwrap_or(target);
            let resolved = normalize_path(parent.join(path));
            assert!(
                resolved.is_file() || resolved.is_dir(),
                "{relative} links to missing local path {path} (resolved {})",
                resolved.display()
            );
        }
        remaining = &after[end + 1..];
    }
}

fn normalize_path(path: PathBuf) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

#[test]
fn docs_do_not_advertise_removed_runtime_features() {
    for (label, text) in [
        ("docs/mora-spec.md", SPEC),
        ("docs/influences.md", INFLUENCES),
        ("README.md", README),
        ("docs/architecture-diagram.md", ARCHITECTURE),
    ] {
        assert_no_removed_runtime_features(label, text);
    }

    let current_contract = CONTRACT
        .split("## 8. 本阶段立即删除清单")
        .next()
        .expect("contract deletion-list boundary");
    for stale in [
        "SourceCompiler",
        "compile_repl_chunk",
        "compile_eval_source",
        "未预编译模块依赖路径",
        "运行期强制 typeck",
    ] {
        assert!(
            !current_contract.contains(stale),
            "current core contract still advertises {stale:?}"
        );
    }

    for stale in [
        "import \"",
        "export ",
        "task main",
        "Value::Code",
        "mora --repl",
    ] {
        assert!(
            !STD_LIBRARY.contains(stale),
            "docs/std-library-spec.md still uses removed contract syntax {stale:?}"
        );
    }

    for required in [
        "ModuleGraph",
        "TypeckResults",
        "MORABC02",
        "v7",
        "Diagnostic",
    ] {
        assert!(
            SPEC.contains(required) && CONTRACT.contains(required),
            "normative docs must describe {required}"
        );
    }
    assert!(SPEC.contains("EffectRow"));
    assert!(SPEC.contains("fn f(x: T) -> U io"));
    assert!(SPEC.contains("pub fn"));
    assert!(SPEC.contains("mod \""));
    assert!(SPEC.contains("let mut"));

    let dependency_target = CONTRACT
        .split("## 4. 依赖方向 DAG")
        .nth(1)
        .and_then(|section| section.split("## 5.").next())
        .expect("R5 dependency target section");
    let expected_dependency_rows = [
        "| `common` | 纯数据与中立契约，不依赖 `error`、`typeck`、`value`、`runtime` |",
        "| `syntax` | 只依赖 `common` |",
        "| `hir` | 依赖 `syntax`、`common` |",
        "| `macro` | 依赖 `hir`、`common` |",
        "| `typeck` | 依赖 `hir`、`common`，不依赖 `value`、`runtime` |",
        "| `mir/lower` | 依赖 `hir`、`common`、`mir`，不依赖 `typeck` 求解器 crate |",
        "| `lsp` | 依赖 `syntax`、`hir`、`typeck` 的只读分析 API，不依赖 `runtime`、`value` |",
        "| `pipeline` | 唯一编排入口 |",
        "| `runtime` | 只消费 `ControlProgram` |",
    ];
    let actual_dependency_rows: Vec<&str> = dependency_target
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    assert_eq!(
        actual_dependency_rows,
        expected_dependency_rows.to_vec(),
        "R5 dependency target must match the Accepted ADR exactly"
    );

    assert!(SPEC.contains("生产管线当前仍使用无损解析器"));
    assert!(SPEC.contains("生产现状（非 v2 契约）"));
    assert!(CONTRACT.contains("v2 拒绝行为待切换"));
    assert!(!SPEC.contains("生产 v2 前端拒绝"));

    let transitional_forms =
        "R5-2 切换前仅接受 `then` 分支、无花括号 `end` 块和 `do … end` 块这些历史形态";
    let removed_declarations =
        "`task` 与 `import` 按普通标识符处理，不接受具名 `task` 声明或 `import` 声明";
    for (label, text) in [
        ("docs/mora-spec.md", SPEC),
        ("docs/core-kernel-contract.md", CONTRACT),
    ] {
        assert!(
            text.contains(transitional_forms),
            "{label} must limit transitional parser acceptance to then/end/do forms"
        );
        assert!(
            text.contains(removed_declarations),
            "{label} must classify task/import as identifiers and reject their declarations"
        );
        assert!(
            !text.contains("接受这些过渡形式"),
            "{label} must not claim task/import are accepted transitional forms"
        );
    }

    assert!(SPEC.contains("// 管道链"));
    assert!(!SPEC.contains("-- 管道链"));
    assert!(!INFLUENCES.contains("match expr with"));
    assert!(STRONG_TYPING_ADR.contains("`mod \"bad_mod\"`"));
    assert!(!STRONG_TYPING_ADR.contains("`import \"bad_mod\"`"));

    assert!(MACRO_ADR.contains("Superseded by `ADR-frontend-type-system-rewrite`"));
    assert!(STRONG_TYPING_ADR.contains("ADR-frontend-type-system-rewrite"));
    assert!(STRONG_TYPING_ADR.contains("dict<K,V>"));
    assert!(DOCS_INDEX.contains("decisions/frontend-type-system-rewrite.md"));
    assert!(DOCS_INDEX.contains("frontend-type-system-rewrite-migration-plan.md"));
    assert!(DOCS_INDEX.contains("decisions/library-declaration-only.md"));
    assert!(DOCS_INDEX.contains("defect-remediation-plan.md"));
    assert!(FRONTEND_ADR.contains("**Status**: Accepted"));
    assert!(FRONTEND_ADR.contains("- [x] `docs/core-kernel-contract.md`"));
    assert!(FRONTEND_ADR.contains("- [x] `docs/architecture-diagram.md`"));

    for (relative, text) in [
        ("README.md", README),
        ("docs/README.md", DOCS_INDEX),
        ("docs/mora-spec.md", SPEC),
        ("docs/core-kernel-contract.md", CONTRACT),
        ("docs/influences.md", INFLUENCES),
        ("docs/std-library-spec.md", STD_LIBRARY),
        ("docs/architecture-diagram.md", ARCHITECTURE),
        (
            "docs/decisions/frontend-type-system-rewrite.md",
            FRONTEND_ADR,
        ),
        ("docs/decisions/macro-expansion-phase.md", MACRO_ADR),
        ("docs/decisions/strong-typing-policy.md", STRONG_TYPING_ADR),
    ] {
        assert_local_links_exist(relative, text);
    }
}
