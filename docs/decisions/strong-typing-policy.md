# Decision Log: 强类型收口 —— 静态已知类型不得隐式放宽

**Date**: 2026-11-29
**Version**: v0.113.0（单一 cutover 阶段）
**Status**: Accepted（Amended by `ADR-frontend-type-system-rewrite`；dict 未知方法与显式 `as` 条款以该 ADR §6.4/§6.5 为准）
**Decision ID**: ADR-strong-typing-policy
**Related**: AGENTS.md §0 / §6、docs/core-kernel-contract.md §4（elaborate 入口）、docs/mora-spec.md
（类型系统与数值塔章节）、src/typeck/core/**、src/typeck/rules/**、src/typeck/methods/**、tests/strong_typing.rs

> **路径说明（2026-12-16）**：本文成文时 `src/typeck/hir_hm/` 尚存在；该目录已在 Phase 6 删除，现行生产检查器为 `src/typeck/core/`，方法/算子规则位于 `src/typeck/rules/` 与 `src/typeck/solver/`。下文历史论证中出现的 `hir_hm` 路径均按此对应。

## 0. ADR-frontend-type-system-rewrite 修订（2026-12-04）

本 ADR 的强类型原则继续有效，但以下两条旧豁免/错误通道由 `ADR-frontend-type-system-rewrite` 修订：

1. `dict<K,V>` 不再整体保留未知方法运行期豁免。静态键集合已知时，方法/键成员按静态集合解析，未知成员编译期拒绝；只有显式动态键集合或 `any` 接收者保留运行期分派。
2. 显式 `as` 的静态类型与错误通道按 `ADR-frontend-type-system-rewrite` §6.4：全映射返回 `T`，检查类返回 `Result<T, CastError>`；常量失败编译期拒绝，常量成功折叠但保留 Result 类型。`to_int` / `to_float` 保持纯 `T` + 运行期 `MoraError` 并增加 lint；`to_dtype` / `to` 为显式 RNE 量化。

下文保留原 ADR 的历史论证；与上述修订冲突时以本修订和 Accepted ADR 为准。

## 1. 背景与不动点

项目最根本的定位是**静态类型**语言，隐藏定位是**强类型**：能静态判定的错误必须在编译期
拒绝，不能留到运行期，也不能用「迁移期宽松口径」掩盖。v0.113.0 cutover 之后仍存在三处
迁移期遗留的宽松点，它们的共同特征是**对静态已知类型静默**：

1. `Inferencer.imported_module` 开关：导入模块体比根程序宽松。旧管线只投影导入模块的
   导出签名、不检查模块体，新管线已经真正编译模块体，但推断器仍保留「模块体静默」
   模式（`src/typeck/hir_hm/api.rs`、`src/typeck/hir_hm/expr/mod.rs`）。
2. 方法查询未命中时无条件返回 `Unknown` 且不报错：即使接收者是静态已知类型
   （`list` / `string` / `dict` / `Tensor` / `channel` / 名义 struct 等），拼错的方法名
   也只有运行期才报 `unknown method`（`src/typeck/hir_hm/mod.rs` 的迁移策略说明）。
3. `is_covered_type` 的注释把它写成「允许漏报、禁止误报」的落点，容易被子系统当作
   「跳过检查」的逃逸口；它的真实语义只是「可施加子类型约束」（整棵类型不含
   `Unknown`/`Error`）。

**不动点**（本 ADR 之后不再变）：**能静态判定的检查一律执行**；静默只能出现在操作数/
规则本身含**开放成分**（`Any` / `Unknown` / `TypeVar` / 未建模形态）时。`Unknown` 只
作推断内部的恢复值，不作为对外「接受」的依据。

## 2. 三条收口口径

### 2.1 导入模块体与根程序同一严格口径

- 删除 `Inferencer.imported_module` 字段与 `infer_imported_program_with_modules`
  分叉入口；`infer_program` / `infer_module` / `elaborate` / `elaborate_imported`
  走同一条 `run_inference`。
- 导入模块体里「字符串 + Unknown 操作数」等旧诊断不再豁免；模块体的未绑定、类型
  不匹配、未知方法名与根程序同口径报出，诊断统一加 `in imported module '<path>':`
  前缀（前缀职责在 pipeline，不在推断器）。
- 暴露的 std 历史类型错误逐条修源码（见第 5 节），不新增任何豁免。

### 2.2 静态已知接收者的未知方法名静态报错

接收者方法集合在类型层已建模、且方法名封闭时，查表链未命中即报
`unknown method '.m()' on <T>`（附可用方法名提示）：

```text
string / list<T> / tuple / result<T,E> / channel<T> / task_handle<T> / Tensor /
名义 struct（impl/trait 方法 + 内建反射）/ context / checked_path / compute_dag /
kv_allocator / memory_pool / process_group / trace_profiler /
tcp_listener / tcp_stream / tls_listener / tls_stream
```

保留运行期判定的接收者（**不是**豁免已知类型，而是方法集合本身不在静态闭包里）：

1. `Any` / 空 `Union`（显式 `any`）：语言显式动态逃逸，方法在运行期解析；
2. `Unknown` / `Error` / `TypeVar`（含还含这些成员的并集）：推断内部恢复值或未定
   元变量，静态不可判定；
3. `TraitObject` / `Trait`：`dyn Trait` 运行期分派保留；
4. `BuiltinModule` / `RandomModule`（`json` / `file` / `exec` / `math` / `stats` /
   `linalg` / `random`）：模块方法由模块规则覆盖，未知方法由运行期报错
   （`tests/exec_parallel_arity_and_validation.rs` 的 d337 把 `exec.run(...)` 钉成运行期
   exit 1，而不是编译错误）；
5. `GpuKernel`：未知方法已由 `typeck::kernel` 报错；
6. `Bool` / `Char` / `Nil`：方法集为空，运行期以 `Can only call methods on …` 报错；
   `tests/value_methods_census.rs` 的 D171 把这一形态钉成运行期错误（见第 6 节）；
7. 数值标量（`int` / `float` / `Scalar<dtype>`）：见第 6 节第 4 条。`dict<K,V>` 的静态已知键集合不再整体豁免；动态键集合的显式动态分派见第 6 节第 5 条。

名义 struct 实例另有三类**运行期真实成员**，在查表链未命中后按运行期语义先解析，
不会落入未知方法名：0 实参字段读取（字段名当方法）、内建反射/参数状态
（`to_dict` / `schema` / `tags` / `json` / `parameters` / `named_parameters` /
`state_dict` / `load_state_dict` / `to_device`）、以及可调用字段调用。

**补齐的方法规则**（单一事实源：签名表 `src/typeck/methods/registry/methods.rs` 登记，
纯函数表 `src/typeck/builtin_methods/` 按签名投影；两处由 `builtin_methods/tests.rs` 的
一致性测试逐条对拍）：`list.sum/mean/median/stddev/var/min/max/sort`、
`string.json`、`dict.json`、数值标量（int/float/Scalar）的 `math.*` 方法族、
`to_float` / `to_int` / `is_nan` / `is_inf` / `is_finite`。这些方法运行期一直存在
（`runtime/builtins/method.rs`、`runtime/builtins/math.rs`、`runtime/builtins/numeric.rs`），
缺规则只会让错标注与拼错的方法名静默通过。

### 2.3 `is_covered_type` 的边界（审计结论）

`is_covered_type(ty)` 的唯一语义是：**整棵类型不含 `Unknown`/`Error`，可以施加子类型
约束**。审计了当时 `src/typeck/hir_hm/` 全部调用点（81 处；现行对应 `src/typeck/core/`），结论：

- `Any` 与 `TypeVar` 返回 true（可约束，参与子类型）；`Tensor` / `GpuKernel` / 名义类型 /
  箭头同样返回 true —— 注释里「Tensor 不在本判定内」的旧说法与实现不符，已删除；
- 所有调用点的静默条件都是「任一侧含 `Unknown`/`Error`」；没有一处因为类型**静态已
  知**而跳过检查（逐点核对清单见 D2 报告）；
- 因此本次收口无需改变 `is_covered_type` 的实现，只需把「允许漏报、禁止误报」的
  注释改写为显式的开放成分条件，并把语义写进本 ADR 与 `type_util.rs` 文档注释。
  `git grep -n '允许漏报' -- src/` 为 0。
- 审计中发现并堵上的一个真实逃逸口：`let x: unknown = 1` / `let x: list<> = [1]`。
  HIR 类型语法把 `unknown` 关键字与残缺类型语法都产出 `Type::Unknown`，注解侧
  `is_covered_type` 判 false 后旧实现**跳过初始化值检查**并静默绑定 Unknown。现在
  注解校验（`elaborate::validate_type`）对注解里出现的 Unknown/Error 直接报
  `unsupported type annotation`，不再存在「写一个残缺注解绕过检查」的路径。

## 3. 明确保留的语言语义（不是豁免）

1. **`any` 是显式动态逃逸**：显式标注 `any`（或 `dict<string, any>` 等）的值可参与任意
   运算、可调用任意方法，结果按动态值处理；显式标注类型之外不得隐式放宽。
2. **`dyn Trait` 运行期分派**：trait 对象的方法集在运行期按实际 impl 解析。
3. **数值塔 Int → Float 提升**：`int` 可拓宽到 `float`（反向不允许），这是语言数值塔
   的定义，不是类型放宽。`float` 字面量写进 `int` 标注仍拒绝。本条只约束隐式数值提升；
   显式 `as` 的静态类型与错误通道由 `ADR-frontend-type-system-rewrite` §6.4 定义。
4. **模块对象方法**：见 2.2 第 4 条。
5. **`Bool`/`Char`/`Nil` 空方法集**：见 2.2 第 6 条。

## 4. 负例覆盖（`tests/strong_typing.rs`）

每条都必须被编译期拒绝（或按第 2.2 节的保留项接受后运行期报错）：

1. 错误赋值：`let x: string = 1`、`let x: int = 1.5`；
2. 参数方向：本地函数实参类型不匹配、具名实参类型不匹配；
3. 返回方向：返回注解与 `return` 值类型不匹配、体值类型与返回注解不匹配；
4. 泛型不变性：`channel<T>` 不协变（`channel<float>` 不接受 `channel<int>`）；
5. 容器同质：list 字面量元素不同质、dict 字面量值不同质；
6. 算术类型不匹：`1 + "x"`、`"a" - 1`；
7. 未知方法：list / string / dict / Tensor / channel / result / 名义 struct 各一条；
8. 导入模块内错误必须被报出：虚拟模块 `mod "bad_mod"`，模块体类型错误出现在
   根程序诊断里（带 `in imported module` 前缀）；
9. 保留项的正例：`any` 接收者、`dyn Trait`、`Bool`/`Nil`/`Char` 未知方法在编译期
   通过（运行期才报错），证明保留边界被精确执行而不是漏检。

## 5. 严格化暴露的错误与修复清单

### 5.1 真实类型错误（修源码）

| # | 位置 | 暴露原因 | 修复 |
|---|------|----------|------|
| 1 | `std/mcp.mora` `decode_mcp_http_response` | 导入模块体严格检查 + 显式标注检查：`let out_dict: dict<string, any> = body_val`，`body_val` 来自 `parsed.get("ok")`，静态类型 `any or nil`（缺键时 nil） | 改为显式动态逃逸：`let body_val: any = parsed.get("ok")` 后再投影（与同文件 `format_tool_value` 的 `let d: dict<string, any> = val` 同口径） |
| 2 | `std/nn/serving.mora` `handle_chat_completions` | 同上：`let body_obj = parsed.get("ok")` 以 `any or nil` 传给 `extract_prompt_text(body_obj: dict<string, any>)` | 同上，显式 `let body_obj: any = ...` |
| 3 | 注解逃逸口 | `let x: unknown = 1` / `list<>` 旧实现跳过检查 | 注解校验拒绝（见 2.3） |

全仓 `std/` 只有这两处；`examples/` 两个大样例（`cloud_http_https_mcp.mora`、
`llm_train_and_serve_e2e.mora`）修完后 `mora --check` 零诊断。**没有新增豁免**。

### 5.2 补的类型规则（运行期事实，规则放单一事实源）

签名表 `src/typeck/methods/registry/methods.rs` 登记 + 纯函数表
`src/typeck/builtin_methods/` 投影，两处由 `registered_types_match_hm_dispatch_table`
逐条对拍：

- list：`sum` / `mean` / `median` / `stddev` / `var` / `min` / `max` → Float；
  `sort` → `list<elem>`（运行期 `call_method_list_inner`）；
- string / dict：`json()` → `dict<string, any>`（运行期 `call_method_*_pure`）；
- 数值标量（int/float/Scalar）：`math.*` 三族（保留类型族 / 浮点结果族 / 双参族）、
  `to_float` / `to_int` / `is_nan` / `is_inf` / `is_finite`（运行期
  `runtime/builtins/{method,numeric,math}.rs`）；
- 名义 struct 实例：字段 0 实参读取、可调用字段调用、`named_parameters` /
  `state_dict` / `load_state_dict` / `to_device` 内建（运行期 `Value::StructInstance`
  分支）。

### 5.3 严格化过程中发现的「不能静态拒绝」的真实语义（改为 ADR 豁免，不改源码）

- `tests/fixtures/e2e/function_call.mora` 的 `ops.add(2i, 3i)`（dict 键名当方法）；
- `tests/g3_g4_g5_g7_*` 的 trace_dag 泛型闭包（数值塔把 `0.25f32` 收窄成 Scalar）；
- `tests/value_methods_census.rs` 的 Bool/Char/Nil 运行期错误形态。
这些先在测试里暴露，随后按「禁止误报」原则定为保留项（§6），并各自给出移除条件。

## 6. 残余豁免（附证据与移除条件）

1. **`Bool` / `Char` / `Nil` 的未知方法不静态报错**
   - 证据：`tests/value_methods_census.rs::d171_variants_without_dispatchers_are_empty_and_explicitly_uncallable`
     断言 `true.anything()` / `nil.anything()` / `'c'.anything()` 必须以运行期
     `Can only call methods on …` 报错；这是「空方法集与明确不可调用必须成对」的自省
     不变量。
   - 移除条件：若希望改为编译期拒绝，必须同步把该测试的行为判据改写为编译期诊断，
     并在 `Value::methods()` 的自省契约里记录「空方法集 = 编译期拒绝」。
2. **跨模块 impl 关系未登记时的 `dyn Trait` 强制转换**
   - 证据：`validate_dyn_trait_coercion` 只在本模块 impl 表能判定时拒绝；跨模块
     `impl Trait for Type` 关系随 `mod` / `use` 投影（`trait_impl_pairs`），投影缺失时无法判定。
   - 移除条件：把 impl 关系升级为跨模块名义注册表（导入投影已具备数据，需补齐校验）。
3. **模块对象（`json`/`file`/`exec`/`math`/`stats`/`linalg`/`random`）未知方法名**
   - 证据：`tests/exec_parallel_arity_and_validation.rs::d337_result_shape_and_errors_unchanged`
     要求 `exec.run(...)` 运行期 exit 1。
   - 移除条件：把模块方法集合也纳入「静态闭包」并更新 d337 判据。
4. **数值标量接收者（`int`/`float`/`Scalar<dtype>`）的未知方法名**
   - 证据：`tests/g3_g4_g5_g7_kv_swap_gpu_half_dag_vram_ad_jit_f32.rs::g7_native_jit_8xf32_avx2_dag_dispatch_and_parity`
     与 `tests/hir_hm_family6.rs::spawn_method_call_target_is_traversed_without_false_positive`：
     数值塔对未定元变量的收窄会把 `0.25f32` 参与的表达式定成 `Scalar(f32)`，而运行期
     实参是 Tensor（trace_dag 闭包）或本来就不可调用；类型层无法区分「真标量」与
     「被数值约束收窄的标量」，静态拒绝 Tensor 方法会误伤合法程序。
   - 移除条件：数值塔引入「标量/张量多态」的显式类型表示（元变量保留为可约束的
     tensor-or-scalar 形态），或 trace_dag 的闭包形参从运行期实参获得张量类型后再静态判定。
5. **`dict<K,V>` 的动态键集合分派（仅显式动态边界）**
   - 静态键集合已知时，方法/键成员按静态集合解析，未知成员编译期拒绝；不再保留整体未知方法豁免。
   - 只有显式动态键集合或 `any` 接收者保留运行期键分派；这是用户显式选择的动态契约，不是静态已知类型的逃逸口。
   - 迁移依据：`ADR-frontend-type-system-rewrite` §6.5 与 `tests/dict_index_nullable.rs`、`tests/strong_typing.rs`。

上述豁免都不属于「静态已知类型上的真实类型错误」：它们是语言/自省契约定义的运行期
行为，或模块命名空间与运行期的历史分工。除这些显式豁免外，`src/` 不得对静态已知
类型静默。

## 7. 健全性补充（2026-12-02）

本 ADR 的「能静态判定必须拒绝」原则进一步收口到以下类型与前端契约：

- `Union` 在子类型左侧使用全成员判定，禁止 `T | nil <: T`；无 `else` 的 `if` 保留 `nil`。
- 静态已知 scrutinee 的 `match` 必须穷尽；守卫臂不构成穷尽证明。
- `ForAll` 只能在使用点实例化或在期望位置 Skolem 化；Skolem 化不得捕获自由刚性变量，低层统一器拒绝未实例化量词。
- `impl` 方法必须满足 trait 的签名契约；重复 trait impl / 固有方法为 coherence 错误。
- `EffectRow` 的具名标签按无序集合处理，开放行变量按差集绑定；固定标签互不包含时拒绝统一。
- 静态已知非 struct 的字段访问、struct 的未知字段、非法 `place = expr` 左值均编译期拒绝。
- 跨模块导出保留箭头参数与效果行变量，不再擦除为 `Any` / `Empty`。

对应规范见 `docs/mora-spec.md` §3.8，回归测试见 `tests/type_soundness.rs` 与
`src/typeck/solver/row.rs`、`src/typeck/modules/mod.rs` 的单元测试。
