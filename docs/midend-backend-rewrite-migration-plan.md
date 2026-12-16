# 中端与后端贴合项目定义的改造计划（v3.0 · 零依赖原生后端）

> **Status**: Descriptive（实施计划，非契约）
>
> **Decision**: [ADR-midend-backend-rewrite](decisions/midend-backend-rewrite.md)（Status: Accepted；2026-12-16 Owner 批准启动 M0）
>
> **Date**: 2026-12-16
>
> **锚定基线**: `3fe712064b3965f2d08cd5277130ca19cdd47aeb`（`v0.113.0`，`main` / `quahog`；Rust stable，edition 2024；0 外部 Cargo 依赖；仓库源码/测试/配置 0 改动；复核环境为 Windows，无 GPU/Linux/macOS runner）
>
> **形式化验证**: `formal/mora_midend/`（Lean 4；`lake build` 全绿、零 `sorry`；任务 ID、验收项与不变量由 `check_coverage.py` 与计划文本对齐）
>
> **性质**: 本计划是经 Owner 方向性意见 DF / GH / GN / GC 四路只读审计交叉复核后整理成的单一文本计划；Owner 已于 2026-12-16 明确批准启动 M0 并将 ADR 转 Accepted（批准证据见 ADR 头部 Approval），Phase M0 进入实施。

---

## 0. 决策（Locked Decisions，Owner 2026-12-16 批准）

> **治理规则**：下表中的决策来自 Owner 给出的方向性意见；批准前为 Proposed，Owner 于 2026-12-16 批准启动 M0 并记录批准证据后随 ADR 转 Accepted。任何 Descriptive 文档不得替 Owner 作已确认声明。

| 编号 | 议题 | 结论 | 关键联动 |
|---|---|---|---|
| **LD-1** | 后端终态 | **统一零依赖原生机器码后端**：同一自研代码生成器输出至内存 W^X 页（`mora run`/`mora test`）与原生目标/可执行文件（`mora build`）；M6 三方对拍 100% 后于 M7 退役解释器 VM | 终态单一执行后端；过渡期 VM 仅作对拍 oracle；不解冻前端伪自举 |
| **LD-2** | 中端 IR 类型系统 | **独立物理布局级 `MirType`**（中立于前端求解器，无 `TypeVar`/约束；含字段布局描述、拆箱标量/定长元组、已解析 `ResolvedEffectRow`、静态张量 `DType/Shape/Device`） | 支撑寄存器拆箱、原生 ABI、静态张量构图与效应状态机分流 |
| **LD-3** | 跨模块产物形态 | 增量模块 `ModuleIr`（`MORABC02` v9 缓存）+ 链接期 `LinkedPackage` / ThinLTO 跨模块单态化与内联 | 开发期保持 O(改动模块) 增量；`mora build` 获得全程序优化上限 |
| **LD-4** | 默认优化与切版 | 按命令分层：`mora run`/`mora test` 默认 `OptLevel::Basic`，`mora build` 默认 `OptLevel::Aggressive`，保留 `--opt=0/1/2` 覆写；`MORABC02` 单次硬切 v9 并拒绝 v6/v7/v8 | 开箱优化收益与调试栈回溯兼顾；无兼容层 |
| **LD-5** | 生产零容忍 | 全链路默认严格 fail-closed：指定 `cuda:0`/`vulkan:0`/`metal:0` 无真卡或不支持 dtype/device 直接报错；仅显式 `emulated` 或 `--allow-cpu-emulation`/`MORA_ALLOW_GPU_EMULATION=1` 才仿真并告警；覆盖 `LoadDyn`/符号缺失、`checked_index`、GPU 全局 `buf<T>` 边界、launch 标量截断与数值转换 | 杜绝静默性能雪崩、静默精度截断与 GPU UB |
| **LD-6** | Runtime 解耦与守卫 | **6 层无环 Runtime DAG** + 封闭 `Value::Resource` + `tensor.rs` 三刀破环 + 统一 ≤2000 有效行，彻底废除 `RUNTIME_BASELINE`；热路径静态类型拆箱，`Value` 退守 `any`/动态容器/FFI 边界 | 消除 19 条双向模块环与 12 个超限文件；产出永久 `rt_exec`/`rt_abi` 供原生机器码调用 |
| **LD-7** | AI-Native 计算图与精度 | 编译期一等静态张量区域（`TensorDagBlueprint` 自动融合 + 编译期符号 AD）+ 运行期 `trace_dag` 共享唯一算子/AD/融合/显存规划内核；`DeviceBackend` v2 原生低位宽 `TypedHostSlice`（f32 累加 + RNE 量化，消除 `Vec<f64>` 中转）；真实逐节点/融合核计时 | 静态证明兑现为自动融合与跨设备数值一致 |
| **LD-8** | 遗产与 Known-defect 清零 | `D292` 拆 `common::json::JsonValue::{Int(i64), Float(f64)}`；`p13_exec_saturation` 随 M1b 非顶层 `block_on` 清零转 Regression 关闭；经 `mora-spec.md` 核定后把 `EvalAssert`/`Aggregate` 下沉 `std/testing` 并清退 `Value::{Cons,Compose,Partial,Curry}`/`MergeStrategy` | 全仓 Known-defect 归零；callable ABI 极简正交 |

---

## 1. 继承契约与规范修订

### 1.1 继承不变

- 前端公开锁死签名：`parse_hir`、`elaborate`、`elaborate_for_lsp`、`lower_typed`、`compile_source`、`check_source`；过渡期 `verify_program`/`encode_package`/`decode_package` 签名在 M0 ADR 给出终态定义并同步守卫。
- `mir/lower` 严禁 import `crate::typeck`；`runtime` 严禁 import `syntax`/`hir`/`typeck`/`mir::lower`（M4 后 `mora-rt` 更彻底：0 依赖 `mir` 与编译器模块）；核心 0 应用协议耦合；0 外部 Cargo 依赖；Rust stable edition 2024；宿主原语（OS/网络/TLS/进程/数值/张量/GPU）留 Rust。
- 严禁恢复树遍历解释器、`SourceCompiler`、`eval`、REPL、`Value::Code`、运行期宏；`ADR-freeze-pseudo-bootstrapping` 保持冻结（本轮不解冻前端自举）。

### 1.2 Normative 修订（Supersedes / Amends）

| 既有 Normative 条款 | 现状文本 | 本 ADR 修订 |
|---|---|---|
| `ADR-frontend-type-system-rewrite` §2.2 | “不实现原生机器码 AOT”；且“不重写 runtime VM 的堆帧执行内核、TaskScheduler、Reactor、TLS、GPU/设备后端” | **Supersedes**：统一零依赖原生机器码后端纳入本期；同时重写运行时结构（Runtime 6 子层 DAG、非阻塞 scheduler/reactor/TLS、DeviceBackend v2 与 GPU 设备栈）并退役解释器 VM：W^X 内存直跑服务 `mora run`/`mora test`，原生 PE/ELF/Mach-O 服务 `mora build`；M6 三方对拍后 M7 退役 VM |
| `AGENTS.md` §1.2 / `docs/README.md` §0 / `README.md` Project definition #1 | 所有程序最终降至 `ControlProgram` 后由堆帧状态机 VM 执行 | **Amends**：最终态 `ControlProgram/MirType → backend → rt_abi/mora-rt`；过渡期（M2–M6）`rt_interp` 为功能冻结 + IR 跟随 oracle，仅作对拍与全量测试维护；M7 删除并禁止第二执行循环 |
| `ADR-frontend-type-system-rewrite` §3.1 / `docs/core-kernel-contract.md` §4 | 12 逻辑层白名单；runtime 子层 DAG 未证明（§13.1 #12） | **Amends**：新增第 13 逻辑层 `backend`；确立 Runtime 6 子层无环 DAG 与 `rt_abi` 薄边界；关闭 §13.1 #12；新增 workspace crates 边界与完整 13 层白名单（ADR §3.2） |
| `ADR-frontend-type-system-rewrite` §10 / §13.1 #6 | `MORABC02` 为执行字节码 v8 | **Amends**：`MORABC02` 升 v9，定位为模块级 IR/元数据确定性缓存；解码前拒绝 v6/v7/v8；M7 后不再直接解释执行 `.morac` |
| `docs/core-kernel-contract.md` §1–§5、§7–§11（含 §5 单一事实源所有权表与 §9 验证命令）与 `tests/core_architecture_guard.rs` | 7 段管线末段 VM 执行；锁死签名含 `execute_program`/`run_main_task`；`REQUIRED_DOC_SECTIONS` 写死“## 2. 唯一执行管线（7 段 + owner）”；`LOCKED_SIGNATURES` 写死 `encode_package`/`decode_package`/`CompiledProgram` | **Amends**：M0 ADR 登记终态管线/入口签名；守卫支持 workspace 多 crate、13 逻辑层 + Runtime 6 子层；统一 ≤2000 有效行并退役 `RUNTIME_BASELINE`；更新 §5 owner 表与 §9 验证命令；M7 同步 `LOCKED_SIGNATURES`/`REQUIRED_DOC_SECTIONS` 与旧栈删除清单 |
| `docs/mora-spec.md` §19/CLI/部署/字节码 | `mora build` 字节码拼接单二进制、`mora a.morac`、`--emit-bc`、profile/bench 走 VM | M0 ADR breaking 表逐条列明；M7 同步 spec/README/CHANGELOG；不静默改变行为 |
| `ADR-freeze-pseudo-bootstrapping` | 解冻自举前提含原生 AOT 后端 | **保持冻结**：M6/M7 只客观满足技术前提，不解冻前端自举；仍不把 OS/数值/张量/编解码改写进 `.mora` |
| `ADR-runtime-value-shape` / `ADR-strong-typing-policy` | 值层/类型层形状双表示；数值策略 | 如统一形状/数值规则由新 ADR Amends；绝不引入 runtime→typeck；`any` 仍仅显式 |

---

## 2. 现状偏差（HEAD `3fe7120`）

- **中端**：`ControlProgram` 无类型、EffectRow/shape/device 不入 IR；已知方法/运算符仍发动态 `MethodCall(SymbolId)`；数值转换退化为 `"__checked_numeric_cast"/"__total_numeric_cast"` 字符串伪方法；`einsum` 退化为 `ListLit<Int>`；`compiled_kernels` 零消费并重复重降；`HirExprKind::Tuple` 拒降；`lower_place_update` 嵌套左值错误；`lower/state.rs` 1997 行触顶；7 条 `Register*` 在运行期修改字符串注册表；`LoadDyn` 未命中静默 `Nil`；`purity()` 把全部算术判 `Fallible`；无 `DebugSpanTable`；`VerifyError` 误标 parse。
- **运行时**：40 变体 `Value` 造成 19 条双向模块环与 12 个 >2000 行文件；VM 热循环深克隆指令与全栈扫描；`TypeMetadataRegistry` 8 张字符串 HashMap 与运行期泛型字符串解析；方法表三份漂移；`exec`/`sleep`/`file`/`run_fs`/`tls` 同池 `scheduler.block_on` 阻塞；`p13` 死锁；无界建线程；进程级 `OnceLock`；`epoll` 缺 MOD/清零不 DEL；`checked_index` 经 `f64` 丢精度；动态 fail-open 路径多处。
- **AI-native**：eager Tensor/AD 旁路绕开 `TensorComputeDag`；静态 witness/plan/einsum/fin/where 未落地；GPU 全局 `buf<T>` 无边界检查；CUDA 固定 `.target sm_50`；缺驱动静默回落 `EmulatedDeviceBackend`；`DeviceBackend` 强制 `&[f64]`；AD 多套；shape 三处；`compute_dag` 均分伪造计时；JIT 哈希键无结构校验/淘汰；`int()/float()` 饱和/丢精度；`std/nn/serving.mora` 混入应用协议；`std/{sync,io,os}.mora` 大量 `any`；`std/nn/layers.mora` 用 `DynTensor/unpack/assert`。
- **分层**：runtime 对 `mir::control` 有 11 处生产导入；`common::source.rs` 与 `TypeckResults`/编译器类型混装；`kernel_compiler` 拉入 `common::omega`；`builtins` 导入 `vm::RegSlot` 形成 `rt_builtins→rt_vm` 逆边；`native_jit.rs` 被 `compute_dag` 动态调用；大量测试直接调用 `execute_program`（数量以 M0 固定 grep 判据实测登记，不写死数字）。
- **迁移面固定判据**（M0 重测）：`git grep -l execute_program -- tests/`（HEAD `3fe7120` 实测 132 文件，其中全路径 `runtime::vm::execute_program` 101）、`run_main_task` 22、`ControlProgram` 38、`MORABC02` 24；`tests/w4_mora_build_single_binary.rs` 断言 `MORABC02TAIL`；`tests/bytecode_v7.rs` 为 v8 线格式契约测试（M2a 切为 `tests/bytecode_v9.rs`）。

---

## 3. 目标架构

```text
[Frontend — 已收口，锁死签名不变]
  SourceProvider + ModuleGraph → Red-Green CST → Owned HIR → 编译期卫生宏
    → typeck::core 双向核心 → TypedHirProgram + common::TypeckResults (17 结论表)

[Middle-End — 根 crate mora 的 src/mir/** + pipeline]
  1. 结论驱动物理类型降级：消费全部 TypeckResults，缺失 fail closed
     产出 ModuleIr (v9)：MirType/LayoutSpec + 只读 ModuleMetadata
       + 静态去虚化指令 + DebugSpanTable；defer 展开为 MIR landing-pad
  2. 增量缓存与跨模块链接：MORABC02 v9 + LinkedPackage
  3. 优化、单态化与效应状态机：Purity/Mem2Reg/GVN/LICM/DCE/Perceus/
     单态化/ThinLTO/effect_lower（NativeStack vs StateMachineFrame）
  4. 独立强不变量 verify_program（每次 pass/encode/decode 后验证）

[Unified Zero-Dependency Native Backend — src/backend/**，第 13 逻辑层]
  5. 机器无关后端：LIR → isel → regalloc（拆箱标量/结构体/元组）→ Perceus RC
     → 双寄存器错误返回 ABI → StackMap/DebugLineTable
  6. 架构编码器：x86-64 / aarch64；严格 W^X（RW→RX）直跑器
  7. 双输出：mora run/test/profile/bench → W^X 内存页；mora build → PE/ELF/Mach-O
     （自研对象/可执行绑定 + 预置精简 mora_rt stub，用户侧 0 外部 C 工具链）
     平台分级：Tier 1 x86-64 Windows；Tier 2 x86-64 Linux；Tier 3 aarch64 Linux/macOS
     Tier 2/3 无 runner 时标记 blocked-on-runner

[Runtime — crates/mora-rt 永久 6 子层 + rt_abi；根 crate 过渡 interp (M7 删除)]
  crates/mora-rt-common：纯共享叶子 + 纯数据类型 + 边界 MoraError（M2a 建，M4 扩展）
  crates/mora-asm：ISA 字节编码器 + W^X 叶子（M4 建；backend 与 tensor_jit 共用）
  crates/mora-rt：rt_data → rt_sys → rt_compute → rt_device → rt_builtins
                 → rt_exec → rt_abi
  根 crate：compiler / LSP / CLI / backend + 过渡 interp（功能冻结 + IR 跟随 oracle）
```

### 3.1 完整逻辑层白名单与两阶段守卫

永久 13 层：`app`、`common`、`error`、`syntax`、`hir`、`macro`、`typeck`、`mir`、`mir/lower`、`lsp`、`pipeline`、`backend`、`runtime`；另列共享 crate `mora-rt-common`、`mora-asm` 与过渡层 `interp`（M7 删除）。未列边、未知层、生产 `test_support` 边与环一律 fail closed。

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
| `runtime` | `crates/mora-rt/**`（6 子层 + `rt_abi`；M2a 最小装载骨架，M4 完整拆分） | `runtime` 子层白名单、`mora-rt-common`（含纯边界 `MoraError`/纯数据类型）、`mora-asm`；禁 root `common`/`mir`/frontend/backend |
| `mora-rt-common` | `crates/mora-rt-common/**`（M2a 建最小 crate，M4 扩展） | `mora-rt-common` |
| `mora-asm` | `crates/mora-asm/**` | `mora-asm`、`mora-rt-common` |
| `interp`（过渡，M7 删除） | 根 crate 过渡解释器文件（M4 起 `src/interp/**`） | `interp`、`common`、`error`、`mir`、`mora-rt-common`、`runtime`（经 `mora-rt` 公共 API） |

- **两阶段守卫**：M0 在 ADR 中冻结本表文本并产出守卫预演/负例清单，M0 仍按现行 12 层布局保持 `core_architecture_guard` 全绿；M4 切换路径/映射（`backend`、`runtime`→`crates/mora-rt/**`、`interp`→`src/interp/**`、共享 crate）并强制生效。
- **`app` 调用 `backend` 且无 `app → mir` 边**：`pipeline` 返回 `CompiledProgram`/只读程序产物；`app` 不直接引用 `crate::mir` 类型路径，程序产物由 `backend` 公开入口或 `common` 中立句柄传递，签名由 M0 ADR 定稿；守卫断言 `app` 对 `mir` 引用为 0。

### 3.2 数据归属、装载与错误边界

- **纯数据类型唯一定义在 `crates/mora-rt-common`**：`DType`、`DeviceType`、`ShapeType`/`DimExpr` 中立静态形状表示、已解析 `ResolvedEffectRow`/`EffectLabel`（无推理变量）、所需纯 ID newtype、`MirType`/`LayoutSpec`/`ModuleMetadata`/`ModuleImage` ABI 描述符。根 `src/common/**` 对应模块只 re-export，不得复制定义。根 `common` 保留并独占求解器/编译器侧：`Type`、`TypeArena`、`TypeVarId`/`TypeVar`、推理 `EffectRow` 与 row unify/泛化算法、`NominalRegistry`、`TypeckResults`、`Diagnostic`/`type_error`、`TypeHint`、`omega`/`kernel_bounds` 算法与 `common::source`。
- **workspace 与最小骨架时点**：M2a 先建立最小 0 外部依赖 workspace 骨架——`crates/mora-rt-common`（纯数据 + 最小共享叶子）与 `crates/mora-rt` 最小骨架（`rt_abi` 的 `mora_rt_program_load` + 最小 `rt_exec` 校验装载路径，`rlib+staticlib`），根 crate 改为 workspace member；M4 扩展 `crates/mora-rt-common` 其余共享叶子、新增 `crates/mora-asm`、完成 `crates/mora-rt` 6 子层拆分与最终物理布局，并把过渡解释器迁至 `src/interp/**`。
- **装载合同**：backend 将只读 `ModuleImage`（含 metadata/MirType 表/VTable/Impl/Kernel/Dag 描述符/调试段）嵌入产物只读段；程序入口把 `(image: *const u8, len: usize, abi_version: u32, out_handle: *mut *const LoadedProgram)` 交给 `rt_abi` 的 `mora_rt_program_load`（返回 `i32`，0 成功，错误码 `-1..-7`；精确合同见下条与 ADR §3.1）；**`rt_exec` 是唯一装载者**，一次性校验 magic/ABI 版本/校验和/段边界/对齐并安装只读表与索引；运行期不做字符串解析、不持有 `mir::ControlProgram`。
- **错误边界（MoraError 拆分）**：M2a–M3 期间 `src/error.rs` 维持现有编译器面向形态；**M4 执行拆分**：纯运行期/IO/任务/CLI 边界错误 `MoraError`/`MoraResult`（不含 `Diagnostic`/`TypeError`/`Span`）迁至 `crates/mora-rt-common`，`src/error.rs` 仅直接 re-export；编译器面向变体与方法（`TypeckDiagnostics`/`Spanned { span, source: Box<CompilerError> }`/`from_type_error` 等）迁至根 `common` 的 `CompilerError`（`src/common/compiler_error.rs`，边界 `MoraError` 不进入 `Spanned`）；迁移全部调用点并同步白名单（`error` 行在 M4 才切换到 `error`、`mora-rt-common`）。
- **装载合同（M0 冻结）**：`rt_exec` 是唯一装载者，`rt_abi` 仅薄入口；精确签名 `pub extern "C" fn mora_rt_program_load(image: *const u8, len: usize, abi_version: u32, out_handle: *mut *const LoadedProgram) -> i32;`，返回 0 或稳定负码 `-1 AlreadyLoaded / -2 BadMagic / -3 BadAbi / -4 BadChecksum / -5 BadLength / -6 Misaligned / -7 Bounds`；校验顺序固定为已装载状态→空参/零长→magic（`0x4D52` = `MR`）→ABI（入参、镜像头与 `TargetAbiKey`）→FNV-1a 校验和→声明长度→对齐→段目录边界；成功一次性安装只读表、写 `out_handle`，失败不改状态，第二次装载必返 `AlreadyLoaded`，无卸载/重装。`ModuleImage` 固定 64 字节头（`0..2 magic u16=0x4D52`、`2..4 image_format_version u16=1`、`4..8 abi_version u32=9`、`8..12 header_size u32=64`、`12..16 total_len u32`、`16..20 section_count u32`、`20..24 section_directory_offset u32=64`、`24..28 entry_module_id u32`、`28..32 reserved0 u32=0`、`32..48 TargetAbiKey`、`48..56 payload_checksum u64`、`56..64 reserved1 u64=0`）与 16 字节段目录布局冻结于 ADR §3.1。

---

## 4. 契约

### 4.1 MirType、元数据与 v9

- `MirType` 含语义类型、字段布局描述/`TargetLayout` 求值、拆箱标量/定长元组、已解析 `ResolvedEffectRow`、静态张量 `DType/Shape/Device`；`MirType::Fn` 显式 `CallingConv`；v9 缓存记录 target/ABI key 或失效规则。
- 只读 `ModuleMetadata`：`StructMeta`、`EnumMeta(EnumId, u16)`、`TraitMeta` + `VTableLayout`、`ImplTable`、`TypeAlias`、`KernelProgram`（含编译期边界证明）、`EinsumPlan`、`DagBlueprint` 槽位与调试段；删除全部 7 条 `Register*` 运行期注册指令。
- `LinkedPackage`：模块级 `ModuleIr` 按 `ModuleId` 共享只读程序体；`ExportSlot`/`CallExtern`/`LoadModuleExport`/`InitModule` 静态链接；模块初始化按 `ModuleId` 恰好一次，零 `control.clone()`。
- v9 指令与删除清单：新增/特化 `MakeTuple`/`TupleProj`、`NumericCast(CastPlan)`、`BinarySpec`、`CallStatic`/`CallBuiltinMethod`/`CallDynTrait`、`FieldAssignSlot`/静态 `ProjectField.slot`、`EvalEinsum(PlanId)`、`ExecStaticDag(BlueprintId)`、`DebugSpanTable`；删除 7 条 `Register*`、`LoadDyn`/`DefineDyn`/`AssignDyn`/`ExportDyn`/`DynGlobal`/`PatternTarget::Dyn`/`Import{path}`/`Pipe`/`EvalAssert`/`Aggregate`、字符串伪转换方法、`state.rs` 5 张影子表与运行期泛型字符串解析器。
- 去糖与组合帧清除：M2b 将 `List.{map,filter,reduce}`、`Struct` 缺省字段求值、`!=` 展开为普通 MIR CFG/直接调用；`NoGrad`/AD tape/水位线回调降为显式 MIR 守卫/状态机；`CombinatorFrame` 清零；**严禁 Mora 闭包经 `rt_abi` C 栈帧穿越 `handle`/`perform`**。
- `defer` 展开为 MIR normal/error 双路径 landing-pad，废除 `CallFrame::DeferDrain`；可失败函数采用固定双寄存器错误返回 ABI `(err_tag_or_ptr, payload)`；**严禁跨 `rt_abi` `extern "C"` 使用 Rust panic 栈展开**。
- `MORABC02` `BYTECODE_VERSION = 9`（codec 与守卫双常量一致）；v6/v7/v8 在载荷解码前以稳定错误拒绝；确定性 LEB128 + FNV-1a；`.morac` 仅 v9 模块 IR 缓存；`encode_package`/`decode_package`/`CompiledProgram` 等终态签名与 CLI 语义已由 M0-3 在 ADR §4.5/§8 冻结（含迁移或移除定义）。
- **完整 v9 schema（M0 冻结于 ADR §4.5）**：固定 64 字节头（`magic=MORABC02`、`version=9`、`flags=0`、`header_size=64`、`total_len`、`section_count`、16 字节 `TargetAbiKey`、`payload_checksum` FNV-1a 64、段目录偏移、`root_module_id`、保留 0）；段目录 6 个冻结 tag（`ModuleMetadata`/`MirTypeTable`/`FunctionBodies`/`DebugSpanTable`/`ModuleExports`/`ModuleImageAbiDescriptor`）；section 5 `ModuleExports` 用 `ModuleId`/`ExportSlot` 静态链接且无路径字符串解析；`MirTypeTable` 含布局/效应/CallingConv/静态张量；`ModuleMetadata` 含 `StructMeta`/`EnumMeta(EnumId,u16)`/`TraitMeta+VTableLayout`/`ImplTable`/`TypeAlias`/`KernelProgram`/`EinsumPlan`/`DagBlueprint`；`FunctionBodies` 冻结全部 v9 opcode/操作数/保留区间（新增 `MakeTuple`/`TupleProj`/`NumericCast`/`BinarySpec`/`CallStatic`/`CallBuiltinMethod`/`CallDynTrait`/`FieldAssignSlot`/`ProjectFieldSlot`/`EvalEinsum`/`ExecStaticDag`/`DebugSpan`/`DeferLandingPad`，删除旧动态/注册指令）；`DebugSpanTable` 与 `ModuleImageAbiDescriptor` 冻结；旧 `Call`/`ModuleCall`/`FieldAssign`/`ProjectField`/`PushDefer` 分别由 `CallStatic`/`CallBuiltinMethod`/`CallDynTrait`/`CallBuiltinModule`/`FieldAssignSlot`/`ProjectFieldSlot`/`DeferLandingPad` 取代且不保留旧 opcode。M2–M5 只实现/填充，改布局须 ADR amend。

### 4.2 效应状态机与调用约定

- `CallingConv::NativeStack`：仅当由 `MirType`/`EffectRow` 与调用图**证明**无 `Perform`、无多发续延、无 `AwaitFuture`/纤程挂起、无可被 `handle` 拦截的 ambient 效应（含 `random.*` 等），且所有可达被调目标（闭包、`dyn Trait`、函数值、`any`、高阶内建）均证明安全；否则一律 `CallingConv::StateMachineFrame`（可克隆堆帧，承载多发续延）。
- 纯函数紧循环协作式抢占/取消：`NativeStack` 必须在循环回边与递归序言插入低开销 `fuel/cancel` 安全点，保持 `p4_unboxed_vm_and_fibers` 的 `preemptions > 0` 与 `TaskContext` 取消语义（与多发续延帧克隆解耦）。
- `MirType::Fn` 显式 `CallingConv`；effect-subtyping 向上转型点（如 `pure` 函数传给期望 `E/async` 的高阶参数）生成零分配 ABI 适配 Thunk；禁止原生栈拷贝/栈指针重定位。
- `verify_program` 独立验证 CFG/SSA、`MirType`/Layout/Target、`CallingConv`/EffectRow/调用图完备、元数据/跨模块导出、Perceus、DebugSpan；每次 pass/encode/decode 后验证；不复用优化器唯一 liveness 结论作为真值。

### 4.3 泛型、单态化与优化

- 单态化实例键 `(ModuleId, FnId, Box<[MirType]>, Box<[i64]>)`；消去 `CallGeneric` 的 `const_arg_regs` 与 `GetConstGeneric`；多态递归深度硬上限，超限 fail-closed 结构化 `Diagnostic`；`MakeDynTrait` 为每个 `(ConcreteMirType, Trait)` 生成静态拆箱/装箱 VTable Shim。
- 精确 `Purity`：`IntChecked`/`Div`/`Mod` 保持 `Fallible`；Float/Cmp/Bitwise/只读投影/无副作用转换可 `Pure`；GVN/LICM 不误外提 trap；DCE 不删除可能 trap 的操作；Perceus 基于静态 callee + `MirType` 跨模块借用摘要，禁止方法名后缀启发式；原地复用保留多发续延 `active_handler_barriers == 0` 守卫（仅当静态证明无外层 handler 时可消去）。
- 优化管线 `opt/{mod,mem2reg,const_prop,gvn_licm,monomorph,inline_lto,effect_lower,cfg_dce,perceus}.rs`；`--opt=0/1/2` 对参考语义严格等价；默认级：`mora run`/`mora test` 为 `Basic`，`mora build` 为 `Aggressive`，保留 `--opt` 覆写。

### 4.4 Runtime 与 workspace 契约

- **Runtime 6 子层 DAG**：`rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec` + `rt_abi` 薄边界；同层依赖允许，未列/反向边 fail closed；`rt_compute` 内 `compute_dag/ir` 与 `autograd/tape` 为叶子；`rt_data` 含封闭 `Value::Resource(ResourceKind, Arc<dyn RuntimeResource>)` + `Value::Tuple` + `RegSlot`/`BorrowArg`、`DeviceVramBuffer` trait、`TapeNodeId`、`fbip`、`value_ops`；`rt_exec` 含永久 `CoreRuntime`/`ExecSession`/`ModuleInstanceTable`/`FiberDriver`/`StateMachineFrame`/`HandleBarrierState`/`CapturedContinuation`/`NoGradGuard`。
- **`tensor.rs` 三刀破环**：`DeviceVramBuffer` trait 与 `TapeNodeId` 下沉 `rt_data`；可微算子包装与随机初始化（改收 `&mut RandomState`）上移 `rt_compute`；切断 19 条双向模块环。
- **`rt_abi` 与 `mora_rt_stub`**：`extern "C" fn mora_rt_*` 稳定入口（Perceus/FBIP、状态机帧/续延、调度 yield/await/spawn、OS/IO/TLS/FS、张量/DAG/GPU、结构化错误与 `MoraStackTrace` 展开钩子）；ABI 版本/symbol 校验；`mora run` W^X 与 `mora build` 静态绑定完全对称共用；`mora-rt` 可独立产出不含前端/LSP/解释器/omega/source.rs 的 `staticlib`/stub。
- **规模与守卫**：`src/runtime/**` 与全核心/`backend`/`crates/**` 每文件有效行 ≤2000；删除扁平 `RUNTIME_BASELINE`；`core_architecture_guard` 扩展扫描 workspace、13 逻辑层、Runtime 6 子层、ABI 边界与 `target_file` 真实读取/`test_support` 隔离。
- **并发/I/O**：runtime 核心非顶层 `scheduler.block_on == 0`；effectful builtin 全走 `CallAction::AwaitFuture`/`VmYield::AwaitFuture`；修复 `sleep` 被 `eval_pure_builtin` 抢先同步；阻塞任务走有界线程池；`epoll` 完整 `ADD/MOD/DEL` 状态机与 fd 级兴趣表；scheduler/poller/profiler 去进程级 `OnceLock`；`mora test --jobs` 注入独立实例；长算子接入 `TaskContext` 取消检查点。

### 4.5 M6c Linker Contract（M0 冻结于 ADR §5）

- **允许系统库/import 白名单与最低版本**：Tier 1 `windows-x86_64` 仅 `kernel32.dll`/`ucrtbase.dll`/`ws2_32.dll`/`bcrypt.dll`（≥ Windows 10 1809 `10.0.17763`）；Tier 2 `linux-x86_64` 与 Tier 3 `linux-aarch64` 仅 `libc.so.6`/`libm.so.6`（glibc ≥ 2.31，解释器分别为 `/lib64/ld-linux-x86-64.so.2`、`/lib/ld-linux-aarch64.so.1`）；Tier 3 `macos-aarch64` 仅 `libSystem.B.dylib`（≥ macOS 11.0，`LC_LOAD_DYLINKER=/usr/lib/dyld`）。每目标符号级白名单已逐项冻结在 ADR §5（`crates/mora-rt` 版本化数据表镜像该清单），表外符号/库/序号导入 fail closed；GPU 驱动只允许运行期白名单动态查找（`nvcuda.dll`/`vulkan-1.dll` 或 `libcuda.so.1`/`libvulkan.so.1` 或 Metal framework），非链接期导入。
- **入口/CRT**：stub 提供 `mainCRTStartup`（PE 入口）/ `_start`（ELF x86-64、aarch64）/ `_main`（Mach-O `LC_MAIN`），统一初始化 OS/堆/TLS/scheduler 后调用 `mora_rt_program_load` 与 `mora_program_entry`；不依赖 `crt1.o`/`MSVCRT`。
- **TLS 模型**：Windows x64 静态 `.tls` + `IMAGE_TLS_DIRECTORY64` 回调 + 动态 `TlsAlloc` 槽；Linux x64/aarch64 initial-exec `PT_TLS`；macOS aarch64 TLV（`__thread_vars`/`__thread_data`/`__thread_bss` + libSystem `tlv_get_addr`）。
- **relocation（含 ASLR/base reloc）**：Windows x64 COFF `ABSOLUTE/ADDR64/ADDR32/ADDR32NB/SECREL/SECTION/REL32/REL32_1..5` + `.reloc DIR64/ABSOLUTE`（ASLR）；Linux x64 PIE `ET_DYN` 支持 `R_X86_64_{NONE,64,PC32,PLT32,GOTPCREL,GOTPCRELX,REX_GOTPCRELX,32,32S,16,PC16,8,PC8,COPY,GLOB_DAT,JUMP_SLOT,RELATIVE}`；Linux aarch64 PIE 支持 `R_AARCH64_{NONE,ABS64,ABS32,PREL32,ADR_PREL_PG_HI21,ADD_ABS_LO12_NC,LDST64_ABS_LO12_NC,JUMP26,CALL26,RELATIVE,GLOB_DAT,JUMP_SLOT}`；macOS aarch64 PIE 支持 `ARM64_RELOC_{UNSIGNED,BRANCH26,PAGE21,PAGEOFF12,GOT_LOAD_PAGE21,GOT_LOAD_PAGEOFF12}` + `LC_DYLD_CHAINED_FIXUPS`（`DYLD_CHAINED_PTR_64_OFFSET`）+ `LC_DYLD_EXPORTS_TRIE`。
- **展开表与栈回溯**：Win x64 `.pdata`（`RUNTIME_FUNCTION`+`UNWIND_INFO`）；Linux x64/aarch64 `.eh_frame`+`.eh_frame_hdr`；macOS aarch64 `__TEXT,__unwind_info` compact unwind + LSDA（无 C++ 异常）；四种目标均由 `StackMap`+`DebugLineTable` 驱动 `MoraStackTrace`；不跨 `rt_abi` 使用 Rust panic 展开。
- **macOS 签名**：aarch64 Mach-O 纯 Rust 生成 ad-hoc `LC_CODE_SIGNATURE` superblob（CodeDirectory、SHA-256、4 KiB 页哈希、`CS_ADHOC`、16 字节对齐）。
- **stub 打包**：`crates/mora-rt` 按 `TargetAbiKey` 构建 stub；宿主内嵌进 `mora`，交叉目标放 `lib/mora/stubs/<target-abi-key>/mora_rt_stub.bin` 附 SHA-256 清单；校验 target/ABI/指针宽度/字节序/min OS/符号表哈希，缺失/未知/不匹配 fail closed；用户侧 0 外部 C 工具链；系统链接器仅 `MORA_LINKER_ORACLE=system` 测试 oracle。
- **平台分级**：Tier 1 `windows-x86_64` 本机可实跑；Tier 2 `linux-x86_64`；Tier 3 `linux-aarch64`/`macos-aarch64`；无 runner 时标 `blocked-on-runner`，Windows 上不宣称全格式绿灯。

### 4.6 AI-Native 计算图与设备

- 编译期静态纯张量区域（含 `einsum` 展开）自动提取 `TensorDagBlueprint`（自动融合 + 编译期符号 AD）→ `ExecStaticDag`；运行期 `trace_dag` 保留动态控制流/显式自省；两入口共享唯一 op registry + 唯一中立 AD 规则表 + 4 遍融合 + `DagMemoryPlan` + `DagPlanCache` + 硬件后端；`linalg`/`stats` 接入 canonical op/AD。
- `DeviceBackend v2`：`TypedHostSlice`/`TypedHostBuf` 原生低位宽（f32/f16/bf16/fp8 统一 f32 累加 + RNE 量化，f64 仅 f64 张量），消除 CPU DAG/JIT `Vec<f64>` 中转；`gpu/common.rs` 共享 `VramArena`/`ShaderCache`/`KernelBinaryCache`/`LaunchPlan`；5 个 GPU 超限文件拆分 ≤2000。
- `kernel_bounds` 扩展全局 `buf<T>`（omega 证明 + 未证点设备端 fail-closed trap，CPU/PTX/SPIR-V/MSL 四端一致）；CUDA 动态 SM target；launch 标量/dtype 不截断；`native_jit` 结构等价键 + 有界容量淘汰；`compute_dag` 真实逐节点/融合核计时；`fin<N>`/`where`/资源配额证明进入 IR/运行时守卫；`int()/float()`/tensor/kernel/distributed 标量统一 `common/numeric_cast`。
- `std/nn/layers.mora` 去除 `DynTensor/unpack/assert` 静态边界；`std/nn/serving.mora` 应用协议迁出至 `std/serve` 或组合层（M7）；`std/{sync,io,os}.mora` 收紧 `any`；核心 0 HTTP/MCP 符号。

### 4.7 CLI 与产物语义（M0-3 冻结终态；规范正本 ADR §8）

| 项目 | 单一终态决定 | 迁移路径 / 时点 |
|---|---|---|
| `mora run`/`mora test`/`mora profile`/`mora bench` | 默认 `OptLevel::Basic`；`--opt=0/1/2` 覆写；优先级 `--opt` > `MORA_OPT` > 命令默认；M7 后统一原生 W^X，不再走 VM | M3-4 接默认级；M6 W^X；M7 移除 VM 路径；同步文档 |
| `mora build -o` | 默认 `OptLevel::Aggressive`；真原生 PE/ELF/Mach-O（自研绑定 + `mora_rt_stub`），0 `MORABC02TAIL`、0 前端/LSP/VM 符号、0 外部 C 工具链 | M6 原生绑定；M7 默认切换并删除旧字节码拼接 |
| `mora build --emit-bc` / `.morac` / `mora a.morac` | `--emit-bc` 保留但仅输出 v9 非可执行 `.morac` 模块缓存；`--bytecode` 别名与 `mora a.morac` 直接执行 M7 移除（退出码 2 + 稳定提示 `MORABC02 v9 module cache is not directly executable; compile the source with mora run/build`） | M2a 切 v9；M2–M6 VM oracle 仅对拍读 v9；M7 移除直接执行；同步 spec/README/CHANGELOG |
| `encode_package`/`decode_package`/`ModulePackage`/`CodecError` | `pub(crate) fn encode_package(pkg: &ModulePackage) -> Result<Vec<u8>, CodecError>;`、`pub(crate) fn decode_package(data: &[u8]) -> Result<ModulePackage, CodecError>;`；`ModulePackage { target_abi_key: TargetAbiKey, entry: ModuleId, modules: BTreeMap<ModuleId, ModuleIr> }`；`CodecError::{Serialization(String), Verify(VerifyError), UnsupportedVersion { found, expected }}`；v6/v7/v8 载荷解码前返 `UnsupportedVersion` | M2a 硬切 v9；`tests/bytecode_v7.rs`→`tests/bytecode_v9.rs`；M4 守卫双常量 9 |
| `verify_program`/`verify_module_ir`/`VerifyError` | `pub fn verify_program(program: &LinkedPackage) -> Result<(), VerifyError>;`、`pub fn verify_module_ir(module: &ModuleIr) -> Result<(), VerifyError>;`；验证 CFG/SSA/MirType/Layout/Target/CallingConv/EffectRow/元数据/导出/Perceus/DebugSpan；`VerifyError` 前缀固定 `verify error: `、诊断类别 `verify` 非 `parse`、退出码 2 | M2 引入新验证器；旧 `ControlProgram` 校验改名 `verify_control_program` 仅 oracle；M7 删除并同步 `LOCKED_SIGNATURES` |
| `CompiledProgram` / `backend::compile_program` | `pub struct CompiledProgram { pub program: LinkedPackage, pub debug_spans: DebugSpanTable, pub target_abi: TargetAbiKey }`；`src/backend/api.rs` 入口 `pub fn compile_program(program: &CompiledProgram, options: &BackendOptions) -> Result<BackendArtifact, BackendError>;`（`BackendOptions { mode: BackendOutputMode, opt: OptLevel }`，`BackendOutputMode::{WxMemory, NativeExecutable}`，`BackendArtifact` 提供代码/入口、`DebugLineTable`、`StackMapTable`）；`app`→`mir` 路径引用 0 | M2 改携带 `LinkedPackage`；M2–M6 interp 适配；M4-6 接 app→backend 并切守卫；M7 删除旧 `typed_hir`/`control`/`module_map`/`precompiled_modules` 入口 |
| `execute_program`/`run_main_task` | 冻结原签名至 M7（`pub fn execute_program(prog: Arc<ControlProgram>, core: &mut CoreRuntime) -> MoraResult<(Value, ModuleGlobals)>;` 与 `pub fn run_main_task(prog: Arc<ControlProgram>, globals: ModuleGlobals, core: &mut CoreRuntime) -> MoraResult<Value>;`）；仅 IR-following VM oracle，终态由原生后端取代，M7 删除且无第二执行循环 | M4/M5 建后端无关测试门面并分批迁移固定 grep 判据测试面；M7 `LEGACY_SYMBOLS`/`LOCKED_SIGNATURES` 0 残留 |
| `MORA_OPT`/`--opt` | `MORA_OPT` 仅无 `--opt` 时生效，仅接受 `0/1/2`（非法配置错误退出 2）；命令默认取代库默认环境回退；`mora --check` 固定 `OptLevel::None` | M3-4 CLI 显式 per-command 解析并更新测试 |
| `MORA_DISABLE_NATIVE_JIT` | 仅关闭动态 `rt_compute::tensor_jit`；`1`/`true` 禁用，未设/`0`/`false` 启用，其他值配置错误退出 2；禁用时一次 stderr 告警走通用张量回退；不影响静态 W^X/AOT | M5-4 `tensor_jit` 拆分后接线并测试；同步文档 |
| `MORA_ALLOW_GPU_EMULATION`/`--allow-cpu-emulation`/`emulated` | 默认严格 fail-closed（无真卡/驱动/不支持 dtype/device 直接报错）；仅 `MORA_ALLOW_GPU_EMULATION=1`、`--allow-cpu-emulation` 或显式 `emulated` 设备选择 CPU 仿真并一次 stderr 告警；旧 `MORA_FORCE_CPU_EMULATION` 删除 | M5-3/M5-5 实现 DeviceBackend v2 与四端边界并迁移测试；M5 删旧变量 |
| `std/nn/serving.mora` | 应用协议迁出至 `std/serve` 或组合层，时点固定 M7 | M7 迁出并更新 `std/manifest.json`/测试 |

- 其余冻结项：`MORABC02` v8 及更早载荷解码前拒绝；`Value::{Cons,Compose,Partial,Curry}`、`MergeStrategy`、`EvalAssert`/`Aggregate` 经 `mora-spec.md` 核定后清退/下沉 `std/testing`；`common::json::JsonValue` 拆 `Int(i64)`/`Float(f64)`（M0-5 完成）；`runtime` 模块路径直接迁移不保留兼容 re-export；`MoraError`/`CompilerError` 拆分见 §3.2 与 ADR §3.1。

---

## 5. 阶段路线图（M0–M7）与任务表

> **执行规则**：每个 Phase 独立可编译、可全量 `cargo test` 通过、无临时兼容层。过渡期 `rt_interp` 采用**功能冻结 + IR 跟随 oracle**：不增加新语言特性/性能优化，但 M2–M5 必须随 v9 IR/元数据/landing-pad/CallingConv/静态图指令做最小适配，以维持全量测试与 `--opt=0/1/2` 语义对拍；M6 三方对拍 100% 后 M7 一次性硬切退役。本节的 41 个任务 ID 与 Lean `TaskId`（`formal/mora_midend/MoraMidend/Plan/TaskMapping.lean`）一一对应，由 `check_coverage.py` 强制一致。

**阶段子标签映射**：M1a = M1-1…M1-3，M1b = M1-4；M2a = M2-1…M2-4，M2b = M2-5…M2-6，M2c = M2-7…M2-8；M6a = M6-1，M6b = M6-2，M6c = M6-3，M6 对拍 = M6-4；M6c-A = M6c（M6-3）采用的“用户侧 0 外部 C 工具链”路线；M0/M3/M4/M5/M7 直接以任务 ID M0-* / M3-* / M4-* / M5-* / M7-* 指代。Lean 的 Phase 枚举按 M0、M1、M2a、M2b、M2c、M3、M4、M5、M6a、M6b、M6c、M7 建模；M1a/M1b 是 Phase M1 内的工作流划分。

### Phase M0：契约立项、基线钉桩、探针扩充与 D292 收口

- **M0-1 治理留痕与 ADR 定稿**：记录 Owner 明确批准启动 M0 的证据后把 ADR 从 `Proposed` 转 `Accepted`；Descriptive 文档不得自行写“Owner 已确认”。
- **M0-2 基线与阈值**：基线实测已落盘 [2026-12-16-midend-backend-rewrite-baseline.md](superpowers/plans/2026-12-16-midend-backend-rewrite-baseline.md)（产品锚定 `3fe7120`、文档 HEAD `ebd8745`；含工具链/硬件/release 构建/六旗舰示例/单二进制/固定 grep 实测/四次微基准×3；全量 `--all-targets` 因 D 盘余量 62.7 GB 低于既有 ~104 GB pdb 风险且未获单独 Owner 同意，已如实登记为 blocker，不宣称全量通过）。B18 单一数值阈值已钉死：每类负载下界 `tight_loop ≤ 628.8 ms`、`tail_recursion ≤ 58.0 ms`、`method_dispatch ≤ 302.7 ms`、`f32_dag ≤ 144.9 ms`，四类几何平均 `≤ 166.6 ms`；`mora` release 二进制与 `mora build -o` 单二进制各 `≤ 16,777,216 bytes`；示例峰值内存 `≤ 268,435,456 bytes`；所有阈值须与正确性输出/退出码同时满足。
- **M0-3 契约定稿**：逐条定案 §4.7 CLI/API 终态（含 `encode_package`/`decode_package`/`CompiledProgram`/`execute_program`/`run_main_task`/`verify_program` 与 `MORA_OPT`/`MORA_DISABLE_NATIVE_JIT`/`MORA_ALLOW_GPU_EMULATION` 口径）；冻结完整 v9 schema（含 `DebugSpanTable`/`ExecStaticDag`/`CallingConv`/`ModuleMetadata`/ABI 描述符/预留字段）；定案 §3.2 数据归属、`MoraError` 拆分方案与装载合同；冻结 M6c Linker Contract（§4.5）；`std/nn/serving.mora` 迁出时点固定为 M7。
- **M0-4 白名单与守卫预演**：定稿 §3.1 完整 13 层 + 共享 crate + 过渡 `interp` 白名单表文本；产出守卫预演/负例清单（M0 仍按现行 12 层保持 `core_architecture_guard` 全绿；M4 切换并强制）。
- **M0-5 探针、迁移台账与 D292**：扩充中后端探针 manifest（`p13`、算术 `v3_18`、深非尾递归、GPU 全局越界、JIT 结构键、DAG 真实计时、epoll 兴趣切换、`Tuple`/嵌套左值/模块单次初始化/`fin`/`where`/数值转换、`CombinatorFrame` 消失、`p4` 抢占/取消等）；建立 `tests/midend_backend_rewrite_test_migration.json` 并与 `test_classification.json`/`frontend_rewrite_test_migration.json` 联动；按 `LD-8` 扩展 `JsonValue::{Int,Float}`、更新 LSP 整数字段、清零 `D292`/`d371`；`p13` 仅在 M1b 关闭。
- **M0-6 形式化同步门禁**：`formal/mora_midend/` 与计划契约对齐；`lake build` 全绿、零 `sorry`、仅依赖标准公理；`check_coverage.py` 校验 41 个任务 ID、B1–B18 与不变量 16 条一致。
- **退出门禁**：M0-1…M0-6 全部落盘；基线/微基准完整；`agent_context_authority`/`doc_link_hygiene`/`core_architecture_guard`/`lsp_smoke` 全绿；探针登记与迁移台账对账正确。

### Phase M1：语义止血与并发 I/O 非阻塞前置收口（M1a / M1b 可并行）

- **M1-1 Tuple**：`Value::Tuple(Arc<[Value]>)` + `MakeTuple`/`TupleProj` + `CompiledPattern::Tuple` 修复（不再误匹配 List），打通 `HirExprKind::Tuple` 多元返回。
- **M1-2 嵌套左值与 lowering 清理**：重写 `lower_place_update` 嵌套左值；`KernelDef` 强制消费 `TypeckResults.compiled_kernels`（缺失 fail closed，删除重复重降）；拆 `src/mir/control/lower/validate.rs`；`lower/state.rs` 从 1997 行降至 ≤1300 目标；`CoreRuntime` 新增 `ModuleInstanceTable`（按 `ModuleId` 幂等）。
- **M1-3 中端语义止血与遗产清退**：删除 0 生产者 `DefineDyn`/`AssignDyn`；去糖 `Pipe`；`LoadDyn` 未命中 fail closed；`checked_index` 移除 `as f64`；修正 `VerifyError::fmt`；exhaustive match 死 `Nil` 改 `Unreachable`；不可变全局无锁槽；`MakeClosure` 不分配 `Vec<String>` 参数名；经 `mora-spec.md` 核定清退 `EvalAssert`/`Aggregate` 与 `Value::{Cons,Compose,Partial,Curry}`/`MergeStrategy`。
- **M1-4 协作式非阻塞 I/O 与调度**：全仓清零 runtime 非顶层 `scheduler.block_on`（`builtins/exec.rs:259,743`、`builtins/impls.rs:737`、`tls/mod.rs:571`、`reactor.rs:590-596`、`builtins/file.rs` 改走 `AwaitFuture`）；修复 `sleep` 被 `eval_pure_builtin` 抢跑；阻塞任务改有界线程池；`p13_exec_saturation` 升 Regression 关闭；Linux `io_driver/epoll.rs` 重写 `ADD/MOD/DEL` 状态机 + fd 级兴趣表与世代校验 + 消除 O(N²) stale；去进程级 `OnceLock`，`mora test --jobs` 注入独立实例。
- **退出门禁**：Tuple/嵌套左值/模块单次初始化/compiled_kernels 负例全过；runtime 非顶层 `block_on==0`；1 线程 scheduler 下 file/exec/sleep 不饿死；`p13` Regression 绿；`state.rs` 远低于 2000；全量测试通过。

### Phase M2：Typed MIR、静态元数据、LinkedPackage、去糖与 MORABC02 v9 硬切

- **M2-1 最小 workspace 骨架**：创建 `crates/mora-rt-common`（纯共享叶子 + 纯数据类型 `DType`/`DeviceType`/`ShapeType`/`DimExpr`/`ResolvedEffectRow`/纯 ID/`MirType`/`LayoutSpec`/`ModuleMetadata`/`ModuleImage`）与 `crates/mora-rt` 最小骨架（`rt_abi` 的 `mora_rt_program_load` + 最小 `rt_exec` 校验装载路径及其单测，`rlib+staticlib`）；根 crate 改为 workspace member；`Cargo.lock` 保持 0 外部 crate；根 `common` 对应模块 re-export，根 `error` 在本阶段不动。
- **M2-2 Typed MIR 类型与元数据**：实现 `MirType`/`LayoutSpec` 语义与布局描述/`TargetLayout`/已解析 EffectRow/共享纯 DType/Shape/Device；`MirType::Fn` 显式 `CallingConv`；v9 缓存 target/ABI key；`DebugSpanTable`；`ModuleMetadata`（`StructMeta`/`EnumMeta(EnumId,u16)`/`TraitMeta`+`VTableLayout`/`ImplTable`/`TypeAlias`/`KernelProgram`/`EinsumPlan`/`DagBlueprint` 槽位）；`ModuleImage` 只读描述符。
- **M2-3 v9 codec 与 bytecode_v9**：在 codec 落地 `MORABC02` 完整 v9 schema（v6/v7/v8 载荷解码前拒绝）；`tests/bytecode_v7.rs` 改名为 `tests/bytecode_v9.rs` 并改写为 v9 往返/拒旧契约。
- **M2-4 verifier 基础与 interp 基础适配**：`verify_program` 基础校验（`MirType`/Layout/Target/Metadata/DebugSpan）与负例；`rt_interp` 消费 v9 基础指令/元数据/`DebugSpanTable` 并保持全量既有测试绿灯。
- **M2-5 结论驱动特化、去糖与 landing-pad**：`NumericCast(CastPlan)`、`BinarySpec`、`CallStatic`/`CallBuiltinMethod`/`CallDynTrait`、`FieldAssignSlot`/静态 `ProjectField.slot`、`EvalEinsum(PlanId)`、已知 `Bool` 消除 `Truthy`、`MethodCallDyn` 仅显式 `any`/动态 `dict`；`MakeDynTrait` 静态生成 `(ConcreteMirType, Trait)` 拆箱/装箱 VTable Shim；`Tuple` 类型化表示/验证与专化；去糖 `List.{map,filter,reduce}`/`Struct` 缺省字段/`!=`，`NoGrad`/AD tape/水位线降 MIR 守卫/状态机，`CombinatorFrame` 清零；`defer` MIR normal/error landing-pad（废除 `CallFrame::DeferDrain`）。
- **M2-6 删旧指令/状态与 interp 特化适配**：删除 7 条 `Register*`、运行期字符串泛型解析器、5 张 `state.rs` 影子表、`LoadDyn`/`ExportDyn`/`DynGlobal`/`Pipe`、伪转换字符串方法；`EnumVariant`→`(EnumId,u16)`、`TraitObject`→`VTableId`、`CapturedContinuation.effect_name`→`EffectId`；`rt_interp` 执行新增特化指令/去糖 CFG/landing-pad/只读元数据，保持全量测试与 `--opt=0` 语义对拍绿灯。
- **M2-7 跨模块链接与静态模块入口**：`src/mir/control/link.rs` 增量 `ModuleIr` + `LinkedPackage`（`ModuleId`/`ExportSlot`/`CallExtern`/`LoadModuleExport`/`InitModule`，零 `control.clone()`）；`ModuleInstanceTable` 单次初始化；删除 `Import{path}` 并将 `ModuleGlobals.imports` 改为 `ExportSlot` 索引，以 `LoadModuleExport`/`InitModule` 承载静态模块入口。
- **M2-8 interp 链接适配与守卫/台账**：`rt_interp` 按 `ModuleId`/`ExportSlot` 执行链接与单次初始化，保持全量测试绿灯；清理残留影子状态与链接测试；更新迁移台账与 guard 断言。
- **退出门禁**：最小 workspace 骨架可构建（0 外部 crate，`mora-rt-common` + 最小 `crates/mora-rt` 骨架存在）；v9 确定性与拒旧全绿；`tests/bytecode_v9.rs` 替换完成并登记；0 `Register*`/字符串泛型解析/影子表/`CombinatorFrame`；静态已知 `MethodCallDyn==0`；verifier 负例 100% 拒绝；跨模块链接/单次初始化/可见性负例全过；`rt_interp` 全量测试与对拍绿灯；`state.rs` 远低 2000；guard/迁移台账同步。

### Phase M3：优化引擎、单态化/ThinLTO、效应状态机 Lowering 与 ABI 成型

- **M3-1 优化核心**：拆 `src/mir/control/opt/`（`mod/mem2reg/const_prop/gvn_licm/monomorph/inline_lto/effect_lower/cfg_dce/perceus.rs`，每文件 ≤1200 有效行）；精确 `Purity`（`IntChecked`/`Div`/`Mod` 保持 `Fallible`；Float/Cmp/Bitwise/只读投影纯化）；typed 常量折叠、冗余 `Truthy` 消除；`Mem2Reg`、真 GVN/LICM（不误外提 trap）、CFG/DCE。
- **M3-2 单态化/ThinLTO 与 Perceus**：跨模块泛型/Const-Generic 单态化 + ThinLTO 摘要内联；联合键 `(ModuleId, FnId, Box<[MirType]>, Box<[i64]>)`，消去 `CallGeneric const_arg_regs` 与 `GetConstGeneric`；多态递归深度硬上限 fail-closed `Diagnostic`；Perceus 基于静态 callee + `MirType` 跨模块借用摘要（去方法名后缀启发式）。
- **M3-3 effect_lower**：`CallingConv::NativeStack` 仅当由 `EffectRow` + 调用图证明纯/无挂起/无可拦截 ambient 效应（含 `random.*`）；其余 `StateMachineFrame`；函数值 effect-subtyping 向上转型点生成零分配 ABI 适配 Thunk；纯函数循环回边与递归序言插 `fuel/cancel` 安全点；禁止原生栈拷贝；`verify_program` 校验 CallingConv/EffectRow/调用图完备。
- **M3-4 默认优化级接线与 interp 跟随**：按命令分层默认级（`mora run/test` `Basic`，`mora build` `Aggressive`，保留 `--opt=0/1/2`）；`rt_interp` 适配 `CallingConv::NativeStack/StateMachineFrame`、新调用/守卫/landing-pad 指令与元数据，维持 `--opt=0/1/2` 语义对拍 oracle。
- **退出门禁**：`--opt=0/1/2` 在 e2e/conformance/旗舰示例/测试 100% 语义等价（Int 溢出/除零/NaN/effects/多发续延/tensor）；`effect_lower` 覆盖 `w2_*` 多发续延、`p4_unboxed_vm_and_fibers` 抢占/取消、M:N 异步、闭包/dyn/函数值/隐藏 `Perform` 反例必走状态机、纯函数循环安全点；IR 断言 Mem2Reg/LICM/单态化/Thunk/landing-pad/`CombinatorFrame` 0；默认级断言。

### Phase M4：Runtime 6 子层 DAG、mora-asm、完整 workspace 物理拆分、rt_exec/rt_abi、测试门面

- **M4-1 完整 workspace 物理拆分**：在 M2a 最小骨架之上扩展 `crates/mora-rt-common` 其余共享叶子（纯数据类型已在 M2a 迁入，本阶段不重复迁移）；新增 `crates/mora-asm`（W^X + ISA 编码器叶子）；把永久运行时拆入 `crates/mora-rt` 完整 6 子层 + `rt_abi`（`rlib+staticlib`，0 前端/mir/backend/omega）；根 `mora` crate 保留编译器/backend/LSP/CLI，过渡解释器迁至 `src/interp/**`；M2a 最小 `rt_exec` 装载路径扩展为完整运行时。
- **M4-2 错误层与 common 拆分**：按 §3.2 把纯边界 `MoraError`/`MoraResult`（不含 `Diagnostic`/`TypeError`/`Span`）迁至 `crates/mora-rt-common`（纯数据类型已在 M2a 迁入）；在根 `common` 建立 `CompilerError` 承接编译器面向变体/方法（`TypeckDiagnostics`/`Spanned`/`from_type_error` 等）；迁移引用点；`src/error.rs` 直接 re-export 纯边界错误；白名单 `error` 行在 M4 切换为 `error`、`mora-rt-common`；`source.rs`/`TypeckResults`/`Diagnostic`/`type_error`/求解器/算法类型（`Type`/`TypeArena`/`TypeVar`/推理 `EffectRow`/`NominalRegistry`/`TypeHint`/`omega`）留根 crate；runtime 的 11 处 `crate::mir::control::*` 导入替换为 `mora-rt-common`/运行时中立数据；GPU kernel bounds/omega 证明提前到编译期，`mora-rt` 不携带 Presburger 求解器。
- **M4-3 永久执行底座与临时 interp 分离**：`RegSlot`/`BorrowArg` 下沉 `rt_data`；`UpvalueCell`/`HandleBarrierState`/`CapturedContinuation`/`FiberDriver`/`StateMachineFrame`/`value_ops`/`CoreRuntime`/`ExecSession`/`ModuleInstanceTable` 与 `vm/builtins.rs` 异步/资源分发器归 `crates/mora-rt` 的 `rt_data`/`rt_exec`/`rt_builtins`；断 `rt_builtins→rt_vm` 逆边；`rt_abi` 导出 `extern "C" fn mora_rt_*`（Perceus/FBIP、状态机帧/续延、调度 yield/await/spawn、OS/IO/TLS/FS、张量/DAG/GPU、错误/`MoraStackTrace` 钩子），0 `mir` 依赖。
- **M4-4 Runtime 6 子层 DAG 与规模预算**：落地 `rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec` + `rt_abi` 无环 DAG；封闭 `Value::Resource` 切断 11+ 子系统回边；`tensor.rs` 三刀破环（`DeviceVramBuffer` trait + `TapeNodeId` 下沉 `rt_data`；可微/随机包装上移 `rt_compute`；随机仅收 `&mut RandomState`）；`FiberRunner` 注入 `rt_sys`；`DeviceBackend` 定义在 `rt_compute`；拆 12 个超 2000 行文件；合并 `vm/builtins.rs` 与 `runtime/builtins/*` 按域模块；退役 `RUNTIME_BASELINE`，全仓 core/`backend`/`runtime` 每文件 ≤2000 有效行。
- **M4-5 libmora_rt 打包**：`crates/mora-rt` 产出 `staticlib` 及可嵌入/预置目标匹配 runtime stub/object（不含前端/LSP/解释器）；ABI 版本/symbol 校验；`mora build` 最终由 M6c 自研绑定器直接合成原生可执行文件。
- **M4-6 测试门面、装载扩展与守卫切换**：引入后端无关测试执行门面 `mora::test_support::exec::run_program`（过渡期转发 IR-following VM/原生），按 M0 固定 grep 判据实测集合分批迁移测试；`rt_interp` 过渡文件映射为 `interp` 层 `src/interp/**`；将 M2a 的最小校验装载路径扩展为 `rt_exec` 的完整 `ModuleImage` 装载（全段校验与只读表索引）；打通 `app→backend`（`app` 0 `mir` 引用）与 `backend` facade/中立产物句柄；`core_architecture_guard` 在 M4 切换并强制 13 逻辑层 + Runtime 6 子层 + 共享 crate + 过渡 `interp` 边界（含 `app→backend` 且 `app→mir` 为 0、全仓 ≤2000、0 `mir` 依赖 runtime、`target_file` 真实读取、`test_support` 隔离）。
- **退出门禁**：guard 报告 workspace/13 层/Runtime 6 子层 0 违规/0 环、19 双环→0、`crates/mora-rt/**` 无 >2000 文件、`crates/mora-rt` 0 依赖 frontend/mir/backend/omega/source.rs；`app` 对 `mir` 引用为 0；`rt_abi` ABI 布局/版本单测；`mora-rt` 可独立构建且符号清单不含编译器/前端；测试门面已迁移关键批次；全量测试通过。

### Phase M5：AI-Native 静态张量区域、统一 AD 与生产零容忍设备后端

- **M5-1 静态张量区域**：`mir/control/opt/tensor_dag.rs` 将纯张量区域（含 `einsum` 展开）自动生成 `TensorDagBlueprint`（自动融合 + 编译期符号 AD）与 `ExecStaticDag`；保留 `trace_dag` 动态入口。
- **M5-2 统一 op registry 与 AD**：唯一 op registry + 唯一中立 AD 规则表（eager/`trace_dag`/静态 DAG/GPU 共享）；`FlashAttentionGrad`/checkpoint 降为同图 AD 优化 pass；`linalg`/`stats` 接入 canonical op/AD。
- **M5-3 DeviceBackend v2**：`TypedHostSlice`/`TypedHostBuf`（f32/f16/bf16/fp8 统一 f32 累加 + RNE 量化；f64 仅 f64 张量）；消除 CPU DAG 与 JIT 的 `Vec<f64>` 中转。
- **M5-4 GPU 公共设施与动态 JIT 拆分**：`gpu/common.rs` 共享 `VramArena`/`ShaderCache`/`KernelBinaryCache`/`LaunchPlan`；拆 5 个 GPU 超限文件；`native_jit.rs` 拆为 `crates/mora-asm`（W^X + 编码器）+ `rt_compute::tensor_jit`（动态微内核）；`compute_dag/ir` 下移断环，保证 `mora build` 动态 `trace_dag`/`dag.fuse()` JIT 不丢失。
- **M5-5 生产零容忍、内核边界与适配**：缺驱动/不支持 dtype/device 直接报错（仅显式仿真开关仿真并告警）；`kernel_bounds` 扩展全局 `buf<T>`（omega 证明 + 未证点设备端 fail-closed trap，CPU/PTX/SPIR-V/MSL 四端一致）；CUDA 动态 SM target；launch 标量/dtype 不截断；`native_jit` 结构等价键 + 有界淘汰；`compute_dag` 真实逐节点/融合核计时；`fin`/`where`/资源配额证明进 IR/运行时守卫；`int()/float()`/tensor/kernel/distributed 走 `common/numeric_cast`；长算子 `TaskContext` 取消检查点；`std/nn/layers.mora` 静态化；`rt_interp` 适配 `ExecStaticDag`/静态张量计划经共享 `rt_compute` 执行与对拍。
- **退出门禁**：`static_tensor_dag_and_native_dtype`（自动融合、零 f64 中转、默认 fail closed）；`p6_kernel_bounds` 全局/launch 标量四端 parity；`ai_static_soundness`；`einsum` 无 token 列表；examples 全 PASS；GPU 5 文件 ≤2000；`tensor_jit` 在原生构建产物中保留动态 JIT；`compute_dag` 真实计时与 JIT 缓存测试。

### Phase M6：统一零依赖原生机器码后端（W^X 内存直跑 + 原生 PE/ELF/Mach-O）

- **M6-1 机器无关 LIR**：`backend/{lir,isel,regalloc,frame,stackmap,debuginfo}.rs`：单态化物理布局 MIR → LIR → 拆箱寄存器分配（图着色/线性扫描 + 溢出槽）→ Perceus RC 精准边界（保留多发 handler barrier 守卫）→ 可失败函数双寄存器错误返回 ABI → `StackMap`/`DebugLineTable`；LIR Verifier 与寄存器分配压力/溢出/调用约定/错误返回/多发续延单测；黄金测试覆盖 Win64/SysV/AAPCS64 调用约定、callee-saved、栈对齐、结构体传参、多发续延、取消安全点。
- **M6-2 架构编码器与 W^X 直跑**：`backend/arch/{x86_64,aarch64}`、`backend/jit_exec.rs`；复用 `crates/mora-asm`；平台分级 Tier 1 x86-64 Windows / Tier 2 x86-64 Linux / Tier 3 aarch64 Linux/macOS；Tier 2/3 无 runner 标 `blocked-on-runner`；严格 W^X（RW→RX + icache flush，0 RWX 页）；接入 `mora run/test` 受控开关跑三方差分对拍；纯函数安全点/状态机帧/ABI 适配 Thunk 全部可执行。
- **M6-3 自研原生对象/可执行绑定与 stub**：`backend/obj/{pe_coff,elf64,macho}` + `backend/link.rs` + `src/cli/bundle.rs`；按 §4.5 Linker Contract 实现系统动态库/import 白名单、入口/CRT、TLS、relocation、Win `.pdata`/SysV `.eh_frame`/Mach-O unwind、macOS chained fixups + arm64 纯 Rust ad-hoc 签名、`mora_rt_stub` 生成/内嵌分发与 target/ABI 版本匹配；不支持目标/ABI 不匹配或缺失 stub/未知符号 fail closed；用户侧 0 外部 C 工具链；开发期系统链接器仅作对拍 oracle；Tier 1 Windows 必须本机通过，Tier 2/3 按 runner 可用性记录或标 `blocked-on-runner`。
- **M6-4 三方差分对拍与切面门槛**：M0 实测完整测试集合 + 10 范式矩阵 + 6 旗舰示例在过渡期 IR-following VM vs 原生 W^X vs 原生 `mora build` 可执行文件下 stdout/exit/错误类别/`MoraStackTrace` 行号 100% 一致；0 `RWX` 页；`mora build` 产物 0 `MORABC02TAIL`、0 前端/LSP/VM 符号、干净机器无外部 C 工具链可构建运行；100k 尾递归常数栈、零堆帧；紧循环/尾递归/方法分派按 M0 钉死单一数值阈值验收（每类负载下界 + 几何平均；体积/内存上限）；动态 JIT 在产物中与 `mora run` 数值一致。
- **退出门禁**：M6-1…M6-4 全部达成；三方对拍 100%；Tier 分级与 `blocked-on-runner` 显式登记。

### Phase M7：解释器 VM 退役、Stdlib 静态化与全量门禁收口

- **M7-1 退役 VM 硬切**：M6 三方对拍全绿后原子删除根 crate `rt_interp`（`src/interp/**`，即 `vm/engine.rs`、`ScriptFrame`、`vm/loans.rs`、`const_materialize` 等）与旧 `bundle.rs`/旧 `.morac` 字节码执行入口；`mora run/test/profile/bench` 唯一走原生 W^X，`mora build` 唯一走原生 AOT；`crates/mora-rt` 0 改动；`core_architecture_guard` 新增 0 解释器循环/单一原生后端常驻断言；旧 `execute_program`/`run_main_task` 按新 ADR 迁移/移除；把 `VmEngine`/`ScriptFrame`/`MORABC02TAIL`/`try_load_embedded_bundle`/`run_bundled_program` 写入 `LEGACY_STACK_PATHS`/`LEGACY_SYMBOLS`；同步 CLI/pipeline/codec/w4 测试/`LOCKED_SIGNATURES`/`REQUIRED_DOC_SECTIONS`。
- **M7-2 Stdlib 静态化与协议迁出**：`std/{sync,io,os}.mora` 收紧 `any`；`std/nn/layers.mora` 静态化；`std/nn/serving.mora` 协议迁出至 `std/serve` 或组合层并更新 `std/manifest.json`；全仓用户边界数值转换守卫替代局部扫描。
- **M7-3 文档与守卫终态同步**：新 ADR 已 Accepted；同步 `AGENTS.md` §1.2、`docs/README.md` §0/索引、`README.md`、`docs/decisions/frontend-type-system-rewrite.md` 关联条款、`docs/core-kernel-contract.md`（含 §5/§9）、`docs/architecture-diagram.md`（workspace 图 + 40-hex stamp）、`docs/mora-spec.md`、`CHANGELOG.md`；同步 `tests/core_architecture_guard.rs`（v9、workspace/13 层 + Runtime 6 子层、≤2000、0 解释器、0 旧指令、0 非顶层 block_on、0 热循环 clone（过渡期）、0 字符串分派、`target_file` 真实读取、`test_support` 隔离）、`tests/agent_context_authority.rs`、`tests/doc_link_hygiene.rs`、`tests/test_classification.json`、中后端迁移台账。
- **M7-4 全量验收**：复验 B1–B18、`Cargo.lock` 0 外部 crate、核心 0 协议符号、伪自举冻结复核；`formal/mora_midend/` 与计划/任务 ID 保持同步通过 `check_coverage.py`。
- **退出门禁**：B1–B18 全绿；0 解释器残留守卫绿；6 旗舰示例原生性能/内存/体积达标。

---

## 6. 验收矩阵（B1–B18）

| ID | 判据 | 验证入口 | 通过条件 / 反证条件 |
|---|---|---|---|
| **B1** | 基线、探针与迁移台账 | M0 基线记录 + `defect_probe_gates` + 台账守卫 | 基线/工具链/微基准齐全、探针逐条匹配、台账实时对账轧平 / 基线不干净或台账算不平 |
| **B2** | 物理布局级 Typed MIR 与独立 Verifier | `cargo test --lib mir::control` + `tests/ssa_verify_negative.rs` | MirType/Layout/EffectRow/元数据齐备、篡改必返 VerifyError / 篡改仍通过或布局规则缺失 |
| **B3** | 结论驱动 lowering 与 fail closed | `tests/lowering_typed_results.rs` + `tests/devirt_census.rs` | 17 结论表全消费、缺结论即 LoweringError、`compiled_kernels` 0 重降级、einsum 结构化 / validate-then-discard、字符串 cast 或重降级 |
| **B4** | 静态元数据/链接与零动态回退 | `tests/module_link_and_once_init.rs` + 结构守卫 | Register*/LoadDyn/DefineDyn/AssignDyn/DynGlobal/Import{path}/字符串解析/伪转换为 0、静态已知 MethodCallDyn==0、Enum/Trait 用 ID / 任一旧指令或动态回退复现 |
| **B5** | Tuple、嵌套左值与模块单次初始化 | `tests/tuple_runtime_and_return.rs` / `nested_place_assign.rs` / `module_once_init.rs` | 多元返回/解构、`a.b.c=v`/`a[i].b[j]=v`、菱形导入一次全过 / Tuple 拒降、赋值破坏父字段或重复初始化 |
| **B6** | 优化等价、默认级与单态化闭合 | `tests/opt_differential_parity.rs` + `tests/opt_mem2reg_gvn_licm_inline.rs` + `tests/monomorph_recursion_limit.rs` | `--opt=0/1/2` 输出/退出码/错误类别 100% 一致；run/test 默认 Basic、build 默认 Aggressive；优化/单态化/递归上限/GetConstGeneric 消除/VTable Shim 证明完成 / 任一优化级改语义、误外提 trap 或无限扩张 |
| **B7** | 效应状态机、ABI 适配、CombinatorFrame 清除与 Perceus | `tests/effect_state_machine.rs` + `tests/p6_perceus_fbip_reuse.rs` + `tests/p6_shared_payloads.rs` + `tests/p4_unboxed_vm_and_fibers.rs` | NativeStack 仅证明安全、StateMachineFrame 覆盖多发续延/Perform/Await/闭包/dyn/隐藏效应、fuel/cancel 安全点、Thunk、CombinatorFrame 0、defer landing-pad、Perceus 守卫不退化 / 任一反例绕过或饿死/不可取消 |
| **B8** | MORABC02 v9 确定性与旧版拒收 | `tests/bytecode_v9.rs` + `tests/w4_mora_build_single_binary.rs` | 同源多次编码 SHA-256 一致、v9 往返、v6/v7/v8 解码前拒绝、CLI breaking 逐条落地 / 非确定性、接受旧版或保留字节码解释双轨 |
| **B9** | 协作式并发/I/O 与 p13 闭环 | `tests/defect_probe_gates.rs` + `tests/concurrency_io_gates.rs` | 非顶层 block_on==0、1 线程 scheduler 不死锁、p13 Regression 绿、epoll ADD/MOD/DEL 正确、有界阻塞池、无 OnceLock 污染 / 任一同步阻塞或死锁回潮 |
| **B10** | Workspace/13 逻辑层 + Runtime 6 子层 DAG 与 ≤2000 行 | `cargo test --test core_architecture_guard` | workspace/13 层/6 子层 0 违规 0 环、19 双环→0、无超限文件、RUNTIME_BASELINE 退役、mora-rt 0 依赖 runtime 禁项 / 反向边、环、超限或豁免回潮 |
| **B11** | AI-Native 静态图、统一 AD、低位宽与动态 JIT | `tests/static_tensor_dag_and_native_dtype.rs` + `tests/p6_einsum_static.rs` + `tests/tensor_jit_parity.rs` | 纯张量自动融合、f32/f16/bf16 零 Vec<f64> 中转、单一 AD/op/shape/numeric owner、真实计时、fin/where 落地、产物动态 JIT 可用 / 第二路径、f64 中转、双规则或丢 JIT |
| **B12** | 生产零容忍与 GPU 四端边界健全性 | `tests/p6_kernel_bounds.rs` + `tests/ai_static_soundness.rs` | 缺驱动/不支持 dtype/device 默认 fail closed、GPU 全局+shared 边界 CPU/PTX/SPIR-V/MSL 一致、CUDA 动态 SM、launch 不截断、numeric_cast、显式仿真告警、长算子可取消 / 静默仿真、截断或越界 UB |
| **B13** | 原生后端 LIR/寄存器/ABI/W^X/错误返回 | `tests/backend_lir_regalloc.rs` + `tests/backend_wx_parity.rs` + `tests/backend_abi_golden.rs` | 拆箱/尾调用/状态机/多发续延/并发全通过、严格 W^X（0 RWX）、100k 尾递归常数栈零堆帧、每 ABI 黄金测试、Perceus RC 精确 / RWX 页、ABI 破坏、栈失衡或跨 FFI panic |
| **B14** | 原生单二进制（按 Tier 拆判） | `tests/w4_mora_build_single_binary.rs` + `tests/backend_link_toolchain.rs` | Tier 1 x86-64 Windows 真原生 PE（0 MORABC02TAIL、0 前端/LSP/VM 符号）、无外部 C 工具链/系统链接器依赖、离线运行与 run/test 一致、PE 重定位/TLS/.pdata 全过；Tier 2/3 有 runner 按契约验收，无 runner 标 blocked-on-runner / 依赖系统链接器、夹带符号或虚报 Tier |
| **B15** | 解释器 VM 彻底退役与单一原生后端守卫 | `tests/core_architecture_guard.rs` + 静态符号/路径扫描 | 根 crate rt_interp 与旧 bundle 彻底删除、crates/mora-rt 0 改动、唯一经 src/backend/** 执行、0 第二执行器/回退开关、LEGACY_* 0 残留、Normative 已修订 / 残留第二解释器或旧符号 |
| **B16** | 错误诊断、原生 MoraStackTrace 与 Known-defect | `tests/runtime_stack_trace.rs` + `tests/json_serializers_disagree.rs` | 原生运行期错误精确 (file,line,col,fn)、D292 与 p13 归零、领域错误结构化、VerifyError 不误标 parse、defer 错误路径清理正确 / Known-defect 残留或误导前缀 |
| **B17** | 全量门禁、零依赖与文档/台账同步 | fmt / clippy -D warnings / cargo test --all-targets -j 1 --no-fail-fast / lsp_smoke / core_architecture_guard / agent_context_authority / doc_link_hygiene / conformance_matrix / std_library_* | 全部 exit 0、0 failed/0 warning、Cargo.lock 0 外部 crate、核心 0 协议符号、新 ADR/计划/README/spec/contract/架构图/CHANGELOG/测试分类/迁移台账同步、伪自举冻结 / 任一门禁失败或漂移 |
| **B18** | 性能、内存、体积与旗舰示例基线 | [M0-2 基线文档](superpowers/plans/2026-12-16-midend-backend-rewrite-baseline.md) + `scripts/measure_example_memory.ps1` + `tests/fixtures/midend_bench/*.mora` + 6 个 examples/*.mora | 6 旗舰示例全 PASS；四次微基准达单一数值下界：`tight_loop ≤ 628.8 ms`、`tail_recursion ≤ 58.0 ms`、`method_dispatch ≤ 302.7 ms`、`f32_dag ≤ 144.9 ms`，四类几何平均 `≤ 166.6 ms`；release `mora`/单二进制各 `≤ 16,777,216 bytes`；峰值内存 `≤ 268,435,456 bytes`；正确性输出/退出码一致 / 任一负载低于阈值、体积/内存超限或示例失败 |

---

## 7. 风险与防线

| 风险 | 应对与硬性防线 |
|---|---|
| 纯函数紧循环在 spawn 中饿死 M:N / 不响应取消 | M3 effect_lower 在 NativeStack 循环回边/递归序言插 fuel/cancel 安全点；StateMachineFrame 与单发安全点解耦；`p4_unboxed_vm_and_fibers` 抢占/取消回归纳入 B7/B9 |
| 高阶组合帧穿越 C 栈破坏多发续延 | M2b 去糖 List 组合子/struct 缺省/`!=` 为 MIR CFG；NoGrad/AD/水位线降 MIR 守卫/状态机；B7 断言 `CombinatorFrame==0` |
| 函数值 effect 子类型导致 ABI 错配 | `MirType::Fn` 带 CallingConv；M3 向上转型生成零适配 Thunk；覆盖闭包/dyn/函数值/高阶反例 |
| 原生栈无法安全支持多发续延/M:N 挂起 | 保守 `StateMachineFrame` 分流 + `verify_program` 约束；禁止原生栈拷贝 |
| MirType 布局 × ABI × 多发 Perceus | `TargetLayout` 目标键/失效；M6a RC 精准插入保留 `active_handler_barriers==0` 守卫；`StackMap` 与 `p6_perceus_fbip_reuse` 对拍 |
| Rust panic 跨 `extern "C"` unwind UB | `defer` MIR landing-pad 取代 `CallFrame::DeferDrain`；双寄存器错误返回 ABI；禁止跨 `rt_abi` unwind |
| 跨平台 ABI/目标格式/绑定器复杂度 | `backend/arch`、`backend/obj` 隔离；M0 冻结 `Linker Contract`；Tier 1 Win 本机通过，Tier 2/3 按 runner 记录/`blocked-on-runner`；每 ABI 黄金测试 |
| 单态化无限递归 / dyn 装箱回归 | 联合单态键 + 多态递归深度硬上限 fail-closed；静态 VTable Shim |
| workspace 拆分后 `common` 拖入前端/all std 源码 | `mora-rt-common` 仅纯叶子 + 纯数据类型 + 纯边界 MoraError；`source.rs`/`TypeckResults`/编译器 types 留根；guard 扫描验证符号/依赖 |
| M4 物理拆分误伤永久机制 | 永久 6 子层 + `rt_abi` 先入 `crates/mora-rt`；过渡 `rt_interp` 仅根 crate；M7 删除时 `mora-rt` 0 文件改动 |
| `native_jit.rs` 搬入 backend 导致产物丢动态 JIT | W^X/ISA 编码器入 `crates/mora-asm`；动态微内核留 `rt_compute::tensor_jit`；`compute_dag/ir` 下移；B11 验证产物动态 JIT |
| M7 测试/守卫爆炸半径 | M4/M5 立测试门面并分批迁移；M6 三方对拍；M7 原子切换并删除 `rt_interp`；同步锁死签名/文档段/旧栈清单/bundle 测试/bytecode 测试 |
| Normative 文档/守卫与决策冲突 | M0 建 Supersedes/Amends 全表；ADR 先 Proposed；M7 前同步 AGENTS/README/contract/spec/architecture/guard |
| 过渡期 VM 漂移/范围蔓延 | IR-following oracle：仅做 v9/元数据/CallingConv/静态图指令适配，不新增语言特性或微优化；M7 删除 |
| 性能/内存基线漂移 | M0 完整基线与单一阈值；各阶段基准；B18 与 M6 切面硬门槛；未达阈值阻断发布 |

---

## 8. 测试迁移、守卫与文档同步

- **测试分类与台账**：所有新增/迁移/删除 `#[test]` 登记 `tests/test_classification.json`；新增 `tests/midend_backend_rewrite_test_migration.json`（复用前端 §4.3 schema/6 字段/5 规则），与 `tests/frontend_rewrite_test_migration.json` A10 实时对账联动；`p13` 转 Regression 并在 M1b 关闭；`D292` 随 M0 修复迁移；`execute_program` 测试经门面分批迁移并登记（M7 前完成）。
- **守卫更新**：`tests/core_architecture_guard.rs` 扩展扫描 workspace crates（M4 起强制）；`BYTECODE_VERSION=9` 双常量；完整 13 逻辑层 + 共享 crate + Runtime 6 子层 + 过渡 `interp` 映射；`app` 允许 `backend` 且 `app→mir` 为 0；全仓 ≤2000 有效行、退役 `RUNTIME_BASELINE`；0 `Register*`/`LoadDyn`/`DefineDyn`/`AssignDyn`/`ExportDyn`/`DynGlobal`/`Import{path}`；0 字符串泛型解析/伪转换方法；0 非顶层 `block_on`；0 热循环 clone（过渡期）；0 `CombinatorFrame`；0 已清退 `Value` 遗产变体；M7 后 0 `rt_interp`/解释器循环/`MORABC02TAIL`/`try_load_embedded_bundle`/`run_bundled_program`；`crates/mora-rt` 0 frontend/mir/backend/omega/`source.rs`；`target_file` 真实读取；`test_support` 隔离；同步 `LOCKED_SIGNATURES`/`REQUIRED_DOC_SECTIONS` 终态及 contract §5/§9。
- **其他守卫/测试**：`agent_context_authority.rs`（新 ADR/计划存在与权威层级）、`doc_link_hygiene.rs`、`bytecode_v9.rs`（M2a 切换）、`w4_mora_build_single_binary.rs`（M7 升级）、`p4_unboxed_vm_and_fibers.rs` 纳入抢占/取消基线、`numeric_cast_guard_census.rs` 扩为全仓用户边界、`defect_probe_gates` + manifest 升级。
- **文档同步**：`docs/decisions/midend-backend-rewrite.md`、`docs/midend-backend-rewrite-migration-plan.md`、同步 `AGENTS.md` §1.2、`docs/README.md` §0/索引、`README.md`、`docs/core-kernel-contract.md`（含 §5/§9）、`docs/architecture-diagram.md`（workspace + Runtime 6 子层 + 40-hex stamp）、`docs/mora-spec.md`、`CHANGELOG.md`、`std/manifest.json`、`tests/test_classification.json`；既有 Accepted ADR 不直接改条款，由新 ADR Supersedes/Amends 表声明。

---

## 9. 形式化验证

本节说明本计划与 ADR 的结构契约如何被 Lean 4 机检。形式化项目：`formal/mora_midend/`。

### 9.1 构建与校验命令

```bash
cd formal/mora_midend
lake build                      # 全项目零错误、零警告、零 sorry
lake env lean AxiomCheck.lean   # 关键定理仅依赖标准公理 propext / Classical.choice
python check_coverage.py        # 计划任务 ID / B1-B18 / 不变量 / Lean 声明 一致性
```

### 9.2 已证明的结构与语义定理

| 领域 | Lean 入口 | 定理 |
|---|---|---|
| 13 层白名单 | `Plan/Layers.lean` | `layerDag_acyclic`（非平凡依赖边严格降秩，无环）；`permanentLayers_length = 13`；`runtimeSublayerDag_acyclic`（`rt_data→…→rt_abi` 无环）；`sixRtLayers_length = 6`（6 子层，`rt_abi` 为薄边界）；`app_no_direct_mir`、`pipeline_no_direct_backend`、`backend_no_direct_runtime`、`runtime_no_direct_mir`；`runtime_deps_spec`/`error_deps_spec`/`common_deps_spec` |
| 阶段与产物时点 | `Plan/Phases.lean` | `usesSatisfied`（任何阶段都不消费早于其产出阶段的产物）；`m2a_does_not_use_moraErrorBoundary`、`m2a_does_not_use_compilerError`；`m2a_produces_workspace_skeleton`、`m2a_produces_program_load` |
| 任务与验收闭合 | `Plan/TaskMapping.lean`、`Plan/Acceptance.lean` | `allTasks_length = 41`、`allTasks_nodup`；`planComplete_implies_acceptance`；`planComplete_implies_invariants`；`planComplete_implies_m2a_availability`；`planComplete_implies_semantic_corollaries`；`allInvariants_length = 16` |
| 类型与布局 | `Semantics/Types.lean` | `layoutOf_wellFormed`；`dtype_byteWidth_pos`；`tensor_size_positive` |
| 效应分类 | `Semantics/Effects.lean` | `classify_native_iff`；`nativeStack_no_risky`；`nativeStack_no_perform`；`nativeStack_no_multishot`；`merge_requires_left/right`；`callee_forces_state_machine`；`caller_risk_forces_state_machine` |
| v9 IR 与 codec | `Semantics/Ir.lean` | `verified_no_register`、`verified_no_legacy`、`verified_metadata_readonly`、`verified_method_call_dyn_zero`；`codec_roundtrip`；`codec_rejects_old` |
| ModuleImage 装载 | `Semantics/Loader.lean` | `load_valid`；`load_once`（成功装载后原状态必未装载且装载后 isSome）；`load_readOnly`；`load_rejected_after_loaded`；`checkImage_valid/badMagic/badAbi` |
| W^X 页生命周期 | `Semantics/Wx.lean` | `wx_stage_never_wx`；`wx_transition_never_wx`；`finalize_noWX` |
| Perceus 守卫 | `Semantics/Perceus.lean` | `reuse_requires_unique`、`reuse_requires_dead`、`reuse_requires_barrier_guard`、`reuseCell_live_unique`、`release_decrements` |
| 双寄存器错误 ABI | `Semantics/Abi.lean` | `success_tag_zero`、`failure_tag_nonzero`、`encode_ok_iff`、`success_has_payload`、`failure_has_no_payload` |
| 核心类型系统与执行语义 | `Semantics/Core.lean` | `eval_sound`（大步求值保持声明类型）；`envTyped_bindEnv`、`hasType_let_inv`、`hasType_call_inv` |
| 汇总不变量 | `Plan/Acceptance.lean` | `semantic_corollaries`（层 DAG、6 子层 DAG、效应保守、装载一次、W^X、Perceus 守卫、错误 ABI、核心类型保持）；`finalExecutionConfig_single` |

### 9.3 形式化范围与证据边界

- 已由 Lean 机检：上表全部结构与语义定理；构建零 `sorry`，关键定理仅依赖标准公理 `propext` 与 `Classical.choice`（`AxiomCheck.lean` 输出）。
- 以证据谓词表达的实证门槛：B1–B18、41 个任务中的体系结构/性能/平台/测试/文档证据及其 `Valid` 谓词；Lean 不替外部执行 `cargo test`、性能测量或 GPU/Linux/macOS/Tier 2/3 runner 运行。
- 抽象边界：表面语言完整前端语义（HM 求解器、row unify、trait 解析细节）、数值/张量/AD 具体算式、GPU 驱动与操作系统调度器、真实计时与内存测量不在当前 Lean 模型中；它们由契约、测试与证据谓词约束。计划要求后续正式化只增不减（新增不变量必须映射到 Lean 定理或显式证据谓词）。
- 计划/ADR 文本与 Lean 声明的一致性由 `formal/mora_midend/check_coverage.py` 校验：41 个任务 ID 双向一致、B1–B18 全覆盖、16 条不变量与 Lean 清单一致、无 `sorry`/`admit`。

---

## 10. 下一步

1. **M0 执行状态**：Owner 已批准启动 Phase M0，[ADR-midend-backend-rewrite](decisions/midend-backend-rewrite.md) 已转 Accepted；M0-1…M0-6 产物、基线实测、守卫预演与验证记录见 [M0 报告](superpowers/plans/2026-12-16-midend-backend-rewrite-m0-report.md)、[基线文档](superpowers/plans/2026-12-16-midend-backend-rewrite-baseline.md) 与 [守卫预演](superpowers/plans/2026-12-16-midend-guard-shape.md)。
2. **M1–M7**：按 §5 逐阶段 TDD 交付并满足各阶段退出门禁；每阶段进入前展开该阶段详细规划，并保持 §9 形式化模型与计划任务 ID 的同步校验。
3. **冻结输入**：M0 冻结的 v9 schema、CLI/API 终态、数据归属/装载/错误边界与 M6c Linker Contract 是 M2/M4/M6 的唯一输入；守卫预演是 M4 切换 13 层守卫的输入；后续阶段不得静默改动已冻结布局（确需变更须走 ADR amend）。
