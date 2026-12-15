# Mora

[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.20628917.svg)](https://doi.org/10.5281/zenodo.20628917)
[![Release](https://img.shields.io/github/v/release/Microbiosis/mora-lang)](https://github.com/Microbiosis/mora-lang/releases/latest)
[![CI](https://github.com/Microbiosis/mora-lang/actions/workflows/ci.yml/badge.svg)](https://github.com/Microbiosis/mora-lang/actions/workflows/ci.yml)

**Mora** — an **AI-native statically-typed language** designed for **LLM internals, compute graphs & operators, LLM inference/training, and dynamic resource orchestration**, paired with **Go-style cloud-native concurrency** and general-purpose async networking & compile-time reflection primitives for building a wide range of high-performance network services and application protocols purely in Mora (with `std/net/http` and `std/mcp` as bundled examples — zero protocol hardcoding in the compiler core).

> **定位（v0.113.0）**：AI-native 静态类型语言，专为大模型底层、计算图与算子、大模型推理/训练与资源动态调控而设计；同时具备 Go 式云原生并发与异步 TCP/TLS、编译期 `#[tag(...)]` 结构体反射等通用正交原语，可直接以 Mora 语言自身构建各类高性能网络服务与应用层协议栈（标准库自带的 `std/net/http`、`std/mcp` 仅为典型范例，编译器与运行时核心零协议耦合）。

## Project definition

Mora is an **AI-native statically and strongly typed language** for LLM internals, compute graphs and operators, inference/training, and dynamic resource orchestration. Go-style concurrency, async networking, and compile-time reflection are orthogonal system primitives—not the project's center of gravity.

The direction is fixed by four architectural commitments:

1. **One execution pipeline**: source → Red-Green CST → owned HIR → type elaboration → `ControlProgram` SSA IR → stackful VM. Device operators lower to `TensorComputeDag` / `KernelProgram`.
2. **Static soundness first**: statically knowable errors are compile-time errors; no silent fallback, no compatibility shim, no second interpreter.
3. **Zero external Cargo dependencies** and a zero-protocol-coupled compiler/runtime core.
4. **Host primitives stay native**: pure Mora libraries provide high-level semantic composition, not pseudo-bootstrapping rewrites of OS, numeric, tensor, or byte-codec kernels.

[Architecture](docs/architecture-diagram.md) · [CHANGELOG](CHANGELOG.md) · [Influences](docs/influences.md) · [Spec](docs/mora-spec.md)

## Highlights

- **Phase P6 Lean 4–inspired semantics (v0.113.0)** — Perceus/FBIP last-use in-place reuse for `dict` / `list` / `Tensor`; SciLean-style symbolic `TensorComputeDag` joint forward+backward autodiff; decidable `omega` shape guards (`where H % KV == 0`) and bounded `fin<N>` indices; trait `out` functional dependencies for annotation-free heterogeneous `@` / `*` / `+` dispatch; and lexically hygienic compile-time macros plus type-directed `einsum` lowered to canonical tensor ops, demonstrated in `examples/lean_fbip_symbolic_ad_and_omega.mora`.
- **AI-native numeric, tensor, GPU `kernel` v2, distributed v2 & end-to-end pure-Mora LLM stack** — strict `Int` (`i64`, overflow-checked) vs `Float` (`f64`) literals with hardware low-bitwidth `DType` suffixes (`f16`, `bf16`, `fp8`, `fp8_e5m2`, `f32`, `f64`, `i4`..`i64`, `u8`..`u64`, `bool`) and bitwise operators (`&`, `|`, `^`, `<<`, `>>`), compile-time **Const Generics** (`struct Linear<const IN: int, const OUT: int>`, `enum`, `impl`) with `Tensor<DType, [IN, OUT], Device>` symbolic dimension unification, trait-driven operator overloading (`Add`/`Sub`/`Mul`/`Div`/`Mod`/`Pow`/`MatMul`/`Eq`/`Neg`), first-class source-level GPU **`kernel` v2 blocks** (workgroup `shared` memory, `sync_threads()` barriers, 2D/3D launch geometry, `buf<f16|bf16|u8|i32|f32|f64>`) compiling to CUDA PTX 7.0 / Vulkan SPIR-V 1.0 / Metal MSL / CPU with zero-copy VRAM execution, 64-byte aligned compact `Tensor<DType, Shape, Device>` (`cpu`/`cuda:N`/`vulkan:N`/`metal:N`, `t.is_vram_resident()`, `Tensor::devices()`, `Tensor::device_info()`, compact byte I/O `to_bytes`/`from_bytes`/`from_utf8`/`cat`) with persistent physical VRAM residency (`DeviceVramBuffer` + lazy D2H sync), zero-copy strided multi-dim slicing (`t[0..4, :, -1]`, `t[..., None]`), native matrix/tensor contraction `@` and power `**`, higher-order reverse/forward & recursive **PyTree** AD (`grad`/`value_and_grad` over `Tensor`, `list<Tensor>`, `dict<string, Tensor>` + `jvp`/`no_grad`, HVP), `TensorComputeDag` DType-safe algebraic optimization + 4-pass fusion (`FusedFlashAttention`, `FusedRmsNormLinear`, `FusedLinearAct`, `FusedElementwise`) + `DagCostModel` roofline analyzer (`dag.cost_report()`) + zero-dependency strict W^X (`RW -> RX`) x86-64 AVX2+FMA native JIT kernel emitter (for both `FusedElementwise` and register-blocked `FusedLinearAct` GEMM microkernels, `MORA_DISABLE_NATIVE_JIT=1`), zero-dependency native hardware GPU `DeviceBackend`s (NVIDIA CUDA Driver API + 13 PTX ISA 7.0 `f64`/`f32`/`f16`/`bf16` kernels & `CudaVramArena`, Vulkan 1.0 + 6 pure-Rust SPIR-V 1.0 compute shaders covering all 5 fused kernels & native `f16`/`bf16`, macOS Metal MSL 6 kernels) plus runtime-dispatched AVX2+FMA/NEON multi-threaded CPU kernels & `DagPlanCache`/`DagWorkspace`, physical-VRAM-backed PagedAttention + content-addressed **RadixAttention** `KVPageAllocator` (`cache_prefix`/`match_prefix`/`attach_prefix`/`swap_out`/`swap_in`, byte quotas, priority preemption & watermark callbacks) + 64-byte aligned slab `MemoryPool` (`memory_pool`), cooperative distributed **`ProcessGroup` v2** (bandwidth-optimal 2-phase Scatter-Reduce + AllGather TCP ring `all_reduce`, non-blocking P2P `send`/`recv`, 2D `TP × DP` `split`, and launch-ordered overlapped `all_reduce_async`), unified nanosecond `TraceProfiler` (`profiler()`, `dag.run_profiled()`, Chrome Trace JSON export), scalar/tensor math (`math.*`, `stats.*`, `linalg.*`, `random.*`), and pure-Mora embedded standard libraries (`std/nn/{layers,optim,tokenizer,serving,safetensors,gguf}`, `std/json`, `std/math/bigint`, `std/testing`, `std/net/tls`, `std/net/http` with HTTPS/Router/Chunked/Keep-Alive/SSE + `open_sse_post`, `std/mcp` with HTTP+HTTPS+SSE/Stdio/`prompts`/`Struct::schema()`, and `std/trace` with `trace_http_middleware()`) — **with zero third-party Cargo dependencies**.
- **Single-execution Control SSA backend, AOT bytecode & 16-byte unboxed M:N stackful VM** — Frontend syntax/type elaboration feeds a **single execution pipeline** (`ControlProgram` SSA IR + `verify_program` + `--opt=0/1/2` / `MORA_OPT`: CopyProp, GVN-CSE, LICM, DCE, Perceus FBIP last-use reuse — zero tree-walking interpreter) → heap-framed stackful VM (`runtime::vm`) with 16-byte hybrid unboxed `RegSlot` register file, `O(1)` tail-call optimization (100,000+ frames), unified `CapturedFrames` cooperative M:N fiber suspension (`FIBER_STEP_BUDGET`), zero-source precompiled `.morac` AOT bytecode v8 artifacts (`mora build <file> --emit-bc` / `mora app.morac`) and single-binary builds (`mora build <file> -o <bin>`). Older bytecode versions are rejected before payload decoding.
- **Bidirectional, conclusion-driven type system** — one Span-tracked Hindley-Milner solver with explicit `check`/`infer`, HM generalization, effect rows, numeric `Result<T, E>`, 5 AI-native static checks (`DType`, `Shape`, `Device`, `Resource`, `Effect`), nominal generic `struct` (with defaults & compile-time `#[tag(...)]`) / payload `enum`, source-level `trait`/`impl`/`dyn Trait`, default & named keyword arguments, rigid multi-character generic parameters (`<T, Dtype>`), ML Value Restriction, covariant `Result<T, E>` & `task_handle<T>`, invariant `channel<T>`, fail-closed recovery, and compile-time `ModuleGraph` verification. Structured `common::TypeckResults` drive lowering; missing conclusions fail closed.
- **Go-style cloud-native concurrency & zero-dependency native runtime** — first-class `spawn`, typed invariant `channel<T>` (unbuffered rendezvous & bounded FIFO), fair multi-arm `select` (`case recv`/`send`/`timeout`/`default`), hierarchical cooperative cancellation `context` (`task_handle<T>`), cancellable `sleep`, multi-threaded native `TaskScheduler`, non-blocking `AsyncIoReactor` (`tcp_listen` / `tcp_connect` / `tcp_listener` / `tcp_stream`), zero-dependency native OS TLS 1.2/1.3 (`tls_listen` / `tls_connect` / `tls_listener` / `tls_stream` via Windows Schannel & Unix OpenSSL/LibreSSL with strict CA & hostname verification + ALPN), and `FsPolicy` / `CheckedPath` filesystem confinement with isolated per-runtime virtual `cwd`.
- **Algebraic effects, dynamic dispatch & compile-time metaprogramming** — `perform` / `handle` with multi-shot delimited continuations (`resume`, `Value::Continuation`), source-level `trait` / `impl` & `dyn` trait dispatch (`as dyn`, default methods, supertraits), `HostObject` (`Value::External(Arc<dyn HostObject>)`) for opaque stateful host objects, chunked persistent `Value::List`, lexical `Environment` (`HashMap` + `Arc<Environment>` parent chain), typed pattern matching with guards, and owned-HIR hygienic macros with definition-site/call-site diagnostics. Runtime code values and dynamic source compilation are not part of the language.
- **LSP server (`mora-lsp`) & editor ecosystem** — stdio JSON-RPC 2.0 server with unified HM hover/completion (`infer_program_types`), bounded headers (`MAX_CONTENT_LENGTH`), shared iterative RFC 8259 JSON parser (`MAX_JSON_DEPTH = 256`), and integrations for VS Code, Neovim, Helix, Sublime Text, Vim, and Emacs.
- **10-language heritage** — Clojure, Common Lisp, Prolog, Lisp, Ballerina, StreamIt, APL, Logo, Smalltalk, Lean 4 & SciLean (see [docs/influences.md](docs/influences.md)).

## Install

Pre-built binaries at
[Releases](https://github.com/Microbiosis/mora-lang/releases/latest)
include both `mora` and `mora-lsp`.

| Target                  | Asset                                          |
|-------------------------|------------------------------------------------|
| Windows x86_64          | `mora-x86_64-pc-windows-msvc.zip`              |
| Linux x86_64 (glibc)    | `mora-x86_64-unknown-linux-gnu.tar.gz`         |
| Linux x86_64 (musl)     | `mora-x86_64-unknown-linux-musl.tar.gz`        |
| macOS Intel             | `mora-x86_64-apple-darwin.tar.gz`              |
| macOS Apple Silicon     | `mora-aarch64-apple-darwin.tar.gz`             |
| Docker (linux/amd64)    | `mora-docker-amd64.tar.gz`                     |

Add the extracted binary to `PATH`; you get both `mora` and `mora-lsp`.

From source (Rust stable toolchain):

```bash
cargo build --release     # builds target/release/mora and target/release/mora-lsp
```

## Quick start

```bash
mora script.mora                       # run a script
mora run script.mora                   # explicit run subcommand
mora build script.mora -o app          # compile into a zero-source MORABC02 v8 single binary
mora build script.mora --emit-bc -o a.morac  # emit precompiled .morac v8 bytecode artifact
mora a.morac                           # execute .morac bytecode directly (zero parse/typeck)
mora fmt [paths...] [--check] [--stdout]     # format Mora source files (shared with mora-lsp)
mora test [paths...] [--filter pat] [--jobs N] # discover & run *_test.mora / test_*.mora concurrently
mora profile script.mora [--out trace.json] [--summary] # run with TraceProfiler & export Chrome Trace JSON
mora bench [paths...] [--filter pat] [--iters N] [--warmup W] # run *_bench.mora percentile benchmarks
mora migrate [paths...] [--check | --apply]  # migrate legacy .mora sources to syntax v2
mora --opt=1 script.mora               # SSA optimization: 0=off / 1=basic / >=2=aggressive
mora --check script.mora               # type check only
mora install <url>                     # install a .mora script into vendor/
mora --version                         # print version
mora --help                            # print CLI help
mora-lsp                               # language server (stdio JSON-RPC)
```

## Language at a glance

```mora
// Matrix contraction (@), closures, lists, and pattern matching
fn linear_step(w, x) {
  return w @ x
}

let weights = [[1.0, 2.0], [3.0, 4.0]]
let input = [0.5, 1.5]
let activated = linear_step(weights, input).map(fn(v) { v ** 2.0 })
print("activated =", activated)

let classify = fn(n) {
  match n {
    x when x > 0 => "positive"
    0 => "zero"
    _ => "negative"
  }
}

print(classify(5))
```

| Concept            | Syntax                                                       |
|--------------------|--------------------------------------------------------------|
| Variables          | `let x = 1`, `let mut x = 2`, `x = x + 1`, `let lr: float = 1e-3`, `let s: string = ""` |
| Numeric literals   | `42` (`int`), `3.14` / `1e-4` (`float`), width suffixes (`1.0f16`, `1.0bf16`, `1.0fp8`, `8i8`, `255u8`) |
| Operators          | `+`, `-`, `*`, `/`, `%`, `**` (power), `@` (dot / matmul), `!` / `not`, `and`, `or`, `\|>` |
| Named functions    | `fn foo(x) { ... }`, `fn add(a: int, b: int) -> int { ... }` |
| Anonymous fns      | `fn(x) { x + 1 }`, `fn(x: int) { x + 1 }`                     |
| Lists              | `[1, 2, 3]`, `.map(fn)`, `.filter(fn)`, `.reduce(fn, init)`, `.shape()`, `.reshape(...)` |
| Dicts              | `{key: val}`, `dict.get("key")`                              |
| String methods     | `.len()`, `.upper()`, `.lower()`, `.trim()`, `.split()`, `.contains()`, `.replace()` |
| Control flow       | `if cond { ... } else { ... }`, `for x in list { ... }`, `while cond { ... }`, `match expr { ... }` |
| Concurrency        | `spawn f()`, `channel(cap)`, `select { ... }`, `context()`, `sleep(ms)`, `tcp_listen`/`tcp_connect`, `tls_listen`/`tls_connect` |
| Tensors & Autograd | `Tensor::zeros([m, n])`, `t[0..2, :, None]`, `grad(f)`, `value_and_grad(f)`, `jvp(f, x, dx)`, `no_grad { ... }` |
| Compute DAG & Pool | `trace_dag(fn, ...)`, `dag.fuse()`, `dag.cost_report()`, `dag.run_profiled(...)`, `kv_allocator(...)`, `memory_pool(max_bytes)` |
| GPU Kernels & Dist | `kernel k(x: buf<f32>, ...) { ... }`, `k.launch(...)`, `process_group(n)`, `tcp_process_group(r, n, addrs)`, `profiler()` |
| Algebraic effects  | `perform Name(arg)`, `handle Name { ... } { ... resume(...) }` |
| Dyn dispatch & OO  | `trait` / `impl` (incl. `Add`/`Mul`/`MatMul`/... op overloading), `expr as dyn Name`, `dyn Name<T>` |
| Modules            | `mod "path"`, `use path`, `pub fn/let/struct/enum/trait/impl`, `std/net/http`, `std/net/tls`, `std/mcp`, `std/nn/safetensors`, `std/nn/gguf`, `std/trace`, `std/sync` |
| Types & ADTs       | `type Name = TargetType`, `enum Name<const N: int> { ... }`, `struct Name<const D: int> { ... }` (with defaults & `#[tag(...)]`) |
| Metaprogramming    | `macro name(params) { ... }`, compile-time `quote` / `quasiquote` templates, hygienic scope and expansion backtraces |

## Static Hindley-Milner type checking

```mora
let name: string = "mora"
let steps: int = 42
let scale: float = 0.5

fn add_steps(a: int, b: int) -> int {
  return a + b
}

let total = add_steps(steps, 8)
let inc = fn(x: int) { x + 1 }
print(name, inc(total), scale)
```

Type checking runs automatically before execution and on `mora --check <file>` (emitting `Type error at line N: ...` on mismatches). Unsuffixed integers (`42`) infer as exact 64-bit `int`, floating-point literals (`0.5`, `1e-3`, `1.0f32`) infer as `float`, and generic closures follow ML Value Restriction.

## Cloud-native concurrency (Go-style channels & `select`)

```mora
let ch = channel(1)
let ctx = context()

let h = spawn fn() {
  ch.send(42)
  return 100
}

let msg = select {
  case v = ch.recv() => v + 1
  timeout(500) => -1
}

print("msg =", msg, "task =", h.join(), "cancelled =", ctx.is_cancelled())
```

## Algebraic effects & multi-shot continuations

```mora
let total = handle Flip {
  let a = perform Flip()
  let b = perform Flip()
  a + b
} {
  resume(1) + resume(10)
}

print(total)
```

## Standard library builtins

| Namespace   | Highlights |
|-------------|------------|
| `json.*`    | `json.parse(text)`, `json.stringify(value)` |
| `file.*`    | `read_text`, `write_text`, `append_text`, `read_bytes`, `write_bytes`, `exists`, `is_file`, `is_dir`, `size`, `list`, `mkdir`, `remove`, `rename`, `copy`, `touch`, `cwd`, `chdir`, `home_dir`, `join`, `abs`, `basename`, `dirname`, `extname` |
| `exec.*`    | `exec.run(...)`, `exec.parallel(...)` |
| `math.*`    | scalar math helpers (`abs`, `floor`, `ceil`, `round`, `sqrt`, `pow`, `exp`, `ln`, `log2`, `log10`, trigonometry, `is_nan`, `is_infinite`, `is_finite`, ...) |
| `stats.*`   | `sum`, `mean`, `median`, `variance`, `stddev`, `percentile`, `histogram`, `cov`, `corr`, ... |
| `linalg.*`  | `dot`, `norm`, `transpose`, `matmul`, `cross`, `outer`, `det`, `inv`, `solve`, `trace`, ... |
| `random.*`  | deterministic / ambient PRNG helpers (`seed`, `rand`, `rand_int`, `normal`, `choice`, `shuffle`, ...) |

Embedded pure-Mora standard library modules live under `std/`: `mod "std/math/bigint"`, `mod "std/testing"`, `mod "std/sync"`, `mod "std/nn/safetensors"`, `mod "std/nn/gguf"`, `mod "std/net/tls"`, `mod "std/net/http"`, `mod "std/mcp"`, and `mod "std/trace"`. Module dependencies close in the compile-time `ModuleGraph`; execution consumes only precompiled `ControlProgram` modules. First-class assertions `assert(cond, msg?)` and polymorphic `assert_eq(a, b, msg?)` are built into the VM, type checker, and `MORABC02` v8 bytecode format.

## LSP & editor support

`mora-lsp` speaks JSON-RPC 2.0 over stdio and provides diagnostics (`publishDiagnostics`), HM-backed hover and completion, go-to-definition, references, rename, document symbols, formatting, semantic tokens, and folding ranges.

Smoke check:

```bash
cargo run --release --example lsp_smoke -- ./target/release/mora-lsp
```

See [editors/](editors/) for the six supported editors:

| Editor        | Folder                       | Format                       |
|---------------|------------------------------|------------------------------|
| VS Code       | [vscode/](editors/vscode/)   | VSIX, TextMate grammar in `package.json` |
| Neovim        | [neovim/](editors/neovim/)   | `lua/mora-lsp.lua`           |
| Helix         | [helix/](editors/helix/)     | `languages.toml`             |
| Sublime Text  | [sublime/](editors/sublime/) | `mora.sublime-settings`      |
| Vim           | [vim/](editors/vim/)         | `ftplugin/mora.vim`          |
| Emacs         | [emacs/](editors/emacs/)     | `mora-mode.el`               |

## Architecture & modules

```
.mora ──► SourceProvider + ModuleGraph (compile-time dependency closure)
        ──► Frontend (Lexer → Red-Green CST → Owned HIR → hygienic macro expansion)
        ──► Bidirectional type checks (HM + Omega + effect rows + 5 AI-native checks)
        ──► TypedHirProgram + common::TypeckResults (structured diagnostics)
        ──► Single Execution Pipeline: typed lowering → ControlProgram v8 (verify + opt + Perceus FBIP)
        ──► runtime::vm (stackful VM) + runtime::scheduler / runtime::reactor (zero-dependency native)
                ├──► traits / algebraic effects / closures / delimited continuations
                ├──► spawn / channel<T> / select / context / sleep / AsyncTcpListener
                ├──► TensorComputeDag / CUDA PTX / Vulkan SPIR-V / Metal MSL / AVX2+NEON / GPU kernel
                ├──► json.* / file.* (FsPolicy + CheckedPath) / exec.* / math.* / stats.* / linalg.* / random.*
                └──► Value::External(Arc<dyn HostObject>) host extensions
                                ▼
                LSP (mora-lsp) ──► stdio transport + JSON-RPC + read-only analysis snapshots
```

Key modules under `src/`:

- `syntax/` — lossless lexer, resilient Red-Green CST parser, incremental reparse, and canonical formatter
- `hir/` — owned HIR with private `NodeId` identity, `HirSpan` provenance, macro scope tables, and `TypeckResults` side tables
- `pipeline.rs` — the only production compilation entry: CST → HIR → elaborate → `lower_typed` → verify/optimize
- `mir/control/` — single execution SSA IR (`ControlProgram`, `BasicBlock`, `ControlInst`, `ControlTerminator`), conclusion-driven lowering, verifier, Perceus FBIP ownership/liveness, optimizer (`OptLevel`), and deterministic `MORABC02` v8 LEB128 bytecode codec
- `typeck/` — bidirectional Span-tracked Hindley-Milner solver, effect-row and tensor rules, compile-time `ModuleGraph`, and structured `common::TypeckResults` production
- `runtime/` — 16-byte unboxed `RegSlot` / `CapturedFrames` M:N stackful VM (`vm/`), `CoreRuntime`, process-shared `EngineShared`, `TaskScheduler` / `MoraChannel` / `AsyncIoReactor` (`scheduler.rs`, `reactor.rs`), native OS TLS 1.2/1.3 (`tls/`), reverse/forward/higher-order autograd (`autograd.rs`, `autograd_higher_order.rs`), `TensorComputeDag` (`DagCostModel` + algebraic opt + fusion, `compute_dag.rs`), AVX2/NEON `simd_kernels.rs` + zero-dependency strict W^X x86-64 native JIT (`native_jit.rs`), zero-dependency hardware GPU drivers & custom `kernel` compiler (`gpu/{mod,cuda,vulkan,vulkan_spirv,metal,kernel_compiler}.rs`), PagedAttention `KVPageAllocator` (`kv_cache.rs`), 64B slab `MemoryPool` (`memory_pool.rs`), distributed `ProcessGroup` (`distributed.rs`), nanosecond `TraceProfiler` (`profiler.rs`), built-in domain/method handlers (`builtins/`), and `FsPolicy` / `CheckedPath` confinement (`fs.rs`)
- `runtime/value/` & `runtime/value_ops/` — runtime-internal `Value` shape, tensor/list/dict/bytes storage, JSON adapter, truthiness/equality, and overflow-checked numeric tower
- `lsp/` — bounded stdio transport, JSON-RPC router, and HM-unified LSP providers
- `cli/` — shared CLI compilation, canonical source formatter (`fmt.rs`, shared with `mora-lsp`), deterministic v2 migration tool (`migrate.rs`), native `TaskScheduler`-backed test runner (`test_runner.rs`), profiler (`profile.rs`), microbenchmark runner (`bench.rs`), zero-source `MORABC02` v8 single-binary bundler (`bundle.rs`), and path helpers
- `std/` — pure-Mora standard libraries (`std/nn/{layers,optim,tokenizer,serving,safetensors,gguf}.mora`, `std/sync.mora`, `std/json.mora`, `std/math/bigint.mora`, `std/testing.mora`, `std/net/tls.mora`, `std/net/http.mora` with HTTPS/Router/Chunked/Keep-Alive/SSE + `open_sse_post`, `std/mcp.mora` with Tools/Resources/Prompts/`Struct::schema()`/HTTPS/Stdio, and `std/trace.mora` with `trace_http_middleware()` & Chrome Trace JSON)
- `common/diagnostic.rs` + `error.rs` — structured compiler `Diagnostic` (code, severity, labels, notes, suggestions) shared by CLI/LSP, plus domain-typed runtime/I/O `MoraError` / `MoraResult`

### Architecture evolution (Wave 1–4 + Phase P3 / P4 / P5 / P6)

- **Wave 1 (Completed, v0.110.0)** — Decoupled application-layer DSL constructs from the compiler core; extracted `BigInt` into `std/math/bigint` (a pure-Mora standard library module) and focused the core runtime on language primitives and 7 foundational modules.
- **Wave 2 (Completed, v0.110.0)** — Unified execution around the single-execution `ControlProgram` SSA IR & heap-framed stackful VM (`O(1)` tail-call optimization, multi-shot delimited continuations), zero-dependency native `TaskScheduler` & `AsyncIoReactor`, Go-style `spawn`/`channel<T>`/`select`/`context`/`sleep`, first-class async TCP (`tcp_listen`/`tcp_connect`/`tcp_listener`/`tcp_stream`), `FsPolicy`/`CheckedPath` sandboxed I/O, `HostObject` extensibility, and HM-unified `mora-lsp`.
- **Wave 3 — Stage 3A / 3B / 3C (Completed, v0.110.0)** — Stage 3A delivered strict `Int`/`Float` lexical precision, low-bitwidth suffixes (`f16`/`bf16`/`fp8`/`i4`..`i64`), `**`/`@`/`!`, and the single Span-tracked HM constraint solver. Stage 3B added first-class `Tensor<DType, Shape, Device>` with 64-byte aligned packed storage and 5 static checks (DType, Shape, Device, Resource, Effect). Stage 3C delivered nominal `struct`/`enum`/`@tag` reflection, source-level `trait`/`impl`/`dyn`, default & named keyword arguments, zero-copy multi-dim `TensorSlice`, and reverse-mode `grad`/`value_and_grad`/`no_grad`.
- **Wave 4 — Track 4-1 / 4-2 / 4-3 + P1/P2 (Completed, v0.110.0)** — Native `TensorComputeDag` (`trace_dag`) with 4-pass fusion (`FusedFlashAttention` tiled online-softmax FlashAttention-2, `FusedRmsNormLinear`, `FusedLinearAct`, `FusedElementwise`), zero-dependency dynamic hardware GPU `DeviceBackend`s (NVIDIA CUDA Driver API + PTX ISA 7.0 `f64` kernels & `CudaVramArena`, Vulkan 1.0 + pure-Rust SPIR-V 1.0 compute shaders, macOS Metal MSL) plus `AVX2+FMA`/`NEON` multi-threaded `CpuDeviceBackend`, compile-time `DagMemoryPlan` physical scratch-buffer reuse & `DagPlanCache`, arbitrary-order AD (`grad(grad(f))`, `jvp(grad(f), x, v)` exact HVP, `trace_dag(grad(f))`), PagedAttention-style `KVPageAllocator` (`kv_allocator` with byte quotas, priority preemption & watermark callbacks) & 64B slab `MemoryPool` (`memory_pool`), zero-source `MORABC02` precompiled bytecode `mora build` single-binary & `.morac` execution, and pure-Mora `std/net/http` (Router/Chunked/Keep-Alive/413/SSE) & `std/mcp` (Tools/Resources/Prompts/`Struct::schema()`/Stdio) standard libraries.
- **Phase P3 (Completed, v0.110.1)** — Persistent GPU VRAM residency (`DeviceVramBuffer` + lazy D2H sync + physical-VRAM KV pages), native `f16`/`bf16` kernels & full 5-kernel Vulkan/Metal parity (`vulkan_spirv.rs`), pure-Mora `std/nn/safetensors` & `std/nn/gguf` weight loaders/serializers over compact byte tensors, zero-dependency native OS TLS 1.2/1.3 (Windows Schannel / Unix OpenSSL) & HTTPS/MCP-over-HTTPS, and first-class `mora fmt` / `mora test` CLI toolchain + `assert`/`assert_eq`.
- **Phase P4 (Completed, v0.111.0)** — Compile-time Const Generics (`struct`/`enum`/`impl` + `Tensor` symbolic dimension unification) and 9 built-in operator traits (`Add`..`Neg`), source-level GPU `kernel` blocks compiling to CUDA PTX 7.0 / Vulkan SPIR-V 1.0 / Metal MSL / CPU with zero-copy VRAM dispatch, 16-byte unboxed `RegSlot` register file & unified `CapturedFrames` cooperative M:N fiber suspension, `DagCostModel` roofline analyzer + DType-safe algebraic optimizer + zero-dependency strict W^X (`RW -> RX`) x86-64 AVX2/SSE2 native JIT, cooperative distributed `ProcessGroup` collectives (in-process VRAM-preserving & live `AsyncIoReactor` TCP ring), and unified nanosecond `TraceProfiler` + pure-Mora `std/trace` Chrome Trace JSON exporter.
- **Phase P5 (Completed, v0.112.0)** — Module inventory 100% closure (`MoraResult<T>`, static resource quotas, unified ambient effects, `std/json`), Go-1.22 per-iteration loop closure scoping (`FreshLocalCell`), GPU `kernel` v2 (`shared` memory, `sync_threads()`, 2D/3D launch geometry, `buf<f16|bf16|u8|i32>`, bitwise operators across PTX/SPIR-V/MSL/CPU), content-addressed RadixAttention prefix trie + GPU KV swap-out/swap-in, strict W^X x86-64 AVX2+FMA register-blocked `FusedLinearAct` GEMM JIT, distributed `ProcessGroup` v2 (2-phase Scatter-Reduce + AllGather TCP Ring AllReduce, P2P `send`/`recv`, 2D `TP × DP` `split`, launch-ordered `all_reduce_async`), recursive PyTree `grad`/`value_and_grad`, lexical module imports, pure-Mora `std/nn/{layers,optim,tokenizer,serving}` LLM stack, `mora profile` / `mora bench` CLI, and the flagship `examples/llm_train_and_serve_e2e.mora` showcase.
- **Phase P6 (Completed, v0.113.0)** — Lean 4/SciLean-inspired pure-functional systems layer: Perceus/FBIP last-use in-place reuse, symbolic `TensorComputeDag` joint forward+backward autodiff (`dag.autodiff` / checkpointing), decidable `omega` shape constraints (`where` guards, `fin<N>` bounded indices, `Tensor.split`/`chunk`), trait `out` functional dependencies with heterogeneous operator dispatch, compile-time hygienic macros, and type-directed `einsum` lowered to canonical `Transpose`/`Reshape`/`MatMul`/`SumAxis`/`Gather` tensor ops; standard-library sink of sync/STM primitives (`std/sync`), single production `typeck/core` with `TypeArena`/`SymbolId` and `MORABC02` v8, and the flagship `examples/lean_fbip_symbolic_ad_and_omega.mora` showcase.

## Examples & tests

Run the runnable showcase scripts in `examples/` or the full test suite:

```bash
cargo run -- examples/hm_basic_demo.mora
cargo run -- examples/ai_compute_dag_and_autograd.mora
cargo run -- examples/ml_weights_safetensors_gguf.mora
cargo run -- examples/cloud_http_https_mcp.mora
cargo run -- examples/llm_train_and_serve_e2e.mora
cargo run -- examples/lean_fbip_symbolic_ad_and_omega.mora
cargo test --all-targets
```

## License

BSD-3-Clause — see [LICENSE](LICENSE).
Copyright (c) 2026 Microbiosis.
