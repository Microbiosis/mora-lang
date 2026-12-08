//! R2-7 contract: auditable dynamic-type census, density lint, and recovery boundaries.

use std::collections::BTreeMap;

use mora::common::Span;
use mora::common::diagnostic::{Diagnostic, Severity};
use mora::common::types::{Type, TypeHint};
use mora::hir::typed::AnalysisSnapshot;
use mora::hir::{
    HirExpr, HirExprKind, HirProgram, HirSpan, HirStmt, HirStmtKind, MacroScopeSet, NodeIdGen,
    expression_nodes, parse_hir,
};
use mora::test_support::TempDir;
use mora::typeck::elaborate::elaborate;
use mora::typeck::lint::any_density::{AnyCensus, AnyClassification, AnyDensityConfig, AnyLedger};

fn repository_census() -> AnyCensus {
    AnyCensus::run(env!("CARGO_MANIFEST_DIR"), None).expect("repository census must scan")
}

fn empty_ledger() -> AnyLedger {
    AnyLedger::from_json(
        r#"{
            "schema_version": 1,
            "baseline": {"commit": "test", "occurrences": 0, "files": 0, "file_counts": {}},
            "entries": []
        }"#,
    )
    .expect("empty test ledger")
}

fn write_source(root: &std::path::Path, relative: &str, source: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("source parent")).expect("create source parent");
    std::fs::write(path, source).expect("write source fixture");
}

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

fn exported_fn(return_type: Option<TypeHint>, body: HirStmt) -> HirProgram {
    let mut ids = NodeIdGen::new();
    let span = HirSpan::new(Span::new(0, 0));
    let function = HirStmt::new(
        ids.alloc(),
        span,
        MacroScopeSet::empty(),
        HirStmtKind::FnDef {
            name: "f".to_string(),
            type_params: Vec::new(),
            param_kinds: Vec::new(),
            params: Vec::new(),
            return_type,
            effect_annotation: None,
            body: Box::new(body),
        },
    );
    let export = HirStmt::new(
        ids.alloc(),
        span,
        MacroScopeSet::empty(),
        HirStmtKind::Export {
            names: vec!["f".to_string()],
            decl: Box::new(function),
        },
    );
    HirProgram::new(vec![export])
}

fn expression_body(name: &str) -> HirStmt {
    let mut ids = NodeIdGen::new();
    let span = HirSpan::new(Span::new(0, 0));
    let expression = HirExpr::new(
        ids.alloc(),
        span,
        MacroScopeSet::empty(),
        HirExprKind::Variable(name.to_string()),
    );
    HirStmt::new(
        ids.alloc(),
        span,
        MacroScopeSet::empty(),
        HirStmtKind::Block(vec![HirStmt::new(
            ids.alloc(),
            span,
            MacroScopeSet::empty(),
            HirStmtKind::Expr(expression),
        )]),
    )
}

#[test]
fn any_census_is_complete_and_density_lint_is_configurable() {
    let census = repository_census();
    assert_eq!(census.baseline.occurrences, 301);
    assert_eq!(census.baseline.files, 46);
    assert_eq!(census.occurrences.len(), 319);
    assert_eq!(census.file_counts.len(), 52);
    assert!(
        census
            .occurrences
            .iter()
            .all(|occurrence| occurrence.classification.is_some())
    );

    let default = AnyDensityConfig::default();
    let diagnostics = default.lint("std/example.mora", 33);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "L3002");
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert!(diagnostics[0].message.contains("std/example.mora"));

    let custom = AnyDensityConfig::from_json(
        r#"{"schema_version":1,"default_max":64,"module_limits":{"std/example.mora":2}}"#,
    )
    .expect("custom density config");
    assert!(custom.lint("std/example.mora", 2).is_empty());
    assert_eq!(custom.lint("std/example.mora", 3).len(), 1);
}

#[test]
fn baseline_count_and_file_count_are_recorded_correctly() {
    let census = repository_census();
    assert_eq!(
        census.baseline.commit,
        "31f481402081e9bfb46c610f456c04255259ebce"
    );
    assert_eq!(census.baseline.occurrences, 301);
    assert_eq!(census.baseline.files, 46);
    assert_eq!(census.baseline.file_counts.values().sum::<usize>(), 301);
    assert_eq!(census.baseline.file_counts.len(), 46);

    assert_eq!(census.occurrences.len(), 319);
    assert_eq!(census.file_counts.values().sum::<usize>(), 319);
    assert_eq!(census.file_counts.len(), 52);
}

#[test]
fn every_occurrence_is_classified_and_unclassified_drift_fails() {
    let census = repository_census();
    let mut counts = BTreeMap::new();
    for occurrence in &census.occurrences {
        let classification = occurrence
            .classification
            .expect("every repository occurrence must have a reviewed classification");
        *counts.entry(classification).or_insert(0usize) += 1;
    }
    assert!(counts[&AnyClassification::ExplicitContract] > 0);
    assert!(counts[&AnyClassification::RuleGap] > 0);
    assert_eq!(counts.values().sum::<usize>(), 319);

    let directory = TempDir::new("r2_7_unclassified_");
    write_source(
        directory.path(),
        "src/drift.rs",
        "fn drift() { let _ = Type::Any; }\n",
    );
    let error = AnyCensus::run(directory.path(), Some(&empty_ledger()))
        .expect_err("unclassified drift must fail");
    assert!(error.to_string().contains("src/drift.rs:1"), "{error}");
}

#[test]
fn new_implicit_any_insertion_fails_the_audit() {
    let directory = TempDir::new("r2_7_implicit_any_");
    write_source(
        directory.path(),
        "src/implicit.rs",
        "fn implicit() { let _ = Type::Any; }\n",
    );
    let error = AnyCensus::run(directory.path(), Some(&empty_ledger()))
        .expect_err("new implicit insertion must fail");
    assert!(error.to_string().contains("unclassified"), "{error}");
    assert!(error.to_string().contains("src/implicit.rs:1"), "{error}");
}

#[test]
fn explicit_contract_entries_remain_allowed() {
    let directory = TempDir::new("r2_7_explicit_any_");
    write_source(
        directory.path(),
        "src/explicit.rs",
        "fn explicit() { let _ = Type::Any; }\n",
    );
    let ledger = AnyLedger::from_json(
        r#"{
            "schema_version": 1,
            "baseline": {"commit": "test", "occurrences": 0, "files": 0, "file_counts": {}},
            "entries": [{
                "path": "src/explicit.rs",
                "snippet": "fn explicit() { let _ = Type::Any; }",
                "line": 1,
                "count": 1,
                "classification": "explicit_contract",
                "reason": "Synthetic explicit dynamic contract.",
                "baseline": false
            }]
        }"#,
    )
    .expect("explicit ledger");
    let census = AnyCensus::run(directory.path(), Some(&ledger)).expect("scan explicit source");
    assert_eq!(
        census.occurrences[0].classification,
        Some(AnyClassification::ExplicitContract)
    );
}

#[test]
fn stale_reviewed_ledger_group_fails_the_audit() {
    let directory = TempDir::new("r2_7_stale_ledger_");
    write_source(
        directory.path(),
        "src/stale.rs",
        "fn stale() { let _ = (Type::Any, Type::Any); }\n",
    );
    let ledger = AnyLedger::from_json(
        r#"{
            "schema_version": 1,
            "baseline": {"commit": "test", "occurrences": 0, "files": 0, "file_counts": {}},
            "entries": [{
                "path": "src/stale.rs",
                "snippet": "fn stale() { let _ = (Type::Any, Type::Any); }",
                "line": 1,
                "count": 1,
                "classification": "rule_gap",
                "reason": "Synthetic stale reviewed group.",
                "baseline": false
            }]
        }"#,
    )
    .expect("stale ledger");
    let error = AnyCensus::run(directory.path(), Some(&ledger))
        .expect_err("stale reviewed group must fail");
    assert!(
        error.to_string().contains("stale any ledger group"),
        "{error}"
    );
    assert!(error.to_string().contains("src/stale.rs:1"), "{error}");
}

#[test]
fn ledger_and_density_configuration_reject_invalid_baselines_and_paths() {
    let invalid_ledger = r#"{
        "schema_version": 1,
        "baseline": {"commit": "test", "occurrences": 1, "files": 0, "file_counts": {}},
        "entries": []
    }"#;
    assert!(AnyLedger::from_json(invalid_ledger).is_err());

    let invalid_config = r#"{
        "schema_version": 1,
        "default_max": 32,
        "module_limits": {"../escape.rs": 1}
    }"#;
    assert!(AnyDensityConfig::from_json(invalid_config).is_err());
}

#[test]
fn unknown_error_public_signatures_are_rejected() {
    for recovery in [Type::Unknown, Type::List(Box::new(Type::Error))] {
        let program = exported_fn(Some(TypeHint(recovery)), expression_body("print"));
        let errors = elaborate(program, None).expect_err("public recovery signature must fail");
        assert!(
            errors.iter().any(|error| {
                error.message.contains("public signature")
                    && error.message.contains("recovery type")
            }),
            "expected public-signature recovery diagnostic, got {errors:?}"
        );
    }

    let inferred = exported_fn(None, expression_body("print"));
    let errors = elaborate(inferred, None).expect_err("inferred public unknown must fail");
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("public signature")),
        "expected inferred public-signature diagnostic, got {errors:?}"
    );
}

#[test]
fn explicit_any_public_signatures_remain_allowed() {
    let program = exported_fn(Some(TypeHint(Type::Any)), expression_body("print"));
    elaborate(program, None).expect("explicit dynamic public contract must remain allowed");
}

#[test]
fn lsp_snapshots_do_not_expose_unknown_error() {
    let mut ids = NodeIdGen::new();
    let program =
        parse_hir("let a = 1\nlet b = 2\nlet c = 3\n", &mut ids).expect("parse snapshot fixture");
    let nodes = expression_nodes(&program);
    assert_eq!(nodes.len(), 3);
    let mut results = mora::hir::TypeckResults::new();
    results.insert_expr_type(nodes[0].0, Type::Unknown);
    results.insert_expr_type(nodes[1].0, Type::List(Box::new(Type::Error)));
    results.insert_expr_type(nodes[2].0, Type::Int);

    let snapshot = AnalysisSnapshot::from_results(&program, &results);
    assert_eq!(snapshot.entries().len(), 1);
    assert_eq!(snapshot.entries()[0].ty, Type::Int);
    assert!(
        snapshot
            .entries()
            .iter()
            .all(|entry| !has_recovery_type(&entry.ty))
    );
}

#[test]
fn default_and_custom_density_limits_emit_l3002_deterministically() {
    let default = AnyDensityConfig::default();
    let first = default.lint("src/example.rs", 33);
    let second = default.lint("src/example.rs", 33);
    assert_eq!(first, second);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].code, "L3002");
    assert!(first[0].message.contains("limit 32"));

    let custom = AnyDensityConfig::from_json(
        r#"{"schema_version":1,"default_max":8,"module_limits":{"src/example.rs":3}}"#,
    )
    .expect("custom config");
    let diagnostics = custom.lint("src/example.rs", 4);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "L3002");
    assert!(diagnostics[0].message.contains("limit 3"));
    assert!(custom.lint("src/other.rs", 8).is_empty());
    assert_eq!(custom.lint("src/other.rs", 9).len(), 1);

    let census = repository_census();
    let defaults: Vec<Diagnostic> = census.lint(&default);
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].code, "L3002");
    assert!(
        defaults[0]
            .message
            .contains("src/typeck/methods/registry/tables.rs")
    );
    assert_eq!(defaults, census.lint(&default));

    let raised = AnyDensityConfig::from_json(
        r#"{"schema_version":1,"default_max":32,"module_limits":{"src/typeck/methods/registry/tables.rs":34}}"#,
    )
    .expect("raised config");
    assert!(census.lint(&raised).is_empty());
}
