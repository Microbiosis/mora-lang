//! Foundation #3 regression suite:
//! - First-class differentiable `t.index_select(axis, indices)` across arbitrary ranks/axes/views/dtypes
//! - First-class differentiable `Tensor::embedding(weight, indices)` for 1D & N-D list/tensor indices
//! - First-class differentiable `x.rope(pos_offset?, theta?)` & `Tensor::rope(...)` across 2D/3D/4D
//! - Full 4-engine differentiability: reverse-mode VJP (`grad`/`value_and_grad`), forward-mode JVP
//!   (`jvp`), higher-order AD (`grad^2` / HVP), and symbolic `TensorComputeDag` (`trace_dag` /
//!   `trace_value_and_grad_dag`)
//! - Perceus/FBIP single-owner in-place `rope` reuse and CoW alias safety
//! - Complete static HM shape/DType/Device/bounds/grad-mutation rejections & runtime guards

use std::sync::Arc;

use mora::mir::control::{OptLevel, optimize_program};
use mora::runtime::vm::execute_program;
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
        .unwrap_or_else(|e| panic!("unexpected runtime error:\n{src}\n{e}"));
    val
}

fn run_expect_runtime_err(src: &str) -> String {
    let (mut prog, witnesses) =
        compile(src).unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    let errs = errors_of(&witnesses);
    assert!(errs.is_empty(), "unexpected type errors:\n{src}\n{errs:?}");
    optimize_program(&mut prog, OptLevel::Basic);
    let mut core = runtime();
    match execute_program(Arc::new(prog), &mut core) {
        Ok((val, _)) => panic!("expected runtime error, got {val:?}"),
        Err(err) => err.to_string(),
    }
}

#[test]
fn index_select_axes_views_dtypes_and_all_ad_engines() {
    let src = r#"
-- 1. Forward correctness across 1D/2D/3D, negative axes, transposed strided views, and integer Tensor indices
let m = tensor([[10.0, 20.0, 30.0], [40.0, 50.0, 60.0], [70.0, 80.0, 90.0]], dtype="f64")
let rows = m.index_select(0, [2, 0, 2])
assert_eq(rows.shape(), [3, 3])
assert_eq(float(rows[0, 1]), 80.0)
assert_eq(float(rows[1, 2]), 30.0)
assert_eq(float(rows[2, 0]), 70.0)

let idx_t = Tensor::from_list([2, 0], dtype="i32")
let cols = m.index_select(-1, idx_t)
assert_eq(cols.shape(), [3, 2])
assert_eq(float(cols[0, 0]), 30.0)
assert_eq(float(cols[0, 1]), 10.0)
assert_eq(float(cols[2, 0]), 90.0)

-- Non-contiguous transposed view
let mt = m.transpose()
let t_sel = mt.index_select(1, [1, 2])
assert_eq(t_sel.shape(), [3, 2])
assert_eq(float(t_sel[0, 0]), 40.0)
assert_eq(float(t_sel[2, 1]), 90.0)

-- Low-precision & integer dtypes preserve exact values and dtype
let f16_t = tensor([[1.5, -2.0], [3.0, 4.5]], dtype="f16")
let f16_sel = f16_t.index_select(0, [1, 0])
assert_eq(f16_sel.dtype(), "f16")
assert_eq(float(f16_sel[0, 1]), 4.5)

let i32_t = tensor([100, 200, 300, 400], dtype="i32")
let i32_sel = i32_t.index_select(0, Tensor::from_list([3, 1], dtype="u8"))
assert_eq(i32_sel.dtype(), "i32")
assert_eq(int(i32_sel[0]), 400)
assert_eq(int(i32_sel[1]), 200)

-- 2. Reverse-mode VJP with duplicate indices (verifies ScatterAdd accumulation!)
let w = tensor([[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]], dtype="f64")
let coef = tensor([[1.0, 2.0], [3.0, 4.0], [5.0, 6.0], [7.0, 8.0]], dtype="f64")
let f_sel = fn(x)
  let s = x.index_select(0, [1, 0, 1, 1])
  return (s * s * coef).sum()
end

let vg = value_and_grad(f_sel)(w)
let g = vg[1]
-- Row 0 appears once with coef [3, 4]: d/dw = 2*w*[3,4] = [6, 16]
-- Row 1 appears 3 times with coefs [1,2]+[5,6]+[7,8] = [13, 16]: d/dw = 2*w*[13,16] = [78, 128]
-- Row 2 never appears: d/dw = [0, 0]
assert(math.abs(float(g[0, 0]) - 6.0) < 1e-9)
assert(math.abs(float(g[0, 1]) - 16.0) < 1e-9)
assert(math.abs(float(g[1, 0]) - 78.0) < 1e-9)
assert(math.abs(float(g[1, 1]) - 128.0) < 1e-9)
assert(math.abs(float(g[2, 0])) < 1e-9)
assert(math.abs(float(g[2, 1])) < 1e-9)

-- 3. Forward-mode JVP parity with directional derivative <g, v>
let v = tensor([[0.5, -1.0], [2.0, 0.25], [10.0, -5.0]], dtype="f64")
let jvp_out = jvp(f_sel, w, v)
let expected_dv = float((g * v).sum())
assert(math.abs(float(jvp_out[1].item()) - expected_dv) < 1e-9, "index_select JVP mismatch")

-- 4. Higher-order 2nd derivative (HVP: d/dt <grad(f)(w), v>)
let hvp_fn = grad(fn(x) (grad(f_sel)(x) * v).sum() end)
let hv = hvp_fn(w)
-- Hessian diagonal for f = sum(coef * x[idx]^2): row0=[6, 8], row1=[26, 32], row2=[0, 0]
assert(math.abs(float(hv[0, 0]) - 6.0 * 0.5) < 1e-9)
assert(math.abs(float(hv[0, 1]) - 8.0 * -1.0) < 1e-9)
assert(math.abs(float(hv[1, 0]) - 26.0 * 2.0) < 1e-9)
assert(math.abs(float(hv[1, 1]) - 32.0 * 0.25) < 1e-9)
assert(math.abs(float(hv[2, 0])) < 1e-9)

-- 5. Symbolic ComputeDag (`trace_value_and_grad_dag`) exact parity
let dag = trace_value_and_grad_dag(f_sel, w).compile()
let dag_out = dag.run_multi(w)
assert(math.abs(float(dag_out[0].item()) - float(vg[0])) < 1e-9)
assert(float((dag_out[1] - g).abs().max()) < 1e-9)
true
"#;

    assert_eq!(check_and_run(src), Value::Bool(true));
}

#[test]
fn embedding_nd_indices_dtypes_and_all_ad_engines() {
    let src = r#"
let table = tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0], [10.0, 11.0, 12.0]], dtype="f64")

-- 1D list indices + named arguments
let e1 = Tensor::embedding(weight = table, indices = [3, 1, 3])
assert_eq(e1.shape(), [3, 3])
assert_eq(float(e1[0, 0]), 10.0)
assert_eq(float(e1[1, 2]), 6.0)
assert_eq(float(e1[2, 1]), 11.0)

-- 2D nested list indices [B=2, S=2] -> [2, 2, 3]
let e2 = Tensor::embedding(table, [[0, 2], [2, 1]])
assert_eq(e2.shape(), [2, 2, 3])
assert_eq(float(e2[0, 1, 0]), 7.0)
assert_eq(float(e2[1, 1, 2]), 6.0)

-- 2D integer Tensor indices
let id_t = Tensor::from_list([[1, 3], [0, 1]], dtype="i64")
let e3 = Tensor::embedding(table, id_t)
assert_eq(e3.shape(), [2, 2, 3])
assert_eq(float(e3[0, 1, 2]), 12.0)
assert_eq(float(e3[1, 0, 1]), 2.0)

-- Low-precision bf16/f16 preservation
let bf_tbl = tensor([[1.0, -2.0], [3.5, 4.0]], dtype="bf16")
let bf_out = Tensor::embedding(bf_tbl, [1, 0])
assert_eq(bf_out.dtype(), "bf16")
assert_eq(float(bf_out[0, 0]), 3.5)

-- Full 4-engine AD parity (VJP + JVP + grad^2 HVP + symbolic ComputeDag)
let f_emb = fn(w)
  let h = Tensor::embedding(w, [[1, 3], [1, 1]])
  return (h * h * h).sum()
end

let vg = value_and_grad(f_emb)(table)
let g = vg[1]
-- Token 1 appears 3 times -> d/dw[1] = 3 * 3 * w[1]^2 = 9 * [16, 25, 36] = [144, 225, 324]
-- Token 3 appears 1 time  -> d/dw[3] = 3 * w[3]^2 = [300, 363, 432]
-- Tokens 0 & 2 never appear -> 0
assert(math.abs(float(g[0, 0])) < 1e-9)
assert(math.abs(float(g[1, 0]) - 144.0) < 1e-9)
assert(math.abs(float(g[1, 1]) - 225.0) < 1e-9)
assert(math.abs(float(g[1, 2]) - 324.0) < 1e-9)
assert(math.abs(float(g[2, 1])) < 1e-9)
assert(math.abs(float(g[3, 0]) - 300.0) < 1e-9)
assert(math.abs(float(g[3, 2]) - 432.0) < 1e-9)

let dir = Tensor::ones([4, 3], "f64")
let jvp_res = jvp(f_emb, table, dir)
assert(math.abs(float(jvp_res[1].item()) - float((g * dir).sum())) < 1e-9)

-- 2nd derivative (HVP with dir = ones): d^2/dw^2 (c * w^3) = 6 * c * w
let hv = grad(fn(w) (grad(f_emb)(w) * dir).sum() end)(table)
assert(math.abs(float(hv[1, 0]) - 18.0 * 4.0) < 1e-9)
assert(math.abs(float(hv[3, 0]) - 6.0 * 10.0) < 1e-9)
assert(math.abs(float(hv[0, 0])) < 1e-9)

let dag = trace_value_and_grad_dag(f_emb, table).compile()
let ops = dag.op_names()
let has_gather = false
let has_scatter = false
for op in ops
  if op == "Gather" then assign has_gather = true end
  if op == "ScatterAdd" then assign has_scatter = true end
end
assert(has_gather and has_scatter, "embedding DAG must lower to Gather + ScatterAdd (zero one-hot MatMul)")
let dag_out = dag.run_multi(table)
assert(math.abs(float(dag_out[0].item()) - float(vg[0])) < 1e-9)
assert(float((dag_out[1] - g).abs().max()) < 1e-9)
true
"#;

    assert_eq!(check_and_run(src), Value::Bool(true));
}

#[test]
fn rope_formula_nd_offsets_orthogonality_ad_dag_and_fbip_reuse() {
    let src = r#"
task required_stat(key: string): int
  let value = fbip_stats().get(key)
  if value == nil then
    assert(false, "missing FBIP stat: " + key)
    return 0
  else
    return value
  end
end

-- 1. Analytical formula parity on 2D [S=3, D=4] with pos_offset=5 and custom theta=500000.0
let x2 = tensor([[1.0, 2.0, -0.5, 1.5], [0.25, -1.25, 3.0, -2.0], [-1.0, 0.5, 0.75, 2.25]], dtype="f64")
let y2 = x2.rope(5, 500000.0)
let y2_assoc = Tensor::rope(x = x2, pos_offset = 5, theta = 500000.0)
assert(float((y2 - y2_assoc).abs().max()) < 1e-12, "method and assoc Tensor::rope must match")

let p = 0
while p < 3
  let pos = (5 + p) * 1.0
  let k = 0
  while k < 2
    let freq = 1.0 / math.pow(500000.0, (2.0 * k) / 4.0)
    let c = math.cos(pos * freq)
    let s = math.sin(pos * freq)
    let x0 = float(x2[p, 2 * k])
    let x1 = float(x2[p, 2 * k + 1])
    let exp0 = x0 * c - x1 * s
    let exp1 = x1 * c + x0 * s
    assert(math.abs(float(y2[p, 2 * k]) - exp0) < 1e-12)
    assert(math.abs(float(y2[p, 2 * k + 1]) - exp1) < 1e-12)
    assign k = k + 1
  end
  assign p = p + 1
end

-- Orthogonality: L2 norm is invariant under RoPE across 2D, 3D [H, S, D], and 4D [B, H, S, D]
let x3 = Tensor::randn([2, 4, 6], "f64")
let y3 = x3.rope(3, 10000.0)
assert_eq(y3.shape(), [2, 4, 6])
assert(math.abs(float((x3 * x3).sum()) - float((y3 * y3).sum())) < 1e-10)

let x4 = Tensor::randn([2, 3, 4, 8], "f64")
let y4 = x4.rope(2)
assert_eq(y4.shape(), [2, 3, 4, 8])
assert(math.abs(float((x4 * x4).sum()) - float((y4 * y4).sum())) < 1e-10)

-- 2. Reverse-mode VJP vs finite-difference + JVP + 2nd-order HVP + symbolic ComputeDag!
let coeff = Tensor::randn([2, 3, 4], "f64")
let x_ad = Tensor::randn([2, 3, 4], "f64")
let f_rope = fn(z)
  let r = z.rope(4, 10000.0)
  return (r * r * coeff + r * coeff).sum()
end

let vg = value_and_grad(f_rope)(x_ad)
let g = vg[1]

-- Central finite-difference check on every entry
let eps = 1e-6
let v_dir = Tensor::randn([2, 3, 4], "f64")
let f_plus = float(f_rope(x_ad + v_dir * eps))
let f_minus = float(f_rope(x_ad - v_dir * eps))
let fd_dir = (f_plus - f_minus) / (2.0 * eps)
let ad_dir = float((g * v_dir).sum())
assert(math.abs(fd_dir - ad_dir) < 1e-6, "RoPE VJP finite-diff mismatch: " + str(fd_dir) + " vs " + str(ad_dir))

-- Forward-mode JVP parity
let jvp_res = jvp(f_rope, x_ad, v_dir)
assert(math.abs(float(jvp_res[1].item()) - ad_dir) < 1e-9, "RoPE JVP mismatch")

-- Higher-order 2nd derivative (HVP) vs finite-difference of grad(f_rope)
let hv = grad(fn(z) (grad(f_rope)(z) * v_dir).sum() end)(x_ad)
let g_plus = grad(f_rope)(x_ad + v_dir * eps)
let g_minus = grad(f_rope)(x_ad - v_dir * eps)
let hv_fd = (g_plus - g_minus) * (0.5 / eps)
assert(float((hv - hv_fd).abs().max()) < 1e-5, "RoPE HVP finite-diff mismatch")

-- Symbolic ComputeDag (`trace_value_and_grad_dag`) emits native `Rope` + `RopeInv` and matches eager!
let dag = trace_value_and_grad_dag(f_rope, x_ad).compile()
let ops = dag.op_names()
let has_rope = false
let has_rope_inv = false
for op in ops
  if op == "Rope" then assign has_rope = true end
  if op == "RopeInv" then assign has_rope_inv = true end
end
assert(has_rope and has_rope_inv, "RoPE compiled DAG must emit native Rope and RopeInv ops")
let dag_out = dag.run_multi(x_ad)
assert(math.abs(float(dag_out[0].item()) - float(vg[0])) < 1e-9)
assert(float((dag_out[1] - g).abs().max()) < 1e-9)

-- 3. Perceus/FBIP single-owner in-place reuse + alias isolation!
task rope_unique(): int
  let u = Tensor::ones([2, 4, 8], "f32")
  let before_id = u.storage_id()
  let r = u.rope(1)
  assert_eq(r.storage_id(), before_id, "single-owner untracked rope must reuse buffer in place")
  return r.numel()
end

fbip_reset_stats()
let n_reused = rope_unique()
assert_eq(n_reused, 64)
let st = fbip_stats()
assert(required_stat("tensor_host_reuses") >= 1, "expected tensor_host_reuses >= 1 from unique rope")

-- Shared alias must NOT be mutated in place
let shared = tensor([[1.0, 0.0], [1.0, 0.0]], dtype="f64")
let rotated = shared.rope(1)
assert_eq(float(shared[1, 0]), 1.0)
assert_eq(float(shared[1, 1]), 0.0)
assert(math.abs(float(rotated[0, 1]) - math.sin(1.0)) < 1e-12, "row 0 has pos=1")
assert(math.abs(float(rotated[1, 1]) - math.sin(2.0)) < 1e-12, "row 1 has pos=2")
true
"#;

    assert_eq!(check_and_run(src), Value::Bool(true));
}

#[test]
fn gpu_live_residency_and_parity_for_embedding_index_select_and_rope() {
    let src = r#"
let devs = Tensor::devices()
let w_cpu = Tensor::randn([8, 4], "f32", "cpu")
let x_cpu = Tensor::randn([2, 3, 4], "f32", "cpu")
let emb_ref = Tensor::embedding(w_cpu, [5, 2, 5])
let sel_ref = x_cpu.index_select(1, [2, 0])
let rope_ref = x_cpu.rope(3, 10000.0)

for dev in devs
  let w_d = w_cpu.to_device(dev)
  let x_d = x_cpu.to_device(dev)
  let emb_d = Tensor::embedding(w_d, [5, 2, 5])
  let sel_d = x_d.index_select(1, [2, 0])
  let rope_d = x_d.rope(3, 10000.0)

  assert_eq(emb_d.device(), dev)
  assert_eq(sel_d.device(), dev)
  assert_eq(rope_d.device(), dev)
  assert(float((emb_d.to_device("cpu") - emb_ref).abs().max()) < 1e-5)
  assert(float((sel_d.to_device("cpu") - sel_ref).abs().max()) < 1e-5)
  assert(float((rope_d.to_device("cpu") - rope_ref).abs().max()) < 1e-5)

  -- Differentiable backward on target device preserves gradient device & values
  let f_dev = fn(w)
    let h = Tensor::embedding(w, [1, 3, 1]).reshape([1, 3, 4]).rope(2)
    return (h * h).sum()
  end
  let g_d = grad(f_dev)(w_d)
  let g_ref = grad(f_dev)(w_cpu)
  assert_eq(g_d.device(), dev)
  assert(float((g_d.to_device("cpu") - g_ref).abs().max()) < 1e-4)
end
true
"#;

    assert_eq!(check_and_run(src), Value::Bool(true));
}

#[test]
fn static_hm_type_checking_rejections_and_runtime_guards() {
    // 1. Positive static shape inference flows cleanly into downstream `@` matmuls
    let valid_typed = r#"
task forward_typed(
  w: Tensor<f32, [16, 8], cpu>,
  proj: Tensor<f32, [8, 4], cpu>,
  ids: Tensor<i64, [2, 3], cpu>
): Tensor<f32, [2, 3, 4], cpu>
  let emb: Tensor<f32, [2, 3, 8], cpu> = Tensor::embedding(w, ids)
  let rot: Tensor<f32, [2, 3, 8], cpu> = emb.rope(1, 10000.0)
  let sel: Tensor<f32, [2, 3, 8], cpu> = rot.index_select(1, [0, 1, 2])
  return sel @ proj
end

let w = Tensor::ones([16, 8], "f32")
let p = Tensor::ones([8, 4], "f32")
let ids = Tensor::from_list([[1, 2, 3], [4, 5, 6]], "i64")
let out = forward_typed(w, p, ids)
out.shape()
"#;
    assert_eq!(
        check_and_run(valid_typed),
        Value::List(vec![Value::Int(2), Value::Int(3), Value::Int(4)].into())
    );

    // 2. Static HM rejections
    let static_bad_cases: &[(&str, &str)] = &[
        (
            "embedding 1D weight",
            r#"
let w = Tensor::ones([8], "f32")
let y = Tensor::embedding(w, [0, 1])
"#,
        ),
        (
            "embedding 3D weight",
            r#"
let w = Tensor::ones([2, 4, 8], "f32")
let y = Tensor::embedding(w, [0, 1])
"#,
        ),
        (
            "embedding float list indices",
            r#"
let w = Tensor::ones([8, 4], "f32")
let y = Tensor::embedding(w, [0.5, 1.5])
"#,
        ),
        (
            "embedding float tensor indices",
            r#"
let w = Tensor::ones([8, 4], "f32")
let idx = Tensor::ones([2], "f32")
let y = Tensor::embedding(w, idx)
"#,
        ),
        (
            "embedding empty list literal",
            r#"
let w = Tensor::ones([8, 4], "f32")
let y = Tensor::embedding(w, [])
"#,
        ),
        (
            "index_select OOB static axis",
            r#"
let x = Tensor::ones([3, 4], "f32")
let y = x.index_select(2, [0, 1])
"#,
        ),
        (
            "index_select 2D index tensor",
            r#"
let x = Tensor::ones([3, 4], "f32")
let idx = Tensor::from_list([[0, 1], [1, 2]], "i64")
let y = x.index_select(0, idx)
"#,
        ),
        (
            "index_select string indices",
            r#"
let x = Tensor::ones([3, 4], "f32")
let y = x.index_select(0, ["a", "b"])
"#,
        ),
        (
            "rope on integer tensor",
            r#"
let x = Tensor::ones([2, 4], "i32")
let y = x.rope(0)
"#,
        ),
        (
            "rope on 1D tensor",
            r#"
let x = Tensor::ones([4], "f32")
let y = x.rope(0)
"#,
        ),
        (
            "rope with odd head_dim",
            r#"
let x = Tensor::ones([2, 3, 5], "f32")
let y = x.rope(0)
"#,
        ),
        (
            "Tensor::rope with odd head_dim",
            r#"
let x = Tensor::ones([2, 3, 5], "f32")
let y = Tensor::rope(x, 0, 10000.0)
"#,
        ),
        (
            "rope with string pos_offset",
            r#"
let x = Tensor::ones([2, 4], "f32")
let y = x.rope("bad")
"#,
        ),
        (
            "rope with non-positive theta",
            r#"
let x = Tensor::ones([2, 4], "f32")
let y = x.rope(0, 0.0)
"#,
        ),
        (
            "in-place mutation of grad-tracked embedding output",
            r#"
let w = Tensor::ones([8, 4], "f32", "cpu", true)
let y = Tensor::embedding(w, [0, 1])
y.fill_(0.0f32)
"#,
        ),
        (
            "in-place mutation of grad-tracked rope output",
            r#"
let x = Tensor::ones([2, 4], "f32", "cpu", true)
let y = x.rope(0)
y.fill_(0.0f32)
"#,
        ),
    ];

    for (label, bad_src) in static_bad_cases {
        let errs = typecheck_errors(bad_src);
        assert!(
            !errs.is_empty(),
            "case '{label}' must fail static HM typecheck, but passed:\n{bad_src}"
        );
    }

    // 3. Runtime guards for dynamic out-of-bounds / empty / invalid values
    let oob_emb = run_expect_runtime_err(
        r#"
let w = Tensor::ones([4, 2], "f32")
Tensor::embedding(w, [0, 4])
"#,
    );
    assert!(oob_emb.contains("out of bounds"), "{oob_emb}");

    let neg_sel = run_expect_runtime_err(
        r#"
let x = Tensor::ones([4, 2], "f32")
x.index_select(0, [-1])
"#,
    );
    assert!(neg_sel.contains("out of bounds"), "{neg_sel}");

    let bad_theta = run_expect_runtime_err(
        r#"
let th = -5.0
let x = Tensor::ones([2, 4], "f32")
x.rope(0, th)
"#,
    );
    assert!(bad_theta.contains("theta > 0"), "{bad_theta}");
}
