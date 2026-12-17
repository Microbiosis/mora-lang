//! Contract tests for compile-time hygienic macro expansion over owned HIR.

use std::collections::HashSet;
use std::sync::Arc;

use mora::common::diagnostic::Severity;
use mora::common::ids::SourceId;
use mora::common::types::EffectRow;
use mora::hir::{ExpansionId, HirChildRef, HirExprKind, HirProgram, NodeIdGen, parse_hir};
use mora::r#macro::{MAX_RECURSION_DEPTH, expand_macros};
use mora::mir::control::{BuiltinFnId, OptLevel};
use mora::runtime::value::Value;
use mora::runtime::vm::execute_program;
use mora::test_support::TestModuleSyntaxProjection;
use mora::typeck::elaborate::elaborate;
use mora::typeck::modules::VirtualModules;
use mora::typeck::modules::graph::ModuleGraph;

fn expand(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    expand_macros(
        parse_hir(source, &mut ids).expect("fixture must lower"),
        &mut ids,
    )
    .expect("fixture must expand")
}

fn check(
    source: &str,
) -> Result<mora::hir::TypedHirProgram, Vec<mora::common::type_error::TypeError>> {
    elaborate(expand(source), None)
}

fn run(source: &str) -> Value {
    run_with_modules(source, None)
}

fn run_with_modules(source: &str, modules: Option<&VirtualModules>) -> Value {
    let compiled = mora::pipeline::compile_source(source, modules, OptLevel::None)
        .unwrap_or_else(|error| panic!("fixture must compile: {error}"));
    let (entry, modules) = compiled.into_runtime_parts();
    let mut runtime = mora::test_support::pipeline::runtime().with_precompiled_modules(modules);
    execute_program(Arc::new(entry), &mut runtime)
        .map(|(value, _)| value)
        .unwrap_or_else(|error| panic!("fixture must run: {error}"))
}

fn generated_ids(program: &HirProgram) -> HashSet<u32> {
    program
        .walk()
        .filter(|node| node.span().expansion.is_some())
        .map(|node| node.id().get())
        .collect()
}

fn expansion_ids(program: &HirProgram) -> Vec<ExpansionId> {
    program.expansions.iter().map(|(id, _)| id).collect()
}

#[test]
fn macro_expansion_is_hygienic_and_preserves_call_site_backtrace() {
    let source = "macro m(x) {\n  x + 1\n}\nlet x = 40\nlet y = m(x + 1)\ny\n";
    let program = expand(source);
    assert!(
        program.diagnostics().is_empty(),
        "{:?}",
        program.diagnostics()
    );
    assert_eq!(program.expansions.len(), 1);
    let frame = program
        .expansions
        .get(expansion_ids(&program)[0])
        .expect("expansion frame");
    assert_eq!(frame.macro_name, "m");
    assert_eq!(frame.call_site.start(), source.find("(x + 1)").unwrap());
    assert_eq!(frame.def_site.start(), source.find("macro m").unwrap());
    assert_eq!(frame.call_site.source_id(), frame.def_site.source_id());
    assert_ne!(frame.call_site.source_id(), SourceId::new(0));
    assert_eq!(frame.parent, None);
    assert!(!generated_ids(&program).is_empty());
    assert_eq!(run(source), Value::Int(42));
}

#[test]
fn parameter_substitution_and_fresh_node_id_allocation_are_deterministic() {
    let source =
        "macro add(a, b) {\n  a + b\n}\nlet one = add(1, 2)\nlet two = add(3, 4)\none + two\n";
    let mut ids = NodeIdGen::new();
    let parsed = parse_hir(source, &mut ids).expect("fixture must lower");
    let original_ids: HashSet<_> = parsed.walk().map(|node| node.id().get()).collect();
    let allocated_before = ids.allocated();
    let program = expand_macros(parsed, &mut ids).expect("fixture must expand");
    let generated = generated_ids(&program);
    assert_eq!(program.expansions.len(), 2);
    assert!(
        generated.is_disjoint(&original_ids),
        "expanded nodes need fresh ids"
    );
    assert_eq!(
        generated.len(),
        generated.iter().copied().collect::<HashSet<_>>().len()
    );
    assert!(ids.allocated() > allocated_before);

    let literals: Vec<_> = program
        .walk()
        .filter_map(|node| match node {
            HirChildRef::Expr(expr) => match &expr.kind {
                HirExprKind::Literal(mora::common::Literal::Int(value, _)) => Some(*value),
                _ => None,
            },
            HirChildRef::Stmt(_) => None,
        })
        .collect();
    assert_eq!(literals, vec![1, 2, 3, 4]);
    assert!(
        program.walk().all(|node| !matches!(
            node,
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::Variable(name) if name == "a" || name == "b")
        )),
        "macro parameters must be substituted, not left as free variables"
    );

    let second = expand(source);
    let frame_names: Vec<_> = program
        .expansions
        .iter()
        .map(|(_, frame)| frame.macro_name.clone())
        .collect();
    let second_names: Vec<_> = second
        .expansions
        .iter()
        .map(|(_, frame)| frame.macro_name.clone())
        .collect();
    assert_eq!(frame_names, second_names);
    assert_eq!(run(source), Value::Int(10));
}

#[test]
fn caller_and_macro_binders_are_hygienic_in_both_directions() {
    let caller_source = "macro m(arg) {\n  let x = 100\n  arg + x\n}\nlet x = 41\nm(x)\n";
    assert_eq!(
        run(caller_source),
        Value::Int(141),
        "a macro-local binder must not capture the caller argument"
    );

    let local_source = "macro m() {\n  let x = 100\n  x\n}\nlet x = 41\nlet y = m()\nx\n";
    assert_eq!(run(local_source), Value::Int(41));

    let free_source = "macro m() {\n  x\n}\nlet x = 41\nm()\n";
    assert!(
        check(free_source).is_err(),
        "a macro-introduced free identifier must not capture a caller binding"
    );
}

#[test]
fn nested_macro_expansion_propagates_scope_and_parent_frames() {
    let source = "macro inner(x) {\n  x + 1\n}\nmacro outer(x) {\n  inner(x) * 2\n}\nouter(3)\n";
    let program = expand(source);
    assert_eq!(program.expansions.len(), 2);
    let ids = expansion_ids(&program);
    let outer = ids[0];
    let inner = ids[1];
    assert_eq!(
        program.expansions.get(inner).expect("inner frame").parent,
        Some(outer)
    );
    let backtrace = program.expansions.backtrace(inner);
    assert_eq!(backtrace.len(), 2);
    assert_eq!(backtrace[0].macro_name, "outer");
    assert_eq!(backtrace[1].macro_name, "inner");

    let inner_scope = program
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr) if expr.span.expansion == Some(inner) => expr.scopes.head(),
            HirChildRef::Stmt(stmt) if stmt.span.expansion == Some(inner) => stmt.scopes.head(),
            _ => None,
        })
        .expect("inner expansion scope");
    let outer_scope = program
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr) if expr.span.expansion == Some(outer) => expr.scopes.head(),
            HirChildRef::Stmt(stmt) if stmt.span.expansion == Some(outer) => stmt.scopes.head(),
            _ => None,
        })
        .expect("outer expansion scope");
    assert_eq!(
        program.macro_scopes.parent_of(inner_scope),
        Some(outer_scope)
    );
    assert_eq!(run(source), Value::Int(8));
}

#[test]
fn definition_site_and_call_site_spans_form_a_nested_backtrace() {
    let source = "macro inner() {\n  1\n}\nmacro outer() {\n  inner()\n}\nouter()\n";
    let program = expand(source);
    let inner = expansion_ids(&program)[1];
    let backtrace = program.expansions.backtrace(inner);
    assert_eq!(backtrace.len(), 2);
    assert_eq!(backtrace[0].macro_name, "outer");
    assert_eq!(
        backtrace[0].call_site.start(),
        source.rfind("outer()").unwrap() + "outer".len()
    );
    assert_eq!(
        backtrace[0].def_site.start(),
        source.find("macro outer").unwrap()
    );
    assert_eq!(backtrace[1].macro_name, "inner");
    assert_eq!(
        backtrace[1].call_site.start(),
        source.find("  inner()").unwrap() + "  inner".len()
    );
    assert_eq!(
        backtrace[1].def_site.start(),
        source.find("macro inner").unwrap()
    );
    assert!(
        backtrace
            .iter()
            .all(|frame| frame.call_site.source_id() != SourceId::new(0))
    );
}

#[test]
fn recursion_limit_failure_has_structured_diagnostics() {
    let source = "macro recurse() {\n  recurse()\n}\nrecurse()\n";
    let mut ids = NodeIdGen::new();
    let errors = expand_macros(
        parse_hir(source, &mut ids).expect("fixture must lower"),
        &mut ids,
    )
    .err()
    .expect("recursive expansion must fail");
    assert!(
        errors.iter().any(|error| error.code == "E3202"),
        "{errors:?}"
    );
    let error = errors
        .iter()
        .find(|error| error.code == "E3202")
        .expect("E3202");
    assert_eq!(error.severity, Severity::Error);
    assert!(error.message.contains("recursion"));
    assert!(
        error
            .notes
            .iter()
            .any(|note| note.contains(&MAX_RECURSION_DEPTH.to_string()))
    );
    assert!(error.labels.iter().any(|label| label.primary));
    assert!(error.labels.iter().any(|label| !label.primary));
}

#[test]
fn unknown_macro_arity_and_type_errors_fail_at_compile_time() {
    assert!(
        mora::pipeline::compile_source("missing_macro()", None, OptLevel::None).is_err(),
        "an unknown macro-like call must not reach runtime"
    );

    let mut ids = NodeIdGen::new();
    let arity_source = "macro one(x) {\n  x\n}\none()\n";
    let errors = expand_macros(
        parse_hir(arity_source, &mut ids).expect("fixture must lower"),
        &mut ids,
    )
    .err()
    .expect("wrong macro arity must fail");
    assert!(
        errors.iter().any(|error| error.code == "E3201"),
        "{errors:?}"
    );

    assert!(
        check("macro bad(x) {\n  x + \"str\"\n}\nbad(1)\n").is_err(),
        "expanded macro bodies must be typechecked"
    );
}

#[test]
fn runtime_macro_symbols_remain_absent_from_compiled_programs() {
    let compiled = mora::pipeline::compile_source(
        "macro twice(x) {\n  x + x\n}\ntwice(21)\n",
        None,
        OptLevel::None,
    )
    .expect("macro program must compile");
    assert!(
        BuiltinFnId::from_name("macroexpand").is_none(),
        "the runtime macroexpand builtin must be absent"
    );
    assert!(
        compiled.control.functions.iter().all(|function| {
            function.name.is_none_or(|name| {
                let name = compiled.control.symbols.resolve(name);
                !name.starts_with("$mora_macro_") && !name.starts_with("macro ")
            })
        }),
        "compile-time macros must not become runtime macro functions"
    );
    assert!(run("macro twice(x) {\n  x + x\n}\ntwice(21)\n") == Value::Int(42));
}

#[test]
fn non_macro_program_identity_and_diagnostics_are_preserved() {
    let source = "let x = 1\nx + 2\n";
    let mut ids = NodeIdGen::new();
    let parsed = parse_hir(source, &mut ids).expect("fixture must lower");
    let before: Vec<_> = parsed.walk().map(|node| (node.id(), node.span())).collect();
    let program = expand_macros(parsed, &mut ids).expect("non-macro program must expand unchanged");
    let after: Vec<_> = program
        .walk()
        .map(|node| (node.id(), node.span()))
        .collect();
    assert_eq!(before, after);
    assert!(program.expansions.is_empty());
    assert!(program.macro_scopes.is_empty());
    assert_eq!(run(source), Value::Int(3));
}

#[test]
fn imported_macros_expand_across_transitive_module_graph() {
    let modules = VirtualModules::from([
        (
            "macro_base".to_string(),
            "pub macro add_one(x) {\n  x + 1\n}".to_string(),
        ),
        (
            "macro_chain".to_string(),
            "mod \"macro_base\"\npub macro add_two(x) {\n  add_one(add_one(x))\n}".to_string(),
        ),
    ]);
    let source = "mod \"macro_chain\"\nadd_two(40)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn macro_free_identifiers_use_the_definition_site_top_level_closure() {
    let source = "let x = 40\nmacro read_definition() {\n  x + 2\n}\nfn caller() -> int {\n  let x = 100\n  return read_definition()\n}\ncaller()\n";
    assert_eq!(run(source), Value::Int(42));
}

#[test]
fn macro_builtin_callees_do_not_capture_caller_local_bindings() {
    let source = "macro read_builtin() {\n  len([1])\n}\nfn caller() -> int {\n  let len = fn(x) { 100 }\n  return read_builtin()\n}\ncaller()\n";
    assert_eq!(run(source), Value::Int(1));
}

#[test]
fn imported_macro_free_identifiers_keep_their_definition_module_binding() {
    let modules = VirtualModules::from([(
        "macro_definitions".to_string(),
        "pub let OFFSET = 40\npub macro add_offset(x) {\n  x + OFFSET\n}".to_string(),
    )]);
    let source = "mod \"macro_definitions\"\nlet OFFSET = 100\nadd_offset(2)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn macro_diagnostics_keep_structure_and_traceability_in_production_boundaries() {
    let source = "macro inner(x) {\n  x\n}\nmacro outer() {\n  inner()\n}\nouter()\n";
    let error = mora::pipeline::compile_source_with_diagnostics(source, None, OptLevel::None)
        .expect_err("nested macro arity error must fail compilation");
    let mora::pipeline::PipelineError::Typeck(errors) = error else {
        panic!("macro diagnostics must use the production type diagnostic channel: {error:?}");
    };
    assert_eq!(errors.len(), 1, "{errors:?}");
    let diagnostic = errors[0]
        .diagnostic
        .as_ref()
        .expect("production type errors must retain the structured macro diagnostic");
    assert_eq!(diagnostic.code, "E3201");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(diagnostic.labels.iter().any(|label| label.primary));
    assert!(diagnostic.labels.iter().any(|label| !label.primary));
    assert!(
        diagnostic
            .labels
            .iter()
            .all(|label| label.span.source_id() != SourceId::new(0))
    );
    assert!(
        diagnostic
            .notes
            .iter()
            .any(|note| note.contains("expansion backtrace")),
        "{diagnostic:?}"
    );
    assert!(
        diagnostic.notes.iter().any(|note| note.contains("outer")),
        "{diagnostic:?}"
    );
    let rendered = mora::common::type_error::format_error(&errors[0]);
    assert!(rendered.contains("E3201"), "{rendered}");
    assert!(rendered.contains("macro definition"), "{rendered}");
    assert!(rendered.contains("outer"), "{rendered}");
    assert!(rendered.contains("expansion backtrace"), "{rendered}");

    let document = mora::lsp::server::DocumentState::for_test("file:///macro_error.mora", source);
    let diagnostic = document
        .tree
        .snapshot
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.contains("E3201"))
        .expect("LSP must publish the structured macro diagnostic");
    assert!(
        diagnostic.message.contains("macro definition"),
        "{diagnostic:?}"
    );
    assert!(diagnostic.message.contains("outer"), "{diagnostic:?}");
    assert!(
        diagnostic.message.contains("expansion backtrace"),
        "{diagnostic:?}"
    );

    let unified = mora::pipeline::compile_source(source, None, OptLevel::None)
        .expect_err("the unified pipeline error must retain macro diagnostics");
    let mora::pipeline::PipelineError::Typeck(errors) = unified else {
        panic!("macro diagnostics must use the pipeline type channel: {unified:?}");
    };
    assert_eq!(errors.len(), 1, "{errors:?}");
    let diagnostic = errors[0]
        .diagnostic
        .as_ref()
        .expect("macro diagnostic must retain its structured payload");
    assert_eq!(diagnostic.code, "E3201");
    assert!(
        diagnostic
            .notes
            .iter()
            .any(|note| note.contains("expansion backtrace"))
    );
}

#[test]
fn spawn_target_macro_calls_expand_before_typechecking_and_lowering() {
    let source = "macro worker(value) {\n  fn() {\n    return value + 1\n  }\n}\nlet h = spawn worker(41)\nh.join()\n";
    assert_eq!(run(source), Value::Int(42));
}

#[test]
fn total_expansion_budget_fails_closed_with_structured_diagnostics() {
    let source = format!(
        "macro identity(x) {{\n  x\n}}\n{}",
        "identity(1)\n".repeat(4_097)
    );
    let mut ids = NodeIdGen::new();
    let errors = expand_macros(
        parse_hir(&source, &mut ids).expect("budget fixture must lower"),
        &mut ids,
    )
    .err()
    .expect("expansion budget exhaustion must fail compilation");
    assert_eq!(errors.len(), 1, "{errors:?}");
    let error = &errors[0];
    assert_eq!(error.code, "E3204");
    assert_eq!(error.severity, Severity::Error);
    assert!(error.message.contains("4096"), "{error:?}");
    assert!(
        error
            .notes
            .iter()
            .any(|note| note.contains("4096") && note.contains("budget")),
        "{error:?}"
    );
    assert!(error.labels.iter().any(|label| label.primary));
    assert!(error.labels.iter().any(|label| !label.primary));
}

#[test]
fn exported_offset_name_survives_caller_deconfliction() {
    let modules = VirtualModules::from([(
        "macro_definitions".to_string(),
        "pub let OFFSET = 40\npub macro add_offset(x) {\n  x + OFFSET\n}".to_string(),
    )]);
    let source = "mod \"macro_definitions\"\npub let OFFSET = 100\nadd_offset(2)\n";
    let compiled = mora::pipeline::compile_source(source, Some(&modules), OptLevel::None)
        .expect("exported caller binding must compile alongside an imported macro");
    let offset_slot = compiled
        .control
        .globals
        .iter()
        .position(|meta| meta.exported && compiled.control.symbols.resolve(meta.sym) == "OFFSET")
        .expect("runtime module must export the original public OFFSET name");
    assert!(
        compiled.control.globals.iter().all(|meta| {
            !meta.exported
                || !compiled
                    .control
                    .symbols
                    .resolve(meta.sym)
                    .starts_with("$mora_caller_")
        }),
        "hygiene renames must not leak through runtime exports"
    );

    let (entry, modules) = compiled.into_runtime_parts();
    let mut runtime = mora::test_support::pipeline::runtime().with_precompiled_modules(modules);
    let (_, globals) = execute_program(Arc::new(entry), &mut runtime)
        .expect("program with a deconflicted export must run");
    let stored = match &globals.slots[offset_slot] {
        mora::runtime::vm::GlobalCell::Immutable(slot) => slot.get().cloned().unwrap_or(Value::Nil),
        mora::runtime::vm::GlobalCell::Mutable(slot) => slot.lock().clone(),
    };
    assert_eq!(stored, Value::Int(100));
}

#[test]
fn imported_macro_private_task_helper_remains_in_definition_closure() {
    let modules = VirtualModules::from([(
        "private_task_helper".to_string(),
        "fn helper(x: int) -> int {\n  return x + 1\n}\npub macro add_one(x) {\n  helper(x)\n}"
            .to_string(),
    )]);
    let source = "mod \"private_task_helper\"\nadd_one(41)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn imported_macro_private_value_producer_remains_in_definition_closure() {
    let modules = VirtualModules::from([(
        "private_value_helper".to_string(),
        "fn offset() -> int {\n  return 40\n}\npub macro add_offset(x) {\n  x + offset()\n}"
            .to_string(),
    )]);
    let source = "mod \"private_value_helper\"\nadd_offset(2)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn imported_macro_private_macro_helper_remains_in_definition_closure() {
    let modules = VirtualModules::from([(
        "private_macro_helper".to_string(),
        "macro helper(x) {\n  x + 1\n}\npub macro add_one(x) {\n  helper(x)\n}".to_string(),
    )]);
    let source = "mod \"private_macro_helper\"\nadd_one(41)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn top_level_builtin_shadowing_does_not_capture_macro_callees() {
    let source = "macro read_builtin() {\n  len([1])\n}\nlet len = fn(x) { 100 }\nread_builtin()\n";
    assert_eq!(run(source), Value::Int(1));
}

#[test]
fn caller_bindings_shadow_macro_names_without_expansion() {
    let source = "macro answer() {\n  42\n}\nlet answer = fn() { 7 }\nanswer()\n";
    assert_eq!(run(source), Value::Int(7));
}

#[test]
fn diamond_reexport_macro_shadowing_follows_import_order() {
    let modules = VirtualModules::from([
        (
            "c".to_string(),
            "pub macro choose() {\n  \"C\"\n}".to_string(),
        ),
        (
            "a".to_string(),
            "mod \"c\"\npub macro choose() {\n  \"A\"\n}".to_string(),
        ),
        ("b".to_string(), "mod \"c\"".to_string()),
    ]);
    let source = "mod \"a\"\nmod \"b\"\nchoose()\n";
    assert_eq!(
        run_with_modules(source, Some(&modules)),
        Value::String("C".to_string())
    );
}

#[test]
fn lsp_imported_macro_diagnostics_match_cli_structure() {
    let temp = mora::test_support::TempDir::new("lsp_imported_macro_diagnostics");
    let module_path = temp.path().join("macro_definitions.mora");
    std::fs::write(
        &module_path,
        "pub macro inner(x) {\n  x\n}\npub macro outer() {\n  inner()\n}",
    )
    .expect("write imported macro module");
    let import = module_path.to_string_lossy().replace('\\', "/");
    let source = format!("mod \"{import}\"\nouter()\n");

    let error = mora::pipeline::compile_source_with_diagnostics(&source, None, OptLevel::None)
        .expect_err("imported nested macro arity error must fail compilation");
    let mora::pipeline::PipelineError::Typeck(errors) = error else {
        panic!("imported macro diagnostics must use the type channel: {error:?}");
    };
    let cli = errors[0]
        .diagnostic
        .as_ref()
        .expect("CLI must retain the structured imported macro diagnostic");
    assert_eq!(cli.code, "E3201");
    assert!(cli.labels.iter().any(|label| label.primary));
    assert!(cli.labels.iter().any(|label| !label.primary));
    assert!(
        cli.notes
            .iter()
            .any(|note| note.contains("expansion backtrace"))
    );
    assert!(
        cli.notes.iter().any(|note| note.contains("outer")),
        "{cli:?}"
    );

    let document =
        mora::lsp::server::DocumentState::for_test("file:///macro_diagnostic_root.mora", source);
    let lsp = document
        .tree
        .snapshot
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.contains("E3201"))
        .expect("LSP must expand imported macros and publish E3201");
    assert!(lsp.message.contains("primary"), "{lsp:?}");
    assert!(lsp.message.contains("secondary"), "{lsp:?}");
    assert!(lsp.message.contains("macro definition"), "{lsp:?}");
    assert!(
        lsp.message.contains("expansion backtrace") && lsp.message.contains("outer"),
        "{lsp:?}"
    );
}

#[test]
fn nested_macro_environment_uses_later_import_wins() {
    let modules = VirtualModules::from([
        (
            "macro_a".to_string(),
            "pub macro choose() {\n  \"A\"\n}".to_string(),
        ),
        (
            "macro_c".to_string(),
            "pub macro choose() {\n  \"C\"\n}".to_string(),
        ),
        (
            "macro_b".to_string(),
            "mod \"macro_a\"\nmod \"macro_c\"\npub macro outer() {\n  choose()\n}".to_string(),
        ),
    ]);
    let source = "mod \"macro_b\"\nouter()\n";
    assert_eq!(
        run_with_modules(source, Some(&modules)),
        Value::String("C".to_string())
    );
}

#[test]
fn top_level_len_shadowing_keeps_the_definition_binding() {
    let source = "let len = fn(values) { 42 }\nmacro read_len() {\n  len([1])\n}\nlet len = fn(values) { 100 }\nread_len()\n";
    assert_eq!(run(source), Value::Int(42));
}

#[test]
fn macro_name_answer_shadowing_keeps_the_definition_value() {
    let source = "macro answer() {\n  42\n}\nlet answer = 7\nmacro read_answer() {\n  answer\n}\nread_answer()\n";
    assert_eq!(run(source), Value::Int(7));
}

#[test]
fn imported_macro_private_helpers_are_module_scoped() {
    let modules = VirtualModules::from([
        (
            "private_helper_a".to_string(),
            "fn helper() -> int {\n  return 41\n}\npub macro a_value() {\n  helper() + 1\n}"
                .to_string(),
        ),
        (
            "private_helper_b".to_string(),
            "fn helper() -> int {\n  return 100\n}\npub macro b_value() {\n  helper() + 2\n}"
                .to_string(),
        ),
    ]);
    let source = "mod \"private_helper_a\"\nmod \"private_helper_b\"\na_value() + b_value()\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(144));
}

#[test]
fn imported_macro_private_len_closure_tracks_the_renamed_binding() {
    let modules = VirtualModules::from([(
        "private_len_helper".to_string(),
        "fn len() -> int {\n  return 42\n}\npub macro answer() {\n  len()\n}".to_string(),
    )]);
    let source = "mod \"private_len_helper\"\nanswer()\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn imported_macro_exported_binding_stays_in_its_definition_module() {
    let modules = VirtualModules::from([
        (
            "offset_a".to_string(),
            "pub let OFFSET = 40\npub macro add_offset(x) {\n  x + OFFSET\n}".to_string(),
        ),
        ("offset_b".to_string(), "pub let OFFSET = 100".to_string()),
    ]);
    let source = "mod \"offset_a\"\nmod \"offset_b\"\nadd_offset(2)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn exported_captured_callable_keeps_its_public_contract() {
    let module =
        "pub fn helper(x: int) -> int {\n  return x + 1\n}\npub macro add_one(x) {\n  helper(x)\n}";
    let modules = VirtualModules::from([("callable_contract".to_string(), module.to_string())]);
    let graph = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[("callable_contract", module)],
    )
    .expect("graph with a captured exported callable must resolve");
    let symbols = graph
        .imported_symbols(graph.root())
        .expect("root imported symbols");
    assert_eq!(symbols.fn_arities.get("helper"), Some(&1));
    let spec = symbols
        .fn_param_specs
        .get("helper")
        .expect("public callable must retain its parameter spec");
    assert_eq!(spec.names, vec!["x".to_string()]);
    assert_eq!(
        symbols.fn_effect_rows.get("helper"),
        Some(&EffectRow::Empty)
    );

    mora::pipeline::compile_source_with_diagnostics(
        "mod \"callable_contract\"\nhelper(y=41)\n",
        Some(&modules),
        OptLevel::None,
    )
    .expect_err("the public callable must reject an unknown named argument");
}

#[test]
fn sequential_same_name_bindings_keep_definition_identity() {
    let source = "let x = 1\nmacro a() {\n  x\n}\nlet x = 2\nmacro b() {\n  x\n}\na() + b()\n";
    assert_eq!(run(source), Value::Int(3));
}

#[test]
fn imported_definition_site_binding_gets_module_local_closure() {
    let modules = VirtualModules::from([
        ("offset_d".to_string(), "pub let OFFSET = 40".to_string()),
        (
            "offset_a".to_string(),
            "mod \"offset_d\"\npub macro add_offset(x) {\n  x + OFFSET\n}".to_string(),
        ),
        (
            "offset_b".to_string(),
            "mod \"offset_a\"\npub let OFFSET = 100".to_string(),
        ),
    ]);
    let source = "mod \"offset_b\"\nadd_offset(2)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}

#[test]
fn imported_definition_site_binding_is_captured_through_private_macro_helper() {
    let modules = VirtualModules::from([
        ("offset_d".to_string(), "pub let OFFSET = 40".to_string()),
        (
            "offset_a".to_string(),
            "mod \"offset_d\"\nmacro helper() {\n  OFFSET\n}\npub macro add_offset(x) {\n  x + helper()\n}"
                .to_string(),
        ),
        (
            "offset_b".to_string(),
            "mod \"offset_a\"\npub let OFFSET = 100".to_string(),
        ),
    ]);
    let source = "mod \"offset_b\"\nadd_offset(2)\n";
    assert_eq!(run_with_modules(source, Some(&modules)), Value::Int(42));
}
