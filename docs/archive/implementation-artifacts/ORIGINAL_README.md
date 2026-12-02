# `docs/_archive/` — 历史工件归档

本目录存放**已结束的实施过程工件**：完成报告、阶段计划、迁移方案、补丁文件。

它们记录的是「某件事当时怎么做完的」，**不是当前系统的事实**。读取时务必先确认
文档对应的版本——本目录里的内容绝大多数停留在 **v0.50 – v0.55**（2026-07 ~ 08），
而仓库当前在 **v0.104.5**（未发布批次另计，见 `CHANGELOG.md` 的 `Unreleased` 段）。

> ⚠ 本目录内容**不可作为实现依据**。代码事实只认 `src/`；当前架构事实见
> [`../nine-layer-ir.md`](../nine-layer-ir.md) 与
> [`../architecture-diagram.md`](../architecture-diagram.md)。

## 归档规则

| 归档 | 保留 |
|------|------|
| 完成报告（`*_COMPLETION_REPORT.md` / `*_RELEASE_REPORT.md`） | 规范（`mora-spec.md`） |
| 阶段计划 / 迁移方案（`PHASE_*` / `*_MIGRATION_PLAN.md`） | 设计文档（`PHASE_ALPHA_IR_DESIGN.md` 等） |
| 单点实现说明（`IF_ELSE_*` / `IMPLEMENTATION_*`） | 决策记录（`../decisions/`） |
| 补丁文件（`*.patch.txt`） | 语义说明（`../semantics/`） |
| 乱码 / 编码损坏的历史架构文档 | 审计报告（`../audit/`、`../reports/`） |

同一主题的文档**只保留一份事实源**。此前 `docs/` 顶层有 6 份 if/else 实现报告、
7 份 PHASE_GAMMA 文档、4 份 PHASE_2 文档，彼此内容重叠且版本互不一致，
AI 助手与新人无法判断哪份为准——归档即为此。

## 本次归档清单（31 份）

### if/else 实现（v0.54, 2026-07-24）—— 7 份
- `IF_ELSE_IMPLEMENTATION_COMPLETE_2026_07_24.md`
- `IF_ELSE_IMPLEMENTATION_STATUS.md`
- `IF_ELSE_IMPLEMENTATION_SUMMARY_V054.md`
- `IF_ELSE_IMPLEMENTATION_UPDATE_2026_07_24.md`
- `IF_ELSE_USAGE_GUIDE_V054.md`
- `IMPLEMENTATION_IF_ELSE_V054.md`
- `parser_v3_if_else_patch.txt`

> 同一个功能被写成 6 份文档 + 1 个补丁文件，是本仓文档 sprawl 的典型样本。

### AST → MIR 迁移（Phase Gamma, v0.54 / v0.55）—— 8 份
- `PHASE_GAMMA_054_COMPLETION_REPORT.md`
- `PHASE_GAMMA_AST_V2_PRIVATE_MIGRATION.md`
- `PHASE_GAMMA_STATUS_V054_CONSERVATIVE_UPDATE.md`
- `PHASE_GAMMA_V054_CONSERVATIVE_SPRINT.md`
- `PHASE_GAMMA_V054_FINAL_SUCCESS_REPORT.md`
- `PHASE_GAMMA_V055_GRAMMAR_COMPLETION_PLAN.md`
- `PHASE_GAMMA_V055_HM_MIGRATION_PLAN.md`
- `migration_ast_to_mir_phase_gamma.md`

> 该迁移已于 v0.55 完成（AST 整体删除），文档自此只具历史价值。

### Phase 2 清理 / 迁移 —— 4 份
- `PHASE_2_CLEANUP_EXECUTION.md`
- `PHASE_2_EXECUTION_PLAN.md`
- `PHASE_2_MIGRATION_PLAN.md`
- `PHASE_2_STATUS_REPORT.md`

### 其它完成报告 —— 3 份
- `V054_RELEASE_REPORT.md`
- `REFACTOR_COMPLETE_ParserV3_2026_07_24.md`
- `EMOJI_REMOVAL_COMPLETION_REPORT.md`

### 乱码 / 编码损坏的 v0.50 架构文档 —— 3 份
- `ARCHITECTURE.md`（**中文全部丢失**，仅剩 ASCII 片段，无法阅读）
- `ARCHITECTURE_DESIGN_v2.md`（同上）
- `CODEBASE_ANALYSIS.md`（同上）

> 这三份的 CJK 字符在写入时即被剥离（示例：`Mora **AI-native **3 + + + + LSP IDE`），
> 表格与标题大面积空缺。它们声称是 v0.50 的架构说明，但既不可读、也早已过时——
> 当前架构请看 `../architecture-diagram.md`。

### 编码损坏 / 前提已死 —— 6 份

| 文件 | 归档原因 |
|------|----------|
| `METAMORPHOSIS_ROADMAP.md` | CJK 大面积丢失（全文仅剩 124 个汉字），不可读 |
| `PHASE_ALPHA_IR_DESIGN.md` | CJK 大面积丢失（125 个汉字）；曾被 `src/mir/ssa.rs` 引用，该引用已改为自包含描述 |
| `multi-agent-design.md` | CJK 大面积丢失（43 个汉字），不可读 |
| `orchestrate_v50_implementation_plan.md` | CJK **全丢**（6 个汉字），不可读 |
| `semantics/T-values.md` | CJK 大面积丢失（206 个汉字），不可读 |
| `de-ast-boundary.md` | 可读，但**全文前提已死**：论证对象 `MirExprKind` 已于 v0.92 整体删除，该文回答的问题不再存在 |

> 判定方法（可复跑）：按字节统计文件内 CJK 字符数，
> `mora-spec.md`（9589 字）与 `architecture-diagram.md`（4972 字）作对照基准；
> 低于 0.1 汉字/字节 且正文出现「`**`」空缺即为编码损坏。
> 这批文件不是读取端编码问题——按 GBK 重解后 CJK 仍然稀稀落落，说明**写入时即已丢失**。

## 更早的归档（未随本次整理）
- `2026-06-23-subproject-a-interpreter-architecture.md`
- `api-baseline.txt`
- `workflow-v0.20.md`
