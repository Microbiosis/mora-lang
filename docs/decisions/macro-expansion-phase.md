# Decision Log: 宏展开阶段 —— 运行期宏调用（编译期卫生宏列入 P6-5）

**Date**: 2026-11-29
**Version**: v0.113.0（单一 cutover 阶段）
**Status**: Superseded by `ADR-frontend-type-system-rewrite`（本文件仅保留历史决策记录）
**Decision ID**: ADR-macro-expansion-phase
**Related**: docs/core-kernel-contract.md §2 / §3 / §11、docs/mora-spec.md §11.2 / §11.6、
docs/tree_architecture_design_plan.md §3.2.3

## 0. R3-3 取代说明

本 ADR 记录的是 v0.113.0 阶段将宏冻结为运行期调用的历史决策。R3-3 已按
`docs/decisions/frontend-type-system-rewrite.md` §8.2 将宏迁移为 owned-HIR 编译期卫生展开，
并删除运行期宏与语言级 `macroexpand`。因此本文件仅作历史记录，不再构成当前规范；
下文「当前语义」「本阶段不做」等表述均指该历史阶段。

## 1. 背景与要解决的问题

内核契约曾把 `pub fn expand_hir_macros(hir: HirProgram, ids: &mut NodeIdGen) -> MoraResult<HirProgram>`
登记为「锁死签名 + 未实现项（FIXME(cutover)）」。这个登记隐含一个假定：宏展开是 `parse_hir`
之后、`elaborate` 之前的编译期阶段，需要在本阶段落地。D1 核对现状后得到的结论相反：
当前宏语义是**运行期宏调用**，不存在编译期展开阶段。本 ADR 记录该事实、决策与 P6-5 的
实施前置，从而把 `expand_hir_macros` 从本阶段缺口清单移入计划项。

## 2. 当前语义（代码与实测证据）

### 2.1 编译期只保留宏定义，不做展开

- HIR 保留宏定义：`HirStmtKind::MacroDef { name, params, body }`
  （`src/hir/node.rs:403`；CST → HIR lowering 在 `src/hir/lower/stmt.rs:357`）。
- 降级到 ControlProgram 时宏定义变成 `ControlInst::RegisterMacro` + `FunctionKind::Macro`
  子函数（`src/mir/control/lower/stmt.rs:580`；VM 侧 `src/runtime/vm/engine.rs:3479`）。
- 因此 HIR/SSA 阶段没有任何「宏调用 → 宏体 AST」替换；宏调用点在 HIR 里就是普通
  `HirExprKind::Call`，名字解析到运行期 `Value::Macro`。

### 2.2 宏调用是运行期函数调用

- `Value::Macro { name, params, program, fn_id, globals }` 的调用分支把宏体压成普通脚本帧执行
  （`src/runtime/vm/builtins.rs:4668` 一带；宏形参个数在帧物化时检查，
  `src/runtime/vm/continuation.rs:760`）。
- 内建 `macroexpand(name, args)`：类型层签名登记在 `src/typeck/methods/registry/tables.rs:73`，
  运行期 builtin 名单在 `src/runtime/builtins/registry.rs:33`；VM 用
  `CallAction::MacroExpand`（`src/runtime/vm/builtins.rs:38`、`:57`）转到
  `schedule_macroexpand`（`src/runtime/vm/engine.rs:1190`），按宏定义形参表校验实参个数后
  执行宏体，返回值就是宏体的运行结果。
- 实参在调用前求值：实测探针（2026-11-29，`target/debug/mora.exe`）

  ```mora
  macro when2(condition, body)
    if condition then
      body
    end
  end
  when2(false, print("SIDE_EFFECT"))
  ```

  输出 `SIDE_EFFECT`，即宏实参先于宏体求值。它与规范 §11.2 的表述「当前宏为简单模板替换，
  无 hygiene；宏参数在调用者作用域中展开」（`docs/mora-spec.md:940`）不是同一机制：
  当前实现按值传参、宏体作为宏定义环境里的函数执行。规范文本与实现的对齐属于 P6-5 的
  规范修订范围（见第 5 节），不在 D1 内改语义。

### 2.3 现有测试证据（运行期宏路径）

- `tests/e2e.rs:414` 的 `e2e_macro_define_and_expand_runs` 与 `:424` 的
  `e2e_macro_advanced_runs`，fixture 为 `tests/fixtures/e2e/macro_def.mora`、
  `tests/fixtures/e2e/macro_advanced.mora`（宏定义、多参、嵌套调用、递归宏）。
- `tests/builtin_census_gapfill.rs:61` 的 `macroexpand_is_variadic`（实参个数由宏形参表决定）。
- `tests/e2e_builtins_v087.rs:245` 的 `v087_macroexpand_basic` 与多参用例（`macroexpand` 返回值）。
- `tests/macro_body_typeck.rs`（宏体的类型检查诊断，含合法宏体不得误报的回归）。

## 3. 决策

**本阶段（v0.113.0 单一 cutover）宏展开阶段冻结为「运行期宏调用」，不引入编译期
`expand_hir_macros`，也不保留占位/假实现。**

具体约束：

1. `parse_hir` 不做宏展开；HIR 保留 `MacroDef`，宏调用按普通 `Call` 降低（现状即目标状态）。
2. 契约 §3 不再把 `expand_hir_macros` 登记为锁死签名；它整体移入 P6-5 计划项。
3. `src/` 中该符号出现次数严格为 0（守卫断言），避免「签名占位」被误当成落地。
4. 运行期宏路径必须保持测试覆盖（守卫逐项断言第 2.3 节的测试与 fixture 存在），
   不允许用删除测试的方式宣称「已决策」。

## 4. 为什么本阶段不做编译期卫生宏展开

1. **会改变现有语义**：当前宏调用是实参先求值、宏体运行后返回一个值；编译期展开会变成
   调用点语法替换（是否求值、何时求值、返回什么都会变）。`macroexpand` 内建与
   `macro_def.mora` / `macro_advanced.mora` 的现有行为都会改变。按 AGENTS.md §6，
   语义变更必须显式版本化，不能用「兼容层」掩盖。
2. **需要完整设计，而当前只有地基**：仓库已有 `ExpansionTable` / `ExpansionFrame`
   （`src/hir/span.rs`）、`MacroScopeSet` / `MacroScopeTable`（`src/hir/scope.rs`）、
   `clone_reidentified`（`src/hir/clone.rs`）。但以下规则尚未定义：
   宏模板在 HIR 内的表示、展开时机、gensym 命名与 hygiene 作用域、定义者作用域与
   调用者作用域的引用解析、嵌套展开的帧与诊断位置映射、递归展开上限、以及与运行期
   `macroexpand` / `eval` 的关系（统一还是迁移）。
3. **半成品会制造两套语义**：若本阶段只落签名与模板替换，会形成「运行期宏调用 +
   编译期宏展开」并存，直接违反单一管线、无兼容层的项目约束（AGENTS.md §0 / §6）。
4. **本阶段目标是缺口清零，不是新语言特性**：D1 的验收要求是「把已登记缺口变成已决策/
   已定稿」，不是把 P6-5 的设计工作伪装成签名落地。

## 5. P6-5 实施前置与验收清单

实施前置（全部完成才允许开工）：

- [ ] 宏模板在 HIR 内的表示定稿（模板节点、参数占位、展开后 NodeId 分配规则）；
      禁止「把 CST 文本重新喂给 parser」的隐式二段解析。
- [ ] hygiene 规则定稿：定义者作用域 / 调用者作用域、gensym 命名、MacroScopeSet 传播、
      自由变量捕获与遮蔽规则。
- [ ] ExpansionTable 帧语义定稿：调用点与模板定义点双位置、嵌套展开 backtrace、
      诊断位置映射。
- [ ] 与运行期 `macroexpand` / `eval` 的迁移策略定稿：语义变更走显式版本化（breaking），
      不允许两套宏语义并存。
- [ ] 规范 §11.2 重写、conformance fixtures 与 e2e 同步迁移。

验收清单（P6-5 交付时必须全部满足）：

- [ ] 展开前后 HIR 的阶段约定全仓一致（宏调用节点要么不进入 elaborate，要么由 elaborate
      前的唯一展开阶段消除；不存在两条路径）。
- [ ] 同 Span 多 NodeId 零碰撞；多次展开后全局 NodeId 严格无重复，含「重复 ID 负测试必拒收」。
- [ ] 展开帧能回溯到调用点，诊断位置正确。
- [ ] 展开后 elaborate 对全部表达式节点给出类型结论（与 conformance matrix 同口径）。
- [ ] `macroexpand` 语义一致或显式弃用，并在 CHANGELOG 记录迁移路径。
- [ ] 守卫断言 `expand_hir_macros` 为真实实现（跨文件行为测试，不只靠文本探针）。
- [ ] 全量套件、fmt、clippy 全部通过。

## 6. 当前守卫（tests/core_architecture_guard.rs，6/6 内嵌断言）

1. 契约不得登记该 API 的 FIXME/未落地项（缺口清零断言）。
2. `src/` 不得出现 `expand_hir_macros`（严格 0，防假实现）。
3. `PLANNED_APIS` 不得再登记 `expand_hir_macros`。
4. 运行期宏路径测试证据逐项存在：`tests/e2e.rs`（两个 e2e 用例）、
   `tests/builtin_census_gapfill.rs`、`tests/e2e_builtins_v087.rs`，
   以及 `tests/fixtures/e2e/macro_def.mora`、`macro_advanced.mora` 两个 fixture。
