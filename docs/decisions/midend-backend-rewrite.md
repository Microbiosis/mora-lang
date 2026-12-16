# Decision Log: 中端与后端贴合项目定义的改造（统一零依赖原生后端）

**Date**: 2026-12-16

**Version**: v0.x 中端/后端 cutover

**Status**: Accepted（2026-12-16 Owner 批准启动 M0；按条目生效，完整 Normative 文档同步见 §1 与迁移计划 M7）

**Approval**: 2026-12-16 · Owner（redmingwei）在本会话（`mvs_9fa3b559943241018636804cf87fccd6`）批准 Phase M0 实施规划：「请按以上已确认的计划方案实现，并运行相关测试。」（批准范围含 M0-1 将本 ADR 由 Proposed 转 Accepted）

**Decision ID**: ADR-midend-backend-rewrite

**Formal model**: `formal/mora_midend/`（Lean 4；`lake build` 全绿、零 `sorry`；结构不变量与语义定理由 `AxiomCheck.lean` 记录公理依赖）

**Related**: `AGENTS.md`、`docs/README.md`、`README.md`、`docs/mora-spec.md`、`docs/core-kernel-contract.md`、`docs/architecture-diagram.md`、`docs/decisions/frontend-type-system-rewrite.md`、`docs/decisions/freeze-pseudo-bootstrapping.md`、`docs/decisions/runtime-value-shape.md`、`docs/decisions/strong-typing-policy.md`、`docs/midend-backend-rewrite-migration-plan.md`

> **权威说明**：本 ADR 已于 2026-12-16 由 Owner 批准启动 M0 后转为 **Accepted**。分期、基线、任务表（41 项）、验收矩阵（B1–B18）、迁移台账与执行状态记录在 Descriptive 的 [midend-backend-rewrite-migration-plan.md](../midend-backend-rewrite-migration-plan.md)，不得反向修改本 ADR 的决策。既有 Normative 条款按本文 Supersedes / Amends 表同步修订。阶段子标签（M1a/M1b、M2a/M2b/M2c、M6a/M6b/M6c、M6c-A）与任务 ID 的对应见迁移计划 §5 开头的映射。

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
- **装载者与流程**：backend 将序列化只读 `ModuleImage`（含 `ModuleMetadata`、`MirType` 表、VTable/Impl/Kernel/Dag 描述符、调试段）嵌入产物只读段（W^X 内存镜像或 PE/ELF/Mach-O rodata）；生成程序入口把 `(image: *const u8, len: usize, abi_version: u32, out_handle: *mut *const LoadedProgram)` 传给 `rt_abi` 的 `mora_rt_program_load`（返回 `i32`，精确签名/错误码见本节下文）；`rt_exec` 一次性校验 magic/ABI 版本/校验和/段边界/对齐并安装只读表与索引，之后运行时只读访问；运行期不做类型字符串解析、不依赖 `mir::ControlProgram`。backend 只负责生成与布局，校验与装载由 `rt_exec` 负责（`rt_abi` 仅薄 C ABI 入口）。
- **错误边界与 `MoraError` 拆分**：M2a–M3 期间根 `src/error.rs` 维持现有编译器面向形态。**M4** 执行拆分：纯运行期/IO/任务/CLI 边界契约 `MoraError`/`MoraResult`（**不含** `Diagnostic`/`TypeError`/`Span` 等编译器类型）定义于 `crates/mora-rt-common`；`src/error.rs` 直接依赖并 re-export 纯边界契约，不再经 `common`；编译器面向变体与方法（`TypeckDiagnostics`、`Spanned`、`from_type_error` 等）迁至根 `common` 的 `CompilerError`（`src/common/compiler_error.rs`），并迁移全部调用点（当前全仓 61 个文件引用 `MoraError`）；白名单 `error` 行与 `common` 行在 M4 切换生效。`source.rs`、`TypeckResults`、`Diagnostic`/`type_error`、求解器/算法类型（`Type`/`TypeArena`/`TypeVar`/推理 `EffectRow`/`NominalRegistry`/`TypeHint`/`omega`）留根 crate。
- **`crates/mora-asm`**：零外部 crate，仅 ISA 字节编码器 + W^X 内存页管理叶子；由 `src/backend/` 与 `rt_compute::tensor_jit` 共用；动态 `tensor_jit` 微内核生成器留 `rt_compute`，不得整体搬入 `src/backend/`。
- **`crates/mora-rt`**：**0 依赖**前端/MIR/`backend`/`omega`/`common::source`；层链 `rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec → rt_abi` 严格无环，`rt_abi` 为 `extern "C"` 薄符号表（0 `mir` 依赖）；GPU kernel 的 `omega`/`kernel_bounds` 证明在编译期完成，运行时不携带 Presburger 求解器。
- **过渡期 `interp`**：仅在根 `mora` crate 存在（M4 起映射为 `interp` 逻辑层 `src/interp/**`）；M7 删除时 `crates/mora-rt` 0 文件改动。其定位为 **功能冻结 + IR 跟随（IR-following oracle）**：不增加新语言特性/性能优化，但必须随 M2–M5 的 v9 IR/元数据/landing-pad/CallingConv/静态图指令做最小适配，继续承担全量测试与 `--opt=0/1/2` 语义对拍参考执行器；M6 三方对拍达标后 M7 整块删除。
- **守卫两阶段**：M0 ADR 冻结完整白名单表文本并产出守卫预演/负例清单，M0 仍按现行 12 层布局保持 `core_architecture_guard` 全绿；M4 切换映射/路径（`backend`、`runtime`→`crates/mora-rt/**`、`interp`→`src/interp/**`、共享 crate）并强制生效。
- **纯数据类型与根 re-export 冻结清单（M0 定稿）**：`crates/mora-rt-common` 唯一定义、根 `src/common/**` 只 re-export（不得复制定义）：
  - `DType`、`Device`/`DeviceType` → `crates/mora-rt-common/src/dtype.rs` ↔ `src/common/dtype.rs`。
  - `ShapeType`/`DimExpr`、`ResolvedEffectRow`/`EffectLabel`、纯 ID newtype（`ModuleId`、`FnId`、`BlockId`、`VReg`、`LocalSlot`、`GlobalSlot`、`SymbolId`、`NominalId`、`TypeId`、`EffectRowId`、`ShapeId`、`DeviceId`、`BuiltinMethodId`、`VTableId`、`EnumId`、`TraitId`、`ImplId`、`TypeAliasId`、`KernelId`、`EinsumPlanId`、`DagBlueprintId`）→ `src/common/types/{device,shape,effect,arena}.rs`（`pub use mora_rt_common::*;`）。
  - `MirType`/`LayoutSpec`/`ModuleMetadata`/`ModuleImage` ABI 描述符 → `crates/mora-rt-common/src/mir_types.rs` ↔ `src/common/mir_types.rs`。
  - 根 `common` 独占（严禁进入 `mora-rt-common`）：`Type`、`TypeArena`、`TypeVarId`/`TypeVar`、推理 `EffectRow` 与 row unify/泛化算法、`NominalRegistry`、`TypeckResults`、`Diagnostic`/`type_error`、`TypeHint`、`omega`/`kernel_bounds` 算法、`SourceId`、`common::source`、`Mir`/`mir::lower` 与 `backend`。
- **`MoraError` / `CompilerError` 精确拆分（M4 执行）**：
  - `crates/mora-rt-common/src/error.rs` 定义纯边界 `MoraError`/`MoraResult<T>`：变体仅 `Runtime(String)`、`Task(String)`、`Channel(String)`、`Cancelled(String)`、`Timeout(String)`、`Io(String)`、`Serialization(String)`、`Other(String)`；方法仅 `kind_name`、`message`、`with_prefix`、`is_cancellation_or_timeout`、`Display`、`Error`；成员含任何 `Diagnostic`/`TypeError`/`Span`/`Parse`/`Typeck` 时不得进入该 crate。
  - 根 `src/common/compiler_error.rs` 定义编译器面向 `CompilerError`：变体 `Parse(String)`、`Typeck(String)`、`TypeckDiagnostics { message, diagnostics: Vec<Diagnostic> }`、`Runtime(String)`、`Task(String)`、`Channel(String)`、`Cancelled(String)`、`Timeout(String)`、`Io(String)`、`Serialization(String)`、`Other(String)`、`Spanned { span: Span, source: Box<CompilerError> }`；方法 `with_span`、`span`、`diagnostics`（递归处理 `Spanned.source`）、`from_type_error`、`from_type_errors`、`From<TypeError>`、`From<MoraError>`（把边界变体映射为同名 `CompilerError` 变体，不产生 `Spanned`）、`Display`、`Error` 归此类型；`src/error.rs` 直接 re-export `mora_rt_common::{MoraError, MoraResult}`，不再经 `common`，也不保留编译器方法的转发别名。
  - 迁移原则：M4 对当前 61 个引用 `MoraError` 的文件逐点迁移——运行时/任务/IO/CLI 边界站点保留边界 `MoraError`；类型检查/诊断/落盘校验站点改用 `common::CompilerError`；测试同步更新；白名单 `error`/`common` 行于 M4 同时切换。`From<DTypeError>`/`From<ScalarError>` 映射到边界 `MoraError::Runtime`，`From<KernelIrError>` 映射到边界 `MoraError::Serialization`。
- **`mora_rt_program_load` 装载合同（M0 冻结，M2a 最小实现、M4 扩展）**：`rt_exec` 是唯一装载者；`rt_abi` 仅薄入口：
  `pub extern "C" fn mora_rt_program_load(image: *const u8, len: usize, abi_version: u32, out_handle: *mut *const LoadedProgram) -> i32;`
  返回 0 成功；负数稳定错误码与 Lean `LoadError` 一一对应：`-1 AlreadyLoaded`、`-2 BadMagic`、`-3 BadAbi`、`-4 BadChecksum`、`-5 BadLength`、`-6 Misaligned`、`-7 Bounds`。校验顺序固定：① 已装载状态（无论入参内容）→ `AlreadyLoaded`；② 空指针/空 `out_handle`/零长 → `BadLength`；③ magic（`ModuleImage` 头两字节小端 `0x4D52` = `MR`）→ `BadMagic`；④ 入参 `abi_version == 9` 且镜像头 `abi_version == 9` 且 `TargetAbiKey` 与当前目标/ABI 匹配 → `BadAbi`；⑤ 头声明校验和 == 对 `image[header_size..len)` 的 FNV-1a 64 实算值 → `BadChecksum`；⑥ 头声明长度 == `len` → `BadLength`；⑦ 基址 8 字节对齐且各段 `offset % 8 == 0` → `Misaligned`；⑧ 段目录按 tag 严格升序/无重复/已知 tag/flags 为 0/区间在缓冲内且互不重叠 → `Bounds`。错误码归属冻结：magic/`image_format_version != 1`/reserved 非 0 → `BadMagic`；`header_size != 64`/`section_directory_offset != 64`/声明长度与 `len` 不符/空参 → `BadLength`；入参或镜像头 `abi_version != 9`/`TargetAbiKey` 不匹配 → `BadAbi`；校验和不符 → `BadChecksum`；对齐不符 → `Misaligned`；未知 tag/非 0 flags/段越界或重叠 → `Bounds`。成功时一次性安装只读元数据表（`readOnly = true`，`loadCount += 1`）并仅在成功时写 `*out_handle`；装载后只读、无卸载、无二次重装；失败保持状态不变；运行期不做字符串类型解析、不持有 `mir::ControlProgram`。
- **`ModuleImage` 二进制布局（M0 冻结，装载合同唯一输入）**：固定 64 字节头（全部小端）：
  - `0..2 magic: u16 = 0x4D52`（`MR`）；`2..4 image_format_version: u16 = 1`；`4..8 abi_version: u32 = 9`；`8..12 header_size: u32 = 64`；`12..16 total_len: u32`（声明长度，须等于传入 `len`）；`16..20 section_count: u32`；`20..24 section_directory_offset: u32 = 64`；`24..28 entry_module_id: u32`；`28..32 reserved0: u32 = 0`；`32..48 TargetAbiKey`（16 字节：`target_tag: u8` [1..4]、`pointer_width: u8`、`endian: u8`、`reserved: u8 = 0`、`abi_version: u32 = 9`、`layout_fingerprint: u64`）；`48..56 payload_checksum: u64`（FNV-1a 64 覆盖 `bytes[header_size..total_len]`）；`56..64 reserved1: u64 = 0`。
  - 段目录从偏移 64 起：`section_count` 条 16 字节记录 `(tag: u32, flags: u32 = 0, offset: u32, length: u32)`，按 `tag` 严格升序无重复、`offset % 8 == 0`、区间落在 `[header_size, total_len)` 且互不重叠；冻结 tag：`1 = ModuleMetadata`、`2 = MirTypeTable`、`3 = FunctionBodies`、`4 = DebugSpanTable`、`5 = ModuleExports`、`6 = ModuleImageAbiDescriptor`；未知 tag、非 0 flags/reserved 拒绝。任何字段/布局变更须 ADR amend。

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

- **版本与格式身份（M0 冻结）**：`MORABC02` 的 `BYTECODE_VERSION` 固定为 `9`（codec 与架构守卫双常量一致）；v6/v7/v8 在读取版本字段后、解码任何载荷与校验和之前，以稳定错误 `CodecError::UnsupportedVersion { found: u16, expected: u16 }` 拒绝（`expected = 9`，显示文本 `unsupported MORABC02 version {found}; expected 9`）。`.morac` 仅为 v9 模块 IR / 元数据确定性缓存；`mora a.morac` 直接执行在 M7 移除。
- **完整 v9 容器布局（M0 冻结；M2–M5 只实现/填充；改布局须 ADR amend）**：
  - 固定 64 字节文件头（全部小端）：`magic[8] = b"MORABC02"`（0..8）；`version: u16 = 9`（8..10）；`flags: u16 = 0`（10..12，非 0 拒绝）；`header_size: u32 = 64`（12..16）；`total_len: u32`（16..20）；`section_count: u32`（20..24）；`TargetAbiKey` 16 字节（24..40：`target_tag: u8` [1=windows-x86_64、2=linux-x86_64、3=linux-aarch64、4=macos-aarch64]、`pointer_width: u8 = 8`、`endian: u8 = 0`（little）、`abi_reserved: u8 = 0`、`abi_version: u32 = 9`、`layout_fingerprint: u64` = 该目标 `TargetLayout` 规范描述符的 FNV-1a 64）；`payload_checksum: u64`（40..48，FNV-1a 64 覆盖 `bytes[header_size..total_len]`）；`section_directory_offset: u32 = 64`（48..52）；`root_module_id: u32`（52..56）；`reserved: u64 = 0`（56..64，非 0 拒绝）。
  - 段目录：从偏移 64 起共 `section_count` 条 16 字节记录 `(tag: u32, flags: u32 = 0, offset: u32, length: u32)`，按 `tag` 严格升序、无重复、`offset % 8 == 0`、段区间互不重叠且落在 `[header_size, total_len)`；`total_len == input.len()` 且 `payload_checksum` 匹配，否则拒绝。冻结 tag：`1 = ModuleMetadata`、`2 = MirTypeTable`、`3 = FunctionBodies`、`4 = DebugSpanTable`、`5 = ModuleExports`、`6 = ModuleImageAbiDescriptor`；0 与 7..=`0x7FFF_FFFF` 未定义拒绝，`0x8000_0000..=0xFFFF_FFFF` 永久保留且不得出现（拒绝）。
  - 编码原语：长度/索引/ID 用无符号 LEB128（u32 ≤5 字节、u64 ≤10 字节，最短规范编码，拒绝 overlong/overflow）；`i64` 用 zigzag 后无符号 LEB128；`f32`/`f64` 为 IEEE-754 小端位模式（NaN 保留位模式）；`bool` 为 1 字节 `0/1`；字符串为长度前缀 UTF-8；所有表按冻结键排序（`ModuleId`/`FnId`/`ExportSlot`/`NominalId`/`TypeId`/slot），编码器不得依赖 HashMap 迭代顺序；同一 IR 重复编码字节相同（SHA-256 一致）。
  - 模块/导出/导入（Section 5 `ModuleExports`）：`module_count` + 按 `ModuleId` 升序模块表，每模块 `(module_id: u32, debug_name: string [仅诊断，运行期不解析], export_count, exports[(slot: u16, kind: u8, target_fn: u32, signature_type: u32)] 按 ExportSlot 升序, import_count, imports[(from_module: u32, slot: u32, export_slot: u16, kind: u8, type_id: u32)] 按 (from_module, slot) 升序, init_fn: Option<FnId>, entry_slot: Option<ExportSlot>)`。运行期链接只读 `ModuleId`/`ExportSlot` 表；不按 `debug_name` 或 `Import{path}` 字符串解析。
  - 类型表（Section 2 `MirTypeTable`）：`type_count` + 按 `TypeId` 升序条目 `(type_id: u32, tag: u8, payload, layout: LayoutSpec)`。`MirType` 标签冻结：0 Unit、1 Bool、2 Int{width u8, signed bool}、3 Float{width u8}、4 Char、5 String、6 Bytes、7 Any、8 Never、9 Nominal{nominal_id u32, arg_count + TypeId[]}、10 Tuple{arity + TypeId[]}、11 Fn{param_count + TypeId[], ret TypeId, effect_row_id u32, calling_conv u8}、12 Tensor{dtype u8, shape_id u32, device_id u32}、13 Resource{kind u16}、14 Ref{mutable bool, inner TypeId}、15 DynTrait{trait_id u32, vtable_layout_id u32}；禁止 `TypeVar`/推理约束。`CallingConv` 编码：0 `NativeStack`、1 `StateMachineFrame`（2..=255 拒绝）。`LayoutSpec` 冻结 `(size u32, align u32, field_count + (slot u16, offset u32, type_id u32, flags u8))`；`TargetLayout` 按 `TargetAbiKey` 求值。已解析 `ResolvedEffectRow` 表：`effect_row_count` + 按 `EffectRowId` 升序 `(row_id, label_count, sorted EffectLabel[id u16, payload u32])`，不含推理变量。
  - 元数据表（Section 1 `ModuleMetadata`）：逐表冻结——`StructMeta(struct_id, nominal_id, field_count, fields[slot u16, name_sym u32, type_id u32, offset u32, size u32, align u32, flags u8], size, align)`；`EnumMeta(enum_id, nominal_id, discriminant_width u16, variant_count, variants[tag u16, name_sym u32, payload_type_id u32])`；`TraitMeta(trait_id, name_sym, method_count, methods[slot u16, name_sym u32, fn_type_id u32, flags u8])`；`VTableLayout(vtable_layout_id, trait_id, entry_count, entries[slot u16, fn_id u32, shim_kind u8])`；`ImplTable(impl_id, trait_id, concrete_type_id, vtable_layout_id, methods[slot u16, fn_id u32]) 按 (trait_id, concrete_type_id) 升序`；`TypeAlias(alias_id, name_sym, target_type_id)`；`KernelProgram(kernel_id, name_sym, dtype u8, shape_id, device_id, params[is_buffer u8, dtype u8, shape_id, bounds_cert u8], body_length + canonical kernel IR bytes, bounds_certificate{proved bool, checks})`；`EinsumPlan(plan_id, input_count + shape_ids, output_shape_id, contraction_pairs[(input_a u16, dim_a u16, input_b u16, dim_b u16)], dtype u8, device_id)`；`DagBlueprint(blueprint_id, node_count, nodes[node_id u32, op_id u32, dtype u8, shape_id u32, device_id u32, input_count + edges u32], fusion_groups, grad_edges)`。M5 只按冻结槽位填充 `KernelProgram`/`EinsumPlan`/`DagBlueprint`；全部 7 条 `Register*` 与运行期类型字符串解析不进入 v9。
  - 函数体与 v9 指令（Section 3 `FunctionBodies`）：按 `FnId` 升序函数记录 `(fn_id, owner_module_id, name_sym, kind u8, calling_conv u8, effect_row_id, fn_type_id, param_count + VReg[], local_count, upvalue_count, block_count, blocks)`；块 `(block_id, params[(vreg u32, type_id u32)], inst_count, instructions, terminator)`；每条指令 `opcode u16 + 操作数 + debug_span_id u32`。`flags`/保留字节为 0，未知或保留 opcode 拒绝。操作码冻结：
    - `0x0001 Const(dst, const)`：const 标签 0 Nil、1 Bool、2 Int(i64 zigzag)、3 Float(f64)、4 Scalar(dtype u8 + fixed bits)、5 String(len+bytes)、6 Bytes(len+bytes)、7 Char(u32)、8 BuiltinFn(u32)、9 BuiltinModule(u32)、10 MissingArg；`0x0002 Copy(dst, src)`；`0x0003 Unary(dst, op u8 [0 Truthy,1 Not,2 Neg], src)`；`0x0004 BinarySpec(dst, lhs, op u8, rhs)`（op：0 IntChecked、1 IntCmp、2 IntBitwise、3 Float、4 Scalar(dtype u8)、5 Tensor、6 StringConcat、7 PolyFallback）。
    - `0x0005 ListLit(dst, count + VReg[])`；`0x0006 DictLit(dst, count + (key_sym u32, VReg)[])`；`0x0007 MakeTuple(dst, arity + VReg[])`；`0x0008 TupleProj(dst, tuple, index u32)`；`0x0009 MakeClosure(dst, fn_id, capture_count + (source_kind u8, slot u32)[])`；`0x000A MakeDynTrait(dst, src, trait_id, vtable_layout_id)`。
    - `0x000B LoadLocal(dst, slot)`、`0x000C BorrowLocal(dst, slot)`、`0x000D MoveLocal(dst, slot)`、`0x000E StoreLocal(slot, src)`、`0x000F DropLocal(slot)`、`0x0010 DropReg(vreg)`、`0x0011 FreshLocalCell(slot)`、`0x0012 IsMissingArg(dst, slot)`、`0x0013 LoadUpvalue(dst, slot)`、`0x0014 StoreUpvalue(slot, src)`、`0x0015 LoadGlobal(dst, slot)`、`0x0016 MoveGlobal(dst, slot)`、`0x0017 StoreGlobal(slot, src)`、`0x0018 ExportGlobal(slot)`、`0x0019 KeepAlive(vreg)`。
    - `0x001A NumericCast(dst, src, cast_plan_id u32)`；`0x001B Index(dst, base, index)`；`0x001C IndexAssign(dst, base, index, value)`；`0x001D FieldAssignSlot(dst, base, field_slot u32, value)`；`0x001E ProjectFieldSlot(dst, receiver, field_slot u32, type_id u32)`；`0x0020 TensorSlice(dst, target, axis_count + (axis u32, start i64, len i64)[])`。
    - `0x0021 CallStatic(dst, callee [tag u8: 0 Builtin(u32), 1 Fn(u32), 2 Export{module u32, slot u16}, 3 Value(VReg)], arg_count + VReg[], named_count + (name_sym u32, VReg)[])`；`0x0022 CallBuiltinMethod(dst, receiver, method_id u32, arg_count + VReg[], named_count + (name_sym u32, VReg)[])`；`0x0023 CallDynTrait(dst, receiver, vtable_id u32, slot u16, arg_count + VReg[])`；`0x0024 CallGeneric(dst, callee, const_count + (name_sym u32, i64)[], const_arg_reg_count + (name_sym u32, VReg)[], args)`（仅 M2 过渡编码；M3 单态化后编码器不再发出、verifier 拒绝）；`0x0025 GetConstGeneric(dst, src, name_sym)`（同上）；`0x0026 CallBuiltinModule(dst, module_id u32, method_sym u32, args)`。
    - `0x0028 MatchPattern(dst_ok, val, pattern)`（pattern 标签：0 Wildcard、1 Bind(Local/Global/Discard)、2 Nil、3 Bool、4 Int、5 Float、6 Scalar、7 Char、8 String、9 Bytes、10 Tuple、11 List、12 Struct(slot 表)、13 Enum(tag u16, payload)、14 Or、15 As；`Dyn` 目标已删除）；`0x0029 Handle(dst, effect_label u32, body_fn u32, handler_fn u32)`；`0x002A Spawn(dst, callee, args)`；`0x002B Select(dst, arm_count + (cond VReg, value)[])`；`0x002C NoGrad(dst, body_fn)`；`0x002D TryProbe(dst, expr_fn)`；`0x002E TryUnwrap(dst, src)`；`0x002F Assert(cond, message_sym)`；`0x0030 EvalEinsum(dst, plan_id u32, arg_count + VReg[])`；`0x0031 ExecStaticDag(dst, blueprint_id u32, arg_count + VReg[])`；`0x0032 DebugSpan(span_id u32)`（仅调试标记，无运行语义）；`0x0033 DeferLandingPad(error_bb u32, cleanup_fn u32)`（M2b defer 展开的 landing-pad 入口标记，取代运行期 `CallFrame::DeferDrain`）。
    - 终止符：`0x0100 Jump(target BlockId, args)`、`0x0101 Branch(cond, then_bb, then_args, else_bb, else_args)`、`0x0102 Return(Option<VReg>)`、`0x0103 Perform(effect_label u32, args, resume_bb)`、`0x0104 TailCall(callee, args)`、`0x0105 Halt(Option<VReg>)`、`0x0106 Unreachable`。
    - 永久删除且不分配 opcode：`LoadDyn`/`DefineDyn`/`AssignDyn`/`ExportDyn`/`DynGlobal`/`PatternTarget::Dyn`、7 条 `Register*`（`RegisterTypeAlias`/`RegisterEnum`/`RegisterStruct`/`RegisterTrait`/`RegisterImpl`/`RegisterTask`/`RegisterKernel`）、`Import{path}`、`Pipe`、`EvalAssert`、`Aggregate`、动态 `MethodCall`、字符串伪转换方法 `"__checked_numeric_cast"`/`"__total_numeric_cast"`、旧动态 `Binary`；旧 `Call`/`ModuleCall`/`FieldAssign`/`ProjectField`/`PushDefer` 不保留旧 opcode，分别由 `CallStatic`/`CallBuiltinMethod`/`CallDynTrait`/`CallBuiltinModule`/`FieldAssignSlot`/`ProjectFieldSlot`/`DeferLandingPad` 取代。保留不得出现区间：`0x0000`、`0x001F`、`0x0027`、`0x0034..=0x00FF`、`0x0107..=0xFFFF`。
  - 调试段（Section 4 `DebugSpanTable`）：`file_count` + `(file_id, path_len, path UTF-8)`；`span_count` + 按 `span_id` 升序 `(span_id, file_id, start_line, start_col, end_line, end_col)`；仅诊断用途；指令 `debug_span_id` 为 0 或有效 `span_id`。
  - ABI 描述符（Section 6 `ModuleImageAbiDescriptor`）：`(magic u16 = 0x4D52, abi_version u32 = 9, image_layout_version u16 = 1, TargetAbiKey, entry_module_id: u32, table_count u8, tables[(tag u32, offset u32, len u32, align u32)], total_size u64, checksum u64)`；backend 按该描述符生成只读 `ModuleImage`，`rt_exec` 的 `mora_rt_program_load` 按 §3.1 装载合同校验并安装只读表（`ModuleImage` 64 字节头与段目录布局见 §3.1）。
- **API 与 CLI 终态**：`encode_package`/`decode_package`/`verify_program`/`CompiledProgram`/`execute_program`/`run_main_task` 与 `MORA_OPT`/`MORA_DISABLE_NATIVE_JIT`/`MORA_ALLOW_GPU_EMULATION`/`--allow-cpu-emulation`/`emulated` 的单一终态、迁移路径与 breaking 表见 §8；`std/nn/serving.mora` 迁出固定 M7。不静默保留字节码解释执行双轨。

## 5. 运行时与工作区契约

- **Runtime 6 子层 DAG**：`rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec` + `rt_abi` 薄边界；同层依赖允许，未列/反向边 fail closed；`rt_compute` 内 `compute_dag/ir` 与 `autograd/tape` 为叶子；`rt_data` 含 `Value`（封闭 `Value::Resource(ResourceKind, Arc<dyn RuntimeResource>)` + `Value::Tuple` + 动态边界）、`RegSlot`/`BorrowArg`、`DeviceVramBuffer` trait、`TapeNodeId`、`fbip`、`value_ops`；`rt_exec` 含永久 `CoreRuntime`/`ExecSession`/`ModuleInstanceTable`/`FiberDriver`/`StateMachineFrame`/`HandleBarrierState`/`CapturedContinuation`/`NoGradGuard` 等；`CombinatorFrame`/`CallFrame::DeferDrain` 由 M2/M3 MIR 去糖与 landing-pad 淘汰，不进入永久 `rt_exec`。
- **`tensor.rs` 三刀破环**：`DeviceVramBuffer` trait 与 `TapeNodeId` 下沉 `rt_data`；可微算子包装与随机初始化（改收 `&mut RandomState`）上移 `rt_compute`；切断 19 条双向模块环（11+ `value ↔ subsystem` 及 `vm/builtins`、`compute_dag/gpu|native_jit`、`autograd/autograd_higher_order`、`builtins/fs`、`core/random`）。
- **`rt_abi` 与 `mora_rt_stub`**：`extern "C" fn mora_rt_*` 稳定入口（Perceus/FBIP alloc/retain/release/reuse、状态机帧/续延、调度 yield/await/spawn、OS/IO/TLS/FS、张量/DAG/GPU、结构化错误与 `MoraStackTrace` 展开钩子）；ABI 版本/symbol 校验；`mora run` W^X 与 `mora build` 静态绑定完全对称共用；`mora-rt` 可独立产出不含前端/LSP/解释器/omega/source.rs 的 `staticlib`/stub。
- **`ModuleImage` 装载与 `rt_abi` 契约**：`mora_rt_program_load` 的精确签名、`ModuleImage` 二进制头/段目录布局、校验顺序、错误码与只读一次性装载语义由 §3.1 冻结（`pub extern "C" fn mora_rt_program_load(image: *const u8, len: usize, abi_version: u32, out_handle: *mut *const LoadedProgram) -> i32;`，成功 0、错误 -1..-7）；由 `rt_exec` 实现并安装只读元数据表与索引；生成代码只按注册表/描述符访问，不解析字符串、不链接 `mir` 类型。ABI 版本/目标不匹配 fail closed。
- **M6c Linker Contract**：完整冻结条款见本节下方 `M6c Linker Contract（M0 冻结；改表须 ADR amend）` 条目；该条目为唯一规范正本（含逐目标库/符号白名单、入口/CRT、TLS、reloc、unwind、macOS 签名、stub 分发与 Tier 规则）。
- **生产零容忍**：GPU 缺驱动或不支持 dtype/device 默认直接报错（仅显式 `emulated` 设备或 `--allow-cpu-emulation`/`MORA_ALLOW_GPU_EMULATION=1` 才仿真并告警）；`LoadDyn`/符号缺失、`checked_index`、launch 标量、GPU 全局 `buf<T>` 边界均 fail closed；无静默 CPU 仿真/降精度/截断。
- **协作式并发/I/O**：runtime 核心非顶层 `scheduler.block_on == 0`；`exec`/`sleep`/`file`/`run_fs`/`tls` 等 effectful builtin 全走 `CallAction::AwaitFuture`/`VmYield::AwaitFuture`；修复 `sleep` 被 `eval_pure_builtin` 抢先同步；阻塞任务走有界线程池；`epoll` 完整 `ADD/MOD/DEL` 状态机与 fd 级兴趣表；scheduler/poller/profiler 去进程级 `OnceLock`；`mora test --jobs` 注入独立实例；长算子接入 `TaskContext` 取消检查点。
- **规模与守卫**：`src/runtime/**` 与全核心/`backend`/`crates/**` 每文件有效行 ≤2000；删除扁平 `RUNTIME_BASELINE`；`core_architecture_guard` 扩展扫描 workspace、13 逻辑层、Runtime 6 子层、ABI 边界与 `target_file` 真实读取/`test_support` 隔离。
- **M6c Linker Contract（M0 冻结；改表须 ADR amend）**：
  - **允许系统动态库/import 白名单与最低版本**：
    - Tier 1 `windows-x86_64`（PE32+）：仅 `kernel32.dll`、`ucrtbase.dll`、`ws2_32.dll`、`bcrypt.dll`，最低 Windows 10 1809（`10.0.17763`）；冻结符号白名单如下，任何表外符号/库/序号导入 fail closed；GPU 驱动仅允许运行期动态查找 `nvcuda.dll`、`vulkan-1.dll`。
      - `kernel32.dll`：`GetProcessHeap`、`HeapAlloc`、`HeapFree`、`HeapReAlloc`、`VirtualAlloc`、`VirtualFree`、`VirtualProtect`、`GetCurrentProcess`、`GetCurrentProcessId`、`GetCurrentThread`、`GetCurrentThreadId`、`ExitProcess`、`ExitThread`、`CreateThread`、`TerminateProcess`、`GetLastError`、`SetLastError`、`TlsAlloc`、`TlsFree`、`TlsGetValue`、`TlsSetValue`、`Sleep`、`SwitchToThread`、`WaitForSingleObject`、`WaitForSingleObjectEx`、`WaitForMultipleObjects`、`CreateEventW`、`SetEvent`、`ResetEvent`、`CreateSemaphoreW`、`ReleaseSemaphore`、`InitializeCriticalSection`、`EnterCriticalSection`、`LeaveCriticalSection`、`DeleteCriticalSection`、`InitializeSRWLock`、`AcquireSRWLockExclusive`、`ReleaseSRWLockExclusive`、`AcquireSRWLockShared`、`ReleaseSRWLockShared`、`InitializeConditionVariable`、`WakeConditionVariable`、`WakeAllConditionVariable`、`SleepConditionVariableSRW`、`QueryPerformanceCounter`、`QueryPerformanceFrequency`、`GetTickCount64`、`GetSystemTimePreciseAsFileTime`、`GetSystemTimeAsFileTime`、`GetSystemInfo`、`GetStdHandle`、`ReadFile`、`WriteFile`、`FlushFileBuffers`、`CreateFileW`、`CloseHandle`、`GetFileSizeEx`、`SetFilePointerEx`、`GetFileType`、`GetFileInformationByHandleEx`、`SetFileInformationByHandle`、`SetEndOfFile`、`CreateDirectoryW`、`RemoveDirectoryW`、`DeleteFileW`、`MoveFileExW`、`FindFirstFileW`、`FindNextFileW`、`FindClose`、`GetFullPathNameW`、`GetCurrentDirectoryW`、`SetCurrentDirectoryW`、`GetEnvironmentStringsW`、`GetEnvironmentVariableW`、`SetEnvironmentVariableW`、`GetCommandLineW`、`GetModuleFileNameW`、`GetModuleHandleW`、`GetStartupInfoW`、`GetACP`、`GetOEMCP`、`GetCPInfo`、`MultiByteToWideChar`、`WideCharToMultiByte`、`ReadConsoleW`、`WriteConsoleW`、`GetConsoleMode`、`SetConsoleCtrlHandler`、`CreatePipe`、`PeekNamedPipe`、`SetHandleInformation`、`DuplicateHandle`、`CreateFileMappingW`、`MapViewOfFile`、`UnmapViewOfFile`、`GetExitCodeProcess`、`GetExitCodeThread`、`ResumeThread`、`SuspendThread`、`GetFileTime`、`SetFileTime`、`LoadLibraryW`、`GetProcAddress`、`FreeLibrary`、`RtlCaptureContext`、`RtlLookupFunctionEntry`、`RtlVirtualUnwind`、`SetUnhandledExceptionFilter`、`UnhandledExceptionFilter`、`AddVectoredExceptionHandler`、`RemoveVectoredExceptionHandler`、`IsDebuggerPresent`、`DecodePointer`、`EncodePointer`、`InitializeSListHead`、`InterlockedFlushSList`、`InterlockedPopEntrySList`、`InterlockedPushEntrySList`、`QueryDepthSList`。
      - `ucrtbase.dll`：`memcpy`、`memmove`、`memset`、`memcmp`、`strlen`、`strcmp`、`strncmp`、`snprintf`、`vsnprintf`、`malloc`、`calloc`、`realloc`、`free`、`qsort`、`pow`、`sqrt`、`sin`、`cos`、`tan`、`exp`、`log`、`fabs`、`floor`、`ceil`、`fmod`、`strtod`、`strtoll`。
      - `ws2_32.dll`：`WSAStartup`、`WSACleanup`、`WSAGetLastError`、`WSASocketW`、`closesocket`、`bind`、`listen`、`accept`、`connect`、`send`、`recv`、`shutdown`、`getsockopt`、`setsockopt`、`getaddrinfo`、`freeaddrinfo`、`ntohs`、`htons`、`ntohl`、`htonl`、`inet_pton`、`inet_ntop`、`select`、`WSAIoctl`、`WSAPoll`。
      - `bcrypt.dll`：`BCryptGenRandom`、`BCryptOpenAlgorithmProvider`、`BCryptCloseAlgorithmProvider`、`BCryptCreateHash`、`BCryptHashData`、`BCryptFinishHash`、`BCryptDestroyHash`、`BCryptGenerateSymmetricKey`、`BCryptDestroyKey`、`BCryptEncrypt`、`BCryptDecrypt`、`BCryptSetProperty`、`BCryptGetProperty`、`BCryptImportKeyPair`、`BCryptVerifySignature`、`BCryptSignHash`、`BCryptFreeBuffer`。
    - Tier 2 `linux-x86_64`（ELF64）：仅 `libc.so.6`、`libm.so.6`（glibc ≥ 2.31），解释器固定 `/lib64/ld-linux-x86-64.so.2`；冻结符号白名单如下，表外符号/库 fail closed；GPU 驱动仅允许 `dlopen` 白名单 `libcuda.so.1`、`libvulkan.so.1`。
      - `libc.so.6`：`malloc`、`calloc`、`realloc`、`free`、`memcpy`、`memmove`、`memset`、`memcmp`、`strlen`、`strcmp`、`strncmp`、`snprintf`、`vsnprintf`、`strtol`、`strtoll`、`strtod`、`qsort`、`getenv`、`setenv`、`unsetenv`、`open`、`read`、`write`、`close`、`lseek`、`fstat`、`stat`、`mkdir`、`rmdir`、`unlink`、`rename`、`opendir`、`readdir`、`closedir`、`getcwd`、`chdir`、`realpath`、`_exit`、`abort`、`pthread_create`、`pthread_join`、`pthread_detach`、`pthread_mutex_init`、`pthread_mutex_lock`、`pthread_mutex_unlock`、`pthread_mutex_destroy`、`pthread_cond_init`、`pthread_cond_wait`、`pthread_cond_signal`、`pthread_cond_broadcast`、`pthread_cond_destroy`、`pthread_key_create`、`pthread_key_delete`、`pthread_getspecific`、`pthread_setspecific`、`clock_gettime`、`nanosleep`、`epoll_create1`、`epoll_ctl`、`epoll_wait`、`eventfd`、`socket`、`bind`、`listen`、`accept4`、`connect`、`send`、`recv`、`shutdown`、`setsockopt`、`getsockopt`、`getaddrinfo`、`freeaddrinfo`、`gai_strerror`、`poll`、`pipe2`、`fcntl`、`dup2`、`sigaction`、`__errno_location`、`mmap`、`munmap`、`mprotect`、`madvise`、`sched_yield`、`sysconf`、`getrandom`、`dlopen`、`dlsym`、`dlclose`、`dlerror`、`getauxval`。
      - `libm.so.6`：`pow`、`sqrt`、`sin`、`cos`、`tan`、`asin`、`acos`、`atan`、`atan2`、`exp`、`log`、`exp2`、`log2`、`fabs`、`floor`、`ceil`、`round`、`fmod`、`fma`、`hypot`、`sinh`、`cosh`、`tanh`、`erf`、`lgamma`、`tgamma`。
    - Tier 3 `linux-aarch64`（ELF64）：仅 `libc.so.6`、`libm.so.6`（glibc ≥ 2.31），解释器固定 `/lib/ld-linux-aarch64.so.1`；符号白名单与 Tier 2 完全相同；GPU 动态白名单同 Tier 2。
    - Tier 3 `macos-aarch64`（Mach-O 64）：仅 `libSystem.B.dylib`（最低 macOS 11.0 Big Sur），`LC_LOAD_DYLINKER = /usr/lib/dyld`；冻结符号白名单 = Tier 2 的 libc/libm 符号集合 + `mach_absolute_time`、`mach_timebase_info`、`pthread_threadid_np`、`sysctl`、`kqueue`、`kevent`、`objc_getClass`、`sel_registerName`、`objc_msgSend`，表外符号/库 fail closed；Metal 驱动不作为链接期导入，只允许运行期从 `/System/Library/Frameworks/Metal.framework/Metal` 动态装载。
  - **入口/CRT（stub 提供，不依赖系统 C 启动文件）**：Windows `mainCRTStartup` 经 PE 可选头 `AddressOfEntryPoint` 指向 stub；Linux ELF64 `_start`（x86-64 与 aarch64）解析栈上 `argc/argv/envp/auxv`；macOS `_main` 经 `LC_MAIN` 指向 stub。所有入口统一切换栈后调用 `mora_program_entry`，由 stub 完成 OS/堆/TLS/scheduler 初始化后调用 `mora_rt_program_load`，再进入原生代码；不要求 `main`、CRT `crt1.o`/`MSVCRT` 启动序列。
  - **TLS 模型**：Windows `windows-x86_64` 用静态 `.tls` + `IMAGE_TLS_DIRECTORY64` 回调在进入 scheduler 前初始化，动态槽用 stub 管理的 `TlsAlloc`/`TlsGetValue`/`TlsSetValue`；Linux x86-64/aarch64 用 initial-exec `PT_TLS`（由动态加载器在 `_start` 前布置，禁止依赖运行期 `dlopen` TLS）；macOS aarch64 用 TLV（`__thread_vars`/`__thread_data`/`__thread_bss` + 绑定自 libSystem 的 `tlv_get_addr`），由 stub 在 scheduler 前初始化。
  - **支持的 relocation（含 ASLR/base reloc）**：Windows x64 支持的 COFF 重定位：`IMAGE_REL_AMD64_ABSOLUTE`、`ADDR64`、`ADDR32`、`ADDR32NB`、`SECREL`、`SECTION`、`REL32`、`REL32_1..REL32_5`；PE 支持 ASLR（`DYNAMIC_BASE` + `.reloc` 的 `IMAGE_REL_BASED_DIR64`/`ABSOLUTE`）。Linux ELF64 x86-64（PIE `ET_DYN`，基址 0 + ASLR）：`R_X86_64_NONE`、`64`、`PC32`、`PLT32`、`GOTPCREL`、`GOTPCRELX`、`REX_GOTPCRELX`、`32`、`32S`、`16`、`PC16`、`8`、`PC8`、`COPY`、`GLOB_DAT`、`JUMP_SLOT`、`RELATIVE`。Linux ELF64 aarch64（PIE + ASLR）：`R_AARCH64_NONE`、`ABS64`、`ABS32`、`PREL32`、`ADR_PREL_PG_HI21`、`ADD_ABS_LO12_NC`、`LDST64_ABS_LO12_NC`、`JUMP26`、`CALL26`、`RELATIVE`、`GLOB_DAT`、`JUMP_SLOT`。macOS aarch64（PIE `MH_PIE`）：`ARM64_RELOC_UNSIGNED`、`BRANCH26`、`PAGE21`、`PAGEOFF12`、`GOT_LOAD_PAGE21`、`GOT_LOAD_PAGEOFF12` + chained fixups（`LC_DYLD_CHAINED_FIXUPS`，指针格式 `DYLD_CHAINED_PTR_64_OFFSET`，imports 仅绑定 libSystem 白名单）。
  - **展开表与栈回溯**：Windows x64 每个函数生成 `.pdata` `RUNTIME_FUNCTION` + `UNWIND_INFO`；Linux x86-64/aarch64 生成 SysV `.eh_frame` CFI（及 `.eh_frame_hdr`）；macOS aarch64 生成 `__TEXT,__unwind_info` compact unwind，landing-pad 使用 LSDA（无 C++ 异常、无跨 `rt_abi` Rust panic 展开）。四种目标均由 `StackMap` + `DebugLineTable` 驱动 Mora 栈回溯 `MoraStackTrace`，并提供 `mora_rt_unwind_*` 钩子；未知/缺失展开条目 fail closed。
  - **macOS 签名与导出**：aarch64 Mach-O 由纯 Rust 生成 ad-hoc `LC_CODE_SIGNATURE` superblob（CodeDirectory，SHA-256，4 KiB 页哈希，`CS_ADHOC`，16 字节对齐；无外部 `codesign`）；导出用 `LC_DYLD_EXPORTS_TRIE`，不依赖系统 `ld64`。
  - **stub 构建/内嵌/分发与匹配**：`crates/mora-rt` 按 `TargetAbiKey` 构建 `mora_rt_stub`（对象/静态库）；宿主目标 stub 经生成代码内嵌进 `mora` 可执行文件，交叉目标 stub 连同 SHA-256 清单放在 `lib/mora/stubs/<target-abi-key>/mora_rt_stub.bin` 随发行包配套分发；链接前校验 target triple/ABI 版本/指针宽度/字节序/最低 OS/指针对齐与导出符号表哈希，缺失/未知/不匹配 fail closed（不得静默回落系统链接器或字节码拼接）；用户侧 0 外部 C 工具链依赖。开发期系统链接器（`link.exe`、`lld`、`cc`、`ld64`）仅在测试环境变量 `MORA_LINKER_ORACLE=system` 下作对拍 oracle，绝不进入发布路径。
  - **平台分级与判定**：Tier 1 = `windows-x86_64`（本机可实跑）；Tier 2 = `linux-x86_64`；Tier 3 = `linux-aarch64` / `macos-aarch64`。Tier 2/3 缺少对应 runner 时必须标 `blocked-on-runner`；可在 Windows 做格式静态校验，但不得宣称运行期/对拍绿灯，也不得宣称全格式绿灯。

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

## 8. 公开 API、CLI 与数据表示破坏性变更（Accepted 时同步记录，M0-3 冻结终态）

| 项目 | 终态决定（单一结论） | 迁移路径 / 落地时点 |
|---|---|---|
| `mora run` / `mora test` / `mora profile` / `mora bench` | 默认 `OptLevel::Basic`；`--opt=0/1/2` 覆写（0=无优化、1=Basic、2=Aggressive）；优先级 `--opt` > `MORA_OPT` > 命令默认；M7 后统一走原生 W^X 内存页，不再走字节码 VM | M3-4 接默认优化级；M6 接 W^X 执行；M7 移除 VM 路径；同步 `README`/`mora-spec`/`CHANGELOG` |
| `mora build -o` | 默认 `OptLevel::Aggressive`；产出真原生 PE/ELF/Mach-O 可执行文件（自研绑定 + `mora_rt_stub`），0 `MORABC02TAIL`、0 前端/LSP/VM 符号、不依赖系统 C 工具链；`--opt=0/1/2` 覆写 | M6 实现原生绑定；M7 默认产物切换为原生并删除旧字节码拼接；旧产物须重建；同步 `mora-spec`/`CHANGELOG` |
| `mora build --emit-bc` / `.morac` / `mora a.morac` | `--emit-bc` 保留，但只输出 v9 **非可执行** `.morac` 模块缓存（`MORABC02` v9 `ModulePackage`），不再生成可执行字节码；`.morac` 仅作 v9 模块 IR/元数据确定性缓存；`--bytecode` 别名与 `mora a.morac` 直接执行在 M7 移除：M7 后 `mora a.morac` 以退出码 2 拒绝并输出稳定文本 `MORABC02 v9 module cache is not directly executable; compile the source with mora run/build` | M2a 切 v9 codec，M2–M6 过渡 VM oracle 可读 v9 缓存维持对拍；M7 移除直接执行与 `--bytecode` 别名；M2a/M7 同步 `mora-spec.md`/`README.md`/`CHANGELOG.md`；不保留静默双轨 |
| `encode_package` / `decode_package` / `ModulePackage` / `CodecError` | 终态签名（`src/mir/control/codec/mod.rs`，`src/pipeline.rs` re-export）：`pub(crate) fn encode_package(pkg: &ModulePackage) -> Result<Vec<u8>, CodecError>;` 与 `pub(crate) fn decode_package(data: &[u8]) -> Result<ModulePackage, CodecError>;`；`pub struct ModulePackage { pub target_abi_key: TargetAbiKey, pub entry: ModuleId, pub modules: BTreeMap<ModuleId, ModuleIr> }`；`pub enum CodecError { Serialization(String), Verify(VerifyError), UnsupportedVersion { found: u16, expected: u16 } }`；v6/v7/v8 读取版本字段后、载荷解码前返回 `UnsupportedVersion` | M2a 移除 v8 编解码并切 v9（旧 `CompiledPackage`/`ControlProgram` 编解码删除）；`tests/bytecode_v7.rs` 改名 `tests/bytecode_v9.rs` 并改断言 v9 往返/拒 v6-v8；M4 同步守卫 `BYTECODE_VERSION = 9` |
| `verify_program` / `verify_module_ir` / `VerifyError` | 终态签名：`pub fn verify_program(program: &LinkedPackage) -> Result<(), VerifyError>;` 与 `pub fn verify_module_ir(module: &ModuleIr) -> Result<(), VerifyError>;`；验证 CFG/SSA、`MirType`/Layout/Target、`CallingConv`/EffectRow/调用图、元数据/跨模块导出、Perceus、DebugSpan；每次 pass/encode/decode 后调用；`VerifyError` 显示前缀固定 `verify error: `，诊断类别 `verify`（不再误标 `parse`），CLI 退出码 2 | M2 引入 `ModuleIr`/`LinkedPackage` 验证；旧 `ControlProgram` 校验改名 `verify_control_program` 仅作 oracle；M7 删除旧校验并同步 `LOCKED_SIGNATURES`；测试更新类别/前缀断言 |
| `CompiledProgram` / `backend::compile_program` | 终态 `pub struct CompiledProgram { pub program: LinkedPackage, pub debug_spans: DebugSpanTable, pub target_abi: TargetAbiKey }`（`src/pipeline.rs`，无 `typed_hir`/`control`/`modules` 路径字符串表）；`app` 只经 `pipeline` 取得该只读产物并传引用给 `src/backend/api.rs` 的 `pub fn compile_program(program: &CompiledProgram, options: &BackendOptions) -> Result<BackendArtifact, BackendError>;`（`BackendOptions { pub mode: BackendOutputMode, pub opt: OptLevel }`，`BackendOutputMode::{WxMemory, NativeExecutable}`，`BackendArtifact` 提供代码/入口、`DebugLineTable`、`StackMapTable`）；`app` 对 `crate::mir` 路径引用为 0 | M2 `CompiledProgram` 改携带 `LinkedPackage`；M2–M6 `interp` oracle 通过适配层读取；M4-6 接 app→backend 并切换守卫；M7 删除 `typed_hir`/`control`/`module_map`/`precompiled_modules` 旧入口 |
| `execute_program` / `run_main_task` | 过渡期签名冻结至 M7：`pub fn execute_program(prog: Arc<ControlProgram>, core: &mut CoreRuntime) -> MoraResult<(Value, ModuleGlobals)>;` 与 `pub fn run_main_task(prog: Arc<ControlProgram>, globals: ModuleGlobals, core: &mut CoreRuntime) -> MoraResult<Value>;`；仅作 IR-following VM oracle，不新增语言特性/微优化/重载；终态由原生后端取代，M7 两个函数彻底删除，禁止第二执行循环/回退开关 | 后端无关测试门面在 M4/M5 建立并分批迁移固定 grep 判据覆盖测试（数量以 M0 基线实测为准，不写死）；M7 同步 `LEGACY_SYMBOLS`/`LOCKED_SIGNATURES` 为 0 残留 |
| `MORA_OPT` / `--opt=N` | `--opt=0/1/2` 显式覆写；`MORA_OPT` 仅在无 `--opt` 时生效，只接受 `0`/`1`/`2`（0->None、1->Basic、2->Aggressive），非法值报配置错误退出 2；命令默认取代 `OptLevel::default()` 读取环境变量的隐式回退 | M3-4 将默认值从库默认迁到 CLI per-command 显式解析并更新测试；`mora --check` 固定 `OptLevel::None` |
| `MORA_DISABLE_NATIVE_JIT` | 仅作动态 `rt_compute::tensor_jit` 微内核生成的显式调试关闭开关；接受 `1`/`true`（大小写不敏感）表示禁用，未设/`0`/`false` 表示启用，其他值启动配置错误退出 2；禁用时输出一次 stderr 告警并走文档化通用张量求值回退；不得关闭静态 W^X/原生 AOT 后端 | M5-4 拆出 `tensor_jit` 后按此接线并加测试；同步 `mora-spec`/`CHANGELOG` |
| `MORA_ALLOW_GPU_EMULATION` / `--allow-cpu-emulation` / `emulated` 设备 | 默认严格 fail-closed：请求 `cuda:N`/`vulkan:N`/`metal:N` 而无真卡/驱动/不支持 dtype/device 时直接报错，无静默回落；仅显式 `MORA_ALLOW_GPU_EMULATION=1`、`--allow-cpu-emulation` 或 `emulated` 设备选择 CPU 仿真并输出一次 stderr 告警（含设备与 `emulated` 标识）；其他环境变量值不启用仿真；旧 `MORA_FORCE_CPU_EMULATION` 删除 | M5-3/M5-5 实现 DeviceBackend v2 与四端边界检查并迁移测试；M5 删除旧环境变量并同步 `mora-spec`/`CHANGELOG` |
| `MoraError` / `CompilerError` | M4 拆分：纯边界 `MoraError`/`MoraResult`（`Runtime`/`Task`/`Channel`/`Cancelled`/`Timeout`/`Io`/`Serialization`/`Other`）定义于 `crates/mora-rt-common`；编译器面向变体/方法（`Parse`/`Typeck`/`TypeckDiagnostics`/`Spanned`/`with_span`/`span`/`diagnostics`/`from_type_error`/`from_type_errors`）迁至 `src/common/compiler_error.rs` 的 `CompilerError` | M4 迁移当前 61 个引用文件与测试；`src/error.rs` 仅 re-export 纯边界契约；更新白名单 `error` 行；详见 §3.1 |
| `common::json::JsonValue` | 拆为 `Int(i64)` / `Float(f64)`（D292）：LSP 协议整数字段用 `Int`，真正浮点字段用 `Float` 且序列化整 value 保留小数点（如 `6.0`）；非有限 Float 序列化为 `null` | M0-5 完成代码/测试/LSP/分类迁移；`tests/json_serializers_disagree.rs` 转 Contract 断言两序列化器一致；`d371_big_integers_preserve_precision_with_int_variant` 覆盖大整数精确往返 |
| `runtime` 公开模块路径 | `crates/mora-rt-common`/`mora-asm`/`mora-rt` workspace 拆分；`value`/`flow` 已折叠边界保持 | M2a 建最小 workspace 骨架；M4 完成物理拆分与 6 子层；直接迁移路径；不保留兼容 re-export；更新依赖白名单与守卫 |
| `tests/bytecode_v7.rs` | M2a 硬切 v9 时该 v8 线格式契约测试即失效 | M2a 改名为 `tests/bytecode_v9.rs` 并改写为 v9 往返/拒 v6-v8 契约；`tests/w4_mora_build_single_binary.rs` 在 M7 切原生格式并登记 |
| `std/nn/serving.mora` | 应用协议与 AI 核心库混合；固定于 M7 迁出至 `std/serve` 或组合层 | M7 迁移并更新 `std/manifest.json` 与测试；本 ADR 不再改动迁出时点 |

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
