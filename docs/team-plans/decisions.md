# 架构决策记录（ADR）索引

> 决策正文放在 `docs/decisions/` 下逐篇文件；本页只做索引与一句话结论。

## 本轮新增/相关 ADR

| ADR | 决策 | 影响 |
| :--- | :--- | :--- |
| [`../decisions/macro-expansion-phase.md`](../decisions/macro-expansion-phase.md) | 宏展开阶段：当前保持运行期 `macroexpand` + 模板替换（规范 §11.2，无 hygiene）；编译期卫生宏展开列为 P6-5 计划项，不在本阶段实现，也不留假实现 | 删除契约中“未实现 `expand_hir_macros`”缺口；守卫断言 `src/hir` 内无假实现 |
| [`../decisions/runtime-value-shape.md`](../decisions/runtime-value-shape.md) | 值层形状代数（`Vec<usize>`，执行期 broadcast/contract/matmul）与类型层形状代数（`DimExpr`/`ShapeType`，符号）**非同源**，各自唯一 home，不强行共享 | runtime 不依赖 typeck；守卫的 shape-algebra 规则 scope 排除 `runtime/`、`value/` |
| [`../decisions/strong-typing-policy.md`](../decisions/strong-typing-policy.md) | **已决策（D2，2026-11-29）**：强类型口径：`any` 是显式动态逃逸；Unknown 只作内部恢复；“允许漏报”只保留给含 open operand（Any/Unknown/TypeVar）的表达式，静态已知类型必须静态拒绝 | 导入模块体同严格口径；已知接收者未知方法报错；负例语料扩充（D2） |
| [`../decisions/no-borrowed-constraints.md`](../decisions/no-borrowed-constraints.md) | 既有：项目自治与不引入借用检查约束 | 保持 |

## 契约中的对应章节

| 主题 | 契约位置 |
| :--- | :--- |
| 唯一管线与锁死签名 | `docs/core-kernel-contract.md` §3.1–§3.2 |
| 依赖方向矩阵 | 同上 §3.3 |
| 单一事实源所有者 | 同上 §3.4 |
| 范式一致性矩阵 | 同上 §3.5 |
| 文件预算 | 同上 §3.6 |
| 数据模型 home 与共享策略 | 同上 §5 |
| 删除清单与完成判据 | 同上 §8、§11 |
