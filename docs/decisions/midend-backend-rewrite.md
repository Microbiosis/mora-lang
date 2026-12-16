# Decision Log: 中端与后端贴合项目定义的改造（统一零依赖原生后端）

**Date**: 2026-12-16

**Version**: v0.x 中端/后端 cutover

**Status**: Proposed（Owner 批准启动 M0 后转 Accepted；当前不构成生效 Normative，正式生效须按本文 §1 同步修订既有 Accepted ADR 与契约文档）

**Decision ID**: ADR-midend-backend-rewrite

**Formal model**: `formal/mora_midend/`（Lean 4；`lake build` 全绿、零 `sorry`；结构不变量与语义定理由 `AxiomCheck.lean` 记录公理依赖）

**Related**: `AGENTS.md`、`docs/README.md`、`README.md`、`docs/mora-spec.md`、`docs/core-kernel-contract.md`、`docs/architecture-diagram.md`、`docs/decisions/frontend-type-system-rewrite.md`、`docs/decisions/freeze-pseudo-bootstrapping.md`、`docs/decisions/runtime-value-shape.md`、`docs/decisions/strong-typing-policy.md`、`docs/midend-backend-rewrite-migration-plan.md`

> **权威说明**：本 ADR 为 **Proposed**。分期、基线、任务表（41 项）、验收矩阵（B1–B18）、迁移台账与执行状态记录在 Descriptive 的 [midend-backend-rewrite-migration-plan.md](../midend-backend-rewrite-migration-plan.md)，不得反向修改本 ADR 的决策。Owner 已给出方向性选择，正式实现前须在 M0 将本 ADR 定稿并转 Accepted，同时同步修订下列既有 Normative 条款。阶段子标签（M1a/M1b、M2a/M2b/M2c、M6a/M6b/M6c、M6c-A）与任务 ID 的对应见迁移计划 §5 开头的映射。

## Supersedes / Amends / 保持不动

### Supersedes

| 文档 / 条款 | 原决策 | 替代决策 |
|---|---|---|
| `ADR-frontend-type-system-rewrite` §2.2（“不实现原生机器码 AOT”；“不重写 runtime VM 的堆帧执行内核、TaskScheduler、Reactor、TLS、GPU/设备后端”） | 本轮不做原生机器码 AOT；后端止步字节码 VM；不重写 runtime VM/Scheduler/Reactor/TLS/GPU 设备后端 | **Supersedes**：统一零依赖原生机器码后端纳入本期目标（W^X 内存直跑服务 `mora run`/`mora test`，原生 PE/ELF/Mach-O 输出服务 `mora build`）；同时重写运行时结构（Runtime 6 子层 DAG、非阻塞 scheduler/reactor/TLS、DeviceBackend v2 与 GPU 设备栈）并退役解释器 VM；M6 三方对拍达标后 M7 退役 VM |

### Amends

| 文档 / 条款 | 修订内容 |
|---|---|
| `ADR-frontend-type-system-rewrite` §3.1 / §13.1 #12 | 新增第 13 逻辑层 `backend`（`src/backend/**`）；确立 Runtime 6 子层无环 DAG（`rt_data→rt_sys→rt_compute→rt_device→rt_builtins→rt_exec`）与 `rt_abi` 薄边界；正式关闭“runtime 模块级 DAG 未证明”留白；补充 0 外部依赖 workspace crates 边界与完整 13 层白名单（§3.2） |
| `AGENTS.md` §1.2 / `docs/README.md` §0 / `README.md` Project definition #1 | 将“所有程序最终交由堆帧状态机 VM 执行”修订为：最终态唯一执行器为统一零依赖原生机器码后端（`ControlProgram/MirType → src/backend → rt_abi/mora-rt`）；M2–M6 过渡期旧解释器采用**功能冻结 + IR 跟随（IR-following oracle）**，仅为语义对拍与全量测试维护，M7 删除并禁止第二执行循环/回退开关 |
| `ADR-frontend-type-system-rewrite` §10 / §13.1 #6 | `MORABC02` 单次硬切 v8 → v9（解码前拒绝 v6/v7/v8），定位为模块级 IR/元数据确定性缓存；M7 后不再直接解释执行 `.morac` |
| `docs/core-kernel-contract.md` §1–§5、§7–§11（含 §5 单一事实源所有权表、§9 验证命令）与 `tests/core_architecture_guard.rs` | 重写管线阶段（MIR → backend → rt_abi，过渡期保留 IR-following VM oracle）；更新锁死签名/终态入口；扩展完整 13 逻辑层 + Runtime 6 子层 + workspace 依赖白名单（见 §3.2）；更新 §5 owner 表（新增 `MirType`/布局规则/数值转换/AD owner）；统一 ≤2000 有效行并废止 `RUNTIME_BASELINE`；同步旧栈删除清单、`LOCKED_SIGNATURES`/`REQUIRED_DOC_SECTIONS`、版本常量与守卫文本 |
| `docs/mora-spec.md` §19/CLI/部署/字节码 | 同步原生后端、`MORABC02` v9 模块 IR 缓存语义、`.morac`/`--emit-bc`/`mora a.morac`/`mora build`/默认优化级与 breaking 变更表 |
| `ADR-runtime-value-shape` / `ADR-strong-typing-policy` | 若统一形状代数/数值语义按本 ADR §4/§6 修订，须同步 Amends 并更新守卫；不新增未审计 `any`，不引入 `runtime → typeck` |

### 保持不动

- `ADR-freeze-pseudo-bootstrapping`：**保持冻结**。本 ADR 达标 M6/M7 仅客观满足其 §3 的原生后端技术前提，**不解冻前端自举**；OS/网络/TLS/进程、数值/张量/算子内核与字节编解码继续保留 Rust 原生层，不搬入 `.mora`。
- 零外部 Cargo 依赖、Rust stable、edition 2024；核心编译器与运行时 0 应用协议耦合；前端公开锁死签名（`parse_hir`、`elaborate`、`elaborate_for_lsp`、`lower_typed`、`compile_source`、`check_source`）不变。
- 严禁恢复树遍历解释器、`SourceCompiler`、`eval`、REPL、运行期宏；`Value::Code` 等动态代码路径保持删除。

## 1. 背景与动机

前端 v2 与双向类型核心已收口，但 `common::TypeckResults` 的 17 张静态结论表在中后端大多“只校验、不特化、被丢弃”：

1. **中端仍是动态无类型 SSA**：`ControlProgram` 只有 symbols/functions/entry/globals；`VReg`/`LocalSlot` 无类型；`EffectRow`、Tensor shape/device 不进 IR；已知方法/trait/运算符仍发动态 `MethodCall(SymbolId)`；数值转换降为 `"__checked_numeric_cast"/"__total_numeric_cast"` 字符串伪方法；`einsum` 退回 `ListLit<Int>`；`compiled_kernels` 零消费并重复重降；`HirExprKind::Tuple` 拒降、`lower_place_update` 嵌套左值错误；7 条 `Register*` 在 `<main>` 运行期修改字符串注册表并携带裸类型名 `String`；`LoadDyn` 查无符号静默 `Nil`；`purity()` 把全部算术判 `Fallible` 使优化失效；`lower/state.rs` 1997/2000 行触顶。
2. **后端/运行时是解释器时代结构**：40 变体 `Value` God-Enum 造成 19 条双向模块环与 12 个超 2000 行巨石；VM 热循环每步深克隆指令、帧重建与全栈扫描；运行期 `TypeMetadataRegistry` 8 张字符串 HashMap 与运行期泛型字符串解析；方法表三份漂移；`exec`/`sleep`/`file`/`run_fs`/`tls` 同池 `scheduler.block_on` 阻塞泄露与 `p13_exec_saturation` 死锁；`checked_index` 经 `f64` 丢精度；Linux `epoll` 缺 `MOD`/清零不 `DEL`。
3. **AI-native 能力与项目定义脱节**：eager Tensor/AD 旁路绕开 `TensorComputeDag`；静态 `DType/Shape/Device/TensorLoweringPlan`/`einsum`/`fin<N>`/`where`/资源证明未落到后端；GPU 全局 `buf<T>` 无边界证明/守卫（CPU 模拟报错而 GPU UB）；CUDA 固定 `.target sm_50`；缺驱动默认静默回落 CPU 模拟；`DeviceBackend` 强制 `&[f64]` 中转；AD 多套规则、shape 三处、JIT 哈希键无结构校验/淘汰、`compute_dag` 均分伪造计时、`int()/float()` 饱和/丢精度；`std/nn/serving.mora` 混入应用协议，`std/{sync,io,os}.mora` 大量 `any`，`std/nn/layers.mora` 用 `DynTensor/unpack/assert`。
4. **永久机制与临时解释器未分层**：runtime 对 `mir::control` 有 11 处生产导入；`common::source.rs`（嵌入全部 `std/**/*.mora`）与 `TypeckResults`/编译器类型混入 `common`；`kernel_compiler` 拉入 `common::omega`；`builtins` 导入 `vm::RegSlot` 形成 `rt_builtins→rt_vm` 逆边；`native_jit.rs` 被 `compute_dag` 动态调用；大量集成测试直接调用 `execute_program`（数量以迁移计划 M0 固定 grep 判据实测为准）。

Owner 给出方向性选择（待 Owner 正式批准启动 M0 后生效）：**统一零依赖原生机器码后端**、**按命令分层默认优化级**、**生产零容忍/默认严格 fail-closed**、**M6c-A**（用户侧 0 外部 C 工具链依赖）。

## 2. 范围与非目标

### 2.1 范围

- 物理布局级 Typed MIR（`MirType`）、静态只读 `ModuleMetadata`、增量 `ModuleIr` + `LinkedPackage`/ThinLTO/单态化、`DebugSpanTable`、独立强 `verify_program`、`MORABC02` v9 单次硬切。
- 结论驱动的静态去虚化 lowering、数值转换原语、Tuple/嵌套左值/模块单次初始化、`CombinatorFrame` 去糖消灭、`defer` MIR landing-pad、静态效应状态机分流（`NativeStack` vs `StateMachineFrame`）与 ABI 适配。
- 精确 `Purity`、Mem2Reg、GVN/CSE、LICM、DCE、小函数/const-generic 单态化/ThinLTO、跨模块 Perceus 借用摘要、按命令分层默认 `OptLevel`。
- 0 外部依赖 Cargo workspace（`mora-rt-common`/`mora-asm`/`mora-rt`/根 `mora`）、Runtime 6 子层无环 DAG、封闭 `Value::Resource`、`rt_exec`/`rt_abi` 永久底座与过渡 `interp` 分离、`mora build` 动态 `tensor_jit` 保留、统一 ≤2000 有效行、废除 `RUNTIME_BASELINE`。
- 统一零依赖原生机器码后端 `src/backend/**`（LIR/isel/寄存器分配/Perceus RC/StackMap/DebugLineInfo、x86-64/aarch64 编码器、严格 W^X 直跑、自研 PE/COFF·ELF64·Mach-O 绑定与 `mora_rt_stub`），M7 退役解释器 VM。
- 协作式 M:N 非阻塞 I/O 收口：runtime 非顶层 `block_on == 0`、有界阻塞池、`epoll` `ADD/MOD/DEL` 状态机、去进程级 `OnceLock`、`p13` 转 Regression 关闭。
- AI-native 统一：编译期静态 `TensorDagBlueprint`（自动融合 + 编译期符号 AD）与 `trace_dag` 共享唯一 op/AD/融合/显存规划内核；`DeviceBackend v2` 原生低位宽；GPU 全局+shared 边界四端一致；CUDA 动态 SM；默认严格 fail-closed；真实 DAG 逐节点计时；JIT 结构等价键+有界淘汰；数值转换统一 `common/numeric_cast`；`std/nn` 静态化与协议层迁出。

### 2.2 非目标

- 不做全语言原生 AOT 之外的第二执行后端长期并存；M7 后不保留字节码解释执行双轨。
- 不引入任何第三方 Cargo crate；不把 OS/网络/TLS/进程/数值/张量/编解码原语迁入 `.mora`（冻结伪自举）；不解冻前端自举。
- 不修改前端锁死签名与既有语法 v2；不保留旧 IR/旧字节码/旧名字分派兼容层或临时 `ALLOW` 豁免。
- 本轮不包含交互式证明器/tactics/强制终止检查等 Lean 语言特性（沿用既有非目标）。

## 3. 目标架构与依赖边界

```text
Frontend (已收口) → Middle-End:
  结论驱动 lowering → MirType + ModuleMetadata + 静态去虚化 v9 指令 + DebugSpanTable + defer landing-pad
  → 增量 ModuleIr / LinkedPackage → 优化/单态化/ThinLTO/Perceus/effect_lower → 独立 verify_program

Backend (src/backend/**, 第 13 逻辑层):
  LIR/isel/regalloc/frame/stackmap/debuginfo → arch/{x86_64,aarch64}
  → 严格 W^X 直跑 (run/test)
  或自研 PE/COFF·ELF64·Mach-O 绑定 + 预置精简 mora_rt_stub → 原生可执行 (build)
  平台分级: Tier 1 x86-64 Windows; Tier 2 x86-64 Linux; Tier 3 aarch64 Linux/macOS

Runtime (0 外部依赖 Cargo workspace):
  crates/mora-rt-common (纯共享叶子 + 纯数据类型 + 边界 MoraError; M2a 建最小 crate, M4 扩展)
  crates/mora-asm (ISA 编码器 + W^X; backend 与 tensor_jit 共用; M4 建)
  crates/mora-rt (rlib+staticlib; 永久运行时 + rt_abi):
    rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec → rt_abi
  根 mora crate: frontend/MIR/backend/LSP/CLI + 仅过渡存在的 interp (M7 删除)
```

### 3.1 数据归属、装载、错误边界与 workspace 时点

- **纯数据类型与单一事实源**：以下纯数据类型在 `crates/mora-rt-common` **唯一定义**：`DType`、`DeviceType`、`ShapeType`/`DimExpr` 中立静态形状表示、已解析 `ResolvedEffectRow`/`EffectLabel`（无推理 `Var`）、所需纯 ID newtype、`MirType`/`LayoutSpec`/`ModuleMetadata`/`ModuleImage` ABI 描述符。根 `src/common/**` 对应模块（`types/{device,shape,effect,type_def}.rs`、`dtype`、`mir_types.rs`）只 **re-export**，不得复制定义。根 `common` 保留并独占求解器/编译器侧：`Type`、`TypeArena`、`TypeVarId`/`TypeVar`、推理 `EffectRow` 与 row unify/泛化算法、`NominalRegistry`、`TypeckResults`、`Diagnostic`/`type_error`、`TypeHint`、`omega`/`kernel_bounds` 算法与 `common::source`；**严禁**把 `source.rs`、`TypeckResults`、编译器算法/求解器类型、`mir` 或上述纯数据的副本放进 `mora-rt-common`。`mir`/`mir/lower`/`backend` 经 `common` re-export 使用，`crates/mora-rt` 直接依赖 `mora-rt-common`，两侧共用同一组定义。
- **最小 workspace 骨架时点**：`crates/mora-rt-common`（纯数据 + 最小共享叶子）与 `crates/mora-rt` 的最小骨架（`rt_abi` `mora_rt_program_load` + 最小 `rt_exec` 校验装载路径，`rlib+staticlib`）在 **M2a** 前置建立；根 crate 在 M2a 改为 workspace member；`Cargo.lock` 仍 0 外部 crate。**M4** 扩展 `crates/mora-rt-common` 其余共享叶子（纯数据类型已在 M2a 定义）、新增 `crates/mora-asm`、完成 `crates/mora-rt` 完整 6 子层拆分与最终物理布局，并把过渡解释器迁至 `src/interp/**`。
- **装载者与流程**：backend 将序列化只读 `ModuleImage`（含 `ModuleMetadata`、`MirType` 表、VTable/Impl/Kernel/Dag 描述符、调试段）嵌入产物只读段（W^X 内存镜像或 PE/ELF/Mach-O rodata）；生成程序入口把 `(ptr, len, abi_version)` 传给 `rt_abi` 的 `mora_rt_program_load`；`rt_exec` 一次性校验 magic/ABI 版本/校验和/段边界/对齐并安装只读表与索引，之后运行时只读访问；运行期不做类型字符串解析、不依赖 `mir::ControlProgram`。backend 只负责生成与布局，校验与装载由 `rt_exec` 负责（`rt_abi` 仅薄 C ABI 入口）。
- **错误边界与 `MoraError` 拆分**：M2a–M3 期间根 `src/error.rs` 维持现有编译器面向形态。**M4** 执行拆分：纯运行期/IO/任务/CLI 边界契约 `MoraError`/`MoraResult`（**不含** `Diagnostic`/`TypeError`/`Span` 等编译器类型）定义于 `crates/mora-rt-common`；`src/error.rs` 直接依赖并 re-export 纯边界契约，不再经 `common`；编译器面向变体与方法（`TypeckDiagnostics`、`Spanned`、`from_type_error` 等）迁至根 `common` 的 `CompilerError`（`src/common/compiler_error.rs`），并迁移全部调用点（当前全仓 61 个文件引用 `MoraError`）；白名单 `error` 行与 `common` 行在 M4 切换生效。`source.rs`、`TypeckResults`、`Diagnostic`/`type_error`、求解器/算法类型（`Type`/`TypeArena`/`TypeVar`/推理 `EffectRow`/`NominalRegistry`/`TypeHint`/`omega`）留根 crate。
- **`crates/mora-asm`**：零外部 crate，仅 ISA 字节编码器 + W^X 内存页管理叶子；由 `src/backend/` 与 `rt_compute::tensor_jit` 共用；动态 `tensor_jit` 微内核生成器留 `rt_compute`，不得整体搬入 `src/backend/`。
- **`crates/mora-rt`**：**0 依赖**前端/MIR/`backend`/`omega`/`common::source`；层链 `rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec → rt_abi` 严格无环，`rt_abi` 为 `extern "C"` 薄符号表（0 `mir` 依赖）；GPU kernel 的 `omega`/`kernel_bounds` 证明在编译期完成，运行时不携带 Presburger 求解器。
- **过渡期 `interp`**：仅在根 `mora` crate 存在（M4 起映射为 `interp` 逻辑层 `src/interp/**`）；M7 删除时 `crates/mora-rt` 0 文件改动。其定位为 **功能冻结 + IR 跟随（IR-following oracle）**：不增加新语言特性/性能优化，但必须随 M2–M5 的 v9 IR/元数据/landing-pad/CallingConv/静态图指令做最小适配，继续承担全量测试与 `--opt=0/1/2` 语义对拍参考执行器；M6 三方对拍达标后 M7 整块删除。
- **守卫两阶段**：M0 ADR 冻结完整白名单表文本并产出守卫预演/负例清单，M0 仍按现行 12 层布局保持 `core_architecture_guard` 全绿；M4 切换映射/路径（`backend`、`runtime`→`crates/mora-rt/**`、`interp`→`src/interp/**`、共享 crate）并强制生效。

### 3.2 完整 13 逻辑层白名单（永久层 + 共享 crate + 过渡 interp）

> 完整白名单；未列边、未知层、生产 `test_support` 边与环一律 fail closed。永久 13 层：`app`、`common`、`error`、`syntax`、`hir`、`macro`、`typeck`、`mir`、`mir/lower`、`lsp`、`pipeline`、`backend`、`runtime`；另列 2 个共享 crate 与 1 个过渡 `interp`（M7 删除）。

| 层 / crate | 生产文件映射 | 允许依赖 |
|---|---|---|
| `app` | `src/lib.rs`、`src/main.rs`、`src/cli/**`、`src/bin/**` | `app`、`common`、`error`、`lsp`、`pipeline`、`backend`、`runtime`、`interp`(仅过渡) |
| `common` | `src/common/**` | `common`、`mora-rt-common`（仅 re-export 纯数据类型） |
| `error` | `src/error.rs` | `error`、`mora-rt-common`（直接 re-export 纯边界 `MoraError`/`MoraResult`；M4 拆分完成后生效） |
| `syntax` | `src/syntax/**` | `syntax`、`common` |
| `hir` | `src/hir/**` | `hir`、`syntax`、`common` |
| `macro` | `src/macro/**` | `macro`、`hir`、`common` |
| `typeck` | `src/typeck/**` | `typeck`、`hir`、`common` |
| `mir` | `src/mir/**`（排除 `src/mir/control/lower/**`） | `mir`、`common` |
| `mir/lower` | `src/mir/control/lower/**` | `mir/lower`、`hir`、`common`、`mir` |
| `lsp` | `src/lsp/**` | `lsp`、`syntax`、`hir`、`typeck`、`macro`、`common` |
| `pipeline` | `src/pipeline.rs`、`src/pipeline/**` | `pipeline`、`common`、`syntax`、`hir`、`macro`、`typeck`、`mir`、`mir/lower` |
| `backend`（新增） | `src/backend/**` | `backend`、`common`、`mir`、`mora-asm` |
| `runtime` | `crates/mora-rt/**`（6 子层 + `rt_abi`；M2a 最小装载骨架，M4 完整拆分） | `runtime` 子层白名单、`mora-rt-common`（含纯边界 MoraError/纯数据类型）、`mora-asm`；禁 root `common`/`mir`/frontend/backend |
| `mora-rt-common` | `crates/mora-rt-common/**`（M2a 建最小 crate，M4 扩展） | `mora-rt-common` |
| `mora-asm` | `crates/mora-asm/**` | `mora-asm`、`mora-rt-common` |
| `interp`（过渡，M7 删除） | 根 crate 过渡解释器文件（M4 起 `src/interp/**`） | `interp`、`common`、`error`、`mir`、`mora-rt-common`、`runtime`（经 `mora-rt` 公共 API） |

- **`app` 调用 `backend` 且不引入 `app → mir` 边**：`app` 允许依赖 `backend`；`pipeline` 返回 `CompiledProgram`/只读程序产物；`app` 不直接引用 `crate::mir` 类型路径（由 `backend` 公开入口接收 `&mir::ModuleIr`/`&CompiledProgram` 或经 `common` 中立句柄传递，具体签名由 M0 ADR 定稿）。`backend` 不依赖 `pipeline`/`app`/`runtime`；守卫必须断言 `app` 对 `mir` 引用为 0，且上述 13 层 + 共享 crate + 过渡 `interp` 映射完整。

## 4. 中端（MIR / 优化 / v9）契约

### 4.1 类型与元数据

- **`MirType`**（纯数据定义于 `crates/mora-rt-common`，根 `src/common/mir_types.rs` re-export；中立于前端求解器，无 `TypeVar`/约束）：包含语义类型、字段布局描述与 `TargetLayout` 求值、拆箱标量/定长元组、已解析 `ResolvedEffectRow`、静态张量 `DType/Shape/Device`；目标 ABI 偏移/对齐由后端解析；v9 缓存记录 target/ABI key 或失效规则。
- **`ModuleMetadata` / `ModuleImage`**（纯数据定义于 `crates/mora-rt-common`；只读，一次性装载）：`StructMeta`、`EnumMeta(EnumId, u16)`、`TraitMeta` + `VTableLayout`、`ImplTable`、`TypeAlias`、`KernelProgram`（含编译期边界证明）、`EinsumPlan`、`DagBlueprint` 槽位与调试段；backend 生成只读 `ModuleImage`，程序入口经 `rt_abi` 传给 `rt_exec`，由 `rt_exec` 校验并装载为只读表；删除全部 7 条 `Register*` 运行期注册指令。
- **`LinkedPackage`**：模块级 `ModuleIr` 按 `ModuleId` 共享只读程序体；`ExportSlot`/`CallExtern`/`LoadModuleExport`/`InitModule` 静态链接；模块初始化按 `ModuleId` 恰好一次，零 `control.clone()`。

### 4.2 v9 指令与删除清单

- 新增/特化：`MakeTuple`/`TupleProj`、`NumericCast(CastPlan)`、`BinarySpec`（`IntChecked`/`IntCmp`/`IntBitwise`/`Float`/`Scalar(DType)`/`Tensor(...)`/`StringConcat`/`PolyFallback`）、`CallStatic`/`CallBuiltinMethod`/`CallDynTrait`、`FieldAssignSlot`/静态 `ProjectField.slot`、`EvalEinsum(PlanId)`、`ExecStaticDag(BlueprintId)`、`DebugSpanTable`。
- 删除：7 条 `Register*`、`LoadDyn`/`DefineDyn`/`AssignDyn`/`ExportDyn`、`CalleeTarget::DynGlobal`、`PatternTarget::Dyn`、`Import { path: String }`、`Pipe`、`EvalAssert`/`Aggregate`、`"__checked_numeric_cast"`/`"__total_numeric_cast"`、`lower/state.rs` 5 张影子表与运行期泛型字符串解析器。
- `CombinatorFrame` 去糖：M2b 将 `List.{map,filter,reduce}`、`Struct` 缺省字段初值求值、`!=`（`BoolNot`）展开为普通 MIR CFG 循环/直接调用；`NoGrad`/AD tape/水位线回调降为显式 MIR 守卫或状态机帧；**严禁 Mora 闭包经 `rt_abi` C 栈帧穿越 `handle`/`perform`**。
- 数值/错误语义：checked `Int` 溢出、除零、`assert`、`to_int`/`to_float`、I/O 与取消产生错误必须触发 LIFO `defer` 且可被 `try_call`/任务句柄捕获；M2b 将 `defer` 展开为 MIR normal/error 双路径 landing-pad（废除 `CallFrame::DeferDrain`）；M4/M6 为可失败函数固定双寄存器返回 `(err_tag_or_ptr, payload)`；**严禁跨 `rt_abi` `extern "C"` 使用 Rust panic 栈展开**。

### 4.3 效应状态机与调用约定

- `CallingConv::NativeStack`：仅当由 `MirType`/`EffectRow` 与调用图**证明**无 `Perform`、无多发续延、无 `AwaitFuture`/纤程挂起、无可被 `handle` 拦截的 ambient 效应（含 `random.*` 等），且所有可达被调目标（闭包、`dyn Trait`、函数值、`any`、高阶内建）均证明安全；否则一律 `CallingConv::StateMachineFrame`（可克隆堆帧，承载多发续延）。
- 纯函数紧循环协作式抢占/取消：`NativeStack` 必须在循环回边与递归序言插入低开销 `fuel/cancel` 安全点，保持 `p4_unboxed_vm_and_fibers` 的 `preemptions > 0` 与 `TaskContext` 取消语义（与多发续延帧克隆解耦）。
- `MirType::Fn` 显式 `CallingConv`；effect-subtyping 向上转型点（如 `pure` 函数传给期望 `E/async` 的高阶参数）生成零分配 ABI 适配 Thunk（`NativeStack → StateMachineOutcome::Completed`）；禁止原生栈拷贝/栈指针重定位。
- `verify_program` 独立验证 CFG/SSA、`MirType`/Layout/Target、`CallingConv`/EffectRow/调用图完备、元数据/跨模块导出、Perceus、DebugSpan；每次 pass/encode/decode 后验证；不复用优化器唯一 liveness 结论作为真值。

### 4.4 泛型、单态化与优化

- 单态化实例键 `(ModuleId, FnId, Box<[MirType]>, Box<[i64]>)`；编译期消去 `CallGeneric` 的 `const_arg_regs` 与 `GetConstGeneric`；多态递归深度硬上限，超限 fail-closed 结构化 `Diagnostic`；`MakeDynTrait` 构造点为每个 `(ConcreteMirType, Trait)` 生成静态拆箱/装箱 VTable Shim，静态调用一律走拆箱寄存器 ABI。
- 精确 `Purity`：`IntChecked`/`Div`/`Mod` 保持 `Fallible`；Float/Cmp/Bitwise/只读投影/无副作用转换可 `Pure`；GVN/LICM 不误外提 trap；DCE 不删除可能 trap 的操作；Perceus 基于静态 callee + `MirType` 跨模块借用摘要，禁止方法名后缀启发式；原地复用保留多发续延 `active_handler_barriers == 0` 守卫（仅当静态证明无外层 handler 时可消去）。
- 优化管线 `opt/{mod,mem2reg,const_prop,gvn_licm,monomorph,inline_lto,effect_lower,cfg_dce,perceus}.rs`；`--opt=0/1/2` 对参考语义严格等价；按命令分层默认：`mora run`/`mora test` 默认 `Basic`，`mora build` 默认 `Aggressive`，保留显式 `--opt` 覆写。

### 4.5 字节码 / 模块 IR v9 与 CLI 产物

- `MORABC02` `BYTECODE_VERSION = 9`（codec 与守卫双常量一致）；v6/v7/v8 在载荷解码前以稳定错误拒绝；确定性 LEB128 + FNV-1a；`.morac` 仅为 v9 模块 IR 缓存；`encode_package`/`decode_package`/`CompiledProgram` 等签名与 CLI 语义在 M0 完成定义（迁移计划 §5 M0-3）中给出终态迁移或移除定义。
- **v9 完整格式冻结**：M0 ADR 一次冻结 v9 完整 schema（含 `DebugSpanTable`、`ExecStaticDag`、`CallingConv`、`ModuleMetadata`、ABI 描述符与全部预留指令/字段）；M2–M5 只实现/填充已冻结内容，不在后续阶段临时改格式（确需变更须走 ADR amend）。
- CLI breaking 变更必须在 M0 ADR/迁移计划与 `README`/`mora-spec`/`CHANGELOG` 逐条列明：`mora run/test/profile/bench`、`mora build -o`、`mora build --emit-bc`、`mora a.morac`、`execute_program`/`run_main_task`、`MORA_OPT`/`MORA_DISABLE_NATIVE_JIT` 等；不静默保留字节码解释执行双轨。

## 5. 运行时与工作区契约

- **Runtime 6 子层 DAG**：`rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec` + `rt_abi` 薄边界；同层依赖允许，未列/反向边 fail closed；`rt_compute` 内 `compute_dag/ir` 与 `autograd/tape` 为叶子；`rt_data` 含 `Value`（封闭 `Value::Resource(ResourceKind, Arc<dyn RuntimeResource>)` + `Value::Tuple` + 动态边界）、`RegSlot`/`BorrowArg`、`DeviceVramBuffer` trait、`TapeNodeId`、`fbip`、`value_ops`；`rt_exec` 含永久 `CoreRuntime`/`ExecSession`/`ModuleInstanceTable`/`FiberDriver`/`StateMachineFrame`/`HandleBarrierState`/`CapturedContinuation`/`NoGradGuard` 等；`CombinatorFrame`/`CallFrame::DeferDrain` 由 M2/M3 MIR 去糖与 landing-pad 淘汰，不进入永久 `rt_exec`。
- **`tensor.rs` 三刀破环**：`DeviceVramBuffer` trait 与 `TapeNodeId` 下沉 `rt_data`；可微算子包装与随机初始化（改收 `&mut RandomState`）上移 `rt_compute`；切断 19 条双向模块环（11+ `value ↔ subsystem` 及 `vm/builtins`、`compute_dag/gpu|native_jit`、`autograd/autograd_higher_order`、`builtins/fs`、`core/random`）。
- **`rt_abi` 与 `mora_rt_stub`**：`extern "C" fn mora_rt_*` 稳定入口（Perceus/FBIP alloc/retain/release/reuse、状态机帧/续延、调度 yield/await/spawn、OS/IO/TLS/FS、张量/DAG/GPU、结构化错误与 `MoraStackTrace` 展开钩子）；ABI 版本/symbol 校验；`mora run` W^X 与 `mora build` 静态绑定完全对称共用；`mora-rt` 可独立产出不含前端/LSP/解释器/omega/source.rs 的 `staticlib`/stub。
- **`ModuleImage` 装载与 `rt_abi` 契约**：`mora_rt_program_load(const u8* image, size_t len, u32 abi_version) -> handle/err` 由 `rt_exec` 实现；校验 magic/ABI/校验和/段边界/对齐后安装只读元数据表与索引；生成代码只按注册表/描述符访问，不解析字符串、不链接 `mir` 类型。ABI 版本/目标不匹配 fail closed。
- **M6c Linker Contract（M0 ADR 冻结）**：明确 per-target 允许的系统动态库/import 白名单与最低版本（Windows Win32/ucrt、Linux libc/libm 等、macOS libSystem）；入口/CRT 由精简 stub 提供（`_start`/`mainCRTStartup`/`_main` 调用 `mora_program_entry`，runtime 初始化 OS/TLS/heap/scheduler 后调用 `mora_rt_program_load`）；明确 TLS 模型、支持的 relocation 种类（含 ASLR/base reloc）、展开表（Win x64 `.pdata`、SysV `.eh_frame`、Mach-O compact unwind/LSDA）以及 `StackMap`/`DebugLineTable` 的 Mora 栈回溯；macOS 需明确 chained fixups 与 arm64 纯 Rust ad-hoc `LC_CODE_SIGNATURE`；stub 由 `crates/mora-rt` 按目标/ABI 构建并随 `mora` 发布内嵌/配套分发，target triple/ABI version/指针宽度/字节序/min OS 匹配校验，缺失或未知符号 fail closed；开发期系统链接器仅对拍 oracle。**平台分级（R5）**：Tier 1 = x86-64 Windows（Win64 ABI，当前主机可实跑）；Tier 2 = x86-64 Linux（SysV ABI）；Tier 3 = aarch64 Linux/macOS（AAPCS64）。Tier 2/3 在缺少对应 runner 时标 `blocked-on-runner`，不得在 Windows 上宣称全格式绿灯。
- **生产零容忍**：GPU 缺驱动或不支持 dtype/device 默认直接报错（仅显式 `emulated` 设备或 `--allow-cpu-emulation`/`MORA_ALLOW_GPU_EMULATION=1` 才仿真并告警）；`LoadDyn`/符号缺失、`checked_index`、launch 标量、GPU 全局 `buf<T>` 边界均 fail closed；无静默 CPU 仿真/降精度/截断。
- **协作式并发/I/O**：runtime 核心非顶层 `scheduler.block_on == 0`；`exec`/`sleep`/`file`/`run_fs`/`tls` 等 effectful builtin 全走 `CallAction::AwaitFuture`/`VmYield::AwaitFuture`；修复 `sleep` 被 `eval_pure_builtin` 抢先同步；阻塞任务走有界线程池；`epoll` 完整 `ADD/MOD/DEL` 状态机与 fd 级兴趣表；scheduler/poller/profiler 去进程级 `OnceLock`；`mora test --jobs` 注入独立实例；长算子接入 `TaskContext` 取消检查点。
- **规模与守卫**：`src/runtime/**` 与全核心/`backend`/`crates/**` 每文件有效行 ≤2000；删除扁平 `RUNTIME_BASELINE`；`core_architecture_guard` 扩展扫描 workspace、13 逻辑层、Runtime 6 子层、ABI 边界与 `target_file` 真实读取/`test_support` 隔离。

## 6. 原生后端与 AI-Native 栈

### 6.1 统一零依赖原生后端（`src/backend/**`）

- 机器无关 LIR：单态化物理布局 MIR → LIR → 寄存器分配（拆箱标量/结构体/元组入物理寄存器）→ Perceus RC 精准插入（保留多发 handler barrier 守卫）→ `StackMap`/`DebugLineTable` 驱动 `MoraStackTrace`。
- 架构编码器与平台分级：复用 `crates/mora-asm`；严格 W^X（RW→RX + icache flush），0 `RWX` 页；每个 ABI 有调用约定/callee-saved/栈对齐/结构体传参/错误返回/多发续延/取消安全点黄金测试。
- 双输出共用同一代码生成器：`mora run/test/profile/bench` 默认 `Basic`，W^X 内存页直跑；`mora build` 默认 `Aggressive`，自研 PE/COFF·ELF64·Mach-O 节/重定位/入口/符号/展开表绑定 + 预置精简 `mora_rt` stub 产出原生可执行文件（**M6c-A**：用户侧 0 外部 C 工具链依赖；不假设 `link.exe`/`lld-link`/Xcode CLT/`cc`；含 macOS arm64 纯 Rust ad-hoc 签名处理；完整边界见 §5 M6c Linker Contract）；系统链接器仅开发期对拍 oracle，不进入发布路径；不支持目标/ABI 版本不匹配 fail closed，不静默退回字节码拼接。
- 切面硬门槛：M0 实测完整测试集合 + 10 范式矩阵 + 6 旗舰示例在“过渡 IR-following VM vs 原生 W^X vs 原生 `mora build`”下 stdout/exit/错误类别/`MoraStackTrace` 行号 100% 一致；`src/backend/**` 全文件 ≤2000 有效行、0 外部 crate；性能/内存/体积按 M0 钉死的单一数值阈值验收（每类负载下界 + 几何平均；体积/内存上限），未达阈值阻断发布。
- M7 单次硬切退役根 crate `rt_interp` 与旧宿主复制拼接 `bundle.rs`/旧 `.morac` 执行入口；把 `VmEngine`/`ScriptFrame`/`MORABC02TAIL`/`try_load_embedded_bundle`/`run_bundled_program` 写入 `LEGACY_STACK_PATHS`/`LEGACY_SYMBOLS` 0 残留守卫；`src/lsp/**` 与 `src/bin/lsp.rs` 保持 0 引用、不受退役影响。

### 6.2 AI-Native 计算图、AD 与设备

- 编译期静态纯张量区域（含 `einsum` 展开）自动提取 `TensorDagBlueprint`（自动融合 + 编译期符号 AD）→ `ExecStaticDag`；运行期 `trace_dag` 保留动态控制流/显式自省；两入口共享唯一 op registry + 唯一中立 AD 伴随规则表 + 4 遍融合 + `DagMemoryPlan` + `DagPlanCache` + 硬件后端；`linalg`/`stats` 接入 canonical op/AD。
- `DeviceBackend v2`：`TypedHostSlice`/`TypedHostBuf` 原生低位宽（`f32`/`f16`/`bf16`/`fp8` 统一 `f32` 累加 + RNE 量化，`f64` 仅 `f64` 张量），消除 CPU DAG/JIT `Vec<f64>` 中转；`gpu/common.rs` 共享 `VramArena`/`ShaderCache`/`KernelBinaryCache`/`LaunchPlan`；5 个 GPU 超限文件拆分 ≤2000。
- `kernel_bounds` 扩展全局 `buf<T>`（`omega` 证明 + 未证点设备端 fail-closed trap，CPU/PTX/SPIR-V/MSL 四端一致）；CUDA 动态 SM target；launch 标量/dtype 不截断；`native_jit` 结构等价键 + 有界容量淘汰；`compute_dag` 真实逐节点/融合核计时；`fin<N>`/`where`/资源配额证明进入 IR/运行时守卫；`int()/float()`/tensor/kernel/distributed 标量统一 `common/numeric_cast`。
- `std/nn/layers.mora` 去除 `DynTensor/unpack/assert` 静态边界；`std/nn/serving.mora` 应用协议迁出至 `std/serve` 或组合层（固定 M7）；`std/{sync,io,os}.mora` 收紧 `any`；核心 0 HTTP/MCP 符号。

## 7. 规范级完成不变量（Normative）

1. **单一执行管线终态**：M7 后唯一执行器为 `src/backend/**` 原生后端（W^X 或原生二进制经 `rt_abi`/`mora-rt`）；无树遍历解释器、无字节码解释执行循环、无第二后端/兼容开关；根 crate `rt_interp` 整块删除。过渡期（M2–M6）`rt_interp` 采用**功能冻结 + IR 跟随（IR-following oracle）**，随 v9 做最小适配以维持全量测试/语义对拍，M7 删除。
2. **静态健全性优先与 fail closed**：静态可判定错误编译期拒绝；缺失结论/符号/元数据 fail closed；无静默 `any`/`Nil`/CPU 仿真/截断；无兼容 shim/双轨入口。
3. **类型/符号/效果贯穿**：`MirType`/`TypeId`/`SymbolId`/`NominalId`/`ModuleId`/`EffectRowId`/`DType`/`ShapeId`/`DeviceId`/`BuiltinMethodId`/`VTableId` 是 IR/codec/后端稳定身份；IR 无裸类型名字符串（显式 `any`/FFI 边界除外）。
4. **无运行期类型注册与动态回退**：`Register*`/`LoadDyn`/`DefineDyn`/`AssignDyn`/`ExportDyn`/`DynGlobal`/`Import{path}`/字符串泛型解析/伪转换方法为 0；元数据只读一次性装载；模块初始化按 `ModuleId` 恰好一次。
5. **单一事实源**：方法表、形状代数、数值转换、AD 规则/op registry、布局规则各一个 owner；纯数据类型（`DType`/`DeviceType`/`ShapeType`/`DimExpr`/`ResolvedEffectRow`/纯 ID/`MirType`/`ModuleMetadata`/`ModuleImage`）唯一定义在 `mora-rt-common`、根 `common` 仅 re-export，求解器/算法类型留根；禁止 typeck/runtime/内省多份表漂移。
6. **精确纯度与优化等价**：typed Purity 区分 Pure/Fallible/Effectful；`--opt=0/1/2` 对参考语义严格等价（Int 溢出/除零/NaN/effect/Perceus/多发续延/tensor）；Perceus 仅在旧值死且唯一时复用；原地复用保留多发续延 handler barrier 守卫。
7. **独立 Verifier**：校验 CFG/SSA、`MirType`/Layout/Target、`CallingConv`/EffectRow、metadata ID、跨模块导出、Perceus、DebugSpan；每次 pass/encode/decode 后验证；不复用可能共模错误的唯一 liveness 真值。
8. **`MORABC02` v9**：单版本常量；v6/v7/v8 载荷解码前拒绝；确定性 LEB128/FNV；`.morac` 仅 v9 ModuleIR 缓存；CLI breaking 语义文档化，不静默双轨。
9. **效应状态机与 ABI**：`effect_lower` 保守完备；`NativeStack` 仅证明纯/无挂起/无可拦截 ambient effect；循环回边/递归序言 `fuel/cancel` 安全点；`MirType::Fn` CallingConv + 向上转型 Thunk；无原生栈拷贝；无 `CombinatorFrame` C 栈穿越 `handle/perform`；`defer` 用 MIR landing-pad；双寄存器错误返回，无 FFI-Unwind panic。
10. **Runtime 6 子层 DAG 与规模预算**：`rt_data→rt_sys→rt_compute→rt_device→rt_builtins→rt_exec` + `rt_abi` 薄边界 0 违规 0 环；完整 13 逻辑层 + workspace crates + 过渡 `interp` 白名单（§3.2）0 违规；`rt_interp` 仅根 crate 过渡；全核心/`backend`/`runtime`/`crates/**` 每文件 ≤2000 有效行；`RUNTIME_BASELINE` 退役；19 双环→0；`mora-rt` 0 依赖前端/`mir`/`backend`/`omega`/`source.rs`；`app` 0 直接引用 `mir`（经 backend 入口传递）。
11. **生产零容忍**：GPU 缺驱动/不支持 dtype/device 默认 fail closed（仅显式仿真开关）；launch 标量不截断；全局 `buf<T>` 边界四端一致；核心 0 协议耦合。
12. **统一原生后端**：严格 W^X（0 RWX 页）；拆箱寄存器/结构体/元组；Perceus RC 精确；`StackMap`/`DebugLineTable` 驱动 `MoraStackTrace`；`mora build` 真原生 PE/ELF/Mach-O 可执行文件（0 `MORABC02TAIL`、0 前端/LSP/VM 符号）；自研绑定 + 预置精简 stub，用户侧 0 外部 C 工具链；M6c Linker Contract 按 §5 冻结；不支持目标/ABI 不匹配 fail closed；开发期系统链接器仅对拍 oracle；Tier 2/3 无 runner 时 `blocked-on-runner`。
13. **AI-Native 单一执行**：Tensor/AD 唯一由静态区域/`trace_dag`/KernelProgram 共享规则驱动；`fin`/`where`/resource proofs 落地；低位宽无 `f64` 中转；`compute_dag` 真实计时；JIT 结构键+有界淘汰；`mora build` 不丢动态 JIT；无静默降级。
14. **错误/诊断**：编译期领域错误结构化（`CompilerError` 承接编译器面向错误；`MoraError` 仅 app/宿主边界纯契约）；原生运行期错误带 `SourceSpan`/`MoraStackTrace`；`VerifyError` 不误标 parse。
15. **测试/文档/守卫同步**：所有测试分类、迁移台账实时对账、文档权威/提交戳/守卫全绿；`LOCKED_SIGNATURES`/`REQUIRED_DOC_SECTIONS` 随终态同步；不靠 `ALLOW`/放宽断言制造全绿。
16. **零依赖与冻结**：0 外部 Cargo 依赖、Rust stable edition 2024；宿主原语留 Rust；不解冻伪自举。

## 8. 公开 API、CLI 与数据表示破坏性变更（须在 Accepted 时同步记录）

| 项目 | 变更 | 迁移路径 |
|---|---|---|
| `mora run` / `mora test` / `mora profile` / `mora bench` | 默认 `OptLevel::Basic`；M7 后统一走原生 W^X，不再走字节码 VM | 显式 `--opt=0/1/2` 覆写；更新 CLI 文档/测试 |
| `mora build -o` | 默认 `OptLevel::Aggressive`；产出真原生 PE/ELF/Mach-O 可执行文件（自研绑定 + `mora_rt_stub`），0 `MORABC02TAIL` | 旧字节码拼接产物需重建；不得依赖系统 C 工具链 |
| `mora build --emit-bc` / `.morac` / `mora a.morac` | v9 仅作为模块级 IR/元数据确定性缓存；M7 后不再直接解释执行 | M0-3 明确保留/改名/迁移方案并写入 CHANGELOG/spec；不保留静默双轨 |
| `execute_program` / `run_main_task` / `CompiledProgram` | 过渡期仅作 IR-following VM oracle；终态为原生后端入口；M7 移除旧入口 | M4/M5 提供后端无关测试门面并分批迁移固定 grep 判据覆盖的测试集合（数量 M0 重测）；同步 `LOCKED_SIGNATURES` |
| `MORABC02` v8 及更早 | 载荷解码前拒绝（v6/v7/v8） | 从 v9 源码重建 |
| `Value::{Cons,Compose,Partial,Curry}`、`MergeStrategy`、`EvalAssert`/`Aggregate` | 经 `mora-spec.md` 核定后清退/下沉 `std/testing` | 测试迁移台账逐条登记；受控破坏性变更 |
| `MoraError` / `CompilerError` | M4 拆分：纯边界 `MoraError`/`MoraResult` 在 `mora-rt-common`；编译器面向变体/方法迁至根 `common::CompilerError` | M4 迁移全部引用点（当前 61 文件引用 `MoraError`）；`src/error.rs` 仅 re-export 纯边界契约；更新白名单 `error` 行 |
| `common::json::JsonValue` | 拆为 `Int(i64)` / `Float(f64)`（D292） | LSP 整数字段用 `Int`，浮点用 `Float` 带 `.0`；同步 LSP/spec 测试 |
| `runtime` 公开模块路径 | `crates/mora-rt-common`/`mora-asm`/`mora-rt` workspace 拆分；`value`/`flow` 已折叠边界保持 | 直接迁移路径；不保留兼容 re-export；更新依赖白名单与守卫 |
| `tests/bytecode_v7.rs` | M2 硬切 v9 时该 v8 线格式契约测试即失效 | M2a 改名为 `tests/bytecode_v9.rs` 并改写为 v9 往返/拒 v6-v8 契约；`tests/w4_mora_build_single_binary.rs` 在 M7 切原生格式 |
| `std/nn/serving.mora` | 应用协议与 AI 核心库混合 | 固定于 M7 迁出至 `std/serve` 或组合层并更新 `std/manifest.json` |

## 9. Test reclassification

沿用 `ADR-frontend-type-system-rewrite` §15 与 `docs/decisions/agent-context-authority.md`：

- 所有新增/迁移/删除测试必须登记 `tests/test_classification.json`；新测试不默认 Contract。
- 新增 `tests/midend_backend_rewrite_test_migration.json`（复用前端 §4.3 schema/6 字段/5 条守卫规则），并与既有 `tests/frontend_rewrite_test_migration.json` A10 实时对账联动；cutover 后一次性重置须留痕。
- `p13_exec_saturation` 转 Regression 并在 M1b 关闭；`D292` 随 M0 修复迁移；旧 Characterization/Known-defect 不得阻止正确修复；禁止删除测试/放宽断言/保留兼容快照制造全绿。
- 按固定 grep 判据（`git grep -l execute_program -- tests/`、`run_main_task`、`ControlProgram`、`MORABC02`）在 M0 实测并登记迁移测试面（不在文档写死数字）；`execute_program` 测试经门面分批迁移并登记；`tests/bytecode_v7.rs` 在 M2a 切为 `tests/bytecode_v9.rs`；`tests/w4_mora_build_single_binary.rs` 在 M7 切原生格式并登记。

## 10. 必须同步修改的守卫与文档（M0/M7 清单）

- `docs/decisions/midend-backend-rewrite.md`（本文件，M0 转 Accepted）；`docs/midend-backend-rewrite-migration-plan.md`（Descriptive，随基线/执行更新）。
- `AGENTS.md` §1.2、`docs/README.md` §0/索引、`README.md` Project definition/架构/CLI、`docs/core-kernel-contract.md`（含 §5/§9）、`docs/architecture-diagram.md`（新图 + 40-hex commit stamp）、`docs/mora-spec.md`、`CHANGELOG.md`、`std/manifest.json`。
- 既有 Accepted ADR 不直接改条款：由本 ADR Supersedes/Amends 表声明，并在 M0/M7 同步其受影响的规范性引用。
- `tests/core_architecture_guard.rs`：workspace 扫描、`BYTECODE_VERSION=9`、13 逻辑层 + Runtime 6 子层 + workspace crate 边界、≤2000 有效行、退役 `RUNTIME_BASELINE`、0 `Register*`/`LoadDyn`/`DefineDyn`/`AssignDyn`/`ExportDyn`/`DynGlobal`/`Import{path}`/字符串泛型解析/伪转换、0 非顶层 `block_on`、0 `CombinatorFrame`、0 已清退 `Value` 遗产变体、0 `rt_interp`/解释器循环/`MORABC02TAIL`/`try_load_embedded_bundle`/`run_bundled_program`（M7 后）、`crates/mora-rt` 0 frontend/mir/backend/omega/`source.rs`、`target_file` 真实读取、`test_support` 隔离、单一方法/形状/数值/AD/op owner 断言、`LOCKED_SIGNATURES`/`REQUIRED_DOC_SECTIONS` 终态同步。
- `tests/agent_context_authority.rs`（新 ADR/计划文件/权威层级）、`tests/doc_link_hygiene.rs`、`tests/test_classification.json`、`tests/frontend_rewrite_test_migration.json`、中后端迁移台账、`tests/bytecode_v9.rs`、`tests/w4_mora_build_single_binary.rs`、`tests/p4_unboxed_vm_and_fibers.rs`、`tests/numeric_cast_guard_census.rs`、`tests/defect_probe_gates.rs` + manifest。
- `formal/mora_midend/` 与计划任务 ID/B1–B18/不变量保持同步；`check_coverage.py` 全绿；新增不变量必须映射到 Lean 定理或显式证据谓词。

## 11. 后果与风险摘要

- **收益**：强类型结论驱动全链路；静态去虚化/零字符串分派；明确原生 ABI/布局/错误语义；单一原生执行管线；稳定 workspace/`mora-rt`/`rt_abi` 边界；AI-native 静态张量区域与统一设备后端；生产零容忍健全性；性能与内存上限提升；计划结构不变量与核心语义定理经 Lean 4 机检。
- **成本与风险**：跨平台原生 ABI/对象格式/绑定器长期维护；`MirType` 目标布局与缓存失效；多发续延与原生栈/状态机/ABI 适配的语义角落；Perceus RC 在寄存器分配/unwind/多发续延下的正确性；`mora_rt_stub` 打包与 ABI 版本；大量测试与守卫迁移；Normative 文档同步；过渡期 VM 冻结与 M7 原子切面；`MoraError` 拆分与 61 处引用迁移。缓解措施见迁移计划 §7 与各阶段门禁（B1–B18）。
- **形式化验证对应**：`formal/mora_midend/` 已机检 13 层 DAG、Runtime 6 子层 DAG、阶段产物可用性、41 任务/16 不变量/B1–B18 证据结构闭合、`MirType` 布局良构、效应分类保守性、v9 verifier/codec 契约、`ModuleImage` 一次只读装载、W^X 生命周期、Perceus 复用守卫、双寄存器错误 ABI、核心类型保持（`eval_sound`）；证据谓词与范围边界见迁移计划 §9。
- **自检（AGENTS §0.5）**：已从底层原语（`MirType`/EffectRow/CallingConv/`ModuleMetadata`/`rt_exec`/`rt_abi`/`backend` LIR）推导完整语义；无兼容层；覆盖错误/并发/取消/多发续延/Perceus/原生错误返回；符合 AI-native 与静态健全性；不引入未来重做钩子；零外部依赖；保留伪自举冻结。
