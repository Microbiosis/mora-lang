# 架构决策记录（ADR）索引

> 决策正文位于 [`../decisions/`](../decisions/)。状态统一为 `Proposed → Accepted → Superseded/Deprecated`；本页只做索引，不复制规则。

| ADR | 状态 | 决策摘要 |
|---|---|---|
| [`agent-context-authority.md`](../decisions/agent-context-authority.md) | Accepted | 规范/描述/历史/已知缺陷分级；冲突必须显式报告；测试分类与文档漂移门禁 |
| [`freeze-pseudo-bootstrapping.md`](../decisions/freeze-pseudo-bootstrapping.md) | Accepted | 冻结为去 Rust 化而重写宿主底层库的伪自举；宿主原语与纯 Mora 组合层永久分工 |
| [`strong-typing-policy.md`](../decisions/strong-typing-policy.md) | Accepted | 静态已知类型不得隐式放宽；`any` 是显式动态逃逸；Unknown 只作内部恢复 |
| [`macro-expansion-phase.md`](../decisions/macro-expansion-phase.md) | Accepted | 当前宏为运行期调用；编译期卫生宏整体列入 P6-5，不留假实现 |
| [`runtime-value-shape.md`](../decisions/runtime-value-shape.md) | Accepted | 类型层符号形状与值层具体维度不同源；runtime 不依赖 typeck |
| [`no-borrowed-constraints.md`](../decisions/no-borrowed-constraints.md) | Accepted | 外部项目流程不构成 Mora 硬约束；只遵循项目自身架构与工程原则 |
| [`circuit-numeric-contract.md`](../decisions/circuit-numeric-contract.md) | Superseded | 电路后端数值契约候选；数值语义部分由 D468 与规范 §3.6 取代 |
| [`llm-config-cascade.md`](../decisions/llm-config-cascade.md) | Deprecated | 对应 AI 编排原语已移除；仅保留设计历史 |

## 契约对应

- 唯一管线、锁死签名、依赖方向、单一事实源、文件预算：[`../core-kernel-contract.md`](../core-kernel-contract.md)。
- 当前实现与已知边界：[`../architecture-diagram.md`](../architecture-diagram.md)。
- 活跃里程碑：[`../p6_v0113_master_plan.md`](../p6_v0113_master_plan.md)。
