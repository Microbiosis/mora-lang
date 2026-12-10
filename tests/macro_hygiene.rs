//! Contract tests for compile-time hygienic macro expansion over owned HIR.

use std::collections::HashSet;
use std::sync::Arc;

use mora::common::diagnostic::Severity;
use mora::common::ids::SourceId;
use mora::hir::{ExpansionId, HirChildRef, HirExprKind, HirProgram, NodeIdGen, parse_hir};
use mora::mir::control::{BuiltinFnId, OptLevel};
use mora::runtime::vm::execute_program;
use mora::typeck::elaborate::elaborate;
use mora::typeck::macros::{MAX_RECURSION_DEPTH, expand_macros};
use mora::value::Value;

fn expand(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    expand_macros(
        parse_hir(source, &mut ids).expect("fixture must lower"),
        &mut ids,
    )
    .expect("fixture must expand")
}

fn check(source: &str) -> Result<mora::hir::TypedHirProgram, Vec<mora::typeck::TypeError>> {
    elaborate(expand(source), None)
}

fn run(source: &str) -> Value {
    let compiled = mora::pipeline::compile_source(source, None, OptLevel::None)
        .unwrap_or_else(|error| panic!("fixture must compile: {error}"));
    let mut runtime = mora::runtime::CoreRuntime::default();
    execute_program(Arc::new(compiled.control), &mut runtime)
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
    let source = "macro m(x)\n  x + 1\nend\nlet x = 40\nlet y = m(x + 1)\ny\n";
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
        "macro add(a, b)\n  a + b\nend\nlet one = add(1, 2)\nlet two = add(3, 4)\none + two\n";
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
    let caller_source = "macro m(arg)\n  let x = 100\n  arg + x\nend\nlet x = 41\nm(x)\n";
    assert_eq!(
        run(caller_source),
        Value::Int(141),
        "a macro-local binder must not capture the caller argument"
    );

    let local_source = "macro m()\n  let x = 100\n  x\nend\nlet x = 41\nlet y = m()\nx\n";
    assert_eq!(run(local_source), Value::Int(41));

    let free_source = "macro m()\n  x\nend\nlet x = 41\nm()\n";
    assert!(
        check(free_source).is_err(),
        "a macro-introduced free identifier must not capture a caller binding"
    );
}

#[test]
fn nested_macro_expansion_propagates_scope_and_parent_frames() {
    let source = "macro inner(x)\n  x + 1\nend\nmacro outer(x)\n  inner(x) * 2\nend\nouter(3)\n";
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
    let source = "macro inner()\n  1\nend\nmacro outer()\n  inner()\nend\nouter()\n";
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
    let source = "macro recurse()\n  recurse()\nend\nrecurse()\n";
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
    let arity_source = "macro one(x)\n  x\nend\none()\n";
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
        check("macro bad(x)\n  x + \"str\"\nend\nbad(1)\n").is_err(),
        "expanded macro bodies must be typechecked"
    );
}

#[test]
fn runtime_macro_symbols_remain_absent_from_compiled_programs() {
    let compiled = mora::pipeline::compile_source(
        "macro twice(x)\n  x + x\nend\ntwice(21)\n",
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
    assert!(run("macro twice(x)\n  x + x\nend\ntwice(21)\n") == Value::Int(42));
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
