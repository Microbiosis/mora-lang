//! Contracts for nullable dict indexing and static dict method dispatch.

use std::sync::Arc;

use mora::common::types::Type;
use mora::hir::{HirProgram, HirStmtKind, NodeIdGen, parse_hir};
use mora::runtime::value::Value;
use mora::runtime::vm::execute_program;
use mora::test_support::pipeline::{compile_and_opt, runtime, type_errors};
use mora::typeck::core::{CoreCheckOutput, check_program};

fn infer(source: &str) -> (CoreCheckOutput, HirProgram) {
    let mut ids = NodeIdGen::new();
    let program = parse_hir(source, &mut ids)
        .unwrap_or_else(|errors| panic!("HIR lowering failed: {errors:?}"));
    let output = check_program(&program);
    (output, program)
}

fn let_value_type(output: &CoreCheckOutput, program: &HirProgram, index: usize) -> Type {
    let HirStmtKind::Let { value, .. } = &program.stmts[index].kind else {
        panic!("statement {index} is not a let binding");
    };
    output
        .results
        .expr_type(value.as_ref().expect("let value").id())
        .cloned()
        .expect("let value must have a type conclusion")
}

fn messages(errors: &[mora::common::type_error::TypeError]) -> Vec<String> {
    errors.iter().map(|error| error.message.clone()).collect()
}

fn run(source: &str) -> Result<Value, String> {
    let (program, errors) = compile_and_opt(source, None).map_err(|error| error.to_string())?;
    assert!(errors.is_empty(), "unexpected type errors: {:?}", errors);
    execute_program(Arc::new(program), &mut runtime())
        .map(|(value, _)| value)
        .map_err(|error| error.to_string())
}

#[test]
fn dict_index_is_nullable_and_invalid_dimensions_are_static_errors() {
    let (output, program) = infer("let d = {a: 1}\nlet v = d[\"a\"]\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        let_value_type(&output, &program, 1),
        Type::Union(vec![Type::Int, Type::Nil])
    );

    let errors = type_errors("let t = Tensor::zeros([0])\n").expect("source must lower");
    assert!(
        messages(&errors)
            .iter()
            .any(|message| message.contains("dimension") && message.contains(">= 1")),
        "zero dimensions must be rejected statically: {errors:?}"
    );
}

#[test]
fn dict_index_is_optional_for_representative_key_and_value_types() {
    for (source, value) in [
        ("let d = {a: 1}\nlet v = d[\"a\"]\n", Type::Int),
        (
            "let d: dict<string, string> = {a: \"x\"}\nlet v = d[\"a\"]\n",
            Type::String,
        ),
        (
            "let d: dict<string, bool> = {a: true}\nlet v = d[\"a\"]\n",
            Type::Bool,
        ),
    ] {
        let (output, program) = infer(source);
        assert!(output.errors.is_empty(), "{source}: {:?}", output.errors);
        assert_eq!(
            let_value_type(&output, &program, 1),
            Type::Union(vec![value, Type::Nil]),
            "{source}"
        );
    }
}

#[test]
fn dict_index_annotation_requires_optional_value() {
    let bare =
        type_errors("let d = {a: 1}\nlet v: int = d[\"a\"]\nv\n").expect("source must lower");
    assert!(
        messages(&bare)
            .iter()
            .any(|message| message.contains("nil")),
        "a bare value annotation must reject a possibly missing key: {bare:?}"
    );

    let optional =
        type_errors("let d = {a: 1}\nlet v: int | nil = d[\"a\"]\nv\n").expect("source must lower");
    assert!(
        optional.is_empty(),
        "optional annotation must pass: {optional:?}"
    );
}

#[test]
fn unknown_dict_method_is_rejected_with_available_method_guidance() {
    let (output, _) = infer("let d = {a: 1}\nd.bogus()\n");
    let diagnostics = messages(&output.errors);
    assert!(
        diagnostics.iter().any(|message| {
            message.contains("unknown method '.bogus()'")
                && message.contains("dict<string, int>")
                && message.contains("available methods:")
        }),
        "unknown dict methods need receiver and available-method guidance: {diagnostics:?}"
    );
    for method in ["get", "set", "remove", "keys", "values", "len", "json"] {
        assert!(
            diagnostics.iter().any(|message| message.contains(method)),
            "available-method guidance must include {method}: {diagnostics:?}"
        );
    }
}

#[test]
fn explicitly_dynamic_dict_key_dispatch_still_runs() {
    let source = "let ops: dict<any, any> = {\"add\": fn(a, b) { a + b }}\nops.add(2, 3)\n";
    let (output, _) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        run(source).expect("dynamic dict dispatch must run"),
        Value::Int(5)
    );
}

#[test]
fn nullable_dict_receiver_requires_explicit_narrowing() {
    for source in [
        "let d = {a: 1}\nd[\"zz\"].len()\n",
        "let d = {a: {x: 1}}\nd[\"a\"].len()\n",
    ] {
        let (output, _) = infer(source);
        let diagnostics = messages(&output.errors);
        assert!(
            diagnostics
                .iter()
                .any(|message| { message.contains("unknown method") && message.contains("nil") }),
            "optional dict reads must not dispatch through nil: {source}: {diagnostics:?}"
        );
    }

    let guarded = "let d = {a: {x: 1}}\nlet v = d[\"a\"]\nif v != nil { v.len() } else { 0 }\n";
    let errors = type_errors(guarded).expect("source must lower");
    assert!(
        errors.is_empty(),
        "an explicit non-nil guard must permit dict method dispatch: {errors:?}"
    );
    assert_eq!(
        run(guarded).expect("guarded dict read must run"),
        Value::Int(1)
    );
}

#[test]
fn unknown_methods_on_optional_concrete_members_fail_statically() {
    for source in [
        "let d: dict<string, dict<string, int>> = {a: {x: 1}}\nd[\"a\"].bogus()\n",
        "let v: int | nil = 1\nv.bogus()\n",
    ] {
        let (output, _) = infer(source);
        let diagnostics = messages(&output.errors);
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("unknown method")),
            "unknown methods on optional concrete members must fail statically: {source}: {diagnostics:?}"
        );
    }
}

#[test]
fn dict_index_and_get_share_the_nullable_read_rule() {
    let dict = Type::Dict(Box::new(Type::String), Box::new(Type::Int));
    let expected = Type::Union(vec![Type::Int, Type::Nil]);
    assert_eq!(
        mora::typeck::builtin_methods::builtin_method_type(
            &dict,
            "get",
            &mut mora::typeck::solver::HMInference::new()
        ),
        Some(expected.clone())
    );
    assert_eq!(
        mora::typeck::methods::method_signature(&dict, "get")
            .expect("dict get signature")
            .return_type,
        expected.clone()
    );
    let dynamic = Type::Dict(Box::new(Type::String), Box::new(Type::Any));
    assert_eq!(
        mora::typeck::builtin_methods::builtin_method_type(
            &dynamic,
            "get",
            &mut mora::typeck::solver::HMInference::new()
        ),
        Some(Type::Any)
    );
    assert_eq!(
        mora::typeck::methods::method_signature(&dynamic, "get")
            .expect("dynamic dict get signature")
            .return_type,
        Type::Any
    );
    let (output, program) = infer("let d = {a: 1}\nlet v = d[\"a\"]\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(let_value_type(&output, &program, 1), expected);
}

#[test]
fn static_dict_value_any_does_not_enable_key_dispatch() {
    let (output, _) = infer("let d: dict<string, any> = {a: 1}\nd.bogus()\n");
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("unknown method '.bogus()'")),
        "only an explicitly dynamic key set may dispatch arbitrary keys: {:?}",
        output.errors
    );
}
