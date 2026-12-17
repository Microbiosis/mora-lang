//! M1-1: first-class tuple values, multi-value returns, destructuring and projection.

use std::sync::Arc;

use mora::runtime::value::Value;
use mora::runtime::value::json::value_to_json;
use mora::runtime::vm::execute_program;
use mora::test_support::pipeline;

fn eval(src: &str) -> Value {
    let mut core = pipeline::runtime();
    let (prog, _warnings) = pipeline::compile(src).expect("compile tuple program");
    let (val, _) = execute_program(Arc::new(prog), &mut core).expect("execute tuple program");
    val
}

#[test]
fn m1_1_tuple_construction_projection_multi_return_and_pattern_match() {
    let val =
        eval("fn pair() -> (int, int) {\n  return (1, 2)\n}\nlet (a, b) = pair()\na * 10 + b");
    assert_eq!(
        val,
        Value::Int(12),
        "multi-return destructuring must produce 12"
    );

    let indexed = eval("let t = (3, 4)\nt[1]");
    assert_eq!(
        indexed,
        Value::Int(4),
        "tuple projection must select element 1"
    );

    let tuple = Value::Tuple(vec![Value::Int(1), Value::String("x".to_string())].into());
    assert_eq!(format!("{tuple}"), "(1, x)");
    assert_eq!(value_to_json(&tuple), "[1,\"x\"]");
    assert_eq!(
        tuple,
        Value::Tuple(vec![Value::Int(1), Value::String("x".to_string())].into())
    );

    let errors = pipeline::type_errors("let (a, b) = [1, 2]\na").expect("collect type errors");
    assert!(
        !errors.is_empty(),
        "tuple destructuring must reject a list value"
    );

    let list_match = eval(
        "fn classify(x: any) -> int {\n  match x {\n    (a, b) -> a + b\n    _ -> 0\n  }\n}\nclassify([1, 2])",
    );
    assert_eq!(
        list_match,
        Value::Int(0),
        "tuple pattern must not match a list"
    );
}
