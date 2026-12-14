//! Contract guards for agent-context authority and documentation drift.

use std::path::Path;
use std::process::Command;

const AGENTS: &str = include_str!("../AGENTS.md");
const AUTHORITY_ADR: &str = include_str!("../docs/decisions/agent-context-authority.md");
const ARCHITECTURE: &str = include_str!("../docs/architecture-diagram.md");

fn git_head() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|text| text.trim().to_string())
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
    assert!(ARCHITECTURE.contains("MORABC02 v7"));
    assert!(ARCHITECTURE.contains("已知边界"));
    let stamp = ARCHITECTURE
        .lines()
        .find_map(|line| line.strip_prefix("> **Last verified commit**: `"))
        .and_then(|rest| rest.split('`').next())
        .unwrap_or_default();
    assert_eq!(
        stamp.len(),
        40,
        "architecture commit stamp must be a full SHA"
    );
    if let Some(head) = git_head() {
        assert_eq!(
            stamp, head,
            "architecture Last verified commit must match HEAD; update the stamp after verifying code"
        );
    }
    for stale in [
        "check_program_witnesses",
        "typeck::check_mir",
        "DualSpan",
        "目标标准 vs 当前过渡态",
        "Wave 3 — Stage 3A",
    ] {
        assert!(
            !ARCHITECTURE.contains(stale),
            "architecture diagram contains stale narrative: {stale}"
        );
    }
}

#[test]
fn authority_paths_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for relative in [
        "AGENTS.md",
        "docs/decisions/agent-context-authority.md",
        "docs/architecture-diagram.md",
        "tests/test_classification.json",
        "tests/test_classification.rs",
        "tests/doc_link_hygiene.rs",
    ] {
        assert!(root.join(relative).is_file(), "missing {relative}");
    }
}
