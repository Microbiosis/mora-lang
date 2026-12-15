//! P6-3C/D: dimension `where` guards, bounded `fin<N>` indices, and static
//! `Tensor.split` / `Tensor.chunk` shape arithmetic.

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
fn p6_3c_tensor_split_and_chunk_shapes() {
    let ok_src = r#"
let x = Tensor::ones([2, 12, 4], "f32", "cpu")
let chunks = x.chunk(1, 3)
let parts = x.split(1, 3)
let first: Tensor<f32, [2, 4, 4], cpu> = chunks[0]
let last: Tensor<f32, [2, 4, 4], cpu> = parts[2]
[[chunks.len()], first.shape(), last.shape()]
"#;
    let val = eval_checked(ok_src);
    assert_eq!(
        val,
        Value::List(
            vec![
                Value::List(vec![Value::Int(3)].into()),
                Value::List(vec![Value::Int(2), Value::Int(4), Value::Int(4)].into()),
                Value::List(vec![Value::Int(2), Value::Int(4), Value::Int(4)].into()),
            ]
            .into()
        )
    );

    let symbolic_src = r#"
struct Splitter<const B: int, const S: int, const K: int> {
  tag: int
}

impl<const B: int, const S: int, const K: int> Splitter<B, S, K> {
  fn go(self, x: Tensor<f32, [B, S, 4], cpu>) -> list<Tensor<f32, [B, S / K, 4], cpu>> {
    return x.chunk(1, K)
  }
}
"#;
    assert!(
        typecheck_errors(symbolic_src).is_empty(),
        "symbolic split shape must equal B, S / K, 4"
    );

    for (label, src) in [
        (
            "non-divisible concrete extent",
            r#"
let x = Tensor::ones([2, 10, 4], "f32", "cpu")
let _ = x.chunk(1, 3)
"#,
        ),
        (
            "zero count",
            r#"
let x = Tensor::ones([2, 12, 4], "f32", "cpu")
let _ = x.split(1, 0)
"#,
        ),
        (
            "out-of-bounds axis",
            r#"
let x = Tensor::ones([2, 12, 4], "f32", "cpu")
let _ = x.chunk(9, 3)
"#,
        ),
    ] {
        let errs = typecheck_errors(src);
        assert!(!errs.is_empty(), "[{label}] expected static rejection");
    }
}
