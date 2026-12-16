# Decision Log: 前端与类型系统总体重写

**Date**: 2026-12-04

**Clarified**: 2026-12-13（D1–D5 依赖白名单收敛）；2026-12-14（4c–9 剩余依赖收敛完成）

**Version**: v0.x 前端/类型系统 cutover

**Status**: Accepted

**Decision ID**: ADR-frontend-type-system-rewrite

**Related**: AGENTS.md、docs/core-kernel-contract.md、docs/mora-spec.md、docs/architecture-diagram.md、docs/defect-remediation-plan.md、docs/frontend-type-system-rewrite-migration-plan.md、docs/decisions/strong-typing-policy.md、docs/decisions/library-declaration-only.md、docs/decisions/macro-expansion-phase.md、docs/decisions/agent-context-authority.md

> **权威**：本 ADR 为 Accepted，按 `docs/decisions/agent-context-authority.md` §2 属于 Normative。分期、基线、验收矩阵与执行状态另存于 Descriptive 的 [前端与类型系统重写迁移计划](../frontend-type-system-rewrite-migration-plan.md)，不得反向修改本 ADR 的决策。
>
> **依赖收敛完成（2026-12-14）**：4c–9 剩余阶段已作为单一变更集实现。宏模板数据迁入 HIR、展开算法迁入顶层 macro 层；MIR 与 LSP 使用本地错误；value/flow 折叠为 runtime 内部模块；CLI/main 经 pipeline facade 编排。常驻完整白名单守卫报告 0 未列生产边、0 未知层、0 生产 test_support 边、0 逻辑环，不再存在“依赖收敛未完成”的规范例外。
>
> **字节码版本说明（2026-12-16）**：本 ADR 成文时的 cutover 字节码为 `MORABC02` v7；Phase 6 的 OD-2 Option A 已将其升级为 v8（见 §10 与 §13.1 #6），v7 现与 v6 一同在载荷解码前拒绝。下文涉及 v7 的决策与验收条目按历史记录阅读，现行版本口径以 v8 为准。

## Supersedes / Amends

本 ADR 自 Accepted 起作为前端与类型系统的目标契约。实现 cutover 时必须同步更新下列正本；旧文档中与本 ADR 冲突的条款不得继续作为反向约束。

### Supersedes

| 文档 / 条款 | 原决策 | 替代决策 |
|---|---|---|
| `docs/decisions/macro-expansion-phase.md`（`ADR-macro-expansion-phase`，Accepted） | 宏调用在运行期执行，编译期卫生宏延期，`macroexpand` 保留运行期语义 | 仅保留编译期卫生宏；运行期宏调用与语言级 `macroexpand` 移除；展开、hygiene、诊断映射与递归上限按本 ADR §8.2 实施 |
| `docs/defect-remediation-plan.md` D4 与 `ADR-typeck-results-shrink` 规划 | `TypeckResults` 10 张表删至 4 张，6 张零生产者表删除，LSP 命名函数返回类型能力移除 | `TypeckResults` 迁至 `common` 并成为 lowering 强制消费的中立结论契约；按本 ADR §4.3 重建，不采用 10→4 的旧收缩方案 |
| `docs/defect-remediation-plan.md` D5-B、§0.6.2–§0.6.3 | 检查类 `as` 失败走运行期 `MoraError`；`as`/`to_int`/`to_float`/`to_dtype` 共用同一错误通道与语义 | 检查类 `as` 返回 `Result<T, CastError>`；常量失败编译期拒绝、常量成功折叠但保留 Result 类型；`to_dtype/to` 为显式 RNE 量化；`to_int/to_float` 保持纯 `T` + 运行期 `MoraError` 并增加 lint；详见本 ADR §6.4 |
| `docs/mora-spec.md` §3.6、§11.2、§11.6、§11.7、§14 中冲突条款 | 数值 `as` 仅部分定义；运行期宏、`macroexpand`、`eval`、`quote`/`read`/`quasiquote` 为当前语义 | 数值转换按本 ADR §6.4；宏与 quote/quasiquote 仅保留编译期模板语法；运行期源码编译、REPL 与代码数据 builtin 全部移除 |

### Amends

| 文档 / 条款 | 修订内容 |
|---|---|
| `docs/mora-spec.md`（语言语义正本） | 按本 ADR 重写冲突条款：语法 v2、效果行文法与命名空间、数值 Result、ModuleGraph、运行期仅消费预编译 `ControlProgram`、卫生宏、结构化诊断、lowering 结论消费与 v7；删除 `eval` 与运行期代码数据语义，不得只补实现说明而保留旧语义 |
| `docs/core-kernel-contract.md` 文档头、§1/§1.1、§2–§6、§10–§11 | 目标管线增加 ModuleGraph 与编译期宏；`TypeckResults` 唯一 home 改为 `src/common/`；`lower_typed` 改为消费中立类型结论；依赖方向按本 ADR §3.1 完整白名单迁移（移除 `common → error`，显式登记 app/pipeline/runtime 边）；删除 `SourceCompiler`、`eval` 与未预编译模块依赖路径，runtime 唯一入口为预编译 `ControlProgram` v7；阶段映射与 R5 相位退役写入契约头/§1.1；守卫与锁死签名按本 ADR §4.2 中立错误契约同步迁移 |
| `docs/decisions/library-declaration-only.md` §3 第 2、4 条 | 保留“库模块顶层声明化、违规编译期拒绝、模块体不执行”的实质政策；把 `import`/`export`/`task main` 的判定迁移到 `mod`/`use`/`pub`/`fn main`，纳入 ModuleGraph；删除 `SourceCompileMode::Import` 动态导入路径 |
| `docs/decisions/strong-typing-policy.md` §2.2 第 7 项、§6 第 5 项 | `dict<K,V>` 不再整体保留未知方法运行期豁免：静态键集合已知时按静态方法/键解析，未知成员编译期拒绝；动态键集合保留显式动态分派 |
| `docs/decisions/strong-typing-policy.md` §3.3 | 明确该条只约束隐式数值提升；显式 `as` 的静态类型与错误通道由本 ADR §6.4 定义 |
| `docs/mora-spec.md` §1–§2、§4–§11、§13–§14、§17、§19 与附录 A–D | 同步表层语法 v2、`fn ... -> T io` 效果行、`mod/use/pub`、`#[tag]`、`let mut`、Result 错误模型、并发原语下沉、ModuleGraph、编译期宏、结构化诊断、lowering 结论消费、REPL 删除与 `MORABC02` v7 |
| `docs/defect-remediation-plan.md` D2、§13 与后续 ADR 清单 | 标签语法改为 `'outer:`，标签命名空间独立且不得跨函数；D4/D5 旧决策由本 ADR 替代；`to_int`/`to_float` lint 必须交付，具体分期见 Descriptive 迁移计划 |
| `docs/p6_v0113_master_plan.md` 中 P6-4/P6-5 相关规划 | 类型结论侧表与宏工作改按本 ADR 的 `common` 契约和编译期卫生宏设计执行，不保留运行期宏双轨 |

### 保持不动

以下规范与本 ADR 一致，不被替代：`AGENTS.md`、`docs/decisions/agent-context-authority.md`、`docs/decisions/no-borrowed-constraints.md`、`docs/decisions/freeze-pseudo-bootstrapping.md`、`docs/decisions/runtime-value-shape.md`。

## 1. 背景

当前前端与类型系统已经具备 Red-Green CST、Owned HIR、HM 约束求解、Tensor/效果/名义类型等真实能力，但存在三类结构性问题：

1. **类型检查与后端断链**：`TypeckResults` 侧表在 lowering 边界几乎不被消费，类型结论没有驱动单态化、去装箱、数值转换、方法解析或设备/形状特化。
2. **规则与表示分散**：类型规则散落在 `hir_hm`、`methods`、`builtin_methods`、`ext_methods`、`net_methods`、`trait_methods`、`tensor_rules` 与 `modules` 中；`Type::Any`、`Type::Unknown` 与 `Type::Error` 大量承担恢复职责，静态错误与动态回退边界不稳定。
3. **表层语法与内部契约漂移**：`task`/`fn`、`import`/`mod`、`export`/`pub`、`@tag`/属性、`Result`/`result` 等表面形式不一致；解析器存在静默吞 token、格式化器破坏语义、数值转换空操作、dict 下标缺失键击穿类型系统等已确认缺陷。

局部修复会继续制造规则副本、测试快照和兼容分支。因此本项目决定对**前端到类型结论完整层**进行总体重写，并以类型健全性和 AI-native 静态保证为首要验收目标。

自本 ADR Accepted 起，任何前端或类型系统改动若通过保留旧规则副本、兼容分支、双轨入口或类型结论断链来解决局部缺陷，均视为违反本决策；不得以“改动小”“现有测试通过”或“历史行为如此”为由绕过。

## 2. 范围与非目标

### 2.1 重写范围

- 单一词法器、Red-Green CST、容错解析器、增量重解析与格式化器。
- Owned HIR、NodeId/HirSpan/MacroScope/TypeAst/attributes。
- 编译期 ModuleGraph 与 source provider。
- 编译期卫生宏展开。
- 双向类型检查 + HM 泛化、稳定结构化诊断。
- `TypedHirProgram` 与结构化 `TypeckResults`。
- 类型结论到 MIR lowering 的强制消费契约。
- LSP 的 CST/HIR/分析快照/诊断消费层。
- 新表层语法、自动迁移器、标准库/示例/测试迁移。
- 删除运行期源码编译：`eval`、运行期 `quote`/`read`/`quasiquote`、`SourceCompiler` 与未预编译模块依赖全部移除；runtime 唯一入口为预编译 `ControlProgram` v7。
- 整条删除 REPL：`src/cli/repl.rs`、`--repl`、`run_repl`/`run_repl_with`、输入完整性与字面量剥离 helper、`compile_repl_chunk`/`compile_eval_source` 及对应文档/测试。
- 删除 `Value::Code` 与运行期代码数据表示；删除无生产者的 `preserve_globals_at_exit` 标志、codec 载荷与 liveness/opt 消费分支。
- `MORABC02` v7 与旧版本拒绝策略。

### 2.2 非目标

- 不重写 runtime VM 的堆帧执行内核、TaskScheduler、Reactor、TLS、GPU/设备后端；但删除 `SourceCompiler`、动态代码 builtin 与运行期模块源码回退属于本次 runtime 边界收缩，不在“保持 runtime 不动”的豁免范围内。
- 不实现原生机器码 AOT。
- 不为旧语法、旧 Rust API、旧字节码保留兼容层或双轨入口。
- 不把 `parallel`/`worker`/`transaction`/`atom` 继续保留为核心语言原语；它们下沉标准库。

## 3. 目标架构

```text
SourceProvider
  ↓
ModuleGraph（ModuleId + 显式依赖图）
  ↓
Lexer → Red-Green CST → Parser
  ↓
Owned HIR（NodeId + HirSpan + MacroScope + TypeAst + attributes）
  ↓
Compile-time Macro Expansion
  ↓
Bidirectional Type Checker + HM Generalization
  ↓
TypedHirProgram + Structured TypeckResults
  ↓
MIR Lowering → ControlProgram v8
  ↓
Runtime VM（仅消费预编译 ControlProgram v8）
```

LSP 独立消费：

```text
CST 增量重解析
  → HIR 全量确定性重建
  → partial 类型分析
  → AnalysisSnapshot + structured Diagnostics
```

### 3.1 依赖方向

下表是**完整的逻辑层白名单**，不是示例。`A → B` 仅当 B 出现在 A 的“允许依赖”列中才合法；每行显式包含同层依赖。未知逻辑层、未列出的逻辑边以及生产代码到 `test_support` 的依赖一律 fail closed，不得用当前实现反向扩展白名单。

| 逻辑层 | 生产文件映射 | 允许依赖 | 边界 |
|---|---|---|---|
| `app` | `src/lib.rs`、`src/main.rs`、`src/cli/**`、`src/bin/**`（含 `src/bin/lsp.rs`） | `app`、`common`、`error`、`lsp`、`pipeline`、`runtime` | 进程与 CLI 的 composition root：编排 pipeline、runtime、LSP 与 CLI 关注点；格式化、迁移、bundle 与诊断统一经 pipeline facade。不得直接依赖 `hir`、`macro`、`typeck`、`mir`、`mir/lower`、`syntax`、`value` 或 `flow`；生产代码不得依赖 `test_support` |
| `common` | `src/common/**` | `common` | 纯数据与中立契约，不依赖任何其它逻辑层 |
| `error` | `src/error.rs` | `error`、`common` | `MoraError`/`MoraResult` 仅是运行期、I/O、任务与 CLI 边界错误契约；不承载编译器领域错误 |
| `syntax` | `src/syntax/**` | `syntax`、`common` | 只依赖中立 source/诊断契约 |
| `hir` | `src/hir/**` | `hir`、`syntax`、`common` | 拥有 HIR 身份与所有权树，不依赖 typeck、MIR 或 runtime |
| `macro` | `src/macro/**` | `macro`、`hir`、`common` | 编译期卫生宏展开算法只消费 owned HIR 与中立契约；模板数据位于 `src/hir/macros/` |
| `typeck` | `src/typeck/**` | `typeck`、`hir`、`common` | 生产中立类型结论；不依赖 `error`、`value`、`flow`、`mir`、`runtime` 或 `macro` |
| `mir` | `src/mir/**`（排除 `src/mir/control/lower/**`） | `mir`、`common` | 非 lower MIR，包括 control IR、优化与 codec；可依赖 `common` 的中立 IR/builtin 契约，不依赖 `hir`、`typeck`、`error`、`value`、`flow` 或 `runtime` |
| `mir/lower` | `src/mir/control/lower/**` | `mir/lower`、`hir`、`common`、`mir` | 只消费 `TypedHirProgram` 与 `common` 结论；不依赖 typeck 求解器、`error`、`value`、`flow` 或 `runtime` |
| `lsp` | `src/lsp/**` | `lsp`、`syntax`、`hir`、`typeck`、`macro`、`common` | `typeck` 仅可通过只读分析 API 消费；LSP 显式编排宏展开；`common` 仅限中立 `Diagnostic`、JSON、source、version 与 builtin metadata 契约。禁止 `lsp → runtime/value/flow/error` |
| `pipeline` | `src/pipeline.rs`、`src/pipeline/**` | `pipeline`、`common`、`syntax`、`hir`、`macro`、`typeck`、`mir`、`mir/lower` | 唯一编译编排入口（含 `pipeline/migrate/**`）；不依赖 `app`、`lsp`、`runtime`、`error`、`value` 或 `flow` |
| `runtime` | `src/runtime/**` | `runtime`、`common`、`error`、`mir` | `runtime → common` 与 `runtime → error` 是允许的支持边；`runtime → mir` 仅限 `mir::control` 的预编译 `ControlProgram` 与中立元数据，不含 `mir/lower`。禁止 `runtime → syntax/hir/typeck`。`value` 与 `flow` 已折叠为 `src/runtime/value/**` 与 `src/runtime/value_ops/**`，不是独立逻辑层；顶层兼容路径禁止保留 |

`src/test_support.rs`、`tests.rs`、`test.rs` 与 `#[cfg(test)]` 代码属于测试支撑，不映射为生产逻辑层；守卫必须拒绝任何生产文件到 `test_support` 的边。`src/lib.rs` 仅承担 crate-root 模块装配，归入 `app`；`pub mod` 声明本身不构成依赖边，且不得借此引入额外生产依赖。

**精确边界**：`TypeckResults` 作为中立数据契约位于 `common`；`typeck` 是生产者，`mir/lower` 消费 `common` 中的结论数据。`mir/lower` 不导入 `crate::typeck`，但必须消费类型结论，不得回退到动态名字猜测或静默降级。

**守卫证明范围**：常驻守卫证明上述逻辑层 DAG 无环，并强制 runtime 与前端之间、pipeline 与运行期之间以及生产代码与 `test_support` 之间的显式边界。它不把 `value`、`flow`、`vm`、scheduler 等 runtime 内部物理模块当作独立逻辑层，也不宣称 runtime 模块级 DAG 已证明。未来若要强制 runtime 模块级无环，必须先 Accepted runtime 子层契约与完整邻接表，再扩展守卫；不得从当前 runtime 依赖反推子层白名单。

## 4. 中立核心契约

### 4.1 身份

- `SourceId`：标识源码来源，包括文件、内嵌标准库、虚拟模块和迁移器输出。
- `ModuleId`：编译期稳定模块身份；路径只是 source provider，不是模块身份。
- `NodeId`：HIR 节点身份，私有构造、非 `Clone`；宏展开重新分配身份。
- `TypeId`：由 `TypeArena` intern，类型结论、缓存和 lowering 使用稳定 ID。
- `SymbolId`：符号表内稳定标识，运行时字节码只消费符号 ID。

### 4.2 位置与诊断

- v2 中立位置类型 `SourceSpan` 保留 `SourceId` 与字节区间，并通过 `SourceText` 映射到行/列，支持跨文件 primary/secondary labels；旧 point-only `Span` 仅限 cutover 前 legacy 管线，不得进入新的中立诊断契约。
- `Diagnostic` 包含稳定 `code`、severity、message、labels、notes、suggestions。
- CLI 与 LSP 共用同一诊断模型，不再用字符串拼接作为跨模块契约。
- `MoraError` 继续承载运行期、I/O、任务与 CLI 边界错误；编译期诊断使用 `common::Diagnostic`。`error` 依赖 `common`，不再形成 `common ↔ error` 循环。
- 内部 `Unknown` 与 `Type::Error` 不得泄漏到用户类型注解、公共签名或 LSP 展示层。

**中立编译器错误契约**：编译器各领域拥有不依赖 `error` 的错误类型：`HirLowerError`、`ModuleParseError`、`TypeError`、`LoweringError`、`VerifyError`、`CodecError` 与 `PipelineError`。它们保留结构化 `Diagnostic`/`SourceSpan`，但不得包含 `MoraError`，也不得通过 `error` 重导出。`PipelineError` 只聚合模块、HIR、类型与 lowering/verify 领域错误；`LoweringError` 可聚合 `VerifyError`，`CodecError` 可聚合 `VerifyError`。`compile_source` 及其 diagnostics 变体统一返回 `PipelineError`，不得保留返回 `MoraResult` 的并行编译入口。

相关锁死签名为：

```rust
pub fn compile_source(source: &str, modules: Option<&VirtualModules>, opt: OptLevel) -> Result<CompiledProgram, PipelineError>;
pub fn check_source(source: &str, modules: Option<&VirtualModules>) -> Result<(TypedHirProgram, usize), PipelineError>;
pub fn lower_typed(typed: &TypedHirProgram, results: &TypeckResults) -> Result<ControlProgram, LoweringError>;
pub fn verify_program(prog: &ControlProgram) -> Result<(), VerifyError>;
pub(crate) fn encode_package(pkg: &CompiledPackage) -> Result<Vec<u8>, CodecError>;
pub(crate) fn decode_package(data: &[u8]) -> Result<CompiledPackage, CodecError>;
```

`MoraError` 仍是运行期、I/O、任务与 CLI 边界错误；只有 `app` composition root 可把上述中立领域错误显式投影为 `MoraError`、CLI 输出与退出码。投影实现不得放回 `error` 或编译器层，也不得引入兼容 re-export、旧签名别名或双轨错误 API。

### 4.3 类型结论

`TypeckResults` 按 `NodeId` 保存：

- 表达式类型、绑定类型、返回类型。
- 效果行。
- 方法/trait 解析结果。
- 数值转换计划与常量值。
- Tensor DType/Shape/Device 见证。
- 宏展开来源与诊断映射。
- 模块导出契约。

`TypedHirProgram` 只有在本程序没有生产诊断时才可构造；LSP 使用独立 partial 分析模式，不进入 lowering。

## 5. 表层语法 v2

新语法采用**显式块 + 关键字声明**，统一规则如下：

- 命名函数统一为 `fn`，移除 `task`。
- 模块使用 `mod`/`use`，可见性使用 `pub`，移除 `export`。
- 变量使用 `let`/`let mut`，移除 `assign`。可变绑定通过 `place = expr` 重新赋值；`place` 只接受局部名、字段投影或下标投影，不可变绑定与任意表达式左值在编译期拒绝。
- `struct`/`enum`/`trait`/`impl`/`dyn` 使用 Rust 风格 `{}` 块。
- 控制流使用 `if`/`loop`/`while`/`for`/`match`。
- 循环标签使用 `'outer: loop {}`，跳转为 `break 'outer` / `continue 'outer`；标签命名空间独立，不得跨函数跳转。
- 保留 `effect`/`perform`/`handle`，统一为 `{}` 块。
- 保留 `spawn`/`channel`/`select`/`context`/`sleep`；I/O 保持同步外观、运行时隐式 fiber 挂起。
- 保留 `Tensor<DType, Shape, Device>`、`DynTensor`/`unpack`、现有构造器与方法族。
- 保留 `kernel` 声明与 `buf`/`shared`/`sync_threads`/`launch` 设备算子语法；只迁移前端与类型结论，不重写 GPU/设备后端。
- 字段元数据使用 `#[tag(...)]` 属性。
- 错误处理使用 `Result<T, E>`、`Ok`/`Err` 与 `?`。
- 保留 `|>`；`macro`/`quote`/`quasiquote` 仅作为编译期卫生宏的模板语法，运行期 `eval`/`quote`/`read`/`quasiquote` builtin 全部移除。
- 注释使用 `//` 与 `/* */`；旧 `--` 行注释语法移除，`--` 词法化为两个一元负号，因此 `--1` 等价于 `-(-1)`。
- `parallel`/`worker`/`transaction`/`atom` 下沉标准库。

## 6. 类型系统

### 6.1 推断策略

- 采用双向类型检查：显式区分 `check(expected)` 与 `infer()`。
- 保留 HM 泛化用于 `let`、函数与泛型实例化。
- 公共面必须显式标注；局部绑定与私有实现可推断。
- 类型规则按领域拆分为 `solver`、`numeric`、`tensor`、`effects`、`traits`、`modules`、`builtins`，每个规则只有一个 owner。

### 6.2 类型表示

- 对外保留清晰、可序列化的 `Type` 数据模型。
- 求解器、结论侧表和缓存内部使用 `TypeArena` intern 的 `TypeId`。
- 形状、设备、效果行与名义类型均通过稳定 ID 引用，避免递归 `Box<Type>` 大量克隆。

### 6.3 `any`、`Unknown` 与 `Type::Error`

- `any` 保留为**显式动态契约**，用于宿主互操作、动态模块/JSON 等边界；它不是静态正确性保证，也不得被编译器隐式引入。
- 禁止类型规则缺失时静默降级为 `any`。
- `Unknown` 与 `Type::Error` 仅是编译器内部恢复值，不得进入用户注解、公共签名或 LSP 展示。
- 存量 `Type::Any` 审计基线在干净 commit `31f481402081e9bfb46c610f456c04255259ebce` 上测得 301 处 / 46 个文件；排除 5 个 `*tests.rs` 后为 267 处 / 41 个文件。每一处必须归类为“显式契约”或“缺口修复”，不得使用过期计数。
- lint 支持按模块设置 `any` 密度上限。

### 6.4 数值转换

`as` 的静态类型是源/目标类型对的纯函数：

- 全映射组合返回 `T`。
- 检查类组合返回 `Result<T, CastError>`，与操作数是否为常量无关。
- `CastError` 变体：`NotRepresentable`、`Overflow`、`NonFinite`。
- 常量不可表示时编译期拒绝；常量可表示时折叠为 `Ok(v)`，静态类型仍为 `Result`。
- 禁止值依赖的类型窄化。

完整标量矩阵按以下规则确定静态类型：

| 源 → 目标 | 静态类型 | 语义 |
|---|---|---|
| 同一标量类型 → 自身 | `T` | 恒等全映射 |
| `f16`/`bf16`/`fp8` → `float` | `float` | 全映射，值可精确提升到 f64 |
| `i8`/`i16`/`i32`/`u8`/`u16`/`u32` → `float` | `float` | 全映射，值可精确提升到 f64 |
| `i64`/`u64` → `float` | `Result<float, CastError>` | 检查 f64 精确可表示性 |
| 除恒等组合外，任意数值 → 整数目标 | `Result<TargetInt, CastError>` | 有限性、截断向零、目标范围检查 |
| 除恒等组合外，任意数值 → `f16`/`bf16`/`fp8` | `Result<TargetFloat, CastError>` | 检查目标域内的精确可表示性，不量化 |
| 低位宽整数 → `i64` | `i64` 或 `Result<i64, CastError>` | `u64 → i64` 为检查类；其余位宽为全映射 |
| 低位宽整数 → 其它整数位宽 | `Result<TargetInt, CastError>` | 目标范围检查，不截断、不回绕、不饱和 |

本矩阵约束显式 `as` 转换；隐式数值提升保持现有数值塔契约，但同样不得静默丢精度。

`Float → 整数` 统一截断向零：`1.9 as int` 为 `Ok(1)`，`-1.9 as int` 为 `Ok(-1)`；越界或非有限值返回 `Err(CastError)`。

低位宽浮点契约：

- `as f16/bf16/fp8` 执行精确可表示性检查，不丢精度。
- `to_dtype`/`to` 执行显式 round-to-nearest-even 量化，属于有损但用户显式请求的操作。
- `to_dtype`/`to` 返回纯 `T`；溢出、NaN、Inf 运行期拒绝。
- `to_int`/`to_float` 返回纯 `T`，越界或非有限值运行期报 `MoraError`。
- `to_int`/`to_float` 仅用于编译期可判定或调用点已确保安全的场景；外部/不可信输入必须使用 `as + Result`。
- `to_int`/`to_float` 可达性 lint 警告必须交付，不阻断编译；具体交付分期见 Descriptive 迁移计划。

### 6.5 其它健全性规则

- `dict[k]` 静态类型为 `V | nil`，与 `get` 对齐。
- 静态已知 dict 的未知方法编译期拒绝。
- Tensor 维度域为 `ℤ≥1`；负维度与 0 维注解编译期拒绝。
- Union、match 穷尽性、trait coherence、字段访问、效果行集合语义继续作为 Contract。

## 7. 效果行表面语法

效果行写在函数返回类型之后，文法为：

```text
fn_signature   = "fn" IDENTIFIER [type_params] "(" params ")" "->" type [effect_row]
function_type  = "fn" "(" [type { "," type }] ")" "->" type [effect_row]
effect_row     = effect_label { "," effect_label }
effect_label   = "pure" | "io" | "async" | "stm" | declared_effect_name
```

消歧规则：

- `->` 后首先按单个 `type` 生产式解析返回类型；多元返回必须写成 `(T, U)`，不能依赖逗号区分返回类型与效果行。
- 返回类型之后只接受已注册效果标签；内置标签 `pure`/`io`/`async`/`stm` 为保留字，自定义标签必须由 `effect` 声明并在模块预扫描中注册。
- 效果标签与类型声明名共享同一声明命名空间且互斥：同一模块不能同时声明 `effect Foo` 与 `struct Foo`、`enum Foo`、`type Foo` 或 `trait Foo`；导入后的可见名冲突同样编译期拒绝。
- `pure` 不能与其它标签组合；省略效果行等价于显式 `pure`。
- 标签顺序无关、自动去重；重复标签幂等。
- 函数类型箭头携带效果行；调用点并入调用方残差行。

示例：

```text
fn f(x: T) -> U io
fn g(x: T) -> U io, async
fn tuple_result(x: T) -> (U, V) io, async
fn tensor_result(x: T) -> Tensor<DType, Shape, Device> io
fn pure_fn(x: T) -> int
fn explicit_pure(x: T) -> int pure
let callback: fn(int) -> int io
```

效果来源：

- `channel`、TCP/TLS、`process_group` 等 fiber 挂起方法贡献 `async`。
- 文件、网络、进程等 I/O 贡献 `io`。
- 标准库事务原语贡献 `stm` 效果标签。
- lint 的污点判定读取效果行与显式 taint 信息，不把 fiber 挂起隐藏在无类型副作用中。

## 8. 模块系统与编译期宏

### 8.1 ModuleGraph

- `mod`/`use` 在编译期解析为 `ModuleId` 与显式依赖图。
- 文件路径、内嵌标准库、虚拟模块和测试源码统一作为 source provider。
- ModuleGraph 负责循环依赖、重复模块、可见性、导出签名和声明化规则诊断。
- 所有 `mod`/`use` 模块依赖必须在编译期由 ModuleGraph 解析并预编译；运行期只消费预编译模块程序，不重新读取或编译模块源码。`mora build`、bundle 与 `.morac` 必须保持零源码执行。
- 删除 `SourceCompiler`、未预编译模块依赖、`eval`/REPL 动态源码编译与运行期 `quote`/`read`/`quasiquote`；REPL CLI 入口与 helper 一并删除，不保留“预编译交互控制台”替代形态；runtime 唯一入口为预编译 `ControlProgram` v7。
- 库模块顶层只允许声明（私有或 `pub`）与 `pub` 导出的编译期常量；私有顶层 `let`/`let mut`、非 `pub` 顶层常量与入口 `fn main` 禁止。违规在编译期拒绝，模块体不执行；旧 `import`/`export`/`task main` 判定同步迁移为 `mod`/`use`/`pub`/`fn main`。

### 8.2 编译期卫生宏

- 宏在 Owned HIR 上展开，不重新解析 CST 文本；`quote`/`quasiquote` 仅作为宏模板语法，不产生运行期 `Code` 值。
- 宏模板使用独立节点表示，参数占位在展开时替换。
- `gensym` 与 `MacroScopeSet` 保证定义者/调用者作用域卫生。
- `ExpansionTable` 保存调用点与模板定义点双位置及嵌套 backtrace。
- 展开后的 NodeId 全局唯一；同 Span 多 NodeId 不允许碰撞。
- 设置递归展开上限，超限产生结构化诊断。
- 移除运行期宏调用语义，不保留双轨；语言级运行期 `macroexpand` 一并移除，编译期展开对用户隐式，LSP 可提供展开预览查询。

## 9. LSP

- CST 增量重解析；HIR 与类型检查全量确定性重建。
- 生产入口 fail-closed；LSP 使用独立 partial 分析模式。
- LSP 只读 `AnalysisSnapshot` 与 `Diagnostic`，请求期不重新解析/推断。
- LSP 可依赖 `common` 的中立 `Diagnostic`、JSON、source、version 与 builtin metadata 契约；补全、hover、跳转、引用、重命名、语义高亮消费中立分析 API。
- LSP 禁止依赖 `runtime`、`value`、`flow` 与 `error`；不得通过 re-export 绕过该边界。
- 重命名改为作用域感知，坐标统一到唯一位置转换入口。

## 10. Lowering 与字节码

- `lower_typed` 消费 `TypedHirProgram` 与 `common` 中的结构化 `TypeckResults`，失败返回 `LoweringError`。
- 数值转换、方法解析、Tensor 形状/设备、效果行、宏展开来源必须由结论驱动。
- 不允许 lowering 通过字符串名字猜测、动态回退或静默降级掩盖类型结论缺失。
- MIR 结构校验 `verify_program` 返回 `VerifyError`；`MORABC02` 的 `encode_package`/`decode_package` 返回 `CodecError`，不得使用 `MoraResult`。
- `MORABC02` 升为 v8（经 Phase 6 OD-2 Option A 修订，继 v7 之后将 `GlobalMeta` 与 `CompiledPattern` 符号统一为 `SymbolId`）；旧版本（含 v6、v7）在解码前明确拒绝，不保留旧解码分支。
- 新字节码载荷记录必要的类型/方法/转换计划，运行期仍只执行 `ControlProgram`。
- `let mut` 降低为可变局部槽；重新赋值使用 `StoreLocal`，不重新绑定符号身份。Perceus/FBIP 仅在旧值已死且唯一所有权时复用存储，不得破坏别名或控制流合并。
- `preserve_globals_at_exit` 随 `compile_eval_source`/REPL 一并删除：移除 `ControlProgram` 字段、codec 往返字段、liveness/opt 消费分支与相关测试，不保留无生产者开关。

## 11. 备选方案

### 11.1 两层前端 + 单体 typeck

保留 CST/HIR 两层，typeck 作为单一大型模块内部按文件拆分。优点是迁移简单；缺点是 typeck 仍容易成为三万行级热点，规则边界和依赖治理不足。未采用。

### 11.2 查询式类型检查

在 HIR 上构建按需查询引擎，类型、方法、效果和形状均为可缓存查询。优点是增量 LSP 潜力最好；缺点是缓存失效、诊断顺序和确定性复杂度过高。未采用。

### 11.3 局部修补现状

不重写总体架构，只修复已确认缺陷。优点是短期改动小；缺点是会继续复制规则、固化测试快照并保留类型检查与 lowering 断链。未采用。

## 12. 后果

### 12.1 收益

- 类型检查、lowering 与 LSP 使用同一套稳定结论。
- `any`、`Unknown` 与 `Type::Error` 的边界可审计，静态错误不再静默降级。
- 规则按领域分模块，单一事实源和依赖方向可被守卫强制。
- 新语法、模块图、卫生宏、Result 错误模型和效果行形成一致契约。
- 为后续类型驱动优化、单态化和 AI-native 静态特化建立地基。

### 12.2 成本

- 需要一次性迁移大量 `.mora` 语料、Rust 测试和编辑器语法。
- 新类型系统与诊断模型需要完整单元测试和端到端矩阵。
- 单次 cutover 风险高，必须先建立探针门禁、迁移器和验收基线。
- 编译性能可能在过渡期波动，需要用 TypeArena 与基准控制回归。

### 12.3 公开 API、CLI 与数据表示破坏性变更

| 项目 | 变更 | 迁移路径 |
|---|---|---|
| `SourceCompiler`、`SourceCompileMode` | 删除类型 | 动态代码测试改为预编译形态或登记删除 |
| `with_source_compiler`（两处） | 删除方法 | 移除宿主源码编译器注入 |
| `execute_program_with_compiler`、`run_main_task_with_compiler` | 删除入口 | 改用预编译 `execute_program` / `run_main_task` |
| `run_repl`、`run_repl_with`、`repl_input_is_complete`、`strip_repl_literals`、`--repl` | 整条删除 | 无替代入口 |
| `compile_repl_chunk`、`compile_eval_source` | 删除 | 无替代入口 |
| `Value::Code` | 删除变体与显示/序列化分支 | 仅保留编译期宏模板表示 |
| `preserve_globals_at_exit` | 删除字段、codec 载荷与 liveness/opt 分支 | 无替代开关 |
| `compile_source`、`check_source`、`lower_typed`、`verify_program`、`encode_package`/`decode_package` | 错误通道从 `MoraResult` 或含 `MoraError` 的聚合错误统一改为 §4.2 中立领域错误 | 调用方直接匹配领域错误；仅在 `app` composition root 投影为 `MoraError`/CLI 输出；不保留旧签名、re-export 或双轨错误 API |
| `mora::value`、`mora::flow`、`mora::migrate`、`mora::typeck::macros` | 分别迁到 `mora::runtime::value`、`mora::runtime::value_ops`、`mora::pipeline::migrate`、`mora::r#macro` | 直接迁移 import 路径；crate root 不保留兼容 re-export |

## 13. 规范级完成不变量

本 ADR 不冻结实施分期、测试数量或性能数值；这些属于 Descriptive 迁移计划。以下不变量是 Normative 完成标准：

### 13.1 阶段模型与守卫映射

- `CURRENT_PHASE` 保持唯一值 `cutover`；R0–R5 是 cutover 内的执行子阶段，不写入 `Allow.phase`。
- `ALLOW` 保持为空；不得为 R0–R5 登记临时豁免或兼容分支。
- `CUTOVER_COMPLETE = true` 表示既有 C2d 结构收口基线，不表示本重写进度；R0–R5 进度只记录在 Descriptive 迁移计划。
- 本重写的完成判据是 §13 不变量与迁移计划 A1–A12。
- R5 必须在单一变更集内完成新栈接线、旧路径删除、守卫翻转、字节码 v7 与相位机制退役；`CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE` 一并删除，§3.1 完整逻辑层白名单、无 `SourceCompiler`、v7 拒绝旧版等永久结构断言折叠为 `core_architecture_guard` 的常驻断言。
  - **已登记执行偏离（2026-12-14）**：实际实施中 R5-4 Step 0 的交互式 rebase 未获授权，因此 R5 切面与后续收敛作为多个有序提交落入 `main`——切面提交 `e5a7aa4`（R5-1 v7）、`cdb4ac9`/`1cd8abe`/`83f7083`（R5-2 单次生产切换）、`01475ee`（R5-3 相位退役），以及其后完成的依赖白名单收敛与收口提交 `f3676ab`、`3d97116`、`8d05894`、`51e623c`、`df7569d`。由于这些提交已进入已发布的 `main` 历史，按仓库不可改写已发布历史原则保留多提交轨迹，不回溯压平；下述 §13.1 全部 12 项永久结构不变量在当前 `main` 上已完整成立并由常驻守卫强制执行。

1. 所有静态可判定错误在编译期拒绝，不得以运行期兜底或隐式降级掩盖。
2. `TypeckResults` 位于 `common`，由 `typeck` 生产、`mir/lower` 强制消费；结论缺失必须 fail closed。
3. `any` 仅显式出现；`Unknown` 与 `Type::Error` 仅作内部恢复值，不得进入公共签名或 LSP。
4. 编译期卫生宏是唯一宏语义，运行期宏与语言级 `macroexpand` 不得保留。
5. 所有 `mod`/`use` 模块依赖 在编译期 ModuleGraph 闭合；运行期只消费预编译模块，源码读取次数为 0。
6. `MORABC02` v8（经 Phase 6 OD-2 Option A 修订，由 v7 升级以消除 `GlobalMeta`/`CompiledPattern` 裸符号字符串）拒绝旧版本（含 v6/v7），不保留兼容解码分支。
7. 旧 lexer、parser、typeck、formatter 与运行期宏在 cutover 时删除，不保留双轨生产入口。
8. `SourceCompiler`、`eval`/REPL 动态源码编译、运行期 `quote`/`read`/`quasiquote` 与未预编译模块依赖全部删除；REPL CLI 与 helper 不保留。
9. `Value::Code` 与 `preserve_globals_at_exit` 全部删除，不保留无生产者数据表示或死开关。
10. 所有生产 Rust 文件必须映射到 §3.1 的唯一逻辑层；未知逻辑层、未列出的逻辑边与生产代码到 `test_support` 的依赖全部 fail closed，逻辑层 DAG 必须无环。
11. 编译器、MIR 与 codec 公共入口统一返回 §4.2 中立领域错误；`MoraError` 仅在运行期/I/O/CLI 边界使用，领域错误到 `MoraError` 的投影只发生在 `app`，不得保留兼容 re-export 或双轨错误 API。
12. `value`/`flow` 始终是 runtime 内部物理模块；在 runtime 子层契约与完整邻接表被 Accepted 前，守卫只证明 §3.1 逻辑层无环与显式 runtime 边界，不得宣称 runtime 模块级 DAG 已证明。

## 14. 与既有计划的关系

- [`defect-remediation-plan.md`](../defect-remediation-plan.md)：旧 S0–S3 场景包映射到迁移计划 R0–R2，R2 是第一条端到端验收切片；D4/D5 旧决策由本 ADR 替代；其余条目按新阶段模型重新排期，不得作为独立规范来源。
- [`p6_v0113_master_plan.md`](../p6_v0113_master_plan.md)：P6-4/P6-5 中类型结论侧表与宏工作并入本决策；其它 P6 能力保留，但必须围绕新前端重新安排接口与验收。
- [`tree_architecture_design_plan.md`](../tree_architecture_design_plan.md)：CST/HIR/LSP 不变量由本 ADR 吸收；该文档继续作为 Descriptive 历史与现状输入，不独立批准前端方案。
- [`library-declaration-only.md`](library-declaration-only.md)：保留库模块声明化政策，语法判定迁移到 `mod`/`use`/`pub`/`fn main`，删除动态模块依赖路径。
- [`mora-spec.md`](../mora-spec.md) §1.1 与 [`influences.md`](../influences.md)：移除“运行期同像性”设计目标；编译期卫生宏作为独立元编程能力保留，不再以 `eval`/`quote`/`read`/`quasiquote`/运行期 macro 作为支柱。
- [`architecture-diagram.md`](../architecture-diagram.md)：只记录当前实现；cutover 后更新 `Last verified commit`，不用于批准或否决本 ADR。
- [`frontend-type-system-rewrite-migration-plan.md`](../frontend-type-system-rewrite-migration-plan.md)：记录分期、基线、验收矩阵与执行状态；与本 ADR 冲突时以本 ADR 为准。

## 15. Test reclassification

1. 所有测试必须按 `docs/decisions/agent-context-authority.md` §4 登记分类；新测试不得默认归为 Contract。
2. Contract 测试只有在对应契约未变时才能阻止行为变更；本 ADR 改变契约时，必须在同一变更中同步改写测试与分类。
3. Characterization 与 Known-defect 不得阻止正确修复；修复后应删除、改写或升级为 Regression/Contract。
4. 不得通过删除测试、放宽断言或保留兼容快照制造“全绿”；故意行为变更必须记录迁移理由与替代断言。
5. 缺陷探针 manifest 的分类与 Rust 测试分类分开管理；probe 转门禁时必须同时登记两者。
6. 迁移计划中的测试数量与性能基线是 Descriptive 快照，不构成 Contract；验收时不得因基线数字变化而拒绝正确实现，也不得用实现变慢来改写基线。
7. 删除 `eval`、运行期代码数据或未预编译模块依赖 语义时，受影响测试必须迁移为预编译形态，或在迁移 manifest 中逐条登记删除原因；不得静默消失。

## 16. 必须同步改的守卫与文档

以下条目在 cutover 前必须逐项处理；不适用项必须写明理由，不得静默跳过。

### 16.1 规范与决策文档

- [x] `docs/mora-spec.md`：同步语法 v2、效果行文法、数值 Result、ModuleGraph、卫生宏、诊断与 v7；删除 `eval` 与运行期代码数据语义。
- [x] `docs/mora-spec.md` §1.1、§11.7、§14 与 `docs/influences.md`：移除运行期同像性设计目标，编译期卫生宏单独立项。
- [x] `docs/core-kernel-contract.md`：按本 ADR §3.1 完整白名单与 §4.2 中立错误签名更新管线、锁死签名、依赖方向、`TypeckResults` home、字节码与删除清单；删除 `SourceCompiler` 与未预编译模块依赖路径；写入 R0–R5 子阶段映射，并在 R5 删除 `CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE` 相位机制。
- [x] `docs/decisions/macro-expansion-phase.md`：标记为 Superseded by `ADR-frontend-type-system-rewrite`，移除运行期宏作为现行契约的表述。
- [x] `docs/decisions/strong-typing-policy.md`：修订 dict 未知方法豁免与显式 `as` 条款。
- [x] `docs/decisions/library-declaration-only.md`：保留声明化政策，迁移 `mod`/`use`/`pub`/`fn main` 判定并纳入 ModuleGraph。
- [x] `docs/defect-remediation-plan.md`：标记 D4/D5 被替代，把 S0–S3 场景包映射到 R0–R2 并更新后续 ADR 清单。
- [x] `docs/p6_v0113_master_plan.md`：合并 P6-4/P6-5 相关前端工作，删除运行期宏双轨规划。
- [x] `docs/tree_architecture_design_plan.md`：标注已被本 ADR 吸收的决策与仍需保留的 Descriptive 历史。
- [x] `docs/std-library-spec.md`：按新模块/语法/错误模型修订受影响的库规范条款。
- [x] `docs/architecture-diagram.md`：cutover 后更新模块图与 `Last verified commit`。
- [x] `docs/README.md`：增加本 ADR 与 Descriptive 迁移计划索引。
- [x] `docs/influences.md`：删除「REPL 驱动开发 / `mora --repl`」整行。
- [x] `docs/mora-spec.md` §19：删除 `mora --repl` 工具链示例。
- [x] `README.md`：删除 CLI 示例中的 `mora --repl` 与架构清单中的 `repl.rs`，更新受语法变更影响的快速开始。
- [x] `CHANGELOG.md`：只新增本次不兼容变更、迁移器与 v7 拒绝策略条目；不得改写既有历史条目。

### 16.2 守卫与测试

- [x] `src/runtime/core.rs`、`src/runtime/vm/{engine,builtins,continuation}.rs`、`src/cli/mod.rs`、`src/pipeline.rs`：删除 `SourceCompiler`、`eval` 动态编译、未预编译模块依赖回退与运行期代码数据 builtin。
- [x] `src/cli/repl.rs`、`src/cli/mod.rs` 的 `--repl` 入口、`src/pipeline.rs` 的 `compile_repl_chunk`/`compile_eval_source`：整条删除 REPL 与 helper，不留替代外壳。
- [x] `src/value/display.rs` 与 `src/value/**`：删除 `Value::Code` 变体、显示/序列化/构造分支及对应测试。
- [x] `src/mir/control/codec/{mod,encode,decode}.rs`：将 `BYTECODE_VERSION` 升为 7，更新载荷布局、校验与旧版本拒绝路径。
- [x] `tests/core_architecture_guard.rs` 的 `BYTECODE_VERSION` 第二份常量：同步升为 7，并与 codec 常量增加一致性断言。
- [x] `src/mir/control/liveness.rs`、`src/mir/control/opt.rs`、`src/mir/control/codec/**` 与 `ControlProgram` 定义：删除 `preserve_globals_at_exit` 字段、往返载荷和全部分支。
- [x] `tests/p6_perceus_fbip_reuse.rs`：删除 `chunk.preserve_globals_at_exit` / `!script.preserve_globals_at_exit` 断言并迁移到新所有权语义。
- [x] `tests/unit_stmt_regfile.rs`：移除 `ControlProgram` 构造中的 `preserve_globals_at_exit` 字段。
- [x] `src/test_support.rs`：更新 `placeholder_control`，不再构造该字段。
- [x] R0 交付迁移计划 §3.9 的 R5 守卫形态预演清单，明确删除、保留与新增断言。（已交付：`docs/superpowers/plans/2026-12-04-r5-guard-shape.md` 与迁移计划 §3.9。）
- [x] `tests/core_architecture_guard.rs`：以 §3.1 完整逻辑层白名单替换依赖禁止边，覆盖 `crate::`/`mora::`、raw identifier、生产文件 total mapping、未知层、未列边、逻辑环与生产 `test_support` 依赖；同步 §4.2 API 签名、`TypeckResults` home、宏单轨、v7 与旧栈删除断言；phase 常量/ALLOW/完成判据已删除并改写为常驻结构断言。
- [x] `tests/conformance_matrix.rs` 与 `tests/conformance/*.mora`：迁移 10 个范式到新语法，删除 `SourceCompiler` 注入并改为预编译模块，增加结论消费断言。（10 枚 fixture 全部通过生产 `infer_program` + `elaborate` 零诊断与全节点覆盖、`expr_types` 及专项结论表缺失 fail-closed 断言、剥离 `SyntaxKind::Comment` 后的代码记号校验、生产 `compile_source` 预编译模块闭包的 v7 VM 实测与 `CachedDocumentTree`/零重解析 LSP 断言，60/60 全六段断言通过、0 过渡段、0 跳过段。）
- [x] `tests/test_classification.json`：登记新测试并重新分类受契约变更影响的旧测试。
- [x] `tests/frontend_rewrite_test_migration.json` 与 A10 守卫：按迁移计划 §4.1/§4.3 登记测试删除/迁移，断言登记数等于基线差值且原因非空（2026-12-14 已按 §4.3 规则 5 完成 R5 后一次性正式重置并接入实时仓库对账）。
- [x] `tests/agent_context_authority.rs`：增加 Accepted ADR / Descriptive 计划分离与文档状态守卫。（已覆盖 `ADR-frontend-type-system-rewrite` / 迁移计划分离、可满足的 40-hex 祖先提交戳校验与架构白名单表一致断言。）
- [x] `tests/doc_link_hygiene.rs`：覆盖新 ADR、迁移计划与更新后的本地链接。（已覆盖 `FRONTEND_ADR`、`MIGRATION_PLAN`、`DOCS_INDEX` 本地链接与 `active_docs_source_links_exist`。）
- [x] `tests/cst_format.rs`、`tests/hir_identity.rs`、`tests/hir_incremental.rs`：覆盖新 CST/HIR 身份、无损与增量不变量。（冲突裁决与闭环：按本 ADR §3/§9 规范决策，仅 CST 增量重解析、HIR 与类型检查采用全量确定性重建，源码树 `src/hir/` 与 `src/lsp/document.rs` 无 HIR 增量路径，因此不创建名不副实的字面文件 `tests/hir_incremental.rs`；A5 真实不变量已由 `tests/cst_format.rs`、`tests/cst_format_v2.rs`、`tests/cst_incremental.rs`、`tests/hir_identity.rs`、`tests/hir_identity_v2.rs`、`tests/hir_clone.rs` 与 `tests/lsp_incremental.rs` 完整覆盖，并已同步对齐迁移计划 §4.1 A5 行。）
- [x] `tests/strong_typing.rs`、`tests/type_soundness.rs`：迁移静态拒绝、Unknown/Error、dict、数值与效果行用例。（两文件已迁至 v2 并通过，并与 `numeric_cast_result`、`dict_index_nullable`、`effect_row_spec`、`any_policy` 配套覆盖。）
- [x] `tests/defect_probe_gates.rs` 与 `tests/fixtures/defect_probes/manifest.json`：70 个探针分层门禁化。（70 枚 fixture 与 70 条分类 manifest 逐条门禁通过。）
- [x] `tests/lowering_typed_results.rs`：证明关键类型结论被消费，缺失时 fail closed。（25 项 Contract 测试验证方法/trait/效果/Tensor/常量/内建证据消费与篡改 fail closed。）
- [x] `tests/macro_hygiene.rs`、`tests/module_graph.rs`、`tests/bytecode_v7.rs`、`tests/lsp_incremental.rs`、`tests/lsp_no_reparse.rs`：新增对应契约测试。（5 个测试文件均已落地分类并通过。）
- [x] `tests/library_module_rules.rs`：增加库模块 HIR 顶层节点白名单断言；允许私有/`pub` 声明与 `pub` 编译期常量，拒绝私有 `let`/`let mut`、非 `pub` 常量与 `fn main`。（11 项 Contract 测试全部覆盖。）
- [x] `tests/runtime_precompiled_only.rs`：覆盖所有 `mod`/`use` 模块依赖编译期闭合、运行期零源码读取，以及 `SourceCompiler`/`eval`/运行期代码数据入口不存在。（8 项 Contract 测试全部覆盖。）
- [x] `tests/e2e*.rs`、`tests/*eval*.rs`、`tests/*quasiquote*.rs` 与对应 fixtures：按迁移 manifest 改为预编译形态或逐条登记删除。（`tests/diag_eval.rs` 已删除，其余相关测试已迁移，全部 34 项 eval/repl 删除已登记在 A10 台账。）
- [x] `tests/p6_struct_layout_and_result.rs` 及其它硬编码 v6 的测试：迁移到 v7 fixture，保留旧版本拒绝断言。（`p6_struct_layout_and_result.rs` 已迁至 v7，`tests/bytecode_v7.rs` 保留 checksum-valid v6 拒绝断言。）
- [x] `std/manifest.json`：如能力或模块承诺变化，同步声明与验证提交。（已将 `json` 库 `bridge` 修正为当前宿主实现路径 `src/common/json/` 与 `src/runtime/value/json.rs`，重写 `std_json` 的 `degrade`/`why`/`bridge` 以准确描述 `#[tag(json = "...")]` 字段元数据与 `json_encode_tagged`/`json_decode_tagged` 运行时字典契约，同步修正 `std/json.mora` 与 `std/mcp.mora` 中过时的 `@tag` 注释并在 `conformance.review` 登记重写后验证提交 `023e8eb1dbdc2505fcf625cd56589d619b384a5f`；`tests/std_library_conformance.rs`、`std_library_format.rs` 与 `std_library_tiers.rs` 全通过。）

## 17. §0.5 实施前自检

1. **能否从底层原语推导完整语义？** 是。身份、类型、效果、模块、诊断和结论数据均先建立中立契约。
2. **能否不做兼容层迁移调用点？** 是。采用自动迁移器与直接 cutover，不保留旧语法/API/字节码桥。
3. **是否覆盖完整状态？** 部分。已识别状态——生产 fail-closed、LSP partial、Unknown/Error 毒化、宏展开递归上限、模块循环与字节码版本拒绝——均有明确路径；但不声称穷尽所有未知状态，未识别输入必须 fail closed 或进入 partial 恢复，不得静默通过。
4. **是否符合 functional/AI-native 范式？** 是。双向类型检查、HM 泛化、效果行、Tensor/Device/Shape 静态规则与类型驱动 lowering 均服务该定位。
5. **是否提供类型系统级保证？** 部分，且边界明确。静态可判定错误、Result 转换、可空下标、形状/效果/宏卫生与 lowering 结论契约由类型系统和编译期门禁保证；`to_int`/`to_float` 的外部输入风险仅由 lint 警告缓解，不属于类型保证；`any` 是用户显式选择的动态契约，也不纳入静态正确性保证。
6. **是否避免未来重做钩子？** 是。旧栈最终删除，不保留双轨、兼容分支或占位实现。

## 18. §6 五项说明

1. **潜在风险**：范围大、迁移面广、单次 cutover 可能放大回归。
2. **降低长期影响**：先建立中立契约与分层门禁，再按垂直切片迁移；旧实现最终删除，避免长期双轨。
3. **不兼容变更与迁移**：语法、模块、错误、宏、字节码均 breaking；REPL、动态代码公开 API、`Value::Code` 与 `preserve_globals_at_exit` 的删除清单见 §12.3。使用自动迁移器、编译器诊断和 CHANGELOG 明确迁移路径。
4. **测试更新与验证**：全量迁移单元/集成/conformance/LSP/探针测试，执行 check、fmt、clippy、all-targets 与性能基线。
5. **现阶段成本与未来收益**：前期设计和迁移成本高；长期获得可审计类型系统、稳定工具链和 AI-native 类型驱动后端地基。
