# `docs/team-plans/` — 团队方案与执行记录汇总

> 本目录把多智能体协作期间各 agent 写下的**方案、契约、决策与交付摘要**集中归档，便于回看“为什么这样做”与“做到了什么”。
> 方案正文的事实源仍在 `docs/core-kernel-contract.md`、`docs/tree_architecture_design_plan.md`、`docs/decisions/`；本目录是索引与汇总，不复制规则。

## 文件

| 文件 | 内容 |
| :--- | :--- |
| [`plans.md`](plans.md) | 按阶段汇总全部团队任务方案（34 个任务：方法表、HIR/HM 迁移、契约与单管线切换、定稿与强类型） |
| [`decisions.md`](decisions.md) | 架构决策记录（ADR）索引：已有 ADR + 本轮新增的宏展开阶段、值层形状代数、强类型口径 |
| [`agent-outputs.md`](agent-outputs.md) | 各 agent 交付摘要（写域、关键文件、验证数字） |

## 阅读顺序

1. 先读 `docs/core-kernel-contract.md`：唯一管线、依赖方向、单一事实源所有者、预算与门禁；
2. 再读 `decisions.md`：三个容易反复争论的决策（宏展开阶段、值层形状代数、强类型口径）；
3. `plans.md` 按阶段看实施路径与状态；`agent-outputs.md` 看每个 agent 实际交付了什么、用什么验证。

## 阶段总览

| 阶段 | 主要内容 | 结果 |
| :--- | :--- | :--- |
| P6 B5 前段（task-1…9） | 方法签名三表 + Tensor 规则单一事实源 + 缺陷缺口收口 | 方法表缺口 1,289 → 16；Tensor 规则只留一份 |
| HIR/HM 迁移（task-10…21） | HIR 化推断构造族 1–6、效果行、import 环境、前端缺口 | hir_hm 覆盖 15,233/15,233，差分误报 0 |
| 契约与切换（task-22…32） | 契约/守卫/范式矩阵、lower_typed、elaborate+pipeline、LSP 切换、旧栈彻底删除、结构收口 | 单一管线落地；旧栈 0 引用；259 套件 / 2060 passed / 0 failed |
| 定稿与强类型（task-33、34） | parse_hir 定稿、宏展开阶段 ADR、值层形状 ADR、强类型口径收口 | 完成：272 个 target / 2174 passed / 0 failed / 1 ignored；契约缺口 0 |

## 维护规则

- 新方案先写任务板（描述即方案），完成后把要点补进 `plans.md`；
- 决策类变更写 ADR 并在 `decisions.md` 登记；
- 本目录只放汇总，不新增与 `core-kernel-contract.md` 冲突的规则。
