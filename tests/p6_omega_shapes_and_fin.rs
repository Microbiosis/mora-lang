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

#[test]
fn p6_3d_fin_bounded_indices() {
    let ok_src = r#"
let a: fin<4> = fin<4>(2)
let b: fin<8> = a
let xs = fin_range<4>()
[[a.val()], [b.val()], [xs.len()]]
"#;
    let val = eval_checked(ok_src);
    assert_eq!(
        val,
        Value::List(
            vec![
                Value::List(vec![Value::Int(2)].into()),
                Value::List(vec![Value::Int(2)].into()),
                Value::List(vec![Value::Int(4)].into()),
            ]
            .into()
        )
    );
    let indexed = eval_checked(
        "let x = Tensor::ones([4], \"f32\", \"cpu\")\nlet i: fin<4> = fin<4>(2)\nx[i]\n",
    );
    assert!(
        matches!(indexed, Value::Float(1.0) | Value::Scalar(_)),
        "fin-indexed tensor element should be 1.0, got {indexed:?}"
    );

    for (label, src, needle) in [
        (
            "literal out of bounds",
            "let _ = fin<4>(5)\n",
            "Unsatisfied dimension constraint",
        ),
        (
            "negative literal",
            "let _ = fin<4>(-1)\n",
            "Unsatisfied dimension constraint",
        ),
        (
            "non-int constructor argument",
            "let _ = fin<4>(\"x\")\n",
            "expected int",
        ),
        (
            "fin narrowing must fail",
            "let a: fin<8> = fin<8>(2)\nlet b: fin<4> = a\n",
            "fin<8>",
        ),
    ] {
        let errs = typecheck_errors(src);
        assert!(
            errs.iter().any(|e| e.message.contains(needle)
                || e.expected
                    .as_deref()
                    .is_some_and(|expected| expected.contains(needle))
                || e.actual
                    .as_deref()
                    .is_some_and(|actual| actual.contains(needle))),
            "[{label}] expected diagnostic containing {needle:?}, got {errs:?}"
        );
    }
}

#[test]
fn p6_3c_where_dimension_guards() {
    let source = r#"
fn gqa_proj<const B: int, const S: int, const H: int, const KV: int, const DH: int>(
    q: Tensor<f32, [B, S, H * DH], cpu>,
    k: Tensor<f32, [B, S, KV * DH], cpu>
) -> Tensor<f32, [B, H, S, S], cpu> where H % KV == 0 {
    return Tensor::ones([B, H, S, S], "f32", "cpu")
}
fn bad_call(q: Tensor<f32, [2, 3, 48], cpu>, k: Tensor<f32, [2, 3, 20], cpu>) -> Tensor<f32, [2, 12, 3, 3], cpu> {
    let out: Tensor<f32, [2, 12, 3, 3], cpu> = gqa_proj<2, 3, 12, 5, 4>(q, k)
    return out
}
let q = Tensor::ones([2, 3, 48], "f32", "cpu")
let k = Tensor::ones([2, 3, 12], "f32", "cpu")
let out = gqa_proj<2, 3, 12, 3, 4>(q, k)
"#;
    let errs = typecheck_errors(source);
    assert!(
        errs.iter()
            .any(|e| e.message.contains("Unsatisfied dimension constraint")
                && e.message.contains("H % KV == 0")),
        "expected H=12, KV=5 guard rejection, got {errs:?}"
    );
    assert!(
        !errs
            .iter()
            .any(|e| e.message.contains("H = 12, KV = 3") || e.line == 11),
        "H=12, KV=3 call must satisfy the where guard; got {errs:?}"
    );

    let struct_errs = typecheck_errors(
        r#"
struct Tile<const S: int> where S % 4 == 0 {
    value: int
}
let ok = Tile<8>(value = 1)
let bad = Tile<7>(value = 1)
"#,
    );
    assert!(
        struct_errs.iter().any(|e| e.message.contains("S % 4 == 0")),
        "expected struct where guard rejection for S=7, got {struct_errs:?}"
    );

    let valid_enum_trait_impl = r#"
enum EvenBox<const N: int> where N % 2 == 0 {
  A
}
trait EvenTag<const N: int> where N % 2 == 0 {
  fn tag(self) -> int
}
struct S {
  x: int
}
impl EvenTag<4> for S {
  fn tag(self) -> int { return 1 }
}
trait Tag {
  fn label(self) -> int
}
struct Box<const N: int> {
  x: int
}
impl<const N: int> Tag for Box<N> where N % 2 == 0 {
  fn label(self) -> int { return 1 }
}
let a = EvenBox<4>::A
let b = Box<4>(x = 1)
"#;
    let valid_errs = typecheck_errors(valid_enum_trait_impl);
    assert!(
        valid_errs.is_empty(),
        "valid enum/trait/impl where guards must pass, got {valid_errs:?}"
    );

    let enum_errs = typecheck_errors(
        r#"
enum EvenBox<const N: int> where N % 2 == 0 {
  A
}
let bad = EvenBox<3>::A
"#,
    );
    assert!(
        enum_errs
            .iter()
            .any(|e| e.message.contains("N % 2 == 0") && e.message.contains("enum:EvenBox")),
        "expected enum where guard rejection, got {enum_errs:?}"
    );

    let trait_errs = typecheck_errors(
        r#"
trait EvenTag<const N: int> where N % 2 == 0 {
  fn tag(self) -> int
}
struct S {
  x: int
}
impl EvenTag<3> for S {
  fn tag(self) -> int { return 1 }
}
"#,
    );
    assert!(
        trait_errs
            .iter()
            .any(|e| e.message.contains("N % 2 == 0") && e.message.contains("trait:EvenTag")),
        "expected trait where guard rejection, got {trait_errs:?}"
    );

    let impl_errs = typecheck_errors(
        r#"
trait Tag {
  fn label(self) -> int
}
struct Box<const N: int> {
  x: int
}
impl<const N: int> Tag for Box<N> where N % 2 == 0 {
  fn label(self) -> int { return 1 }
}
let b = Box<3>(x = 1)
b.label()
"#,
    );
    assert!(
        impl_errs
            .iter()
            .any(|e| e.message.contains("N % 2 == 0") && e.message.contains("impl:Tag:Box")),
        "expected impl where guard rejection, got {impl_errs:?}"
    );
}
