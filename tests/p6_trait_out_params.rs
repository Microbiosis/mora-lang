//! P6-4: trait `out` output parameters, functional-dependency coherence, and
//! input-driven output unification.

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
fn p6_4_heterogeneous_chained_matmul_synthesizes_outputs() {
    let src = r#"
trait MatMul<Rhs, out Out> {
  fn matmul(self, rhs: Rhs) -> Out
}

struct Matrix<const M: int, const K: int> {
  data: int
}

struct Vec<const N: int> {
  data: int
}

impl<const M: int, const K: int, const N: int> MatMul<Matrix<K, N>, Matrix<M, N>> for Matrix<M, K> {
  fn matmul(self, rhs: Matrix<K, N>) -> Matrix<M, N> {
    return Matrix<M, N>(data = self.data + rhs.data)
  }
}

impl<const M: int, const K: int> MatMul<Vec<K>, Vec<M>> for Matrix<M, K> {
  fn matmul(self, rhs: Vec<K>) -> Vec<M> {
    return Vec<M>(data = self.data + rhs.data)
  }
}

let w: Matrix<3, 4> = Matrix<3, 4>(data = 1)
let x: Matrix<4, 5> = Matrix<4, 5>(data = 2)
let v: Vec<5> = Vec<5>(data = 3)
let lifted = w @ x
let projected = w @ x @ v
let check_lifted: Matrix<3, 5> = lifted
let check_projected: Vec<3> = projected
[lifted.data, projected.data]
"#;
    let value = eval_checked(src);
    assert_eq!(
        value,
        Value::List(vec![Value::Int(3), Value::Int(6)].into()),
        "heterogeneous chained @ must synthesize out types and dispatch at runtime"
    );
}

#[test]
fn p6_4_scalar_times_quant_block_synthesizes_out() {
    let src = r#"
trait Mul<Rhs, out Out> {
  fn mul(self, rhs: Rhs) -> Out
}

struct QuantBlock {
  scale: float
  payload: int
}

impl Mul<QuantBlock, QuantBlock> for float {
  fn mul(self, rhs: QuantBlock) -> QuantBlock {
    return QuantBlock(scale = self * rhs.scale, payload = rhs.payload)
  }
}

let scale: float = 2.0
let block = QuantBlock(scale = 3.0, payload = 7)
let result = scale * block
assert(result.scale == 6.0)
assert(result.payload == 7)
result.payload
"#;
    let value = eval_checked(src);
    assert_eq!(value, Value::Int(7));

    // Built-in operator traits accept explicit input/out arguments without a
    // user-declared `trait Mul` header.
    let builtin_trait = r#"
struct Block {
  payload: int
}

impl Mul<Block, Block> for float {
  fn mul(self, rhs: Block) -> Block {
    return Block(payload = rhs.payload + 1)
  }
}

let result = 2.0 * Block(payload = 4)
result.payload
"#;
    assert_eq!(eval_checked(builtin_trait), Value::Int(5));
}

#[test]
fn p6_4_out_syntax_formats_idempotently() {
    let source = r#"
trait MatMul<Rhs, out Out> {
  fn matmul(self, rhs: Rhs) -> Out
}

struct Matrix<const M: int, const K: int> where M > 0 {
  data: int
}

impl<const M: int, const K: int, const N: int> MatMul<Matrix<K, N>, Matrix<M, N>> for Matrix<M, K> {
  fn matmul(self, rhs: Matrix<K, N>) -> Matrix<M, N> {
    return Matrix<M, N>(data = self.data + rhs.data)
  }
}
"#;
    let once = mora::syntax::format::format_document(source);
    let twice = mora::syntax::format::format_document(&once);
    assert_eq!(once, twice, "out/trait formatting must be idempotent");
    assert!(
        once.contains("out Out"),
        "out modifier must survive formatting"
    );
    assert!(
        once.contains("where M > 0"),
        "where clause must survive formatting"
    );
}

#[test]
fn p6_4_bytecode_is_isolated_from_out_modifiers() {
    use std::process::Command;

    let base = r#"
trait Mul<Rhs, Out> {
  fn mul(self, rhs: Rhs) -> Out
}

struct Block {
  payload: int
}

impl Mul<Block, Block> for float {
  fn mul(self, rhs: Block) -> Block {
    return Block(payload = rhs.payload + 1)
  }
}

let result = 2.0 * Block(payload = 4)
result.payload
"#;
    let with_out = base.replace("trait Mul<Rhs, Out>", "trait Mul<Rhs, out Out>");
    let tmp = mora::test_support::TempDir::new("p6_4_out_bytecode");
    let a = tmp.path().join("without_out.mora");
    let b = tmp.path().join("with_out.mora");
    let a_bc = tmp.path().join("without_out.morac");
    let b_bc = tmp.path().join("with_out.morac");
    std::fs::write(&a, base).expect("write base source");
    std::fs::write(&b, with_out).expect("write out source");
    let mora_bin = env!("CARGO_BIN_EXE_mora");
    for (src, out) in [(&a, &a_bc), (&b, &b_bc)] {
        let result = Command::new(mora_bin)
            .args([
                "build",
                "--bytecode",
                src.to_str().expect("utf8 path"),
                "-o",
                out.to_str().expect("utf8 path"),
            ])
            .output()
            .expect("run mora build --bytecode");
        assert!(
            result.status.success(),
            "mora build failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let left = std::fs::read(&a_bc).expect("read baseline bytecode");
    let right = std::fs::read(&b_bc).expect("read out bytecode");
    assert_eq!(
        left, right,
        "`out` parameters are compile-time-only and must not change MORABC02 payload"
    );
}

#[test]
fn p6_4_coherence_rejects_conflicting_out_param_impls() {
    let src = r#"
trait Convert<Rhs, out Out> {
  fn convert(self, rhs: Rhs) -> Out
}

struct Sink {}
struct A {}
struct B {}

impl Convert<A, int> for Sink {
  fn convert(self, rhs: A) -> int {
    return 1
  }
}

impl Convert<A, float> for Sink {
  fn convert(self, rhs: A) -> float {
    return 1.0
  }
}
"#;
    let errs = typecheck_errors(src);
    assert!(
        errs.iter()
            .any(|e| e.message.contains("ConflictingTraitOutParamImpl")),
        "expected conflicting out-param coherence error, got {errs:?}"
    );

    let const_out_src = r#"
trait Fixed<out const N: int> {
  fn size(self) -> int
}

struct Sink {}

impl Fixed<4> for Sink {
  fn size(self) -> int { return 4 }
}

impl Fixed<8> for Sink {
  fn size(self) -> int { return 8 }
}
"#;
    let const_errs = typecheck_errors(const_out_src);
    assert!(
        const_errs
            .iter()
            .any(|e| e.message.contains("ConflictingTraitOutParamImpl")),
        "expected conflicting const out-param coherence error, got {const_errs:?}"
    );
}
