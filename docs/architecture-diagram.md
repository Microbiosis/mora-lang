# Mora 当前架构图（描述性）

> **Status**: Descriptive
>
> **Last verified commit**: `1200398b072d1725f1521771ca6de8a37d722fb2`
>
> **Verified by**: `cargo check --all-targets`、`cargo test --lib`、核心管线源码走查、生产代码模块依赖扫描
>
> **Authority**: 本文档描述当前实现，不构成语言契约；冲突按 [agent-context-authority.md](decisions/agent-context-authority.md) 处理。

本文档描述提交 `1200398b` 的实际架构：**单一执行管线**（`ControlProgram` SSA IR + 堆帧状态机 VM，绝无第二条解释器）、正交前端树（无损容错 Red-Green CST + 所有权 Typed HIR + 值语义 `SharedSiteId` GPU `KernelProgram`），以及零外部 Cargo 依赖。版本化历史与路线图不在本文档维护。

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

### 1.1 Module Dependency Graph（生产代码静态扫描）

> 扫描口径：扫描 `src/**/*.rs` 中的 `crate::<top-level>` 引用，排除注释、字符串、`#[cfg(test)]`、`tests.rs` 与 `test_support`。实线表示生产代码静态依赖；虚线表示当前双向耦合或动态重入。本图描述现状，不替代 [core-kernel-contract.md](core-kernel-contract.md) 的规范依赖矩阵。

```mermaid
flowchart BT
    subgraph LEAF["叶子 / 中立层"]
        COMMON["common"]
        LEX["lexer"]
        ERR["error"]
    end
    subgraph FRONT["前端 / 类型"]
        SYN["syntax"]
        HIR["hir"]
        TCK["typeck"]
    end
    subgraph EXEC["IR / 值 / 运行时"]
        MIR["mir::control"]
        VAL["value"]
        FLOW["flow"]
        RT["runtime"]
    end
    subgraph APP["编排 / 消费者"]
        PIPE["pipeline"]
        CLI["cli / main"]
        LSP["lsp / mora-lsp"]
    end

    LEX --> COMMON
    COMMON -. "cycle" .-> ERR
    ERR -. "cycle" .-> COMMON
    ERR -. "cycle" .-> TCK
    TCK -. "cycle" .-> ERR

    HIR --> SYN
    HIR --> LEX
    HIR --> COMMON
    HIR --> ERR
    TCK --> HIR
    TCK --> COMMON
    TCK -. "cycle" .-> VAL
    VAL -. "cycle" .-> TCK

    MIR --> HIR
    MIR --> COMMON
    MIR --> VAL
    MIR --> FLOW
    MIR --> ERR
    PIPE --> SYN
    PIPE --> HIR
    PIPE --> TCK
    PIPE --> MIR
    PIPE --> COMMON
    PIPE --> ERR

    RT --> MIR
    RT --> COMMON
    RT -. "cycle" .-> VAL
    VAL -. "cycle" .-> RT
    RT -. "cycle" .-> FLOW
    FLOW -. "cycle" .-> RT
    RT --> ERR
    RT -. "Import 动态重入" .-> PIPE
    VAL --> MIR
    VAL --> FLOW
    VAL --> COMMON
    VAL --> ERR
    FLOW --> VAL
    FLOW --> COMMON
    FLOW --> ERR

    CLI --> PIPE
    CLI --> MIR
    CLI --> RT
    CLI --> SYN
    CLI --> TCK
    CLI --> VAL
    CLI --> ERR
    LSP --> SYN
    LSP --> HIR
    LSP --> TCK
    LSP --> COMMON
    LSP --> FLOW
    LSP --> RT
    LSP --> VAL
    LSP --> ERR
```

| 模块 | 生产代码依赖 |
| :--- | :--- |
| `common` | `error` |
| `error` | `common`、`typeck` |
| `lexer` | `common` |
| `syntax` | 无顶层跨模块依赖 |
| `hir` | `syntax`、`lexer`、`common`、`error` |
| `typeck` | `hir`、`common`、`value`、`error` |
| `mir` | `hir`、`common`、`value`、`flow`、`error` |
| `pipeline` | `syntax`、`hir`、`typeck`、`mir`、`common`、`error` |
| `runtime` | `mir`、`common`、`value`、`flow`、`error`；`ControlInst::Import` 动态重入 `pipeline` |
| `value` | `mir`、`flow`、`runtime`、`typeck`、`common`、`error` |
| `flow` | `value`、`runtime`、`common`、`error` |
| `cli` | `pipeline`、`mir`、`runtime`、`syntax`、`typeck`、`value`、`error` |
| `lsp` | `syntax`、`hir`、`typeck`、`common`、`flow`、`runtime`、`value`、`error` |

**规范冲突（如实记录）**：`core-kernel-contract.md` §4 将允许依赖描述为 DAG，但当前生产代码存在 `common ↔ error`、`error ↔ typeck`、`typeck ↔ value`、`value ↔ runtime`、`flow ↔ runtime` 双向引用，以及 `runtime → pipeline` 的动态重入。本图不把现状洗成规范；是否以及如何收敛这些耦合，需要后续架构决策。

---

## 二、单一执行管线与正交前端树（当前实现）

> **核心约束**：**单一执行管线（绝无树遍历解释器）**。执行后端唯一收口至 `ControlProgram → runtime::vm`（及 GPU `TensorComputeDag` / `KernelProgram`）；前端按职责正交建树，均采用 Rust 编译期所有权 / 不可变红绿树，不以裸 `u32` Arena 降级编译期树不变量。

```mermaid
flowchart LR
    SRC[".mora 源码"] --> CST["Tree 1: Red-Green CST\n(无损 Trivia + Error 恢复\n服务 mora fmt 与容错 LSP)"]
    CST --> HIR["Tree 2: Owned HIR\n(NodeId + HirSpan + MacroScopeSet\n卫生宏作用域)"]
    HIR --> TYPECK["HM + Omega + Trait resolution\n→ Typed HIR (KernelProgram 单次降级)"]
    TYPECK --> CTRL_LOW["Single Lowering\nTyped HIR → ControlProgram\n→ verify_program"]
    CTRL_LOW --> CTRL_OPT["mir::control::optimize_program\n(OptLevel 0/1/2 + Perceus FBIP)"]
    CTRL_OPT --> VM_EXEC["runtime::vm::execute_program\n+ run_main_task (唯一执行管线)"]
    VM_EXEC --> IMP["ControlInst::Import\n(CheckedPath + AsyncIoReactor::run_fs\n+ 运行期强制 typeck 门禁)"]
    VM_EXEC --> PAR["ControlInst::Parallel\n(TaskScheduler::run_indexed_batch\n+ CRDT 环境归并)"]
    VM_EXEC --> IO_SYS["file.* / exec.*\n(CheckedPath + virtual_cwd + AsyncIoReactor\n+ TaskContext 协作取消)"]
    VM_EXEC --> EXT["Value::External(Arc<dyn HostObject>)\n(宿主扩展动态分派 / JSON 投影)"]
```

- **当前实现**：`syntax`（Red-Green CST）→ `hir`（Owned HIR，lower 拆为 mod/stmt/expr/type_ref）→ `typeck::elaborate` → `mir::control::lower::lower_typed` → `runtime::vm`。语言类型数据模型位于 `src/common/types/`（算法在 `typeck/model/`），`omega` / `kernel_bounds` / `nominal` 位于 `common/` 中立层；旧栈（`parser_v3` / `mir::witness` / `check_mir` / `typeck::hm` / `dispatch` / `parsed_doc_v3`）已从源码树删除；唯一生产入口是 `pipeline::compile_source`。
- **尚未进入当前管线**：trait `out` 参数与编译期 `einsum` 仍属路线图，不得当作已实现能力。
- **已知边界**：`TypedHirProgram` 当前主要作为“每个表达式都有类型结论”的覆盖门禁；`lower_typed_inner` 尚未消费全部 `TypeckResults`。运行期 `Import` 在缺少预编译模块时仍会重入 `pipeline::compile_source`。这些是已知缺陷，不是架构契约。
---

## 三、LSP 架构（`mora-lsp`）

- **入口**：[lsp.rs](../src/bin/lsp.rs) 运行于 OS 默认栈，启动 `lsp::server::Server::new().run()`。
- **有界 stdio 分帧**：[transport.rs](../src/lsp/transport.rs) 强制执行 `MAX_CONTENT_LENGTH`（16 MiB）、`MAX_HEADER_LINES`（64）、`MAX_HEADER_LINE_BYTES`（8 KiB）与冲突 `Content-Length` 拒绝。
- **统一 JSON 内核**：LSP 直接复用 `flow::json` 的唯一显式栈迭代 RFC 8259 解析器（`MAX_JSON_DEPTH = 256`），不保留第二份 JSON 实现。
- **缓存前端树**：`lsp::document::CachedDocumentTree { cst, hir, snapshot }` 在 didOpen / didChange 一次构建（CST 增量重解析），请求期只读，不重新解析 / 推断。
- **Provider 层**：[providers/mod.rs](../src/lsp/providers/mod.rs) 提供诊断、hover、补全、跳转、引用、重命名、文档符号、格式化与语义高亮。

---

## 四、当前管线证据索引

| 阶段 | 生产入口 / 实现 | 主要验证 |
|---|---|---|
| CST 解析 | [pipeline.rs](../src/pipeline.rs) 的 `parse_source_to_hir`、[syntax/parser.rs](../src/syntax/parser.rs) | `tests/cst_parse.rs`、`tests/cst_lossless.rs`、`tests/parser_recovery.rs` |
| HIR  lowering | [hir/lower/mod.rs](../src/hir/lower/mod.rs) | `tests/hir_lower.rs`、`tests/cst_hir_statement_parity.rs` |
| 类型精化 | [typeck/elaborate.rs](../src/typeck/elaborate.rs) | `tests/hir_hm_*`、`tests/strong_typing.rs` |
| Control SSA lowering | [mir/control/lower/mod.rs](../src/mir/control/lower/mod.rs) | `tests/lowering_new_path.rs`、`tests/pipeline_e2e.rs` |
| 优化与校验 | [mir/control/opt.rs](../src/mir/control/opt.rs)、[mir/control/ir](../src/mir/control/ir) | `tests/opt_*`、`tests/ssa_*` |
| VM 执行 | [runtime/vm/mod.rs](../src/runtime/vm/mod.rs) | `tests/w2_*`、`tests/w4_*`、`tests/p6_*` |
| 字节码与打包 | [mir/control/codec](../src/mir/control/codec)、[cli/bundle.rs](../src/cli/bundle.rs) | `tests/w4_mora_build_single_binary.rs` |
| LSP | [lsp/server.rs](../src/lsp/server.rs)、[lsp/document.rs](../src/lsp/document.rs) | `tests/lsp_*`、`tests/cst_lsp_incremental.rs` |

版本化历史与未来路线图分别由 `CHANGELOG.md`（历史细节见 [`archive/changelog/README.md`](archive/changelog/README.md)）与 [p6_v0113_master_plan.md](p6_v0113_master_plan.md) 承载；它们不是当前架构的 Normative 来源。
