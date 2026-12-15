//! P6-5: compile-time type-directed `einsum` elaboration.

use std::sync::Arc;

use mora::common::type_error::TypeError;
use mora::runtime::value::Value;
use mora::runtime::vm;

fn typecheck_errors(src: &str) -> Vec<TypeError> {
    let (_, witnesses) = mora::test_support::pipeline::compile(src).expect("parse source");
    mora::test_support::pipeline::errors_of(&witnesses)
}

fn eval_checked(src: &str) -> Value {
    let (prog, witnesses) = mora::test_support::pipeline::compile(src).expect("parse source");
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(
        errs.is_empty(),
        "unexpected typecheck errors: {errs:?}\nsource:\n{src}"
    );
    let mut core = mora::test_support::pipeline::runtime();
    let (val, _) = vm::execute_program(Arc::new(prog), &mut core).expect("execute program");
    val
}

#[test]
fn p6_5_einsum_infers_shapes_and_executes() {
    let src = r#"
let a = Tensor::from_list([1.0, 2.0, 3.0, 4.0, 5.0, 6.0], "f64").reshape([2, 3])
let b = Tensor::from_list([1.0, 2.0, 3.0, 4.0, 5.0, 6.0], "f64").reshape([3, 2])
let c: Tensor<f64, [2, 2], cpu> = einsum("ij,jk->ik", a, b)
c.to_list()
"#;
    let value = eval_checked(src);
    assert_eq!(
        value,
        Value::List(
            vec![
                Value::List(vec![Value::Float(22.0), Value::Float(28.0)].into()),
                Value::List(vec![Value::Float(49.0), Value::Float(64.0)].into()),
            ]
            .into()
        )
    );

    let ad_src = r#"
let a = Tensor::from_list([1.0, 2.0, 3.0, 4.0, 5.0, 6.0], "f64").reshape([2, 3])
let b = Tensor::from_list([1.0, 0.0, 0.0, 1.0, 1.0, 1.0], "f64").reshape([3, 2])
let g = grad(fn(x: Tensor<f64, [2, 3], cpu>) { einsum("ij,jk->ik", x, b).sum() })(a)
g.to_list()
"#;
    assert_eq!(
        eval_checked(ad_src),
        Value::List(
            vec![
                Value::List(vec![Value::Float(1.0), Value::Float(1.0), Value::Float(2.0)].into()),
                Value::List(vec![Value::Float(1.0), Value::Float(1.0), Value::Float(2.0)].into()),
            ]
            .into()
        )
    );

    let dag_src = r#"
let a = Tensor::from_list([1.0, 2.0, 3.0, 4.0, 5.0, 6.0], "f64").reshape([2, 3])
let b = Tensor::from_list([1.0, 0.0, 0.0, 1.0, 1.0, 1.0], "f64").reshape([3, 2])
let fwd = trace_dag(fn(x: Tensor<f64, [2, 3], cpu>) { einsum("ij,jk->ik", x, b).sum() }, a).fuse()
let joint = fwd.autodiff()
let res = joint.run_multi(a)
res[0].to_list()
"#;
    assert_eq!(eval_checked(dag_src), Value::Float(30.0));

    let dot_src = r#"
let a = Tensor::from_list([1.0, 2.0, 3.0, 4.0, 5.0, 6.0], "f64").reshape([2, 3])
let b = Tensor::from_list([1.0, 0.0, 0.0, 1.0, 1.0, 1.0], "f64").reshape([3, 2])
trace_dag(fn(x: Tensor<f64, [2, 3], cpu>) { einsum("ij,jk->ik", x, b).sum() }, a).to_dot()
"#;
    let Value::String(dot) = eval_checked(dot_src) else {
        panic!("trace_dag dot report must be a string");
    };
    assert!(
        dot.contains("MatMul"),
        "einsum DAG must use canonical MatMul:\n{dot}"
    );
    assert!(
        dot.contains("Sum"),
        "einsum DAG must use canonical Sum:\n{dot}"
    );
}

#[test]
fn p6_5_einsum_handles_batched_attention_and_diagonal() {
    let src = r#"
let q = Tensor::ones([2, 3, 2, 4], "f64")
let k = Tensor::ones([2, 5, 2, 4], "f64")
let scores: Tensor<f64, [2, 2, 3, 5], cpu> = einsum("bshd,bkhd->bhsk", q, k)
let diag = Tensor::from_list([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0], "f64").reshape([3, 3])
let d: Tensor<f64, [3], cpu> = einsum("ii->i", diag)
[d.shape(), scores.shape(), d.to_list()]
"#;
    let value = eval_checked(src);
    assert_eq!(
        value,
        Value::List(
            vec![
                Value::List(vec![Value::Int(3)].into()),
                Value::List(
                    vec![Value::Int(2), Value::Int(2), Value::Int(3), Value::Int(5)].into()
                ),
                Value::List(vec![Value::Float(1.0), Value::Float(5.0), Value::Float(9.0)].into()),
            ]
            .into()
        )
    );

    let diag_ad = r#"
let x = Tensor::from_list([1.0, 2.0, 3.0, 4.0], "f64").reshape([2, 2])
grad(fn(d: Tensor<f64, [2, 2], cpu>) { einsum("ii->i", d).sum() })(x).to_list()
"#;
    assert_eq!(
        eval_checked(diag_ad),
        Value::List(
            vec![
                Value::List(vec![Value::Float(1.0), Value::Float(0.0)].into()),
                Value::List(vec![Value::Float(0.0), Value::Float(1.0)].into()),
            ]
            .into()
        )
    );

    let batched_dag = r#"
let q = Tensor::ones([2, 3, 2, 4], "f64")
let k = Tensor::ones([2, 5, 2, 4], "f64")
trace_dag(
  fn(a: Tensor<f64, [2, 3, 2, 4], cpu>, b: Tensor<f64, [2, 5, 2, 4], cpu>) {
    einsum("bshd,bkhd->bhsk", a, b).sum()
  },
  q,
  k
).to_dot()
"#;
    let Value::String(dot) = eval_checked(batched_dag) else {
        panic!("batched einsum trace_dag must return a dot string");
    };
    assert!(
        dot.contains("Transpose"),
        "batched einsum DAG must transpose:\n{dot}"
    );
    assert!(
        dot.contains("MatMul"),
        "batched einsum DAG must use MatMul:\n{dot}"
    );
}

#[test]
fn p6_5_einsum_ellipsis_and_static_rejections() {
    let ok = r#"
let a = Tensor::ones([2, 3, 4], "f64")
let b = Tensor::ones([2, 4, 5], "f64")
let c: Tensor<f64, [2, 3, 5], cpu> = einsum("...ij,...jk->...ik", a, b)
[c.shape()]
"#;
    let value = eval_checked(ok);
    assert_eq!(
        value,
        Value::List(
            vec![Value::List(
                vec![Value::Int(2), Value::Int(3), Value::Int(5)].into()
            )]
            .into()
        )
    );

    for (label, src, needle) in [
        (
            "malformed spec",
            "let a = Tensor::ones([2, 2], \"f64\")\nlet c = einsum(\"ij,jk\", a)\n",
            "InvalidEinsumSpec",
        ),
        (
            "unbound output",
            "let a = Tensor::ones([2, 2], \"f64\")\nlet c = einsum(\"ij->ik\", a)\n",
            "not bound",
        ),
        (
            "operand count",
            "let a = Tensor::ones([2, 2], \"f64\")\nlet c = einsum(\"ij,jk->ik\", a)\n",
            "operand count mismatch",
        ),
        (
            "rank mismatch",
            "let a = Tensor::ones([2, 2], \"f64\")\nlet c = einsum(\"ijk->i\", a)\n",
            "rank",
        ),
        (
            "contraction dim mismatch",
            "let a = Tensor::ones([2, 3], \"f64\")\nlet b = Tensor::ones([4, 2], \"f64\")\nlet c = einsum(\"ij,jk->ik\", a, b)\n",
            "Unsatisfied dimension constraint",
        ),
    ] {
        let errs = typecheck_errors(src);
        assert!(
            errs.iter().any(|e| e.message.contains(needle)),
            "[{label}] expected {needle:?}, got {errs:?}"
        );
    }
}
