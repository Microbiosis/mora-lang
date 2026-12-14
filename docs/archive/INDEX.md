# `docs/archive/` — 历史文档归档

> 本目录只存放**历史资料**，不作为任何规则或架构的事实源。当前有效文档见 [`../README.md`](../README.md)。
> 归档原则：内容被新文档取代、描述已删除实现、或与 Mora 编译器无关的参考材料。归档文件仍受 Git 管理，便于审计；日常开发不要引用这里的结论。

## design-history/（旧设计/路线图，已被当前架构取代）

| 文件 | 原位置 | 归档原因 | 现行事实源 |
| :--- | :--- | :--- | :--- |
| `fp-impl-roadmap.md` | `docs/` | Wave 1–4 已落地，路线图不再是计划 | `../tree_architecture_design_plan.md`、`../p6_v0113_master_plan.md` |
| `learning-plan.md` | `docs/` | 语言特性/架构演进蓝图，已被 P6 计划取代 | `../p6_v0113_master_plan.md` |
| `tree-architecture-cutover-v4.md` | `docs/tree_architecture_design_plan.md` | Stage A/B/C 与 cutover 已完成，旧状态表和路径基线过期 | `../tree_architecture_design_plan.md` |
| `p6-v0113-master-plan-2026-11-27.md` | `docs/p6_v0113_master_plan.md` | P6 设计基线早于 Stage A/B/C 与字节码 v6 | `../p6_v0113_master_plan.md` |
| `LEARNING_REPORT_MINIMAL_CHANGE_PRINCIPLE.md` | `docs/` | 一次性最小修改原则学习报告 | `../../AGENTS.md` §0/§6 |
| `lisp-absorption-audit.md` / `lisp-influences.md` / `lisp-inspiration-analysis.md` | `docs/` | 一次性的 Lisp 设计吸收分析 | `../influences.md` |
| `paradigm-shift-to-functional.md` | `docs/` | 范式迁移历史阐述，已由架构标准取代 | `../../AGENTS.md` §1.2、`../tree_architecture_design_plan.md` |
| `unified_event_io_roadmap.md` | `docs/` | 统一事件 I/O 已在 P5-1 落地 | `../mora-spec.md`、`../tree_architecture_design_plan.md` |

## root-reports/（根目录一次性报告与草稿）

| 文件 | 说明 |
| :--- | :--- |
| `ARCHITECTURE_BUG_DETECTION_REPORT_2026-08-02/03/04/11-13/11-14/11-15.md` | 历史缺陷排查报告；对应缺陷已修复或实现已删除（旧前端/9 层 IR） |
| `PROJECT_HEALTH_REPORT.md` | 历史健康度报告 |
| `openinfer_source_analysis.md` | 外部项目源码阅读记录 |
| `overview.md` | 不完整草稿（正文损坏） |
| `MIR_COMPILER_AUDIT_2026-07-25.md` | 原 `docs/audit/`；针对已删除的旧 MIR 编译器的审计（被 `decisions/circuit-numeric-contract.md` 引用为证据） |
| `ARCHITECTURE_BUG_DETECTION_REPORT_2026-08-01.md` | 原 `docs/reports/`；与其余同名历史报告同类 |
| `mora_inherent_defects_v1_unverified.md` | 原 `docs/mora_inherent_defects.md`；五路子代理只读源码审计的未复核稿，其中「`IndexAssign` 零约束」经实测方向相反，已被 `../mora_inherent_defects_v3.md`（v3 独立审计）取代 |
| `mora_inherent_defects_v2_superseded.md` | 原 `docs/mora_inherent_defects.md`（v2 复核版，基线 `1200398`）；基线是现行 HEAD `258c12e` 的父提交，其中 7 条结论已被同一提交修复、3 条需修正，已被 `../mora_inherent_defects_v3.md` 取代 |

## changelog/（根 `CHANGELOG.md` 的详细历史区段）

| 文件 | 原位置 | 归档原因 | 现行事实源 |
| :--- | :--- | :--- | :--- |
| `changelog/README.md` 及其 12 个分卷 | 根 `CHANGELOG.md` | 根文件已增长至 3.7 万行；当前与近期版本保留在根文件，详细历史按 D 编号阶段与版本区间拆分 | [`../../CHANGELOG.md`](../../CHANGELOG.md) |

归档正文保持原文，只增加 Historical 状态头与索引；源码路径、行号和测试数量均为当时快照。

## implementation-artifacts/（原 `docs/_archive/`，已并入本目录）

v0.50–v0.55 期间的完成报告、阶段计划、迁移方案、if/else 实现说明、补丁文件与旧架构文档。描述的是「当时怎么做完」，不是当前事实，不可作为实现依据。原目录的说明保留在 `ORIGINAL_README.md`（其中对 `nine-layer-ir.md` 等的引用已过期）。

## unrelated/（与 Mora 编译器无关的参考材料）

| 文件 | 说明 |
| :--- | :--- |
| `category-icons.md` / `local-plugin-hooks.md` / `local-plugin-v1.md` | MiniMax/本地插件参考材料，不属于 Mora 工程文档 |

## 归档规范

- 新归档：移动到本目录对应子目录，并在本 INDEX 增加一行（原位置 + 原因 + 现行事实源）。
- 被归档文件中的 `src/` 行号链接视为历史引用，不做维护；需要当前行号请查现行事实源。
- `tests/doc_link_hygiene.rs`（cutover 阶段新增）会校验 `docs/` 活跃文档中的 `src/**` 链接存在性；归档目录不参与该校验。

### 归档准则（什么算旧、什么不算）

- **算「旧」**：内容被新文档取代；描述已删除的实现；与 Mora 编译器无关的参考材料；**基线提交落后于 HEAD，且结论已被同仓修复或复核推翻**（本目录的 `mora_inherent_defects_v2_superseded.md` 属此类）。
- **不算「旧」**：仍被代码、门禁或清单硬引用的路径（归档前必须查引用，有硬依赖的不挪，只在本 INDEX 注明原因）；`docs/decisions/` 下的 ADR 永不归档，只改状态字段。
- **硬判据（归档前必做）**：全仓检索该文件名，逐条说明「为什么留 / 为什么挪」；被挪文件的正文保持原文，只在顶部加归档横幅（已归档 + 为什么 + 现状入口）；所有引用方同步改指向新正本。
- **单一正本**：同一事实只保留一处正本，其余位置只写指针；归档后不得再从归档文件复制结论到活跃文档。
