//! Contract tests for compile-time module graph resolution and source providers.

use std::cell::Cell;

use mora::common::ids::SourceId;
use mora::common::source::{SourceProvider, SourceText};
use mora::hir::{NodeIdGen, parse_hir};
use mora::mir::control::OptLevel;
use mora::pipeline::{PipelineError, compile_source_with_diagnostics};
use mora::test_support::TempDir;
use mora::typeck::modules::VirtualModules;
use mora::typeck::modules::graph::ModuleGraph;
use mora::typeck::modules::source::{
    CompileTimeSourceProvider, ModuleSourceProvider, ResolvedModuleSource, SourceKind,
    SourceResolutionError, stable_module_id,
};

fn parse(source: &str) -> mora::hir::HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("fixture must parse: {errors:?}"))
}

fn virtual_modules(entries: &[(&str, &str)]) -> VirtualModules {
    entries
        .iter()
        .map(|(path, source)| ((*path).to_string(), (*source).to_string()))
        .collect()
}

fn error_text(errors: &[mora::typeck::TypeError]) -> String {
    errors
        .iter()
        .map(|error| error.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn module_graph_rejects_cycles_and_resolves_transitive_exports() {
    let cycle = ModuleGraph::from_sources(&[("a", "import \"b\""), ("b", "import \"a\"")])
        .expect_err("module cycles must be rejected before type checking");
    assert!(error_text(&cycle).contains("module cycle"), "{cycle:?}");

    let graph = ModuleGraph::from_sources(&[
        ("a", "import \"b\""),
        (
            "b",
            "export task f(): int\n  return 1\nend\ntask hidden(): int\n  return 2\nend",
        ),
    ])
    .expect("acyclic graph must resolve");
    let exports = graph.exports("b").expect("module b must exist");
    assert_eq!(exports.len(), 1);
    assert!(exports.contains_key("f"));
    assert!(!exports.contains_key("hidden"));
    assert!(
        graph
            .exports("a")
            .expect("module a must exist")
            .contains_key("f")
    );
}

#[test]
fn file_embedded_std_virtual_and_test_sources_resolve_through_provider() {
    let temp = TempDir::new("module_graph_sources");
    let file_path = temp.path().join("file_module.mora");
    std::fs::write(&file_path, "export let file_value = 1\n").expect("write file module");
    let file_spec = file_path.to_string_lossy().into_owned();
    let virtuals = virtual_modules(&[("virtual_mod", "export let virtual_value = 2\n")]);
    let provider = CompileTimeSourceProvider::with_test_sources(
        Some(&virtuals),
        &[("test_mod", "export let test_value = 3\n")],
    )
    .expect("source provider registration");

    let file = provider
        .resolve_module(&file_spec)
        .expect("file source must resolve");
    let embedded = provider
        .resolve_module("std/io")
        .expect("embedded std source must resolve");
    let virtual_source = provider
        .resolve_module("virtual_mod")
        .expect("virtual source must resolve");
    let test = provider
        .resolve_module("test_mod")
        .expect("test source must resolve");

    assert_eq!(file.kind, SourceKind::File);
    assert_eq!(embedded.kind, SourceKind::EmbeddedStd);
    assert_eq!(virtual_source.kind, SourceKind::Virtual);
    assert_eq!(test.kind, SourceKind::Test);
    for resolved in [file, embedded, virtual_source, test] {
        assert_eq!(
            provider.resolve(resolved.module_id),
            Some(resolved.source.clone()),
            "SourceProvider must resolve the graph's stable ModuleId"
        );
    }
}

#[test]
fn module_ids_and_topological_order_are_stable_across_runs() {
    let first = ModuleGraph::from_sources(&[
        ("b", "import \"c\""),
        ("c", "export let c_value = 1"),
        ("a", "import \"b\""),
    ])
    .expect("first graph");
    let second = ModuleGraph::from_sources(&[
        ("a", "import \"b\""),
        ("c", "export let c_value = 1"),
        ("b", "import \"c\""),
    ])
    .expect("second graph");

    assert_eq!(
        first.module("a").unwrap().id,
        second.module("a").unwrap().id
    );
    assert_eq!(
        first.module("b").unwrap().id,
        second.module("b").unwrap().id
    );
    assert_eq!(
        first.module("c").unwrap().id,
        second.module("c").unwrap().id
    );
    assert_eq!(first.topological_order(), second.topological_order());
    assert_eq!(
        first.exports("a").unwrap().keys().collect::<Vec<_>>(),
        second.exports("a").unwrap().keys().collect::<Vec<_>>()
    );
}

#[test]
fn duplicate_module_path_aliases_are_rejected() {
    let errors = CompileTimeSourceProvider::with_test_sources(
        None,
        &[("dup", "export let x = 1"), ("./dup", "export let x = 2")],
    )
    .expect_err("canonical duplicate paths must be rejected");
    assert!(
        error_text(&errors).contains("duplicate module path"),
        "{errors:?}"
    );
}

struct ConflictingDuplicateProvider {
    calls: Cell<usize>,
}

impl ModuleSourceProvider for ConflictingDuplicateProvider {
    fn resolve_module(&self, spec: &str) -> Result<ResolvedModuleSource, SourceResolutionError> {
        let call = self.calls.get();
        self.calls.set(call + 1);
        let source = if spec == "dup" {
            "export let x = 1"
        } else {
            "export let x = 2"
        };
        Ok(ResolvedModuleSource {
            module_id: stable_module_id("memory:dup"),
            identity: "memory:dup".to_string(),
            path: "dup".to_string(),
            kind: SourceKind::Test,
            source: SourceText::new(SourceId::new(90 + call as u32), source),
        })
    }
}

#[test]
fn graph_rejects_conflicting_duplicate_module_path() {
    let provider = ConflictingDuplicateProvider {
        calls: Cell::new(0),
    };
    let root = parse("import \"dup\"\nimport \"./dup\"");
    let errors = ModuleGraph::resolve(&provider, stable_module_id("root:<root>"), &root)
        .expect_err("one module path must not resolve to conflicting source texts");
    assert!(
        error_text(&errors).contains("duplicate module path"),
        "{errors:?}"
    );
}

#[test]
fn graph_enforces_visibility_and_deterministic_import_shadowing() {
    let errors = ModuleGraph::from_sources(&[(
        "bad",
        "task value(): int\n  return 1\nend\n\
         export task value(): string\n  return \"c\"\nend",
    )])
    .expect_err("private declarations must not conflict with exported signatures");
    assert!(
        error_text(&errors).contains("visibility violation"),
        "{errors:?}"
    );

    let graph = ModuleGraph::from_sources(&[
        ("a", "import \"b\"\nimport \"c\""),
        ("b", "export task value(): int\n  return 1\nend"),
        ("c", "export task value(): string\n  return \"c\"\nend"),
    ])
    .expect("flat value imports preserve deterministic later-import shadowing");
    let exports = graph.exports("a").expect("module a exports");
    assert_eq!(exports["value"].origin, graph.module("c").unwrap().id);
    assert!(exports["value"].signature.rendered.contains("string"));
}

#[test]
fn graph_rejects_export_signature_mismatches() {
    let errors = ModuleGraph::from_sources(&[(
        "bad",
        "export task f(x: int): int\n  return x\nend\n\
         export task f(x: string): string\n  return x\nend",
    )])
    .expect_err("conflicting exported signatures must be rejected");
    assert!(
        error_text(&errors).contains("export signature mismatch"),
        "{errors:?}"
    );
}

#[test]
fn transitive_exports_are_complete_and_deterministic() {
    let sources = [
        (
            "a",
            "import \"b\"\nexport task a_value(): int\n  return 1\nend",
        ),
        ("b", "import \"c\"\nexport let b_value = 2"),
        (
            "c",
            "export task c_value(): int\n  return 3\nend\ntask private_value(): int\n  return 4\nend",
        ),
    ];
    let first = ModuleGraph::from_sources(&sources).expect("first graph");
    let second = ModuleGraph::from_sources(&sources).expect("second graph");
    let exports = first.exports("a").expect("module a exports");

    assert_eq!(
        exports.keys().map(String::as_str).collect::<Vec<_>>(),
        ["a_value", "b_value", "c_value"]
    );
    assert_eq!(exports["c_value"].origin, first.module("c").unwrap().id);
    assert_eq!(exports, second.exports("a").unwrap());
}

#[test]
fn pipeline_rejects_invalid_imports_before_typechecking_or_lowering() {
    let modules = virtual_modules(&[("a", "import \"b\""), ("b", "import \"a\"")]);
    let error = compile_source_with_diagnostics(
        "import \"a\"\nlet bad: int = \"not an int\"",
        Some(&modules),
        OptLevel::default(),
    )
    .expect_err("cyclic imports must fail statically");
    let PipelineError::Typeck(errors) = error else {
        panic!("module graph failures must use the type diagnostic channel");
    };
    let text = error_text(&errors);
    assert!(text.contains("module cycle"), "{text}");
    assert!(
        !text.contains("not an int"),
        "root typecheck ran before graph validation: {text}"
    );

    let nested = format!("let x = {}1{}\n", "(".repeat(600), ")".repeat(600));
    let modules = virtual_modules(&[("deep", &nested)]);
    let error =
        compile_source_with_diagnostics("import \"deep\"", Some(&modules), OptLevel::default())
            .expect_err("imported source scale violations must fail before parsing");
    let PipelineError::Typeck(errors) = error else {
        panic!("module graph failures must use the type diagnostic channel");
    };
    assert!(
        error_text(&errors).contains("source nesting too deep"),
        "{errors:?}"
    );
}

#[test]
fn pipeline_compiles_modules_in_deterministic_dependency_order() {
    let modules = virtual_modules(&[
        ("a", "import \"b\"\nexport task g(): int\n  return f()\nend"),
        ("b", "export task f(): int\n  return 7\nend"),
    ]);
    let compiled = compile_source_with_diagnostics(
        "import \"a\"\nlet value = g()",
        Some(&modules),
        OptLevel::default(),
    )
    .expect("acyclic imported modules must compile");
    let paths = compiled
        .modules
        .iter()
        .map(|(path, _)| path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["b", "a"]);
    let precompiled = compiled.precompiled_modules();
    assert!(precompiled.contains_key("a"));
    assert!(precompiled.contains_key("b"));
}

#[test]
fn pipeline_check_rejects_cycles_before_typechecking() {
    let modules = virtual_modules(&[("a", "import \"b\""), ("b", "import \"a\"")]);
    let error = mora::pipeline::check_source("import \"a\"", Some(&modules))
        .expect_err("check must resolve the module graph before type checking");
    let PipelineError::Typeck(errors) = error else {
        panic!("module graph failures must use the type diagnostic channel");
    };
    assert!(error_text(&errors).contains("module cycle"), "{errors:?}");
}
