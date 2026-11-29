# 团队方案汇总（按阶段）

> 每个任务的完整方案保留在团队任务板描述中；这里做压缩汇总，便于评审时快速对照“计划 vs 结果”。

## 0. 任务板全表

| 任务 | 标题 | 状态 |
| :--- | :--- | :--- |
| task-1 | builtin 方法表：按接收者类型 + 方法名给出返回类型 | completed |
| task-2 | trait 方法表：按接收者类型解析 trait 方法 | completed |
| task-3 | 扩展方法表：容器/运行时类型 + 模块命名空间 | completed |
| task-4 | Tensor 规则纯函数提取（行为等价重构） | completed |
| task-5 | 网络接收者方法表（Tcp*/Tls*） | completed |
| task-6 | Tensor 规则缺口 86 条收口 | completed |
| task-7 | Tensor 规则单一事实源：删除 hm 侧重复的规则代数 | completed |
| task-8 | hir_check 上层缺陷：36 条 Tensor 桶 + Union 方法语义 | completed |
| task-9 | 方法表缺口 33 条：诊断并补齐（标量/容器/Union 之外） | completed |
| task-10 | HIR 化 HM 推断：迁移第一个构造族（字面量/变量/let/二元/调用/if） | completed |
| task-11 | 根治 spawn/perform/handle：CST 语法 + HIR lowering + 删除 hir_hm 白名单 | completed |
| task-12 | hir_hm 构造族 2：容器 + 成员访问 + Export 透明遍历 | completed |
| task-13 | HIR import 符号预扫描（单一事实源：提取前端中立的 import 收集核心） | completed |
| task-14 | hir_hm 构造族 3：FnDef 体推断（两阶段签名 + Return 约束 + 重新泛化） | completed |
| task-15 | 补前端缺口：EffectSig lowering、kernel/macro 形参、export trait/macro/kernel | completed |
| task-16 | effect row 前置 + kernel shared + IndexAssign（CST/HIR 层） | in_progress |
| task-17 | hir_imports 投影 kernel/macro 形参 + hir_check 覆盖新暴露表达式 | in_progress |
| task-18 | 收尾：effect_annotation/shared/IndexAssign 的 HIR lowering | completed |
| task-19 | 族 5b：HIR 效果行推断（迁移 precompute_fn_effect_rows / tree_effect_row） | completed |
| task-20 | 族 4：impl/trait 方法体 + 闭包体 + MethodCall 分派（复用纯函数表） | completed |
| task-21 | 族 6：收口剩余未覆盖构造（Try/DynTrait/TensorSlice/Pipe/Quasiquote 及子树） | completed |
| task-22 | W0：内核契约文档 + 架构守卫测试 + 范式矩阵骨架 + 状态表校准 | completed |
| task-23 | C1：lower_typed（HIR→ControlProgram）——旧 lowering 的前端重入全部移除 | completed |
| task-24 | C2：elaborate + pipeline + 生产入口切换 + 旧栈一次性删除 | pending |
| task-25 | C1.5：HIR 前端缺口修复（assign 已修；复合模式/TensorSlice/Try/DynTrait/Pipe/Quasiquote/Worker/Transaction/Select） | in_progress |
| task-26 | C2a：elaborate + pipeline + 生产入口切换（同阶段第一步） | completed |
| task-27 | C2b：LSP 切换 + 旧栈源码/测试彻底删除 + 守卫严格 0 | in_progress |
| task-28 | C2c：把旧检查器静态检查语义迁入 hir_hm（132 个失败用例归零） | completed |
| task-29 | C3a：CST/HIR 前端缺口修复（语句体闭包/select 臂/泛型闭包/花括号组合/迁移旧文件读取测试） | completed |
| task-30 | C4：kernel 静态检查上移 + 导入模块推断/pipeline 语义收口 | completed |
| task-31 | C5：最后 9 个红点收口（LSP hover 签名/omega 切片/randn dtype/stage3c 完整性诊断/proptest 装置/LSP 深递归） | completed |
| task-32 | C2d：结构收口（数据模型迁 common + 拆分 4 个巨型文件 + 守卫 CUTOVER_COMPLETE） | completed |
| task-33 | D1：清掉契约 3 个既有缺口（parse_hir 定稿 / 宏展开阶段决策 / 值层形状 ADR） | in_progress |
| task-34 | D2：强类型收口（去掉迁移期宽松口径，静态拒绝已知类型上的错误） | in_progress |

## 1. 方法表与 Tensor 规则阶段（task-1…9）

- **目标**：把旧 HM 里散落的方法返回类型判定收敛为“按接收者分表的纯函数”，并把 Tensor 形状/dtype/device 代数从旧检查器抽成单一事实源。
- **方案要点**：四张接收者表（builtin 四类容器 / trait / ext 容器与运行时类型 / net 四类网络 + 7 个模块命名空间）+ Tensor 规则（matmul、逐元素、关联函数、共享工具）；规则必须有单一来源（dispatch 或旧 HM 分支），未知返回 `None`，禁止发明。
- **结果**：方法表缺口 1,289 → 16；Tensor 桶 36 → 0；tensor 规则在 hm 侧的重复实现被删除（-387 行），旧实现与新规则改为“规则短路 + 元变量回退”的单一求解路径。

## 2. HIR 化推断阶段（task-10…21）

- **目标**：把 HM 推断从 `MirWitness` 迁到 HIR，使新前端可独立完成类型检查，同时覆盖全部语言范式。
- **方案要点**：复用 HM 求解器（unify/generalize/env/omega）不重写；构造族 1→6 递增覆盖（字面量/变量/let/二元/调用/if → 容器/成员 → FnDef 体 → impl/trait/闭包 → 剩余构造）；效果行独立不动点（Perform 收集、Handle 吸收、调用合并）；import 用“中性 ModuleDecl + 共享核”提取，避免复制导入规则；差分门禁采用单向方向（旧合法 ⇒ 新无错，允许漏报、禁止误报）并统计覆盖表达式数。
- **结果**：覆盖 236 → 15,233/15,233（100% HIR 表达式有结论）；误报 0；新增 `hir_hm_effects`(22)/`family3`/`family4`/`family6` 等套件；`spawn/perform/handle` 的 CST→HIR 根治（发现零 ErrorNode 下的静默错位）。

## 3. 契约与执行管线切换阶段（task-22…32）

- **用户指令转折点**：取消多阶段共存，旧栈与迁移期门禁**立即删除**；整个迁移收敛为一个 cutover 阶段。
- **契约（W0）**：`docs/core-kernel-contract.md` 锁定唯一管线（CST→HIR→elaborate→TypedHIR→lower_typed→ControlProgram→VM）、锁死签名、依赖 DAG、单一事实源所有者表、10 范式矩阵、文件预算、删除清单；`core_architecture_guard.rs` 用源码文本扫描强制（依赖矩阵/唯一 home/预算/删除清单/文档-代码签名一致）。
- **lower_typed（C1）**：保留 SSA 构造、只换遍历层为 HIR；删除 `resolve_std_module`/`ParserV3` 重入；`ImportedModuleInfo` 提供模块元信息；新路径测试不走旧管线对照。
- **elaborate + pipeline（C2a）**：`elaborate(hir, modules)`、`compile_source`、CLI/VM/REPL 切换；VM eval 改为注入编译闭包；导入模块递归编译；kernel 证明数据/算法迁 common/typeck。
- **旧栈删除（C2b）**：删除 15 文件 29,651 行（parser_v3/witness/lower/check_mir/hm/dispatch/parsed_doc_v3），137 个测试文件迁移；LSP 改为 `CachedDocumentTree{cst,hir,snapshot}` 且请求期零重算。
- **语义补齐（C2c/C3a/C4/C5）**：旧检查器静态语义迁入 hir_hm（tensor 规则接线、omega 形状、调用契约、kernel 类型、重复名义、完整性诊断）；前端补语句体闭包/select 臂/泛型闭包/花括号块/trait 父链/@tag；最后 9 红点归零。
- **结构收口（C2d）**：Type/ShapeType/DeviceType/EffectRow/TypeHint 迁 `src/common/types/`；拆 4 个巨型文件；`CUTOVER_COMPLETE=true`、ALLOW=0。
- **结果**：全量 259 套件 / 2060 passed / 0 failed；旧栈 grep 0；examples e2e PASS。

## 4. 定稿与强类型阶段（task-33、34）

- **D1（定稿，已完成）**：`parse_hir(source, ids) -> Result<HirProgram, Vec<HirLowerError>>` 定稿并迁移 44 处调用；宏展开阶段 ADR（当前运行期 macroexpand/模板替换，编译期卫生宏归 P6-5，不留假实现）；值层形状 ADR（与类型层非同源，守卫 scope 排除）；契约缺口清零。
- **D2（强类型收口，已完成）**：移除导入模块宽松模式（模块体与根程序同严格口径，暴露的 std 错误逐条修源码）；静态已知接收者的未知方法必须报错；`is_covered_type` 仅作“可施加约束”判定、不得当跳过检查的逃逸口；“允许漏报”只保留给含 open operand 的表达式；新增强类型负例语料与 ADR `strong-typing-policy.md`。

## 4.1 阶段 4 结果

- D1：`parse_hir` 定稿（`HirLowerError`、44 处调用迁移、不返回半成品程序）；两篇 ADR；契约 §11 十条判据全勾；守卫新增值层形状唯一性/宏假实现/缺口清零断言；提交 `b5ed3a4`。
- D2：`imported_module` 宽松模式删除；已知接收者未知方法静态报错（含闭合方法集谓词与 6 项有证据的残余豁免）；`is_covered_type` 收口并堵住 `unknown` 注解逃逸；std 修复 2 处、补规则 6 组；`tests/strong_typing.rs` 17 条负例；ADR `strong-typing-policy.md`。
- 最终门禁（合并树，串行）：**260 套件 / 2083 passed / 0 failed / 1 ignored**；guard 6/6；fmt/clippy 0；`允许漏报`、`imported_module` grep 均 0；旗舰 e2e PASS。

## 5. 方案与结果的偏差记录（重要）

| 偏差 | 处理 |
| :--- | :--- |
| `hir_hm` 拆分脚本误删 39 个自由辅助函数（无 git 备份） | 按调用点重写到 `type_util.rs`（742 行），全量 2060 用例验证；5 处行为差异逐条修回并记录 |
| C1.5 被中断后前端缺口未完成 | 由 C3a 续作补齐（语句体闭包/select/泛型闭包/花括号/trait 父链等） |
| C2b 删除旧栈后全量 132 失败 | 归属是“旧检查器语义未迁入”，由 C2c/C4/C5 分批迁移归零；未靠改测试放水 |
| 双 agent 并发导致 LNK1104/构建互相干扰 | 后续改为写域隔离 + 最终门禁由单一 agent 在合并树执行 |
