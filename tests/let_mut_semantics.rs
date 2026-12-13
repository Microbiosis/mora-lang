//! ADR §5/§10 contracts for mutable bindings and place assignment.

use std::sync::Arc;

use mora::runtime::vm::{execute_program, run_main_task};
use mora::test_support::pipeline;

fn type_errors(source: &str) -> Vec<mora::common::type_error::TypeError> {
    let (_program, errors) = pipeline::compile(source).expect("compile mutability probe");
    errors
}

fn run(source: &str) -> mora::runtime::value::Value {
    let (program, errors) = pipeline::compile(source).expect("compile mutability probe");
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    let program = Arc::new(program);
    let mut core = pipeline::runtime();
    let (_last, globals) =
        execute_program(Arc::clone(&program), &mut core).expect("execute mutability probe");
    run_main_task(program, globals, &mut core).expect("run mutability probe")
}

#[test]
fn mutable_local_field_and_index_assignment_execute() {
    let source = r#"struct Point {
  x: int
}
fn main() {
  let mut local = 1
  local = 2
  let mut point = Point(x = 3)
  point.x = 4
  let mut values = [5, 6]
  values[0] = 7
  local + point.x + values[0]
}
"#;
    assert_eq!(run(source), mora::runtime::value::Value::Int(13));
}

#[test]
fn immutable_local_assignment_is_a_structured_compile_error() {
    let errors = type_errors("fn main() {\n  let x = 1\n  x = 2\n  x\n}\n");
    let error = errors
        .iter()
        .find(|error| error.message.contains("immutable"))
        .unwrap_or_else(|| panic!("expected immutable-binding diagnostic, got {errors:?}"));
    assert_eq!(error.line, 3, "{error:?}");
    assert!(
        error
            .expected
            .as_deref()
            .is_some_and(|expected| expected.contains("mutable")),
        "{error:?}"
    );
}

#[test]
fn immutable_field_and_index_roots_are_rejected() {
    for source in [
        "struct Point {\n  x: int\n}\nfn main() {\n  let p = Point(x = 1)\n  p.x = 2\n  p.x\n}\n",
        "fn main() {\n  let xs = [1, 2]\n  xs[0] = 3\n  xs[0]\n}\n",
    ] {
        let errors = type_errors(source);
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("immutable")),
            "expected immutable-root diagnostic for {source}: {errors:?}"
        );
    }
}

#[test]
fn index_and_field_assignment_enforce_projected_types() {
    for (source, expected) in [
        (
            "fn main() {\n  let mut xs = [1, 2]\n  xs[0] = \"wrong\"\n  xs[0]\n}\n",
            "expected int, got string",
        ),
        (
            "struct Point {\n  x: int\n}\nfn main() {\n  let mut p = Point(x = 1)\n  p.x = \"wrong\"\n  p.x\n}\n",
            "expected int, got string",
        ),
        (
            "fn main() {\n  let mut d = { a: 1 }\n  d[\"a\"] = \"wrong\"\n  d[\"a\"]\n}\n",
            "expected int, got string",
        ),
    ] {
        let errors = type_errors(source);
        assert!(
            errors.iter().any(|error| error.message.contains(expected)),
            "expected projected assignment diagnostic {expected:?} for {source}: {errors:?}"
        );
    }
}
