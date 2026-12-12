# Decision Log: 库模块声明化

**Date**: 2026-12-04

**Status**: Accepted（Amended by `ADR-frontend-type-system-rewrite`）

**Decision ID**: ADR-library-declaration-only

**Related**: `ADR-frontend-type-system-rewrite` §8.1、`docs/std-library-spec.md`、`docs/core-kernel-contract.md`

## 1. 决策

官方库与可被 `mod` / `use` 引入的库模块必须是声明化模块：

1. 模块顶层只允许声明（私有或 `pub`）与 `pub` 导出的编译期常量。
2. 私有顶层 `let` / `let mut`、非 `pub` 顶层常量与入口 `fn main` 均在编译期拒绝。
3. 导入库不执行模块体，不产生副作用；库行为不依赖导入顺序。
4. 可见性、导出签名、循环依赖与声明化规则由 ModuleGraph 在编译期检查。
5. 所有模块依赖在编译期闭合并预编译；运行期只消费预编译 `ControlProgram`，不读取或编译模块源码。

## 2. 语法 v2 判定

本决策替代旧 `import` / `export` / `task main` 判定：

| 旧判定 | v2 判定 |
|---|---|
| `import "..."` | `mod "..."` / `use "..."` |
| `export` 声明 | `pub` 声明 |
| `task main` | `fn main`（库模块禁止） |
| 动态导入编译模式 | ModuleGraph 编译期闭合；无运行期源码回退 |

## 3. 理由

库是依赖集合，不是脚本。声明化顶层保证导入无副作用、依赖可静态闭合、导出契约可在类型检查前验证，并使 bundle 与 `.morac` 能保持零源码执行。动态模块编译会破坏全程序静态保证，因此不保留兼容层或双轨入口。

## 4. 验证

- `tests/library_module_rules.rs`：库模块 HIR 顶层白名单。
- `tests/module_graph.rs`：循环、可见性、导出签名与稳定拓扑序。
- `tests/runtime_precompiled_only.rs`：运行期零源码读取与缺失预编译模块 fail closed。
- `docs/std-library-spec.md` S3.1–S3.4：官方库规范条款。
