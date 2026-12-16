# Defect Remediation Plan — Frontend Rewrite Mapping

> **Status**: Descriptive historical mapping; not an independent normative source.
>
> **Authority**: `ADR-frontend-type-system-rewrite` is Accepted and normative. This file records how the older remediation stages and decisions map into that ADR; it does not recreate missing historical plan text or revive superseded behavior.

## 1. Superseded decisions

| 旧决策 | 状态 | 替代契约 |
|---|---|---|
| D4 / `ADR-typeck-results-shrink`：把 TypeckResults 从 10 张表收缩到 4 张，并移除 LSP 命名函数返回类型能力 | Superseded by `ADR-frontend-type-system-rewrite` | `common::TypeckResults` 成为 lowering 强制消费的中立结论契约；按 ADR §4.3 重建，不采用 10→4 收缩方案 |
| D5-B / §0.6.2–§0.6.3：检查类 `as` 失败走运行期 `MoraError`，转换方法共用错误通道 | Superseded by `ADR-frontend-type-system-rewrite` | 检查类 `as` 返回 `Result<T, CastError>`；常量失败编译期拒绝、常量成功折叠但保留 Result；`to_dtype/to` 为显式 RNE 量化；`to_int/to_float` 保持纯 `T` + 运行期 `MoraError` 并增加 lint |

## 2. S0–S3 scenario mapping

| 旧阶段 | 新阶段 | 内容 |
|---|---|---|
| S0 探针门禁 | R0 | 70 个缺陷探针的分层 manifest 与门禁 |
| S1 解析器 / 标签 / 数值 | R1 + R2 | 语法 v2、`'outer:` 标签、数值 Result 与结论驱动 lowering |
| S2 格式化语义保持 | R1 + R2 | CST/formatter 保真，运行 stdout/exit 对拍 |
| S3 dict / 未知方法 / 负维度 | R2 | dict 可空下标、静态已知 dict 未知成员拒绝、负维度静态拒绝 |

R2 是第一条端到端验收切片；后续模块、宏、LSP、语料与字节码工作分别由 R3–R5 承接。

## 3. Follow-up ADR checklist

- `ADR-frontend-type-system-rewrite`：前端、类型系统、ModuleGraph、卫生宏、诊断、lowering、运行期边界与 v8 的总契约。
- `ADR-strong-typing-policy`：继续有效，并由 frontend ADR 修订 dict 未知方法与显式 `as` 条款。
- `ADR-library-declaration-only`：库模块声明化政策，语法判定迁移到 `mod` / `use` / `pub` / `fn main`。
- `ADR-macro-expansion-phase`：Superseded by `ADR-frontend-type-system-rewrite`；仅保留历史记录。
- `ADR-runtime-value-shape`：类型层符号代数与值层具体维度保持不同源。
