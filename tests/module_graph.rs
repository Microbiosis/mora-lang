//! Contract tests for compile-time module graph resolution and source providers.

use std::cell::Cell;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use mora::common::ids::SourceId;
use mora::common::source::{SourceProvider, SourceText};
use mora::hir::{NodeIdGen, parse_hir};
use mora::mir::control::OptLevel;
use mora::pipeline::{PipelineError, compile_source_with_diagnostics};
use mora::test_support::TempDir;
use mora::typeck::modules::VirtualModules;
use mora::typeck::modules::graph::{ModuleGraph, ModuleGraphError};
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

fn graph_error_text(errors: &[ModuleGraphError]) -> String {
    errors
        .iter()
        .map(ModuleGraphError::message)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn module_graph_rejects_cycles_and_resolves_transitive_exports() {
    let cycle = ModuleGraph::from_sources(&[("a", "import \"b\""), ("b", "import \"a\"")])
        .expect_err("module cycles must be rejected before type checking");
    assert!(
        graph_error_text(&cycle).contains("module cycle"),
        "{cycle:?}"
    );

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
        graph_error_text(&errors).contains("duplicate module path"),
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
        graph_error_text(&errors).contains("visibility violation"),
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
        graph_error_text(&errors).contains("export signature mismatch"),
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

#[test]
fn graph_exports_direct_and_transitive_impl_methods() {
    let graph = ModuleGraph::from_sources(&[
        ("a", "import \"b\""),
        (
            "b",
            "export struct Box\n  value: int\nend\n\
             impl Box\n  task get(self): int\n    return self.value\n  end\nend\n\
             export trait Show\n  task show(self): string\nend\n\
             impl Show for Box\n  task show(self): string\n    return \"box\"\n  end\nend\n\
             struct Hidden\n  value: int\nend\n\
             export impl Hidden\n  task reveal(self): int\n    return self.value\n  end\nend\n\
             struct Secret\n  value: int\nend\n\
             impl Secret\n  task leak(self): int\n    return self.value\n  end\nend",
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
        ("a", "import \"b\""),
        (
            "b",
            "export struct Box\n  value: int\nend\n\
             impl Box\n  task get(self): int\n    return self.value\n  end\nend",
        ),
    ]);
    compile_source_with_diagnostics(
        "import \"a\"\nlet box = Box(value = 42)\nlet value = box.get()",
        Some(&modules),
        OptLevel::default(),
    )
    .expect("pipeline typechecking must consume transitive impl exports from the graph");
}

#[test]
fn graph_rejects_conflicting_impl_signatures() {
    let errors = ModuleGraph::from_sources(&[(
        "bad",
        "export struct Box\n  value: int\nend\n\
         impl Box\n  task get(self): int\n    return self.value\n  end\nend\n\
         impl Box\n  task get(self): string\n    return \"wrong\"\n  end\nend",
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
        &[
            (first, "export let first = 1"),
            (second, "export let second = 2"),
        ],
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
        compile_source_with_diagnostics("import \"broken\"", Some(&modules), OptLevel::default())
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
    let root = parse("import \"x\"");
    let identity_errors = ModuleGraph::resolve(
        &RootCollisionProvider {
            collision: RootCollision::Identity,
        },
        stable_module_id("root:<root>"),
        &root,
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
        stable_module_id("root:<root>"),
        &root,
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
            "export task broken(): int\n  let bad: int = \"not an int\"\n  return bad\nend",
        ),
        (
            "broken_b",
            "import \"broken_a\"\nexport task also_broken(): string\n  let also_bad: string = 42\n  return also_bad\nend",
        ),
    ]);
    let error = mora::pipeline::check_source("import \"broken_b\"", Some(&modules))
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
    let graph = ModuleGraph::from_sources(&[
        (
            "observed",
            "export trait Observed\n  task observe(self): int\n    return perform io()\n  end\nend",
        ),
        (
            "targets",
            "import \"observed\"\n\
             export trait Child: Observed\nend\n\
             export struct Target\nend\n\
             export impl Child for Target\nend\n\
             export struct Override\nend\n\
             export impl Child for Override\n  task observe(self): int ! pure\n    return 1\n  end\nend",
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
            "effect Probe(): string\n\
             export trait Parent\n  task describe(self): string ! Probe\n    return perform Probe()\n  end\nend",
        ),
        (
            "effecting",
            "import \"parent\"\n\
             export trait Child: Parent\nend\n\
             export struct Point\nend\n\
             export impl Child for Point\nend\n\
             export task describe_point(): string ! pure\n  let point = Point()\n\
  return point.describe()\nend",
        ),
    ]);
    let error = mora::pipeline::check_source("import \"effecting\"", Some(&modules))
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
    let module = "export macro answer()\n  42\nend\n\
                  export task produce()\n  return answer()\nend";
    let modules = virtual_modules(&[("macro_projection", module)]);
    let graph = ModuleGraph::from_sources(&[("macro_projection", module)])
        .expect("graph with a macro-dependent export must resolve");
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
        "import \"macro_projection\"\nlet value: string = produce()\n",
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
        ("offset_macro", "export macro OFFSET()\n  0\nend"),
        (
            "renamed_exports",
            "import \"offset_macro\"\n\
             export let OFFSET = 40\n\
             export task len(): int\n  return 42\nend",
        ),
    ]);
    let graph = ModuleGraph::from_sources(&[
        ("offset_macro", modules["offset_macro"].as_str()),
        ("renamed_exports", modules["renamed_exports"].as_str()),
    ])
    .expect("graph with renamed public exports must resolve");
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
        "import \"renamed_exports\"\nlet value: int = OFFSET\nvalue\n",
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
                source.push_str(&format!("import \"d{dependency}\"\n"));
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
    let root = parse("import \"d0\"");
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let result = ModuleGraph::resolve(&provider, stable_module_id("root:<root>"), &root);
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
