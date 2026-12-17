//! M1-2: nested lvalue place assignment updates leaves and writes back ancestors.

use std::sync::Arc;

use mora::runtime::value::Value;
use mora::runtime::vm::execute_program;
use mora::test_support::pipeline;

#[test]
fn nested_place_assignment_preserves_parents_and_updates_nested_leaves() {
    let source = r#"
struct Inner { v: int }
struct Outer { inner: Inner }
let mut outer = Outer(inner = Inner(v = 1))
outer.inner.v = 2
let mut arr = [Outer(inner = Inner(v = 3))]
arr[0].inner.v = 4
outer.inner.v * 10 + arr[0].inner.v
"#;
    let mut core = pipeline::runtime();
    let (prog, warnings) = pipeline::compile(source).expect("compile nested place program");
    assert!(warnings.is_empty(), "unexpected type errors: {warnings:?}");
    let (val, _) =
        execute_program(Arc::new(prog), &mut core).expect("execute nested place program");
    assert_eq!(val, Value::Int(24));
}
