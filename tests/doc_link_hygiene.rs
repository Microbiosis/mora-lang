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
const MIGRATION_PLAN: &str = include_str!("../docs/frontend-type-system-rewrite-migration-plan.md");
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

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn collect_markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read docs directory") {
        let path = entry.expect("read docs entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "archive") {
                continue;
            }
            collect_markdown(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

fn markdown_targets(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut targets = Vec::new();
    let mut cursor = 0usize;
    while cursor + 1 < bytes.len() {
        if &bytes[cursor..cursor + 2] != b"](" {
            cursor += 1;
            continue;
        }
        let start = cursor + 2;
        let mut end = start;
        let mut depth = 1usize;
        while end < bytes.len() && depth > 0 {
            match bytes[end] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            if depth > 0 {
                end += 1;
            }
        }
        if depth != 0 {
            break;
        }
        let raw = text[start..end].trim();
        let target = raw.split_whitespace().next().unwrap_or_default();
        targets.push(target.trim_matches('<').trim_matches('>').to_string());
        cursor = end + 1;
    }
    targets
}

fn is_local_src_link(target: &str) -> bool {
    if target.starts_with('#')
        || target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("mailto:")
        || target.starts_with("file:///")
    {
        return false;
    }
    let path = target.split('#').next().unwrap_or(target);
    path == "src" || path.starts_with("src/") || path.contains("/src/")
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
        .split("## 8. 旧栈与动态代码删除清单")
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
        "| `app` | `src/lib.rs`、`src/main.rs`、`src/cli/**`、`src/bin/**` | `app`、`common`、`error`、`lsp`、`pipeline`、`runtime` |",
        "| `common` | `src/common/**` | `common` |",
        "| `error` | `src/error.rs` | `error`、`common` |",
        "| `syntax` | `src/syntax/**` | `syntax`、`common` |",
        "| `hir` | `src/hir/**` | `hir`、`syntax`、`common` |",
        "| `macro` | `src/macro/**` | `macro`、`hir`、`common` |",
        "| `typeck` | `src/typeck/**` | `typeck`、`hir`、`common` |",
        "| `mir` | `src/mir/**`（排除 `src/mir/control/lower/**`） | `mir`、`common` |",
        "| `mir/lower` | `src/mir/control/lower/**` | `mir/lower`、`hir`、`common`、`mir` |",
        "| `lsp` | `src/lsp/**` | `lsp`、`syntax`、`hir`、`typeck`、`macro`、`common` |",
        "| `pipeline` | `src/pipeline.rs`、`src/pipeline/**` | `pipeline`、`common`、`syntax`、`hir`、`macro`、`typeck`、`mir`、`mir/lower` |",
        "| `runtime` | `src/runtime/**` | `runtime`、`common`、`error`、`mir` |",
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

    assert!(SPEC.contains("生产 v2 前端将它们按普通标识符处理"));
    assert!(CONTRACT.contains("生产只使用 v2 无损解析器"));
    assert!(!SPEC.contains("R5-2 切换前仅接受"));
    assert!(!CONTRACT.contains("v2 拒绝行为待切换"));

    for (label, text) in [
        ("docs/mora-spec.md", SPEC),
        ("docs/core-kernel-contract.md", CONTRACT),
    ] {
        for spelling in ["task", "import", "then", "end", "do"] {
            assert!(
                text.contains(&format!("`{spelling}`")),
                "{label} must list removed spelling {spelling}"
            );
        }
        assert!(
            text.contains("普通标识符"),
            "{label} must classify removed spellings as identifiers"
        );
        assert!(
            !text.contains("接受这些过渡形式"),
            "{label} must not claim legacy forms are accepted"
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
        (
            "docs/frontend-type-system-rewrite-migration-plan.md",
            MIGRATION_PLAN,
        ),
        ("docs/decisions/macro-expansion-phase.md", MACRO_ADR),
        ("docs/decisions/strong-typing-policy.md", STRONG_TYPING_ADR),
    ] {
        assert_local_links_exist(relative, text);
    }
}

#[test]
fn active_docs_source_links_exist() {
    let root = root();
    let docs = root.join("docs");
    let mut files = Vec::new();
    collect_markdown(&docs, &mut files);
    files.sort();

    let mut checked = 0usize;
    let mut missing = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("read markdown");
        for target in markdown_targets(&text) {
            if !is_local_src_link(&target) {
                continue;
            }
            checked += 1;
            let resolved = file
                .parent()
                .unwrap_or(&root)
                .join(target.split('#').next().unwrap_or(&target));
            if !resolved.exists() {
                missing.push(format!(
                    "{} -> {}",
                    file.strip_prefix(&root).unwrap_or(&file).display(),
                    target
                ));
            }
        }
    }

    assert!(checked > 0, "doc link hygiene checked no source links");
    assert!(
        missing.is_empty(),
        "active docs contain missing source links:\n{}",
        missing.join("\n")
    );
    eprintln!("doc link hygiene: {checked} source links checked");
}
