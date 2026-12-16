# Decision Log: 值层形状代数 —— runtime 独立职责（与类型层符号代数不共享）

**Date**: 2026-11-29
**Version**: v0.113.0（单一 cutover 阶段）
**Status**: Accepted（已决策，已随 D1 入仓）
**Decision ID**: ADR-runtime-value-shape
**Related**: docs/core-kernel-contract.md §4 依赖方向、§5 单一事实源、§5.3 形状代数归属证据、§11

## 1. 背景与要解决的问题

内核契约 §5.3 已记录证据：Tensor 形状代数在仓内有两处实现——`src/typeck/tensor_rules/`
的类型层符号代数，与 `src/runtime/compute_dag.rs` 的值层具体维度计算。守卫把
shape-algebra 规则（标记只能落在 `src/typeck/tensor_rules/`）的 scope 限定为
syntax / hir / typeck / mir / common，runtime/ 与 value/ 不在 scope 内。

D1 把这个「scope 排除」升级为正式决策：记录两种表示、两个入口、为什么不能共享、
守卫 scope 的精确边界，以及唯一性如何由守卫断言保证。本 ADR 之后，该问题不再作为
缺口出现；契约 §11 第 10 条引用本文件。

## 2. 两种表示

### 2.1 类型层（编译期符号代数）

| 项 | 内容 |
|---|---|
| 表示 | `DimExpr`（`Known` / `Symbolic` / `Var` / `BinOp`，定义 `src/common/types/type_def.rs:41`）与 `ShapeType`（`src/common/types/shape.rs:7`，含 `Ranked` / `Unranked`） |
| 入口 | `broadcast_shapes`（`src/typeck/tensor_rules/dim.rs:64`）、`contract_dim`（`dim.rs:175`）、`tensor_binary_rule`（`elementwise.rs:49`）、`tensor_matmul_rule`（`matmul.rs:28`）、`matmul_ranked`（`matmul.rs:86`） |
| 产出 | 结果类型模板 + `RuleConstraint`（交给 HM 求解器合一；含元变量时最终维度由替换表决定） |
| 消费方 | `typeck::core`、`elaborate`（静态检查与类型推断） |
| 依赖方向 | 依赖 `common::types` + `typeck::solver`；不得被 runtime 依赖 |
| 失败语义 | 静态诊断（`TypeError` / `RuleViolation`） |

### 2.2 值层（运行期具体维度）

| 项 | 内容 |
|---|---|
| 表示 | `Vec<usize>` / `&[usize]` 具体运行期维度 |
| 入口 | `broadcast_shapes_dag`（`src/runtime/compute_dag.rs:4545`）、`matmul_shape_dag`（`:4574`）、`sum_axis_shape_dag`（`:4591`）——均为模块私有函数 |
| 产出 | 实际输出形状 `Vec<usize>`，或 `MoraError::Runtime` |
| 消费方 | `runtime::compute_dag` 的 DAG 构建、执行与反向图（autodiff） |
| 依赖方向 | 依赖 `common` / `value`；不得依赖 `typeck` |
| 失败语义 | 运行期错误（形状不兼容的广播 / matmul） |

## 3. 两个入口（时机不同，不可合并）

- 类型层入口在 elaborate 阶段被调用：输入是源码里的类型注解/推断元变量，输出是
  「结果类型模板 + 待求解约束」，此时维度可能仍是符号或元变量。
- 值层入口在运行期 DAG 构建时被调用：输入是已经知道的具体张量形状，输出必须是
  可直接分配内存的具体维度。

同一数学关系（广播 / 缩并）在两个时机被需要，但两侧的输入域、输出类型与失败语义都不同。

## 4. 为什么不能共享

1. **表示不同**：类型层必须保留符号维、通配维度与算术表达式，并要求「结果维度可能
   稍后才被求解」；值层必须是具体 `usize`，不能保留符号。强行共享只能把公共部分写成
   对 `usize` 或 `DimExpr` 之一参数化的新抽象，两侧各自仍是唯一实现者，抽象本身不减少
   代码量，只增加一层间接。
2. **依赖方向不同且互相禁止**：类型层依赖 `typeck::solver`；值层依赖 `common` / `value`。
   共享实现要么让 `runtime -> typeck` 成立（契约 §4 禁止边），要么把 solver 语义拖进
   runtime；两者都破坏依赖 DAG。
3. **产出与失败语义不同**：类型层产出「类型模板 + 约束」，失败是静态诊断；值层产出
   「具体形状」，失败是运行期错误。把两者压成一个返回类型会丢失约束或丢失运行期
   具体维度。
4. **求解时机不同**：类型层的约束要等 HM 求解器应用替换表后才能得到最终维度；值层
   没有求解步骤，必须立即给出结果。共享函数会隐含「值层也会调用求解器」的错误前提。

因此结论是：两侧实现同一族数学关系，但**不同源**；值层形状计算属 runtime 独立职责。

## 5. 守卫 scope 的精确范围

`tests/core_architecture_guard.rs` 的 shape-algebra 规则分两层：

1. **类型层标记**：`broadcast_tensor_shapes` / `contract_dim` / `matmul_shape` 三个标记
   只允许出现在 `src/typeck/tensor_rules/`；扫描范围是 `src/` 中除 `src/runtime/`、
   `src/runtime/value/` 之外的文件（即 syntax / hir / typeck / mir / common / lsp / cli）。
   runtime/value 被显式排除——它们出现的 `matmul_shape_dag` 等名字是值层函数，不是
   类型层标记。
2. **值层唯一性**（D1 新增）：
   - `fn broadcast_shapes_dag(`、`fn matmul_shape_dag(`、`fn sum_axis_shape_dag(` 必须
     恰 1 处定义，且定义文件必须是 `src/runtime/compute_dag.rs`；
   - 类型层入口 `fn broadcast_shapes(`、`fn contract_dim(`、`fn matmul_ranked(` 的定义
     必须全部在 `src/typeck/tensor_rules/`；
   - `src/runtime/`（含 `src/runtime/value/`）的代码行（去行注释后）不得出现 `use crate::typeck`。

以上规则与契约 §4 依赖矩阵互为双保险：依赖矩阵按 `use crate::` 边检查全部模块方向，
值层唯一性断言按函数定义位置检查「同一份代码是否被复制到另一侧」。

## 6. 唯一性如何保证（未来变更规则）

1. 类型层形状代数只允许在 `src/typeck/tensor_rules/` 演进；runtime 需要新形状规则时，
   在 `src/runtime/compute_dag.rs` 内按值层表示实现，不复用类型层函数、不引入反向依赖。
2. 若未来确实需要共享算法，唯一允许的路径是：在 `src/common/` 定义**前端中立**的算法
   （参数化到 `usize` 或一个中立 trait），由类型层与值层各自投影；同时必须新增守卫断言
   与 ADR 修订。**不允许** `runtime -> typeck`、**不允许** 把 `DimExpr` 塞进 runtime。
3. 两侧语义一致性由各自测试覆盖：类型层在 `src/typeck/tensor_rules/tests.rs`，值层在
   `src/runtime/compute_dag.rs` 的模块内测试与 autodiff 测试。

## 7. 决策

- **Accepted**：值层形状计算保留在 `src/runtime/compute_dag.rs`，类型层保留在
  `src/typeck/tensor_rules/`，两套表示、两个入口、不共享实现、不引入反向依赖。
- 契约 §5 第 14 行与 §5.3、§11 第 10 条同步引用本 ADR；守卫新增第 5 节的唯一性断言，
  并保持 `ALLOW = 0` 严格口径。
- 本阶段无后续动作；该主题不再以缺口形式出现在契约中。
