//! Contract tests for library-module HIR top-level rules and graph enforcement.

use mora::common::diagnostic::{Diagnostic, Severity};
use mora::hir::{HirProgram, NodeIdGen, parse_hir};
use mora::mir::control::OptLevel;
use mora::pipeline::{PipelineError, check_source, compile_source_with_diagnostics};
use mora::test_support::TestModuleSyntaxProjection;
use mora::typeck::modules::VirtualModules;
use mora::typeck::modules::graph::{ModuleGraph, ModuleGraphError};
use mora::typeck::modules::library_rules::validate_library_module;

mod common;
use common::stdlib::{manifest_dir, std_library_files};

fn parse(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("fixture must parse: {errors:?}"))
}

fn validate(source: &str) -> Vec<Diagnostic> {
    let program = parse(source);
    let source_id = program
        .stmts
        .first()
        .map(|stmt| stmt.span.source_span.source_id());
    let diagnostics = validate_library_module(&program);
    if let Some(source_id) = source_id {
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.span.source_id() == source_id),
            "diagnostics must retain the HIR source identity: {diagnostics:?}"
        );
    }
    diagnostics
}

fn only_diagnostic(source: &str) -> Diagnostic {
    let mut diagnostics = validate(source);
    assert_eq!(
        diagnostics.len(),
        1,
        "expected one diagnostic for {source:?}: {diagnostics:?}"
    );
    diagnostics.remove(0)
}

fn assert_rule(diagnostic: &Diagnostic, code: &str, clause: &str, source: &str, needle: &str) {
    assert_eq!(diagnostic.code, code);
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(diagnostic.message.contains(clause), "{diagnostic:?}");
    assert!(
        diagnostic.notes.iter().any(|note| note.contains(clause)),
        "{diagnostic:?}"
    );
    let expected_start = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle:?} in {source:?}"));
    assert_eq!(diagnostic.span.start(), expected_start);
    assert_eq!(diagnostic.span.end(), expected_start);
    assert!(
        diagnostic
            .labels
            .iter()
            .any(|label| label.primary && label.span == diagnostic.span)
    );
}

#[test]
fn library_modules_allow_private_declarations_but_not_top_level_bindings() {
    for source in [
        "fn hidden() -> int {\n  return 1\n}",
        "struct Hidden {\n  value: int\n}",
        "enum Hidden {\n  A\n}",
        "trait Hidden {\n  fn run(self) -> int\n}",
        "impl Hidden {\n  fn value(self) -> int {\n    return 1\n  }\n}",
        "type Hidden = int",
        "kernel hidden(out: buf<f32>) {\n}",
        "macro hidden(x) {\n  x\n}",
        "effect Hidden(int): int",
        "mod \"std/io\"",
    ] {
        assert!(
            validate(source).is_empty(),
            "private declaration rejected: {source:?}"
        );
    }

    for source in ["let value = 1", "let mut value = 1", "let VALUE = 1"] {
        let diagnostics = validate(source);
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E3101" && diagnostic.message.contains("S3.4")),
            "private binding accepted: {source:?}: {diagnostics:?}"
        );
    }
}

#[test]
fn library_modules_allow_public_and_private_declaration_forms() {
    for source in [
        "pub fn shown() -> int {\n  return 1\n}",
        "pub struct Shown {\n  value: int\n}",
        "pub enum Shown {\n  A\n}",
        "pub trait Shown {\n  fn run(self) -> int\n}",
        "pub impl Shown {\n  fn value(self) -> int {\n    return 1\n  }\n}",
        "pub type Shown = int",
        "pub macro shown(x) {\n  x\n}",
        "pub kernel shown(out: buf<f32>) {\n}",
    ] {
        assert!(
            validate(source).is_empty(),
            "public declaration rejected: {source:?}"
        );
    }
}

#[test]
fn library_modules_allow_public_compile_time_constants() {
    for source in [
        "pub let ANSWER = 42",
        "pub let NEGATIVE = -7",
        "pub let VALUES = [1, [2], {\"a\": 3}, (4, 5)]",
        "pub let FLAGS = {\"enabled\": true, \"label\": \"x\"}",
    ] {
        assert!(
            validate(source).is_empty(),
            "public constant rejected: {source:?}"
        );
    }
}

#[test]
fn library_modules_reject_private_bindings_with_spans_and_rule_ids() {
    for (source, needle) in [
        ("let value = 1", "let"),
        ("let mut value = 1", "let"),
        ("\nlet VALUE = 1", "let"),
    ] {
        let diagnostic = validate(source)
            .into_iter()
            .find(|diagnostic| diagnostic.code == "E3101")
            .unwrap_or_else(|| panic!("private binding accepted: {source:?}"));
        assert_rule(&diagnostic, "E3101", "S3.4", source, needle);
    }
}

#[test]
fn library_modules_reject_public_non_constants_with_clause_diagnostics() {
    for source in [
        "pub let VALUE = compute()",
        "pub let VALUE = OTHER",
        "pub let VALUE",
    ] {
        let diagnostic = only_diagnostic(source);
        assert_rule(&diagnostic, "E3102", "S2.2", source, "pub");
    }
}

#[test]
fn library_modules_reject_main_with_clause_diagnostics() {
    for (source, needle) in [("fn main() {\n}", "fn"), ("pub fn main() {\n}", "pub")] {
        let diagnostic = only_diagnostic(source);
        assert_rule(&diagnostic, "E3103", "S3.3", source, needle);
    }
}

#[test]
fn library_modules_reject_other_top_level_executable_statements() {
    let source = "print(\"side effect\")";
    let diagnostic = only_diagnostic(source);
    assert_rule(&diagnostic, "E3100", "S3.1", source, "print");
}

#[test]
fn root_executable_main_and_top_level_bindings_remain_valid() {
    let source = "let root_value = 1\nfn main() -> int {\n  return root_value\n}";
    let compiled = compile_source_with_diagnostics(source, None, OptLevel::default())
        .expect("root executable behavior must remain unchanged");
    assert!(compiled.modules.is_empty());
    check_source(source, None).expect("root check must accept executable top-level bindings");
}

#[test]
fn module_graph_enforces_library_rules_before_export_projection() {
    let errors =
        ModuleGraph::from_sources(&TestModuleSyntaxProjection, &[("bad", "let hidden = 1")])
            .expect_err("private library bindings must fail graph resolution");
    assert_eq!(errors.len(), 1, "{errors:?}");
    let ModuleGraphError::Parse(error) = &errors[0] else {
        panic!("library-rule failures must retain graph parse diagnostics: {errors:?}");
    };
    assert_eq!(error.path, "bad");
    assert!(error.message.contains("E3101"), "{error:?}");
    assert_eq!(
        error
            .diagnostic
            .as_ref()
            .map(|diagnostic| diagnostic.code.as_str()),
        Some("E3101"),
        "structured diagnostic must survive ModuleParseError: {error:?}"
    );
    assert!(error.message.contains("S3.4"), "{error:?}");
    assert!(error.message.contains("line 1, column 1"), "{error:?}");
    assert_eq!(error.span.expect("library diagnostic span").start(), 0);

    ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[(
            "good",
            "fn hidden() -> int {\n  return 1\n}\npub let VALUE = 7",
        )],
    )
    .expect("private declarations and public constants must resolve");
}

fn assert_pipeline_library_error(error: PipelineError) {
    let PipelineError::Syntax(message) = error else {
        panic!("library-rule failures must use the pre-typecheck diagnostic channel: {error:?}");
    };
    assert!(message.contains("bad"), "{message}");
    assert!(message.contains("E3101"), "{message}");
    assert!(message.contains("S3.4"), "{message}");
    assert!(message.contains("line 1, column 1"), "{message}");
    assert!(
        !message.contains("not an int"),
        "root typecheck ran first: {message}"
    );
    assert!(
        !message.contains("wrong"),
        "imported typecheck ran first: {message}"
    );
}

#[test]
fn imported_library_modules_are_validated_before_typechecking_or_lowering() {
    let modules = VirtualModules::from([(
        "bad".to_string(),
        "let hidden = 1\nfn broken() -> int {\n  return \"wrong\"\n}".to_string(),
    )]);
    let root = "mod \"bad\"\nlet root_bad: int = \"not an int\"";

    assert_pipeline_library_error(
        compile_source_with_diagnostics(root, Some(&modules), OptLevel::default())
            .expect_err("compile must reject the imported library before typechecking"),
    );
    assert_pipeline_library_error(
        check_source(root, Some(&modules))
            .expect_err("check must reject the imported library before typechecking"),
    );
}

#[test]
fn standard_library_modules_pass_production_hir_rules() {
    let mut files = Vec::new();
    std_library_files(&manifest_dir().join("std"), &mut files);
    files.sort();
    assert!(!files.is_empty(), "std library corpus must not be empty");

    let mut problems = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).expect("read std module");
        for diagnostic in validate(&source) {
            problems.push(format!("{}: {diagnostic:?}", file.display()));
        }
    }
    assert!(
        problems.is_empty(),
        "std modules violate production rules:\n{}",
        problems.join("\n")
    );
}
