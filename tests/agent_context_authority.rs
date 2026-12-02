//! Contract guards for agent-context authority and documentation drift.

use std::path::Path;

const AGENTS: &str = include_str!("../AGENTS.md");
const AUTHORITY_ADR: &str = include_str!("../docs/decisions/agent-context-authority.md");
const ARCHITECTURE: &str = include_str!("../docs/architecture-diagram.md");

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
    assert!(ARCHITECTURE.contains("已知边界"));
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
    ] {
        assert!(root.join(relative).is_file(), "missing {relative}");
    }
}
