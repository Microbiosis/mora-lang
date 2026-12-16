# Mora v0.113.0 (Phase P6) Master Plan — Lean 4-Inspired Pure-Functional Zero-Copy, Symbolic Graph AD & Decidable Dependent Shapes

> **Frontend rewrite amendment (2026-12-04)**: P6-4/P6-5 中与类型结论、宏和前端树有关的规划已由 Accepted `ADR-frontend-type-system-rewrite` 吸收；本文件其余 P6 能力继续作为 Descriptive 历史与实施输入。运行期宏双轨、`preserve_globals_at_exit` 所服务的 REPL/动态代码路径均已删除，不再视为计划目标。现行契约以 `docs/core-kernel-contract.md` 与 `docs/mora-spec.md` 为准。

> **Status**: **Completed (`v0.113.0`) — P6-1 (`c7046f6`), P6-2 (`d874eb9` + `e6bff62`), P6-3A (`34efc5d`), P6-3B (`13cd3ea`), P6-3C/D (`f7130cd` + `9622703` + `a9eb2df`), P6-4 (`459bb7b` + `742e269`), P6-5 (`ae2decc` + `e236431`), Release (`e17bb95`) & Tree Architecture Stage A/B/C Committed**  
> **Baseline**: `v0.112.0` (`145e15d`, clean working tree on `main`), **0 external Cargo dependencies** (`Cargo.lock` == 1 package), **Rust `1.100.0` (edition 2024)**.  
> **Guiding Principle**: Strictly follows [AGENTS.md](file:///d:/Github/mora-lang/AGENTS.md) §0–§7 — **Single Execution Pipeline** (`ControlProgram → Stackful VM`, zero tree-walking interpreter) with orthogonal, compile-time-safe frontend trees (Red-Green CST + Owned Typed HIR + `SharedSiteId` KernelProgram), build underlying primitives before surface sugar, zero compatibility shims, zero third-party Cargo crates.

---

## 0. Strategic Goal & Architectural Boundary

`v0.110.0`–`v0.112.0` established Mora's **single execution pipeline** (`ControlProgram` SSA IR + M:N stackful VM with multi-shot algebraic effects), VRAM-resident GPU backends (`CUDA`/`Vulkan`/`Metal`/SIMD), W^X `native_jit`, distributed `ProcessGroup` v2, and pure-Mora `std/nn` + `std/net/http` + `std/mcp` stack.

> [!NOTE]
> **Architecture Standard Alignment (2026-11-27)**: Mora enforces a **Single Execution Pipeline** (`单一执行管线 √` — never a second interpreter), NOT a dogma of cramming all frontend analysis into a single SSA pass (`单一 SSA 管线 X`). Ahead of P6-3C/D/4/5, the frontend evolved through compile-time-safe orthogonal trees ([docs/tree_architecture_design_plan.md](tree_architecture_design_plan.md))：**Stage A** (`KernelProgram` `SharedSiteId` + 当前 `MORABC02` v8) → **P7 / E-1** (OS 原生事件底座) → **Stage C** (lossless, error-recovering `Red-Green CST` powering `mora fmt` & `mora-lsp` + 增量重解析) → **Stage B** (Owned `Typed HIR` replacing the historical `MirWitness` path and ordering `Typeck → Lower`，从 CST 一次写成)。历史顺序依据：旧 token→`MirWitness` 生成器会在 Stage C 被整体替换，因此先行建设 CST；现行生产前端只保留 `src/syntax` → `src/hir` → `src/macro` → `src/typeck` → `src/mir/control` → `src/runtime` 单一路径。

**Phase P6 (`v0.113.0`)** distills the five highest-leverage programming-language innovations from **Lean 4** (and **SciLean**) that directly elevate Mora's core identity as an **AI-native, purely functional-first, statically typed systems & cloud-native language**:

1. **Pure value semantics at C/CUDA in-place mutation speed** (Lean 4 Perceus / FBIP — Ullrich & de Moura, IFL 2019).
2. **Compile-time / graph-level symbolic reverse-mode AD fused jointly with forward execution** (SciLean symbolic adjoints).
3. **Decidable linear arithmetic over static tensor shapes & provably in-bounds indexing** (Lean 4 `omega` Presburger solver + `Fin n`).
4. **Unambiguous heterogeneous operators & mixed-precision tensor traits without type annotations** (Lean 4 `outParam` typeclasses).
5. **Lexically hygienic macros & domain-specific compile-time tensor elaborators** (Lean 4 *Beyond Notations* syntax scopes + typed `einsum`).

> [!IMPORTANT]
> **Explicit Non-Goals (Preserving Mora's Positioning)**:
> - **No interactive theorem-proving kernel (`Prop` / tactics / universes) or mandatory termination checker (`termination_by`)**: Mora targets long-lived Go-style concurrent HTTP/MCP servers, continuous-batching LLM engines, and rapid AI iteration; typechecking must remain 100% decidable and automatic with zero manual proof scripts.
> - **No `'do' Unchained` monad-transformer stack lowering**: Mora already models state (`let`/`assign` over Control SSA), early return, Go-style fibers (`spawn`/`select`/`channel`), and algebraic effects (`perform`/`handle` + `EffectRow`) natively in the compiler and VM.

```mermaid
flowchart LR
    P61["P6-1: Perceus / FBIP Reuse\nSSA Last-Use · O(1) Dict/List · Host/VRAM Tensor In-Place"]
    P62["P6-2: Symbolic DAG Autodiff\ndag.autodiff · Joint Fwd+Bwd Fusion · Checkpointing"]
    P63["P6-3: omega Shapes & fin<N>\nPresburger DimExpr Solver · where Guards · Kernel Bounds"]
    P64["P6-4: Trait out Parameters\nFunctional Dependencies · Heterogeneous @/*/+ Dispatch"]
    P65["P6-5: Hygienic Macros & einsum\nSyntax Scopes · Typed einsum Elaborator · v0.113.0"]
    P61 --> P62 --> P63 --> P64 --> P65
```

---

## Milestone P6-1: Perceus / FBIP Last-Use Ownership & In-Place Reset/Reuse ✅ (Converged & Acceptance-Verified)

### 1. Problem & Architectural Root Cause
Mora enforces immutable value semantics across `dict`, `list`, and `Tensor`. Previously:
- Immutable builders like `McpServer.tool(...)` ([std/mcp.mora](file:///d:/Github/mora-lang/std/mcp.mora)) and `Router.get(...)` ([std/net/http.mora](file:///d:/Github/mora-lang/std/net/http.mora)) cloned the entire `HashMap` on each `.set(k, v)`, turning $n$-step registration into $O(n^2)$ allocations.
- Functional residual updates like `let x = x + attn_out` or `let h = h.silu()` allocated a fresh 64B host buffer or `DeviceVramBuffer` even when the old `x` / `h` was dead immediately after the instruction.
- Even when an object had only one logical owner in user code, `VmEngine::read_reg` cloned the `RegSlot` while `frame.regs[vreg]` still retained its copy until overwritten or frame exit — bumping `Arc::strong_count` from `1` to `2` at the exact moment a builtin or tensor kernel inspected it, defeating `Arc::get_mut`!

### 2. Implemented Primitives & Design
- **Control SSA Backward Liveness, Ownership & Borrow Passing ([src/mir/control/ir/](file:///d:/Github/mora-lang/src/mir/control/ir), [liveness.rs](file:///d:/Github/mora-lang/src/mir/control/liveness.rs), [opt.rs](file:///d:/Github/mora-lang/src/mir/control/opt.rs), [codec/](file:///d:/Github/mora-lang/src/mir/control/codec))**:
  - Backward CFG fixed-point liveness pass computing `VReg`, `LocalSlot`, and `<main>`-private `GlobalSlot` liveness across `BasicBlock`s（现行 v8 所有权语义已随前端重写移除历史 `preserve_globals_at_exit` 字段，脚本/AOT `<main>` 统一按 liveness 转移或释放）。
  - Perceus ownership instructions `MoveLocal` / `MoveGlobal` / `DropLocal` / `DropReg` / `BorrowLocal` / `ProjectField`（`MORABC02` opcodes `55..=60`）with arbitrary-arity `KillMask`（inline `u64` 或 spill 多字，**无 64 操作数截断**、无指令后 `DropReg` 补丁）per-instruction `inst_kill_masks` / `term_kill_mask`, statically verified by `verify_program` / `verify_perceus_slot_moves` / `verify_perceus_kills`.
  - Cross-function `ControlFunction::param_borrows` inference (covering inspections, `Index`, `ProjectField`, comparisons, and tensor/stats reductions) driving call-site `BorrowLocal` + **帧槽地址借用**（`FrameLoans` + `SlotAddress`，全安全、可跨 M:N 纤程迁移）：调用点不克隆 16 字节寄存器的外层 `Arc<Value>`，按值读取 / 捕获 / 续延截取 / 尾调用时物化；`snapshot_loans` 在续延捕获前把引用解析为自包含值，`inherit_tail_owners` 在尾调用时移交调用者槽所有权。
- **Multi-Shot Continuation & CoW Struct Projection Safety ([src/runtime/vm/engine.rs](file:///d:/Github/mora-lang/src/runtime/vm/engine.rs), [continuation.rs](file:///d:/Github/mora-lang/src/runtime/vm/continuation.rs), [src/runtime/value/dict.rs](file:///d:/Github/mora-lang/src/runtime/value/dict.rs))**:
  - `VmEngine` maintains an $O(1)$ `active_handler_barriers: u32` counter (`debug_assert_eq!`-verified against `self.frames`): last-use register/slot takes and `ProjectField` destructive field extraction run only when `active_handler_barriers == 0`, degrading to $O(1)$ clones inside `handle` regions; `snapshot_loans` promotes every outstanding borrow before any continuation capture, and `push_script_frame_suspending` moves the loan ledger together with locals/regs.
  - 借入形参的按值物化只在唯一指令分发点 `VmEngine::step_script` 执行（`inst_local_uses` 对 61 个 `ControlInst` 变体**穷举分类**、无兜底分支），避免 `exec_inst` / `exec_spawn` / `exec_select` 各写一份而漂移。
  - `Value::StructInstance` 收敛为 `{ fields: Arc<Dict>, const_args: Arc<[(String, i64)]>, def: Arc<StructDefRuntime> }`；`ProjectField` 在唯一持有时经 `fields.remove_if_unique` 原地摘字段，共享时自动 $O(1)$ 克隆，零参 `impl` 方法（`b.summary()`）永远看到完整 `self`。
- **Zero-Copy In-Place Reuse Fast Paths (`Arc::strong_count == 1`)**:
  - **`Value::Dict`**: `.set(k, v)` and `.remove(k)` mutate the underlying `HashMap` via `Arc::get_mut` in $O(1)$ when uniquely owned — making immutable `McpServer` / `Router` builders $O(n)$ total time with zero syntax changes.
  - **`Value::List` ([src/runtime/value/list.rs](file:///d:/Github/mora-lang/src/runtime/value/list.rs))**: `.push(v)` and `.set(i, v)` mutate spine/tail chunks in place when `Arc::get_mut` succeeds.
  - **`Value::Tensor` ([src/runtime/value/tensor.rs](file:///d:/Github/mora-lang/src/runtime/value/tensor.rs), [math.rs](file:///d:/Github/mora-lang/src/runtime/builtins/math.rs) & GPU backends)**: Elementwise unary (`neg`, `exp`, `log`, `sin`, `cos`, `sqrt`, `abs`, `tanh`, `sigmoid`, `relu`, `gelu`, `silu`, plus `math.*` module equivalents via `call_math_method_fbip`) and binary (`+`, `-`, `*`, `/`) operations reuse a dead input's 64B host buffer or `DeviceVramBuffer` in place **if and only if all 5 safety predicates hold**:
    1. `Arc::strong_count == 1` after last-use register take;
    2. `is_contiguous_owned()` (`offset == 0`, canonical row-major strides — never mutates a shared slice/transpose view);
    3. `!autograd::is_tensor_tracked(t)` (not referenced by an active reverse-mode `AutogradTape` node or JVP dual);
    4. `!kv_cache::is_pinned_page(t)` (never mutates a shared RadixAttention CoW KV page);
    5. Output `(dtype, shape, device)` exactly matches the candidate buffer.
- **Telemetry & Verification**:
  - Built-in `fbip_stats() -> dict<string, int>` / `fbip_reset_stats() -> nil` 报告 `dict_inplace_reuses`、`list_inplace_reuses`、`tensor_host_reuses`、`tensor_vram_reuses`、`continuation_copy_fallbacks`、`borrowed_call_elisions`，以及 debug 构建下的 `regslot_heap_clones`（证明借入调用不克隆外层 `Arc<Value>`；release 编译为空、恒为 0）。
  - 专项测试 [p6_perceus_fbip_reuse.rs](file:///d:/Github/mora-lang/tests/p6_perceus_fbip_reuse.rs)（29 项）+ [p6_shared_payloads.rs](file:///d:/Github/mora-lang/tests/p6_shared_payloads.rs)（3 项，100,003 字节载荷的分配计数证明内建检查 / 通配 / 成功绑定分支零复制）= **32 项**：覆盖 O(1) `dict.set`/`list.push`、CoW 结构投影顺序无关与零参 `impl` 安全、借用零外层 `Arc` 克隆、CPU/GPU 原地复用（含 CUDA/Vulkan × f32/f64/f16/bf16 与 Vulkan f64 主机回写）、GPU 行归一化布局/溢出不变性、任意元数 `KillMask`（含 ≥64 位）、分支/闭包/切片别名零串写、`value_and_grad` 磁带保持、多发 `handle`/`resume` 重放安全、真实 `AdamW.step` + `no_grad` Transformer 前向。

### 3. Convergence Pass & Acceptance Closure (2026-11-26/27)

以 `AGENTS.md` §0 为唯一判据，把 P6-1 从"点状修补"重整为单一架构，并按"不是修而是向目标前进"（用户 2026-11-26 批注）逐条关闭验收反例：

- **8 项系统性不一致→单一架构**：管线倒置（lower 内联 Perceus → `lower_program` 纯 lowering）、liveness 分裂与 64 位 kill-mask 截断（单一 `SlotLiveness` + 任意元数 `KillMask`）、`unsafe` 裸指针借用（→ 安全 `SlotAddress` 帧槽借用）、`param_borrows` 半接线、双轨 `MethodCall`/`Len` 表（→ 单一 `resolve_method_call_slot`，修 0-D `Tensor.len()`=1 与自定义 enum `is_ok()` 被劫持两个真 bug）、容器/`String`/`MatchPattern` FBIP 半接线、`StructInstance` 冗余堆字段、`!t.requires_grad` 阻断 `AdamW.step`/`no_grad` 复用（→ 活跃 `AutogradTape` 跟踪判据）。
- **验收反例逐条闭合**（Codex 2026-11-26 23:38 验收报告）：
  1. GPU 归一化随内存布局变化 → 统一 origin/magnitude 数值定义，`p6_1_gpu_row_norm_is_layout_and_overflow_invariant` 在对称矩阵/转置视图/超大偏移/1e20 溢出上 CPU↔GPU 一致；
  2. 新旧 `.morac` 同版本号不可互读 → `BYTECODE_VERSION` 2→3，加载器解码前明确报版本不兼容（破坏性变更，v2 产物需重建）；
  3. 自定义方法借用摘要与运行时分派不一致 → 推断与验证器共用 `method_receiver_borrows`/`method_arg_borrows`，impl 摘要优先于内建名表；
  4. 只读检查/通配解构整份复制载荷 → `pattern.rs` 先结构检查后投影绑定，`p6_shared_payloads.rs` 以 100,003B 载荷分配计数钉住；
  5. 借用计数不能证明消除外层 `Arc` 克隆 → 帧槽地址借用 + debug 构建 `regslot_heap_clones` 观测（`p6_1_borrowed_calls_do_not_clone_the_outer_arc` 断言为 0）；
  6. Vulkan `f64` 显存复用为 0 → 无原生内核精度经主机计算写回同一 `DeviceVramBuffer` 并计入 `tensor_vram_reuses`（CUDA/Vulkan × f32/f64/f16/bf16 全矩阵断言复用=1）。
- **质量门禁（提交 `80fdee7` 前实测）**：`cargo fmt --all -- --check` 0 diff、`cargo clippy --all-targets --all-features -- -D warnings` 0 warning、`cargo test --all-targets -j 4 --no-fail-fast` **231 套件 / 1661 passed / 0 failed / 1 ignored**；`Cargo.lock` 保持 1 包 0 外部依赖，无 `std::env::temp_dir()`、无新增零引用 `pub fn`。

---

## Milestone P6-2: SciLean-Style Symbolic Adjoint `TensorComputeDag` & Joint Forward+Backward Fusion ✅ (Implemented & Acceptance-Verified)

### 1. Problem & Architectural Root Cause
Today Mora has two separate differentiation/execution paths:
1. Dynamic eager `grad` / `value_and_grad` ([src/runtime/autograd.rs](file:///d:/Github/mora-lang/src/runtime/autograd.rs)): flexible for arbitrary control flow and PyTrees, but dispatches backward kernels eagerly one-by-one without cross-op backward fusion, `DagMemoryPlan` static buffer coloring, or W^X `native_jit`.
2. Static `TensorComputeDag` ([src/runtime/compute_dag.rs](file:///d:/Github/mora-lang/src/runtime/compute_dag.rs)): performs 4-pass operator fusion (`FusedFlashAttention`, `FusedRmsNormLinear`, `FusedLinearAct`, `FusedElementwise`), `DagCostModel`, `DagMemoryPlan`, and W^X AVX2+FMA `native_jit` / GPU execution — **but only for forward graphs**.

### 2. Underlying Primitives & Design
- **Multi-Output `TensorComputeDag` ([src/runtime/compute_dag.rs](file:///d:/Github/mora-lang/src/runtime/compute_dag.rs))**:
  - Generalized `TensorComputeDag` to `outputs: Vec<usize>` (`output_count()`, `run_multi(inputs) -> list<Tensor>`, single-output `run()` guard), updated `DagMemoryPlan` liveness intervals, static buffer coloring, `DagPlanCache`, DOT/fingerprint, non-aliasing VRAM output isolation, and all 5 execution backends.
- **Symbolic Graph-to-Graph Reverse-Mode AD ([src/runtime/compute_dag/autodiff.rs](file:///d:/Github/mora-lang/src/runtime/compute_dag/autodiff.rs), [src/runtime/compute_dag/flash_bwd.rs](file:///d:/Github/mora-lang/src/runtime/compute_dag/flash_bwd.rs))**:
  - `dag.autodiff(wrt_indices?)` & first-class builtin `trace_value_and_grad_dag(f, params, extra_inputs...)` (wired through `BuiltinFnId::TraceValueAndGradDag`, `MORABC02` tag 53, VM, HM `tensor_mutate` purity check, and LSP; also fixed `HMInference::infer_method_call` to honor `Signature::min_arity`).
  - Complete symbolic VJP rules across all `DagOp` variants, including newly added `Tensor.log_softmax()`, contiguous `Slice ↔ Pad`, tracked `Cat ↔ Slice`, `Gather ↔ ScatterAdd`, broadcast `SumAxis`, analytic `FusedLinearAct` (all 6 activations) & `FusedRmsNormLinear`, and exact $O(S_q)$-memory tiled FlashAttention-2 backward (`FlashAttentionLse` + `FlashAttentionGrad` for `dQ`/`dK`/`dV`/`dMask` with GQA, `k_is_transposed`, and causal mask, zero $O(S_q \cdot S_k)$ allocation).
  - Full 5-backend `FusedEwStep::StepPos` & `FusedEwStep::Sign` (CPU SIMD, branchless AVX2/SSE2 W^X `native_jit`, CUDA PTX / Vulkan SPIR-V / Metal MSL opcodes `25`/`26`) so backward `Relu`/`Abs` derivatives fuse into `FusedElementwise`.
- **Joint Forward+Backward Optimization, Pass 0 CSE & Cost-Guided Checkpointing ([src/runtime/compute_dag/checkpoint.rs](file:///d:/Github/mora-lang/src/runtime/compute_dag/checkpoint.rs))**:
  - Pass 0 pure CSE + structural `0`/`1` folding + dead-adjoint pruning for non-`wrt` inputs + 4-pass joint `fuse()`.
  - `dag.autodiff_checkpointed(wrt_indices?, vram_budget_bytes)` & `dag.checkpoint(vram_budget_bytes)` using `DagCostModel` FLOPs/(bytes·span) scoring with `no_cse`-tagged pure closure rematerialization and peak-reduction rollback guard.
- **Pure-Mora `std/nn/optim.mora` Integration**:
  - Added `CompiledTrainStep`, `CompiledStepGrads`, `CompiledAdamWResult`, `compiled_train_step_new`, `forward_backward`, and `step_adamw` (integrating `AdamW`, `clip_grad_norm`, and `ProcessGroup.all_reduce_async`).
- **Verification (Measured)**:
  - `tests/p6_symbolic_dag_autodiff.rs`: **11/11 passed** (debug live GPU, `MORA_FORCE_CPU_EMULATION=1`, and `--release`), plus unit tests `native_wx_jit_step_pos_and_sign_avx2_sse2_f64_f32_exact` and `morabc02_roundtrips_trace_value_and_grad_dag_builtin_tag_53`.
  - Quality gates: `cargo fmt --all -- --check` 0 diff, `cargo clippy --all-targets --all-features -- -D warnings` 0 warnings, `cargo test --all-targets -j 4 --no-fail-fast` **232 suites / 1677 passed / 0 failed / 1 ignored**, `lsp_smoke` E2E passed, `pub_fn_zero_ref_census` 544 total / 22 zero-ref (0 new zero-ref), `Cargo.lock` == 1 package (0 external deps).

---

## Milestone P6-3: Presburger Linear Shape/Index Solver (`omega`-lite) & Bounded `fin<N>` Refinement ✅ (Implemented & Acceptance-Verified)

### 1. Problem & Architectural Root Cause
[src/common/types/type_def.rs](file:///d:/Github/mora-lang/src/common/types/type_def.rs) already defines `DimExpr::{Known, Symbolic, Var, BinOp(DimOp::{Add, Sub, Mul, Div}, ...)}`, yet the HM constraint solver previously equated symbolic dimensions largely by syntactic structure rather than algebraic equivalence. Consequently:
- Concatenating `Tensor<f32, [B, S1, D], gpu>` and `Tensor<f32, [B, S2, D], gpu>` along axis 1 cannot statically type as `Tensor<f32, [B, S1 + S2, D], gpu>` and later unify cleanly with `S2 + S1` or slice back `(S1 + S2) - S1 == S2`.
- Architectural invariants like Grouped-Query Attention (`N_HEADS % N_KV_HEADS == 0`, `D_MODEL == N_HEADS * HEAD_DIM`) can only fail at runtime instead of at `impl`/`fn` call sites.
- Indexing into tensors or GPU `shared tile: [f32; 256]` arrays inside `kernel` blocks lacks a static bounded-index type.

### 2. Underlying Primitives & Design
- **Zero-Dependency Presburger Linear Solver ([src/common/omega/](file:///d:/Github/mora-lang/src/common/omega), [src/common/omega.rs](file:///d:/Github/mora-lang/src/common/omega.rs))**:
  - Canonicalize affine `DimExpr`s into $c_0 + \sum_{i=1}^k c_i v_i$ ($c_i \in \mathbb{Z}$, with implicit domain invariant $v_i \ge 0$ for indices and $d_i \ge 1$ for tensor dimensions) plus commutative monomial multisets for static `reshape` volume equations ($\prod d_i = \prod d'_j$).
  - Implement a decidable, zero-dependency integer linear solver (~400 LOC pure Rust):
    - Integer Gaussian / GCD elimination for linear equalities (`D1 + D2 == D2 + D1`, `(S + P) - P == S`, `2 * D == D + D`);
    - Exact Fourier-Motzkin bound elimination with integer floor/ceil tightening (`0 <= idx < N`) for inequalities;
    - Constant-modulus divisibility verification (`H % KV == 0`, `(4 * K) % 4 == 0`).
  - Produce clear `TypeError::UnsatisfiedDimConstraint { constraint, context, span }` diagnostics.
- **Compile-Time `where` Dimension Guards & Shape-Arithmetic Tensor Builtins**:
  - Parse and enforce dimension `where` predicates on generic `struct`, `enum`, `trait`, `impl`, and `fn` declarations（`src/syntax/parser`、`src/syntax/format.rs`、`src/typeck/core/where_guard.rs`；旧 `task` 语法已移除）；**不改 `MORABC02` 载荷**——`encode_package` 只序列化 `opt_level` + 入口程序 + 模块程序，`Type` / `TraitInfo` / 声明表均不进字节码（版本口径见 [tree_architecture_design_plan.md](tree_architecture_design_plan.md) §3.1.1）：
    ```mora
    fn gqa_proj<const B: int, const S: int, const H: int, const KV: int, const DH: int>(
        q: Tensor<f16, [B, S, H * DH], cuda>,
        k: Tensor<f16, [B, S, KV * DH], cuda>
    ) -> Tensor<f16, [B, H, S, S], cuda> where H % KV == 0
    ```
  - Upgrade HM shape typing for `Tensor::cat` (`D1 + D2`), `split`/`chunk` (`D / K` with `D % K == 0`), `slice` with static/const bounds (`END - START` with `0 <= START <= END <= D`), and `reshape` static volume conservation (`B * S * (H * DH) == B * S * H * DH`).
- **Bounded Index Refinement Type `fin<N>` (`Type::Fin(DimExpr)`) & GPU `kernel` Bounds Proof**:
  - Add first-class `fin<N>` type across `Type`, `src/syntax/parser`, `src/syntax/format.rs`, and LSP；**不改 `MORABC02`**（`fin<N>` 为零开销擦除，只存在于 typeck；字节码载荷不含 `Type`）:
    - Checked constructor `fin<N>(i: int) -> option<fin<N>>`, compile-time literal check (`fin<4>(2)` OK, `fin<4>(5)` compile error!), `i.val() -> int`, `fin_range<N>() -> list<fin<N>>`, and `fin<M> -> fin<N>` widening whenever `omega` proves $M \le N$.
    - Indexing `tensor[i]` (1D/first-axis) or fixed-length vectors with `i: fin<D0>` is statically total.
  - **GPU `kernel` Shared-Memory Static Bounds Verification ([src/common/kernel_ir.rs](file:///d:/Github/mora-lang/src/common/kernel_ir.rs), [kernel_compiler.rs](file:///d:/Github/mora-lang/src/runtime/gpu/kernel_compiler.rs))**:
    - Propagate launch/guard facts (`if tid < 256 { tile[tid] = ... }`) into `omega`: statically reject provably out-of-bounds `shared` array accesses (e.g. accessing `tile[256]` on `shared tile: [f32; 256]`) at compile time and elide redundant clamping when `omega` proves `0 <= idx < LEN`.
- **Verification**:
  - Test suite `tests/p6_omega_shapes_and_fin.rs`: positive & negative HM tests for symbolic `cat`/`slice`/`reshape` commutativity & cancellation, GQA `where H % KV == 0` compile-time rejection on `H=12, KV=5`, `fin<N>` widening & out-of-bounds compile-time errors, and GPU `kernel` shared-memory static bounds proofs.

---

### 3. P6-3A Implementation Status (2026-11-27, commit `34efc5d`)

P6-3A（依赖面最小的纯类型系统地基）已落地并独立提交：当前实现位于 `src/common/omega/`（`src/common/omega.rs` 对外入口，零外部依赖）+ 全类型检查层接线，**零解析器 / 零字节码 / 零 VM / 零新语法**。

- **AffineExpr / MonomialProduct**：仿射正规形、单项式体积正规形与因子 GCD 消去；`DimExpr::simplify` / `compatible_with` 与广播形状检查统一走 `omega`（交换律、逆元消去、分配律、精确整除、单项式交换）。
- **OmegaContext**：Pugh 整数高斯/幺模模数消元、GCD 向上取整与反平行对收缩、Fourier-Motzkin Real/Dark/Gray Shadow，超步数/溢出/组合爆炸一律 fail-closed `Unknown`；`unify_dim_at` 接入线性/单项式合一（唯一元变量求解、整除矛盾拒绝、单项式消去），Defer 时保留结构化兜底。
- **静态形状算术**：`Tensor::cat` 列表字面量逐项推断（拼接轴符号求和、非拼接轴/秩/DType/Device 合一、负轴归一化）；`reshape` 在 `impl<const ...>` 作用域证明符号体积守恒并可证不等报错；符号切片/下标在可证时推导精确长度、拒绝可证空切片与可证越界下标，无法证明时保持原动态路径（运行时边界检查兜底）。
- **诊断**：新增 `TypeError::UnsatisfiedDimConstraint` 并贯通 HM→对外错误映射。
- **验证**：`p6_omega_solver_and_shapes`（4）+ `omega` 单元测试（4）全过；全仓 **233 套件 / 1688 passed / 0 failed / 1 ignored**，fmt/clippy/census/零依赖门禁全过；`pub fn` 零引用集合不变。
- **P6-3A 审阅收口项（P6-3B 必须一并闭合）**：
  1. **`active_const_params` 全作用域对齐**：当时仅在 `impl` 作用域（历史 `stage3c.rs`，现分布于 `src/typeck/core/` 与 `src/typeck/rules/`）填充，`fn`/`struct`/`enum` 体依赖 `shape_syms` 间接提取；P6-3B 落地 `where` 维度守卫时必须在 `fn`/`struct`/`enum`/`impl` 全作用域统一填充 `active_const_params` 并正确恢复。
  2. **维度约束诊断口径统一**：目前 `Tensor::cat`/`reshape`/切片走 `TypeError::UnsatisfiedDimConstraint`，而 `unify_dim_at` 线性矛盾仍映射为 `TypeError::UnificationFailure`；P6-3B 引入带精确 `Span` 的 `where` 守卫时应统一收敛维度矛盾的诊断表示（同时确保既有测试断言同步更新）。
  3. **`dim >= 1` 域不变量与运行时强制点双向互引**（**已于 P6-3B 闭合**）：已在 `src/common/omega.rs`（`positive_dim_context`）、`src/runtime/value/tensor.rs`（`checked_numel` / `Tensor::slice_nd`）及 `docs/mora-spec.md` §3.7 完成双向互引，并明确静态符号切片/下标检查为精度增强、运行时 `slice_nd` 边界检查兜底。
  4. `where` 维度守卫与 `fin<N>` 有界索引留待 P6-3C / P6-3D。

### 4. P6-3B Implementation Status (2026-11-27, commit `13cd3ea`)

P6-3B（零新语法 / 零 `MORABC02` 字节码变更）已落地并通过全量 CI 门禁：

- **路径敏感共享内存静态边界验证器**（`src/common/kernel_bounds.rs`，严格健全于 32 位回绕 `i32` 语义）：
  - **运行时强制域边界**：`launch_compiled_kernel` 与 `emit_spirv_words` 强制 `1 <= block_dim_a <= MAX_KERNEL_BLOCK_DIM (65535)` 与 `1 <= grid_dim_a <= i32::MAX`；`gid_a` 仅假设 `[i32::MIN, i32::MAX]`（不假设 `bid * bdim + tid` 无溢出），按需仅对 kernel 实际使用的坐标与 `i32` 参数灌注约束。
  - **逐算子无溢出侧条件**：`Add`/`Sub`/`Mul`/`Shl`/`Neg`/`Abs` 仅在 `OmegaContext` 证明结果严格落入 `[i32::MIN, i32::MAX]` 时生成仿射抽象，否则保守退化为不透明 `i32`；`assume_bool_expr` 仅采信溢出检查通过的线性比较（彻底杜绝 `if tid + 2147483647 + 1 < 4` 类回绕死分支误剪）；`Div`/`Rem`/`Shr` 显式校验 `0 <= lhs <= i32::MAX`。
  - **归纳无回绕 `while` 校验**：对单调递增/递减变量（排除嵌套循环内未知步长修改）按单次迭代最大步长证明归纳无回绕步 `init <= v <= i32::MAX ∧ cond(v) |= v + max_delta <= i32::MAX`（拒绝 `while i < i32::MAX { i = i + 2 }` 类回绕循环）。
- **按 Kernel IR 访问点身份绑定（零游标 / 与遍历顺序无关）**：**v0.113.0 树架构 Stage A 已把原 `SharedBoundsProofs<'a>`（`Store(*const KernelStmt)` / `Load(*const KernelExpr)` 指针键 + 生命周期 `'a`）升级为值语义 `SharedBoundsProofs { sites: HashMap<SharedSiteId, SharedAccessSafety> }`**：`LoadShared` / `StoreShared` 在 lowering 期获得单调分配的 `SharedSiteId`，随当前 `MORABC02` v8 载荷持久化。因此证明表不再借用 `&KernelProgram`，可独立 `Clone`、跨 `clone()` 与字节码往返命中（原实现会在克隆后全部落空并静默降级为 `NeedsRuntimeGuard`）。三后端仍直接调用 `safety_for_store(s)` / `safety_for_load(expr)`，未知或伪造站点在 debug 与 release 下一律 fail-closed；`decode_bytes` 额外校验站点身份唯一，重复即拒收畸形载荷。
- **HM 编译期拦截**：`infer_kernel_def` 与 `infer_gpu_kernel_method`（静态 `launch(..., block, ...)` 与 `emit_spirv_words(local_size)`）对可达路径上可证负索引或可证 `idx >= len` 直接报 `TypeError::UnsatisfiedDimConstraint`。
- **四端守卫消除与语义对等**（`kernel_compiler.rs` / `cuda.rs` / `metal.rs`）：
  - `ProvenInBounds`：CUDA PTX / Vulkan SPIR-V / Metal MSL **100% 消除**共享内存边界守卫，直接发射零开销原生访存（`cuda.rs` / `metal.rs` 对含 `shared` 的 kernel 按 `(content_hash, local_size)` 缓存特化编译产物，与 `vulkan.rs` 一致）。
  - `NeedsRuntimeGuard`：PTX（谓词化 `@%p_ok st/ld.shared` + 越界读置零）、SPIR-V（`StoreShared` 结构化 `OpSelectionMerge` 分支跳过 + `LoadShared` 无分支 `OpSelect` 零回退）、MSL（作用域临时变量判界跳过 + 三元零回退）与 CPU（`execute_kernel_cpu` 同步对齐越界写跳过/越界读置零）达成**四端位级语义对等**。
- **验证**：`kernel_bounds` 单元测试（7）+ `tests/p6_kernel_bounds.rs`（4，覆盖 8 项编译期拒绝含回绕条件反例、回绕条件/回绕循环 PTX/MSL 守卫保留、运行时 `block > 65535` 拒绝、PTX/SPIR-V/MSL 守卫消除与嵌套共享索引、CPU/CUDA/Vulkan 真机与 `MORA_FORCE_CPU_EMULATION=1` 全通过）。

---

## Milestone P6-4: Trait `out` Output Parameters (Functional Dependencies) & Heterogeneous Dispatch ✅ (Implemented & Acceptance-Verified)

### 1. Problem & Architectural Root Cause
In `v0.111.0` (P4-1), Mora introduced generic `trait`/`impl` and 9 overloadable operator traits (`Add`, `Sub`, `Mul`, `Div`, `Mod`, `Pow`, `MatMul`, `Neg`, `Eq`). However, when a trait represents a heterogeneous binary operation whose output type is uniquely determined by its inputs — such as:
- `Scalar * CustomTensor<N> -> CustomTensor<N>`,
- `QuantLinear<IN, OUT> @ Tensor<f16, [B, IN], D> -> Tensor<f16, [B, OUT], D>`,
- `Index<Idx, out Elem>` —
putting `Out` as an ordinary input type parameter forces HM inference to leave `Out` under-constrained unless the user annotates every intermediate `let` binding.

### 2. Underlying Primitives & Design
- **Syntax, Metadata & Formatter ([src/syntax/parser](file:///d:/Github/mora-lang/src/syntax/parser), [src/common/trait_info.rs](file:///d:/Github/mora-lang/src/common/trait_info.rs), [src/syntax/format.rs](file:///d:/Github/mora-lang/src/syntax/format.rs))**：
  > **前置依赖**：`out` 关键字与 `impl` 头的格式化实现依赖 Tree Architecture **Stage C** 的 CST 格式化器（`src/syntax/format.rs`）。[src/cli/fmt.rs](file:///d:/Github/mora-lang/src/cli/fmt.rs) 现仅为 `formatting.rs` 的转发入口，而 `formatting.rs` 在 Stage C 被删除，故 P6-4 不再引用它。
  > **字节码**：`out` 参数在 HM 两阶段合成中静态消解，不新增指令，**不改 `MORABC02` 载荷**；当前字节码已随前端重写升级至 v8（见 [core-kernel-contract.md](core-kernel-contract.md)）。
  - Support `out` modifier on trait type and `const` parameters:
    ```mora
    trait MatMul<Rhs, out Out> {
        fn matmul(self, rhs: Rhs) -> Out
    }
    ```
  - Upgrade built-in operator traits (`Add<Rhs = Self, out Out = Self>`, `Sub`, `Mul`, `Div`, `Mod`, `Pow`, `MatMul<Rhs, out Out>`) so existing single-parameter `impl Add for Vec2` (`Rhs = Self, Out = Self`) and new heterogeneous `impl MatMul<Vec<K>, Vec<M>> for Matrix<M, K>` both work seamlessly with zero shims!
- **Coherence Enforcement & Two-Phase HM Synthesis ([src/typeck/rules/traits.rs](file:///d:/Github/mora-lang/src/typeck/rules/traits.rs), [src/typeck/rules/trait_coherence.rs](file:///d:/Github/mora-lang/src/typeck/rules/trait_coherence.rs), [src/typeck/core/](file:///d:/Github/mora-lang/src/typeck/core))**:
  - **Functional-Dependency Coherence Check**: At `impl` registration time, reject any two `impl`s of the same trait whose `(Self, non-out params...)` heads overlap while synthesizing incompatible `out` arguments (`TypeError::ConflictingTraitOutParamImpl`).
  - **Input-Driven Output Unification**: During HM method/operator constraint solving, match candidate `impl`s exclusively against `(Self, non-out params...)` (plus P6-3 `where` guards). Once uniquely determined, immediately instantiate and unify the `out` type/const parameters into the active HM substitution — synthesizing exact return types through arbitrarily deep chained expressions (`let y = scale * (q_weight @ x) + bias`) with **zero type annotations**!
- **Verification**:
  - Test suite `tests/p6_trait_out_params.rs`: chained annotation-free heterogeneous `Matrix<M, K> @ Matrix<K, N> @ Vec<N>`, `f32 * QuantBlock`, coherence conflict compile-time rejection, **bytecode-isolation regression**（加入 `out` 后同一源码的 `MORABC02` v8 产物与不含 `out` 的产物逐字节一致，证明未触载荷）, and `mora fmt` idempotency（Stage C 的 CST 格式化器）。

---

## Milestone P6-5: Scope-Stamped Hygienic Macros, Type-Directed `einsum` Elaborator & `v0.113.0` Gate ✅ (Implemented & Acceptance-Verified)

### 1. Problem & Architectural Root Cause
1. Mora's `macro` system（当前由 [src/hir/](file:///d:/Github/mora-lang/src/hir) 的 `HirProgram` / `HirExpr` 承载并由 [src/macro/](file:///d:/Github/mora-lang/src/macro) 在编译期展开；历史 `MirWitness` 路径已删除，见 [tree_architecture_design_plan.md](tree_architecture_design_plan.md) §3.2.1）historically expanded raw identifier names directly into caller scope without hygiene marks, risking accidental variable capture between macro-internal `let tmp = ...` bindings and caller variables (or nested macro invocations).
2. Multi-axis tensor contractions in attention/SSM/MoE architectures currently require verbose sequences of `.transpose(...)` + `.reshape(...)` + `@` whose axis permutations are error-prone to read and maintain.

### 2. Underlying Primitives & Design
- **Lean 4-Style Syntax Hygiene Scopes ([src/hir/](file:///d:/Github/mora-lang/src/hir) 的 `HirExpr.scopes: MacroScopeSet` + `MacroScopeTable` + `ExpansionTable`, [src/macro/](file:///d:/Github/mora-lang/src/macro), [src/typeck/core/](file:///d:/Github/mora-lang/src/typeck/core))**：
  - Following Ullrich & de Moura (*Beyond Notations*, LMCS 2022), allocate a fresh monotonic `MacroScopeId` on every macro expansion step:
    - Identifiers introduced literally by a macro template carry `(raw_name, macro_scopes)` so macro-local `let` bindings never collide with caller variables or recursive outer/inner macro expansions（`macro_scopes` 存于 `HirExpr.scopes: MacroScopeSet`，由 `MacroScopeTable` 驻留，节点只存一个 `Copy` 句柄）。
    - Unquoted arguments spliced from the call site preserve the caller's lexical scope stack.
    - Provenance 由 `HirSpan { span, expansion: Option<ExpansionId> }` + `ExpansionTable::backtrace` 承载（单一 `span` + 可回溯展开链，取代历史 `DualSpan` 二元组；随当前 `MORABC02` v8 载荷持久化），用于编译器诊断与 `mora-lsp` hover/go-to-definition。
- **Compile-Time Type-Directed `einsum` Elaborator**:
  - First-class compile-time `einsum("spec", t1, t2, ...)` elaborator:
    - Parses Einstein notation (`"bshd,bkhd->bhsk"`, `"ij,jk->ik"`, `"bii->bi"`, `"bsd,df->bsf"`, `"...id,...jd->...ij"`) **at compile time** (compile error on malformed subscript syntax, unbound output index, or operand count mismatch).
    - Integrates directly with HM + P6-3 `omega`: verifies every operand's static rank, equates repeated contraction/batch indices across operands via `omega`, checks `DType` & `Device` alignment, and synthesizes the exact static output `Tensor<DType, [OutDims...], Device>` type!
    - Lowers into canonical `Transpose` + `Reshape` + batched `MatMul` + `SumAxis` IR nodes (zero runtime string parsing, zero naive scalar loops!) — meaning `einsum` automatically participates in P6-1 FBIP reuse, `trace_dag` operator fusion, P6-2 symbolic `dag.autodiff`, W^X `native_jit`, and CUDA/Vulkan/Metal GPU execution!
- **Flagship Showcase, Documentation & `v0.113.0` Release Sync**:
  - Add runnable showcase [examples/lean_fbip_symbolic_ad_and_omega.mora](file:///d:/Github/mora-lang/examples/lean_fbip_symbolic_ad_and_omega.mora) (registered in `tests/p3_cli_fmt_test_and_examples.rs`) exercising all 5 P6 pillars in one cohesive mini-GQA Transformer pipeline.
  - Add **Lean 4 & SciLean** section to [docs/influences.md](file:///d:/Github/mora-lang/docs/influences.md) documenting both the 5 adopted architectural mechanisms and the explicit boundary (why Mora omits Curry-Howard proof tactics, mandatory termination checking, and monad transformers).
  - Bump [Cargo.toml](file:///d:/Github/mora-lang/Cargo.toml) & `Cargo.lock` to `0.113.0` (**strictly 1 package / 0 external Cargo dependencies**), update [CHANGELOG.md](file:///d:/Github/mora-lang/CHANGELOG.md), [README.md](file:///d:/Github/mora-lang/README.md), [AGENTS.md](file:///d:/Github/mora-lang/AGENTS.md), and pass full CI gates (`cargo fmt --all -- --check`, `cargo clippy` on Windows + `x86_64-unknown-linux-gnu`, full `cargo test`, structural guards, and release `mora-lsp` `lsp_smoke`).

---

## Pre-Implementation `AGENTS.md` §0.5 Self-Check

- [x] **Derived from underlying primitives first?**
  - P6-1 builds CFG backward liveness + `active_handler_barriers`-guarded register move + `Arc` uniqueness reuse in IR/VM before any stdlib optimization.
  - P6-2 builds multi-output `TensorComputeDag` + symbolic `DagOp` VJP rules + cost-guided rematerialization directly in `compute_dag.rs`.
  - P6-3 builds a real integer linear arithmetic solver (`hm/omega.rs`) + `Type::Fin(DimExpr)` + `KernelProgram` bounds verification.
  - P6-4 builds `TraitInfo.out_params` + coherence checking + two-phase HM functional-dependency synthesis.
  - P6-5 builds `MacroScopeId` lexical hygiene + compile-time `einsum` lowering to `Transpose`/`Reshape`/`MatMul`/`SumAxis`.
- [x] **Zero compatibility layers or temporary shims?**
  - Existing traits (`Add`, `MatMul`, etc.) naturally use default `Rhs = Self, out Out = Self`; existing single-output `TensorComputeDag` is the `outputs.len() == 1` case of `outputs: Vec<usize>`; `MORABC02` format updates cleanly in lockstep.
- [x] **Covers full state, error paths, concurrency & atomicity?**
  - P6-1 explicitly guards multi-shot `handle`/`resume` continuations, `AutogradTape` primal captures, shared tensor views, and RadixAttention CoW KV pages.
  - P6-3/P6-4/P6-5 enforce compile-time HM errors (`UnsatisfiedDimConstraint`, `ConflictingTraitOutParamImpl`, `InvalidEinsumSpec`) rather than runtime panics.
- [x] **Aligned with Mora's functional + AI-native + cloud-native paradigm?**
  - Strengthens pure functional ergonomics (`dict`/`list`/`Tensor` value semantics at in-place C/CUDA speed) and compile-time AI safety without turning Mora into a manual proof assistant.
- [x] **Zero external Cargo dependencies?**
  - `Cargo.lock` remains strictly **1 package** (`mora`) across all 5 milestones.
