//! Contract tests for compile-time module graph resolution and source providers.

use std::cell::{Cell, RefCell};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use mora::common::ids::SourceId;
use mora::common::source::{SourceProvider, SourceText};
use mora::common::span::SourceSpan;
use mora::hir::HirProgram;
use mora::mir::control::OptLevel;
use mora::pipeline::{PipelineError, compile_source_with_diagnostics, prepare_module_graph};
use mora::test_support::{TempDir, TestModuleSyntaxProjection};
use mora::typeck::modules::ModuleParseError;
use mora::typeck::modules::VirtualModules;
use mora::typeck::modules::graph::{ModuleGraph, ModuleGraphError, ModuleSyntaxProjection};
use mora::typeck::modules::source::{
    CompileTimeSourceProvider, ModuleSourceProvider, ResolvedModuleSource, SourceKind,
    SourceResolutionError, stable_module_id,
};

fn virtual_modules(entries: &[(&str, &str)]) -> VirtualModules {
    entries
        .iter()
        .map(|(path, source)| ((*path).to_string(), (*source).to_string()))
        .collect()
}

fn error_text(errors: &[mora::common::type_error::TypeError]) -> String {
    errors
        .iter()
        .map(|error| error.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn graph_error_text(errors: &[ModuleGraphError]) -> String {
    errors
        .iter()
        .map(ModuleGraphError::message)
        .collect::<Vec<_>>()
        .join("\n")
}

struct RecordingProvider {
    calls: RefCell<Vec<String>>,
}

impl ModuleSourceProvider for RecordingProvider {
    fn resolve_module(&self, spec: &str) -> Result<ResolvedModuleSource, SourceResolutionError> {
        let call = self.calls.borrow_mut().len();
        self.calls.borrow_mut().push(spec.to_string());
        let identity = format!("memory:{spec}");
        Ok(ResolvedModuleSource {
            module_id: stable_module_id(&identity),
            identity,
            path: spec.to_string(),
            kind: SourceKind::Test,
            source: SourceText::new(SourceId::new(500 + call as u32), "pub let value = 1"),
        })
    }
}

struct RecordingProjection {
    events: RefCell<Vec<String>>,
}

impl ModuleSyntaxProjection for RecordingProjection {
    fn discover_imports(&self, source: &str) -> Vec<String> {
        self.events.borrow_mut().push(format!("discover:{source}"));
        TestModuleSyntaxProjection.discover_imports(source)
    }

    fn parse_module(
        &self,
        module: &ResolvedModuleSource,
    ) -> Result<HirProgram, Vec<ModuleParseError>> {
        self.events
            .borrow_mut()
            .push(format!("parse:{}", module.path));
        TestModuleSyntaxProjection.parse_module(module)
    }
}

#[test]
fn graph_uses_injected_projection_for_discovery_and_parse_order() {
    let provider = CompileTimeSourceProvider::with_test_sources(
        None,
        &[("a", "mod \"b\""), ("b", "pub let value = 1")],
    )
    .expect("register projection sources");
    let projection = RecordingProjection {
        events: RefCell::new(Vec::new()),
    };
    ModuleGraph::resolve(
        &provider,
        &projection,
        stable_module_id("root:<root>"),
        "mod \"a\"",
    )
    .expect("injected projection must close and parse the graph");
    assert_eq!(
        *projection.events.borrow(),
        [
            "discover:mod \"a\"",
            "discover:mod \"b\"",
            "discover:pub let value = 1",
            "parse:b",
            "parse:a",
        ]
    );
}

struct FailingProjection;

impl ModuleSyntaxProjection for FailingProjection {
    fn discover_imports(&self, source: &str) -> Vec<String> {
        if source == "mod \"broken\"" {
            vec!["broken".to_string()]
        } else {
            Vec::new()
        }
    }

    fn parse_module(
        &self,
        module: &ResolvedModuleSource,
    ) -> Result<HirProgram, Vec<ModuleParseError>> {
        Err(vec![ModuleParseError {
            path: module.path.clone(),
            message: "projected syntax failure".to_string(),
            span: Some(SourceSpan::new(SourceId::new(777), 2, 5)),
            diagnostic: None,
        }])
    }
}

#[test]
fn graph_preserves_projected_syntax_errors() {
    let provider = CompileTimeSourceProvider::with_test_sources(None, &[("broken", "let x = 1")])
        .expect("register failing projection source");
    let errors = ModuleGraph::resolve(
        &provider,
        &FailingProjection,
        stable_module_id("root:<root>"),
        "mod \"broken\"",
    )
    .expect_err("projected syntax failures must fail graph resolution");
    assert_eq!(errors.len(), 1, "{errors:?}");
    let ModuleGraphError::Parse(error) = &errors[0] else {
        panic!("projected parse failures must remain graph parse errors: {errors:?}");
    };
    assert_eq!(error.path, "broken");
    assert_eq!(error.message, "projected syntax failure");
    assert_eq!(error.span, Some(SourceSpan::new(SourceId::new(777), 2, 5)));
}

#[test]
fn graph_discovery_uses_only_top_level_mod_and_use() {
    let provider = RecordingProvider {
        calls: RefCell::new(Vec::new()),
    };
    ModuleGraph::resolve(
        &provider,
        &TestModuleSyntaxProjection,
        stable_module_id("root:<root>"),
        "mod \"a\"\nuse foo.bar\nfn outer() {\n  mod \"nested\"\n}\n",
    )
    .expect("top-level module discovery must close before root parsing");
    assert_eq!(*provider.calls.borrow(), ["a", "foo.bar"]);
}

#[test]
fn graph_root_binding_accepts_bare_use_paths() {
    let provider = RecordingProvider {
        calls: RefCell::new(Vec::new()),
    };
    let mut graph = ModuleGraph::resolve(
        &provider,
        &TestModuleSyntaxProjection,
        stable_module_id("root:<root>"),
        "use foo.bar",
    )
    .expect("bare use path must be discovered");
    let mut ids = mora::hir::NodeIdGen::new();
    let root = mora::hir::parse_hir("use foo.bar", &mut ids).expect("root HIR must parse");
    graph
        .bind_root_program(&root)
        .expect("HIR import projection must match lexical discovery");
    assert_eq!(graph.imports(graph.root()).len(), 1);
}

#[test]
fn module_graph_rejects_cycles_and_resolves_transitive_exports() {
    let cycle = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[("a", "mod \"b\""), ("b", "mod \"a\"")],
    )
    .expect_err("module cycles must be rejected before type checking");
    assert!(
        graph_error_text(&cycle).contains("module cycle"),
        "{cycle:?}"
    );

    let graph = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[
            ("a", "mod \"b\""),
            (
                "b",
                "pub fn f() -> int {\n  return 1\n}\nfn hidden() -> int {\n  return 2\n}",
            ),
        ],
    )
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
    std::fs::write(&file_path, "pub let file_value = 1\n").expect("write file module");
    let file_spec = file_path.to_string_lossy().into_owned();
    let virtuals = virtual_modules(&[("virtual_mod", "pub let virtual_value = 2\n")]);
    let provider = CompileTimeSourceProvider::with_test_sources(
        Some(&virtuals),
        &[("test_mod", "pub let test_value = 3\n")],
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
    let first = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[
            ("b", "mod \"c\""),
            ("c", "pub let c_value = 1"),
            ("a", "mod \"b\""),
        ],
    )
    .expect("first graph");
    let second = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[
            ("a", "mod \"b\""),
            ("c", "pub let c_value = 1"),
            ("b", "mod \"c\""),
        ],
    )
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
        &[("dup", "pub let x = 1"), ("./dup", "pub let x = 2")],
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
            "pub let x = 1"
        } else {
            "pub let x = 2"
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
    let errors = ModuleGraph::resolve(
        &provider,
        &TestModuleSyntaxProjection,
        stable_module_id("root:<root>"),
        "mod \"dup\"\nmod \"./dup\"",
    )
    .expect_err("one module path must not resolve to conflicting source texts");
    assert!(
        graph_error_text(&errors).contains("duplicate module path"),
        "{errors:?}"
    );
}

#[test]
fn graph_enforces_visibility_and_deterministic_import_shadowing() {
    let errors = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[(
            "bad",
            "fn value() -> int {\n  return 1\n}\npub fn value() -> string {\n  return \"c\"\n}",
        )],
    )
    .expect_err("private declarations must not conflict with exported signatures");
    assert!(
        graph_error_text(&errors).contains("visibility violation"),
        "{errors:?}"
    );

    let graph = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[
            ("a", "mod \"b\"\nmod \"c\""),
            ("b", "pub fn value() -> int {\n  return 1\n}"),
            ("c", "pub fn value() -> string {\n  return \"c\"\n}"),
        ],
    )
    .expect("flat value imports preserve deterministic later-import shadowing");
    let exports = graph.exports("a").expect("module a exports");
    assert_eq!(exports["value"].origin, graph.module("c").unwrap().id);
    assert!(exports["value"].signature.rendered.contains("string"));
}

#[test]
fn graph_rejects_export_signature_mismatches() {
    let errors = ModuleGraph::from_sources(&TestModuleSyntaxProjection, &[(
        "bad",
        "pub fn f(x: int) -> int {\n  return x\n}\npub fn f(x: string) -> string {\n  return x\n}",
    )])
    .expect_err("conflicting exported signatures must be rejected");
    assert!(
        graph_error_text(&errors).contains("export signature mismatch"),
        "{errors:?}"
    );
}

#[test]
fn transitive_exports_are_complete_and_deterministic() {
    let sources = [
        ("a", "mod \"b\"\npub fn a_value() -> int {\n  return 1\n}"),
        ("b", "mod \"c\"\npub let b_value = 2"),
        (
            "c",
            "pub fn c_value() -> int {\n  return 3\n}\nfn private_value() -> int {\n  return 4\n}",
        ),
    ];
    let first =
        ModuleGraph::from_sources(&TestModuleSyntaxProjection, &sources).expect("first graph");
    let second =
        ModuleGraph::from_sources(&TestModuleSyntaxProjection, &sources).expect("second graph");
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
    let modules = virtual_modules(&[("a", "mod \"b\""), ("b", "mod \"a\"")]);
    let error = compile_source_with_diagnostics(
        "mod \"a\"\nlet bad: int = $\n",
        Some(&modules),
        OptLevel::default(),
    )
    .expect_err("cyclic imports must fail before root parsing or typechecking");
    let PipelineError::Typeck(errors) = error else {
        panic!("module graph failures must use the type diagnostic channel");
    };
    let text = error_text(&errors);
    assert!(text.contains("module cycle"), "{text}");
    assert!(
        !text.contains("Unexpected character"),
        "root CST construction ran before graph validation: {text}"
    );

    let nested = format!("let x = {}1{}\n", "(".repeat(600), ")".repeat(600));
    let modules = virtual_modules(&[("deep", &nested)]);
    let error =
        compile_source_with_diagnostics("mod \"deep\"", Some(&modules), OptLevel::default())
            .expect_err("imported source scale violations must fail before parsing");
    let PipelineError::Syntax(message) = error else {
        panic!("imported syntax and scale failures must use the syntax diagnostic channel");
    };
    assert!(message.contains("deep"), "{message}");
    assert!(message.contains("source nesting too deep"), "{message}");
    assert!(message.contains("line 1, column 1"), "{message}");
}

#[test]
fn pipeline_compiles_modules_in_deterministic_dependency_order() {
    let modules = virtual_modules(&[
        ("a", "mod \"b\"\npub fn g() -> int {\n  return f()\n}"),
        ("b", "pub fn f() -> int {\n  return 7\n}"),
    ]);
    let compiled = compile_source_with_diagnostics(
        "mod \"a\"\nlet value = g()",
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
    let modules = virtual_modules(&[("a", "mod \"b\""), ("b", "mod \"a\"")]);
    let error = mora::pipeline::check_source("mod \"a\"", Some(&modules))
        .expect_err("check must resolve the module graph before type checking");
    let PipelineError::Typeck(errors) = error else {
        panic!("module graph failures must use the type diagnostic channel");
    };
    assert!(error_text(&errors).contains("module cycle"), "{errors:?}");
}

#[test]
fn graph_exports_direct_and_transitive_impl_methods() {
    let graph = ModuleGraph::from_sources(&TestModuleSyntaxProjection, &[
        ("a", "mod \"b\""),
        (
            "b",
            "pub struct Box {\n  value: int\n}\nimpl Box {\n  fn get(self) -> int {\n    return self.value\n  }\n}\npub trait Show {\n  fn show(self) -> string\n}\nimpl Show for Box {\n  fn show(self) -> string {\n    return \"box\"\n  }\n}\nstruct Hidden {\n  value: int\n}\npub impl Hidden {\n  fn reveal(self) -> int {\n    return self.value\n  }\n}\nstruct Secret {\n  value: int\n}\nimpl Secret {\n  fn leak(self) -> int {\n    return self.value\n  }\n}",
        ),
    ])
    .expect("graph with exported impl methods must resolve");

    for module in ["b", "a"] {
        let exports = graph.exports(module).expect("module exports must exist");
        let impl_methods = exports
            .values()
            .filter(|export| export.signature.kind == "impl_method")
            .collect::<Vec<_>>();
        assert!(
            impl_methods.iter().any(
                |export| export.name == "get" && export.origin == graph.module("b").unwrap().id
            ),
            "{module} must transitively export impl methods visible through an exported target: {exports:?}"
        );
        assert!(
            impl_methods.iter().any(|export| export.name == "show"),
            "{module} must export impl methods visible through an exported trait: {exports:?}"
        );
        assert!(
            impl_methods.iter().any(|export| export.name == "reveal"),
            "{module} must export methods from an explicit exported impl: {exports:?}"
        );
        assert!(
            impl_methods.iter().all(|export| export.name != "leak"),
            "{module} must keep private impl methods hidden: {exports:?}"
        );
    }
    let symbols = graph.imported_symbols("a").expect("graph symbol table");
    assert!(
        symbols.inherent_impls.keys().any(|key| {
            key.trait_name.is_empty() && key.target_type == "Box" && key.method == "get"
        }),
        "graph-aware typechecking must receive transitive impl method signatures"
    );
}

#[test]
fn pipeline_typechecks_transitive_graph_impl_exports() {
    let modules = virtual_modules(&[
        ("a", "mod \"b\""),
        (
            "b",
            "pub struct Box {\n  value: int\n}\nimpl Box {\n  fn get(self) -> int {\n    return self.value\n  }\n}",
        ),
    ]);
    compile_source_with_diagnostics(
        "mod \"a\"\nlet box = Box(value = 42)\nlet value = box.get()",
        Some(&modules),
        OptLevel::default(),
    )
    .expect("pipeline typechecking must consume transitive impl exports from the graph");
}

#[test]
fn graph_rejects_conflicting_impl_signatures() {
    let errors = ModuleGraph::from_sources(&TestModuleSyntaxProjection, &[(
        "bad",
        "pub struct Box {\n  value: int\n}\nimpl Box {\n  fn get(self) -> int {\n    return self.value\n  }\n}\nimpl Box {\n  fn get(self) -> string {\n    return \"wrong\"\n  }\n}",
    )])
    .expect_err("conflicting exported impl method signatures must be rejected");
    assert!(
        graph_error_text(&errors).contains("impl signature mismatch"),
        "{errors:?}"
    );
}

#[test]
fn source_provider_resolve_is_collision_safe() {
    assert_eq!(
        stable_module_id("module_139599"),
        stable_module_id("module_322382"),
        "the regression must use a real FNV-1a collision"
    );
    let first = "module_512789";
    let second = "module_749192";
    let colliding_id = stable_module_id(&format!("memory:{first}"));
    assert_eq!(stable_module_id(&format!("memory:{second}")), colliding_id);
    let provider = CompileTimeSourceProvider::with_test_sources(
        None,
        &[(first, "pub let first = 1"), (second, "pub let second = 2")],
    )
    .expect("colliding source identities must be registered for the regression");
    assert_eq!(
        provider.resolve(colliding_id),
        None,
        "an ambiguous ModuleId must not resolve to an arbitrary registered source"
    );
}

#[test]
fn pipeline_preserves_imported_syntax_diagnostics() {
    let modules = virtual_modules(&[("broken", "let ok = 1\nlet bad = $\n")]);
    let error =
        compile_source_with_diagnostics("mod \"broken\"", Some(&modules), OptLevel::default())
            .expect_err("imported syntax errors must fail before type checking");
    let PipelineError::Syntax(message) = error else {
        panic!("imported syntax errors must remain PipelineError::Syntax: {error:?}");
    };
    assert!(message.contains("broken"), "{message}");
    assert!(message.contains("Unexpected character '$'"), "{message}");
    assert!(message.contains("line 2, column 11"), "{message}");
}

enum RootCollision {
    Identity,
    Path,
}

struct RootCollisionProvider {
    collision: RootCollision,
}

impl ModuleSourceProvider for RootCollisionProvider {
    fn resolve_module(&self, spec: &str) -> Result<ResolvedModuleSource, SourceResolutionError> {
        let (identity, path) = match self.collision {
            RootCollision::Identity => ("root:<root>".to_string(), "imported".to_string()),
            RootCollision::Path => ("memory:imported".to_string(), "<root>".to_string()),
        };
        Ok(ResolvedModuleSource {
            module_id: stable_module_id("memory:imported"),
            identity,
            path,
            kind: SourceKind::Test,
            source: SourceText::new(SourceId::new(77), format!("export let from_{spec} = 1")),
        })
    }
}

#[test]
fn graph_detects_root_identity_and_path_collisions() {
    let identity_errors = ModuleGraph::resolve(
        &RootCollisionProvider {
            collision: RootCollision::Identity,
        },
        &TestModuleSyntaxProjection,
        stable_module_id("root:<root>"),
        "mod \"x\"",
    )
    .expect_err("an imported identity collision with the root must be rejected");
    assert!(
        graph_error_text(&identity_errors).contains("ModuleId collision"),
        "{identity_errors:?}"
    );

    let path_errors = ModuleGraph::resolve(
        &RootCollisionProvider {
            collision: RootCollision::Path,
        },
        &TestModuleSyntaxProjection,
        stable_module_id("root:<root>"),
        "mod \"x\"",
    )
    .expect_err("an imported path collision with the root must be rejected");
    assert!(
        graph_error_text(&path_errors).contains("duplicate module path"),
        "{path_errors:?}"
    );
}

#[test]
fn pipeline_check_rejects_imported_module_body_type_errors() {
    let modules = virtual_modules(&[
        (
            "broken_a",
            "pub fn broken() -> int {\n  let bad: int = \"not an int\"\n  return bad\n}",
        ),
        (
            "broken_b",
            "mod \"broken_a\"\npub fn also_broken() -> string {\n  let also_bad: string = 42\n  return also_bad\n}",
        ),
    ]);
    let error = mora::pipeline::check_source("mod \"broken_b\"", Some(&modules))
        .expect_err("check_source must typecheck every imported module body");
    let PipelineError::Typeck(errors) = error else {
        panic!("imported body type errors must use the type diagnostic channel: {error:?}");
    };
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(
        errors[0].message.contains("in imported module 'broken_a'"),
        "{errors:?}"
    );
    assert!(
        errors[1].message.contains("in imported module 'broken_b'"),
        "{errors:?}"
    );
    for error in &errors {
        assert!(error.line > 0, "{errors:?}");
        assert!(error.column > 0, "{errors:?}");
    }
}

#[test]
fn graph_projects_computed_imported_trait_default_effect_rows() {
    let graph = ModuleGraph::from_sources(&TestModuleSyntaxProjection, &[
        (
            "observed",
            "pub trait Observed {\n  fn observe(self) -> int io {\n    return perform io()\n  }\n}",
        ),
        (
            "targets",
            "mod \"observed\"\npub trait Child: Observed {\n}\npub struct Target {\n}\npub impl Child for Target {\n}\npub struct Override {\n}\npub impl Child for Override {\n  fn observe(self) -> int pure {\n    return 1\n  }\n}",
        ),
    ])
    .expect("graph with an imported trait default and concrete implementor must resolve");
    let symbols = graph
        .imported_symbols(graph.root())
        .expect("root symbol table must exist");
    assert_eq!(
        symbols
            .method_effect_rows
            .get(
                &mora::typeck::rules::traits::MethodEffectKey::trait_default("Observed", "observe",)
            )
            .map(|row| row.labels()),
        Some(vec!["io"]),
        "graph projection must retain the trait-default declaration row: {:?}",
        symbols.method_effect_rows
    );
    assert!(
        symbols.method_effect_rows.iter().any(|(key, row)| {
            matches!(key, mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == "Observed"
                    && key.target_type == "Target"
                    && key.method == "observe")
                && row.labels() == ["io"]
        }),
        "graph projection must retain the computed default row for Target: {:?}",
        symbols.method_effect_rows
    );
    assert!(
        !symbols.method_effect_rows.iter().any(|(key, _)| {
            matches!(key, mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == "Observed"
                    && key.target_type == "Override"
                    && key.method == "observe")
        }),
        "an explicit override must not be replaced by the imported default: {:?}",
        symbols.method_effect_rows
    );
    assert!(
        symbols.method_effect_rows.iter().any(|(key, row)| {
            matches!(key, mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == "Child"
                    && key.target_type == "Override"
                    && key.method == "observe")
                && row.labels().is_empty()
        }),
        "the explicit override must retain its pure row: {:?}",
        symbols.method_effect_rows
    );
}

#[test]
fn pipeline_check_rejects_unhandled_imported_trait_default_effects() {
    let modules = virtual_modules(&[
        (
            "parent",
            "effect Probe(): string\npub trait Parent {\n  fn describe(self) -> string Probe {\n    return perform Probe()\n  }\n}",
        ),
        (
            "effecting",
            "mod \"parent\"\npub trait Child: Parent {\n}\npub struct Point {\n}\npub impl Child for Point {\n}\npub fn describe_point() -> string pure {\n  let point = Point()\nreturn point.describe()\n}",
        ),
    ]);
    let error = mora::pipeline::check_source("mod \"effecting\"", Some(&modules))
        .expect_err("check_source must reject unhandled effects in imported module bodies");
    let PipelineError::Typeck(errors) = error else {
        panic!("imported effect errors must use the type diagnostic channel: {error:?}");
    };
    let text = error_text(&errors);
    assert!(text.contains("in imported module 'effecting'"), "{text}");
    assert!(text.contains("Probe"), "{text}");
}

#[test]
fn graph_expands_macros_before_export_symbol_inference() {
    let module = "pub macro answer() {\n  42\n}\npub fn produce() {\n  return answer()\n}";
    let modules = virtual_modules(&[("macro_projection", module)]);
    let mut graph =
        ModuleGraph::from_sources(&TestModuleSyntaxProjection, &[("macro_projection", module)])
            .expect("graph with a macro-dependent export must resolve");
    prepare_module_graph(&mut graph).expect("macro-dependent exports must be prepared");
    let produce = graph
        .imported_symbols(graph.root())
        .expect("root imported symbols")
        .env_bindings
        .iter()
        .find_map(|(name, ty)| (name == "produce").then_some(ty))
        .expect("produce must be projected");
    let mora::common::types::Type::Arrow(_, result, _) = produce else {
        panic!("produce must project as a function, got {produce:?}");
    };
    assert_eq!(result.as_ref(), &mora::common::types::Type::Int);

    let error = mora::pipeline::compile_source_with_diagnostics(
        "mod \"macro_projection\"\nlet value: string = produce()\n",
        Some(&modules),
        OptLevel::None,
    )
    .expect_err("root annotation must see the macro-produced int export");
    let PipelineError::Typeck(errors) = error else {
        panic!("macro-dependent export mismatch must be a type error: {error:?}");
    };
    assert!(
        error_text(&errors).contains("string") && error_text(&errors).contains("int"),
        "{errors:?}"
    );
}

#[test]
fn graph_projection_reverses_export_aliases_for_bindings_and_callables() {
    let modules = virtual_modules(&[
        ("offset_macro", "pub macro OFFSET() {\n  0\n}"),
        (
            "renamed_exports",
            "mod \"offset_macro\"\npub let OFFSET = 40\npub fn len() -> int {\n  return 42\n}",
        ),
    ]);
    let mut graph = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[
            ("offset_macro", modules["offset_macro"].as_str()),
            ("renamed_exports", modules["renamed_exports"].as_str()),
        ],
    )
    .expect("graph with renamed public exports must resolve");
    prepare_module_graph(&mut graph).expect("macro-renamed public exports must be prepared");
    let symbols = graph
        .imported_symbols(graph.root())
        .expect("root imported symbols");
    assert!(
        symbols
            .env_bindings
            .iter()
            .any(|(name, ty)| name == "OFFSET" && *ty == mora::common::types::Type::Int),
        "public OFFSET must replace its deconflicted internal name: {:?}",
        symbols.env_bindings
    );
    assert!(
        symbols
            .env_bindings
            .iter()
            .all(|(name, _)| { !name.starts_with("$mora_caller_") }),
        "internal caller names must not leak through imported symbols: {:?}",
        symbols.env_bindings
    );
    assert_eq!(symbols.fn_arities.get("len"), Some(&0));
    assert!(
        symbols.fn_param_specs.contains_key("len"),
        "public callable contracts must use the export name"
    );

    compile_source_with_diagnostics(
        "mod \"renamed_exports\"\nlet value: int = OFFSET\nvalue\n",
        Some(&modules),
        OptLevel::None,
    )
    .expect("root imports must resolve the public OFFSET symbol");
}

#[test]
fn diamond_macro_visibility_traversal_is_bounded() {
    const LEVELS: usize = 45;
    let mut sources = Vec::with_capacity(LEVELS);
    for level in 0..LEVELS {
        let mut source = String::new();
        for dependency in [level + 1, level + 2] {
            if dependency < LEVELS {
                source.push_str(&format!("mod \"d{dependency}\"\n"));
            }
        }
        sources.push((format!("d{level}"), source));
    }
    let source_refs = sources
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect::<Vec<_>>();
    let provider = CompileTimeSourceProvider::with_test_sources(None, &source_refs)
        .expect("register diamond sources");
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let result = ModuleGraph::resolve(
            &provider,
            &TestModuleSyntaxProjection,
            stable_module_id("root:<root>"),
            "mod \"d0\"",
        );
        sender
            .send(result.map(|graph| graph.topological_order().len()))
            .expect("diamond graph result must be delivered");
    });
    let module_count = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("45-module diamond traversal must finish within five seconds")
        .expect("diamond graph must resolve");
    worker.join().expect("diamond graph worker must not panic");
    assert_eq!(module_count, LEVELS + 1);
}

#[test]
fn module_projection_preserves_polymorphism_and_rejects_unannotated_public_contracts() {
    use mora::common::types::{Type, TypeVarId};
    use mora::hir::{NodeIdGen, parse_hir};
    use mora::typeck::modules::hir::collect_imported_symbols_hir;

    // 1. Unbound metavariables in exported polymorphic bindings are generalized to ForAll
    //    rigid type variables instead of degraded to dynamic `any`.
    let poly_modules = virtual_modules(&[
        ("poly", "pub fn id(x) {\n  return x\n}\n"),
        ("eff", "effect Ping()\n"),
        (
            "inferred_impl",
            "pub struct Counter {\n  value: int\n}\nimpl Counter {\n  fn get(self) {\n    return self.value\n  }\n}\n",
        ),
    ]);
    let mut ids = NodeIdGen::new();
    let root = parse_hir(
        "mod \"poly\"\nmod \"eff\"\nmod \"inferred_impl\"\n",
        &mut ids,
    )
    .expect("parse root");
    let (symbols, errors) = collect_imported_symbols_hir(&root, Some(&poly_modules));
    assert!(errors.is_empty(), "{errors:?}");

    let id_ty = symbols
        .env_bindings
        .iter()
        .find_map(|(name, ty)| (name == "id").then_some(ty))
        .expect("exported id must be projected");
    assert!(
        matches!(
            id_ty,
            Type::ForAll(vars, inner)
                if vars.len() == 1
                    && matches!(&vars[0], TypeVarId::Rigid(_))
                    && matches!(
                        inner.as_ref(),
                        Type::Arrow(param, ret, _)
                            if matches!(param.as_ref(), Type::TypeVar(TypeVarId::Rigid(_)))
                                && param == ret
                    )
        ),
        "exported polymorphic identity must stay generalized, got {id_ty:?}"
    );

    let mut ok_ids = NodeIdGen::new();
    let ok_root = parse_hir(
        "let a: int = id(42)\nlet b: string = id(\"ok\")\n",
        &mut ok_ids,
    )
    .expect("parse polymorphic call root");
    let ok_out = mora::typeck::core::check_program_with_imported(&ok_root, &symbols);
    assert!(
        ok_out.errors.is_empty(),
        "polymorphic imported id must instantiate at distinct types: {:?}",
        ok_out.errors
    );

    let mut bad_ids = NodeIdGen::new();
    let bad_root = parse_hir("let bad: string = id(42)\n", &mut bad_ids).expect("parse bad root");
    let bad_out = mora::typeck::core::check_program_with_imported(&bad_root, &symbols);
    assert!(
        !bad_out.errors.is_empty(),
        "generalized imported id must reject mismatched assignment"
    );

    // 2. Omitted EffectSig result projects to Type::Nil, never Type::Any.
    let ping = symbols
        .effect_signatures
        .iter()
        .find_map(|(name, sig)| (name == "Ping").then_some(sig))
        .expect("effect Ping must be projected");
    assert_eq!(ping.result, Type::Nil);

    // 3. Impl method omitting return annotation projects its checked body return type.
    let counter_get = symbols
        .inherent_impls
        .iter()
        .find_map(|(key, sig)| (key.target_type == "Counter" && key.method == "get").then_some(sig))
        .expect("Counter::get must be projected");
    assert_eq!(counter_get.return_type, Type::Int);

    // 4. Unannotated public trait contracts emit explicit diagnostics and never invent Type::Any.
    let bad_trait_modules =
        virtual_modules(&[("bad_trait", "pub trait Unannotated {\n  fn f(self, x)\n}\n")]);
    let mut ids2 = NodeIdGen::new();
    let root2 = parse_hir("mod \"bad_trait\"\n", &mut ids2).expect("parse root2");
    let (bad_symbols, bad_errors) = collect_imported_symbols_hir(&root2, Some(&bad_trait_modules));
    let combined = error_text(&bad_errors);
    assert!(
        combined.contains("requires an explicit type annotation")
            && combined.contains("requires an explicit return type annotation"),
        "expected explicit annotation diagnostics for unannotated pub trait, got: {bad_errors:?}"
    );
    let f_sig = &bad_symbols
        .trait_defs
        .get("Unannotated")
        .expect("Unannotated trait projected")
        .methods[0];
    assert_ne!(f_sig.params[0].1, Type::Any);
    assert_ne!(f_sig.return_type, Type::Any);
}
