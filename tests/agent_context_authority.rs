//! Contract guards for agent-context authority and documentation drift.

use std::path::Path;
use std::process::Command;

const AGENTS: &str = include_str!("../AGENTS.md");
const AUTHORITY_ADR: &str = include_str!("../docs/decisions/agent-context-authority.md");
const FRONTEND_ADR: &str = include_str!("../docs/decisions/frontend-type-system-rewrite.md");
const MIGRATION_PLAN: &str = include_str!("../docs/frontend-type-system-rewrite-migration-plan.md");
const ARCHITECTURE: &str = include_str!("../docs/architecture-diagram.md");

const EXPECTED_ARCHITECTURE_WHITELIST_ROWS: [&str; 12] = [
    "| `app` | `app`、`common`、`error`、`lsp`、`pipeline`、`runtime` |",
    "| `common` | `common` |",
    "| `error` | `error`、`common` |",
    "| `syntax` | `syntax`、`common` |",
    "| `hir` | `hir`、`syntax`、`common` |",
    "| `macro` | `macro`、`hir`、`common` |",
    "| `typeck` | `typeck`、`hir`、`common` |",
    "| `mir` | `mir`、`common` |",
    "| `mir/lower` | `mir/lower`、`hir`、`common`、`mir` |",
    "| `lsp` | `lsp`、`syntax`、`hir`、`typeck`、`macro`、`common` |",
    "| `pipeline` | `pipeline`、`common`、`syntax`、`hir`、`macro`、`typeck`、`mir`、`mir/lower` |",
    "| `runtime` | `runtime`、`common`、`error`、`mir` |",
];

fn git_output(args: &[&str]) -> Option<std::process::Output> {
    Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
}

fn git_head() -> Option<String> {
    let output = git_output(&["rev-parse", "HEAD"])?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|text| text.trim().to_string())
}

fn extract_verified_commit_stamp(doc: &str) -> Result<&str, String> {
    let stamp = doc
        .lines()
        .find_map(|line| line.strip_prefix("> **Last verified commit**: `"))
        .and_then(|rest| rest.split('`').next())
        .ok_or_else(|| "missing `> **Last verified commit**: `<sha>`` stamp".to_string())?;
    if stamp.len() != 40
        || !stamp
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(format!(
            "architecture commit stamp must be a full 40-hex lowercase SHA, got {stamp:?}"
        ));
    }
    Ok(stamp)
}

fn verify_commit_is_ancestor_of_head(stamp: &str) -> Result<(), String> {
    let Some(head) = git_head() else {
        return Ok(());
    };
    let object_type = git_output(&["cat-file", "-t", stamp])
        .ok_or_else(|| format!("failed to run `git cat-file -t {stamp}`"))?;
    if !object_type.status.success()
        || String::from_utf8_lossy(&object_type.stdout).trim() != "commit"
    {
        return Err(format!(
            "architecture Last verified commit {stamp} does not name an existing Git commit"
        ));
    }
    let ancestor = git_output(&["merge-base", "--is-ancestor", stamp, "HEAD"])
        .ok_or_else(|| format!("failed to run `git merge-base --is-ancestor {stamp} HEAD`"))?;
    if !ancestor.status.success() {
        return Err(format!(
            "architecture Last verified commit {stamp} is not an ancestor of HEAD ({head})"
        ));
    }
    Ok(())
}

fn validate_architecture_commit_stamp(doc: &str) -> Result<String, String> {
    let stamp = extract_verified_commit_stamp(doc)?;
    verify_commit_is_ancestor_of_head(stamp)?;
    Ok(stamp.to_string())
}

#[test]
fn agents_md_contains_stable_policy_not_versioned_history() {
    for stale in [
        "ParserV3",
        "check_program_witnesses",
        "当前代码现状",
        "Wave 1",
        "Wave 2",
        "Phase P5",
        "Stage 3A",
        "v0.110.0 Wave",
        "rustc 1.100.0",
    ] {
        assert!(
            !AGENTS.contains(stale),
            "AGENTS.md must not carry versioned or current-state narrative: {stale}"
        );
    }
    assert!(AGENTS.contains("docs/decisions/agent-context-authority.md"));
    assert!(AGENTS.contains("docs/architecture-diagram.md"));
    assert!(AGENTS.contains("Known-defect"));
}

#[test]
fn authority_adr_is_accepted_and_defines_conflict_protocol() {
    assert!(AUTHORITY_ADR.contains("**Status**: Accepted"));
    assert!(AUTHORITY_ADR.contains("Normative"));
    assert!(AUTHORITY_ADR.contains("Descriptive"));
    assert!(AUTHORITY_ADR.contains("Historical"));
    assert!(AUTHORITY_ADR.contains("Known-defect"));
    assert!(AUTHORITY_ADR.contains("冲突处理协议"));
    assert!(AUTHORITY_ADR.contains("Characterization"));
}

#[test]
fn architecture_document_is_descriptive_and_commit_stamped() {
    assert!(ARCHITECTURE.contains("**Status**: Descriptive"));
    assert!(ARCHITECTURE.contains("**Last verified commit**:"));
    assert!(ARCHITECTURE.contains("pipeline::compile_source"));
    assert!(ARCHITECTURE.contains("运行期不读取源码"));
    assert!(ARCHITECTURE.contains("MORABC02 v8"));
    assert!(ARCHITECTURE.contains("已知边界"));

    validate_architecture_commit_stamp(ARCHITECTURE)
        .expect("architecture Last verified commit must be a valid 40-hex ancestor of HEAD");

    let actual_whitelist_rows: Vec<&str> = ARCHITECTURE
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    assert_eq!(
        actual_whitelist_rows,
        EXPECTED_ARCHITECTURE_WHITELIST_ROWS.to_vec(),
        "architecture dependency whitelist table must match the enforced ADR §3.1 whitelist"
    );
    assert!(
        !ARCHITECTURE.contains("TYPECK --> VM"),
        "architecture top-level diagram must not draw forbidden TYPECK --> VM edge"
    );

    for stale in [
        "check_program_witnesses",
        "typeck::check_mir",
        "DualSpan",
        "目标标准 vs 当前过渡态",
        "Wave 3 — Stage 3A",
        "本工作树修复",
    ] {
        assert!(
            !ARCHITECTURE.contains(stale),
            "architecture diagram contains stale narrative: {stale}"
        );
    }
}

#[test]
fn architecture_stamp_guard_rejects_missing_malformed_and_unreachable_commits() {
    assert!(
        validate_architecture_commit_stamp("> **Status**: Descriptive\n").is_err(),
        "missing commit stamp must fail"
    );
    assert!(
        validate_architecture_commit_stamp("> **Last verified commit**: `df7569d`\n").is_err(),
        "short commit stamp must fail"
    );
    assert!(
        validate_architecture_commit_stamp(
            "> **Last verified commit**: `zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz`\n"
        )
        .is_err(),
        "non-hex commit stamp must fail"
    );
    assert!(
        validate_architecture_commit_stamp(
            "> **Last verified commit**: `DF7569D4E69C4BF444E65461E5A08285B452A9BA`\n"
        )
        .is_err(),
        "uppercase non-canonical commit stamp must fail"
    );
    if git_head().is_some() {
        assert!(
            validate_architecture_commit_stamp(
                "> **Last verified commit**: `0000000000000000000000000000000000000000`\n"
            )
            .is_err(),
            "non-existent commit stamp must fail"
        );
    }
}

#[test]
fn frontend_rewrite_adr_and_migration_plan_preserve_authority_separation() {
    assert!(FRONTEND_ADR.contains("**Status**: Accepted"));
    assert!(FRONTEND_ADR.contains("ADR-frontend-type-system-rewrite"));
    assert!(FRONTEND_ADR.contains("Normative"));
    assert!(MIGRATION_PLAN.contains("**Status**: Descriptive"));
    assert!(MIGRATION_PLAN.contains("非契约"));
    assert!(MIGRATION_PLAN.contains("decisions/frontend-type-system-rewrite.md"));
}

#[test]
fn authority_paths_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for relative in [
        "AGENTS.md",
        "docs/decisions/agent-context-authority.md",
        "docs/decisions/frontend-type-system-rewrite.md",
        "docs/frontend-type-system-rewrite-migration-plan.md",
        "docs/architecture-diagram.md",
        "tests/test_classification.json",
        "tests/test_classification.rs",
        "tests/doc_link_hygiene.rs",
    ] {
        assert!(root.join(relative).is_file(), "missing {relative}");
    }
}

#[test]
fn migration_plan_a1_to_a12_deliverable_files_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let section = MIGRATION_PLAN
        .split("### 4.1 ")
        .nth(1)
        .and_then(|rest| rest.split("### 4.2 ").next())
        .expect("migration plan §4.1 A1-A12 table");

    let mut checked = 0usize;
    let mut missing = Vec::new();
    for line in section.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("| A") {
            continue;
        }
        let columns: Vec<&str> = trimmed.split('|').collect();
        let entry_cell = columns
            .get(3)
            .unwrap_or_else(|| panic!("malformed A1-A12 row: {line}"));
        let base_cell = entry_cell.split("（注：").next().unwrap_or(entry_cell);
        for (index, segment) in base_cell.split('`').enumerate() {
            if index % 2 == 1 && segment.starts_with("tests/") && !segment.contains('*') {
                checked += 1;
                if !root.join(segment).is_file() {
                    missing.push(segment.to_string());
                }
            }
        }
    }

    assert!(
        checked >= 15,
        "expected §4.1 deliverable scan to inspect at least 15 test files, checked {checked}"
    );
    assert!(
        missing.is_empty(),
        "migration plan §4.1 cites missing test deliverable files: {missing:?}"
    );
}
