# Mora 架构图（单一执行管线与正交前端树标准）

> 本文档对应 `d:\Github\mora-lang` 代码库实际实现与 P6 架构标准：**严守单一执行管线**（`ControlProgram` SSA IR + 堆帧状态机 VM，绝无第二条解释器），并在执行管线之前按职责正交演进编译期类型安全的树体系（无损容错 Red-Green CST + 所有权 Typed HIR + 值语义 `SharedSiteId` GPU `KernelProgram`），同时保持零外部 Cargo 依赖（`Cargo.lock == 1`）。

---

## 一、顶层分层架构

```mermaid
flowchart TD
    subgraph ENTRY["入口层 Binaries & CLI"]
        CLI["main.rs + cli/{mod,repl,bundle}.rs\nCLI runner / --check / --repl / build [--emit-bc] / install"]
        LSP_BIN["bin/lsp.rs\nLSP Server (mora-lsp)"]
    end

    subgraph FRONTEND["前端层 Frontend（正交前端树）"]
        LEX["syntax/lexer + parser\n无损词法 → Red-Green CST（容错，ErrorNode 不中断）"]
        HIR["hir/\nCST → Owned HIR（NodeId + HirSpan + MacroScopeSet\n+ 卫生宏作用域）"]
    end

    subgraph IR_OPT["中间表示、优化与 AOT 字节码 Control SSA IR"]
        TYPED["hir/{typed.rs,results.rs}\nTypedHirProgram（每个表达式都有类型结论）\n+ AnalysisSnapshot（LSP 只读投影）"]
        CTRL_IR["mir/control/ir/（mod / inst / program）\nControlProgram / BasicBlock / ControlInst\nControlTerminator + Purity + verify_program"]
        LOWER["mir/control/lower/\nTypedHirProgram → ControlProgram 纯单向降出\n（scope / expr / stmt / pattern / kernel）"]
        OPT["mir/control/opt.rs\nOptLevel (0/1/2): CopyProp / GVN-CSE / LICM / DCE"]
        CODEC["mir/control/codec/（mod / encode / decode）\nMORABC02 确定性 LEB128 字节码编解码 + FNV-1a 校验"]
    end

    subgraph TYPECK["静态类型检查层（单一求解器 + 单一检查入口）"]
        CHECK["typeck/elaborate.rs\nelaborate（唯一检查/装配入口）\n+ elaborate_for_lsp（只读快照）"]
        HM["typeck/hir_hm/\nHIR 上的 HM 推断（约束产生 + 效果行不动点）"]
        SOLVER["typeck/solver/\n前端中立的求解内核：unify / generalize / env / error / row / omega"]
        METHODS["typeck/methods/\n内建/方法/模块签名数据（唯一事实源）"]
        MODULES["typeck/modules/\n跨模块 import 符号预扫描 + 虚拟模块表"]
    end

    subgraph VM["单一执行内核 runtime/vm/"]
        VM_MOD["runtime/vm/mod.rs\nexecute_program / run_main_task / execute_value"]
        VM_ENGINE["runtime/vm/engine.rs\n堆帧 VM (Vec<CallFrame>)\nO(1) 尾调用 + 多发定界续延 + Import 门禁"]
        VM_CONT["runtime/vm/continuation.rs\nCapturedContinuation / CallFrame / ModuleGlobals"]
        VM_BUILTINS["runtime/vm/builtins.rs\n内建/模块/外部宿主/AD/DAG/KV/MemoryPool 分派"]
    end

    subgraph AI_RUNTIME["AI 原生计算图、高阶 AD、硬件 GPU 与资源调控"]
        AD["runtime/{autograd,autograd_higher_order}.rs\n多磁带任意阶 VJP/JVP/HVP + 反向图捕获"]
        DAG["runtime/{compute_dag,simd_kernels}.rs\nTensorComputeDag 4 遍融合 (FlashAttention/RmsNormLinear/LinearAct/Elementwise)\n+ DagMemoryPlan / DagPlanCache + AVX2/FMA & NEON 多线程内核"]
        GPU["runtime/gpu/{mod,cuda,vulkan,metal}.rs\n零依赖硬件 GPU 后端 (CUDA Driver+PTX 7.0 / Vulkan 1.0+SPIR-V / Metal MSL)"]
        KV_MEM["runtime/{kv_cache,memory_pool}.rs\nKVPageAllocator (CoW/配额/抢占/水位线) + 64B 对齐 Slab MemoryPool"]
    end

    subgraph RUNTIME["并发与宿主运行时 runtime/"]
        CORE["runtime/core.rs\nCoreRuntime + Arc<EngineShared> (scheduler / reactor / DagPlanCache / bundled_modules)"]
        SCHED["runtime/scheduler.rs\nTaskScheduler / MoraChannel / select_arms / MoraTaskHandle / TaskContext"]
        REACTOR["runtime/reactor.rs\nAsyncIoReactor (run_fs / run_blocking_io / MoraTcpListener / MoraTcpStream)"]
        FS["runtime/fs.rs\nFsPolicy (Unrestricted / Confined) / CheckedPath / virtual_cwd"]
        RAND["runtime/random.rs\n线程安全 PRNG 与 ambient random"]
    end

    subgraph COMMON_LAYER["公共数据与中立算法 common/"]
        COMMON_TYPES["common/types/\nType / ShapeType / DeviceType / DimExpr / EffectRow / TypeHint\n（数据模型唯一 home）"]
        COMMON_ALGO["common/{omega,kernel_bounds,nominal_registry}.rs\nPresburger 求解器 / kernel 共享内存边界证明 / 名义登记表\n（typeck 与 runtime 的共同中立层）"]
    end

    subgraph BUILTINS_VALUE["内建域、值与基础底座"]
        BUILTINS["runtime/builtins/\n纯方法分发 + registry + domain modules ({file,exec,math,stats,linalg,traits})"]
        VALUE["value.rs + value/{list,display,tensor}.rs\nValue (Channel/TaskHandle/Context/Tcp/Tensor/ComputeDag/KVAllocator/MemoryPool)\nEnvironment: HashMap + Arc<Environment> 父链"]
        FLOW["flow.rs + flow/json.rs + flow/numeric/\n数值塔 / type_name / 统一 RFC 8259 迭代 JSON"]
        ERR["error.rs\nMoraError / MoraResult 统一结构化错误"]
    end

    subgraph STD_WS["Workspace 标准库包与纯 Mora 标准库"]
        BIGINT["std/math/bigint (纯 Mora)\n独立 BigInt 标准库模块"]
        HTTP_MCP["std/net/http.mora & std/mcp.mora\n纯 Mora HTTP/1.1 (Router/Chunked/Keep-Alive/SSE) 与 MCP JSON-RPC 2.0 标准库"]
    end

    ENTRY --> FRONTEND
    FRONTEND --> TYPECK
    COMMON_LAYER --> FRONTEND
    COMMON_LAYER --> TYPECK
    TYPECK --> IR_OPT
    IR_OPT --> VM
    TYPECK --> VM
    VM --> AI_RUNTIME
    VM --> RUNTIME
    VM --> BUILTINS_VALUE
    AI_RUNTIME --> BUILTINS_VALUE
    RUNTIME --> BUILTINS_VALUE
```

---

## 二、单一执行管线与正交前端树（目标标准 vs 当前过渡态）

> **核心约束**：**单一执行管线 √（绝无树遍历解释器），非“单一 SSA 管线”教条**。执行后端唯一收口至 `ControlProgram → runtime::vm`（及 GPU `TensorComputeDag` / `KernelProgram`）；前端按职责正交建树，均采用 Rust 编译期所有权 / 不可变红绿树，不以裸 `u32` Arena 降级编译期树不变量。

```mermaid
flowchart LR
    SRC[".mora 源码"] --> CST["Tree 1: Red-Green CST\n(无损 Trivia + Error 恢复\n服务 mora fmt 与容错 LSP)"]
    CST --> HIR["Tree 2: Owned HIR\n(NodeId + DualSpan + MacroScopeSet\n卫生宏展开)"]
    HIR --> TYPECK["HM + Omega + Trait out + einsum\n→ Typed HIR (含单次降级 KernelProgram)"]
    TYPECK --> CTRL_LOW["Single Lowering\nTyped HIR → ControlProgram\n→ verify_program"]
    CTRL_LOW --> CTRL_OPT["mir::control::optimize_program\n(OptLevel 0/1/2 + Perceus FBIP)"]
    CTRL_OPT --> VM_EXEC["runtime::vm::execute_program\n+ run_main_task (唯一执行管线)"]
    VM_EXEC --> IMP["ControlInst::Import\n(CheckedPath + AsyncIoReactor::run_fs\n+ 运行期强制 typeck 门禁)"]
    VM_EXEC --> PAR["ControlInst::Parallel\n(TaskScheduler::run_indexed_batch\n+ CRDT 环境归并)"]
    VM_EXEC --> IO_SYS["file.* / exec.*\n(CheckedPath + virtual_cwd + AsyncIoReactor\n+ TaskContext 协作取消)"]
    VM_EXEC --> EXT["Value::External(Arc<dyn HostObject>)\n(宿主扩展动态分派 / JSON 投影)"]
```

- **当前状态（v0.113.0 C2d 完成）**：上图标准管线已落地——syntax（Red-Green CST）→ hir（Owned HIR，lower 拆为 mod/stmt/expr/type_ref）→ typeck::elaborate（hir_hm 按职责拆为 16 个文件）→ mir::control::lower（lower_typed 纯单向降出）→ runtime::vm。语言类型数据模型唯一位于 src/common/types/（算法在 typeck/model/），omega/kernel_bounds/nominal 在 common/ 中立层；旧栈（parser_v3 / mir::witness / check_mir / typeck::hm / dispatch / parsed_doc_v3）已从源码树删除；唯一生产入口是 pipeline::compile_source。
---

## 三、LSP 架构（`mora-lsp`）

- **入口**：[src/bin/lsp.rs](file:///d:/Github/mora-lang/src/bin/lsp.rs) 运行于 OS 默认栈，启动 `lsp::server::Server::new().run()`。
- **有界 stdio 分帧**：[src/lsp/transport.rs](file:///d:/Github/mora-lang/src/lsp/transport.rs) 强制执行 `MAX_CONTENT_LENGTH`（16 MiB）、`MAX_HEADER_LINES`（64）、`MAX_HEADER_LINE_BYTES`（8 KiB）与冲突 `Content-Length` 拒绝。
- **统一 JSON 内核**：LSP 直接复用 `flow::json` 的唯一显式栈迭代 RFC 8259 解析器（`MAX_JSON_DEPTH = 256`），不保留第二份 JSON 实现。
- **缓存前端树**：`lsp::document::CachedDocumentTree { cst, hir, snapshot }` 在 didOpen / didChange 一次构建（CST 增量重解析），请求期只读，不重新解析 / 推断。
- **Provider 层**：[src/lsp/providers/](file:///d:/Github/mora-lang/src/lsp/providers/mod.rs) 提供诊断、hover、补全、跳转、引用、重命名、文档符号、格式化与语义高亮。

---

## 四、演进路标（Wave 3 & Wave 4 状态）

1. **Wave 3 — Stage 3A（已完成）**
   - 词法严格分离无后缀整/浮点字面量并支持科学计数法、下划线、位宽后缀校验与 `**`/`@`/`!`；
   - 废除双检查器，收口为单一 `Span` 追踪 HM 约束求解器（`check_program_witnesses`、`TypeVarId::{Rigid, Meta}`、`Type::Error` 隔离、fail-closed `Unknown`、`BuiltinModule`、协变 `Result_`、值限制与 `range`/`rand_int`/`shape` 返回 `Int`）。
2. **Wave 2 架构遗留收口（已完成，覆盖 `tests/w2_closure_concurrency_and_lsp.rs` 与 `tests/w2_tcp_networking.rs`）**
   - 废除 HAMT `value/persistent.rs` 与 `VectorClock`/`Conflict` 耦合，`Environment` 收敛为扁平 `HashMap<String, Value>` + `Arc<Environment>` 父链，并从 `CoreRuntime` 拆出进程级共享 `EngineShared { scheduler, reactor }`；
   - 彻底解散 `src/interpreter/` 与 `Interpreter` 门面，下沉至 `src/runtime/builtins/` 与 `src/cli/repl.rs`；
   - 将 Go 式并发原语（`spawn` / 不变 `channel<T>` / 协变 `task_handle<T>` / `select` / `context` / `sleep`）与非阻塞异步 TCP 原语（`tcp_listen` / `tcp_connect` / `tcp_listener` / `tcp_stream`）端到端打通至前端、`ControlProgram` IR、HM 类型系统与堆帧 VM；
   - 将 LSP hover / completion 统一接入 `typeck::check_mir::infer_program_types` 与真实内建/模块清单。
3. **Wave 3 — Stage 3B & Stage 3C（已完成，覆盖 `tests/stage3b_tensor_and_static_checks.rs` 与 `tests/stage3c_traits_structs_slices_autograd.rs`）**
   - Stage 3B：引入一等 `Tensor<DType, Shape, Device>` 与未擦除的 `f16`/`bf16`/`fp8`/`i8`/`i4` 硬件精度、64 字节对齐紧凑存储与 5 项静态检查（DType/Shape/Device/Resource/Effect）；
   - Stage 3C：落地名义 `struct`/`enum`/`@tag`、源码级 `trait`/`impl`/`dyn`、默认与命名参数、多维零拷贝 `TensorSlice` 与反向自动微分 `grad`/`value_and_grad`/`no_grad`。
4. **Wave 4（已完成，覆盖 `tests/w4_*.rs` 与 `tests/p2_hardware_gpu_backends.rs`）**
   - 原生 `TensorComputeDag`（`trace_dag`）、4 遍深度算子融合（`FusedFlashAttention` + `FusedRmsNormLinear` + `FusedLinearAct` + `FusedElementwise`）、`DagMemoryPlan`/`DagPlanCache`、`DeviceBackend` 硬件 GPU 后端（CUDA Driver+PTX 7.0 / Vulkan 1.0+SPIR-V / Metal MSL + SIMD `AVX2+FMA`/`NEON` 多线程 CPU），以及任意阶 AD（`grad`/`jvp`/HVP、`src/runtime/compute_dag.rs`、`src/runtime/simd_kernels.rs`、`src/runtime/gpu/`、`src/runtime/{autograd,autograd_higher_order}.rs`）；
   - PagedAttention 式显存页表管理器 `KVPageAllocator`（配额/优先级抢占/水位线回调）与 64B 对齐 `MemoryPool`（`src/runtime/kv_cache.rs`、`src/runtime/memory_pool.rs`）；
   - 跨模块 `export`（含 `struct`/`enum`/`trait`/`impl`/参数规范）与菱形 `import` 符号传播，纯 Mora 编写的 `std/net/http`（含 Router/Chunked/Keep-Alive/SSE）与 `std/mcp`（含 Prompts/Struct Schema/Stdio）标准库；
   - Go 式 `mora build <file.mora> [--emit-bc] [-o <out>]` 零源码 `MORABC02` AOT 字节码单二进制与 `.morac` 打包执行（`src/mir/control/codec.rs`、`src/cli/bundle.rs`）。
