# Mora 当前架构图（描述性）

> **Status**: Descriptive
>
> **Last verified commit**: `8ac935729d9aa8512866ba3ac8beb7ad846a5d90`（R5-4 最终验收的代码基线；其后的授权历史清理记账与文档提交不改写代码）
>
> **Verified by**: R5-4 最终验收与授权历史清理后复验；串行全量套件 303 个 result blocks / 2,687 passed / 0 failed / 2 ignored，日志见 `target/history-cleanup-all-targets.log`；A1–A12、静态门禁、release、性能与四个旗舰示例见 `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-4-report.md`
>
> **Authority**: 本文档描述当前实现，不构成语言契约；冲突按 [agent-context-authority.md](decisions/agent-context-authority.md) 处理。

本文档描述代码基线提交 `8ac9357`、经 R5-4 最终验收与授权历史清理后全量复验的实际架构：**单一 v2 生产管线**（source provider → ModuleGraph → CST → HIR → macros → typeck → typed results → lowering → v7 → runtime）、预编译 `ControlProgram` v7 SSA IR + 堆帧状态机 VM、正交前端树（无损容错 Red-Green CST + 所有权 Typed HIR + 值语义 `SharedSiteId` GPU `KernelProgram`）、结构化 `common::TypeckResults` 与诊断，以及零外部 Cargo 依赖。ModuleGraph 先通过同一 v2 lexer 的顶层 `mod`/`use` 投影完成依赖发现与闭包，再解析导入模块；`mora build` 的 bundle 收集也使用同一词法投影预收集源码，不构造根 CST/HIR。根 CST/HIR 在图解析返回后由唯一生产解析路径构造并绑定。旧 lexer/parser/typeck/formatter/runtime macro 路径已删除；`src/value.rs` 与 `src/flow.rs` 是永久运行期值/操作层，不属于旧前端。R5-3 已退役 phase/ALLOW 机制，永久结构断言由 `core_architecture_guard` 承载。版本化历史与路线图不在本文档维护。

---

## 一、顶层分层架构

```mermaid
flowchart TD
    subgraph ENTRY["入口层 Binaries & CLI"]
        CLI["main.rs + cli/{mod,migrate,bundle}.rs\nCLI runner / --check / migrate / build [--emit-bc] / install"]
        LSP_BIN["bin/lsp.rs\nLSP Server (mora-lsp)"]
    end

    subgraph FRONTEND["前端层 Frontend（正交前端树）"]
        LEX["syntax/lexer + parser + literal\n单一 v2 无损词法 → Red-Green CST（容错，ErrorNode 不中断）\n旧 task/import/then/end/do 按标识符处理"]
        HIR["hir/ + typeck/macros/\nCST → Owned HIR → 编译期卫生宏展开\n（NodeId + HirSpan + MacroScopeSet + ExpansionTable）"]
    end

    subgraph IR_OPT["中间表示、优化与 AOT 字节码 Control SSA IR"]
        TYPED["hir/typed.rs + common/results.rs\nTypedHirProgram + common::TypeckResults\n（表达式/绑定/效果/分派/转换/Tensor/宏来源结论）\n+ AnalysisSnapshot（LSP 只读投影）"]
        CTRL_IR["mir/control/ir/（mod / inst / program）\nControlProgram / BasicBlock / ControlInst\nControlTerminator + Purity + verify_program"]
        LOWER["mir/control/lower/\nTypedHirProgram → ControlProgram 纯单向降出\n（scope / expr / stmt / pattern / kernel）"]
        OPT["mir/control/opt.rs\nOptLevel (0/1/2): CopyProp / GVN-CSE / LICM / DCE"]
        CODEC["mir/control/codec/（mod / encode / decode）\nMORABC02 v7 确定性 LEB128 字节码编解码 + FNV-1a 校验\n旧版本在载荷解码前拒绝"]
    end

    subgraph TYPECK["静态类型检查层（单一求解器 + 单一检查入口）"]
        CHECK["typeck/elaborate.rs\nelaborate（唯一检查/装配入口）\n+ elaborate_for_lsp（只读快照）"]
        HM["typeck/hir_hm/\nHIR 上的 HM 推断（约束产生 + 效果行不动点）"]
        SOLVER["typeck/solver/\n前端中立的求解内核：unify / generalize / env / error / row / omega"]
        METHODS["typeck/methods/\n内建/方法/模块签名数据（唯一事实源）"]
        MODULES["typeck/modules/\nModuleGraph + SourceProvider\n编译期依赖闭合、可见性、导出签名与库模块规则"]
    end

    subgraph VM["单一执行内核 runtime/vm/"]
        VM_MOD["runtime/vm/mod.rs\nexecute_program / run_main_task / execute_value"]
        VM_ENGINE["runtime/vm/engine.rs\n堆帧 VM (Vec<CallFrame>)\nO(1) 尾调用 + 多发定界续延\nImport 仅查预编译模块表，缺失即 fail closed"]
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

> 扫描口径：扫描 `src/**/*.rs` 中的 `crate::<top-level>` 引用，排除注释、字符串、`#[cfg(test)]`、`tests.rs` 与 `test_support`。本图描述现状，不替代 [core-kernel-contract.md](core-kernel-contract.md) 的规范依赖矩阵。

```mermaid
flowchart BT
    subgraph LEAF["叶子 / 中立层"]
        COMMON["common\n类型 / TypeckResults / Diagnostic / 中立算法"]
        ERR["error"]
    end
    subgraph FRONT["前端 / 类型"]
        SYN["syntax"]
        HIR["hir"]
        TCK["typeck\n含 ModuleGraph 与宏展开"]
    end
    subgraph EXEC["IR / 值 / 运行时"]
        MIR["mir::control"]
        VAL["value"]
        FLOW["flow"]
        RT["runtime\n只消费预编译 ControlProgram"]
    end
    subgraph APP["编排 / 消费者"]
        PIPE["pipeline"]
        CLI["cli / main"]
        LSP["lsp / mora-lsp\n只读分析快照"]
    end

    COMMON -. "cycle" .-> ERR
    ERR --> COMMON
    ERR -. "cycle" .-> TCK
    SYN --> COMMON
    HIR --> SYN
    HIR --> COMMON
    HIR --> ERR
    TCK --> HIR
    TCK --> COMMON
    TCK --> SYN
    TCK --> ERR
    TCK --> FLOW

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
    RT --> VAL
    RT --> FLOW
    RT --> ERR
    VAL --> MIR
    VAL --> FLOW
    VAL --> COMMON
    VAL --> ERR
    VAL -. "cycle" .-> RT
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
| `syntax` | `common` |
| `hir` | `syntax`、`common`、`error` |
| `typeck` | `syntax`、`hir`、`common`、`error`、`flow` |
| `mir` | `hir`、`common`、`value`、`flow`、`error` |
| `pipeline` | `syntax`、`hir`、`typeck`、`mir`、`common`、`error` |
| `runtime` | `mir`、`common`、`value`、`flow`、`error`；模块导入只查预编译表 |
| `value` | `mir`、`flow`、`runtime`、`common`、`error` |
| `flow` | `value`、`common`、`error` |
| `cli` | `pipeline`、`mir`、`runtime`、`syntax`、`typeck`、`value`、`error` |
| `lsp` | `syntax`、`hir`、`typeck`、`common`、`flow`、`runtime`、`value`、`error` |

**当前依赖结论**：`runtime → pipeline` 动态重入已删除，ModuleGraph 在编译期闭合全部模块依赖，运行期只消费预编译 `ControlProgram`。R5-2 已完成旧前端栈删除与单一 v2 生产入口切换，R5-3 已退役 phase/ALLOW 机制；R5-4 与授权历史清理后复验的真实 `crate::` 禁止边矩阵命中 0。当前生产代码仍存在 `common ↔ error`、`error ↔ typeck`、`value ↔ runtime`、`value ↔ flow` 等耦合，以及 `mir/control/lower → value`、`lsp → runtime/value` 等边。完整 ADR 依赖白名单收敛仍超出该守卫矩阵的证明范围，继续作为 [core-kernel-contract.md](core-kernel-contract.md) §4 的显式后续边界，不由前端切换或相位退役伪装为已完成。

---

## 二、单一执行管线与正交前端树（当前实现）

> **核心约束**：**单一执行管线（绝无树遍历解释器）**。执行后端唯一收口至 `ControlProgram → runtime::vm`（及 GPU `TensorComputeDag` / `KernelProgram`）；前端按职责正交建树，均采用 Rust 编译期所有权 / 不可变红绿树，不以裸 `u32` Arena 降级编译期树不变量。

```mermaid
flowchart LR
    SRC[".mora 源码"] --> GRAPH["SourceProvider + ModuleGraph\n顶层 mod/use 词法发现 → 依赖闭合\n导入模块 CST/HIR 校验 / 可见性 / 导出签名"]
    GRAPH --> CST["Tree 1: Red-Green CST\n(无损 Trivia + Error 恢复\n服务 mora fmt 与容错 LSP)"]
    CST --> HIR["Tree 2: Owned HIR\n(NodeId + HirSpan + MacroScopeSet)"]
    HIR --> MACRO["Compile-time Macro Expansion\n(fresh NodeId + ExpansionTable)"]
    MACRO --> TYPECK["Bidirectional HM + Omega + Trait/Module rules\n→ TypedHirProgram + common::TypeckResults"]
    TYPECK --> CTRL_LOW["Conclusion-driven Lowering\nTyped HIR + TypeckResults → ControlProgram\n→ verify_program"]
    CTRL_LOW --> CTRL_OPT["mir::control::optimize_program\n(OptLevel 0/1/2 + Perceus FBIP)"]
    CTRL_OPT --> CODEC["MORABC02 v7\n确定性编解码 / 旧版本拒绝"]
    CODEC --> VM_EXEC["runtime::vm::execute_program\n+ run_main_task (唯一执行管线)"]
    VM_EXEC --> IMP["ControlInst::Import\n仅查预编译模块表\n缺失即 fail closed"]
    VM_EXEC --> IO_SYS["file.* / exec.*\n(CheckedPath + virtual_cwd + AsyncIoReactor\n+ TaskContext 协作取消)"]
    VM_EXEC --> EXT["Value::External(Arc<dyn HostObject>)\n(宿主扩展动态分派 / JSON 投影)"]
```

- **当前实现**：`mora build` 先由 `cli::bundle::collect_import_sources` 通过 `syntax::discover_module_imports` 词法预收集传递 import 源码，再进入 `pipeline::compile_source`；后者由 `CompileTimeSourceProvider` 与 `ModuleGraph::resolve` 完成确定性依赖闭合，并在同一 CST/HIR 路径解析和校验导入模块。图解析返回后才由 `pipeline::parse_source_to_hir` 构造根 CST/HIR，由 `ModuleGraph::bind_root_program` 校验发现一致性并绑定根导出，随后走 `typeck::macros` → `typeck::elaborate` → `mir::control::lower::lower_typed` → `runtime::vm`。`tests/core_architecture_guard.rs::production_module_graph_precedes_root_cst_hir` 结构锁定 pipeline 与 bundle 生产入口的该顺序。语言类型数据模型位于 `src/common/types/`，中立 `TypeckResults` 容器位于 `src/common/results.rs`（`src/hir/results.rs` 仅作 `NodeIdRef` 特化），`omega` / `kernel_bounds` / `nominal` 位于 `common/` 中立层；旧栈已从源码树删除。
- **运行期边界**：所有入口与传递模块在编译期成为预编译 `ControlProgram` v7；运行期不读取源码、不重新类型检查，缺失预编译模块立即 fail closed。
- **尚未进入当前管线**：trait `out` 参数与编译期 `einsum` 仍属路线图，不得当作已实现能力。
- **已知边界**：LSP 使用独立 partial 分析快照，不进入生产 lowering；trait `out` 与 `einsum` 尚未实现。当前管线没有源码编译回退或类型结论静默降级路径，phase/ALLOW 机制已退役；§1.1 的完整 ADR 依赖白名单收敛仍是显式后续边界。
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
| ModuleGraph | [typeck/modules/graph.rs](../src/typeck/modules/graph.rs)、[typeck/modules/source.rs](../src/typeck/modules/source.rs)、[syntax/imports.rs](../src/syntax/imports.rs)、[cli/bundle.rs](../src/cli/bundle.rs) | `tests/module_graph.rs`、`tests/library_module_rules.rs`、`tests/core_architecture_guard.rs::production_module_graph_precedes_root_cst_hir`、`tests/w4_mora_build_single_binary.rs::w4_mora_build_resolves_import_cycles_before_invalid_root_syntax` |
| CST 解析 | [pipeline.rs](../src/pipeline.rs)、[syntax/parser.rs](../src/syntax/parser.rs)、[syntax/literal.rs](../src/syntax/literal.rs) | `tests/cst_parse.rs`、`tests/cst_lossless.rs`、`tests/parser_recovery.rs`、`tests/cutover_v2.rs` |
| HIR 与宏展开 | [hir/lower/mod.rs](../src/hir/lower/mod.rs)、[typeck/macros](../src/typeck/macros) | `tests/hir_lower.rs`、`tests/macro_hygiene.rs` |
| 类型精化 | [typeck/elaborate.rs](../src/typeck/elaborate.rs)、[common/results.rs](../src/common/results.rs) | `tests/hir_hm_*`、`tests/strong_typing.rs`、`tests/typeck_results_contract.rs` |
| Control SSA lowering | [mir/control/lower/mod.rs](../src/mir/control/lower/mod.rs) | `tests/lowering_new_path.rs`、`tests/lowering_typed_results.rs` |
| 优化与校验 | [mir/control/opt.rs](../src/mir/control/opt.rs)、[mir/control/ir](../src/mir/control/ir) | `tests/opt_*`、`tests/ssa_*` |
| VM 执行 | [runtime/vm/mod.rs](../src/runtime/vm/mod.rs) | `tests/runtime_precompiled_only.rs`、`tests/w2_*`、`tests/w4_*`、`tests/p6_*` |
| 字节码与打包 | [mir/control/codec](../src/mir/control/codec)、[cli/bundle.rs](../src/cli/bundle.rs) | `tests/w4_mora_build_single_binary.rs`（含词法收集先于根解析回归）、codec v7 单测 |
| LSP | [lsp/server.rs](../src/lsp/server.rs)、[lsp/document.rs](../src/lsp/document.rs) | `tests/lsp_*`、`tests/cst_lsp_incremental.rs` |
| R5-4 最终验收与清理后复验 | 代码基线 `8ac935729d9aa8512866ba3ac8beb7ad846a5d90` | A1–A12 与四示例见 `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-4-report.md`；全量复验日志 `target/history-cleanup-all-targets.log` |

版本化历史与未来路线图分别由 `CHANGELOG.md`（历史细节见 [`archive/changelog/README.md`](archive/changelog/README.md)）与 [p6_v0113_master_plan.md](p6_v0113_master_plan.md) 承载；它们不是当前架构的 Normative 来源。
