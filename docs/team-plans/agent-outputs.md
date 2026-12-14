# 各 agent 交付摘要

> 只记录可核对的事实：写域、关键交付、验证数字。详细方案见 `plans.md`，规则以契约为准。

## 方法表与 Tensor 规则（task-1…9）

| agent | 写域 | 交付 | 验证 |
| :--- | :--- | :--- | :--- |
| `builtin-methods` | `src/typeck/builtin_methods/` | 78 条内置方法（string/list/dict/Tensor） | 19 测试，含与 dispatch 一致性 |
| `trait-methods` | `src/typeck/trait_methods/` | TraitMethodTable（register/resolve/method_names） | 13 测试 |
| `ext-methods` | `src/typeck/ext_methods/` | 229 条签名（容器/运行时类型/7 个模块命名空间） | 24 测试 |
| `net-methods` | `src/typeck/net_methods/` | Tcp*/Tls* 四类接收者方法表 | 19 测试，双向一致性 |
| `tensor-rules` / `tensor-gaps` / `tensor-single-source` | `src/typeck/tensor_rules/`、`src/typeck/hm/infer.rs` | 规则提取 + 关联函数规则 + 删除 hm 侧重复代数（-387 行） | 26+5 单测；差分 `Some ⇒ 原路径同结果`；later 全仓 0 误报 |
| `hir-defects` / `method-gaps` | `hir_check.rs`、`lower.rs` | Tensor 桶 36→0；标量方法表；证据性结论（0 条表问题） | 普查缺口 330→299，错误 1,272→662 |

## HIR/HM 迁移（task-10…21）

| agent | 交付 | 数字 |
| :--- | :--- | :--- |
| `hir-hm-family1/2/3/4/6` | HIR 推断构造族 1–4、6；两阶段签名、方法分派、闭包、效果行 | 覆盖 236 → 9,196 → 14,660 → 15,233/15,233；误报 0 |
| `hir-effects` | 族 5b：效果行不动点、注解检查、import 投影 | 22 测试；覆盖 9,196 不降 |
| `hir-imports` | HIR import 符号预扫描（中性 ModuleDecl + 单一核） | 15 测试；20 文件合法程序 0 误报 |
| `effects-cst-hir` / `frontend-gaps` / `frontend-finish` | spawn/perform/handle 根治、EffectSig/kernel/macro 形参、export 扩展、effect/shared/IndexAssign lowering | 结构门禁 `hir_structure_differential`/`hir_keyword_invariant`；全仓翻译缺口 0 |

## 契约与切换（task-22…32）

| agent | 交付 | 关键数字 |
| :--- | :--- | :--- |
| `w0-contract-guard` | `core-kernel-contract.md`、`core_architecture_guard.rs`、`conformance_matrix`、10 范式 fixture | guard 6/6；旧栈删除后转为 strict |
| `c1-lower-typed` / `c1-5-hir-gaps` | `lower_typed`（HIR→SSA，零前端重入）；assign 修复；前端缺口 | 25 测试；255 目标全 ok |
| `c2a-elaborate-pipeline` | `elaborate`/`pipeline::compile_source`/CLI+VM 切换/kernel 搬家 | 全量 2157 passed；defer 静默截断修复（38 FnDef） |
| `c2b-delete-legacy` | 旧栈 29,651 行删除；LSP 缓存树切换；测试 137 文件迁移 | 全量 2006 用例；旧栈引用 0 |
| `c2c-semantics` / `c3a-frontend` / `c4-kernel-modules` / `c5-final-reds` | 旧检查语义迁移、前端缺口、kernel 类型检查上移、最后 9 红点 | 132 → 45 → 9 → **0 failed；2060 passed** |
| `c2d-structure` | `common/types` 数据模型；4 巨型文件拆分；守卫 strict | 80 文件 import 改写；核心区 0 超大文件；ALLOW=0 |

## 定稿与强类型（task-33、34）

| 任务 | 内容 | 状态 |
| :--- | :--- | :--- |
| D1（`d1-close-gaps`） | `HirLowerError` + `parse_hir` 定稿（44 处调用迁移）、宏展开阶段 ADR、值层形状 ADR、契约缺口清零、守卫新增断言 | 已完成（b5ed3a4；2 条回归测试随最终提交） |
| D2（`d2-strong-typing`） | 移除 imported-module 宽松模式、已知接收者未知方法报错、`is_covered_type` 收口、强类型负例、`strong-typing-policy.md` | 已完成：272 个 target / 2174 passed / 0 failed / 1 ignored；17 条负例；6 项残余豁免有证据 |
