# R5 Guard-Shape Preflight Checklist

Source: approved migration plan [§3.9](../../frontend-type-system-rewrite-migration-plan.md#39-r5-守卫形态预演清单r0-交付).

R5 must complete every item below in the same cutover change set. The checklist is a preflight contract: do not reintroduce phase constants, compatibility branches, or intermediate documentation/code states while retiring the phase mechanism.

## Deleted phase assertions

- [ ] 删除 `CURRENT_PHASE`、`ALLOW`、`CUTOVER_COMPLETE` 及 `allow_list_only_contains_cutover_entries`。
- [ ] 删除契约头与 §1.1 中的 phase/ALLOW/完成态叙述。
- [ ] 删除只为相位迁移服务的临时分支与过期 ALLOW 检查。

## Retained structural assertions

- [ ] 依赖方向无环，`common → error`、`mir → typeck`、`runtime → syntax/hir/typeck/pipeline` 等禁止边为 0。
- [ ] `TypeckResults` 唯一 home 在 `src/common/`；`typeck` 生产、`mir/lower` 消费，结论缺失 fail closed。
- [ ] 编译期卫生宏单轨；运行期宏、`macroexpand`、`eval`、`quote`/`read`/`quasiquote`、`Value::Code` 与 REPL 入口为 0。
- [ ] 所有 `mod`/`use` 模块依赖编译期闭合；runtime 仅消费预编译 `ControlProgram`，无 `SourceCompiler`。
- [ ] `preserve_globals_at_exit` 字段、codec 载荷与 liveness/opt 分支为 0。
- [ ] 库模块 AST 顶层白名单：允许私有/`pub` 声明与 `pub` 编译期常量，拒绝私有 `let`/`let mut`、非 `pub` 常量与 `fn main`。
- [ ] `BYTECODE_VERSION` 在 codec 与守卫中均为 7，并有一致性断言；v6 fixture 被拒绝。
- [ ] 旧栈路径/符号删除台账保持严格 0。
- [ ] 测试迁移 manifest 满足 §4.1，登记数等于基线差值且原因非空。

## Same-change-set text/artifact assertions

- [ ] `docs/core-kernel-contract.md` 的新签名、章节、依赖矩阵与删除清单被守卫逐字读取通过。
- [ ] `docs/architecture-diagram.md` 的 `Last verified commit` 与 HEAD 一致。
- [ ] codec、守卫、契约、CHANGELOG 与测试分类在同一变更集内更新，无中间态。
