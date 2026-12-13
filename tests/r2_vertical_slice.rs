//! End-to-end acceptance gate for the R2 frontend type-system slice.

use std::collections::BTreeSet;
use std::process::Command;
use std::sync::Arc;

use mora::common::types::{Type, TypeArena};
use mora::hir::{
    HirChildRef, HirExprKind, HirProgram, HirStmtKind, NodeIdGen, expression_count,
    expression_nodes, parse_hir,
};
use mora::mir::control::lower::lower_typed;
use mora::mir::control::{OptLevel, verify_program};
use mora::runtime::value::Value;
use mora::runtime::vm::{execute_program, run_main_task};
use mora::test_support::pipeline::{runtime, type_errors};
use mora::typeck::core::Checker;
use mora::typeck::elaborate::{analyze_for_lsp, elaborate};
use mora::typeck::hir_hm::infer_program;
use mora::typeck::lint::any_density::{AnyCensus, AnyDensityConfig};

fn parse(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("parse failed: {errors:?}"))
}

fn elaborate_source(source: &str) -> mora::hir::TypedHirProgram {
    elaborate(parse(source), None).unwrap_or_else(|errors| panic!("typecheck failed: {errors:?}"))
}

fn binding_type(source: &str, name: &str) -> Type {
    mora::test_support::pipeline::binding_types(source)
        .unwrap_or_else(|error| panic!("binding type inference failed: {error}"))
        .into_iter()
        .find(|(candidate, _)| candidate == name)
        .unwrap_or_else(|| panic!("missing binding {name}"))
        .1
}

fn let_value_type(
    output: &mora::typeck::hir_hm::HirInferOutput,
    program: &HirProgram,
    index: usize,
) -> Type {
    let HirStmtKind::Let { value, .. } = &program.stmts[index].kind else {
        panic!("statement {index} is not a let binding");
    };
    output
        .results
        .expr_type(value.as_ref().expect("let value").id())
        .cloned()
        .expect("let value must have a type conclusion")
}

fn run(source: &str) -> Value {
    let compiled = mora::pipeline::compile_source(source, None, OptLevel::default())
        .unwrap_or_else(|error| panic!("compile failed: {error}\n{source}"));
    verify_program(&compiled.control).expect("compiled ControlProgram must verify");
    let (entry, modules) = compiled.into_runtime_parts();
    let mut runtime = runtime().with_precompiled_modules(modules);
    let program = Arc::new(entry);
    let (value, globals) =
        execute_program(Arc::clone(&program), &mut runtime).expect("execute program");
    run_main_task(program, globals, &mut runtime).expect("run main task");
    value
}

fn run_defect_probe_gates() {
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "test",
            "--locked",
            "--offline",
            "--test",
            "defect_probe_gates",
            "--",
            "--test-threads=1",
        ])
        .output()
        .expect("run the repository defect-probe gate");
    assert!(
        output.status.success(),
        "defect-probe gate failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn r2_slice_passes_static_numeric_label_dict_and_format_gates() {
    run_defect_probe_gates();

    let identity_source = "let id = fn(x) { x }\nlet a = id(1)\na\n";
    let string_identity_source = "let id = fn(x) { x }\nlet b = id(\"s\")\nb\n";
    let identity = elaborate_source(identity_source);
    assert_eq!(binding_type(identity_source, "a"), Type::Int);
    assert_eq!(binding_type(string_identity_source, "b"), Type::String);
    assert!(
        identity
            .results()
            .producer_census()
            .values()
            .all(|evidence| evidence.callsites > 0)
    );
    for (id, _) in expression_nodes(identity.program()) {
        assert!(
            identity.results().expr_type(id).is_some(),
            "every typed expression needs a conclusion"
        );
    }

    let checker_hir = parse("let values = [1, 2]\n");
    let list = checker_hir
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr) if matches!(expr.kind, HirExprKind::List(_)) => Some(expr),
            _ => None,
        })
        .expect("list expression");
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::List(Box::new(Type::Int)));
    let mut checker = Checker::new(&mut arena);
    let checked = checker
        .check(list, expected)
        .expect("bidirectional list check");
    assert_eq!(checker.resolve(checked), &Type::List(Box::new(Type::Int)));

    let lossless_source = "let d = {a: 1}\nlet v = d[\"a\"]\n'outer: loop { break 'outer }\nv\n";
    let cst = mora::syntax::parse(lossless_source);
    assert_eq!(cst.to_text(), lossless_source);
    let hir = parse(lossless_source);
    let nodes = expression_nodes(&hir);
    assert_eq!(nodes.len(), expression_count(&hir));
    let unique: BTreeSet<_> = nodes.iter().map(|(id, _)| *id).collect();
    assert_eq!(unique.len(), nodes.len());
    assert!(
        hir.walk()
            .all(|node| node.span().source_span.source_id().get() != 0),
        "HIR nodes must retain their CST source identity"
    );
    let mut first_ids = NodeIdGen::new();
    let mut second_ids = NodeIdGen::new();
    let first = first_ids.alloc();
    let second = second_ids.alloc();
    assert_ne!(first, second);

    let method = elaborate_source("let upper = \"r2\".upper()\nupper\n");
    let control = lower_typed(&method, method.results()).expect("resolved method must lower");
    verify_program(&control).expect("resolved method ControlProgram must verify");
    let mut missing = elaborate_source("let upper = \"r2\".upper()\nupper\n");
    mora::test_support::clear_lowering_conclusion(&mut missing, "method_resolutions");
    let error = lower_typed(&missing, missing.results())
        .expect_err("missing method resolution must fail closed");
    assert!(error.message().contains("method_resolutions"), "{error}");

    assert!(elaborate(parse("let x = 1e19 as int\nx\n"), None).is_err());
    assert_eq!(
        binding_type("let x = 1.9 as int\nx\n", "x"),
        Type::Result_(Box::new(Type::Int), Box::new(Type::CastError))
    );
    let lint_source = "fn convert(x: float) -> int {\n  return x.to_int()\n}\nconvert(1.9)\n";
    let lint_hir = parse(lint_source);
    let (_, errors, diagnostics) = analyze_for_lsp(&lint_hir, None);
    assert!(
        errors.is_empty(),
        "unexpected lint fixture errors: {errors:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "L3001"
                && diagnostic.severity == mora::common::diagnostic::Severity::Warning),
        "missing L3001 warning: {diagnostics:?}"
    );

    assert_eq!(
        run("'outer: loop { loop { break 'outer } }\n7\n"),
        Value::Int(7)
    );

    let dict_source = "let d = {a: 1}\nlet v = d[\"a\"]\n";
    let dict_hir = parse(dict_source);
    let dict_output = infer_program(&dict_hir);
    assert!(dict_output.errors.is_empty(), "{:?}", dict_output.errors);
    assert_eq!(
        let_value_type(&dict_output, &dict_hir, 1),
        Type::Union(vec![Type::Int, Type::Nil])
    );
    let unknown_output = infer_program(&parse("let d = {a: 1}\nd.bogus()\n"));
    assert!(
        unknown_output.errors.iter().any(|error| {
            error.message.contains("unknown method '.bogus()'")
                && error.message.contains("available methods:")
        }),
        "missing static dict-method diagnostic: {:?}",
        unknown_output.errors
    );

    let invalid_dimension =
        type_errors("let t = Tensor::zeros([0])\n").expect("lower dimension fixture");
    assert!(
        invalid_dimension
            .iter()
            .any(|error| error.message.contains("dimension") && error.message.contains(">= 1")),
        "zero dimension must fail statically: {invalid_dimension:?}"
    );
    let positive_dimension =
        type_errors("let t = Tensor::ones([2, 3])\n").expect("lower positive dimension fixture");
    assert!(positive_dimension.is_empty(), "{positive_dimension:?}");

    let census = AnyCensus::run(env!("CARGO_MANIFEST_DIR"), None).expect("repository Any census");
    assert!(!census.occurrences.is_empty());
    assert!(
        census
            .occurrences
            .iter()
            .all(|occurrence| occurrence.classification.is_some())
    );
    assert!(census.lint(&AnyDensityConfig::default()).is_empty());

    let formatted = mora::syntax::format::format_document("let x=--1\n");
    assert_eq!(formatted, "let x = - -1\n");
    assert_eq!(
        formatted,
        mora::syntax::format::format_document("let x = - -1\n")
    );
}
