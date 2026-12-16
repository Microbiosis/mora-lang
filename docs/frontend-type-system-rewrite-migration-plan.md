# 前端与类型系统重写迁移计划

**Status**: Descriptive（实施计划，非契约）

**Last verified commit**: `492cf6a3b98f670cecfe7f5aa7c8874de93681f0`（2026-12-15 在 `main` 上完成 Phase 6 P6-19 收口：ADR §4.2 `ModuleParseError` 对齐、常驻 Phase 6 守卫、living docs 与全量验收；本文不嵌入自引用提交哈希）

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
| release 构建 | 干净 `CARGO_TARGET_DIR` 下 `cargo build --release --bin mora`：30.253s；峰值工作集 1,760,985,088 bytes（注：R0-1 独立基线文档 `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite-baseline.md` 记录同一基线提交的另一轮未测峰值构建为 34.91s；原始 `r0-1-evidence/` 日志未入库，保留两处实测记载不覆盖） |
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
| 原始 phase 模型 | R0–R5 执行期曾使用唯一 `cutover` phase、空 `ALLOW` 与既有 `CUTOVER_COMPLETE` 基线状态；它们只用于迁移期编排 |
| R0–R5 | 本 Descriptive 计划的执行子阶段 |
| R5 收口 | 新栈接线、旧路径删除、守卫翻转、v7（后由 OD-2 升级为 v8）、文档提交戳与相位机制退役均已完成 |
| R5 相位退役 | R5-3 已删除 `CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE`；永久结构断言折叠为 `core_architecture_guard` 常驻断言，不引入替代进度机制 |
| R5-4 Step 0 | 交互式 rebase 未获授权，明确跳过；R5 切面提交 `e5a7aa4`/`cdb4ac9`/`1cd8abe`/`83f7083`/`01475ee` 与后续依赖收敛/内存测量/记录恢复提交 `f3676ab`/`3d97116`/`8d05894`/`51e623c`/`df7569d` 保持独立并已登记为 ADR §13.1 偏离。另：分支此前存在一次未授权 R4-3 amend（`a2c59e8` → `5e08252`），已于 2026-12-13 经授权历史清理提交 `9c3764e` 彻底移除（见 §8） |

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
- 删除 `SourceCompiler`、`eval`/REPL、未预编译模块依赖、运行期代码数据 builtin、`Value::Code` 与 `preserve_globals_at_exit`；runtime 仅消费预编译 `ControlProgram` v8。
- 实证范围：`std/**.mora`、`examples/`、`tests/conformance/` 对 `eval`/`quote`/`quasiquote` 的命中为 0；本次删除不迁移 `.mora` 语料，主要影响 Rust 测试与公开 API。

### 3.5 R4：AI-native 规则、LSP 与标准库

- Tensor/DType/Shape/Device 规则完整接入。
- LSP 全功能、增量确定性与坐标映射。
- `std/`、`examples/`、conformance 全量迁移。

### 3.6 R5：单次 cutover 与 v7（后由 OD-2 升级为 v8）

- 迁移剩余测试与工具链。
- 切换生产入口，删除旧 lexer/parser/typeck/formatter/运行期宏、`SourceCompiler`/动态代码 builtin、REPL、`Value::Code` 与 `preserve_globals_at_exit`。
- `MORABC02` v8 与旧版本拒绝。
- R5-3 已删除 `CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE` 相位机制；守卫测试已从相位断言改写为依赖方向、无 `SourceCompiler`、v8 拒绝旧版等常驻结构断言。
- R5-4 已完成全量门禁、性能基线、四个旗舰示例与文档提交戳收口。
- 2026-12-14 依赖白名单收敛（4c–9）已完成：宏层分离、MIR/LSP 本地错误、value/flow 折叠、CLI/pipeline 收敛与完整白名单守卫均已落地并达到 0 违规。
- 由于交互式 rebase 未获授权，R5 实际经多个有序提交落地（切面 `e5a7aa4`、`cdb4ac9`、`1cd8abe`、`83f7083`、`01475ee` 与后续收敛/收口 `f3676ab`、`3d97116`、`8d05894`、`51e623c`、`df7569d`）；已发布 `main` 历史不予改写，该偏离已同步登记于 [ADR §13.1](decisions/frontend-type-system-rewrite.md#131-阶段模型与守卫映射)，不影响已验收的生产架构或永久结构守卫。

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
- 核心文件保持单文件有效行 ≤2000；runtime（含内部 value/value_ops）只降不增。

### 3.9 R5 守卫形态预演清单（R0 交付）

R0 已把 R5 后的守卫形态写成可执行清单；R5-3 完成相位退役与常驻结构守卫改写，R5-4 复验通过。R0 交付见 [`2026-12-04-r5-guard-shape.md`](superpowers/plans/2026-12-04-r5-guard-shape.md)。

**删除的相位断言与常量**

- [x] 删除 `CURRENT_PHASE`、`ALLOW`、`CUTOVER_COMPLETE` 及 `allow_list_only_contains_cutover_entries`。
- [x] 删除契约头与 §1.1 中的 phase/ALLOW/完成态叙述。
- [x] 删除只为相位迁移服务的临时分支与过期 ALLOW 检查。

**保留或新增的常驻结构断言**

- [x] 完整 ADR 依赖白名单守卫已激活：未列生产边、未知层、生产 `test_support` 边与逻辑环全部为 0；`core-kernel-contract.md` 与架构图记录完整物理映射。
- [x] `TypeckResults` 唯一 home 在 `src/common/`；`typeck` 生产、`mir/lower` 消费，结论缺失 fail closed。
- [x] 编译期卫生宏单轨；运行期宏、`macroexpand`、`eval`、`quote`/`read`/`quasiquote`、`Value::Code` 与 REPL 入口为 0。
- [x] 所有 `mod`/`use` 模块依赖编译期闭合；runtime 仅消费预编译 `ControlProgram`，无 `SourceCompiler`。
- [x] `preserve_globals_at_exit` 字段、codec 载荷与 liveness/opt 分支为 0。
- [x] 库模块 HIR 顶层白名单：允许私有/`pub` 声明与 `pub` 编译期常量，拒绝私有 `let`/`let mut`、非 `pub` 常量与 `fn main`。
- [x] `BYTECODE_VERSION` 在 codec 与守卫中均为 7，并有一致性断言；v6 fixture 被拒绝。
- [x] 旧栈路径/符号删除台账保持严格 0。
- [x] 测试迁移 manifest 满足 §4.3，登记数等于基线差值且原因非空。

**同一变更集的文本与产物断言**

- [x] `docs/core-kernel-contract.md` 的新签名、章节、依赖矩阵与删除清单被守卫逐字读取通过。
- [x] `docs/architecture-diagram.md` 的 `Last verified commit` 由 `tests/agent_context_authority.rs` 校验为 40-hex 合法提交且为 `HEAD` 祖先，并同步核对架构白名单表、A1–A12 交付物文件存在性与内容不变量（单一提交戳正本在文档头，不在正文复制哈希）。
- [x] codec、守卫、契约、CHANGELOG 与测试分类已随 R5 及后续依赖收敛同步；R5 多提交偏离已登记于 ADR §13.1 与本计划 §3.0/§3.6/§8，不改写已发布历史。

## 4. 验收矩阵

### 4.1 设计验收矩阵（原始 A1–A12）

下表中的测试文件都是交付物；验收时文件缺失即失败。每条判据必须同时满足“通过条件”，并可按“反证条件”构造失败。本表保留 R0–R5 设计阶段的原始编号；R5-4 控制器证据模板对最终验收重新编号，见 §4.2。编号差异显式记录：最终 A2 合并原始 A1/A2，最终 A3–A8 对应原始 A3–A8，最终 A9/A11 对应原始 A11 的性能与构建/运行测量，最终 A10 对应原始 A10 的迁移清单部分，最终 A12 为文档与架构门禁，原始 A12 的 LSP 增量证据并入最终 A5。

| ID | 判据 | 验证入口 | 通过条件 | 反证条件 |
|---|---|---|---|---|
| A1 | 70 个缺陷探针分层门禁 | `tests/defect_probe_gates.rs` + `tests/fixtures/defect_probes/manifest.json` | manifest 恰好 70 条，每条有分类、平台、预期退出码、诊断码与 span；实际结果逐条匹配 | 任一条未分类、缺失 manifest 字段、退出码/诊断码/span 不匹配 |
| A2 | 静态错误编译期拒绝 | `tests/defect_probe_gates.rs`、`tests/strong_typing.rs`、`tests/type_soundness.rs` | 所有 `expect=compile_error` 探针 exit 2；`expect=runtime_error` exit 1；`expect=success` exit 0 | 任一静态探针 exit 0/1，或动态探针被错误地静态拒绝 |
| A3 | 类型结论被 lowering 消费 | `tests/core_architecture_guard.rs`、`tests/lowering_typed_results.rs` | `mir/lower` 中 `crate::typeck` 引用为 0；每类关键结论至少一个生产者与一个消费者；删除/篡改结论时 lowering fail closed | 出现零消费结论表、动态名字回退、静默降级或结论缺失仍生成 `ControlProgram` |
| A4 | `any`/`Unknown`/`Type::Error` 边界 | `tests/any_policy.rs`、`src/**` census | 干净 commit `31f481402081e9bfb46c610f456c04255259ebce` 上 `Type::Any` 基线 301 处 / 46 文件（排除 5 个 `*tests.rs` 后 267 处 / 41 文件）全部有显式契约/缺口修复分类；隐式 Any 插入点为 0；公共签名与 LSP 快照中 Unknown/Error 为 0 | 任一未审计 Any、隐式降级点、公开 Unknown/Error 或模块密度 lint 失效 |
| A5 | CST/HIR 不变量 | `tests/cst_format.rs`、`tests/cst_incremental.rs`、`tests/hir_identity.rs`、`tests/hir_clone.rs`、`tests/lsp_incremental.rs`（注：按 Accepted ADR §3/§9 仅 CST 增量重解析、HIR 采用全量确定性重建，原设计文件名 `tests/hir_incremental.rs` 已对齐至上述实存测试交付物） | 全语料 lossless roundtrip 与 fmt 幂等；NodeId 全局唯一；HIR 不实现 Clone；增量重解析只重建受影响 CST 节点 | 任一 token 丢失、fmt 二次输出不同、NodeId 重复或未变更节点被重建 |
| A6 | 编译期卫生宏与无运行期代码数据 | `tests/macro_hygiene.rs`、`tests/core_architecture_guard.rs`、`tests/runtime_precompiled_only.rs` | 运行期宏、`macroexpand`、`eval`、`quote`/`read`/`quasiquote` 与 `Value::Code` 入口为 0；gensym/作用域/双位置 backtrace/递归上限测试通过 | 保留运行期宏或代码数据路径、展开位置错误、NodeId 碰撞或递归展开无上限 |
| A7 | ModuleGraph 与预编译运行期 | `tests/module_graph.rs`、`tests/library_module_rules.rs`、`tests/runtime_precompiled_only.rs` | 所有 `mod`/`use` 模块依赖在编译期闭合；循环依赖、可见性、导出签名、库顶层声明化均在编译期拒绝；私有顶层 `let`/`let mut`、非 `pub` 顶层常量与 `fn main` 均拒绝；运行期源码读取次数为 0；`SourceCompiler`、`eval`、REPL、未预编译模块依赖与 `preserve_globals_at_exit` 入口/字段不存在 | 模块循环到运行期才发现、运行期重新读源码、出现动态编译/REPL 入口、死开关、私有顶层绑定或库模块体执行 |
| A8 | 字节码 v7 | `tests/bytecode_v7.rs` | v7 encode/decode/verify/execute 对拍通过；v6 fixture 在解码前以稳定错误码拒绝 | 接受 v6、保留旧解码分支或 v7 往返不一致 |
| A9 | R2 首切片场景包 | `tests/defect_probe_gates.rs`、`tests/numeric_cast_result.rs`、`tests/labeled_loops.rs`、`tests/cst_format.rs`、`tests/cst_format_v2.rs`、`tests/r2_vertical_slice.rs`、`tests/dict_index_nullable.rs`（注：原设计文件名 `tests/fmt_semantics.rs` 未单独创建，格式化语义保真与对拍交付由 `tests/cst_format.rs`、`tests/cst_format_v2.rs` 与 `tests/r2_vertical_slice.rs` 承载并已由 `tests/agent_context_authority.rs` 守卫存在性） | 标签、数值 Result、`to_int/to_float` lint、fmt、dict 可空下标/未知方法、负维度全部按 manifest 通过 | 任一语义仅在运行期发现、lint 缺失或探针 exit/诊断不符合预期 |
| A10 | 全量门禁 | `cargo test --all-targets -j 2 --no-fail-fast`、`cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test --test core_architecture_guard` | 四条命令均 exit 0；failed = 0；§2.1 junction 用例已在 R0 稳定化或平台门禁化；fmt/clippy 无输出错误；测试迁移 manifest 满足 §4.3；`new_passed = 2173 - removed + added` 轧平，原因字段非空；已迁移测试计入新基线，不与删除混同 | 任一命令非零、junction flaky 未关闭、manifest 与实际测试数不符、原因缺失、出现未登记测试删除/新增、新增失败或守卫放宽 |
| A11 | 性能基线 | 干净 `CARGO_TARGET_DIR` 下 `cargo build --release --bin mora` | wall ≤ 60.506s 且峰值工作集 ≤ 3,521,970,176 bytes；全量测试 wall ≤ 517.108s | 任一指标超过 2 倍基线，或未使用同一 commit/环境/命令 |
| A12 | LSP 增量确定性 | `tests/lsp_incremental.rs`、`tests/lsp_no_reparse.rs` | `didChange` 对未变化模块 parse 调用数 = 0；变化模块只重建受影响 CST；请求 handler 直接读快照，parse/typecheck 调用数 = 0 | 未变化模块被重新解析、请求期重新推断或快照坐标/诊断映射不一致 |

### 4.2 R5-4 与 2026-12-14 计划一致性最终验收证据（控制器模板 A1–A12）

R5-4 历史阶段验证代码基线为 `39e6ecfb442e0a891f77b5da66e14b65dc10e254`（历史清理后为 `8ac935729d9aa8512866ba3ac8beb7ad846a5d90`）。2026-12-14 依赖白名单收敛（`f3676ab`..`8d05894`）、可靠示例内存测量（`51e623c`）、预合并记录恢复（`df7569d`）及计划一致性修复均在 `main` 上重新实测；历史上位于 `.gitignore` 的 `target/` 下的构建日志已由授权构建清理脚本移除，下表全部结果均可通过已提交命令在当前工作树上按需复现，完整集成记录见 `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/integration-progress.md` 与 `plan-conformance-fix-report.md`。

| ID | 最终判据 | 状态 | 可复现命令 / 实测结果 |
|---|---|---|---|
| A1 | 最终树结构与 frontend v2 依赖边 | PASS | `cargo test --test core_architecture_guard`：48 passed / 0 failed；`dependency_allowlist_edges_are_clean` 报告 0 未列生产边、0 未知层、0 生产 `test_support` 边、0 逻辑环；旧栈与退役物理路径 17/17 不存在；生产 ModuleGraph 仍先于根 CST/HIR；`mir/control` 不保留 `lower_typed` re-export。 |
| A2 | 静态/运行期缺陷探针保留退出码契约 | PASS | `cargo test --test defect_probe_gates`：17 passed / 0 failed / 1 ignored helper；70/70 matched（36 Contract、10 Regression、23 Characterization、1 Known-defect；69 `any` + 1 `windows`，Windows 上 platform-skipped 0）。 |
| A3 | 类型结论被消费，篡改 fail closed | PASS | `cargo test --test lowering_typed_results --test tensor_rules_v2 --test numeric_cast_result --test typeck_results_contract`：`lowering_typed_results` 25/25、`tensor_rules_v2` 10/10、`numeric_cast_result` 29/29、`typeck_results_contract` 16/16；method、trait、effect、tensor witness/plan 与 builtin signature 证据缺失或篡改时均 fail closed。 |
| A4 | Any/Unknown/Error census 与边界政策 | PASS | `cargo test --test any_policy`（18/18）与 `cargo test --test hir_type_syntax`（5/5）通过：`src/typeck/lint/any_census.json` 206 groups / 228 occurrences / 43 files 全部 `explicit_contract`，`rule_gap == 0`；未审计新增、隐式插入与过期台账均 fail closed；公共签名与 LSP Unknown/Error 边界通过；`L3002` `AnyDensityConfig` 已通过 `elaborate`/`pipeline`/CLI `--any-density-config`/LSP 接线（见 §8 Phase 6 收口）。 |
| A5 | CST lossless/fmt 幂等、HIR 身份、增量复用 | PASS | `cargo test --test cst_lossless --test cst_format --test cst_incremental --test hir_identity --test hir_clone --test lsp_incremental --test lsp_no_reparse`：`cst_lossless` 7/7、`cst_format` 8/8、`cst_incremental` 6/6、`hir_identity` 6/6、`hir_clone` 6/6、`lsp_incremental` 7/7（含 partial 类型分析与 `L3001` warning 级别契约）、`lsp_no_reparse` 12/12。 |
| A6 | 编译期卫生宏与预编译运行期 | PASS | `cargo test --test macro_hygiene --test runtime_precompiled_only`：`macro_hygiene` 34/34、`runtime_precompiled_only` 8/8；运行期宏/动态代码入口为 0。 |
| A7 | ModuleGraph 闭包/可见性/库规则；运行期零源码读取 | PASS | `cargo test --test module_graph --test library_module_rules --test runtime_precompiled_only`：`module_graph` 28/28、`library_module_rules` 11/11、`runtime_precompiled_only` 8/8；缺失预编译模块 fail closed。 |
| A8 | 字节码 v8 round-trip 与 v6/v7 拒绝 | PASS | `cargo test --test bytecode_v7`：2/2；v8 校验和/往返/零源码执行通过，checksum-valid v6/v7 在载荷解码前拒绝（OD-2 Option A 自 v7 升级）。 |
| A9 | 性能基线比较 | PASS | 可通过 `cargo build --release --bin mora`、`scripts/measure_example_memory.ps1` 与 `cargo test --all-targets -j 1 --no-fail-fast` 按需复现；2026-12-14 release build 41.95s（阈值 ≤60.506s），历史上 R5-4 干净 release 47.957s/1,562,578,944 bytes 与 49.121s/1,836,085,248 bytes、post-release 全量 333.566s（阈值 ≤517.108s）均低于计划阈值；详见 §4.4。 |
| A10 | 测试迁移 manifest 算术与分类 | PASS | `cargo test --test frontend_rewrite_test_migration --test test_classification`：`frontend_rewrite_test_migration` 8/8、`test_classification` 4/4；Phase 6（P6-1..P6-19）按分类新增测试并同步登记后：`2173 - 34 + 675 = 2814`（ledger 893 条，覆盖 20 `eval_removed`、14 `repl_removed`、151 `migrated_to_new_frontend`、33 `semantic_change_replacement`、675 `added`，并直接针对实时源码树与基线 `31f4814` 执行规则 4 集合对账）；全量串行套件 311 result blocks / 2814 passed / 0 failed / 2 ignored。 |
| A11 | 构建/运行性能测量 | PASS | 可通过 `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure_example_memory.ps1` 按需复现；2026-12-14 在 `df7569d` 上重测通过，release 构建与四个旗舰示例均 exit 0 且 PeakWorkingSet64 非零，详见 §4.4。 |
| A12 | 文档与架构门禁 | PASS | `cargo test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority`：`core_architecture_guard` 48/48、`doc_link_hygiene` 2/2、`agent_context_authority` 7/7，合计 57 passed / 0 failed（连同 `test_classification` 4/4、`frontend_rewrite_test_migration` 8/8、`any_policy` 18/18 共 87 passed / 0 failed）。 |

附加验收证据（均可通过以下已提交命令按需复现）：

- 全量串行套件：`cargo test --all-targets -j 1 --no-fail-fast` — 311 result blocks / 2814 passed / 0 failed / 2 ignored / 0 measured / 0 filtered，exit 0（Phase 6 P6-19 最终验收）。
- 格式门禁：`cargo fmt --all -- --check` — exit 0。
- 静态检查：`cargo clippy --all-targets --all-features -- -D warnings` — exit 0。
- 编译检查：`cargo check --all-targets` — exit 0。
- release 构建与四个旗舰示例：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure_example_memory.ps1` — exit 0，详见 §4.4。
- 平台门禁：70 探针中 69 个 `any`、1 个 `windows`；当前 Windows 上 0 platform-skipped。两个 ignored 测试为 `descendant_pipe_helper` 子进程 helper 与 `switch_threading_is_faster_on_tight_loop` release 性能护栏，不是平台跳过。

### 4.3 测试迁移 manifest

机器可读清单为 `tests/frontend_rewrite_test_migration.json`（`schema_version = 2`），基线提交 `31f481402081e9bfb46c610f456c04255259ebce`（Windows 基线 passed tests = 2173；跨平台非 ignored `#[test]` 总数 = 2176，含 3 条未变化的 `#[cfg(unix)]` 测试）。

**确定性命名规范（2026-12-14 重置定稿）**：全表统一使用 `<repo-relative-path>::[<nested-mod>::...]<fn_name>`（例如 `tests/bytecode_v7.rs::v7_roundtrips_and_v6_is_rejected_before_decode`、`src/hir/id.rs::tests::independent_generators_share_one_monotonic_identity_space`），不再混用无路径模块名或省略内嵌 `mod` 段的格式。

每条记录包含：

| 字段 | 要求 |
|---|---|
| `test_name` | 遵循上述命名规范的唯一测试 ID（非 `added` 类别为基线 ID；`added` 类别为当前 ID） |
| `category` | `eval_removed` / `repl_removed` / `migrated_to_new_frontend` / `semantic_change_replacement` / `added` |
| `added_kind` | `category = added` 时必填：`new_coverage` / `migration_test` / `regression_test`；其它类别禁止声明 |
| `replacement` | `category = migrated_to_new_frontend` 或 `semantic_change_replacement` 时必填：当前树中对应的唯一 1-to-1 规范测试 ID；其它类别禁止声明 |
| `reason` | 非空，说明删除、迁移、替换或新增原因 |
| `related_item` | 关联 ADR 条款、缺陷编号、迁移任务 ID 或提交号 |

守卫断言（`tests/frontend_rewrite_test_migration.rs` 实时扫描 `src/` 与 `tests/` 并与 Git 基线 `31f481402081e9bfb46c610f456c04255259ebce` 对账）：

1. `new_passed_count = 2173 - removed_count + added_count`，其中 `removed_count = eval_removed + repl_removed`，`added_count = added`。
2. 每条 `reason` 与 `related_item` 非空，`test_name` 与 `replacement` 各自唯一且互不重叠；`added` 必须声明 `added_kind`；`migrated_to_new_frontend` 与 `semantic_change_replacement` 必须声明唯一 `replacement`。
3. `migrated_to_new_frontend` 与 `semantic_change_replacement` 计入新基线，不计入删除或新增差值。
4. 守卫直接对比实时 `src/`+`tests/` 非 ignored `#[test]` 集合与 Git 基线集合（不依赖宿主 OS `#[cfg(...)]` 编译过滤，避免跨平台误报）：任何未登记删除/迁移、未登记新增、陈旧台账项、轧不平或原因缺失均导致 A10 立即失败。
5. 基线 2173 在 R5 完成前不变；R5 后可执行一次正式重置并留痕（已于 2026-12-14 执行完毕，见下述留痕）。

#### 2026-12-14 R5 后一次性正式重置留痕（依据规则 5）

- **授权依据**：本计划 §4.3 规则 5（R5 完成后允许执行一次正式重置并留痕）。
- **重置原因**：原台账冻结于 `8ac9357` 时的静态硬编码列表（`schema_version = 1`），混合了 `tests/x.rs::fn`、`src/x.rs::mod::fn` 与无路径模块名，且未登记 `8ac9357..df7569d` 期间因依赖白名单收敛、Task 76 与预合并记录恢复引入的新增、文件迁移与重命名测试，导致规则 4 实际未对实时源码树生效。
- **重置前数字（`8ac9357` 冻结）**：总条目 587（`eval_removed` 20、`repl_removed` 14、`migrated_to_new_frontend` 0、`semantic_change_replacement` 5、`added` 548）；`EXPECTED_NEW_PASSED = 2687`（`2173 - 34 + 548`）。
- **重置后数字（Git 对账 `31f4814..HEAD` + 本次计划一致性修复新增 3 项守卫测试）**：
  - Git 基线 `31f481402081e9bfb46c610f456c04255259ebce` 非 ignored `#[test]`：2176（Windows 可运行 2173 + `#[cfg(unix)]` 3；另 1 条 `#[ignore]`）。
  - 当前树非 ignored `#[test]`：2790（Windows 可运行 2787 + `#[cfg(unix)]` 3；另 2 条 `#[ignore]`）。
  - 基线消失 ID 共 157 条：`eval_removed` 20 + `repl_removed` 14 + `migrated_to_new_frontend` 92（1-to-1 文件/模块迁移）+ `semantic_change_replacement` 31（1-to-1 语义/语法/v7/守卫替换）。
  - 当前新增 ID 共 771 条：92 条对应 `migrated_to_new_frontend.replacement` + 31 条对应 `semantic_change_replacement.replacement` + `added` 648 条（含 `df7569d` 上 640 条、计划一致性修复新增 3 条、`conformance_matrix` 注释剥离守卫新增 1 条及怀疑审计修复新增 4 条契约测试）。
  - 总条目 **805**（20 + 14 + 92 + 31 + 648）；算术轧平：`2173 - 34 + 648 = 2787`（跨平台非 ignored `2176 - 34 + 648 = 2790`）。

### 4.4 性能与四个旗舰示例实测

计划描述基线保持不变：release 30.253s / 1,760,985,088 bytes；全量测试 258.554s。验收阈值为 release ≤60.506s、峰值 ≤3,521,970,176 bytes、全量测试 ≤517.108s。历史上位于 `.gitignore` 的 `target/` 下的旧日志文件已由授权构建清理脚本移除；所有构建、测试与示例内存测量均可通过已提交命令按需复现：

- 四个旗舰示例与 release 构建：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure_example_memory.ps1`
- 独立 release 构建：`cargo build --release --bin mora`
- 全量串行测试套件：`cargo test --all-targets -j 1 --no-fail-fast`

2026-12-14 在已验证提交 `df7569d4e69c4bf444e65461e5a08285b452a9ba` 上使用 `scripts/measure_example_memory.ps1` 重新实测结果（二进制 `target/release/mora.exe`，SHA-256 `98CB0784CFDE0977E84C4ACA4193CA3D48D699FA060F4A3089E94CBC59C481F7`，真实子进程 self-check exit 0 / 83,087,360 bytes）：

| 测量 | 结果 | 复现命令 |
|---|---|---|
| release 构建（`scripts/measure_example_memory.ps1` 内置构建） | exit 0；41.9545467s（≤60.506s 阈值）；cargo 进程 PeakWorkingSet64 11,816,960 bytes（注：历史 R5-4 干净冷构含 rustc 子树实测为 47.957s / 1,562,578,944 bytes 与 49.121s / 1,836,085,248 bytes，均 ≤3,521,970,176 bytes） | `cargo build --release --bin mora` |
| 全量串行套件 | 311 result blocks / 2783 passed / 0 failed / 2 ignored；exit 0（历史 R5-4 post-release 333.566s ≤517.108s） | `cargo test --all-targets -j 1 --no-fail-fast` |
| LLM train/serve（direct Process） | exit 0；1.1938386s；PeakWorkingSet64 24,158,208 bytes（23.039 MiB）；`E2E LLM Train-Serialize-Serve PASS` | `scripts/measure_example_memory.ps1` |
| AI compute DAG/autograd（direct Process） | exit 0；1.2173254s；PeakWorkingSet64 185,528,320 bytes（176.934 MiB）；设备发现、grad/JVP/HVP、融合 DAG、flash attention、KV CoW paging 完成 | `scripts/measure_example_memory.ps1` |
| Cloud HTTP/HTTPS/MCP（direct Process） | exit 0；0.3383112s；PeakWorkingSet64 15,728,640 bytes（15.000 MiB）；并发、loopback HTTP、MCP tools/call 与 resources/read 完成，3 requests served cleanly | `scripts/measure_example_memory.ps1` |
| ML weights Safetensors/GGUF（direct Process） | exit 0；0.2275462s；PeakWorkingSet64 12,505,088 bytes（11.926 MiB）；Safetensors bit-exact、GGUF v3 metadata/tensor/Q8_0 通过 | `scripts/measure_example_memory.ps1` |

`scripts/measure_example_memory.ps1` 在每次执行时都会先运行一次 `cargo build --release --bin mora`，再通过 `System.Diagnostics.Process` 直接运行 `target/release/mora.exe`，并在指定 `target/example-memory-measurement/<run>/`（gitignored）输出每个示例的 stdout/stderr 原始日志、JSON 测量记录与 `summary.md`。脚本同时保留存活期间采样与退出后原始属性值，取最大非零值，若两者均为 0 则直接失败，绝不把 0 声明为峰值。

2026-12-15 Phase 6 P6-19 收口复测 `scripts/measure_example_memory.ps1`：exit 0，构建 self-check exit 0（PeakWorkingSet64 77,873,152 bytes）；LLM train/serve 1.114s / 23,134,208 bytes、AI compute DAG/autograd 0.652s / 180,072,448 bytes、Cloud HTTP/HTTPS/MCP 0.267s / 15,708,160 bytes、ML weights Safetensors/GGUF 0.197s / 12,308,480 bytes，四个旗舰示例均 exit 0；同轮串行全量套件 311 result blocks / 2814 passed / 0 failed / 2 ignored。

## 5. 风险与缓解

| 风险 | 缓解 |
|---|---|
| 单次 cutover 放大回归 | 先完成 R0–R2 探针门禁、迁移器与首切片，再切换生产入口 |
| 运行期动态代码破坏全程序静态保证 | 删除 `SourceCompiler`、`eval`、运行期代码数据 builtin 与未预编译模块依赖；runtime 仅消费预编译 `ControlProgram` v8 |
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
| R5 cutover/v7→v8/相位机制退役 | 已完成：R5-1 v7（后升级为 v8）、R5-2 单次生产切换与旧栈删除、R5-3 相位退役与常驻结构守卫均已验收 |
| R5-4 全量验收/性能/示例/文档 | 已完成：A1–A12、全量串行套件、fmt、Clippy、文档/架构门禁、release、性能基线与四个旗舰示例通过 |
| 规范、守卫与测试分类迁移 | 已完成：R4-4 规范文档、R5 守卫/分类收口与 2026-12-14 完整 ADR 依赖白名单收敛均已验收；最终违规数 0 |
| 文档索引 | 已完成 |
| CHANGELOG | 已完成 |

## 8. 当前状态

- 总体架构决策：Accepted。
- R0–R4：已完成；R4-4 已同步规范、内核契约、标准库规范、README、CHANGELOG、影响源与架构图，并登记文档守卫和 A10/分类。
- R5：已完成；R5-1 的 `MORABC02` v7 在 Phase 6 P6-14（OD-2 Option A）升级为 v8，单一 v2 生产管线、旧栈删除、预编译运行期、相位机制退役与常驻结构守卫均已落地并通过 R5-4 复验。
- Phase 6（P6-1..P6-19）：已完成。`src/typeck/core` 成为唯一生产双向类型检查器（`src/typeck/hir_hm/` 已删除）；`TypeArena`（`TypeId`/`ShapeId`/`DeviceId`/`EffectRowId`/`NominalId`）与 `SymbolTable`/`SymbolId` 接入 solver、`TypeckResults`、lowering、`MORABC02` v8 字节码与 VM（`SymId` 与裸 IR 符号字符串为 0）；`any_census.json` `rule_gap == 0`（206 groups / 228 occurrences / 43 files 全为 `explicit_contract`）且 `L3002` 接入 pipeline/CLI/LSP；ADR §4.2 `ModuleParseError` 对齐。最终验收记录见 `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-slice-p6-19-report.md`。
- R5-4 与 2026-12-14 计划一致性/怀疑审计复验：全量串行套件 311 result blocks / 2787 passed / 0 failed / 2 ignored；fmt、Clippy、`cargo check --all-targets`、架构/文档/authority/分类/A10/any_policy/conformance/stdlib/LSP 聚焦守卫均通过。Phase 6 P6-19 收口后全量串行套件 311 result blocks / 2814 passed / 0 failed / 2 ignored，A4 转为 PASS 且 §8 四项 ADR 缺口已全部闭环。
- 2026-12-16 v0.113.0 P6 收口（含 trait `out`、编译期 `einsum` 与 enum/trait/impl `where` 守卫）：全量套件 314 result blocks / 2830 passed / 0 failed / 2 ignored；fmt/clippy 通过，release `lsp_smoke` 返回 `ALL E2E CHECKS PASSED`；`any_census.json` 更新为 206 groups / 228 occurrences / 43 files。
- Final Review Fix Round 1 与依赖收敛（`8ac9357`..`df7569d`）：`src/mir/control/lower/**` 的 `crate::typeck` 引用已清零；中立数据/错误/JSON/numeric/builtin/version 契约迁入 `common`；宏层拆分至 `src/hir/macros/` 与 `src/macro/`；`value`/`flow` 折叠为 `src/runtime/value/**` 与 `src/runtime/value_ops/**`；永久白名单守卫达到 0 违规。
- 生产代码：只有一条 v2 生产管线，不保留兼容层或双轨入口；生产类型检查只走 `src/typeck/core` 双向核心；运行期只消费预编译 `ControlProgram` v8。
- Git 提交与偏离记录：R5 未按原 Step 0 交互式 rebase 压成单一提交，而是作为有序提交序列落地（切面 `e5a7aa4`、`cdb4ac9`、`1cd8abe`、`83f7083`、`01475ee` 及后续依赖收敛/内存测量/预合并记录恢复 `f3676ab`、`3d97116`、`8d05894`、`51e623c`、`df7569d`）；已发布 `main` 历史不改写，偏离已登记于 [ADR §13.1](decisions/frontend-type-system-rewrite.md#131-阶段模型与守卫映射)。此前分支上出现过一次未授权 R4-3 amend（`a2c59e8` 被 `5e08252` 替换），已于 2026-12-13 经授权历史清理提交 `9c3764e` 移除——当前 `main` 上 `a2c59e8` 是 `HEAD` 的祖先而 `5e08252` 不再位于分支历史中。
- Concerns（区分**设计/范围边界**与**已闭环 ADR 架构缺口**，历史记录见 `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/suspicion-audit-report.md`）：
  - **已登记设计/范围边界**：(1) LSP 独立 partial 类型分析通道（Normative ADR §9 特性，实现于 `typeck::elaborate::{elaborate_for_lsp, analyze_for_lsp, analyze_graph_module_for_lsp}` + `AnalysisSnapshot::from_results`，语法/HIR 降级失败仍 fail-closed）；(2) 原路线图 P6-4 trait `out` 与 P6-5 编译期 `einsum` 已由 `v0.113.0` 实现（见 `docs/p6_v0113_master_plan.md` 与 `CHANGELOG.md`）；(3) 守卫证明边界（ADR §3.1 / §13.1 #12）：常驻守卫只证明逻辑层 DAG 无环与显式 runtime 边界，不宣称 runtime 模块级 DAG 已证明。
  - **Phase 6 已闭环的 ADR 缺口（P6-1..P6-19，全部有常驻守卫）**：(1) `src/typeck/core/` 双向核心已接管生产 `elaborate.rs`/`modules/hir.rs`，`hir_hm` 已删除，`TypeArena`/`TypeId` 已写入 `TypeckResults`（ADR §4.1/§6.1/§6.2）；(2) `SymbolId`/`SymbolTable` 已接入符号表、lowering、`MORABC02` v8 字节码与 VM，`GlobalMeta`/`CompiledPattern` 不再含裸字符串（ADR §4.1/§10）；(3) `src/typeck/lint/any_census.json` `rule_gap == 0`（206 groups / 228 occurrences / 43 files 全为 `explicit_contract`）且 `L3002` 经 `elaborate`/`pipeline`/CLI `--any-density-config`/LSP 接线（ADR §6.3/§13.1 #3）；(4) ADR §4.2 `ModuleParseError` 定义于 `src/typeck/modules/graph.rs`（携带结构化 `Diagnostic`）并经 `ModuleGraphError::Parse` 暴露，`ModuleSyntaxError` 在 `src/` 为 0（ADR §4.2，OD-1 Option A）。
