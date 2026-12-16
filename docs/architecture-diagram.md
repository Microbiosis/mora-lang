# Mora 当前架构图（描述性）

> **Status**: Descriptive
>
> **Last verified code commit**: `a9eb2df2f6e775b5139dd0b97a53ae32544e6aac`
>
> **Verified by**: 2026-12-16 v0.113.0 P6 收口验收：`cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings` 均通过；`cargo test --all-targets -j 4 --no-fail-fast` 为 314 result blocks / 2830 passed / 0 failed / 2 ignored；release `lsp_smoke` 返回 `ALL E2E CHECKS PASSED`；`examples/lean_fbip_symbolic_ad_and_omega.mora` 运行输出 `P6 showcase PASS`。
>
> **Authority**: 本文档描述当前实现，不构成语言契约；冲突按 [agent-context-authority.md](decisions/agent-context-authority.md) 处理。

本文档描述已验证代码提交 `a9eb2df2f6e775b5139dd0b97a53ae32544e6aac` 及其后续文档同步上的实际架构：**单一 v2 生产管线**（source provider → ModuleGraph → CST → HIR → macro → typeck → typed results → lowering → v8 → runtime）、预编译 `ControlProgram` v8 SSA IR + 堆帧状态机 VM、正交前端树（无损容错 Red-Green CST + 所有权 Typed HIR + 值语义 `SharedSiteId` GPU `KernelProgram`）、结构化 `common::TypeckResults` 与诊断，以及零外部 Cargo 依赖。ModuleGraph 先通过同一 v2 lexer 的顶层 `mod`/`use` 投影完成依赖发现与闭包，再解析导入模块；`mora build` 的 bundle 收集也通过 pipeline facade 使用同一词法投影预收集源码，不构造根 CST/HIR。根 CST/HIR 在图解析返回后由唯一生产解析路径构造并绑定。旧 lexer/parser/typeck/formatter/runtime macro 路径已删除；`value` 与 `flow` 已折叠为 `src/runtime/value/**` 与 `src/runtime/value_ops/**`，顶层兼容路径保持删除。phase/ALLOW 机制已退役，完整逻辑层白名单由 `core_architecture_guard` 常驻强制执行。版本化历史与路线图不在本文档维护。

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
        HIR["hir/ + hir/macros/ + macro/\nCST → Owned HIR → 编译期卫生宏展开\n（NodeId + HirSpan + MacroScopeSet + ExpansionTable）"]
    end

    subgraph IR_OPT["中间表示、优化与 AOT 字节码 Control SSA IR"]
        TYPED["hir/typed.rs + common/results.rs\nTypedHirProgram + common::TypeckResults\n（表达式/绑定/效果/分派/转换/Tensor/宏来源结论）\n+ AnalysisSnapshot（LSP 只读投影）"]
        CTRL_IR["mir/control/ir/（mod / inst / program）\nControlProgram / BasicBlock / ControlInst\nControlTerminator + Purity + verify_program"]
        LOWER["mir/control/lower/\nTypedHirProgram → ControlProgram 纯单向降出\n（scope / expr / stmt / pattern / kernel）"]
        OPT["mir/control/opt.rs\nOptLevel (0/1/2): CopyProp / GVN-CSE / LICM / DCE"]
        CODEC["mir/control/codec/（mod / encode / decode）\nMORABC02 v8 确定性 LEB128 字节码编解码 + FNV-1a 校验\n旧版本在载荷解码前拒绝"]
    end

    subgraph TYPECK["静态类型检查层（单一求解器 + 单一检查入口）"]
        CHECK["typeck/elaborate.rs\nelaborate（唯一检查/装配入口）\n+ elaborate_for_lsp / analyze_for_lsp（独立 partial 快照）"]
        CORE["typeck/core/\n双向 check(expected) / infer() 核心\n（完整表达式/语句覆盖 + 效果行不动点）"]
        SOLVER["typeck/solver/\n前端中立的求解内核：unify / generalize / env / error / row"]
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
        VALUE["runtime/value/{mod,list,display,tensor,json}.rs\nValue (Channel/TaskHandle/Context/Tcp/Tensor/ComputeDag/KVAllocator/MemoryPool)\nEnvironment: HashMap + Arc<Environment> 父链"]
        FLOW["runtime/value_ops/{mod,list_ops,numeric}.rs\n数值塔 / type_name / truthiness / equality"]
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
    VM --> AI_RUNTIME
    VM --> RUNTIME
    VM --> BUILTINS_VALUE
    AI_RUNTIME --> BUILTINS_VALUE
    RUNTIME --> BUILTINS_VALUE
```

### 1.1 Module Dependency Graph（生产代码静态扫描）

> 扫描口径：常驻守卫扫描 `src/**/*.rs` 中的全部真实 `crate::` / `mora::` 路径，遮蔽注释、字符串与 test-only 项，拒绝未知来源/目标层、未列生产边、生产 `test_support` 边与逻辑环。本图与 [core-kernel-contract.md](core-kernel-contract.md) §4 的完整白名单一致。

```mermaid
flowchart BT
    subgraph LEAF["叶子 / 中立层"]
        COMMON["common
类型 / TypeckResults / Diagnostic / 中立算法"]
        ERR["error
MoraError / MoraResult"]
    end
    subgraph FRONT["前端 / 类型"]
        SYN["syntax"]
        HIR["hir
含 hir/macros 中立模板数据"]
        MAC["macro
展开与 hygiene 算法"]
        TCK["typeck
ModuleGraph / 类型结论"]
    end
    subgraph IR["Control SSA IR"]
        MIR["mir
IR / opt / codec / 本地错误"]
        LOWER["mir/lower
结论驱动 lowering / 本地错误"]
    end
    subgraph EXEC["运行期"]
        RT["runtime
VM / value / value_ops（内部物理模块）
仅消费预编译 ControlProgram"]
    end
    subgraph APP["编排 / 消费者"]
        PIPE["pipeline
唯一编译编排入口"]
        CLI["app
main / cli / bin"]
        LSP["lsp
只读分析快照 / 本地协议错误"]
    end

    ERR --> COMMON
    SYN --> COMMON
    HIR --> SYN
    HIR --> COMMON
    MAC --> HIR
    MAC --> COMMON
    TCK --> HIR
    TCK --> COMMON
    MIR --> COMMON
    LOWER --> HIR
    LOWER --> MIR
    LOWER --> COMMON
    LSP --> SYN
    LSP --> HIR
    LSP --> TCK
    LSP --> MAC
    LSP --> COMMON
    PIPE --> SYN
    PIPE --> HIR
    PIPE --> MAC
    PIPE --> TCK
    PIPE --> MIR
    PIPE --> LOWER
    PIPE --> COMMON
    CLI --> PIPE
    CLI --> LSP
    CLI --> RT
    CLI --> ERR
    CLI --> COMMON
    RT --> MIR
    RT --> COMMON
    RT --> ERR
```

`runtime/value` 与 `runtime/value_ops` 是 runtime 内部物理模块，不是独立逻辑层；守卫只证明逻辑层 DAG，不宣称 runtime 模块级 DAG。

| 逻辑层 | 生产代码允许依赖 |
| :--- | :--- |
| `app` | `app`、`common`、`error`、`lsp`、`pipeline`、`runtime` |
| `common` | `common` |
| `error` | `error`、`common` |
| `syntax` | `syntax`、`common` |
| `hir` | `hir`、`syntax`、`common` |
| `macro` | `macro`、`hir`、`common` |
| `typeck` | `typeck`、`hir`、`common` |
| `mir` | `mir`、`common` |
| `mir/lower` | `mir/lower`、`hir`、`common`、`mir` |
| `lsp` | `lsp`、`syntax`、`hir`、`typeck`、`macro`、`common` |
| `pipeline` | `pipeline`、`common`、`syntax`、`hir`、`macro`、`typeck`、`mir`、`mir/lower` |
| `runtime` | `runtime`、`common`、`error`、`mir` |

**当前依赖结论**：完整白名单守卫已激活并报告 **0 aggregated violations / 0 references**。`typeck → macro`、`mir → error/runtime/value/flow`、`mir/lower → error`、`lsp → error/runtime/value/flow`、`app → mir/typeck/syntax` 与生产 `test_support` 边均为 0；逻辑层 DAG 无环。`value` / `flow` 已折叠为 runtime 内部模块，顶层兼容路径保持删除。CLI 与 pipeline 的领域错误在 app 边界显式投影，pipeline 不再依赖 `error`。

---

## 二、单一执行管线与正交前端树（当前实现）

> **核心约束**：**单一执行管线（绝无树遍历解释器）**。执行后端唯一收口至 `ControlProgram → runtime::vm`（及 GPU `TensorComputeDag` / `KernelProgram`）；前端按职责正交建树，均采用 Rust 编译期所有权 / 不可变红绿树，不以裸 `u32` Arena 降级编译期树不变量。

```mermaid
flowchart LR
    SRC[".mora 源码"] --> GRAPH["SourceProvider + ModuleGraph\n顶层 mod/use 词法发现 → 依赖闭合\n导入模块 CST/HIR 校验 / 可见性 / 导出签名"]
    GRAPH --> CST["Tree 1: Red-Green CST\n(无损 Trivia + Error 恢复\n服务 mora fmt 与容错 LSP)"]
    CST --> HIR["Tree 2: Owned HIR\n(NodeId + HirSpan + MacroScopeSet)"]
    HIR --> MACRO["Compile-time Macro Expansion\n(fresh NodeId + ExpansionTable)"]
    MACRO --> TYPECK["HIR 双向核心 + Omega + Trait/Module rules\n→ TypedHirProgram + common::TypeckResults"]
    TYPECK --> CTRL_LOW["Conclusion-driven Lowering\nTyped HIR + TypeckResults → ControlProgram\n→ verify_program"]
    CTRL_LOW --> CTRL_OPT["mir::control::optimize_program\n(OptLevel 0/1/2 + Perceus FBIP)"]
    CTRL_OPT --> CODEC["MORABC02 v8\n确定性编解码 / 旧版本拒绝"]
    CODEC --> VM_EXEC["runtime::vm::execute_program\n+ run_main_task (唯一执行管线)"]
    VM_EXEC --> IMP["ControlInst::Import\n仅查预编译模块表\n缺失即 fail closed"]
    VM_EXEC --> IO_SYS["file.* / exec.*\n(CheckedPath + virtual_cwd + AsyncIoReactor\n+ TaskContext 协作取消)"]
    VM_EXEC --> EXT["Value::External(Arc<dyn HostObject>)\n(宿主扩展动态分派 / JSON 投影)"]
```

- **当前实现**：`mora build` 先由 `cli::bundle::collect_import_sources` 通过 `pipeline::discover_module_imports` 词法预收集传递 import 源码，再进入 `pipeline::compile_source`；后者由 `CompileTimeSourceProvider` 与 `ModuleGraph::resolve` 完成确定性依赖闭合，并在同一 CST/HIR 路径解析和校验导入模块。pipeline 按拓扑序调用顶层 `r#macro` 层准备导入模块模板，LSP 对分析快照执行相同编排。图解析返回后才由 `pipeline::parse_source_to_hir` 构造根 CST/HIR，由 `ModuleGraph::bind_root_program` 校验发现一致性并绑定根导出，随后走宏展开 → `typeck::elaborate` → `mir::control::lower::lower_typed` → `runtime::vm`。`tests/core_architecture_guard.rs::production_module_graph_precedes_root_cst_hir` 结构锁定 pipeline 与 bundle 生产入口的该顺序。语言类型数据模型位于 `src/common/types/`，中立 `TypeckResults` 容器位于 `src/common/results.rs`（`src/hir/results.rs` 仅作 `NodeIdRef` 特化），`omega` / `kernel_bounds` / `nominal` 位于 `common/` 中立层；旧栈已从源码树删除。
- **运行期边界**：所有入口与传递模块在编译期成为预编译 `ControlProgram` v8；运行期不读取源码、不重新类型检查，缺失预编译模块立即 fail closed。
- **P6-4 / P6-5 已在当前管线落地**：trait `out` 参数与功能依赖分派由 `src/common/trait_info.rs`、`src/typeck/core/{signature,method_dispatch,infer}.rs` 与 `src/typeck/rules/{traits,trait_coherence}.rs` 实现；编译期 `einsum` 已由 `src/common/einsum.rs`、`src/typeck/tensor_rules/einsum.rs`、`src/mir/control/lower/expr.rs` 与 `src/runtime/builtins/impls.rs` 接通静态形状检查、规范张量算子执行、`trace_dag` 与符号自动微分。
- **已知边界**：
  1. **LSP 独立 partial 分析通道（Normative ADR §9 设计特性）**：由 `typeck::elaborate::{elaborate_for_lsp, analyze_for_lsp, analyze_graph_module_for_lsp}` 与 `AnalysisSnapshot::from_results` 在类型分析层实现，跳过 `TypedHirProgram` 全覆盖门禁且不进入生产 lowering，在存在类型错误时仍保留其余合法绑定的只读快照并过滤恢复值；语法/HIR 降级失败（`parse_hir_from_cst` 返回 `Err`）仍 fail-closed 为空 HIR（保留诊断）。
  2. **守卫证明边界（ADR §3.1 / §13.1 #12）**：常驻守卫只证明 12 个逻辑层 DAG 无环与显式 runtime 边界，不宣称 runtime 模块级 DAG 已证明。
- **Phase 6 收口状态**：生产类型检查只走 `src/typeck/core` 双向核心（`hir_hm` 已删除）；`TypeArena`/`TypeId` 与 `SymbolId` 已接入 solver、`TypeckResults`、lowering、`MORABC02` v8 字节码与 VM；`src/typeck/lint/any_census.json` 的 `rule_gap` 为 0（206 groups / 228 occurrences / 43 files 全为 `explicit_contract`）且 `L3002` 经 `elaborate`/`pipeline`/CLI `--any-density-config`/LSP 接线；ADR §4.2 `ModuleParseError` 在 `src/typeck/modules/graph.rs` 定义并通过 `ModuleGraphError::Parse` 保留结构化 `Diagnostic`。当前管线无源码编译回退，phase/ALLOW 已退役，完整 ADR 依赖白名单守卫保持 0 违规。
---

## 三、LSP 架构（`mora-lsp`）

- **入口**：[lsp.rs](../src/bin/lsp.rs) 运行于 OS 默认栈，启动 `lsp::server::Server::new().run()`。
- **有界 stdio 分帧**：[transport.rs](../src/lsp/transport.rs) 强制执行 `MAX_CONTENT_LENGTH`（16 MiB）、`MAX_HEADER_LINES`（64）、`MAX_HEADER_LINE_BYTES`（8 KiB）与冲突 `Content-Length` 拒绝。
- **统一 JSON 内核**：LSP 直接复用 `common::json` 的唯一显式栈迭代 RFC 8259 解析器（`MAX_JSON_DEPTH = 256`）；runtime Value 适配器位于 `runtime::value::json`，不保留第二份 JSON 实现。
- **缓存前端树**：`lsp::document::DocumentTree { cst, hir, snapshot }` 在 didOpen / didChange 一次构建（单一 v2 CST 供 HIR 与格式化共用并增量重解析），请求期只读，不重新解析 / 推断。
- **Provider 层**：[providers/mod.rs](../src/lsp/providers/mod.rs) 提供诊断、hover、补全、跳转、引用、重命名、文档符号、格式化与语义高亮。

---

## 四、当前管线证据索引

| 阶段 | 生产入口 / 实现 | 主要验证 |
|---|---|---|
| ModuleGraph | [typeck/modules/graph.rs](../src/typeck/modules/graph.rs)、[typeck/modules/source.rs](../src/typeck/modules/source.rs)、[syntax/imports.rs](../src/syntax/imports.rs)、[cli/bundle.rs](../src/cli/bundle.rs) | `tests/module_graph.rs`、`tests/library_module_rules.rs`、`tests/core_architecture_guard.rs::production_module_graph_precedes_root_cst_hir`、`tests/w4_mora_build_single_binary.rs::w4_mora_build_resolves_import_cycles_before_invalid_root_syntax` |
| CST 解析 | [pipeline.rs](../src/pipeline.rs)、[syntax/parser.rs](../src/syntax/parser.rs)、[syntax/literal.rs](../src/syntax/literal.rs) | `tests/cst_parse.rs`、`tests/cst_lossless.rs`、`tests/parser_recovery.rs`、`tests/cutover_v2.rs` |
| HIR 与宏展开 | [hir/lower/mod.rs](../src/hir/lower/mod.rs)、[hir/macros](../src/hir/macros)、[macro](../src/macro) | `tests/hir_lower.rs`、`tests/macro_hygiene.rs`、`tests/module_graph.rs` |
| 类型精化 | [typeck/elaborate.rs](../src/typeck/elaborate.rs)、[typeck/core/](../src/typeck/core)、[common/results.rs](../src/common/results.rs) | `tests/bidirectional_typeck.rs`、`tests/strong_typing.rs`、`tests/typeck_results_contract.rs` |
| Control SSA lowering | [mir/control/lower/mod.rs](../src/mir/control/lower/mod.rs) | `tests/lowering_new_path.rs`、`tests/lowering_typed_results.rs` |
| 优化与校验 | [mir/control/opt.rs](../src/mir/control/opt.rs)、[mir/control/ir](../src/mir/control/ir) | `tests/opt_*`、`tests/ssa_*` |
| VM 执行 | [runtime/vm/mod.rs](../src/runtime/vm/mod.rs) | `tests/runtime_precompiled_only.rs`、`tests/w2_*`、`tests/w4_*`、`tests/p6_*` |
| 字节码与打包 | [mir/control/codec](../src/mir/control/codec)、[cli/bundle.rs](../src/cli/bundle.rs) | `tests/w4_mora_build_single_binary.rs`（含词法收集先于根解析回归）、codec v8 单测 |
| LSP | [lsp/server.rs](../src/lsp/server.rs)、[lsp/document.rs](../src/lsp/document.rs) | `tests/lsp_*`、`tests/cst_lsp_incremental.rs` |
| R5-4 最终验收与历史清理复验 | 代码基线 `8ac935729d9aa8512866ba3ac8beb7ad846a5d90`（清理记录 `9c3764e`） | 历史阶段报告见 `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-4-report.md` 与 `history-cleanup-record.md`；当时位于被忽略的 `target/` 下的构建日志已由授权构建清理脚本移除 |
| 2026-12-14 依赖收敛、计划一致性与怀疑审计复验 | 已验证代码提交 `fe9698e5c428711e69dfd572a95c6cb4627b5798` | 汇总见 `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/suspicion-audit-report.md`、`integration-progress.md` 与 `plan-conformance-fix-report.md`；所有数值可通过已提交命令按需复现：`cargo fmt --all -- --check`、`cargo check --all-targets`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test --all-targets -j 1 --no-fail-fast`、`scripts/measure_example_memory.ps1` 与各聚焦守卫 |

版本化历史与未来路线图分别由 `CHANGELOG.md`（历史细节见 [`archive/changelog/README.md`](archive/changelog/README.md)）与 [p6_v0113_master_plan.md](p6_v0113_master_plan.md) 承载；它们不是当前架构的 Normative 来源。
