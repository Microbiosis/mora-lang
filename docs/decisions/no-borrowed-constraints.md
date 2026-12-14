# Decision Log: 项目自治与不引入借鉴项目硬约束

**Date**: 2026-08-08（2026-12-03 校准）

**Version**: v0.113.0

**Status**: Accepted

**Decision ID**: ADR-no-borrowed-constraints

## 背景

早期调研参考 Rust、TypeScript、Kotlin、Go、Mojo、Zig 等项目时，曾出现把外部项目的发布流程、时间盒或公司化纪律当作 Mora 硬约束的倾向。本决策明确 Mora 的自治边界。

## 决策

所有外部项目的「时间盒纪律」与「公司化发布流程」都不作为 Mora 的硬约束。Mora 的硬约束是 `AGENTS.md` §0–§7 确立的工程与架构原则：

- 架构优先，从底层原语完整实现；
- 测试同步，禁止兼容补丁桥；
- 不预设截止日，尊重作者主动拍板的里程碑；
- 0.x 阶段定位漂移或双轨冗余直接迁移到正确设计，不留历史兼容包袱；
- 跨模块架构收口必须从类型、IR、VM 到标准库与测试一次闭环，不能用局部 hack 掩盖根因。

## 后果

- 借鉴项目只提供设计输入，不自动构成语言契约。
- 当前实现状态不写入本 ADR；模块与入口以 `docs/architecture-diagram.md` 和源码为准。
- 需要改变语言语义或公共接口时，另写 Accepted ADR 与迁移说明。
