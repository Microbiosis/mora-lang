# Mora 核心内核契约（单一 cutover 阶段）

CURRENT_PHASE = cutover

本文件是核心内核的规范契约，也是 tests/core_architecture_guard.rs 的文本依据。它约束四棵树
（CST / HIR / Typeck / Kernel IR）与唯一执行管线（ControlProgram -> 堆帧状态机 VM）的边界：
谁拥有数据、谁能依赖谁、公开签名是什么、规模预算多大、哪些旧实现必须在本次 cutover 内删除。

本阶段（cutover）只有一种 phase 值，不存在任何后续 phase 值（`Allow.phase`）。ALLOW 的 phase 字段只能写 cutover；
当前 ALLOW = 0 条、CUTOVER_COMPLETE = true，守卫处于严格口径：依赖禁止边目标 0、旧栈符号
严格 0、旧栈路径必须不存在、数据模型唯一 home、核心四组 + 中立层（src/common）单文件有效行 <= 2000、runtime/value
只降不增。行数口径为「有效行」（非纯空白行）。

`ADR-frontend-type-system-rewrite` 的 R0–R5 是 `CURRENT_PHASE = cutover` 内的执行子阶段，不引入新的
`Allow.phase` 值，也不产生 R0–R5 的 ALLOW 条目。`CUTOVER_COMPLETE = true` 记录既有 C2d 结构收口基线，
不是 R0–R5 的进度标志；新重写的完成判据由该 ADR §13 与 Descriptive 迁移计划 A1–A12 定义。R5 必须在
单一变更集内完成新栈接线、旧路径删除、守卫翻转、v7 与相位机制退役：`CURRENT_PHASE`/`ALLOW`/
`CUTOVER_COMPLETE` 全部删除，永久结构断言折叠为 `core_architecture_guard` 的常驻断言。

---

## 1. 契约地位与阶段

- 唯一执行管线：所有 Mora 程序最终只经过 ControlProgram SSA IR 交给 runtime::vm::execute_program；
  存在且仅存在一条执行路径（设备算子经 TensorComputeDag / KernelProgram 下沉硬件后端）。
- 前端正交建树：CST（src/syntax/）-> HIR（src/hir/）-> Typeck 结论（src/typeck/）三棵编译期树，
  各自所有权树或不可变 Arc 红绿树，禁裸 u32 Arena、禁把编译期树不变量降级为运行期校验。
- 旧前端栈与迁移期对照门禁测试已全部删除，源码树不保留兼容层。
- 结构收口（C2d）已完成：语言类型数据模型迁 src/common/types/，四个超大文件按职责拆分，
  依赖禁止边清零，旧栈符号/路径严格 0，守卫进入严格口径。

### 1.1 前端重写子阶段与守卫语义

| 项目 | 规定 |
|---|---|
| 唯一 phase | `CURRENT_PHASE = cutover` |
| 执行子阶段 | R0–R5，仅记录在 Descriptive 迁移计划中 |
| `ALLOW` | 始终为空；不得为 R0–R5 登记临时豁免 |
| `CUTOVER_COMPLETE` | 既有 C2d 基线状态，不表示 R0–R5 进度 |
| 新重写完成判据 | `ADR-frontend-type-system-rewrite` §13 + 迁移计划 A1–A12 |
| R5 原子动作 | 单一变更集内完成新栈接线、旧路径删除、守卫翻转、字节码 v7 与架构提交戳 |
| R5 相位退役 | 删除 `CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE`；永久结构断言折叠为 `core_architecture_guard` 常驻断言 |

## 2. 唯一执行管线（7 段 + owner）

> 待修订：本节 7 段管线是 `ADR-frontend-type-system-rewrite` 之前的现状；目标管线增加 ModuleGraph 与编译期宏，R3/R5 落地。

| 段 | 职责 | 输入 -> 输出 | owner（模块） | 当前状态 |
|---|---|---|---|---|
| 1 | 无损词法 | Source -> Lexeme 流 | src/syntax/lexer.rs | 已落地（C1） |
| 2 | 容错解析 | Lexeme -> Red-Green CST | src/syntax/parser.rs / green.rs / red.rs | 已落地（全仓零 ErrorNode、无损往返） |
| 3 | HIR 构造 | CST -> HirProgram（NodeId + HirSpan + MacroScope） | src/hir/lower/（mod / stmt / expr / type_ref）+ error.rs / clone.rs / span.rs / scope.rs | 已定稿：parse_hir 返回 Result<HirProgram, Vec<HirLowerError>>；宏展开阶段见 ADR docs/decisions/macro-expansion-phase.md |
| 4 | elaborate（类型精化） | HirProgram + VirtualModules -> TypedHirProgram / AnalysisSnapshot | src/typeck/elaborate.rs（实现：hir_hm 目录） | 已落地（C2a） |
| 5 | lower（单向降级） | TypedHirProgram + TypeckResults -> ControlProgram | src/mir/control/lower/（lower_typed） | 已落地（C1）：只消费结构化结论，缺失即 fail closed |
| 6 | SSA 验证与优化 | ControlProgram -> ControlProgram | src/mir/control/ir/（verify_program）/ opt.rs（optimize_program） | 已落地 |
| 7 | VM 执行 | ControlProgram -> Value | src/runtime/vm/{engine,builtins,continuation}.rs | 已落地（O(1) 尾调用 + 多发定界续延） |

正交 Tree 3（不占执行管线段）：KernelProgram 值语义树 + SharedBoundsProofs -> GPU 后端
（PTX / SPIR-V / MSL / CPU），owner 为 src/common/kernel_ir.rs + src/runtime/gpu/（已落地，
SharedSiteId 值语义、MORABC02 v4）；共享内存边界证明算法在 src/common/kernel_bounds.rs，
omega 线性算术求解器在 src/common/omega.rs（中立层，typeck 与 runtime 共同消费）。

范式矩阵（tests/conformance_matrix.rs）按对外可观测的六段断言：CST（段 1-2）、HIR（段 3）、
elaborate（段 4）、lower（段 5）、VM（段 6-7）、LSP（消费者通道，不参与执行管线）。

## 3. 锁死签名

以下签名是本阶段收敛到的唯一公开入口，守卫逐字断言本文档包含这些行。

~~~rust
pub type VirtualModules = HashMap<String, String>;
pub fn parse_hir(source: &str, ids: &mut NodeIdGen) -> Result<HirProgram, Vec<HirLowerError>>;
pub struct HirLowerError { pub span: Option<Span>, pub message: String, diagnostic: Option<Diagnostic> }
impl HirLowerError { pub fn new(span: Option<Span>, message: impl Into<String>) -> Self; pub fn diagnostic(&self) -> Option<&Diagnostic>; pub fn external_position(&self) -> Option<(usize, usize)>; }
impl fmt::Display for HirLowerError
impl std::error::Error for HirLowerError
pub fn elaborate(hir: HirProgram, modules: Option<&VirtualModules>) -> Result<TypedHirProgram, Vec<TypeError>>;
pub fn elaborate_for_lsp(hir: &HirProgram, modules: Option<&VirtualModules>) -> AnalysisSnapshot;
pub fn lower_typed(typed: &TypedHirProgram, results: &TypeckResults) -> MoraResult<ControlProgram>;
pub struct CompiledProgram { pub typed_hir: TypedHirProgram, pub control: ControlProgram, pub modules: Vec<(String, CompiledModule)> }
pub fn compile_source(source: &str, modules: Option<&VirtualModules>, opt: OptLevel) -> MoraResult<CompiledProgram>;
~~~

`HirLowerError.diagnostic` 是私有结构化诊断载荷；公开调用方通过 `diagnostic()` 读取，不能直接构造或修改该字段。

宏展开由 `typeck::macros::expand_macros(hir, ids)` 在类型检查与 lowering 之前执行：
宏定义保留为 owned HIR 模板，调用点在 HIR 上替换，参数、NodeId、MacroScopeSet 与
ExpansionTable 双位置帧随展开传播。运行期宏与语言级 `macroexpand` 已移除；旧
[ADR-macro-expansion-phase](decisions/macro-expansion-phase.md) 的运行期决策由本契约与
`docs/decisions/frontend-type-system-rewrite.md` §8.2 取代。

| API | 目标文件 | 当前状态 |
|---|---|---|
| VirtualModules | src/typeck/modules/mod.rs | 已定稿：VirtualModules（HashMap<String, String> 的别名） |
| parse_hir | src/hir/lower/mod.rs | 已定稿：parse_hir（签名与第 3 节逐字一致；失败返回 Vec<HirLowerError>，不返回半成品程序） |
| HirLowerError | src/hir/error.rs | 已定稿：HirLowerError（公开字段 span / message；私有 diagnostic: Option<Diagnostic>；公开方法 new / diagnostic / external_position；实现 Display / Error） |
| elaborate | src/typeck/elaborate.rs | 已定稿：elaborate（hir_hm::infer_program_with_modules -> TypedHirProgram） |
| elaborate_for_lsp | src/typeck/elaborate.rs | 已定稿：elaborate_for_lsp（AnalysisSnapshot::from_results） |
| lower_typed | src/mir/control/lower/mod.rs | 已定稿：lower_typed（签名与第 3 节逐字一致；显式消费 TypeckResults） |
| CompiledProgram | src/pipeline.rs | 已定稿：CompiledProgram（typed_hir + control + 递归导入模块） |
| compile_source | src/pipeline.rs | 已定稿：compile_source（三类错误通道：语法/类型/其它） |

本阶段无未落地项：上表全部条目为已定稿，第 11 节不再保留任何缺口条目。

## 4. 依赖方向 DAG

> 待修订：本节仍允许 `common → error` 与 `SourceCompiler`/`eval`/未预编译模块依赖；`ADR-frontend-type-system-rewrite` 将移除这些路径，R3/R5 落地。

允许依赖（自下而上，不得逆向）：

| 层 | 允许依赖 |
|---|---|
| src/common/ | 仅 crate::error 与 std（叶子层；类型数据模型与中立算法 home） |
| src/syntax/ | src/common |
| src/hir/ | src/syntax、src/common |
| src/typeck/ | src/hir、src/common |
| src/mir/ | src/common、src/value、src/hir（执行 IR 与值语义） |
| src/runtime/ | src/common、src/mir、src/value |
| src/lsp/ | src/syntax、src/hir、src/typeck、src/mir、src/common |
| src/cli/ | 全部（最外层驱动） |

禁止边（守卫规则，当前严格 0，无 ALLOW）：typeck -> mir::control、typeck -> runtime、
mir -> typeck、mir -> parser_v3、runtime -> syntax / hir / typeck / parser_v3、hir -> typeck、
syntax -> 除 common 外任何逻辑模块、common -> 任何逻辑模块。

消除记录：数据模型（Type / ShapeType / DeviceType / TypeVarId / DimExpr / DimOp / EffectRow /
TypeHint）迁 src/common/types/ 后，hir / mir / runtime 只依赖 common::types；nominal 定义
（StructTypeDef / EnumTypeDef / NominalRegistry）迁 common 且 TypeckResults 迁入
src/hir/results.rs，hir -> typeck 边消失；共享内存边界算法与 omega 求解器迁 common 后
runtime -> typeck 边消失（kernel_compiler 只依赖 common::kernel_bounds）。

## 5. 单一事实源所有权表

> 待修订：`TypeckResults` 的 home 将从 `src/hir/results.rs` 迁至 `src/common/`，由 `typeck` 生产、`mir/lower` 强制消费；R2/R5 落地。

| # | 概念 | 唯一所有权位置 | 禁止 | 守卫断言 |
|---|---|---|---|---|
| 1 | 节点身份 NodeId / NodeIdGen | src/hir/id.rs | 外部铸造、复制分配器 | -- |
| 2 | HIR 所有权树 HirProgram / HirStmt / HirExpr / HirPattern | src/hir/node.rs、src/hir/program.rs | 裸 u32 Arena、Clone 隐式复制身份 | -- |
| 3 | 位置与展开溯源 HirSpan / ExpansionTable | src/hir/span.rs | 按 Span 回填 NodeId | -- |
| 4 | 宏卫生作用域 MacroScopeTable | src/hir/scope.rs | 裸名跨宏边界暴露 | -- |
| 5 | Type / ShapeType / DeviceType / DimExpr / DimOp / TypeVarId | src/common/types/{type_def,shape,device}.rs（定义）；算法 src/typeck/model/ | 任何模块复制定义 | 恰 1 处定义 + data-model-home |
| 6 | EffectRow + ambient 效果标签 | src/common/types/effect.rs | 任何模块复制定义 | 恰 1 处定义 + data-model-home |
| 7 | TypeHint（显式注解包装） | src/common/types/hint.rs | 任何模块复制定义 | 恰 1 处定义 + data-model-home |
| 8 | TypeckResults（NodeId 侧表） | src/hir/results.rs | Span 键侧表、事后回填 | -- |
| 9 | NominalRegistry + Struct/EnumTypeDef | src/common/nominal_registry.rs、src/common/types/nominal.rs | HashMap 后写覆盖 | -- |
| 10 | HM 求解器 unify / generalize；omega dims_equiv | unify/generalize 在 src/typeck/solver/；omega 在 src/common/omega.rs | 复制合一器、hir_hm 内再造求解 | 恰 1 处定义 + solver-legacy-home |
| 11 | Tensor 形状代数规则（类型层） | src/typeck/tensor_rules/ | 其它模块复制形状代数 | shape-algebra-home |
| 12 | import 符号收集核心（HIR producer + 共享核心） | src/typeck/modules/ | 复制 import 规则 | -- |
| 13 | KernelProgram / SharedSiteId 值语义 | src/common/kernel_ir.rs | 指针地址键、克隆静默降级 | -- |
| 14 | 值层形状计算（执行期 broadcast / contract） | src/runtime/compute_dag.rs（broadcast_shapes_dag / matmul_shape_dag / sum_axis_shape_dag） | 让 runtime 依赖 typeck；在其它文件重复值层形状函数 | shape-algebra scope 排除（见 §5.3）；值层函数唯一 home 断言 |

### 5.3 形状代数归属证据（值层 vs 类型层，非同源）

| 维度 | 类型层（src/typeck/tensor_rules/） | 值层（src/runtime/compute_dag.rs） |
|---|---|---|
| 表示 | DimExpr（Known / Symbolic / Var / BinOp）与 ShapeType | Vec<usize> / &[usize] 具体运行期维度 |
| 入口 | tensor_binary_rule / tensor_matmul_rule / matmul_ranked / contract_dim | matmul_shape_dag / broadcast_shapes_dag / sum_axis_shape_dag |
| 产出 | 结果类型模板 + RuleConstraint（交给 HM 求解器合一） | 实际输出形状 Vec<usize> 或 MoraError::Runtime |
| 消费方 | typeck::hir_hm、elaborate | runtime::compute_dag 的 AD/DAG 执行与反向图 |
| 依赖方向 | 依赖 common::types + typeck::solver | 依赖 common / value，不得依赖 typeck |
| 失败语义 | 静态诊断（类型错误） | 运行期错误（Runtime） |

结论：两侧实现同一族数学关系（广播/缩并），但类型、依赖方向与产出完全不同源。把公共部分抽到
neutral 层只能得到对 usize 或 DimExpr 之一参数化的新抽象，而两侧分别是各自领域的唯一实现者；
强行共享会引入 runtime -> typeck 反向依赖或把符号代数降级成具体维度。因此值层形状计算属
runtime 独立职责，shape-algebra 守卫规则只覆盖类型层（syntax/hir/typeck/mir/common），
runtime/value 文件不在其 scope 内（守卫代码内有同样的证据注释）。

**已决策（ADR docs/decisions/runtime-value-shape.md）**：两套表示、两个入口，不共享实现。
守卫的精确范围与唯一性断言：

1. 类型层形状代数入口（broadcast_shapes / contract_dim / matmul_ranked 等）只允许定义在
   src/typeck/tensor_rules/；
2. 值层形状函数（`fn broadcast_shapes_dag(` / `fn matmul_shape_dag(` / `fn sum_axis_shape_dag(`）
   恰 1 处定义且只在 src/runtime/compute_dag.rs；
3. runtime/ 与 value/ 的代码行不得出现 `use crate::typeck`（反向依赖显式断言，与第 4 节依赖
   矩阵互为双保险）；
4. 不抽取共享 neutral 层；若未来需要，只能在 src/common/ 定义中立算法并由两端投影，
   不得让 runtime 依赖 typeck。

## 6. 10 范式矩阵

fixture 位于 tests/conformance/，由 tests/conformance_matrix.rs 驱动。每枚 fixture 断言：
CST 无损、HIR 翻译零缺口、elaborate 层类型结论全覆盖，并校验 HIR 构造锚点与源码记号锚点。

| # | 范式 | 主要原语 | 落点（树/规则） | fixture |
|---|---|---|---|---|
| 1 | 函数与闭包 | task / 递归 / 闭包 / 高阶 / 默认参数 | HIR FnDef/Closure/Call + hir_hm 体推断 | functions_closures |
| 2 | 代数数据类型与匹配 | struct 默认字段 / 泛型 enum / 变体模式 | HIR StructDef/EnumDef/Match | adts_matching |
| 3 | trait / dyn / 运算符重载 | trait 与超 trait / 默认方法 / impl / dyn / add/neg | HIR TraitDef/ImplDef/MethodCall + trait_methods 表 | traits_dyn_overload |
| 4 | 泛型与 const generics | const 参数 / 泛型 impl / 泛型函数与 enum | HIR 泛型参数 + tensor 静态形状 | generics_const_generics |
| 5 | 代数效应 | effect / perform / handle / 效果行注解 | HIR EffectSig/Perform/Handle + hir_hm 效果行 | effects_handlers |
| 6 | Tensor 与静态检查 | tensor 字面量 / matmul / 广播 / reshape / 方法表 | tensor_rules + builtin/ext 方法表 | tensors_static_checks |
| 7 | 计算图与自动微分 | trace_dag / grad / jvp / no_grad | runtime TensorComputeDag + autograd | compute_dag_autodiff |
| 8 | 并发 | spawn / channel / select / context / sleep | HIR Spawn/Select + runtime scheduler | concurrency |
| 9 | 模块与可见性 | import / export / 私有声明 | HIR Import/Export + modules 共享核心 | modules_visibility |
| 10 | GPU kernel 与 shared | kernel / buf 形参 / shared / sync_threads / launch | HIR KernelDef + kernel_ir + GPU 后端 | kernels_shared |

矩阵合计：10 枚 fixture、503 个 HIR 表达式、0 个缺失类型结论节点。

## 7. 规模预算

| 规则 | 口径 | 目标 | 当前基线 |
|---|---|---|---|
| 核心文件预算 | src/syntax、src/hir、src/typeck、src/mir、src/common 每文件有效行 | <= 2000 | 0 个超限 |
| runtime 只降不增 | src/runtime/** 与 src/value/** 每文件有效行 | current <= baseline | 61 文件实测基线（含 runtime/effect_data.rs、一等零拷贝 value/bytes.rs + runtime/builtins/bytes.rs、定长槽位 value/struct_fields.rs、一等可微索引/RoPE 内核 value/tensor/ops.rs 与 `Tensor::{*_like}` / `into_dyn` / `DynTensor::pack` 原语） |

拆分结果（拆分前物理行 -> 拆分后物理行 / 有效行，全为纯移动、行为不变）：

| 拆分前（物理行） | 拆分后文件（物理行 / 有效行） |
|---|---|
| src/typeck/hir_hm/mod.rs（9578） | hir_hm/{mod 372/356, api 95/86, env 373/356, prescan 345/333, signature 600/580, stmt 789/771, expr/mod 1087/1057, expr/control 663/647, expr/call 1137/1119, expr/builtin 341/336, pattern 97/93, method_dispatch 889/867, diagnostics 338/329, effect_row 975/943, type_util 742/691, tests 896/831} |
| src/hir/lower.rs（3923） | hir/lower/{mod 439/409, stmt 1460/1426, expr 1728/1680, type_ref 358/335} |
| src/mir/control/ir.rs（2624） | mir/control/ir/{mod 582/539, inst 1028/1007, program 1029/991} |
| src/mir/control/codec.rs（3240） | mir/control/codec/{mod 622/564, encode 1418/1373, decode 1212/1165} |

四个拆分目标文件均远低于 2000 有效行预算；核心四组当前 0 个超限文件（守卫实测）。

## 8. 本阶段立即删除清单

旧栈归档位置：target/legacy-archive/（构建产物区，被 git 忽略，不属源码树；MANIFEST.md 记录
23 个文件、36,431 有效行与每个文件的 sha256 前缀）。原则：源码树不保留旧实现——对应文件在
C2 切换提交中一次性删除，不保留兼容层、不保留第二套实现，归档只用于切换期移植参考与审计。

| 文件 | 有效行 | 状态 |
|---|---|---|
| src/parser_v3/（mod / emit / emit_definitions / syntax / tokens） | 6495 | 已删除（C2b） |
| src/mir/witness.rs | 1044 | 已删除（C2b） |
| src/mir/control/lower.rs | 3562 | 已删除（C2b；lower_typed 上移接管） |
| src/typeck/check_mir.rs | 509 | 已删除（C2b；hm_to_external 迁 solver::error::to_external） |
| src/typeck/hm/（mod / infer / stage3c / kernel_bounds / builtin / util 等） | 18948 | 已删除（C2b）；公共内核迁 src/typeck/solver/ 与 src/common/omega.rs |
| src/typeck/hir_check.rs | 2192 | 已删除（严格断言不存在） |
| src/typeck/dispatch.rs | 2032 | 已删除（C2b；数据迁 typeck/methods/registry/） |
| src/lsp/providers/parsed_doc_v3.rs | 228 | 已删除（C2b；LSP 读 CachedDocumentTree） |

合计 23 文件、36,431 有效行（MANIFEST.md 口径），全部不在源码树。

本阶段同时清零的旧栈符号：ParserV3、MirWitness、check_program_witnesses、hir_check
（守卫按过滤注释后的出现行数严格 0 断言）。

非归档清理项（本阶段已落地）：src/mir/effect.rs 的 EffectRow 与 ambient 已迁
src/common/types/effect.rs，运行时效应数据迁 src/runtime/effect_data.rs；src/mir/hint.rs 的
TypeHint 已迁 src/common/types/hint.rs；src/mir/{effect,hint}.rs 删除；src/lsp/providers/
formatting.rs 已改为 CST 格式化器。

旧栈符号出现数（守卫先去掉行注释再计数，基线全 0 ⇒ 任何回涨判失败）：

| 符号 | 当前实测 | cutover 目标 |
|---|---|---|
| ParserV3 | 0 | 0 |
| MirWitness | 0 | 0 |
| check_program_witnesses | 0 | 0 |
| hir_check | 0 | 0 |

旧栈路径台账（守卫 LEGACY_STACK_PATHS；严格断言不存在，7/7 已删除）：
src/parser_v3、src/mir/witness.rs、src/mir/control/lower.rs、src/typeck/check_mir.rs、
src/typeck/hm、src/typeck/dispatch.rs、src/lsp/providers/parsed_doc_v3.rs。

迁移期对照门禁测试（已删除，目标保持不存在；残留即门禁失败；9 个）：
tests/hir_hm_differential.rs、tests/hir_structure_differential.rs、tests/b5_coverage_census.rs、
tests/hir_check.rs、tests/parser_v3_coverage.rs、tests/nine_layer_full_census.rs、
tests/differential_false_negative.rs、tests/typeck_coverage_boundary.rs、
tests/compile_differential.rs。

替代门禁：tests/spec_code_block_census.rs 已按新管线重写并保留（docs 代码块普查，不属于旧栈
对照门禁）；tests/conformance_matrix.rs 与 tests/core_architecture_guard.rs 继续保留。

## 9. 验证命令

| 命令 | 预期退出码 | 说明 |
|---|---|---|
| cargo fmt --all -- --check | 0 | 格式门禁 |
| cargo clippy --all-targets --all-features -- -D warnings | 0 | 静态检查门禁 |
| cargo test --test core_architecture_guard | 0 | 本契约守卫（8 个测试，严格口径） |
| cargo test --test conformance_matrix | 0 | 10 范式矩阵（1 个测试） |
| cargo test --lib | 0 | 库单测 |
| cargo test --all-targets -j 1 --no-fail-fast | 0 | 全量套件（最终实测见第 10 节） |
| cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora | 0 | 旗舰端到端示例 |

## 10. 性能与门禁基线

基线时点：2026-11-29（D1 定稿：parse_hir 结构化错误 + 宏展开阶段/值层形状两篇 ADR，严格口径）：

| 指标 | 数值 |
|---|---|
| 全量套件 | cargo test --all-targets -j 1 --no-fail-fast：260 套件 / 2083 passed / 0 failed / 1 ignored（D1+D2 合并树实测退出码 0） |
| guard 自身 | 6/6 全绿；CUTOVER_COMPLETE = true；ALLOW = 0 条；契约缺口条目 0 |
| parse_hir 签名 | 已定稿：Result<HirProgram, Vec<HirLowerError>>；src/tests 44 处调用点无 tuple 兼容 helper |
| 宏展开阶段 | 已决策：运行期宏调用（ADR docs/decisions/macro-expansion-phase.md）；src/ 的 expand_hir_macros 出现 0 处 |
| 值层形状代数 | 已决策：runtime 独立职责（ADR docs/decisions/runtime-value-shape.md）；值层函数唯一 home 断言通过 |
| 核心四组超大文件 | 0 个（预算 2000 有效行/文件） |
| runtime/value 有效行 | 当前等于 RUNTIME_BASELINE 实测基线（只降不增，57 文件） |
| 数据模型定义处 | Type / ShapeType / DeviceType / EffectRow / TypeHint 各恰 1 处，全部在 src/common/types/ |
| 依赖禁止边 | 全部 0 |
| 旧栈符号/路径 | 符号 4 类严格 0；路径 7/7 不存在；迁移期门禁 9/9 不存在 |

## 11. cutover 完成判据

C2d 后的当前实测（2026-11-29，全部已达成）：

- [x] 1. CUTOVER_COMPLETE = true，ALLOW 清单清空（0 条）；依赖禁止边、旧栈符号、旧栈路径、
      数据模型/求解器/形状代数 home、文件预算全部严格断言通过。
- [x] 2. 第 8 节归档清单的 23 个文件全部不存在；src/typeck/hir_check.rs 保持不存在；
      旧栈路径台账清空；四个旧栈符号出现数均为 0。
- [x] 3. 第 8 节的 9 个迁移期对照门禁测试文件不存在。
- [x] 4. 第 3 节锁死签名全部已定稿：VirtualModules / parse_hir（含 HirLowerError）/ elaborate /
      elaborate_for_lsp / lower_typed / CompiledProgram / compile_source；契约内不再保留任何
      未落地项登记，parse_hir 不保留 tuple 兼容 helper。
- [x] 5. 数据模型唯一 home：src/common/types/（定义）/ src/typeck/model/（算法）；
      hir / mir / runtime 只依赖 common::types。
- [x] 6. 核心四组无超过 2000 有效行的文件；四个拆分目标文件已按职责拆分且为纯移动。
- [x] 7. runtime/value 总量与逐文件行数不超过 RUNTIME_BASELINE（只降不增）。
- [x] 8. 第 9 节全部验证命令退出码为 0。
- [x] 9. 编译期卫生宏在 owned HIR 上单轨展开，先于类型检查与 lowering；NodeId、作用域、
      调用点/定义点帧与递归上限均有契约测试，运行期宏符号与 `macroexpand` 为 0。
- [x] 10. 值层形状代数已决策（ADR docs/decisions/runtime-value-shape.md）：类型层符号代数与
      值层具体维度两套表示、两个入口，不共享实现；守卫断言值层函数唯一 home 为
      src/runtime/compute_dag.rs、类型层入口只在 src/typeck/tensor_rules/、runtime 不 import typeck。

- [x] 11. 强类型口径已决策（ADR docs/decisions/strong-typing-policy.md）：项目根本定位为静态类型、
      隐藏定位为强类型。能静态判定的错误必须在编译期拒绝；「静默/Unknown」只保留给操作数含开放成分
      （Any/Unknown/TypeVar）的表达式。本轮实测：导入模块体与根程序同严格口径（`imported_module`
      宽松标志已删除，grep 0）；静态已知接收者的未知方法报 `unknown method`（有闭合方法集谓词，
      残余豁免逐条记录于 ADR §6）；`is_covered_type` 语义收敛为「类型不含 Unknown/Error 才可施加约束」；
      `src/` 中 `允许漏报` 注释 0 处。负例语料 tests/strong_typing.rs（17 条）。