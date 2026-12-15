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
use mora::typeck::lint::any_density::{
    AnyCensus, AnyClassification, AnyDensityConfig, AnyLedger, AnyOccurrence,
};

fn repository_census() -> AnyCensus {
    AnyCensus::run(env!("CARGO_MANIFEST_DIR"), None).expect("repository census must scan")
}

fn assert_explicit_contract(census: &AnyCensus, path: &str, line: usize, snippet: &str) {
    let matching: Vec<&AnyOccurrence> = census
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.path == path && occurrence.line == line && occurrence.snippet == snippet
        })
        .collect();
    assert!(
        !matching.is_empty(),
        "missing census occurrence {path}:{line}"
    );
    assert!(
        matching.iter().all(
            |occurrence| occurrence.classification == Some(AnyClassification::ExplicitContract)
        ),
        "expected explicit contract at {path}:{line}: {matching:?}"
    );
}

fn empty_ledger() -> AnyLedger {
    AnyLedger::from_json(
        r#"{
            "schema_version": 2,
            "baseline": {
                "commit": "test",
                "occurrences": 0,
                "files": 0,
                "file_counts": {},
                "constructor_counts": {"type_any": 0, "any_tensor": 0, "device_any": 0}
            },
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
        HirStmtKind::Public {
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
    assert_eq!(census.baseline.occurrences, 354);
    assert_eq!(census.baseline.files, 46);
    assert_eq!(census.occurrences.len(), 228);
    assert_eq!(census.file_counts.len(), 43);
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
    assert_eq!(census.baseline.occurrences, 354);
    assert_eq!(census.baseline.files, 46);
    assert_eq!(census.baseline.file_counts.values().sum::<usize>(), 354);
    assert_eq!(census.baseline.file_counts.len(), 46);

    assert_eq!(census.occurrences.len(), 228);
    assert_eq!(census.file_counts.values().sum::<usize>(), 228);
    assert_eq!(census.file_counts.len(), 43);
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
    assert_eq!(
        counts
            .get(&AnyClassification::RuleGap)
            .copied()
            .unwrap_or(0),
        0,
        "ADR §6.3 & §13.1 #3 require zero rule_gap Any occurrences in src/"
    );
    assert_eq!(counts.values().sum::<usize>(), 228);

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
fn any_tensor_insertion_fails_closed_with_empty_ledger() {
    let directory = TempDir::new("r2_7_any_tensor_");
    write_source(
        directory.path(),
        "src/implicit_tensor.rs",
        "fn implicit_tensor() { let _ = Type::any_tensor(); }\n",
    );
    let error = AnyCensus::run(directory.path(), Some(&empty_ledger()))
        .expect_err("unclassified any_tensor insertion must fail");
    assert!(error.to_string().contains("unclassified"), "{error}");
    assert!(
        error.to_string().contains("src/implicit_tensor.rs:1"),
        "{error}"
    );
}

#[test]
fn device_any_cannot_borrow_a_type_any_ledger_entry() {
    let directory = TempDir::new("r2_7_device_any_");
    write_source(
        directory.path(),
        "src/device.rs",
        "fn device() { let _ = DeviceType::Any; }\n",
    );
    let ledger = AnyLedger::from_json(
        r#"{
            "schema_version": 2,
            "baseline": {
                "commit": "test",
                "occurrences": 0,
                "files": 0,
                "file_counts": {},
                "constructor_counts": {"type_any": 0, "any_tensor": 0, "device_any": 0}
            },
            "entries": [{
                "path": "src/device.rs",
                "constructor": "type_any",
                "snippet": "fn device() { let _ = DeviceType::Any; }",
                "line": 1,
                "count": 1,
                "classification": "explicit_contract",
                "reason": "Wrong constructor family must not review DeviceType::Any.",
                "baseline": false
            }]
        }"#,
    )
    .expect("constructor-aware ledger");
    let error = AnyCensus::run(directory.path(), Some(&ledger))
        .expect_err("DeviceType::Any must not reuse a Type::Any review");
    assert!(error.to_string().contains("unclassified"), "{error}");
    assert!(error.to_string().contains("src/device.rs:1"), "{error}");
}

#[test]
fn reviewed_constructor_families_are_counted_independently() {
    let directory = TempDir::new("r2_7_constructor_families_");
    write_source(
        directory.path(),
        "src/families.rs",
        "fn families() {\n    let _ = Type::Any;\n    let _ = Type::any_tensor();\n    let _ = DeviceType::Any;\n}\n",
    );
    let ledger = AnyLedger::from_json(
        r#"{
            "schema_version": 2,
            "baseline": {
                "commit": "test",
                "occurrences": 0,
                "files": 0,
                "file_counts": {},
                "constructor_counts": {"type_any": 0, "any_tensor": 0, "device_any": 0}
            },
            "entries": [
                {
                    "path": "src/families.rs",
                    "constructor": "type_any",
                    "snippet": "let _ = Type::Any;",
                    "line": 2,
                    "count": 1,
                    "classification": "explicit_contract",
                    "reason": "Synthetic explicit dynamic type.",
                    "baseline": false
                },
                {
                    "path": "src/families.rs",
                    "constructor": "any_tensor",
                    "snippet": "let _ = Type::any_tensor();",
                    "line": 3,
                    "count": 1,
                    "classification": "explicit_contract",
                    "reason": "Synthetic explicit dynamic tensor.",
                    "baseline": false
                },
                {
                    "path": "src/families.rs",
                    "constructor": "device_any",
                    "snippet": "let _ = DeviceType::Any;",
                    "line": 4,
                    "count": 1,
                    "classification": "explicit_contract",
                    "reason": "Synthetic explicit dynamic device.",
                    "baseline": false
                }
            ]
        }"#,
    )
    .expect("constructor-aware ledger");
    let census =
        AnyCensus::run(directory.path(), Some(&ledger)).expect("scan constructor families");
    assert_eq!(census.occurrences.len(), 3);
    assert_eq!(census.file_counts["src/families.rs"], 3);
    assert!(
        census.occurrences.iter().all(
            |occurrence| occurrence.classification == Some(AnyClassification::ExplicitContract)
        )
    );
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
            "schema_version": 2,
            "baseline": {
                "commit": "test",
                "occurrences": 0,
                "files": 0,
                "file_counts": {},
                "constructor_counts": {"type_any": 0, "any_tensor": 0, "device_any": 0}
            },
            "entries": [{
                "path": "src/explicit.rs",
                "constructor": "type_any",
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
            "schema_version": 2,
            "baseline": {
                "commit": "test",
                "occurrences": 0,
                "files": 0,
                "file_counts": {},
                "constructor_counts": {"type_any": 0, "any_tensor": 0, "device_any": 0}
            },
            "entries": [{
                "path": "src/stale.rs",
                "constructor": "type_any",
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
        "schema_version": 2,
        "baseline": {
            "commit": "test",
            "occurrences": 1,
            "files": 0,
            "file_counts": {},
            "constructor_counts": {"type_any": 1, "any_tensor": 0, "device_any": 0}
        },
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
    let mut results = mora::hir::results::TypeckResults::new();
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
fn builtin_dynamic_contracts_and_analogous_guards_are_explicit() {
    let census = repository_census();
    for (line, snippet) in [
        (88, "(\"left\".to_string(), Type::Any),"),
        (89, "(\"right\".to_string(), Type::Any),"),
        (
            99,
            "Signature::variadic(vec![(\"x\".to_string(), Type::Any)], Type::Nil),",
        ),
        (
            149,
            "Signature::new(vec![(\"x\".to_string(), Type::Any)], Type::String),",
        ),
        (
            176,
            "Signature::new(vec![(\"x\".to_string(), Type::Any)], Type::Bool),",
        ),
    ] {
        assert_explicit_contract(&census, "src/common/builtins/tables.rs", line, snippet);
    }

    for (path, line, snippet) in [
        (
            "src/typeck/builtin_methods/scalar.rs",
            70,
            "Type::Scalar(dtype) if dtype.is_float() => Type::Any,",
        ),
        (
            "src/typeck/methods/registry/methods.rs",
            1580,
            "Type::Scalar(dtype) if dtype.is_float() => Type::Any,",
        ),
        (
            "src/mir/control/lower/state.rs",
            1693,
            "Type::Any | Type::Unknown | Type::TypeVar(crate::common::types::TypeVarId::Meta(_)),",
        ),
        ("src/typeck/core/infer.rs", 364, "Type::Any"),
        ("src/typeck/core/infer.rs", 385, "return Ok(Type::Any);"),
        ("src/typeck/core/unpack.rs", 154, "Type::Any => {"),
        ("src/typeck/core/unpack.rs", 212, "DeviceType::Any => {"),
        (
            "src/typeck/core/call_generic.rs",
            789,
            "Some(Type::Any) => DeviceType::Any,",
        ),
        (
            "src/typeck/methods/registry/methods.rs",
            1599,
            "if matches!(ret, Type::Any) || matches!(ret, Type::Unknown) {",
        ),
        (
            "src/hir/type_syntax.rs",
            892,
            "\"_\" | \"any\" => DeviceType::Any,",
        ),
    ] {
        assert_explicit_contract(&census, path, line, snippet);
    }
}

#[test]
fn groups_g2_and_g3_have_zero_rule_gaps() {
    let census = repository_census();
    let forbidden_paths = [
        "src/hir/type_syntax.rs",
        "src/typeck/solver/mod.rs",
        "src/common/numeric_cast.rs",
        "src/lsp/providers/hir_tree.rs",
        "src/typeck/modules/hir.rs",
        "src/typeck/modules/mod.rs",
        "src/typeck/trait_methods/mod.rs",
    ];
    let remaining: Vec<_> = census
        .occurrences
        .iter()
        .filter(|occ| {
            occ.classification == Some(AnyClassification::RuleGap)
                && forbidden_paths.contains(&occ.path.as_str())
        })
        .collect();
    assert!(
        remaining.is_empty(),
        "G2/G3 rule gaps must be 0, remaining: {remaining:?}"
    );
}

#[test]
fn group_g4_tensor_container_and_concurrency_have_zero_rule_gaps() {
    let census = repository_census();
    let forbidden_paths = [
        "src/typeck/builtin_methods/tensor.rs",
        "src/typeck/builtin_methods/dict.rs",
        "src/typeck/builtin_methods/list.rs",
        "src/typeck/ext_methods/concurrency.rs",
        "src/typeck/tensor_rules/assoc.rs",
        "src/typeck/tensor_rules/container.rs",
        "src/typeck/tensor_rules/method.rs",
    ];
    let remaining: Vec<_> = census
        .occurrences
        .iter()
        .filter(|occ| {
            occ.classification == Some(AnyClassification::RuleGap)
                && forbidden_paths.contains(&occ.path.as_str())
        })
        .collect();
    assert!(
        remaining.is_empty(),
        "G4 rule gaps must be 0, remaining: {remaining:?}"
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
    assert!(
        defaults.is_empty(),
        "default density must be clean: {defaults:?}"
    );

    let tightened =
        AnyDensityConfig::from_json(r#"{"schema_version":1,"default_max":0,"module_limits":{}}"#)
            .expect("tightened config");
    let diagnostics = census.lint(&tightened);
    assert!(
        diagnostics.is_empty(),
        "zero rule_gap census must emit no density warnings: {diagnostics:?}"
    );
    assert_eq!(diagnostics, census.lint(&tightened));
}

#[test]
fn l3002_any_density_config_is_wired_through_pipeline_and_cli() {
    let dir = TempDir::new("p6_l3002_cli_");
    let config_json = r#"{"schema_version":1,"default_max":1,"module_limits":{}}"#;
    let cfg_path = dir.path().join("any_density.json");
    std::fs::write(&cfg_path, config_json).expect("write config");
    let source = "let a: any = 1\nlet b: any = 2\n";
    let src_path = dir.path().join("dense.mora");
    std::fs::write(&src_path, source).expect("write source");

    let config = mora::pipeline::AnyDensityConfig::from_json(config_json).expect("config");
    let options = mora::pipeline::CompileOptions {
        opt: mora::pipeline::OptLevel::None,
        any_density: config,
        module_path: Some("dense.mora".to_string()),
    };
    let (typed, _) = mora::pipeline::check_source_with_options(source, None, &options)
        .expect("dense module typechecks with a non-blocking L3002 warning");
    let pipeline_warning = typed
        .program()
        .diagnostics()
        .iter()
        .find(|diagnostic| diagnostic.code == "L3002")
        .unwrap_or_else(|| {
            panic!(
                "pipeline must surface L3002 on the typed program: {:?}",
                typed.program().diagnostics()
            )
        });
    assert_eq!(pipeline_warning.severity, Severity::Warning);

    let check = std::process::Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg("--any-density-config")
        .arg(&cfg_path)
        .arg("--check")
        .arg(&src_path)
        .output()
        .expect("run mora --check");
    assert!(
        check.status.success(),
        "L3002 warning must not fail exit code: {}\n{}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let check_stderr = String::from_utf8_lossy(&check.stderr);
    assert!(
        check_stderr.contains("L3002"),
        "expected L3002 diagnostic on --check stderr, got:\n{check_stderr}"
    );

    let run = std::process::Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg(format!("--any-density-config={}", cfg_path.display()))
        .arg(&src_path)
        .output()
        .expect("run mora direct file");
    assert!(
        run.status.success(),
        "direct run must succeed with a warning only: {}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let run_stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        run_stderr.contains("L3002"),
        "expected L3002 diagnostic on direct-run stderr, got:\n{run_stderr}"
    );

    let missing = std::process::Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg("--any-density-config")
        .arg(dir.path().join("missing.json"))
        .arg("--check")
        .arg(&src_path)
        .output()
        .expect("run mora with missing config");
    assert_eq!(
        missing.status.code(),
        Some(2),
        "missing density config must fail with exit code 2"
    );
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("mora:"),
        "missing density config must report a clean error"
    );

    // LSP analysis uses the default density policy and surfaces L3002 as a Warning.
    let lsp_source: String = (0..33).map(|i| format!("let v{i}: any = {i}\n")).collect();
    let cache = mora::lsp::analysis::CachedDocumentTree::open("dense.mora", lsp_source);
    let lsp_diagnostics = &cache
        .module("dense.mora")
        .expect("cached dense module")
        .tree
        .snapshot
        .diagnostics;
    let lsp_l3002 = lsp_diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.contains("L3002"))
        .unwrap_or_else(|| {
            panic!("expected L3002 warning in LSP AnalysisSnapshot: {lsp_diagnostics:?}")
        });
    assert_eq!(lsp_l3002.severity, 2, "L3002 must surface as LSP Warning");
}
