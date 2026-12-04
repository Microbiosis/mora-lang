# `docs/` — 文档索引

> **规则：每个主题只有一份事实源。** 本文件是 `docs/` 目录的总入口。历史文档统一放在 [`archive/`](archive/INDEX.md)，不参与规则判定。

## 0. 项目定义（所有方案的方向锚点）

Mora 是一门 **AI-native 静态/强类型语言**，首要服务对象是**大模型底层、计算图与算子、推理/训练以及资源动态调控**；同时提供 Go 式云原生并发、异步网络与编译期反射等正交原语。编译器与运行时核心**零协议耦合**，HTTP/MCP 等只是纯 Mora 标准库范例。

由此推出不可漂移的方向约束：

- 单一执行管线：所有程序最终降至 `ControlProgram` SSA IR，由堆帧状态机 VM 执行；设备算子下沉 `TensorComputeDag` / `KernelProgram`。
- 正交前端树：无损 Red-Green CST、所有权 HIR、值语义 Kernel IR；不恢复树遍历解释器。
- 静态健全性优先：能静态判定的错误必须编译期拒绝，禁止静默降级与兼容补丁桥。
- 零外部 Cargo 依赖、Rust stable、edition 2024。
- 宿主原语保留在 Rust；纯 Mora 只承载真正的高层语义组合，冻结伪自举。

## 1. 当前有效文档（写代码前优先查阅）

> 各文档的规范等级（Normative / Descriptive / Historical / Known-defect）以 [`decisions/agent-context-authority.md`](decisions/agent-context-authority.md) §2 的等级表为唯一正本；本表只是索引，不重复等级（ADR §2 规则 7、8）。

| 文档 | 内容定位 | 备注 |
| :--- | :--- | :--- |
| [`mora-spec.md`](mora-spec.md) | **Mora 语言规范**——词法、语法、类型系统、一等 Tensor 与静态检查、自动微分、`TensorComputeDag`、Go 式并发、标准库与 `MORABC02` 单二进制 | 语义正本地位见 ADR §2 规则 2 |
| [`architecture-diagram.md`](architecture-diagram.md) | 模块级架构图与职责导览（单一执行管线 + 正交前端树） | 必须带 `Status` 与 `Last verified commit`（ADR §2 规则 3） |
| [`core-kernel-contract.md`](core-kernel-contract.md) | **内核一致性契约**——唯一管线、锁死签名、依赖方向、单一事实源所有者、范式矩阵、文件预算、删除清单 | 由 `tests/core_architecture_guard.rs` 强制；内核边界正本地位见 ADR §2 规则 2 |
| [`decisions/frontend-type-system-rewrite.md`](decisions/frontend-type-system-rewrite.md) | **前端与类型系统总体重写 Accepted ADR**——目标架构、模块边界、类型/诊断/宏/模块/LSP/lowering 契约、runtime 预编译-only、Test reclassification 与同步清单 | Accepted ADR，按权威表属于 Normative |
| [`frontend-type-system-rewrite-migration-plan.md`](frontend-type-system-rewrite-migration-plan.md) | 前端与类型系统重写迁移计划——分期、钉桩基线、验收矩阵、风险与执行状态 | Descriptive；冲突以 Accepted ADR 与规范正本为准 |
| [`superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`](superpowers/plans/2026-12-04-frontend-type-system-rewrite.md) | 前端与类型系统重写实施计划——R0–R5、32 个 TDD 任务、文件/接口/验证/提交步骤 | Descriptive 执行计划；须经用户选择执行方式后开工 |
| [`tree_architecture_design_plan.md`](tree_architecture_design_plan.md) | 树架构当前状态与后续收口（CST / Typed HIR / Kernel IR / 单一执行管线） | 活跃方案；状态与验证提交号见文首 |
| [`p6_v0113_master_plan.md`](p6_v0113_master_plan.md) | P6 版本主计划（Perceus/FBIP、符号 AD、omega、前端树收口） | 活跃里程碑；状态与验证提交号见文首 |
| [`influences.md`](influences.md) | 语言设计影响源与底层原语对照 | 参考文档；不构成契约 |
| [`std-library-spec.md`](std-library-spec.md) / [`standard-library-tiers.md`](standard-library-tiers.md) | 官方标准库编写规范与分层（由 `tests/std_library_conformance.rs`、`tests/std_library_tiers.rs` 强制） | 由 `tests/std_library_conformance.rs`、`tests/std_library_tiers.rs` 强制；等级见 ADR §2（Normative）；编译器强制见 `ADR-library-declaration-only` |
| [`mora_inherent_defects_v3.md`](mora_inherent_defects_v3.md) | 2026-12-03 固有缺陷独立审计（基线 `258c12e`；A 实跑 / B 读码 / C 未复核分档，含负结果与 v2 对照） | 审计快照，非规则（v2 已归档至 [`archive/root-reports/mora_inherent_defects_v2_superseded.md`](archive/root-reports/mora_inherent_defects_v2_superseded.md)） |
| [`defect-remediation-plan.md`](defect-remediation-plan.md) | 固有缺陷改造计划（v3 审计 40 条 → S0–S10 分阶段；D1–D5 已决策，附 E 未闭合项映射） | 计划，非规则；实施前先完成 S0 与对应 ADR |
| [`decisions/`](decisions/) | 架构决策记录（ADR） | 按条目 `Status` 生效（ADR §2 规则 4） |
| [`team-plans/`](team-plans/README.md) | 多智能体协作期间各 agent 的方案、决策与交付摘要（按阶段） | 汇总/索引，规则以 `core-kernel-contract.md` 为准 |

## 2. 门禁与测试（与文档断言一一对应）

- `tests/core_architecture_guard.rs`：依赖方向、API 目标文件、字节码版本、单一事实源、文件预算、删除清单与文档-代码一致性。
- `tests/doc_link_hygiene.rs`：活跃文档中的本地 `src/**` 链接必须存在；归档目录不参与。
- `tests/conformance_matrix.rs` + `tests/conformance/*.mora`：10 个语言范式端到端一致（CST → HIR → 类型检查 → 降级 → VM → LSP）。
- `tests/cst_lossless.rs` / `cst_parse.rs` / `cst_format.rs` / `cst_incremental.rs`：CST 无损、容错、格式化、增量。
- `tests/hir_keyword_invariant.rs` / `hir_identity.rs` / `hir_clone.rs` / `hir_type_syntax.rs` / `hir_literal_syntax.rs` / `hir_lower.rs`：HIR 结构不变量。
- `tests/hir_hm_coverage_report.rs` / `hir_hm_effects.rs` / `hir_hm_family3.rs` / `hir_hm_family4.rs` / `hir_hm_family6.rs`：HIR 推断覆盖与范式行为。

## 3. 与仓库其它顶层文档的关系

- [`../README.md`](../README.md)：项目总览与使用说明（代码块由 `tests/readme_code_block_census.rs` 校验）。
- [`../AGENTS.md`](../AGENTS.md)：AI 编码助手最高约束（§0 架构优先 / §1.2 单一执行管线与正交前端树 / §6 禁止兼容桥）。
- [`../CHANGELOG.md`](../CHANGELOG.md)：当前与近期版本变更；[`archive/changelog/README.md`](archive/changelog/README.md)：更早版本的详细历史归档。
- [`../examples/hm_inference_examples.md`](../examples/hm_inference_examples.md)：类型推断与静态检查示例集。
