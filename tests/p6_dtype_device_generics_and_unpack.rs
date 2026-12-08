//! 语言地基 #4（Foundation #4）端到端回归测试：
//! 1. 一等 `dtype` / `device` / `const` 泛型参数（`struct` / `impl` / `task` + 显式泛型函数调用 + 编译期种属/元数/精度/设备/形状拒绝）；
//! 2. `Tensor::zeros_like` / `ones_like` / `full_like` 与静态 `D`/`Dev`/`x.dtype()`/`x.device()` 见证溯源；
//! 3. 一等存在类型 `DynTensor`（零拷贝 `into_dyn()` / `DynTensor::pack()`、`Tensor <: DynTensor` 协变打包与禁止无 `unpack` 降型/算术/形状方法）；
//! 4. 存在类型 `unpack` 消除（单/多绑定共享、复合算术维度 `[S, H * HD]`、外层 `const` 泛型保真、`else` 回退与无 `else` 报错、同名遮蔽）；
//! 5. 嵌套 `unpack` Skolem 隔离与全部 4 条 Skolem 逃逸通道静态拒绝（块值 / `return` / 外层 `assign` / 外层元变量容器 & 闭包捕获）；
//! 6. 穿过 `unpack` 的微分（`value_and_grad` / `jvp` / `trace_value_and_grad_dag`）、Perceus/FBIP 原地复用、`mora fmt` 幂等往返及实机 GPU 驻留对等。

use std::sync::Arc;

use mora::mir::control::{OptLevel, optimize_program};
use mora::runtime::vm::execute_program;
use mora::syntax::format::format_document;
use mora::test_support::pipeline::{compile, errors_of, runtime};
use mora::value::Value;

fn typecheck_errors(src: &str) -> Vec<String> {
    let (_, witnesses) =
        compile(src).unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    errors_of(&witnesses)
        .into_iter()
        .map(|e| format!("{e:?}"))
        .collect()
}

fn check_and_run(src: &str) -> Value {
    let (mut prog, witnesses) =
        compile(src).unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    let errs = errors_of(&witnesses);
    assert!(errs.is_empty(), "unexpected type errors:\n{src}\n{errs:?}");
    optimize_program(&mut prog, OptLevel::Basic);
    let mut core = runtime();
    let (val, _) = execute_program(Arc::new(prog), &mut core)
        .unwrap_or_else(|e| panic!("expected execute_program success, got {e:?}\nsource:\n{src}"));
    val
}

fn check_and_run_err(src: &str) -> String {
    let (mut prog, witnesses) =
        compile(src).unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    let errs = errors_of(&witnesses);
    assert!(
        errs.is_empty(),
        "expected clean typecheck before runtime fail:\n{src}\n{errs:?}"
    );
    optimize_program(&mut prog, OptLevel::Basic);
    let mut core = runtime();
    let err = execute_program(Arc::new(prog), &mut core)
        .expect_err("expected runtime failure, but program succeeded");
    format!("{err}")
}

fn assert_rejected(label: &str, src: &str, expected_fragments: &[&str]) {
    let errs = typecheck_errors(src);
    assert!(
        !errs.is_empty(),
        "[{label}] expected static type error, but typecheck succeeded:\n{src}"
    );
    let joined = errs.join("\n").to_lowercase();
    assert!(
        expected_fragments
            .iter()
            .any(|frag| joined.contains(&frag.to_lowercase())),
        "[{label}] diagnostic did not match any of {expected_fragments:?}, got:\n{}",
        errs.join("\n")
    );
}

#[test]
fn dtype_device_const_generics_struct_and_static_rejections() {
    // 1. Multi-dtype & multi-device Linear<dtype D, device Dev, const IN: int, const OUT: int>
    let ok_src = r#"
import "std/nn/layers"

let lin_f32: Linear<f32, cpu, 4, 3> = Linear<f32, cpu, 4, 3>(
  weight = Tensor::ones([4, 3], "f32", "cpu"),
  bias = Tensor::full([3], 0.5, "f32", "cpu")
)
let x_f32: Tensor<f32, [2, 4], cpu> = Tensor::ones([2, 4], "f32", "cpu")
let y_f32: Tensor<f32, [2, 3], cpu> = lin_f32.forward(x_f32)

let lin_bf16: Linear<bf16, cpu, 3, 2> = Linear<bf16, cpu, 3, 2>(
  weight = Tensor::ones([3, 2], "bf16", "cpu"),
  bias = Tensor::zeros([2], "bf16", "cpu")
)
let x_bf16: Tensor<bf16, [2, 3], cpu> = Tensor::ones([2, 3], "bf16", "cpu")
let y_bf16: Tensor<bf16, [2, 2], cpu> = lin_bf16.forward(x_bf16)

let lin_f16: Linear<f16, cpu, 2, 2> = Linear<f16, cpu, 2, 2>(
  weight = Tensor::eye(2, 2, "f16", "cpu"),
  bias = Tensor::zeros([2], "f16", "cpu")
)
let x_f16: Tensor<f16, [1, 2], cpu> = Tensor::from_list([[2.0, -3.0]], "f16", "cpu")
let y_f16: Tensor<f16, [1, 2], cpu> = lin_f16.forward(x_f16)

assert_eq(lin_f32.dims(), [4, 3])
assert_eq(lin_bf16.dims(), [3, 2])
assert_eq(y_f32.dtype(), "f32")
assert_eq(y_f32.shape(), [2, 3])
assert_eq(float(y_f32[0, 0]), 4.5)
assert_eq(y_bf16.dtype(), "bf16")
assert_eq(float(y_bf16[0, 0]), 3.0)
assert_eq(y_f16.dtype(), "f16")
assert_eq(float(y_f16[0, 1]), -3.0)
true
"#;
    assert_eq!(check_and_run(ok_src), Value::Bool(true));

    // Also verify `cuda:0` typechecks statically even on CPU-only machines (compile-only).
    let cuda_check_src = r#"
import "std/nn/layers"
task gpu_step(lin: Linear<bf16, cuda:0, 8, 4>, x: Tensor<bf16, [2, 8], cuda:0>): Tensor<bf16, [2, 4], cuda:0>
  return lin.forward(x)
end
"#;
    assert!(
        typecheck_errors(cuda_check_src).is_empty(),
        "Linear<bf16, cuda:0, 8, 4> must typecheck cleanly: {:?}",
        typecheck_errors(cuda_check_src)
    );

    // 2. Static compile-time rejections across every kind & dimension:
    assert_rejected(
        "invalid dtype arg string",
        r#"
import "std/nn/layers"
let bad: Linear<string, cpu, 4, 3> = Linear<string, cpu, 4, 3>(Tensor::ones([4, 3], "f32"), Tensor::zeros([3], "f32"))
"#,
        &["dtype", "kind", "unification"],
    );

    assert_rejected(
        "invalid device arg f32",
        r#"
import "std/nn/layers"
let bad: Linear<f32, f32, 4, 3> = Linear<f32, f32, 4, 3>(Tensor::ones([4, 3], "f32"), Tensor::zeros([3], "f32"))
"#,
        &["device", "kind", "unification"],
    );

    assert_rejected(
        "invalid const arg f32",
        r#"
import "std/nn/layers"
let bad: Linear<f32, cpu, f32, 3> = Linear<f32, cpu, f32, 3>(Tensor::ones([4, 3], "f32"), Tensor::zeros([3], "f32"))
"#,
        &["const", "int", "kind", "unification"],
    );

    assert_rejected(
        "generic arity mismatch",
        r#"
import "std/nn/layers"
let bad: Linear<f32, 4, 3> = Linear<f32, 4, 3>(Tensor::ones([4, 3], "f32"), Tensor::zeros([3], "f32"))
"#,
        &["arity", "expected", "4", "3", "unification"],
    );

    assert_rejected(
        "dtype mismatch on forward",
        r#"
import "std/nn/layers"
let lin = Linear<f32, cpu, 4, 3>(Tensor::ones([4, 3], "f32", "cpu"), Tensor::zeros([3], "f32", "cpu"))
let bad_x: Tensor<bf16, [2, 4], cpu> = Tensor::ones([2, 4], "bf16", "cpu")
let _y = lin.forward(bad_x)
"#,
        &["f32", "bf16", "dtype", "unification"],
    );

    assert_rejected(
        "device mismatch on forward",
        r#"
import "std/nn/layers"
task bad_dev(lin: Linear<f32, cpu, 4, 3>, x: Tensor<f32, [2, 4], cuda:0>): Tensor<f32, [2, 3], cpu>
  return lin.forward(x)
end
"#,
        &["device", "cpu", "cuda:0", "unification"],
    );

    assert_rejected(
        "shape mismatch on forward",
        r#"
import "std/nn/layers"
let lin = Linear<f32, cpu, 4, 3>(Tensor::ones([4, 3], "f32", "cpu"), Tensor::zeros([3], "f32", "cpu"))
let bad_x: Tensor<f32, [2, 5], cpu> = Tensor::ones([2, 5], "f32", "cpu")
let _y = lin.forward(bad_x)
"#,
        &["4", "5", "shape", "unification"],
    );
}

#[test]
fn explicit_generic_fn_calls_and_tensor_like_constructors() {
    let ok_src = r#"
task scale_add<dtype D, device Dev, B, N>(x: Tensor<D, [B, N], Dev>, s: Tensor<D, [1], Dev>): Tensor<D, [B, N], Dev>
  let z = Tensor::zeros_like(x)
  let o = Tensor::ones_like(x)
  let f = Tensor::full_like(x, 2.0)
  return x * s + z + (f - o)
end

task sum_as_float<dtype D, device Dev, N>(x: Tensor<D, [N], Dev>): float
  return float(x.sum())
end

let x_bf16: Tensor<bf16, [2, 3], cpu> = Tensor::full([2, 3], 3.0, "bf16", "cpu")
let s_bf16: Tensor<bf16, [1], cpu> = Tensor::full([1], 2.0, "bf16", "cpu")
-- Explicit generic call with dtype, device, and dim args:
let y1: Tensor<bf16, [2, 3], cpu> = scale_add<bf16, cpu, 2, 3>(x_bf16, s_bf16)
-- Implicit HM generic inference:
let y2: Tensor<bf16, [2, 3], cpu> = scale_add(x_bf16, s_bf16)
assert_eq(y1.dtype(), "bf16")
assert_eq(y1.shape(), [2, 3])
assert_eq(float(y1[0, 0]), 7.0)
assert_eq(float(y2[1, 2]), 7.0)

-- `float(x.sum())` works for any `dtype D` generic param:
let s1 = sum_as_float<f16, cpu, 4>(Tensor::ones([4], "f16", "cpu"))
assert_eq(s1, 4.0)

-- `Tensor::*_like` works on `DynTensor` too:
let dyn_t: DynTensor = x_bf16.into_dyn()
let z_dyn: DynTensor = Tensor::zeros_like(dyn_t)
assert_eq(z_dyn.dtype(), "bf16")
assert_eq(z_dyn.shape(), [2, 3])
assert_eq(z_dyn.device(), "cpu")
true
"#;
    assert_eq!(check_and_run(ok_src), Value::Bool(true));

    // Reject invalid dtype/device args on explicit generic function call:
    assert_rejected(
        "explicit generic fn bad dtype kind",
        r#"
task id_t<dtype D, device Dev, N>(x: Tensor<D, [N], Dev>): Tensor<D, [N], Dev>
  return x
end
let _ = id_t<string, cpu, 2>(Tensor::zeros([2], "f32"))
"#,
        &["dtype", "kind", "unification"],
    );

    assert_rejected(
        "explicit generic fn bad device kind",
        r#"
task id_t<dtype D, device Dev, N>(x: Tensor<D, [N], Dev>): Tensor<D, [N], Dev>
  return x
end
let _ = id_t<f32, int, 2>(Tensor::zeros([2], "f32"))
"#,
        &["device", "kind", "unification"],
    );

    assert_rejected(
        "explicit generic fn dtype mismatch with arg",
        r#"
task id_t<dtype D, device Dev, N>(x: Tensor<D, [N], Dev>): Tensor<D, [N], Dev>
  return x
end
let _ = id_t<f16, cpu, 2>(Tensor::zeros([2], "bf16"))
"#,
        &["f16", "bf16", "unification"],
    );

    // Non-dtype generic `T` must NOT bypass `float()` argument check!
    assert_rejected(
        "float() rejects plain type generic T",
        r#"
task bad_float<T>(x: T): float
  return float(x)
end
"#,
        &["string | float | int | bool", "unification", "mismatch"],
    );
}

#[test]
fn dyn_tensor_subtyping_packing_and_static_boundaries() {
    let ok_src = r#"
let a: Tensor<f32, [2, 2], cpu> = Tensor::ones([2, 2], "f32", "cpu")
let b: Tensor<bf16, [3], cpu> = Tensor::full([3], 2.0, "bf16", "cpu")

-- Zero-copy packing preserves exact physical storage_id
let id_a = a.storage_id()
let d_a: DynTensor = a.into_dyn()
let d_b: DynTensor = DynTensor::pack(b)
assert_eq(d_a.storage_id(), id_a)

-- Covariant upcasting Tensor <: DynTensor into heterogeneous collections & params
let bag: list<DynTensor> = [a, b, d_a, d_b]
let sd: dict<string, DynTensor> = {"a": a, "b": b}

task inspect_dyn(t: DynTensor): list<int>
  return t.shape()
end

assert_eq(inspect_dyn(a), [2, 2])
assert_eq(inspect_dyn(d_b), [3])
assert_eq(bag[0].dtype(), "f32")
assert_eq(bag[1].dtype(), "bf16")
let a_opt = sd["a"]
let b_opt = sd["b"]
let a_val = if a_opt == nil then d_a else a_opt end
let b_val = if b_opt == nil then d_b else b_opt end
assert_eq(a_val.numel(), 4)
assert_eq(b_val.ndim(), 1)
assert_eq(b_val.to_dtype("f32").dtype(), "f32")
assert_eq(b_val.to_device("cpu").device(), "cpu")
assert_eq(a_val.to_bytes().len(), 16)
true
"#;
    assert_eq!(check_and_run(ok_src), Value::Bool(true));

    // Reject non-tensor inside list<DynTensor>
    assert_rejected(
        "non-tensor in list<DynTensor>",
        r#"let bad: list<DynTensor> = [1, 2]"#,
        &["dyntensor", "int", "unification"],
    );

    // Reject downcasting DynTensor -> Tensor without unpack
    assert_rejected(
        "downcast DynTensor without unpack",
        r#"
task bad(d: DynTensor): Tensor<f32, [2], cpu>
  return d
end
"#,
        &["unpack", "dyntensor", "unification"],
    );

    // Reject direct arithmetic, matmul, and unary negation on DynTensor
    assert_rejected(
        "DynTensor binary add",
        r#"
task bad(a: DynTensor, b: DynTensor): DynTensor
  return a + b
end
"#,
        &["unpack", "dyntensor", "unification"],
    );

    assert_rejected(
        "DynTensor matmul",
        r#"
task bad(a: DynTensor, b: DynTensor): DynTensor
  return a @ b
end
"#,
        &["unpack", "dyntensor", "unification"],
    );

    assert_rejected(
        "DynTensor unary neg",
        r#"
task bad(a: DynTensor): DynTensor
  return -a
end
"#,
        &["unpack", "dyntensor", "unification"],
    );

    // Reject shape/math methods directly on DynTensor
    for method_call in [
        "d.reshape([4])",
        "d.relu()",
        "d.softmax()",
        "d.transpose()",
        "d.rope()",
    ] {
        assert_rejected(
            &format!("DynTensor tensor-only method {method_call}"),
            &format!("task bad(d: DynTensor)\n  let _ = {method_call}\nend"),
            &["unpack", "dyntensor", "unification"],
        );
    }
}

#[test]
fn unpack_existential_binding_multi_binding_compound_dims_and_else() {
    let ok_src = r#"
-- 1. Multi-binding shared D/Dev/H/HD + compound arithmetic dimension [S, H * HD] + witness to_dtype/to_device
task project_heads(q_dyn: DynTensor, x_dyn: DynTensor): DynTensor
  unpack q_dyn as q: Tensor<D, [H, S, HD], Dev>, x_dyn as x: Tensor<D, [S, H * HD], Dev> in
    let scale = Tensor::full([1], 0.5, D, Dev)
    let cast_x = Tensor::ones([S, H * HD], "f32", "cpu").to_dtype(D).to_device(Dev)
    let out = (x + cast_x) * scale
    -- Witness locals are also readable runtime values:
    assert_eq(H, 2)
    assert_eq(S, 3)
    assert_eq(HD, 4)
    assert_eq(D, "bf16")
    assert_eq(Dev, "cpu")
    out.into_dyn()
  end
end

let q0 = Tensor::ones([2, 3, 4], "bf16", "cpu").into_dyn()
let x0 = Tensor::full([3, 8], 3.0, "bf16", "cpu").into_dyn()
let y0 = project_heads(q0, x0)
assert_eq(y0.dtype(), "bf16")
assert_eq(y0.shape(), [3, 8])
assert_eq(float(y0.to_list()[0][0]), 2.0)

-- 2. Unranked shape `S` with scalar [1] broadcast + shadowing `unpack x as x`
task scale_any_rank(x: DynTensor, factor: float): DynTensor
  unpack x as x: Tensor<D, S, Dev> in
    (x * Tensor::full([1], factor, D, Dev)).into_dyn()
  end
end
let y_rank3 = scale_any_rank(Tensor::full([2, 2, 2], 4.0, "f16", "cpu").into_dyn(), 0.25)
assert_eq(y_rank3.dtype(), "f16")
assert_eq(y_rank3.shape(), [2, 2, 2])
assert_eq(float(y_rank3.to_list()[0][0][0]), 1.0)

-- 3. `else` fallback branch on runtime mismatch (dtype, rank, dim) & hit on exact match
task try_f32_vec4(t: DynTensor): float
  unpack t as v: Tensor<f32, [4], cpu> in
    float(v.sum())
  else
    -999.0
  end
end
assert_eq(try_f32_vec4(Tensor::ones([4], "f32", "cpu").into_dyn()), 4.0)
assert_eq(try_f32_vec4(Tensor::ones([4], "bf16", "cpu").into_dyn()), -999.0)
assert_eq(try_f32_vec4(Tensor::ones([5], "f32", "cpu").into_dyn()), -999.0)
assert_eq(try_f32_vec4(Tensor::ones([2, 2], "f32", "cpu").into_dyn()), -999.0)

-- 4. Outer `const` generics inside impl remain non-Skolem and may be legally returned as static Tensor!
struct Gate<const IN: int, const OUT: int>
  dummy: int = 0
end
impl<const IN: int, const OUT: int> Gate<IN, OUT>
  task narrow_weight(self, raw: DynTensor): Tensor<f32, [IN, OUT], cpu>
    unpack raw as w: Tensor<f32, [IN, OUT], cpu> in
      w
    end
  end
end
let gate: Gate<2, 3> = Gate<2, 3>(dummy = 1)
let narrowed: Tensor<f32, [2, 3], cpu> = gate.narrow_weight(Tensor::ones([2, 3], "f32", "cpu").into_dyn())
assert_eq(narrowed.shape(), [2, 3])
true
"#;
    assert_eq!(check_and_run(ok_src), Value::Bool(true));

    // 5. Runtime error message when `else` is omitted and runtime check fails:
    let mismatch_err = check_and_run_err(
        r#"
let t: DynTensor = Tensor::ones([3, 4], "f16", "cpu").into_dyn()
unpack t as x: Tensor<f32, [3, 4], cpu> in
  x.into_dyn()
end
"#,
    );
    assert!(
        mismatch_err.contains("unpack failed") && mismatch_err.contains("f32"),
        "expected descriptive unpack dtype failure, got: {mismatch_err}"
    );

    let compound_dim_err = check_and_run_err(
        r#"
let q = Tensor::ones([2, 3, 4], "f32", "cpu").into_dyn()
let bad_x = Tensor::ones([3, 9], "f32", "cpu").into_dyn()
unpack q as qt: Tensor<D, [H, S, HD], Dev>, bad_x as xt: Tensor<D, [S, H * HD], Dev> in
  xt.into_dyn()
end
"#,
    );
    assert!(
        compound_dim_err.contains("unpack failed") && compound_dim_err.contains("dimension"),
        "expected descriptive compound dim failure, got: {compound_dim_err}"
    );

    let const_dim_err = check_and_run_err(
        r#"
struct Gate<const IN: int, const OUT: int>
  dummy: int = 0
end
impl<const IN: int, const OUT: int> Gate<IN, OUT>
  task narrow_weight(self, raw: DynTensor): Tensor<f32, [IN, OUT], cpu>
    unpack raw as w: Tensor<f32, [IN, OUT], cpu> in
      w
    end
  end
end
let gate: Gate<2, 3> = Gate<2, 3>(dummy = 1)
gate.narrow_weight(Tensor::ones([2, 5], "f32", "cpu").into_dyn())
"#,
    );
    assert!(
        const_dim_err.contains("unpack failed") && const_dim_err.contains("OUT"),
        "expected outer const generic runtime failure, got: {const_dim_err}"
    );
}

#[test]
fn unpack_skolem_isolation_and_all_four_escape_channels() {
    // 1. Nested unpack Skolem isolation: same surface names D/N/Dev in two nested unpacks MUST NOT unify!
    assert_rejected(
        "nested unpack Skolem isolation",
        r#"
task bad_nested(a: DynTensor, b: DynTensor): DynTensor
  unpack a as x: Tensor<D, [N], Dev> in
    unpack b as y: Tensor<D, [N], Dev> in
      (x + y).into_dyn()
    end
  end
end
"#,
        &["dtype", "shape", "unification", "mismatch"],
    );

    // 2. Escape channel #1: block result carries local Skolem
    assert_rejected(
        "Skolem escape via block result",
        r#"
task leak_result(t: DynTensor)
  let _ = unpack t as x: Tensor<D, [N], Dev> in
    x
  end
end
"#,
        &["escapes unpack scope", "into_dyn"],
    );

    // 3. Escape channel #2: early `return` inside unannotated function leaks Skolem
    assert_rejected(
        "Skolem escape via return",
        r#"
task leak_return(t: DynTensor)
  unpack t as x: Tensor<D, [N], Dev> in
    return x
  end
end
"#,
        &["escapes unpack scope", "return"],
    );

    // 4. Escape channel #3: outer typed variable `assign` rejects Skolem
    assert_rejected(
        "Skolem escape via outer assign",
        r#"
task leak_assign(t: DynTensor)
  let out = Tensor::zeros([4], "f32", "cpu")
  unpack t as x: Tensor<D, [N], Dev> in
    assign out = x
  end
end
"#,
        &["mismatch", "unification", "escapes"],
    );

    // 5. Escape channel #4a: outer empty list meta-var capture (`let acc = []`)
    assert_rejected(
        "Skolem escape via outer empty list meta-var",
        r#"
task leak_list(t: DynTensor)
  let acc = []
  unpack t as x: Tensor<D, [N], Dev> in
    assign acc = acc.push(x)
  end
end
"#,
        &["escapes unpack scope", "outer"],
    );

    // 6. Escape channel #4b: closure returning/capturing Skolem tensor escaping unpack
    assert_rejected(
        "Skolem escape via returned closure",
        r#"
task leak_closure(t: DynTensor)
  let _f = unpack t as x: Tensor<D, [N], Dev> in
    fn(y)
      return x + y
    end
  end
end
"#,
        &["escapes unpack scope"],
    );

    // 7. Unbound dimension variable inside compound arithmetic expression
    assert_rejected(
        "unbound dim inside arithmetic dim expr",
        r#"
task bad_dim(t: DynTensor): DynTensor
  unpack t as x: Tensor<D, [A * B], Dev> in
    x.into_dyn()
  end
end
"#,
        &["unbound dimension", "a", "b"],
    );
    // 8. Returning a dtype-Skolem scalar (`x.sum(): D`) directly out of unpack must also be rejected!
    assert_rejected(
        "Skolem escape via dtype-typed scalar sum()",
        r#"
task leak_dtype_scalar(t: DynTensor)
  let _ = unpack t as x: Tensor<D, [N], Dev> in
    x.sum()
  end
end
"#,
        &["escapes unpack scope", "d"],
    );
}

#[test]
fn unpack_autograd_jvp_symbolic_dag_fbip_fmt_and_live_gpu() {
    // 1. Differentiability (`value_and_grad`, `jvp`, `trace_value_and_grad_dag`) + FBIP reuse through `unpack`
    let ad_fbip_src = r#"
task required_stat(key: string): int
  let value = fbip_stats().get(key)
  if value == nil then
    assert(false, "missing FBIP stat: " + key)
    return 0
  else
    return value
  end
end

task dyn_quad_loss(x_dyn: DynTensor): float
  unpack x_dyn as x: Tensor<D, [N], Dev> in
    let three = Tensor::full([1], 3.0, D, Dev)
    ((x * x) * three).mean()
  end
end

-- Reverse-mode value_and_grad through unpack: L(x) = mean(3 * x^2) = sum(x^2) for N=3 -> dL/dx = 2*x
let x0 = Tensor::from_list([1.0, 2.0, -3.0], "f32", "cpu")
let vg = value_and_grad(dyn_quad_loss)(x0)
assert(math.abs(float(vg[0]) - 14.0) < 0.001, "mean(3*(1,4,9)) = 14")
let g_list = vg[1].to_list()
assert(math.abs(float(g_list[0]) - 2.0) < 0.001)
assert(math.abs(float(g_list[1]) - 4.0) < 0.001)
assert(math.abs(float(g_list[2]) - (-6.0)) < 0.001)

-- Forward-mode JVP through unpack
task dyn_sq(x_dyn: DynTensor): DynTensor
  unpack x_dyn as x: Tensor<D, S, Dev> in
    (x * x).into_dyn()
  end
end
let tangent = Tensor::from_list([1.0, 1.0, 1.0], "f32", "cpu")
let jvp_res = jvp(dyn_sq, x0, tangent)
let jvp_out = jvp_res[1].to_list()
assert(math.abs(float(jvp_out[0]) - 2.0) < 0.001)
assert(math.abs(float(jvp_out[1]) - 4.0) < 0.001)
assert(math.abs(float(jvp_out[2]) - (-6.0)) < 0.001)

-- Compiled symbolic ComputeDag (trace_value_and_grad_dag) through unpack
let dag = trace_value_and_grad_dag(dyn_quad_loss, x0).compile()
let x1 = Tensor::from_list([2.0, -1.0, 0.5], "f32", "cpu")
let outs = dag.run_multi([x1])
assert(math.abs(float(outs[0].item()) - 5.25) < 0.001, "mean(3*(4,1,0.25)) = 5.25")
let dag_g = outs[1].to_list()
assert(math.abs(float(dag_g[0]) - 4.0) < 0.001)
assert(math.abs(float(dag_g[1]) - (-2.0)) < 0.001)
assert(math.abs(float(dag_g[2]) - 1.0) < 0.001)

-- Perceus/FBIP buffer reuse preserved across into_dyn() -> unpack -> unary op
task reuse_through_unpack(t: DynTensor): DynTensor
  unpack t as x: Tensor<D, S, Dev> in
    x.relu().into_dyn()
  end
end
let owned = Tensor::from_list([-1.0, 2.0, -3.0, 4.0], "f32", "cpu")
let orig_sid = owned.storage_id()
fbip_reset_stats()
let out_dyn = reuse_through_unpack(owned.into_dyn())
let host_reuses = required_stat("tensor_host_reuses")
assert_eq(out_dyn.storage_id(), orig_sid, "into_dyn + unpack must preserve unique ownership for FBIP")
assert(host_reuses >= 1, "expected at least 1 host tensor FBIP reuse through unpack")
true
"#;
    assert_eq!(check_and_run(ad_fbip_src), Value::Bool(true));

    // 2. `mora fmt` round-trip idempotence for dtype/device generics and single/multi-line `unpack`
    let raw_fmt = r#"struct Layer<dtype D, device Dev, const IN: int, const OUT: int>
weight: Tensor<D, [IN, OUT], Dev>
end
task run(x: DynTensor, y: DynTensor): DynTensor
unpack x as xt: Tensor<D, [S, E], Dev>, y as yt: Tensor<D, [E, O], Dev> in
(xt @ yt).into_dyn()
else
Tensor::zeros([1], "f32").into_dyn()
end
end
"#;
    let formatted1 = format_document(raw_fmt);
    let formatted2 = format_document(&formatted1);
    assert_eq!(
        formatted1, formatted2,
        "mora fmt must be strictly idempotent on dtype/device generics and unpack:\n{formatted1}"
    );
    assert!(
        typecheck_errors(&formatted1).is_empty(),
        "formatted dtype/device generic + unpack code must typecheck cleanly:\n{formatted1}\nerrs: {:?}",
        typecheck_errors(&formatted1)
    );

    // 3. Live GPU parity (CUDA / Vulkan / Metal when real hardware VRAM backend is present)
    for dev in ["cuda:0", "vulkan:0", "metal:0"] {
        let probe = format!(
            "let t = Tensor::from_list([1.0, -2.0], \"f32\").to_device(\"{dev}\")\nt.is_vram_resident()"
        );
        let probe_ok = compile(&probe)
            .ok()
            .and_then(|(mut prog, _)| {
                optimize_program(&mut prog, OptLevel::Basic);
                let mut core = runtime();
                execute_program(Arc::new(prog), &mut core).ok()
            })
            .is_some_and(|(v, _)| v == Value::Bool(true));
        if !probe_ok {
            continue;
        }
        let gpu_src = format!(
            r#"
import "std/nn/layers"
let w = Tensor::ones([4, 3], "f32", "{dev}")
let b = Tensor::full([3], 1.0, "f32", "{dev}")
let lin: Linear<f32, {dev}, 4, 3> = Linear<f32, {dev}, 4, 3>(weight = w, bias = b)
let x = Tensor::ones([2, 4], "f32", "{dev}")
let y = lin.forward(x)
let z = Tensor::zeros_like(y)
assert(y.is_vram_resident())
assert(z.is_vram_resident())
assert_eq(y.device(), "{dev}")
assert_eq(z.device(), "{dev}")

let dyn_y: DynTensor = y.into_dyn()
let doubled: DynTensor = unpack dyn_y as t: Tensor<D, [B, C], Dev> in
  (t + t).into_dyn()
end
assert(doubled.is_vram_resident())
assert_eq(doubled.device(), "{dev}")
assert_eq(float(doubled.to_device("cpu").to_list()[0][0]), 10.0)
true
"#
        );
        assert_eq!(
            check_and_run(&gpu_src),
            Value::Bool(true),
            "live GPU parity failed on {dev}"
        );
    }
}
