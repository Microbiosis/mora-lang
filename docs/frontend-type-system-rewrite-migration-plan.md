# 前端与类型系统重写迁移计划

**Status**: Descriptive（实施计划，非契约）

**Last verified commit**: `912013f319bbf5d5985f82a3d7095c82a66f5e5f`

**Decision**: [ADR-frontend-type-system-rewrite](decisions/frontend-type-system-rewrite.md)

**Date**: 2026-12-04

> 本文件记录分期、基线、验收矩阵与执行状态，随实施更新，不创造语言或架构契约。规范冲突以 Accepted ADR、`docs/mora-spec.md` 与 `docs/core-kernel-contract.md` 为准。

## 1. 定位与范围

本计划执行 [ADR-frontend-type-system-rewrite](decisions/frontend-type-system-rewrite.md)。重写范围、非目标与规范级完成不变量以 ADR §2、§13 为准，本文件不重复定义；这里只记录实施顺序、基线、验收与状态。

## 2. 钉桩基线

| 项目 | 钉桩值 |
|---|---|
| Base commit | `31f481402081e9bfb46c610f456c04255259ebce` |
| Tree state | 该 commit 的干净 checkout；`git status --porcelain` 必须为空 |
| 全量测试 | `cargo test --all-targets -j 2 --no-fail-fast`：记录 A 为 270 成功 target / 1 失败 target（2172 passed / 1 failed / 1 ignored）；记录 B 为 271 targets / 2173 passed / 0 failed / 1 ignored，wall 258.554s。差异仅限 `fs_confined_blocks_symlink_junction_and_dangling_target_escape`，按 §2.1 处理。 |
| release 构建 | 干净 `CARGO_TARGET_DIR` 下 `cargo build --release --bin mora`：30.253s；峰值工作集 1,760,985,088 bytes |
| 工具链 | `rustc 1.100.0 (0ef1bc386 2026-11-09)`；`cargo 1.100.0 (3acc79c0c 2026-11-05)`；`x86_64-pc-windows-msvc` |
| 硬件 / OS | AMD Ryzen 9 8945HX，32 logical cores，34,142,187,520 bytes RAM；Windows 11 `10.0.26300` |

基线只使用不可变 commit，不使用未提交 staged patch 或脏工作区。此前的 62 文件暂存树是历史工作快照，不属于验收基线；如因环境变化重测，必须记录新 commit、工具链、硬件与原始日志，不得覆盖旧基线。

### 2.1 基线异常登记

| 记录 | 结果 | 说明 |
|---|---|---|
| A | 2172 passed / 1 failed / 1 ignored | `fs_confined_blocks_symlink_junction_and_dangling_target_escape` 在 Windows `mklink /J` 路径解析失败 |
| B | 2173 passed / 0 failed / 1 ignored | 同一干净 commit 重跑通过 |

该用例登记为**环境相关 flaky**，不是 Contract，也不是可忽略失败。R0 必须将其稳定化或显式平台门禁化；在关闭前，它不得作为“基线全绿”证据，A10 不得把含该失败的运行判为通过。

基线复现命令：

```text
git rev-parse HEAD
git status --porcelain
cargo build --release --bin mora
cargo test --all-targets -j 2 --no-fail-fast
```

## 3. 阶段模型

### 3.0 与核心守卫的映射

| 守卫概念 | 本计划中的含义 |
|---|---|
| `CURRENT_PHASE = cutover` | 唯一合法 phase；R0–R5 不引入新 phase 值 |
| `ALLOW = []` | 始终为空；不为 R0–R5 登记临时豁免 |
| `CUTOVER_COMPLETE = true` | 既有 C2d 基线状态，不是 R0–R5 进度 |
| R0–R5 | cutover 内的执行子阶段，只记录在本 Descriptive 计划 |
| R5 收口 | 单一变更集内完成新栈接线、旧路径删除、守卫翻转、v7、文档提交戳与相位机制退役 |
| R5 相位退役 | 删除 `CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE`；永久结构断言折叠为 `core_architecture_guard` 常驻断言 |

### 3.1 R0：基线、探针与迁移器

- 冻结干净 commit 基线与环境记录。
- 建立 70 个缺陷探针 manifest 与分层门禁。
- 实现旧语法到新语法的机械迁移器雏形。
- 建立测试分类迁移清单。
- 交付 §3.9 的 R5 守卫形态预演清单，明确删除、保留与新增断言。

### 3.2 R1：核心前端契约

- `SourceId`/`ModuleId`/`NodeId`/`TypeId`/`SymbolId`。
- 单一 lexer、Red-Green CST、容错 parser、增量重解析。
- Owned HIR、`TypeAst`、attributes、结构化 `Diagnostic`。
- 语法 v2 的词法、语法与 formatter 保真。

### 3.3 R2：类型系统与 lowering 垂直切片

- 双向类型检查 + HM 泛化、`TypeArena`。
- `common::TypeckResults` 与 `TypedHirProgram`。
- lowering 强制消费结论并 fail closed。
- 交付 S0–S3 场景包：标签、数值 Result、`to_int/to_float` lint、fmt、dict、负维度。
- 这是第一条端到端验收切片。

### 3.4 R3：模块、宏与高级类型语义

- ModuleGraph 与编译期卫生宏。
- trait/effect/模块高级语义。
- 删除 `SourceCompiler`、`eval`/REPL、未预编译模块依赖、运行期代码数据 builtin、`Value::Code` 与 `preserve_globals_at_exit`；runtime 仅消费预编译 `ControlProgram` v7。
- 实证范围：`std/**.mora`、`examples/`、`tests/conformance/` 对 `eval`/`quote`/`quasiquote` 的命中为 0；本次删除不迁移 `.mora` 语料，主要影响 Rust 测试与公开 API。

### 3.5 R4：AI-native 规则、LSP 与标准库

- Tensor/DType/Shape/Device 规则完整接入。
- LSP 全功能、增量确定性与坐标映射。
- `std/`、`examples/`、conformance 全量迁移。

### 3.6 R5：单次 cutover 与 v7

- 迁移剩余测试与工具链。
- 切换生产入口，删除旧 lexer/parser/typeck/formatter/运行期宏、`SourceCompiler`/动态代码 builtin、REPL、`Value::Code` 与 `preserve_globals_at_exit`。
- `MORABC02` v7 与旧版本拒绝。
- 在同一变更集内删除 `CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE` 相位机制；守卫测试从相位断言改写为依赖方向、无 `SourceCompiler`、v7 拒绝旧版等常驻结构断言。
- 全量门禁、性能基线与文档提交戳收口。

### 3.7 旧 S0–S3 的映射

| 旧阶段 | 新阶段 | 说明 |
|---|---|---|
| S0 探针门禁 | R0 | 保留 70 探针分层验收，不再作为独立总阶段 |
| S1 解析器/标签/数值 | R1 + R2 | 语法与标签在 R1，数值类型结论和 lowering 在 R2 |
| S2 格式化语义保持 | R1 + R2 | CST/formatter 在 R1，运行 stdout/exit 对拍在 R2 |
| S3 dict/未知方法/负维度 | R2 | 作为 R2 类型健全性场景包 |

### 3.8 cutover 约束

- 开发期可存在尚未接线的独立新模块，但生产入口始终只有一条。
- cutover 时旧实现全部删除，不保留双轨生产入口。
- 核心文件保持单文件有效行 ≤2000；runtime/value 只降不增。

### 3.9 R5 守卫形态预演清单（R0 交付）

R0 必须把 R5 后的守卫形态写成可执行清单；R5 在同一变更集内逐项验收。R0 交付见 [`2026-12-04-r5-guard-shape.md`](superpowers/plans/2026-12-04-r5-guard-shape.md)。

**删除的相位断言与常量**

- [ ] 删除 `CURRENT_PHASE`、`ALLOW`、`CUTOVER_COMPLETE` 及 `allow_list_only_contains_cutover_entries`。
- [ ] 删除契约头与 §1.1 中的 phase/ALLOW/完成态叙述。
- [ ] 删除只为相位迁移服务的临时分支与过期 ALLOW 检查。

**保留或新增的常驻结构断言**

- [ ] 依赖方向无环，`common → error`、`mir → typeck`、`runtime → syntax/hir/typeck/pipeline` 等禁止边为 0。
- [ ] `TypeckResults` 唯一 home 在 `src/common/`；`typeck` 生产、`mir/lower` 消费，结论缺失 fail closed。
- [ ] 编译期卫生宏单轨；运行期宏、`macroexpand`、`eval`、`quote`/`read`/`quasiquote`、`Value::Code` 与 REPL 入口为 0。
- [ ] 所有 `mod`/`use` 模块依赖编译期闭合；runtime 仅消费预编译 `ControlProgram`，无 `SourceCompiler`。
- [ ] `preserve_globals_at_exit` 字段、codec 载荷与 liveness/opt 分支为 0。
- [ ] 库模块 HIR 顶层白名单：允许私有/`pub` 声明与 `pub` 编译期常量，拒绝私有 `let`/`let mut`、非 `pub` 常量与 `fn main`。
- [ ] `BYTECODE_VERSION` 在 codec 与守卫中均为 7，并有一致性断言；v6 fixture 被拒绝。
- [ ] 旧栈路径/符号删除台账保持严格 0。
- [ ] 测试迁移 manifest 满足 §4.1，登记数等于基线差值且原因非空。

**同一变更集的文本与产物断言**

- [ ] `docs/core-kernel-contract.md` 的新签名、章节、依赖矩阵与删除清单被守卫逐字读取通过。
- [ ] `docs/architecture-diagram.md` 的 `Last verified commit` 与 HEAD 一致。
- [ ] codec、守卫、契约、CHANGELOG 与测试分类在同一变更集内更新，无中间态。

## 4. 验收矩阵

下表中的测试文件都是交付物；验收时文件缺失即失败。每条判据必须同时满足“通过条件”，并可按“反证条件”构造失败。

| ID | 判据 | 验证入口 | 通过条件 | 反证条件 |
|---|---|---|---|---|
| A1 | 70 个缺陷探针分层门禁 | `tests/defect_probe_gates.rs` + `tests/fixtures/defect_probes/manifest.json` | manifest 恰好 70 条，每条有分类、平台、预期退出码、诊断码与 span；实际结果逐条匹配 | 任一条未分类、缺失 manifest 字段、退出码/诊断码/span 不匹配 |
| A2 | 静态错误编译期拒绝 | `tests/defect_probe_gates.rs`、`tests/strong_typing.rs`、`tests/type_soundness.rs` | 所有 `expect=compile_error` 探针 exit 2；`expect=runtime_error` exit 1；`expect=success` exit 0 | 任一静态探针 exit 0/1，或动态探针被错误地静态拒绝 |
| A3 | 类型结论被 lowering 消费 | `tests/core_architecture_guard.rs`、`tests/lowering_typed_results.rs` | `mir/lower` 中 `crate::typeck` 引用为 0；每类关键结论至少一个生产者与一个消费者；删除/篡改结论时 lowering fail closed | 出现零消费结论表、动态名字回退、静默降级或结论缺失仍生成 `ControlProgram` |
| A4 | `any`/`Unknown`/`Type::Error` 边界 | `tests/any_policy.rs`、`src/**` census | 干净 commit `31f481402081e9bfb46c610f456c04255259ebce` 上 `Type::Any` 基线 301 处 / 46 文件（排除 5 个 `*tests.rs` 后 267 处 / 41 文件）全部有显式契约/缺口修复分类；隐式 Any 插入点为 0；公共签名与 LSP 快照中 Unknown/Error 为 0 | 任一未审计 Any、隐式降级点、公开 Unknown/Error 或模块密度 lint 失效 |
| A5 | CST/HIR 不变量 | `tests/cst_format.rs`、`tests/hir_identity.rs`、`tests/hir_incremental.rs` | 全语料 lossless roundtrip 与 fmt 幂等；NodeId 全局唯一；HIR 不实现 Clone；增量重解析只重建受影响 CST 节点 | 任一 token 丢失、fmt 二次输出不同、NodeId 重复或未变更节点被重建 |
| A6 | 编译期卫生宏与无运行期代码数据 | `tests/macro_hygiene.rs`、`tests/core_architecture_guard.rs`、`tests/runtime_precompiled_only.rs` | 运行期宏、`macroexpand`、`eval`、`quote`/`read`/`quasiquote` 与 `Value::Code` 入口为 0；gensym/作用域/双位置 backtrace/递归上限测试通过 | 保留运行期宏或代码数据路径、展开位置错误、NodeId 碰撞或递归展开无上限 |
| A7 | ModuleGraph 与预编译运行期 | `tests/module_graph.rs`、`tests/library_module_rules.rs`、`tests/runtime_precompiled_only.rs` | 所有 `mod`/`use` 模块依赖在编译期闭合；循环依赖、可见性、导出签名、库顶层声明化均在编译期拒绝；私有顶层 `let`/`let mut`、非 `pub` 顶层常量与 `fn main` 均拒绝；运行期源码读取次数为 0；`SourceCompiler`、`eval`、REPL、未预编译模块依赖与 `preserve_globals_at_exit` 入口/字段不存在 | 模块循环到运行期才发现、运行期重新读源码、出现动态编译/REPL 入口、死开关、私有顶层绑定或库模块体执行 |
| A8 | 字节码 v7 | `tests/bytecode_v7.rs` | v7 encode/decode/verify/execute 对拍通过；v6 fixture 在解码前以稳定错误码拒绝 | 接受 v6、保留旧解码分支或 v7 往返不一致 |
| A9 | R2 首切片场景包 | `tests/defect_probe_gates.rs`、`tests/numeric_cast_result.rs`、`tests/labeled_loops.rs`、`tests/fmt_semantics.rs`、`tests/dict_index_nullable.rs` | 标签、数值 Result、`to_int/to_float` lint、fmt、dict 可空下标/未知方法、负维度全部按 manifest 通过 | 任一语义仅在运行期发现、lint 缺失或探针 exit/诊断不符合预期 |
| A10 | 全量门禁 | `cargo test --all-targets -j 2 --no-fail-fast`、`cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test --test core_architecture_guard` | 四条命令均 exit 0；failed = 0；§2.1 junction 用例已在 R0 稳定化或平台门禁化；fmt/clippy 无输出错误；测试迁移 manifest 满足 §4.1；`new_passed = 2173 - removed + added` 轧平，原因字段非空；已迁移测试计入新基线，不与删除混同 | 任一命令非零、junction flaky 未关闭、manifest 与实际测试数不符、原因缺失、出现未登记测试删除/新增、新增失败或守卫放宽 |
| A11 | 性能基线 | 干净 `CARGO_TARGET_DIR` 下 `cargo build --release --bin mora` | wall ≤ 60.506s 且峰值工作集 ≤ 3,521,970,176 bytes；全量测试 wall ≤ 517.108s | 任一指标超过 2 倍基线，或未使用同一 commit/环境/命令 |
| A12 | LSP 增量确定性 | `tests/lsp_incremental.rs`、`tests/lsp_no_reparse.rs` | `didChange` 对未变化模块 parse 调用数 = 0；变化模块只重建受影响 CST；请求 handler 直接读快照，parse/typecheck 调用数 = 0 | 未变化模块被重新解析、请求期重新推断或快照坐标/诊断映射不一致 |

### 4.1 测试迁移 manifest

机器可读清单为 `tests/frontend_rewrite_test_migration.json`，基线 passed tests = 2173。每条记录包含：

| 字段 | 要求 |
|---|---|
| `test_name` | 基线测试的完整路径或唯一名称 |
| `category` | `eval_removed` / `repl_removed` / `migrated_to_new_frontend` / `semantic_change_replacement` / `added` |
| `added_kind` | `category = added` 时必填：`new_coverage` / `migration_test` / `regression_test` |
| `reason` | 非空，说明删除、迁移或新增原因 |
| `related_item` | 关联 ADR 条款、缺陷编号或迁移任务 ID |

守卫断言：

1. `new_passed_count = 2173 - removed_count + added_count`，其中 `removed_count = eval_removed + repl_removed`，`added_count = added`。
2. 每条 `reason` 非空，`test_name` 唯一；`added` 条目必须有 `added_kind`。
3. `migrated_to_new_frontend` 与 `semantic_change_replacement` 计入新基线，不计入删除或新增差值。
4. 未登记删除、未登记新增、轧不平或原因缺失，A10 失败。
5. 基线 2173 在 R5 完成前不变；R5 后可执行一次正式重置并留痕。

## 5. 风险与缓解

| 风险 | 缓解 |
|---|---|
| 单次 cutover 放大回归 | 先完成 R0–R2 探针门禁、迁移器与首切片，再切换生产入口 |
| 运行期动态代码破坏全程序静态保证 | 删除 `SourceCompiler`、`eval`、运行期代码数据 builtin 与未预编译模块依赖；runtime 仅消费预编译 `ControlProgram` v7 |
| 规则迁移不完整 | 每个领域规则必须有单一 owner、单元测试与 conformance 对拍 |
| 类型结论仍被 lowering 忽略 | A3 反证测试：删除/篡改结论必须 fail closed |
| `any`/`Unknown`/`Error` 扩散 | 干净 commit `31f4814` 上 301 处 / 46 文件 Any 基线审计（排除测试文件后 267 处 / 41 文件）、公开恢复值 census、模块密度 lint |
| 编译性能回归 | TypeArena、确定性重建与 A11 基线门禁 |
| 文档与实现漂移 | ADR §16 同步清单、架构提交戳与 doc-link 守卫 |

## 6. 与既有计划的关系

权威关系与替代范围以 [ADR §14](decisions/frontend-type-system-rewrite.md#14-与既有计划的关系) 为准；本文件只记录执行映射：

| 既有计划 | 执行处理 |
|---|---|
| `defect-remediation-plan.md` | S0–S3 场景包映射到 R0–R2；D4/D5 由 ADR 替代，其余条目在 R2 后重排 |
| `p6_v0113_master_plan.md` | P6-4/P6-5 前端工作并入 R2–R4，其它 P6 能力保留 |
| `tree_architecture_design_plan.md` | 作为 Descriptive 历史输入，不独立批准方案 |
| `library-declaration-only.md` | 保留声明化政策，迁移语法判定并删除动态模块依赖路径 |
| `architecture-diagram.md` | cutover 后更新现状与提交戳 |
| `mora-spec.md` / `core-kernel-contract.md` | 按 ADR §16 清单修订，仍是规范正本 |
| `mora-spec.md` §1.1 / `influences.md` | 移除运行期同像性目标，编译期卫生宏单独立项 |

## 7. 同步更新执行记录

需求清单以 [ADR §16](decisions/frontend-type-system-rewrite.md#16-必须同步改的守卫与文档) 为准；本表只记录执行进度，不复制规范要求。

| 项目 | 状态 |
|---|---|
| Accepted ADR 与 Descriptive 计划拆分 | 已完成 |
| R0 干净 commit 基线与环境记录 | 已完成 |
| R0 junction flaky 稳定化或平台门禁 | 已完成 |
| R0 70 探针 manifest 与分层门禁 | 已完成 |
| R0 测试迁移 manifest 与分类守卫 | 已完成 |
| R0 R5 守卫形态预演清单 | 已完成 |
| R0-6 旧语法迁移器雏形 | 已完成 |
| R1 核心 CST/HIR/Diagnostic | 已完成 |
| R2 类型系统与 lowering 首切片 | 已完成 |
| R3 ModuleGraph/宏/高级语义/动态代码移除 | 已完成 |
| R4 Tensor/LSP/标准库 | 已完成（含 R4-4 规范文档迁移） |
| R5 cutover/v7/相位机制退役 | 进行中：v7 与动态代码删除已落地；目标依赖收敛、常驻守卫与相位退役待完成 |
| 规范、守卫与测试分类迁移 | 进行中：R4-4 文档与 A10 已完成，R5 守卫收口待完成 |
| 文档索引 | 已完成 |
| CHANGELOG | 已完成 |

## 8. 当前状态

- 总体架构决策：Accepted。
- R0–R4：已完成；R4-4 已同步规范、内核契约、标准库规范、README、CHANGELOG、影响源与架构图，并登记文档守卫和 A10/分类。
- R5：进行中；`MORABC02` v7、动态源码编译/REPL/运行期代码数据删除与预编译运行期已落地，目标依赖收敛、常驻守卫重构和相位机制退役仍未完成。
- 生产代码：R0–R4 实现已提交；R5 剩余工作按本计划执行，不保留兼容层或双轨入口。
- Git 提交：各任务按任务边界提交；最终 cutover 仍为单一原子提交。
