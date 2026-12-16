# Changelog

All notable changes to Mora will be documented in this file.

## [Unreleased]

### Phase M0：中端/后端改造立项与契约冻结（ADR-midend-backend-rewrite → Accepted）

- **ADR 转 Accepted**：`docs/decisions/midend-backend-rewrite.md` 于 2026-12-16 由 Owner 批准（Approval 登记在 ADR 头部）。Supersedes `ADR-frontend-type-system-rewrite` §2.2 的「不实现原生机器码 AOT」——**统一零依赖原生机器码后端**纳入本期目标（W^X 内存直跑服务 `mora run`/`mora test`，原生 PE/ELF/Mach-O 输出服务 `mora build`）；Amends `AGENTS.md` §1.2、`docs/core-kernel-contract.md`、`docs/mora-spec.md` §19、`docs/architecture-diagram.md` 与架构守卫：新增第 13 逻辑层 `backend`，确立 Runtime 6 子层无环 DAG（`rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec` + `rt_abi` 薄边界）。M2–M6 过渡期的旧解释器为 IR-following oracle，M7 删除并禁止第二执行循环/回退开关。
- **M0 六个任务落盘（M0-1..M0-6）**：治理留痕、基线与阈值、契约定稿、白名单与守卫预演、探针/迁移台账与 D292、形式化门禁。新增三份 plans 产物：`docs/superpowers/plans/2026-12-16-midend-backend-rewrite-baseline.md`、`…-m0-report.md`、`…-midend-guard-shape.md`；文档口径一并收敛到 v0.113.0（`MORABC02` v8、P6-4/P6-5 状态、已删旧前端路径的注释残留）。
- **M0-3 契约冻结**：ADR §3.1 冻结纯数据类型/re-export 清单、`MoraError`/`CompilerError` 精确拆分与 `mora_rt_program_load` 四参数签名（错误码、校验顺序、只读一次性装载）；§4.5 冻结完整 **v9 schema**（64 字节头、16 字节段目录、ModuleExports、MirTypeTable、ModuleMetadata、v9 opcode 与保留区间、DebugSpanTable、ModuleImageAbiDescriptor）；§5 追加 **M6c Linker Contract**；§8 重写为 CLI/API 终态与迁移路径表。两轮独立复核修掉的契约矛盾：残留的 3 参数 `mora_rt_program_load` 描述、`CompilerError::Spanned` 改 `Box<CompilerError>`、`f32_dag` 阈值与倍率说明对齐、`ModuleImage` 各段 `offset % 8 == 0` 与字段错误码归属。
- **M0-4 守卫预演**：ADR §3.2 / 计划 §3.1 / Lean `Layers.layerDeps` 三处白名单零漂移（16 节点 = 13 永久层 + `mora-rt-common`/`mora-asm` 共享 crate + `interp` 过渡层）；14 条负例自测矩阵登记为 M4 实施时逐条验证；M0 不改 `tests/core_architecture_guard.rs`。
- **M0-2 基线**（锚点 `3fe7120` = v0.113.0；rustc 1.100.0 / Windows 11）：release 构建 54.71 s → 13,071,360 bytes；6 个旗舰示例峰值最大 178,053,120 bytes；4 个微基准 fixture（`tight_loop` / `tail_recursion` / `method_dispatch` / `f32_dag`）×3 次，中位数 786.0 / 72.5 / 378.4 / 181.2 ms、几何平均 250.0158 ms；`scripts/measure_example_memory.ps1` 补齐 6 个旗舰示例并改为启动后立即采样；B18 单一数值阈值入计划（每项 ≥1.25× 加速、几何平均 ≥1.50× 加速、二进制 ≤16 MiB、内存 ≤256 MiB）。**全量 `cargo test --all-targets` 未跑、不声称通过**（磁盘余量 blocker 登记在基线 §4）。
- **M0-6 形式化**：新增 `formal/mora_midend/`（Lean 4，无外部包）——13 层白名单、阶段/任务映射、保守效应分类、v9 verifier/codec、ModuleImage loader、W^X、Perceus 守卫、双寄存器 ABI 与 core `eval_sound`；`lake build` 29 jobs 零 `sorry`、`AxiomCheck.lean` 公理依赖仅 `propext` 或无公理、`check_coverage.py` 对齐 41 任务 / B1–B18 / 16 不变量。
- **数字**（2026-12-17 本机 aarch64 复跑 `61a4a24f`）：`cargo build --release` 1m29s ✅；全量 **314 个 test target / 2177 passed / 6 failed target（7 个用例，全为无 GPU 的 Vulkan SPIR-V 编译失败）/ 0 挂死**；`cargo fmt --all -- --check` ✅；`lake build` 15 jobs ✅、`check_coverage.py` PASS；旗舰示例 `examples/lean_fbip_symbolic_ad_and_omega.mora` 跑通。

### D292：JSON 数值拆成 `Int`/`Float` 并接线 LSP 整数字段

- `src/common/json/{value,parser,serializer,tests}.rs`：删除 `Number(f64)`，新增 `Int(i64)` / `Float(f64)` 与 `as_f64`；解析时整数精确入 `Int`，超 i64 的有限值回退 `Float`，非有限报 overflow；Serializer 用 `Debug` 保住 Float 的小数点/指数，非有限输出 `null`。
- LSP/整数接线：`src/lsp/providers/{position,folding,semantic,symbols,completion}.rs`、`src/lsp/server.rs`、`src/typeck/lint/any_density.rs` 的协议整数字段改用 `Int`，`json_usize` 只接受 `Int`。
- 测试：`tests/json_serializers_disagree.rs` 从 Known-defect 转 Contract（两个测试改名 + 新增 1 个精度往返测试）、`tests/lsp_transport_and_json.rs` 的 d371 改名并断言 `Int(9007199254740993)` 精确往返；`tests/common_json_contract.rs`、`lsp_no_reparse`、`w2_5_closure_and_safety`、`lsp_negative_position`、`stage3b_tensor_and_static_checks` 同步。
- **数字**（本机 aarch64 复跑）：`common_json_contract` 6、`json_serializers_disagree` 4、`lsp_transport_and_json` 9、`lsp_no_reparse` 12 全绿。

### 缺陷探针 70 → 83 与中后端迁移台账

- `tests/fixtures/defect_probes/manifest.json` 70 → 83 条：新增 13 个 `m0_*.mora` fixture（深非尾递归、GPU 全局越界、JIT 结构键、DAG 真实计时、epoll 兴趣切换、Tuple、嵌套左值、模块单次初始化、`fin`、`where`、数值转换、`CombinatorFrame` 消失、p4 抢占/取消），全部 `guard: static_only` + `static_contains` + 分类/移除条件。
- 新增 `tests/midend_backend_rewrite_test_migration.json`（baseline `3fe7120`，11 条目）与 `tests/midend_backend_rewrite_test_migration.rs`（6 个测试：算术、Git 基线实时对账、负例、schema 规则、分类/前端台账联动、TempDir loader 负例）；`tests/frontend_rewrite_test_migration.rs` 的 `EXPECTED_NEW_PASSED` 2830 → 2837、`EXPECTED_ALL_NON_IGNORED` 2833 → 2840。
- **数字**（本机 aarch64 复跑）：`defect_probe_gates` 16 passed / 1 ignored、`midend_backend_rewrite_test_migration` 6、`frontend_rewrite_test_migration` 8、`core_architecture_guard` 48、`agent_context_authority` 7、`doc_link_hygiene` 2 全绿。

## [0.113.0] — Phase P6 Lean 4 启发的纯函数零拷贝、符号计算图自动微分与可判定依赖形状

在严格保持 **0 外部 Cargo 依赖**（`Cargo.lock` == 1 包）与单一执行管线的前提下，完成 `v0.113.0`（Phase P6）五项核心能力与前端类型系统重写收口：

- **P6-1 Perceus / FBIP**：控制 SSA 反向活跃性与末次使用所有权、借用推断、多发射续延安全，以及 `dict` / `list` / `Tensor` 唯一所有原地复用；`fbip_stats()` / `fbip_reset_stats()` 暴露遥测。
- **P6-2 SciLean 符号伴随**：`TensorComputeDag` 代数优化、4 遍算子融合、`autodiff` / `vjp` / `jvp` / checkpointing 与前后向联合融合。
- **P6-3 `omega` 形状与 `fin<N>`**：零依赖 Presburger 线性形状求解、`where` 维度守卫（覆盖 struct 构造、enum 变体、trait impl、impl 方法/算子分派与泛型函数调用；impl 头部支持带空格的维度谓词）、有界索引 `fin<N>` / `fin_range<N>()`、`Tensor.split` / `chunk` 静态形状算术与 `KernelProgram` 共享内存边界。
- **P6-4 trait `out` 函数依赖**：`out` 输出类型/常量参数、`ConflictingTraitOutParamImpl` 一致性检查、输入驱动的输出合成与异构链式 `@` / `*` 运行期分派。
- **P6-5 编译期卫生宏与 `einsum`**：`MacroScopeSet` / `ExpansionTable` 卫生展开；`einsum` 编译期解析/校验，MIR 编码为结构化计划，运行期降级为规范 `Transpose` / `Reshape` / `MatMul` / `SumAxis` / `Gather` 张量操作（无运行期字符串解析或朴素标量循环），自动参与 autograd、`trace_dag` 融合与设备后端。
- **`std/sync` 下沉与前端收口**：同步/事务原语由 `mod "std/sync"` 提供（`stm` 效果）；`src/typeck/core` 双向核心、`TypeArena` / `SymbolTable`、`MORABC02` v8、中立诊断与编译期预编译模块边界完成落地；新增旗舰示例 `examples/lean_fbip_symbolic_ad_and_omega.mora`。

### Phase 6 前端与类型系统重写收口（P6-1..P6-19）

- **同步与事务下沉**：`parallel` / `worker` / `transaction` / `commit` / `rollback` 从解析器、HIR、类型检查与 MIR 删除；`atom` / `deref` / `swap` 从类型与运行期内建删除。纯 Mora `std/sync` 以核心 `spawn`/`.join()`、`try_call` 与闭包可变单元提供 `Atom`、`parallel`、`worker`、`transaction`、`commit`、`rollback`，事务效果使用 `stm` 标签；旧语法与旧内建在编译期被拒绝。
- **单一双向类型核心**：`src/typeck/core` 成为唯一生产类型检查器（覆盖全部 26 个 `HirExprKind` 与 30 个 `HirStmtKind` 的双向 `check(expected)`/`infer()` 与多错误恢复）；`src/typeck/hir_hm/` 完全删除，生产无兼容层或双轨入口。`elaborate`、`modules/hir.rs` 与 LSP 快照统一经 `core` 检查。
- **中立身份与类型竞技场**：`TypeArena` 扩展为 `TypeId`/`ShapeId`/`DeviceId`/`EffectRowId`/`NominalId` 全量 interning；solver、`common::TypeckResults`、caching 与 lowering 消费稳定 ID。`common::ids::SymbolTable`/`SymbolId` 取代旧 `SymId`，贯穿符号表、lowering、字节码与 VM；`GlobalMeta` 与 `CompiledPattern` 的符号字段统一为 `SymbolId`，`MORABC02` 升级到 v8 并在载荷解码前拒绝 v6/v7。
- **`Any` 收口与 `L3002`**：`src/typeck/lint/any_census.json` 的 122 处 `rule_gap` 全部以真实静态/多态规则关闭（现为 196 groups / 217 occurrences / 42 files 全 `explicit_contract`，`rule_gap == 0`）；`AnyDensityConfig` 经 `elaborate`/`pipeline`/CLI `--any-density-config`/LSP 接线，LSP 快照携带 `L3002` warning。
- **D6 错误命名对齐（OD-1 Option A）**：`ModuleSyntaxError` 重命名为 `ModuleParseError`，新增 `diagnostic: Option<Diagnostic>`，`ModuleGraphError::Parse(ModuleParseError)` 保留结构化 `Diagnostic`/`SourceSpan`，并从 `typeck::modules` re-export；`pipeline`、LSP 与测试同步迁移。
- **常驻守卫**：新增 `module_parse_error_matches_adr_4_2_and_no_module_syntax_error_remains` 与 `typeck_results_stores_interned_ids_and_l3002_is_wired` 守卫并登记 A10 迁移台账；Phase 6 收官验收（fmt/check/clippy/串行全量测试/四个旗舰示例内存测量）全部通过。

### 依赖白名单收敛：宏层、领域错误与 runtime 值层收口

- **宏层拆分**：中立模板数据迁入 `hir::macros`，展开/hygiene 算法迁入顶层 `r#macro`；pipeline 与 LSP 显式编排，`typeck → macro` 边删除。
- **MIR 本地错误**：新增 `VerifyError`、`CodecError`、`LoweringError`，`lower_typed` / `verify_program` / codec 不再返回或包含 `MoraError`；`ControlConst` 的 runtime 物化迁入 `runtime::value::const_materialize`，优化器常量折叠改用中立数值契约；显式 dtype `Scalar` 与运行期分发保持一致，同 dtype 算术、比较与位运算可折叠，dtype 不匹配、溢出、除零等运行期错误保持未折叠。
- **LSP 本地错误**：新增 `LspProtocolError`，JSON-RPC 与 provider 错误不再依赖全局 `error`。
- **不兼容 Rust 路径迁移**：`mora::value` → `mora::runtime::value`，`mora::flow` → `mora::runtime::value_ops`，`mora::migrate` → `mora::pipeline::migrate`，`mora::typeck::macros` → `mora::r#macro`；不保留兼容 re-export。
- **Composition root 收敛**：CLI/main 统一经 pipeline facade 编译、格式化、迁移与 bundle 编解码，生产 `test_support` 依赖为 0；`compile_source` 统一返回中立 `PipelineError`。
- **完整白名单守卫**：常驻守卫从黑名单升级为 Accepted ADR 完整逻辑层白名单，最终审计 0 未列生产边、0 未知层、0 生产 `test_support` 边、0 逻辑环。

### 前端与类型系统 cutover：语法 v2、ModuleGraph 与预编译运行期

- **不兼容语法迁移**：具名函数统一为 `fn`，模块统一为 `mod` / `use` / `pub`，可变绑定使用 `let mut` 与 `place = expr`，效果行写在返回类型之后；`std/`、`examples/` 与 conformance 语料已由确定性迁移器迁到 v2。
- **类型结论驱动 lowering**：`common::TypeckResults` 成为唯一中立结论 home，方法/trait、数值转换、Tensor、效果行与宏来源都必须被 lowering 消费；缺失结论 fail closed。
- **ModuleGraph 与运行期边界**：所有模块依赖在编译期闭合并预编译；运行期只消费预编译 `ControlProgram` v7，不读取或编译源码。动态源码编译、交互式 REPL、运行期代码数据与未预编译模块回退全部删除，无兼容层或替代入口。
- **ModuleGraph 先于根解析**：生产管线与 `mora build` 都先由同一 v2 lexer 的顶层 `mod`/`use` 投影完成模块发现与图闭包，再构造根 CST/HIR 并绑定根导出；bundle 收集阶段不再调用根 CST/HIR 解析，结构守卫覆盖 pipeline 与 bundle 生产入口。
- **单一 v2 生产前端**：生产 lexer/parser 只接受 v2 语法，`task` / `import` / `then` / `end` / `do` 按普通标识符处理；旧 `src/lexer.rs`、独立 parser/typeck/formatter/runtime macro 路径全部删除。机械迁移器复用同一 CST 解析器的 migration-only 模式，不进入生产管线；值/操作层已收敛为 `src/runtime/value/**` 与 `src/runtime/value_ops/**`，顶层兼容路径删除。
- **MORABC02 v7**：字节码版本升至 7，codec 与守卫同步；v6 及更旧产物在载荷解码前以稳定版本错误拒绝，必须从源码重建。
- **文档同步**：规范、内核契约、标准库规范、README、影响源与架构图已按 Accepted `ADR-frontend-type-system-rewrite` 更新；旧 ADR 显式保留 Superseded/Amended 历史。

### R3-3：编译期卫生宏

- **Owned-HIR 单轨展开**：新增 `typeck::macros::{template,expand,hygiene}`，在类型检查与 lowering 之前展开宏模板；参数替换不重新解析 CST，所有实例节点获得 fresh `NodeId`，并传播 `MacroScopeSet` 与 `ExpansionTable` 调用点/定义点双位置帧。
- **卫生性与确定性**：模板局部绑定使用源不可拼写的 gensym；调用者实参在调用者作用域展开后 splicing；嵌套展开记录父帧与父作用域，递归深度 64、总展开数 4096，超限返回 `E3202`/`E3204` 结构化诊断。
- **不兼容迁移**：删除运行期宏、`Value::Macro`、`FunctionKind::Macro`、`GlobalKind::Macro`、`RegisterMacro` 与语言级 `macroexpand`。源码中的 `macroexpand("m", [args])` 必须改为直接调用 `m(args)`；依赖运行期递归宏的 fixture 改为固定深度宏组合，递归展开上限由编译期诊断覆盖。

### 类型系统健全性收口

- **Union / 可空分支**：`Union` 在子类型左侧改为全成员判定，`T | nil` 不再可赋给 `T`；无 `else` 的 `if` 保留 `nil`，等式比较仍允许可空值与成员值比较。
- **Match 穷尽性**：静态已知 scrutinee 的非穷尽 `match` 编译期报 `non-exhaustive match`；守卫臂不计入穷尽证明，动态 scrutinee 的非穷尽结果显式包含 `nil`。
- **Assign 左值**：`assign` 只接受裸标识符；`assign a[0] = v` / 字段目标明确报语法错误，不再静默退化为整变量替换。
- **Trait 契约与 coherence**：校验 impl 方法接收者形态、参数数量、参数/返回类型；未注解位置继承 trait 契约；重复 trait impl 与重复固有方法编译期拒绝。
- **ForAll**：使用点 fresh 实例化、期望位置 Skolem 化且不捕获自由刚性变量；低层统一器拒绝未实例化 `ForAll`，不再直接剥壳。
- **EffectRow 集合语义**：标签无序、去重，开放行变量按差集绑定；`{io, async}` 与 `{async, io}` 可统一。
- **字段访问**：静态已知非 struct 的字段访问与 struct 未知字段编译期报错；动态接收者保持运行期解析。
- **跨模块类型保真**：导出边界保留箭头参数类型与效果行变量，不再擦除为 `Any` / `Empty`。
- **不兼容变更**：依赖非穷尽 `match` 返回 `nil`、可空 Union 成员合一、重复 impl 后写覆盖、非裸名 `assign` 静默降级的源码必须改为显式穷尽/可空处理、删除重复实现或使用合法赋值语法。规范见 `docs/mora-spec.md` §3.8 与 `docs/decisions/strong-typing-policy.md` §7。

### 语言地基 #4：一等 `dtype` / `device` 泛型与存在类型 `DynTensor` + `unpack`

- **支柱 A — 一等 `dtype` / `device` / `const` 种属泛型参数**：
  - `src/common/types/type_def.rs` 与 `src/common/types/nominal.rs` 新增 `GenericParamKind::{Type, DType, Device, ConstInt}`、`Type::Device(Device)` 与按声明顺序保留的 `param_kinds`，支持 `struct Linear<dtype D, device Dev, const IN: int, const OUT: int>`、`impl<dtype D, device Dev, const IN: int, const OUT: int> Linear<D, Dev, IN, OUT>` 与 `task f<dtype D, device Dev, ...>(...)`；
  - `src/typeck/solver/unify.rs` 与 `src/typeck/hir_hm/expr/unpack.rs` 实现双向 `Device` 替换/合一、编译期泛型实参种属与元数校验（`dtype` / `device` / `const` / `type`）、显式泛型函数调用 `f<bf16, cuda:0, 2, 4>(x)`、`dtype`-kinded 刚性变量的 `float()`/`int()` 安全转换，以及 `ImportedStructMeta` 跨模块 `ordered_params`/`const_params` 传递；
  - 新增 `Tensor::zeros_like` / `Tensor::ones_like` / `Tensor::full_like`（完整继承 `dtype`/`shape`/`device` 含 GPU VRAM），并支持 `D` / `Dev` / `x.dtype()` / `x.device()` 在 `Tensor::{zeros,ones,full,randn,rand,from_list}` 与 `.to_dtype()` / `.to_device()` / `.to()` 上的静态见证溯源。
- **支柱 B — 零开销存在类型 `DynTensor` 与受控消除 `unpack`**：
  - `Type::DynTensor`（$\exists D:\text{DType},\, S:\text{Shape},\, \text{Dev}:\text{Device}.\,\text{Tensor}\langle D, S, \text{Dev}\rangle$）运行期复用裸 `Value::Tensor(Arc<Tensor>)` 零额外分配，通过 `t.into_dyn()`、`DynTensor::pack(t)` 与非对称协变子类型 `Tensor<D, S, Dev> <: DynTensor` 打包；无 `unpack` 时编译期严格禁止降型回 `Tensor`、禁止算术/`@`/取负及全部形状/数学算子（仅开放元数据、序列化与精度/设备迁移方法）；
  - 新增 `unpack e1 as x1: Tensor<D, [S, H], Dev>, ... in body [else fallback] end` 完整语法、无损 CST（`src/syntax/parser/unpack.rs`）、格式化支持（`mora fmt`）、HIR（`HirExprKind::Unpack`）、HM 唯一局部 Skolem 检查（支持多绑定共享、复合算术维度 `[S, H * HD]`、未定秩 `S` 上的 `[1]` 标量广播、外层 `const` 泛型保真与全部 4 条 Skolem 逃逸通道静态拒绝）及 Control SSA IR 单向降级（`src/mir/control/lower/unpack.rs`，零新 VM opcode、零字节码版本变更、完整保留 Autograd / JVP / 符号 `ComputeDag` 与 Perceus/FBIP 原地复用）；
  - `src/typeck/hir_hm/expr/mod.rs` 补齐 `if x != nil` / `if x == nil ... else` 静态空值收窄，服务可选资源句柄与可空通道。
- **标准库零兼容层强类型迁移与端到端回归**：
  - `std/nn/layers.mora` 升级为 `Linear<dtype D, device Dev, const IN: int, const OUT: int>` 与 `apply_rope<dtype D, S, device Dev>`，删除 `dtype_scale`，将 `Embedding` / `RMSNorm` / `SwiGLU` / `GroupedQueryAttention` / `TransformerBlock` / `CausalLM` 全面迁至 `DynTensor` + `unpack` + `kv_allocator` + `result<int, string>`（张量/分配器 `: any` 清零）；
  - `std/nn/optim.mora` 删除 `scalar_t`，将 `cross_entropy_loss` / `clip_grad_norm` / `sync_grads_async` / `SGD` / `AdamW` / `CompiledTrainStep` 全面迁至 `DynTensor` + `list<DynTensor>` + `Tensor::zeros_like` + `unpack` + `process_group | nil` + `list<task_handle<DynTensor>>`；
  - `std/nn/safetensors.mora`、`std/nn/gguf.mora` 迁至 `DynTensor` / `dict<string, DynTensor>` / `result<DynTensor, string>` / `bytes`，`std/nn/serving.mora` 的 `channel<...>` / `task_handle<nil>` / `HttpResponse | nil` 全部强类型化；同步迁移两枚旗舰示例并新增 `tests/p6_dtype_device_generics_and_unpack.rs`（6 项综合端到端测试）。

### 语言地基 #3：一等可微张量索引原语 `index_select` / `Tensor::embedding` 与原生旋转位置编码 `rope`

- **张量值层与零拷贝/FBIP 内核 (`src/value/tensor/ops.rs` + `src/value/tensor.rs`)**：
  - 新增 `t.index_select(axis, indices)`（任意维数 `>= 1`、负轴归一化、连续与跨步视图、保留全部 `dtype`/`device` 含 GPU VRAM 上传，按元素字节宽度直拷零 one-hot 矩阵，仅在 AD/DAG 跟踪开启时构造扁平源索引映射）；
  - 新增 `Tensor::embedding(weight, indices)`（支持 1D/N-D 嵌套 `list<int>` 与整数 `Tensor` 索引，直接逐行字节拷贝 `[V, E] -> [...idx_shape, E]`，支持具名参数 `weight`/`indices`）；
  - 新增 `x.rope(pos_offset?, theta?)` 与 `Tensor::rope(x, pos_offset?, theta?)`（任意 `rank >= 2` 的 `[..., seq_len, head_dim]` 成对交错 2D 旋转，单次预计算 `(seq_len, head_dim / 2)` cos/sin 表以 `O(numel)` 原生执行，未跟踪单所有者路径经 Perceus/FBIP 原地复用缓冲并计入 `tensor_host_reuses`，支持 `inverse` 精确正交转置 `R(theta)^T = R(-theta)`）。
- **四套微分与计算图引擎全链路打通**：
  - `index_select` 与 `Tensor::embedding` 直连现有 `TapeOp::Gather` / `DagOp::Gather <-> ScatterAdd`，覆盖反向 `grad`/`value_and_grad`、前向 `jvp`、任意阶 `grad^n`/HVP 与符号编译 `ComputeDag`；
  - `src/runtime/autograd.rs`、`src/runtime/autograd_higher_order.rs`、`src/runtime/compute_dag.rs` 及 `src/runtime/compute_dag/autodiff.rs` 新增 `TapeOp::Rope` / `DagOp::Rope`（`Rope` / `RopeInv`），实现一阶 VJP/JVP、任意阶 `grad^n`/HVP 与多输出符号图 AD（含 CSE 与成本模型）零回退精确微分。
- **HM 静态类型校验、方法注册表与 LSP 同步**：
  - `src/typeck/tensor_rules/{assoc,method,mod,tests}.rs`、`src/typeck/builtin_methods/tensor.rs`、`src/typeck/methods/registry/methods.rs`、`src/typeck/hir_hm/{expr/mod,method_dispatch}.rs` 及 `src/lsp/providers/completion.rs` 完整接入 `index_select` / `Tensor::embedding` / `rope` / `Tensor::rope`，编译期静态检查维度秩、轴越界、整数索引类型、非空索引列表、浮点 `dtype`、偶数 `head_dim`、正值 `theta` 及输出符号形状推导（并传播 `grad` 跟踪标记）。
- **标准库零兼容层迁移与端到端回归**：
  - 删除 `std/nn/layers.mora` 中基于稠密矩阵乘法的 `one_hot_matrix` 与 `build_rope_swap_matrix`（净删 82 行），将 `Embedding::forward` 改为 `Tensor::embedding`、`apply_rope` 改为 `x.rope(pos_offset, theta)`；
  - 将 `std/nn/optim.mora` 的 `cross_entropy_loss` 改为 `logits.log_softmax()` + `.reshape([seq_len * vocab_size]).index_select(0, flat_ids)` + `-picked.mean()`，彻底移除 `std/nn/optim -> std/nn/layers` 依赖边并同步更新 `std/manifest.json`；
  - 新增 `tests/p6_tensor_indexing_and_rope.rs`（5 项综合测试，覆盖全维/视图/低精度/四套 AD 与符号 DAG/FBIP 原地复用/16 项 HM 静态拒绝/实机 CUDA+Vulkan 设备驻留对等）。

### 语言地基 #2：定长槽位索引 `StructInstance` 与一等 `result<T, E>` 类型完备化

- **定长槽位 `StructFields` 彻底取代每实例 `HashMap<String, Value>`**：
  - 新增 `src/value/struct_fields.rs`（`StructFields(Arc<Vec<Value>>)`），按字段声明顺序连续存储槽位，消除每实例 `HashMap` 分配与字段名 `String` 克隆；`StructDefRuntime` 预构建共享 `field_index` 查找表（`<= 8` 字段线性扫描、`> 8` 字段哈希表）；
  - 单所有者 Perceus/FBIP `ProjectField` 通过 `Value::MissingArg` 墓碑占位在 `O(1)` 原地迁出字段并保持兄弟字段槽位不变（计入 `fbip_stats().get("struct_inplace_projections")`），共享/多发续延路径自动退化为写时复制；
  - 同步迁移 `StructInitState`、`Value::PartialEq`、`Display`、`flow::json`、`pattern` 解构及 `Layer` 参数收集/重载至定长槽位，并移除 `Dict::remove_if_unique` 与 `ScriptFrame::take_struct_field`。
- **编译期槽位解析与 `MORABC02` 字节码 v6**：
  - `ControlInst::ProjectField` 新增编译期静态槽位 `slot: Option<u32>`，对本模块与导入 `struct` 直接解析声明槽位号，VM 热路径直接数组索引、零 `String` 分配与零 `HashMap` 查找；
  - `MORABC02` 字节码升至 `v6`，完整序列化 `ProjectField.slot`（`coalesce_project_fields` 保留静态槽位）。
- **一等 `result<T, E>` HM 类型系统补齐与标准库零兼容层统一迁移**：
  - 补全 `src/typeck/hir_hm/pattern.rs` 的自顶向下模式类型传播（`result<T, E>` `Ok(v)`/`Err(e)` 载荷定型、变体名与元数静态校验，同步覆盖名义枚举/结构体/元组/列表/字典模式）；
  - 收紧 `infer_try` 对 `Type::Result_` 的外层返回类型静态校验（非 `result` 具体返回类型或错误位不兼容一律在编译期拒绝）；
  - 删除 `std/math/bigint.mora`、`std/nn/safetensors.mora`、`std/nn/gguf.mora` 中的 3 套自定义 `BigIntResult<T>`/`SafetensorsResult<T>`/`GgufResult<T>` 枚举及 6 个手写拆包辅助函数，全面迁移至内建 `result<T, string>` + `?` 传播（同步更新 `std/nn/layers.mora`、示例与测试集，新增 `tests/p6_struct_layout_and_result.rs` 6 项回归测试）。

### 语言地基 #1：一等零拷贝 `bytes` 原语、Perceus/FBIP 原地复用与 `O(1)` 字符串字节扫描

- **词法/语法/HIR/HM 类型系统一等 `bytes`**：
  - 支持 `b"..."` 字节字面量（含 `\0`/`\r`/`\n`/`\t`/`\\`/`\"`/`\xHH` 编译期解码）与 `match` 字节模式匹配；
  - `Type::Bytes` 与 `Type::String` 严格隔离、零隐式互转；`MORABC02` 字节码升至 `v5`，完整序列化 `ControlConst::Bytes`、`CompiledPattern::Bytes` 与 `BuiltinFnId::{Bytes,BytesConcat,BytesFromHex,TryBytesFromHex}`。
- **零拷贝值表示与 Perceus/FBIP 原地复用**：
  - 新增 `src/value/bytes.rs`（`Bytes { buf: Arc<Vec<u8>>, offset: usize, len: usize }`）与 `src/runtime/builtins/bytes.rs`（32 个方法 + 7 对小端数值编解码 `read/push_{u16,i16,u32,i32,i64,f32,f64}_le`）；
  - `b[start..end]` / `b.slice` / `b.split` 共享底层 `Arc<Vec<u8>>` 零分配切片；单所有者末次使用路径上 `push`/`set`/`concat`/`+`/`push_*_le` 原地复用缓冲（计入 `fbip_stats().get("bytes_inplace_reuses")`），多发续延与共享切片路径自动退化为写时复制。
- **`string` 零分配 `O(1)` UTF-8 字节级扫描**：
  - 新增 `byte_len`、`byte_at`、`byte_slice`（校验 UTF-8 码点边界）、`find_byte`、`to_bytes`，消除标准库文本协议解析中基于 `split("")` 的逐字符字符串分配。
- **二进制 I/O 与标准库无兼容层统一迁移（`AGENTS.md` §0 / §6）**：
  - 移除 `file.{read_binary,read_binary_range,write_binary}` 及旧十六进制 `file.{read_bytes,write_bytes}`，将 `file`/`checked_path`（`read_bytes`/`read_bytes_range`/`write_bytes`，支持 0 字节空文件）、`tcp_stream`/`tls_stream`（`read_bytes`/`write_bytes`）与 `Tensor.{to_bytes,from_bytes}` 全部收口至 `bytes`；
  - 同步重写 `std/{io,nn/tokenizer,nn/safetensors,nn/gguf,math/bigint,net/http}.mora` 与旗舰示例，修复 `std/net/http.mora` 中多字节 UTF-8 `Content-Length` 按码点数误算及二进制响应体支持缺口；新增 `tests/p6_bytes_and_byte_scan.rs`（7 项端到端回归）。

### 架构治理：冻结「为去 Rust 化而重写底层库」的伪自举动作（ADR-freeze-pseudo-bootstrapping）

- **顶层规则与 ADR 定稿**：新增 `docs/decisions/freeze-pseudo-bootstrapping.md` 并在 `AGENTS.md` §0.8 写入硬性禁令——在全语言原生机器码 AOT 后端与核心语言原语（一等零拷贝 `bytes`、定长无装箱 `struct`/`enum` 值布局、编译期卫生宏 P6-5、受控运行期形状存在类型解包）全部落地并冻结之前，全面冻结将宿主原语改写为解释态 `.mora` 的伪自举动作，废止 `docs/standard-library-tiers.md` 原 §4「删除 Rust 侧只留 stage0」及 L0–L5 底层库去 Rust 化重写路线。
- **宿主原语与纯 Mora 库职责分界 + 清单例外清零**：
  - 按实际职责（`AGENTS.md` §7）将字节级有界 RFC 8259 宿主原语登记为 `json`（`builtin/json`，`modules: ["json"]`，`deps: {}`），将编译期 `@tag(json=...)` 结构化映射模块登记为 `std_json`（`std/json`，`modules: ["std/json"]`，`deps: { "json": ">=0.1 <0.2" }`），消除 `json -> json` 自依赖与 `E5.1` 限期重写例外；
  - 对齐 `tests/std_library_conformance.rs` 的 `E4.1` 检查与 `docs/std-library-spec.md` 原文（「内建库随编译器发版；基础库承诺跨平台行为一致」），承认领域型跨平台宿主原语 `exec` 作为 `specialized` 内建库的正当性并撤销其 `E4.1` 限期重写例外；全仓 23 个官方库的符合性例外总数降至 **0**；
  - 将 `S5.5` 口径由「自举期间一律 `experimental`」更正为真实的工程判据：「v0.x 核心原语收敛期（1.0 前）全部库一律 `stability: experimental`」。
- **防回潮门禁**：`tests/std_library_tiers.rs` 新增 `pseudo_bootstrapping_rewrites_and_exceptions_are_frozen`，严格断言官方库清单零自依赖、零符合性例外、零「重写为纯 Mora / 纯 Mora 实现接管 / 自举后 / 只留 stage0」伪自举指令。

### IO 驱动修复：aarch64 `epoll_event` ABI 修正 + 两处丢唤醒 / reactor 毒化

- **aarch64 上原生事件驱动整体失效（最严重）**：`src/runtime/io_driver/epoll.rs` 的 `EpollEvent` 用
  `#[repr(C, packed)]` 写死了 x86_64 布局（`data` 偏移 4 / size 12）。Linux 的 `struct epoll_event`
  **只在 x86_64 是 packed**（内核头 `EPOLL_PACKED` 仅 `__x86_64__` 定义），aarch64 上是
  `data` 偏移 8 / size 16 → 事件回读时 token 被左移 32 位（实测 `0x1234` 读成 `0x123400000000`），
  `epoll_ctl` 登记的 token 同样错位，且 `Vec<EpollEvent>` 存在越界写。
  后果：`Poller::dispatch` 查表必 miss → **waker 永不触发** → 所有 TCP / HTTP / MCP / 分布式 fiber
  永久挂起（gdb 现场：io-reactor 紧循环在 `epoll_ctl`、4 个 worker 全空闲、主线程 parked 在 `block_on`）。
  修正为按架构声明布局（x86_64 packed / 其它架构 `repr(C)`），并加编译期 ABI 尺寸断言钉住。
- **同一 fd 上多个等待者互相顶掉 waker（跨平台丢唤醒）**：`SlotState` 每个方向只存**一个** `Option<Waker>`，
  `ReadyFuture::poll` 直接覆盖它、`dispatch` 只 `take()` 一个 → 同一 fd 上并发等待时**只有最后注册的
  那个被唤醒**，先到的永远收不到通知。改为每方向一个等待者队列（每项带唯一 id，避免两个 future 共享
  同一 waker 时误删对方条目），`dispatch` 唤醒该方向全部等待者。
- **reactor 被一个已失效 socket 整体毒化（Windows 专属）**：`WSAPoll` 与 `poll(2)` 不同，数组里有**一个**
  无效 socket 就整次失败（`WSAENOTSOCK`），而代码 `if n <= 0 { continue; }` → 热自旋且一个事件都不再
  派发 → 进程内后续所有 IO 永久挂起。epoll 侧免疫（`epoll_ctl` 返回 `EBADF` 只跳过那一个）。
  三条触发链一并堵住：`MoraTcpStream::close()` 关闭前先从 poller 摘除注册项（新增
  `IoRegistration::unregister()`）、`ReadyFuture` 补 `Drop`（放弃等待时复位兴趣位）、
  注册项字段前移（Rust 按声明顺序 drop → 先注销、后关句柄）。三个后端（epoll / kqueue / wsapoll）
  的轮询失败路径统一改为退避重试；wsapoll 补 `POLLNVAL` 分支（**取 winsock2.h 的 0x0004，不是 POSIX 的
  0x0020——后者在 Winsock 里是 `POLLWRBAND`**）。
- **数字**：修复后 6 个挂死 target + 4 个失败 target 全部转绿（`p4_distributed_and_profiler` /
  `p4_unboxed_vm_and_fibers` / `p5_distributed_v2` / `w2_tcp_networking` / `w4_std_http_and_mcp` /
  `signature_parity` / `p3_tls_and_https` / `w2_4_scheduler_and_reactor` / `p3_cli_fmt_test_and_examples` /
  `p5_std_nn_llm_and_perf_cli`）；新增 2 条回归（`concurrent_readers_on_one_stream_are_all_woken`、
  `io_still_works_after_a_stream_is_closed`）。

### 标准库体系：三层分类 + 官方编写规范 + 符合性门禁 + 库写法规范化

- **三层分类**：基础库（随编译器发版、跨平台一致）/ 特化库（独立发版、默认实验）/ 适配库（跟规范走、
  只承诺「能编译、能过测试、跟得上上游」）。定类按**固定顺序的三个问题**，第一问命中即停：
  ① 不跟任何外部版本且「删掉它连程序都写不出来」→ 基础库；② 跟随外部规范或二进制格式
  （TLS→RFC 8446、X.509→RFC 5280、GGUF→容器格式、CUDA→驱动 ABI）→ 适配库；③ 都不是 → 特化库。
  顺序不能换：**JSON 按第二问落适配库**。`kind` 决定承诺上限与版本节奏、`stability` 记录当前状态，
  两者正交；v0.x 核心原语收敛期一律 `experimental`（含基础库），不设“去 Rust 化”限期例外。
- **官方标准规范** `docs/std-library-spec.md`（`mora-stdlib-spec/1`）：39 条编号条款（必须/应当/可以），
  按三类作用域划（库级 / 纯 Mora 模块级 / 内建库级 = Rust 侧模块对象），每条标注「自动可检」或「需评审」；
  需评审条款由清单里的签署记录担保，**缺签署记录的库视为未符合规范**。偏离「必须」条款的唯一途径是
  登记例外（条款号 + 理由 + 到期时间）。
- **清单 `std/manifest.json`**（唯一事实源，23 个官方库）：登记 `kind` / `stability` / `interface` /
  `namespace` / `deps` / `bridge` / `platform` / `license` / `publish` / `conformance`；适配库另带版本矩阵
  （跟随什么 / 支持什么 / 拒绝什么 / 怎么降级）。依赖按「import 闭包 ∪ 内建库调用」登记。
- **符合性检查器** `tests/std_library_conformance.rs`：逐库逐条判定并打印符合性表，任一库任一「必须」条款
  不通过即门禁失败（23 库 × 39 条款 → 自动违规 0、需评审未签署 0）。配套门禁：
  `tests/std_library_tiers.rs`（清单完整性 / 字段校验政策 / 依赖方向 / 官方库只依赖官方库）、
  `tests/std_library_module_rules.rs`（库模块顶层只允许声明与导出常量）、`tests/std_library_format.rs`
  （写法符合 `mora fmt`）。共用件在 `tests/common/stdlib.rs`。
- **字段校验政策**：界线只有一条——**管理器要靠它做决定的字段，拒；只用来显示的，警告**。拒绝项：
  命名空间冲突、接口版本无法解析、依赖范围语法错、桥接描述为空、适配库缺版本矩阵、基础库/特化库收窄平台、
  索引发布时字段缺失或处于降级；警告项：kind 提示值越界、目标平台写错、许可证不是 SPDX——警告后继续，
  **并在构建日志与 lockfile 里记 degraded**。发布到索引全字段严格、缺一不可；**降级只对本地安装开放**。
  `kind` 只是提示，代价要认：社区库可自称 adapter 却被 base 依赖，管理器不报错；**官方库之间仍严格校验**，
  放松只发生在官方这一侧之外。官方侧默认全平台，**只有适配库**可收窄平台。
- **库的写法规范化**：`std/` 15 个 `.mora` 里原有 **14 个**不符合 `mora fmt` 规范，已统一格式化
  （**13 个文件 499 增 / 499 删，纯空白改动**，`git diff -w` 为空；Mora 的块结构由缩进决定，格式化器
  只改缩进量不改结构），并由格式门禁逐文件比对、指出第一处差异的行号。
- **数字**：符合性 23 库 × 39 条款全绿；四道库门禁全绿；全量回归 **263 个 test target / 1530 passed /
  0 挂死 / 6 failed**（6 条全是本沙箱的环境限制：5 条为无 GPU 导致 vulkan:0 编译 SPIR-V 管线失败，
  1 条是 lib 目标内 2 个 aarch64 专有用例——`native_wx_jit_step_pos_and_sign_avx2_sse2_f64_f32_exact`
  断言「must be JIT-eligible on x86-64」但用例本身无 arch cfg、`row_norm_...` 的 Vulkan 管线编译）。

### 库的层级违规修复：基础库不再依赖特化库 / 适配库

- 符合性检查器查出两处**基础库依赖上层库**（写库时未做依赖处理），已**改代码**修掉，不靠例外登记：
  - `std/os`（基础库）用 `exec.parallel` → 依赖特化库 `exec`：**拆出新库 `std/proc`**（进程执行领域，
    特化库，依赖内建 `exec`），`run_cmds` 整体搬过去——「进程执行」不属于「路径 / 环境 / 平台元信息」
    的能力面；`std/os` 回到只依赖 `file` 的干净状态。新库在 `src/lib.rs::resolve_std_module` 登记
    （Mora 的 import 语义是把导出名引入作用域：`import "std/proc"` 后直接调 `run_cmds(...)`）。
  - `std/math/bigint`（基础库）用 `json.stringify` 转字符串（4 处）→ 依赖适配库 `json`：改用自由内建
    `str()`（实测 `str(int)` 与 `json.stringify(int)` 输出逐字节相同，含负数）→ bigint **零依赖**。
- 连带：`tests/hir_hm_effects.rs` 里硬编码的「`std/os.mora` 的 `run_cmds` 效果行」样例随库迁移到
  `std/proc.mora`；两个库的 S8.2 例外已撤销（**例外不该用来掩盖实现错误**）。
- 复核：`std/nn/layers` → safetensors/gguf 的耦合**是正当的**——它传/收的是**张量字典**，格式解析仍留在
  适配库，领域层没有吃外部格式的解析结果。

### 形状求解器拆分与可靠性回归：按职责拆分 + 穷举精确真值差分 + 缺口登记

- **按职责拆分** `src/common/omega.rs`（原 1848 行单文件，混装仿射规范形 / 单项式积 / Presburger 求解器 /
  公开 API / 内联测试五件事）：`omega/{affine,monomial,dims,solver}.rs` + `omega.rs` 门面，
  **所有既有路径 `crate::common::omega::X` 不变**（零调用点改动）；守卫同步把 `src/common` 纳入单文件
  有效行 ≤ 2000 预算（此前只覆盖 syntax/hir/typeck/mir 四组 → 该文件可无约束膨胀）。
- **可靠性回归**：新增 4 条**穷举精确真值**差分用例（单变量线性系统的解集可解析为区间/单点，不依赖搜索盒，
  避免「解落在盒外」的假警报）——`check_sat` 与 `entails_le` 各 20000 个随机系统零偏差，
  `dims_equiv` / `check_reshape_volume` 各 20000 例无「判真而假」；另加 `documented_claims_hold`
  把文件头宣称的能力（GCD 不可满足性判定等）钉成用例。**求解器判定不得误判**：前者进类型检查
  （形状相等判错 = 放行错误形状），后者决定 reshape 是否放行（判错 = 静默改变元素数）。
- **维度合一的判定修正**（`unify_dim_linear` 的 `Bind` / `Contradiction` 两个出口直接决定类型检查结论）：
  - **Bind 可能给出非法维度**：求解器按 ℤ 解，只挡负数、漏了**表达式**这类解的合法性
    （例如 `2 * _d0 == 0 - 2 * S` 的解是 `-S`，对 `S >= 1` 必 < 1）。随机差分里约 **4%** 的
    Bind 绑到了非法维度值。
    （注：「非法」指**负数**维度。**0 维是合法的空张量** —— `std/nn/safetensors` 的
    `Tensor<u8, [0], cpu>` 就是零字节载荷的类型；把 0 当非法是本轮一度走错的前提，见下条更正。）
  - **把「符号量取值未知」当成「不可整除」→ 假 Contradiction**：`2 * _d0 == H`（H 符号量）被以
    「2 does not divide H」判为无解，但该理由是假的（H 为偶数时就有解），正确结论是「未定」。
  - **表达式解也要过维度域判定（最终闭合）**：上条只修到常数解，表达式解（如 `Bind(0, S - 3)`）
    仍可能交出不是合法维度的绑定。判定分**两套判据**（三态
    `Legal` / `NoLegalSolution` / `Undecided`），接在线性单 meta / 多 meta 与单项式四条 Bind 路径上：
    - **解依赖符号量（泛型参数）** → 程序要对**所有实例化**都成立 → 解必须**可证 >= 1**
      （只靠「符号量 >= 1」与原等式推出）。例如 `2 * _d0 == 2 * S - 2` 的解是 `S - 1`：
      由 `S >= 1` 推不出 `S - 1 >= 1`，而 `S = 1` 的实例化解为 0 → **拒绝**，
      不能把 `S - 1` 当正解绑出去。
    - **解只依赖 meta** → meta 由实际类型实例化，运行期各维度必然 >= 1 且满足该等式 → 只需
      「等式在所有维度 >= 1 下有解」即可证安全 → **不误拒**（`_d0 + _d1 == 5` 的解 `5 - _d1`
      照常绑定）。另：等式在所有维度 >= 1 下**无解**（如 `_d0 == 0`、`_d0 + _d1 == 0`）→
      没有合法维度解 → `Contradiction`。
  - **累积约束集（把「误拒合法泛型程序」的代价消掉）**：维度合一不再「解一个方程就绑定」，
    而是**把所有已知维度等式累积起来** —— 类型替换表 `Substitution` 带一份约束集，
    合一时增量追加，替换表合成时取并集；后续判定（解是不是合法维度）在**整组约束**上做。
    这样「泛型参数的范围被别的约束钉住」就能证明出来：`S == M + 1`（M ≥ 1 ⇒ S ≥ 2）⇒
    `S - 1 >= 1` 可证 ⇒ **不再误拒合法泛型程序**；只看当前方程则证不出来（只能判「未定」）。
    **结构化路径也走同一套判据**：`Meta(id) := expr` 的直接绑定此前完全不做合法性检查，
    现在与求解器路径一致（等式同样进约束集）。判据三态：`Legal`（可证 >= 1 → 绑定）/
    `NoLegalSolution`（等式在所有维度 >= 1 下无解 → 拒绝）/ `Undecided`（证不出 → 拒绝，
    **不把没证明过的解当正解**）。
  - **维度域与运行期对齐（ℤ≥1）**：类型层放行 0 维、运行期 `checked_numel` 拒收，是同一种
    「类型层放行、运行期必错」——只是对象从负数换成了 0。**实测**：`std/nn/safetensors` 的零字节
    路径（`std/nn/safetensors.mora:361`）确实执行到 `Tensor::zeros([0], dtype = "u8")`，
    运行期直接报「Tensor shape dimensions must be positive (> 0)」（切片到空维度同样被拒）。
    ⇒ 维度域统一为 **ℤ≥1**，并修掉两处 0 维构造：
    - `std/nn/safetensors.mora` / `std/nn/gguf.mora` 的零字节张量改为**显式报错**
      （「tensor 'x' has 0 bytes, which Mora cannot represent (tensor dimensions must be >= 1)」）
      ——0 维张量在 Mora 里本就无法表示（`checked_numel` 与切片都拒），报错才是诚实口径；
    - `examples/ml_weights_safetensors_gguf.mora` / `examples/llm_train_and_serve_e2e.mora` 的
      错误兜底哨兵由 0 维改为 1 元素（断言相应改为 `numel() > 1`）——原哨兵在运行期会炸，
      根本到不了断言。
    - `src/typeck/solver/unify.rs` 的常量→维度路径：绑定 `Type::ConstInt(n)` 到推断元变量时，
      原判据只挡 `n < 0`，**0 会被原样写进 `dim_mapping`**（注解写成 `[0]` 的 0 维因此能进
      替换表）→ 改为只接受 `n >= 1`。这条路径无法区分「维度元变量」与「const 泛型整数元变量」
      （`TypeVarId::Meta` 是两层共享的 id 空间），所以不合法常量只**不记维度**（维度保持未定），
      而不是直接判类型错误。
  - 回归：新增 6 条用例（20000 个随机单 meta 数值等式对**精确 ℤ 解集**逐条对照：Bind 必须满足等式、
    必须是合法维度、必须是精确解；Contradiction 必须真的没有合法维度解；30000 组「符号量 + meta」
    系统验证表达式解不得可证 < 1——该判定用**独立**的边界分析实现，不复用被测代码；
    `generic_symbol_solution_must_hold_for_every_instantiation`：S-4 类泛型解拒绝 / `2 * S` 正常绑定 /
    只依赖 meta 的解不误拒；`accumulated_constraints_prove_the_generic_range`：同一绑定在只看当前
    方程时判「未定」、累积「S == M + 1」后可证合法；`zero_and_negative_dimensions_have_no_legal_solution`：
    0 维与负数维度都无合法维度解）。
- **整除契约与 0 维的两处收口**：
  - **库的整除契约改为运行期前置检查**：`std/nn/layers` 的 GQA 契约（`expand_kv_heads` 要求
    `n_heads` 是 `n_kv_heads` 的整数倍、`gqa_init` 要求 `d_model` 是 `n_heads` 的整数倍）此前
    只靠整数除法**静默取整**。这两个值是**运行期整数**、编译期不可判定 → 在库侧显式拒绝
    （`assert(...)`），把静默的错误结果换成明确的报错。
  - **类型注解里的 0 维直接拒绝**：维度域是 **ℤ≥1** → 注解里写死 `[0]` 的张量类型在运行期
    不可能有值，属于 uninhabited 类型，编译期就拒绝（`src/typeck/elaborate.rs` 的注解校验层），
    而不是放行一个运行期必错的签名。回归：`tests/builtin_gaps.rs` 的
    `zero_extent_tensor_annotations_are_rejected`。
  - **整除能力收进 `#[cfg(test)] impl`**：`assume_divides` / `entails_divides` /
    `entails_divides_expr` 移出主 impl，收在 `solver.rs` 的显式测试块里 —— 语言层还没有
    「维度整除契约」的表达方式，类型层无从把整除约束喂进来，这套能力因此**没有生产消费者**
    （不以「生产可用」的名义挂着一条实际走不到的路径）；待有了表达方式再接进生产路径。
- **缺口登记**（文档与实现对齐）：
  - **整除型维度契约没有静态检查**——官方库存在整除型前提（`std/nn/layers` 的 `n_heads / n_kv_heads`
    （GQA 要求整除）与 `d_model / n_heads`），目前只靠运行期整数除法静默截断；本模块备有整除下降能力，
    但入口 `assume_divides` / `entails_divides` 是 `#[cfg(test)]`、生产路径尚未接线，且求解器未接入形状
    合一路径（`unify_dim_linear` 走纯代数）→ 文件头原先把「精确整除下降」列为三大能力之一，与实现不符，
    已按实际可达性改写并登记为已知缺口。
  - 求解器的**唯一生产消费者**是 `src/common/kernel_bounds.rs` 的 GPU 共享内存边界证明。
- **CI 门禁**：`cargo clippy --workspace --all-targets --all-features -- -D warnings`（告警即错误）——
  本轮新增文件原有 10 处未满足（`collapsible_if` 7 / `needless_borrow` 1 / `question_mark` 1 / 未用导入 2），
  已修（只动新增文件）。
- **数字**：omega 9 个用例全绿（含 4 条差分回归，单条各覆盖 20000 组输入）；守卫 6/6；
  `cargo fmt --check` 通过；上游 CI 的 Check / Clippy / Rustfmt / ubuntu / windows 全绿，
  只剩 **macOS 的 `cargo test --lib`** —— 那是基线就有的既有红灯。

### D2：强类型收口（静态已知类型不得隐式放宽）

- **定位对齐**：项目根本定位为静态类型、隐藏定位为强类型；能静态判定的错误必须在编译期拒绝。
- **导入模块严格化**：删除 `imported_module` 宽松标志（api/env/expr 的 2 处条件），导入模块体与根程序同口径；暴露的 2 处 std 真实错误按「显式 any 动态逃逸」修源码（`std/mcp.mora`、`std/nn/serving.mora`），零豁免。
- **未知方法静态化**：查表链未命中后，静态已知接收者（string/list/tuple/result/channel/task_handle/Tensor/名义 struct&enum/context/checked_path/compute_dag/kv_allocator/memory_pool/process_group/trace_profiler/tcp*/tls*）报 `unknown method '.m()' on <T>`（含可用方法提示）；闭包方法集谓词 `receiver_has_closed_method_set`；Any/Unknown/TypeVar/TraitObject/模块对象/Bool/Char/Nil/数值标量/dict 保留（残余豁免逐条记录于 ADR §6，附证据与移除条件）。补 6 组运行期已实现、类型层缺规则的方法（list 统计+sort、string/dict json、数值 math 三族、struct 参数状态方法）。
- **约束判定收口**：`is_covered_type` 语义改为「整棵类型不含 Unknown/Error 才可施加子类型约束」，81 处调用逐点审计（静态已知类型之间无跳过）；`src/` 中 `允许漏报` 注释 0 处；堵住 `let x: unknown = 1` / `list<>` 注解逃逸（elaborate 直接拒绝）。
- **ADR**：`docs/decisions/strong-typing-policy.md`（不动点、三条口径、保留语义、负例覆盖、std 修复/补规则清单、6 项残余豁免与移除条件）。
- **数字**：`tests/strong_typing.rs` 17 条负例全绿；合并树串行全量 **260 套件 / 2083 passed / 0 failed / 1 ignored**；guard 6/6；fmt/clippy 0；`允许漏报` 与 `imported_module` grep 0。


### D1：清掉契约最后 3 个既有缺口（parse_hir 定稿 / 宏展开阶段 / 值层形状 ADR）

- **parse_hir 定稿**：新增 `src/hir/error.rs` 的 `HirLowerError { span: Option<Span>, message: String }`
  （实现 `Display` / `std::error::Error`；`span` 为 HIR 0 基行列，Display 排成对外的 1 基行列，
  与 CLI 既有「消息 at 行:列」文本逐字一致；前置闸错误 `span: None`、消息自带位置）。
  `parse_hir` 签名改为 `Result<HirProgram, Vec<HirLowerError>>`：成功给完整程序，失败给全部
  结构化错误，**不返回半成品程序**。src/ 与 tests/ 的 44 个 Rust 调用点（含 2 个 src 内
  `cfg(test)` 模块）全部迁移；同时同步 2 处守卫签名/探针文本与 1 处 conformance fixture 注释。
  无 tuple 兼容 helper：生产路径（pipeline / LSP / test_support / typeck modules）改 `map_err`
  包装，测试改 `unwrap_or_else(|e| panic!)` 或 `.err().expect(..)`。
- **宏展开阶段 ADR**：新增 `docs/decisions/macro-expansion-phase.md`。当前宏语义是运行期宏调用
  （HIR `MacroDef` → `ControlInst::RegisterMacro` / `FunctionKind::Macro` → 运行期 `Value::Macro`
  帧；`macroexpand` 与宏调用同一实现，实参先求值），编译期不展开。`expand_hir_macros` 从锁死
  签名与缺口清单移入 P6-5 计划项（含实施前置与验收清单）；契约 §3 删除该签名。守卫断言
  `src/` 中该符号出现 0 处（禁假实现），并逐项断言运行期宏 e2e/builtin 测试与两个 fixture 仍在。
- **值层形状 ADR**：新增 `docs/decisions/runtime-value-shape.md`。类型层 `DimExpr` 符号代数
  （`src/typeck/tensor_rules/`，产出类型模板 + 求解约束）与值层 `Vec<usize>` 具体维度
  （`src/runtime/compute_dag.rs`，产出实际形状或运行期错误）是两套表示、两个入口，不共享实现
  （共享会引入 runtime → typeck 反向依赖或把符号维降级成具体维度）。守卫新增断言：值层三函数
  （`broadcast_shapes_dag` / `matmul_shape_dag` / `sum_axis_shape_dag`）恰 1 处定义且只在
  `src/runtime/compute_dag.rs`；类型层入口只在 `src/typeck/tensor_rules/`；runtime/value 代码行
  不得出现 `use crate::typeck`。
- **契约/守卫同步**：`docs/core-kernel-contract.md` §2 / §3 / §5.3 / §10 / §11 更新，锁死签名新增
  parse_hir 新签名与 HirLowerError 结构；`PLANNED_APIS` 8 条全部 `PresentFinal`，删除 FIXME 探针
  与 `Absent` 分支；新增缺口清零断言（无 `FIXME(`、无未落地项登记、无未勾选完成判据）。
  `docs/mora-spec.md` §11.2 标注展开阶段；`docs/tree_architecture_design_plan.md` 锁死签名同步。
- **测试/验收**：新增 2 条 D1 回归（结构化 span 与 Display 文本、前置闸错误无 span 但保留位置
  文本），`cargo test --test hir_lower` 7/7 绿。两篇 ADR 已落地、契约缺口清单清零（无 FIXME /
  未落地项 / 未勾选判据）；合并树串行全量 **260 套件 / 2083 passed / 0 failed / 1 ignored**
  （`cargo test --all-targets -j 1 --no-fail-fast`，exit 0），`core_architecture_guard` 6/6，
  fmt / clippy 全绿，`git grep -n 'expand_hir_macros' -- src/` 为 0。
### C2d：结构收口（数据模型迁 common + 四个超大文件拆分 + 守卫 CUTOVER_COMPLETE）

- **语言类型数据模型迁 src/common/types/**：Type / ShapeType / DeviceType / TypeVarId / DimExpr /
  DimOp / EffectRow / TypeHint 的定义唯一落在 src/common/types/{type_def,shape,device,effect,hint}.rs；
  兼容/子类型/显示/canonicalize 等算法保留在 src/typeck/model/。hir / mir / runtime 只依赖
  common::types，不再依赖 typeck；删除 src/mir/{effect,hint}.rs（运行时效应数据迁
  src/runtime/effect_data.rs，ambient 标签随 EffectRow 迁 common）。全仓 80 个文件改写 import
  （26 组 use 拆分 + 160 处全限定路径），不留 re-export 兼容层。
- **依赖禁止边清零**：NominalRegistry 与 Struct/EnumTypeDef 迁 common，TypeckResults 迁
  src/hir/results.rs（hir->typeck 消除）；共享内存边界证明算法迁 src/common/kernel_bounds.rs、
  Presburger 求解器 omega 迁 src/common/omega.rs（runtime->typeck 消除）。
- **四个超大文件按职责拆分（纯移动、行为不变）**：src/hir/lower.rs -> hir/lower/{mod,stmt,expr,type_ref}.rs；
  src/mir/control/ir.rs -> ir/{mod,inst,program}.rs；src/mir/control/codec.rs -> codec/{mod,encode,decode}.rs；
  src/typeck/hir_hm/mod.rs -> hir_hm/{mod,api,env,prescan,signature,stmt,expr/{mod,control,call,builtin},
  pattern,method_dispatch,diagnostics,effect_row,type_util,tests}.rs。核心四组每文件有效行 <= 2000。
- **形状代数归属**：核实 runtime/compute_dag 的 matmul_shape_dag 与 typeck/tensor_rules 的
  DimExpr 代数不同源（usize 值层 vs 符号类型层，依赖方向相反），在契约 §5.3 记录证据并把
  runtime/value 排除出 shape-algebra 守卫 scope；未让 runtime 依赖 typeck。
- **守卫严格模式**：tests/core_architecture_guard.rs 的 CUTOVER_COMPLETE = true、ALLOW 清空
  （13 -> 0）、RUNTIME_BASELINE 按 57 文件实测重 pin；依赖矩阵、数据模型唯一处、旧栈符号/路径、
  文件预算全部严格断言。
- **文档**：docs/core-kernel-contract.md / docs/architecture-diagram.md /
  docs/tree_architecture_design_plan.md 同步收口（数据模型位置、拆分后文件、删除清单已落地、
  cutover 完成判据勾选）。
### C2b：旧栈源码/测试彻底删除 + LSP 切换到缓存前端树（单一 cutover 阶段）

- **旧栈源码删除（23 文件 / 36,431 有效行归档口径）**：删除 `src/parser_v3/`（5 文件）、
  `src/mir/witness.rs`、`src/mir/control/lower.rs`（witness 遍历版；`lower/typed/*` 上移为
  `lower/*` 接管）、`src/typeck/check_mir.rs`、`src/typeck/hm/`（12 文件；公共内核迁
  `src/typeck/solver/`，witness 推断/`infer`/`stage3c`/`builtin` 删除）、`src/typeck/dispatch.rs`
  （数据迁 `src/typeck/methods/registry/`）、`src/lsp/providers/parsed_doc_v3.rs`。
- **求解器内核抽离**：`src/typeck/solver/` 只保留前端中立的 HM 内核（`unify` / `generalize` /
  `env` / `error` / `row` / `omega` / `util`）与 `HMInference` 公共状态；`unify` / `generalize` /
  `dims_equiv` 的定义已不在 `src/typeck/hm/`（`hm` 目录不存在）。内部错误到对外
  `typeck::TypeError` 的转换迁 `solver::error::to_external`。
- **LSP 切换**：`DocumentState` 改为持有 `CachedDocumentTree { cst, hir, snapshot }`；didOpen /
  didChange 原子重建（CST 仍走 `incremental_reparse`，HIR + 分析快照一次构建）。hover /
  completion / definition / references / rename / documentSymbol / semanticTokens / foldingRange
  全部只读缓存树；请求期 parse / HIR / elaborate 计数为 0 由 `src/lsp/server.rs` 单测断言。
- **REPL / eval 边界**：`pipeline::compile_eval_source` 设置 `preserve_globals_at_exit`（增量片段
  的全局槽必须保留）；`CoreRuntime` 新增宿主注入的源码编译器入口，运行时**不再**回退到第二
  条编译路径（缺注入时显式报错）。
- **P6-3B kernel 静态边界验证接入单一管线**：定义点与静态 `launch` / `emit_spirv_words` 的
  block 几何在管线校验段用 `typeck::kernel::bounds` 验证。
- **测试迁移**：全仓 617 处旧栈 API 引用（`ParserV3` / `MirWitness` / `check_program_witnesses` /
  `lower_program`）改为 `mora::test_support::pipeline::*`（生产同一条 `compile_source`）或 HIR
  路径；`tests/spec_code_block_census.rs` 按新管线重写保留；纯旧实现断言（旧 witness 索引编码、
  旧 witness 树结构）删除并在下方遗留项列出。
- **守卫现状**：旧栈符号基线全部改为 0（严格 0）、旧栈路径 7/7 严格不存在、9 个迁移期对照
  门禁测试不存在；`CUTOVER_COMPLETE` 仍为 false、ALLOW 保留 13 条，原因是**两项独立的架构
  迁移**尚未落地（不是旧栈残留）：数据模型 `Type`/`ShapeType`/`DeviceType`/`EffectRow`/`TypeHint`
  未迁 `src/common/`；`hir/lower.rs` / `mir/control/codec.rs` / `mir/control/ir.rs` /
  `typeck/hir_hm/mod.rs` 超过 2000 有效行。
- **遗留（阻塞项，需后续任务）**：`hir_hm` 尚未迁入旧检查器的 Tensor/Omega/kernel 静态检查
  语义（`tensor_rules` 约束入口、reshape 体积、cat/slice 静态形状、kernel launch 类型、闭包
  arity、重复名义类型、部分 builtin 签名），因此全量套件当前仍有失败用例（详见任务报告）。
### 树架构 W0：核心内核契约 + 架构守卫 + 10 范式矩阵（单一 cutover 阶段）

- **契约文档**：新增 `docs/core-kernel-contract.md`（不改变编译行为）：唯一执行管线 7 段与 owner、8 条锁死签名（含 `CompiledProgram.modules` 修订与 `lower_typed` 命名）、依赖方向 DAG、13 行单一事实源所有权表、10 范式矩阵、规模预算、本阶段立即删除清单、验证命令与性能基线、cutover 完成判据。顶部声明 `CURRENT_PHASE = cutover`，不再有多阶段编号。
- **架构守卫**：新增 `tests/core_architecture_guard.rs`（仅 std，零依赖，6 个测试）：依赖矩阵禁止边目标 0（基线 9 处命中 / 8 个 ALLOW 文件）；ALLOW 共 25 条且 phase 全为 `cutover`；旧栈符号基线（过滤注释后）`ParserV3` 60 / `MirWitness` 571 / `check_program_witnesses` 28 / `hir_check` 0（严格 0），切换期只防回涨、由 `CUTOVER_COMPLETE` 切换为严格 0；旧栈路径台账 7 项待删 + `src/typeck/hir_check.rs` 严格不存在；数据模型 5 类型 / 求解器 3 函数 / 形状代数 home 断言；核心四组单文件 ≤2000 有效行（当前 9 个超限文件登记 ALLOW）；runtime/value 只降不增（51+5 文件，67177 行基线）；10 个迁移期门禁测试严格不存在；文档-代码一致性（8 条锁死签名逐字、1 条过渡实现 + 1 条已定稿 `lower_typed` + 6 条 FIXME 清单）。
- **范式矩阵**：新增 `tests/conformance/` 10 个 fixture 与 `tests/conformance_matrix.rs`，按最终六段（CST/HIR/elaborate/lower/VM/LSP）分层断言：CST 无损、HIR 翻译零缺口、elaborate 层类型结论全覆盖（503 个 HIR 表达式、0 缺失），lower/VM/LSP 三段标注未实现并按原因跳过；每枚 fixture 另断言 HIR 构造锚点与源码记号锚点。合计 30 层断言。
- **计划文档校准**：`docs/tree_architecture_design_plan.md` §3.2 锁死签名块补 `CompiledProgram.modules` 修订说明并锁定 `lower_typed`；§4 Stage B 行改为「B5+B6 合并为当前 cutover 阶段（进行中）」，取消多阶段共存安排。
- **门禁基线（本轮实测）**：迁移门禁删除前全量 261 套件 / 2130 passed / 0 failed / 1 ignored；旧栈归档 23 文件 36431 有效行（其中 `hir_check.rs` 2192 已删除）；新前端 52 文件 19438 有效行；`src/typeck/hir_hm/mod.rs` 4817 有效行。

### 架构收口：单一管线切换阶段（旧栈与迁移期门禁立即删除）

- **计划调整（用户指令）**：取消多阶段共存迁移，旧栈（`parser_v3`/`mir::witness`/`check_mir`/`typeck::hm`/`hir_check`/`dispatch`/`parsed_doc_v3`）与迁移期对照门禁必须在本轮切换阶段内全部删除；不再保留任何 `W5` 之后的旧栈残留。
- **已立即删除的迁移期门禁测试**（10 个）：`tests/hir_hm_differential.rs`、`tests/hir_structure_differential.rs`、`tests/b5_coverage_census.rs`、`tests/hir_check.rs`、`tests/parser_v3_coverage.rs`、`tests/nine_layer_full_census.rs`、`tests/differential_false_negative.rs`、`tests/typeck_coverage_boundary.rs`、`tests/compile_differential.rs`、`tests/spec_code_block_census.rs`。替代门禁：`tests/conformance_matrix.rs`（10 范式端到端六段断言）+ `tests/core_architecture_guard.rs`（依赖矩阵/单一事实源/预算/删除清单计数）。
- **旧栈归档**：`target/legacy-archive/`（构建产物区，git 忽略）保存 parser_v3(5 文件 6495 行)、mir/witness.rs(1044)、mir/control/lower.rs(3562)、typeck/check_mir.rs(509)、typeck/hm(12 文件 20369)、typeck/hir_check.rs(2192)、typeck/dispatch.rs(2032)、lsp/providers/parsed_doc_v3.rs(228)，共 23 文件 36,431 行，附 MANIFEST.md（每文件 sha256 前缀与行数）。归档仅作切换期移植参考，源码树不保留。
- **过时文档归档**：新建 `docs/archive/`（含 INDEX.md，分 `design-history/`、`root-reports/`、`unrelated/` 三类），归档 20 个文件——根目录 6 份 `ARCHITECTURE_BUG_DETECTION_REPORT_2026-*` 历史报告、`PROJECT_HEALTH_REPORT.md`、`openinfer_source_analysis.md`、损坏草稿 `overview.md`；`docs/` 的 8 份历史设计/路线图（`fp-impl-roadmap.md`、`learning-plan.md`、`LEARNING_REPORT_MINIMAL_CHANGE_PRINCIPLE.md`、3 份 `lisp-*`、`paradigm-shift-to-functional.md`、`unified_event_io_roadmap.md`）；3 份与 Mora 无关的插件参考材料。重写 `docs/README.md` 为「当前有效文档 + 门禁 + 归档入口」，同步 `AGENTS.md` 与两处代码引用的历史文档路径。- **已立即删除**：`src/typeck/hir_check.rs`（迁移期语法检查器，仅测试引用）及其模块声明与接线单测；`cargo test --lib` 619 passed。
- **切换提交将一次性删除**（等 `lower_typed` 落地后）：`src/parser_v3/`、`src/mir/witness.rs`、`src/mir/control/lower.rs`（witness 遍历版）、`src/typeck/{check_mir.rs,hm/,dispatch.rs}`、`src/lsp/providers/parsed_doc_v3.rs`，以及全部旧栈测试引用。- **替代说明**：`tests/hir_hm_coverage_report.rs` 保留为「新检查器覆盖率」不变量；`tests/hir_keyword_invariant.rs`、`tests/cst_*`、`tests/hir_*`（新栈）保留。`spec_code_block_census` 的文档代码块校验在切换阶段以新管线重写（见契约文档删除清单）。 — Phase P6（P6-1 Perceus/FBIP + P6-2 SciLean 符号自动微分 `TensorComputeDag` + P6-3A `omega`-lite 形状求解器与静态形状算术）


### 树架构 Stage B / B2b-2b-0：补齐 HIR 表达式的 Tuple 与表达式键 Dict

- **真缺口**：`HirExprKind` 只有 `Dict(Vec<(String, HirExpr)>)`（键是字符串占位）且没有元组变体。CST 的字典键是任意表达式（`{key_expr: value}`），元组 `(a, b)` 也是正式语法；按旧形状翻译会产出**假结构**，B3 的侧表拿不到键身份。
- **变更**：`Dict(Vec<(HirExpr, HirExpr)>)`（键与值都是表达式节点，各自带 `NodeId`）、新增 `Tuple(Vec<HirExpr>)`（单位 `()` 仍由 `Literal(Nil)` 表示）。
- **三处结构边同步**：`take_children`（析构）、`children_of_expr`（遍历）、`rebuild_expr`（克隆）对同一变体给出同一子节点顺序（键在前、值在后），顺序一致性由新测试 `clone_preserves_tuple_and_dict_child_order` 守卫——它用互不相同的字面量核对克隆后键值序列原样保留。

### 树架构 Stage B / B5-2 前置：`hir_check` 全仓覆盖普查（`tests/b5_coverage_census.rs`）

**结论：B5-2（用 `hir_check` 取代 `check_program_witnesses`）现在做会把 `mora --check` 从「正确」换成「漏检」。**

- `check_hir` 新增 `CoverageCensus`（`HirCheckOutput::coverage()`）：把错误分流为**覆盖率缺口**（「尚未纳入」「无法解析方法」「@ 未实现」）与**真实类型错误**，并给出访问规模。
- **实测（全仓 `std/`+`examples/`+`test_data/`）**：表达式 4,227；覆盖率缺口 **663**；被现有检查器算作「真实类型错误」的 **747**（其中相当部分是缺 builtins/module 环境、未覆盖构造导致的伪错误）；CST→HIR 翻译缺口 **0**。
- **B5-2b（团队并行）**：两个智能体各自独立写域产出 `src/typeck/builtin_methods/`（78 条内置方法规则、19 测试、含与 `dispatch::method_return_type` 的逐条一致性测试）与 `src/typeck/trait_methods/`（13 测试、覆盖 dyn/静态 trait/Concrete 多 trait 顺序解析），主线程负责 `hir_check` 接线（impl 档案 → impl trait 表 → trait 表 → builtin 表 + 父 trait 方法展平 + `impl_traits` 关系表）。
- **三路并行（第二轮）**：`ext-methods` 智能体产出 `src/typeck/ext_methods/`（229 条签名：Result_/Channel/TaskHandle/Context/CheckedPath/ProcessGroup/ComputeDag/KVAllocator/MemoryPool/TraceProfiler + 7 个模块命名空间，24 测试，含与 dispatch 的一致性比对）；`tensor-rules` 智能体产出 `src/typeck/tensor_rules/`（matmul/逐元素/shared 规则，26 单测 + 7 条差分测试证明 `Some ⟹ 原合一路径同结果`），并让 `hm/infer.rs` 调用同一份规则；主线程做内置环境种子（`dispatch::builtin_signatures` + 7 个模块命名空间）与 `hir_check` 接线。
- **并行（第三轮）**：`net-methods` 智能体补齐 `src/typeck/net_methods/`（Tcp*/Tls* 四类接收者，19 测试，含与 dispatch 双向一致性）；`tensor-gaps` 智能体新增 `src/typeck/tensor_rules/assoc.rs`（Tensor 关联函数静态规则，含 5 条差分测试）并接线 Call/Index/Export 三处，消除 86 条 Tensor 桶中的 79+5+2 条。
- **Tensor 规则单一事实源（用户要求）**：删除 `hm/infer.rs` 中与 `tensor_rules` 重复的七个函数（`infer_tensor_binary_op`、`infer_tensor_matmul_op`、`unify_tensor_dtypes`、`unify_tensor_devices`、`broadcast_tensor_shapes`、`unify_contract_dim`、`matmul_shape`，共 -387 行）；规则与诊断文案全部归 `tensor_rules`（新增 `rule.rs`/`dim.rs`，输出 `RuleOutcome` + `RuleConstraint`），`hm/infer.rs` 只保留求解器职责（`apply_rule_constraint`/`apply_rule_outcome`/`equate_tensor_*`，共约 136 行通用约束应用）。静态入口与 HM 约束入口共用同一份规则。删除 7 条「Some ⇒ 旧实现」双路径差分测试，改为约束单测。
- **并行（第五轮）**：`hir-defects` 智能体清零 Tensor 桶 36 条并把根因修在 HIR lowering（泛型参数真实填入 `EnumDef.type_params`、`TypeCtx` 传泛型参数、impl 头按结构解析）；`method-gaps` 智能体补齐标量接收者 `dtype/to_dtype/to`（来源 `hm/infer.rs` 分支），并证明其余 33 条缺口里 0 条是表问题：17 条 Union 语义（已由 hir-defects 修）、9 条 `Int` 是**上游把 Tensor 方法误判成 Int**（`Any+Any→Int` 的算术回落）、`List.sort` 与 `String.json` 是 `dispatch.rs` 缺签名（运行期已实现）、`Tokenizer`/`CausalLM` 是 import 环境缺失。
- **HM 的 HIR 化（迁移开始）**：新增 `src/typeck/hir_hm/`（1,052 行）与 `tests/hir_hm_differential.rs`。构造族 1 覆盖字面量/变量/let/二元算术与比较/直接调用/if 分支统一；**求解算法 100% 复用** `hm` 现有实现（`Constraint`/`solve_spanned`/`Substitution`/`generalize`/`instantiate_*`，7 处调用点），`hir_hm` 只做「HIR 遍历 + 约束选择」，未复制合一器（grep `fn unify`/`struct Substitution` 在 hir_hm 中为 0）。
- **差分门禁方向是单向的**：旧管线判为合法的程序，新推断器不得报错（允许漏报、禁止误报）。实测 20 个文件全部合法、覆盖 240 个表达式、诊断 0、误报 0；并断言覆盖表达式 ≥100 以防「空实现零误报」。
- **债务已偿还（spawn/perform/handle 根治）**：根因不是 HIR 缺节点，而是 CST 把表达式位置的 `spawn` 拆成假变量 + 兄弟语句（零 `ErrorNode` 掩盖了这种静默错位），`perform` 无构造点，`handle` 用了错误的 `end` 形式。修复：`kind.rs` 新增 `SpawnExpr`/`HandleBody`/`HandleHandler`、删除语句专属 `SpawnStmt`；`parser.rs` 表达式 `primary` 支持三构造（`handle` 改为语言实际的 `handle Eff { body } { handler }` 花括号形式）；`lower.rs` 落 `HirExprKind::Spawn/Perform/Handle`（`k_param` 固定 `resume`）；`hir_hm` 删除 `seed_ambient_names`（`src/` 内 grep 0 命中），保留的 `seed_builtin_value_names` 只含 `dispatch`/`MODULE_OBJECTS` 的真实值名。新增 `tests/effects_cst_hir.rs` 6 条结构回归（修复前 6/6 失败）。
- **C3 收尾**：格式化器收编 `HandleBody`/`HandleHandler` 为块类型，花括号体按 `}` 收尾做结构化缩进；`tests/cst_format.rs` 新增 handle 缩进与幂等断言。
- **C2 判据的已知盲区（记录）**：`零 ErrorNode` 只能证明没有 token 落进错误恢复，不能证明 token 落在正确产生式里；`spawn` 表达式错位就是「另一条合法产生式的误配」。结构断言测试才是这类缺陷的守卫。- **数字（第五轮结束）**：覆盖率缺口 330 → **299**；真实类型错误 1,272 → **662**；Tensor 桶 36 → **0**；方法解析 33 → **16**；接收者未定 297 → **283**。错误级全量对照 1602 → 961（净减 641，新增 5 条为同一处类型从 `Concrete{T}` 变为 `Any` 后的重分类）。
- **新增两道结构门禁（把 C2 盲区变成可执行判据）**：
- **hir_hm 构造族 2（容器 + 成员访问）**：`List`/`Dict`/`Tuple` 字面量（元素/键值逐项 `Constraint::Subtype`，合并方向由 `Type::subtype_of` 决定，含 `[1, 2.5] → list<float>` 提升）、`Index`（list→元素、dict→值、string→char、tuple 常量下标取位）、`Field`（程序内非泛型 struct 字段，字段表从 HIR `StructDef` 预扫描）、`Export` 透明遍历；struct 构造让 `Field` 有名义类型来源。键按旧管线口径按字面量记录、不按变量求值（否则 `{key: 1}` 的裸标识符键会误报未绑定）。
- **HIR import 符号预扫描（单一事实源重构）**：把 `imports.rs` 的前端中立部分抽成共享核心——中性 `ModuleDecl` 列表 + `ModuleProducer` trait（`parse`/`import_paths`/`project`）+ 统一核心（路径解析、递归防环、缓存、export 可见性、impl 可见性、效果声明例外、`NominalRegistry` 合并、跨模块同名冲突、sanitize）。现有 witness 路径改为 `witness → ModuleDecl → 核心`；新增 `src/typeck/hir_imports.rs` 走 `parse_hir → ModuleDecl → 同一核心`。`src/typeck` 内路径解析/读取只剩 `imports.rs::load_module_source` 一处（grep 仅 3 命中：2 行实现 + 1 行注释），`hir_hm` 不再自行遍历 import（`Import(` 命中 0）。
- **hir_hm 构造族 3（FnDef 体推断）**：两阶段签名——预扫描除 `ForAll` scheme 外另存**未量化工作箭头**（`FnSignature { params, ret, type_params, callable }`），体推断用工作箭头，结束后 `subst.apply` → `env_free_vars_excluding(自身名字)` → 重新量化回填 scheme（防多态退化成单态）；`return_targets` 栈对 `Return` 施加子类型约束；语句覆盖 Let/Assign/Return/While/Loop/Block/Expr，表达式补 `and`/`or`/一元 `!`；Unknown 与未覆盖构造（match/closure/方法等）一律守卫、不施加注解约束。
- **前端缺口三项补齐**：① `effect Name(Hint,...) : Hint` 语句现在有 CST 节点（`EffectSig`，形参用 `TypeList`、前瞻守卫 `effect Identifier(` 不跨换行）并 lowering 成 `HirStmtKind::EffectSig`，`hir_imports` 既有的投影分支随之真实生效（fixture 验证 import 后 `effect_signatures` 正确）；② `kernel` 形参表与 `macro` 形参不再被丢弃——kernel 头改为结构化 `ParamList`，lowering 按 `parser_v3::parse_kernel_param_type` 同一份映射产出 `Vec<KernelParam>`（不支持类型 fail closed 报翻译错误），macro 形参落 `Vec<String>`；③ `export trait/macro/kernel` 三个 CST 分派补齐（包裹语义与 `export task` 一致），`export_names` 同步扩展。
- **effect row 注解 / kernel shared / IndexAssign 的 HIR lowering 补齐**：Witness 侧早有的三种语法现在在 CST→HIR 全链路可用——`! pure`/`! io, async`/`! {io, ..r}` → `EffectRow`（填进 FnDef/TraitMethod/ImplMethod 的 `effect_annotation`，语义对齐 `parser_v3::parse_effect_row_annotation`：`pure`/`{}` 空行、标签有序去重、`..r` 行变量收尾；非法注解显式翻译失败且不产出半成品）；`shared name: [f32; 256]` → `KernelDef.shared`（dtype 映射与 len 范围校验、与形参/其他 shared 重名报错）；`obj[i] = v` → `HirStmtKind::IndexAssign`（先降左值链再拆 `object`/`index`，非下标目标显式失败）。
- **hir_hm 族 5b（HIR 效果行推断）**：把 `hm/mod.rs` 的 `precompute_fn_effect_rows` / `tree_effect_row` 算法迁移到 HIR——显式栈遍历（不复制 witness 遍历），`Perform` 收集标签、`Handle` 对 body 行 `remove(effect)` 后与 handler 行合并、调用点合并、互递归共同不动点（≤64 轮防御上限，标签只增必收敛）；导入模块已推断行作为初始表以支持跨模块传播。替换 `hir_hm` 两处硬编码 `&EffectRow::Empty`：预扫描 scheme 与体推断回填 scheme 现在都携带真实行；有 `effect_annotation` 时作为声明行并检查体行 ⊆ 注解（`HmTypeError::EffectRowMismatch`，文案与旧管线逐字同）。`hir_imports` 的 `fn_effect_rows` 从恒空改为真实推断行，`EffectSig` 投影确认可用。新增 `tests/hir_hm_effects.rs` 22 条。
- **hir_hm 族 6（覆盖收口到 100%）**：逐构造归因后确认剩余 573 条缺口**全部是父构造跳过子树**造成的子树成员，不是根构造缺失：`Match`（此前 catch-all 直接 Unknown）、`Spawn`（target 未遍历）、`StructDef`（语句未进入遍历，85 条来自 export 结构体字段默认值）、`Defer`、`Select`。补齐后 `infer_expr` 穷尽全部 24 个 `HirExprKind` 变体（无 catch-all）；`infer_stmt` 覆盖 KernelDef/MacroDef/NoGrad/Parallel/Worker/Transaction/Eval/Aggregate/IndexAssign/Select 等。新增宽松遍历基础设施 `with_lenient`（只登记结论、不产生诊断），用于 kernel/macro/handler 体等前端能力未就绪的区域。**覆盖 14,660 → 15,233（100.00%）**，误报 0；`hir_hm_coverage_report` 下限 0.95 → 1.0 并断言未覆盖数=0；新增 `tests/hir_hm_family6.rs` 23 条 + 2 条内部单测。
- **族 6 记录的不可覆盖项（前端/规则缺口，非推理妥协）**：`Try`/`DynTrait`/`TensorSlice`/`Pipe`/`Quasiquote`/表达式 Block 在语料不可达（`lower.rs` 只产出 18 种表达式变体，属禁改域，hir_hm 分支已实现并用合成 HIR 验证）；`when` 守卫与复合模式无 lowering 来源；tensor 切片结果类型需先在 `tensor_rules` 增加切片规则（单一事实源，不复制进 hir_hm）；DynTrait coercion 校验需跨模块 impl 关系表。- **hir_hm 族 4（impl/trait 方法体 + 闭包体 + MethodCall 分派）**：抽出唯一可调用体路径 `infer_callable_body(kind, params, param_types, ret, body)`，FnDef/impl 方法/trait 默认体/闭包共用；impl/trait 方法表键 `(trait?, target_key, method)`，`self` 绑定复用 `resolve_impl_target_type`/`substitute_self_type`，泛型经 `substitute_type_params` 实例化、绝不泄漏 Rigid 进合一器；`MethodCall` 只做「推断接收者 → 查表 → 实参约束」，查表链复用已落地纯函数表（trait_methods → builtin_methods → module_method_type → ext_method_type → net_method_type），**零规则复制**；闭包走同一体路径产出 `Type::Arrow`，高阶调用经 `call_arrow_value` 实例化。方法效果行同步进入分派与 import 投影。新增 `tests/hir_hm_family4.rs` 20 条。
- **覆盖度量**：`hir_hm` 覆盖表达式 9,196 → **14,660**（差分下限同步锁到 14,660）；误报保持 **0**；`cargo test --lib` 635、串行全量 259 套件 / 2,104 passed / 0 failed。新增 `tests/hir_hm_coverage_report.rs` 按构造种类统计：当前 14,660/15,233 ≈ **96.2%**（分母含函数体内全部表达式），剩余集中在 `Try`/`DynTrait`/`TensorSlice`/`Pipe`/`Quasiquote` 等尚未迁移的构造及其子树。- **hir_check 补 `IndexAssign` 与 kernel 声明处理**：下标赋值按 list/dict/Tensor 分别校验下标与元素类型（Tensor 高维按子张量视图语义），字符串报不可写，Any/Unknown 守卫不级联；`KernelDef` 的形参/共享内存作为编译期声明入环境、体内语句照常检查。因为语句分派现已覆盖全部 `HirStmtKind` 变体，删除原先的「语句尚未纳入」兜底分支（unreachable）。
- **数字**：普查 表达式 14,892、缺口 **295**（方法解析 16 + 接收者未定 279）、真实类型错误 **631**、翻译缺口 0、「未覆盖表达式」**0**；`cargo test --lib` 635 passed；`--all-targets -j 2` 2,062 passed。
- **过程记录（供后续避免）**：两个智能体并发跑同一工作树时同时失败（无交付、留下半成品 lowering 与临时诊断测试文件）。之后改为单线程智能体收尾 + 主线程亲自补 `hir_check` 分支，工作树才收敛。并发智能体同时驱动 `cargo` 造成的锁竞争是可能原因，后续避免让两个 agent 同时在同一 target 目录跑全量构建。- **顺带修掉一个未覆盖的取名缺陷**：`trait`/`kernel`/`effect` 在词法层是 `Ident`，旧 `first_ident` 会把关键字当名字（kernel 名取成 `"kernel"`）；新增 `declared_name` 跳过关键字位。
- **`NominalRegistry::merge` 丢 collisions 的既有盲点已修**：`merge` 现在同时携带对方冲突记录，并在 `insert`/`merge` 两处按冲突内容去重（菱形导入不重复上报）。`tests/b3_cross_module_nominal.rs` 新增嵌套用例：b 导出 P、a 自声明 P 又 import b、main 只 import a ——「模块自身声明 vs 嵌套 import 同名类型」现在能报出来。
- **新暴露的 8 条『未覆盖表达式』**：kernel/macro/effect 真实 lowering 后，hir_check 首次看到这些体里的表达式（此前整段不产出），其中 8 条落在未覆盖构造上；属下一步补齐项，不是回归。
- **剩余 effect row（族 5）落点**：CST 已把 `! pure` / `! io, async` / `! {io, ..r}` 解析成 Bang 后的 TypeRef 列表，但 lowering 固定 `effect_annotation: None`——需先在 `kind.rs` 增结构化 `EffectRowSpec` 节点（当前标签/`pure`/`..r` 都是普通 TypeRef，无法区分），再移植 `hm/mod.rs` 的 `precompute_fn_effect_rows` 与 `tree_effect_row`（`Perform` 收集标签、`Handle` 用 `EffectRow::remove`、调用点合并、互递归不动点），最后把 `hir_hm` 两处硬编码 `&EffectRow::Empty` 改为查表。- **族 3 度量**：差分覆盖表达式 328 → **9,196（≈61.7% of 14,893）**，误报仍为 **0**；`COVERED_EXPRESSION_FLOOR` 从 328 上调到 9,196 并记录基线。`cargo test --lib` 626 passed；新增 `tests/hir_hm_family3.rs`（12 个合成样例的「旧判合法 ⇒ 新无错」）。开发期为避免新误报预置 5 类守卫：callee 不可归约、Assign 目标不在词法域、Unknown 体值/返回/初始值不加约束、具名/默认参数不做槽位对齐、未覆盖构造不进入子节点。
- **族 3 的行为变化（预期）**：`function_body_is_not_inferred` → `function_body_is_inferred`；`export_wrapped_fn_body_stays_uninferred` → `export_wrapped_fn_body_is_inferred`（体已推断并登记绑定）。
- **族 4 落点（已设计）**：抽 `infer_callable_body(work_arrow, body, kind)` 复用给 FnDef/impl/trait/闭包；impl 方法需 `self` 绑定到 target 类型 + impl 泛型登记；`MethodCall` 分派直接复用已落地的 `builtin_methods`/`ext_methods`/`net_methods`/`trait_methods` 纯函数表，不复制方法规则；闭包用 fresh 形参/返回 meta 产出 `Type::Arrow`。- **前置阻断项解除**：`hir_hm` 现可在推断前注入 imported env（`infer_program_with_modules`），差分新增「import 合法程序 ⇒ 新推断器无错且用上导入类型」用例。覆盖 328、误报 0 保持不变。
- **本轮暴露的 HIR 信息缺口（下一步债务）**：`EffectSig` 节点未 lowering（HIR 路径 effect 声明恒空）、函数体效果行未推断（HIR `fn_effect_rows` 为空）、`kernel` 形参/macro 形参未 lowering、`export trait/macro/kernel` 在 CST 不可达。这些都不复制 import 规则，只是前端能力缺口，已在报告逐条列证据。- **族 2 度量**：差分覆盖表达式 236 → **328（+39%）**，误报仍为 **0**；门禁下限从 100 上调到 300，文件头记录基线。单测 17 → 32。
- **族 3（FnDef 体推断）的前置阻断项（实测判断）**：函数体一旦遍历，import 的 std 符号以 `Variable` 形态出现会立刻误报未绑定——旧管线靠 `typeck::imports` 注入 env，而它吃的是 `&[MirWitness]`。因此族 3 之前必须先做 **HIR 版 import 符号预扫描**，否则「旧合法 ⇒ 新无错」门禁必红。  1. `tests/hir_structure_differential.rs`：同一源码经 CST→HIR 与 ParserV3→witness 两条独立路径解析后，16 类构造的**计数必须一致**；`spawn` 错位在门禁里是 HIR `Spawn=0` vs witness `Spawn=1`，必然暴露；
  2. `tests/hir_keyword_invariant.rs`：HIR 中不得出现 `HirExprKind::Variable(<上下文关键字>)`；`spawn` 被吃成假变量的直接特征就是它，零 `ErrorNode`、无损往返、差分推断三种判据都发现不了。
  两道门禁在修复后的树上全绿，且不依赖旧检查器实现（只依赖两条解析路径的结构一致性），迁移期继续保留。- **结论（B5-2 的真实边界）**：剩余 662 条中约 510 条（378 未定义函数 + 132 未绑定变量）根因是**跨模块 import 未接线**，283 条缺口是**无 HM 合一**导致接收者 `Any`。两者都不是补表能解决——需要把 `imports.rs` 与 HM 推断器迁到 HIR（216 个 `WitnessKind` 匹配点、约 14.3k 行）。**hir_check 的职责到此为止：它是 elaboration 脚手架，不应继续膨胀；B5-2 的真正主体是前端切换。**- **主线程修掉一个被智能体发现的真实 lowering bug**：`src/hir/lower.rs` 用 `type_refs().first()` 取函数返回类型，而该函数按后代序返回，实际拿到的是**第一个形参**的类型——HIR 函数签名长期错位。改为只取 `:` 之后、`!` 之前的直接 `TypeRef`；同时 `Union` 接收者方法解析允许返回联合类型结果。
- **数字（本轮结束）**：覆盖率缺口 1,314 → **330**；真实类型错误 2,563 → **1,272**；方法表缺口 1,289 → **33**；Tensor 桶 86 → **36**（剩余 36 条经逐条核对全部不是 Tensor 规则问题，而是消息含 Tensor 的上层缺陷）；接收者未定 297。
- **剩余分类**：22 条 Field 接收者为 `Union`、8 条枚举泛型载荷未代换、2 条 Tensor 相容判断过严、1 条 if/Return bottom 类型、3 条 Unknown 参与算术的级联错误，其余为接收者未定（无 HM 合一）与方法表零星缺口。- **数字（B5-2b 前后）**：总缺口 1,314 → **585**；真实方法表缺口 1,289 → **114**；Tensor 缺口 107 → **86**；接收者未定（无 HM 合一的结构性限制）664 → **471**；真实类型错误 2,563 → **2,021**。- **B5-2b 后缺口分类**：总缺口 1,314 → **811**；其中真实方法表缺口 **1,289 → 122**，另外拆出 **方法解析(接收者未定) 664**（接收者类型是 `Any`/`Unknown`——这是「没有 HM 合一」的结构性限制，不是表覆盖问题），Tensor 109。未覆盖语句/声明 **319 → 0**（15 类语句/声明全部纳入检查）；表达式覆盖规模 4,227 → **14,893**（此前不支持的语句会提前终止，覆盖面变宽后暴露更多方法调用）；方法解析 **1,289**、Tensor **107** 成为唯一剩余缺口。→ B5-2 的路径被量化成四个可枚举的收口项，而不是「覆盖率不够」这种模糊判断。
- 也就是说：把检查路径切过去，当前会在合法代码上报出上千条错误。B5-2 必须等覆盖率缺口压到接近零，且「伪类型错误」清零后再切。
- **测试**固化普查口径：断言 CST→HIR 全仓零缺口、访问规模下限，防止覆盖率回退或普查失效。

### 树架构 Stage B / B5-1c：trait/impl 方法解析（按接收者类型建档，写 `method_resolutions`）

- **按 `(接收者类型, 方法名)` 建档**：此前 `impl_methods` 只按方法名平铺，两个类型同名方法会互相覆盖。现在 `impl P` 的方法登记为 `(P, method)`，方法调用先取接收者 `Concrete`/`Trait` 名再查表。
- **impl 方法体进入检查**：`self` 绑定为接收者的 `Concrete { name }`，形参按注解绑定，`current_ret` 按方法返回类型设置；`self.x` 因此能按字段布局取到类型。
- **`method_resolutions` 落表**：成功解析时写入 `TypeckResults`（含接收者类型与方法名），解析失败报「无法解析方法」并 fail closed。
- **验证**：[tests/hir_check.rs](tests/hir_check.rs) 由 8 项扩到 10 项——`impl P` 的 `self.x` 方法体 + `p.get()` 解析、未定义方法报错。

### 树架构 Stage B / B5-1b：HIR 类型检查扩展到 match / 闭包 / struct / enum

- **struct**：预扫描登记字段布局（同时写入 `TypeckResults.struct_defs`）；构造 `P(x = 1)` 检查命名实参的字段存在性与类型；字段访问 `p.x` 按接收者 `Concrete` 名取字段类型。
- **enum**：登记变体与载荷；`E::B(1)` 检查载荷个数与类型；单位变体 `E::A` 作为值使用；带载荷却未调用会报错。
- **match**：检查被匹配值类型，按模式绑定变量（`Variant` 用枚举载荷类型、`Struct` 用字段布局、`Tuple` 用元素类型），逐臂保存/恢复环境，臂体类型不一致报错。
- **闭包**：形参类型进入作用域、体被检查、形参规格写入 `TypeckResults.closure_param_specs`，结果类型 `Closure`。
- **顺带修掉一个 lowering 缺陷（由本批测试发现）**：`E::B` 的 `::B` 在 CST 里是 `PathExpr` **兄弟节点**，旧 lowering 只处理主表达式后的 Call/Field/Index，`::B` 被丢弃，导致 `E::B(1)` 被降成 `E` 再报「未绑定变量」。现在把 `::suffix` 并回变量名。
- **验证**：[tests/hir_check.rs](tests/hir_check.rs) 由 4 项扩到 8 项——结构体字段/构造（含错误载荷类型）、枚举变体（含错误载荷）、match 模式绑定、闭包。

### 树架构 Stage B / B5-1（第一片）：HIR 原生类型检查核心（`src/typeck/hir_check.rs`）

- **在 HIR 上直接推导，边遍历边写结论**：`check_hir(&HirProgram) -> HirCheckOutput` 把每个表达式的类型挂到 `expr.id`（`NodeId`）上，**不存在「事后按 span 回填」**——这正是 `SpanIndex` 实测（18% 位置歧义）否掉的路径。
- **产出 `TypedHirProgram` 的唯一门禁**：`HirCheckOutput::elaborate(program)` 要求「无类型错误」**且**「覆盖全部表达式节点」，缺一即 `Err`。B4-1 的覆盖门禁到这里第一次接上真实生产者。
- **覆盖范围（明确边界）**：字面量、变量、二元/一元运算、`let`/`assign`/`return`/块/`if`/`while`/`for`、直接调用与已登记函数签名、`FnDef`（含参数作用域保存/恢复、函数返回类型登记）。未覆盖的表达式与声明返回 `Unsupported` 错误（fail closed），不猜类型。
- **三个由测试逼出来的修正**：① `and`/`or` 是独立 HIR 变体而非 `BinaryOp`；② 函数返回类型必须登记进 `TypeckResults`，否则第二遍按名调用取不到签名；③ 「有错误却仍产出 typed 程序」必须在门禁层拒绝——`elaborate` 先查错误再查覆盖。
- **验证**：[tests/hir_check.rs](tests/hir_check.rs) 4 项——良构程序闭合 B4 门禁（快照非空）、算术类型不匹配被拒且不产出 typed、未绑定变量与 `if` 条件非 bool 同时被报、函数签名先登记后检查体。

### 树架构 Stage B / B3-4：`SpanIndex` 位置→身份反查（`src/hir/span_index.rs`）与迁移实测

**B3-4 的直接迁移有硬依赖，本轮先把事实钉清楚：**

- 现有侧表的生产者是 `HMInference::infer_program(&[MirWitness])`，消费者是 `lower_program(&[MirWitness])`；密钥是 `Span`（`closure_param_specs` / `closure_rows` / `inferred_spans`）。**witness 没有 `NodeId`**，所以「把生产者改成写 `NodeId` 键」不可能在把 HM 输入换成 HIR 之前完成——那是 B5 的前端切换。
- 于是本轮交付迁移必需的原语并**实测了它的可行性边界**：`SpanIndex` 把 `(line, column)` 映射到 `Vec<NodeId>`，显式保留歧义（同一位置可能既有外层语句又有其首个子表达式）。
- **实测结论（全仓 `std/`+`examples/`+`test_data/`）**：16,239 个位置中 **2,922 个对应多个节点（18%）**。这意味着「先用 span 反查再挂结论」的迁移路径不可行——近五分之一的位置会挂错节点；B5 必须让**检查器在遍历时直接产出 `NodeId`**，而不是事后按 span 回填。
- **测试**：`bookkeeping_matches_recorded_nodes`（歧义计数与真实分布一致、歧义位置不给唯一结论）、`repo_files_index_without_loss`（全仓索引无丢失，并断言歧义占比 < 25%，把实测值固定成回归线）。

### 树架构 Stage B / B4-1：`TypedHirProgram` 构造门禁 + `AnalysisSnapshot`（`src/hir/typed.rs`）

- **门禁是覆盖检查**：`TypedHirProgram::elaborate(program, results)` 遍历全部表达式节点，任何一个缺类型结论就 `Err`，并一次性附带**全部**缺失节点（不是第一个）。字段私有，外部无法把未检查的 `HirProgram` 冒充成 typed——「装不下就报错」在类型层面成立。
- **`AnalysisSnapshot`**：把结论投影成按 `(line, column)` 排序的只读条目，`type_at(line, column)` 精确查找（同位置多个节点返回最内层）。LSP 拿到的是快照，不再持有编译器主流程的引用。
- **遍历复用**：`expression_nodes` 基于 B2a 的 `HirChildRef` 借用遍历器，显式栈无递归，与分析快照共用同一份结构边描述。
- **验证**：[tests/hir_typed.rs](tests/hir_typed.rs) 3 项——全覆盖才构造成功 / 缺一个就报一个 / 空结论报告全部缺失；快照按源码位置查类型且越界返回 `None`；`program()`/`results()` 访问器与表达式计数一致。

### 树架构 Stage B / B3-3：跨模块名义类型冲突升级为类型错误（`src/typeck/imports.rs`）

- **换表**：`ImportedModuleSymbols.struct_defs` / `enum_defs` 由 `HashMap<String, _>` 改为 `NominalRegistry<_>`；`extend`/`extend_ref` 改走 `merge`，同名不再 `HashMap::extend` 静默覆盖。
- **错误通道**：合并完成后在收集入口统一把 `collisions()` 转成 `TypeError::DuplicateNominalType { kind, name, first: None, duplicate: None }`（跨模块场景没有可用 Span，与既有变体的注释一致），经 `check_mir::hm_to_external` 汇入类型错误列表。只在顶层上报一次，避免同一冲突被模块级与顶层重复报告。
- **验证**：[tests/b3_cross_module_nominal.rs](tests/b3_cross_module_nominal.rs) 2 项端到端跑 `mora --check`——两个模块各自导出 `struct P` 必须报错并点名 `P`；不同名结构体仍正常通过。

### 树架构 Stage B / B3-2：`TypeckResults` 结论侧表（`src/typeck/results.rs`，`NodeId` 为键）

- **键换成 `NodeId`**：`expr_types` / `expr_effects` / `closure_param_specs` / `fn_return_types` / `method_resolutions` / `compiled_kernels` / `env_types` / `bindings` 全部以值语义 `NodeId` 为键，替代旧管线 `Span` 键的侧表——同一份结论只能挂在它被检查的那个节点上。
- **只写一次（可检测重写）**：所有 `insert_*` 返回该键的旧值；重复写入在容器层就暴露给调用方，而不是静默覆盖。`TypeckResults` 不产生结论、不读树、不持有 `HirProgram`：生产者是 HM/Trait/Omega 求解器，消费者是 `lower_program` 与 LSP 侧表。
- **名义类型带来源**：`struct_defs` / `enum_defs` 使用 B3-1 的 `NominalRegistry`，跨模块同名写入冲突记录而不是覆盖。
- **`compiled_kernels` 预置**：`NodeId -> Arc<KernelProgram>`，为 B6 的 GPU 单次降级留好落点（当前为空表）。
- **验证**：`cargo test --lib typeck::results` 3 项——`NodeId` 键写入/读取/重写检测、名义类型来源与冲突、`total_entries` 覆盖全部表。

### 树架构 Stage B / B3-1：名义类型登记表（`src/typeck/nominal_registry.rs`，带回溯来源）

- **修的是现成的静默覆盖**：`src/typeck/imports.rs` 跨模块合并用 `HashMap::extend`（[imports.rs:43](src/typeck/imports.rs#L43)、[:58](src/typeck/imports.rs#L58)），同名 `struct`/`enum` 会被**静默覆盖** —— 菱形导入下哪个定义胜出取决于合并顺序，且没有任何信号。
- **`NominalRegistry<T>`**：把「定义」与「来源模块」分开存。同模块重名 → `Err`（重复声明，不写入）；跨模块重名 → 写入 `NominalCollision { name, first_module, duplicate_module }` 并保留先到者，返回 `Ok`。表本身不做策略选择——是报错还是放行由调用方（B4 的 HIR typeck）决定，信息不丢。
- **单元测试 3 项**：同模块重名被拒且先到者保留、跨模块冲突被记录且不覆盖、`merge` 按各自来源登记并汇总冲突。

### 树架构 Stage B / B2b-2b：CST → HIR 全量翻译（`src/hir/lower.rs`，813 行）

- **语句/声明 20 类**：`FnDef` / `Let` / `Assign` / `Return` / `Break` / `Continue` / `TypeAlias` / `StructDef` / `EnumDef` / `TraitDef` / `ImplDef` / `KernelDef` / `MacroDef` / `Import` / `For` / `While` / `If` / 块类（`parallel`/`no_grad`/`defer`/`transaction`/`worker`）/ `Select` / `Export`；表达式 22 类全部落到 `HirExprKind`。
- **表达式三层折叠**：CST 的 `Expr` 子元素是 `[前缀链, (运算符, 嵌套 Expr), ...]`，`CallExpr`/`FieldExpr`/`IndexExpr` 是主表达式的**兄弟**节点。lowering 先滤 trivia（否则索引落在 `Whitespace` 上，`1 + 2 * 3` 只会降到 `1` —— 这是实测抓到的第一个 bug），再折叠后缀链与同层二元：左结合与 `**` 右结合共用同一段代码，因为右结合的右操作数本身就是嵌套 `Expr`。
- **CST/解析器补漏**：`match`/`select` 分支同时接受 `->` 与 `=>`（`std/math/bigint.mora` 用的是 `->`，旧的 `pattern_ref_until(FatArrow)` 会把整条分支体吞进模式）；`export` 是独立节点、被导出声明是它的**下一个兄弟**；声明头部（`ParamList`/`TypeRef`/`GenericArgs`）在语句列表中必须跳过。
- **`select` 分支**：`case binding = chan.recv() => body` 映射为 `HirSelectArm::Recv`（channel 取 `chan`，绑定取 `binding`）。
- **验证**：[tests/hir_lower.rs](tests/hir_lower.rs) 4 项——优先级 `1+2*3`、左结合 `1-2-3`、右结合 `2**3**2`、`f(1).g(2)` 方法调用与 `p.x + p.y` 字段访问、声明/语句混合、以及**全仓 `std/`+`examples/`+`test_data/` 每个 `.mora` 翻译零错误**（200+ 顶层语句）。

### 树架构 Stage B / B2b-2a：CST 字面量解码（`src/hir/literal_syntax.rs`，`tests/hir_literal_syntax.rs`）

- **`parse_literal`**：把 CST 字面量 token 的原文还原为 `Literal`（十进制整数/浮点、`8i8`/`255u8`/`1.5f16`/`2.0bf16` 位宽后缀、字符串与字符转义、`true`/`false`/`nil`）。
- **不重写解码器**：数值后缀、转义、位宽越界校验属于词法层语义，集中调用 `crate::lexer` 的解码器解码单个 token 原文；两份解码必然发散。B5 退役 `parser_v3` 时解码器迁入 `src/syntax/`，本文件是唯一 HIR 侧调用点，迁移只改这一行依赖。
- **位宽越界与旧前端一致**：`999i8` 返回 `None`（`DType::check_int_range`），不在解码层静默截断。
- **验证**：[tests/hir_literal_syntax.rs](tests/hir_literal_syntax.rs) 4 项，其中全仓扫过 `std/`、`examples/`、`test_data/` 的全部字面量 token，零解码失败；另有整数/浮点、位宽后缀与越界、字符串/字符转义、`true`/`false`/`nil` 的精确断言。

### 树架构 Stage B / B2b-1：CST 类型语法解析器（`src/hir/type_syntax.rs`，`tests/hir_type_syntax.rs`）

- **`parse_type_ref`**：把 CST 的 `TypeRef` 子树解析为 `Type`，规则逐条对齐 `parser_v3/syntax.rs`（B5 将删除旧实现）。覆盖标量与联合、`list`/`dict`/`result`/`channel`/`task_handle`、`Tensor<dtype, shape, device>`（含形状维度表达式 `H*DH`，设备可写 `cpu` / `cuda:n` / `metal:n` / `vulkan:n` / `_`）、`dyn Trait<...>`、`nil`、`self`、常量整数实参、小写 dtype 名、泛型参数刚性化。
- **两个真实坑**：① 嵌套泛型的 `>>` 在词法层是 `Shr` 单 token，解析器按需拆成两个 `>`；② 结构体/impl 头部的前置 const 泛型参数表（`<const IN: int, const OUT: int> Linear<IN, OUT>`）作为 `TypeRef` 的前导，按参数表跳过后再解析被声明类型名。
- **未声明标识符不再中断解析**：已声明类型名 → `Trait`（与旧实现一致），否则 → `Concrete`（保留名字与实参），语法残缺 → `Type::Unknown`；失败路径收敛到 CST 的 `ErrorNode` 与诊断层，类型解析器不制造第二条失败路径。
- **验证**：[tests/hir_type_syntax.rs](tests/hir_type_syntax.rs) 5 项，其中全仓扫过 `std/`、`examples/`、`test_data/` 的 **1,704 个类型注解，零 `Unknown`**；另有标量/联合、泛型变体、Tensor 三元组、泛型参数与已声明类型名的精确 `Type` 断言。

### 树架构 Stage B / B2a：HIR 借用遍历器 + `clone_reidentified`（`src/hir/walk.rs`、`src/hir/clone.rs`）

- **`walk.rs`**：借用形态子节点描述（`HirChildRef`）+ 先序迭代遍历 `walk_expr_preorder`。它与 `node.rs` 的 `take_children` 是**同一份结构边的两个投影**，二者顺序一致性由克隆测试守卫。
- **`clone.rs`**：HIR 唯一复制原语。后序遍历 + 结果栈重建，因此 20,000 层嵌套在 128 KiB 线程栈上完成克隆；每个节点重新分配 `NodeId`，整棵实例化子树统一压入**一个新宏作用域**（父 = 模板作用域），`span.expansion` 统一改写为本次展开帧。
- **身份不可复用**：克隆前后 `NodeId` 集合必须不相交（测试断言），模板树保持原封不动。
- **验证**：[tests/hir_clone.rs](tests/hir_clone.rs) 5 项——全节点重标识且不相交、结构与载荷逐层一致、单实例化作用域且父链正确、展开帧标记、20k 层克隆不爆栈。

### 树架构 Stage B / B1：Owned HIR 身份与所有权底座（`src/hir/`，`tests/hir_identity.rs`）

- **`src/hir/`**：`id`（私有 `NodeId` + 单调 `NodeIdGen`）、`span`（`HirSpan` = 单一日志位置 + `ExpansionId`，`ExpansionTable::backtrace` 由外向内回溯）、`scope`（`MacroScopeTable` 链式 + `MacroScopeSet` 单句柄）、`node`（`HirExpr` / `HirStmt` 及 `WitnessKind` 对等的 47 类载荷）、`program`（`HirProgram { stmts, expansions, macro_scopes }`）。
- **分配器不属于树**：`HirProgram` 不持有 `NodeIdGen`，无法自行铸造身份；分配器由编译单元显式传入，宏模板因此可被实例化任意次而不触发借用冲突。
- **`!Clone`**：`HirExpr` / `HirStmt` / `HirProgram` 均不实现 `Clone`，隐式复制身份在编译期即被拒绝。
- **O(1) 析构**：`Drop` 用显式工作栈（`Work`）把整棵树摊平释放，20,000 层嵌套在 128 KiB 线程栈上安全。
- **验证**：[tests/hir_identity.rs](tests/hir_identity.rs) 6 项——身份单调唯一、展开链由外向内、卫生作用域链可见性、20k 层析构、程序容器、`HirSpan` 区分源码/展开节点。

### 树架构 Stage C / C4：增量重解析 + LSP 增量同步 + CST 缓存（`src/syntax/reparse.rs`，Stage C 完成）

- **`incremental_reparse`**：脏区间扩张到**语句边界**（而非字节编辑点），只重解析该区间；未受影响的顶层子树直接 `Arc` 复用。返回 `Reparse { root, reused, reparsed }`，并在文本不一致时防御性回退整份解析。
- **LSP `textDocumentSync.change = 2`**：`didChange` 依 `range` 应用编辑（既有 `apply_content_changes`），并以「最小公共前后缀」确定脏区间后增量更新 CST；`didOpen` 建树。
- **CST 缓存**：`DocumentState` 新增 `cst: Option<Arc<GreenNode>>`；整份文档格式化直接走 `format_cst`，复用缓存树，不再重解析。
- **验证**：[tests/cst_incremental.rs](tests/cst_incremental.rs) 4 项——200 条语句单条编辑后与整份解析**结构逐节点相同**且顶层复用率 ≥ 99%、文件首/尾/中间插入、删除语句、真实 `std/testing.mora` 编辑；[tests/cst_lsp_incremental.rs](tests/cst_lsp_incremental.rs) 端到端跑真实 `mora-lsp`：断言 `change: 2`、两次带 range 的增量编辑被正确应用、格式化结果反映编辑后文本。
- **边界说明**：hover / completion / 诊断仍走 `MirWitness` 全量重解析——其「零重算」验收依赖 Stage B 的 `TypedHirProgram` 与 `TypeckResults`，按已定顺序在 Stage B 完成后收口；本次已交付 CST 侧的全部增量能力。

### 树架构 Stage C / C3：CST 语义格式化器取代 token 流实现（`src/syntax/format.rs`，破坏性契约变更）

- **缩进由结构决定**：为每个 token 计算其在 CST 块结构中的嵌套深度，缩进 = 深度 × 2 空格；`end` / `else` 回到块起始层。旧实现只能逐 token 重排、无法修正错误缩进。
- **退役 827 行 token 流格式化器**：`src/lsp/providers/formatting.rs` 缩为薄封装（整份文档 → `format_document`，区间 → `format_range`）；`src/cli/fmt.rs` 与 LSP 共用同一实现，不再有两套排版逻辑。
- **区间格式化改为子树替换**：定位与请求区间相交的根级语句跨度（含行尾注释与空行），只重排该片段的 CST，前后缀字节逐字节不变。不再依赖「输出换行数 == 输入换行数」。
- **契约变更（破坏性）**：格式化不再保行数；连续空行归并为**一个**逻辑空行；跨多条语句的区间请求返回覆盖这些语句的紧凑编辑，而非整份文档。依据 `AGENTS.md` §6 直接迁移，不保留旧行为开关。
- **幂等与无损**：`format(format(x)) == format(x)`；非 trivia token 序列（含注释）格式化前后完全一致；产物可被重新解析。
- **测试同步**：新增 [tests/cst_format.rs](tests/cst_format.rs) 7 项（全仓幂等、token 流不变、结构缩进、`else` 层级、空行归一、注释缩进、区间前后缀不变）；[tests/lsp_formatting_fidelity.rs](tests/lsp_formatting_fidelity.rs) 中 5 项「保行数」断言按 §3.3.2 清单重写为幂等 / 前后缀不变 / 整份 edit 等价，其余 11 项原样保留。
- **示例同步重排**：[examples/](examples) 5 个 showcase 文件按新格式化器整体重排（+162/−162，仅缩进与空格），使 `mora fmt --check` 门禁继续成立。

### 树架构 Stage C / C2：容错解析器（`src/syntax/parser.rs`，`tests/cst_parse.rs`）

- **结构来源与编译器同源**：语句按关键字分派，逐项对齐 `parser_v3/emit.rs` 的 `emit_statement_w`（含 `while` / `export` / `trait` / `impl` / `kernel` / `spawn` / `select` / `assign` / `handle` 等上下文关键字）；表达式用优先级攀升，优先级表逐项对齐 `InfixOp::precedence`（or 1 / and 2 / 比较 5 / `|>` 4 / `|` 6 / `^` 7 / `&` 8 / 移位 9 / 加减 10 / 乘除 11 / `@` 12 / `**` 13 右结合）。
- **结构先于语义**：类型注解与模式解析为保留全部 token 的 `TypeRef` / `PatternRef` 结构子树，语义解释留给 Stage B 的 HIR lowering；解析器只需保证**结构边界正确**且不丢字节。
- **容错永不失败**：无法识别的 token 落入 `ErrorNode` 并强制前进；每个语句循环都有「位置不变即报错前进」守卫，因此残缺输入（未闭合块、缺 `end`、截断表达式）同样产出完整树。
- **覆盖的真实构造**（本轮逐一收敛得到）：块体/行内两种闭包（`fn(x)\n...end` 与 `fn(f, x) f(f(x)) end`）、`match expr with`、`select ... case pat => ...`、`assign x = ...`、`export let` / `export impl`、逗号分隔 effect row（`! io, async`）、泛型 `task f<T>(...)`、嵌套泛型收尾 `list<list<float>>`、结构体字段默认值、`>>` 位移运算符。
- **词法补充**：新增 `Shr`（`>>`）token；泛型参数解析把 `>>` 解释为一次关闭两层，因此 `list<list<float>>` 与 `b >> 4` 可共存。
- **验收**：[tests/cst_parse.rs](tests/cst_parse.rs) 两项——全仓 `std/` / `examples/` / `test_data/` 的每个 `.mora` 解析后**零 `ErrorNode`** 且无损往返；结构断言（`FnDef` / `ParamList` / `ReturnStmt` / `LetStmt` / `CallExpr` 均出现）。

### 树架构 Stage C / C1：无损 Red-Green CST 基座（`src/syntax/`，`tests/cst_lossless.rs`）

- **新增 `src/syntax/`**：`SyntaxKind`（token 种类 + 25 个保留关键字）、`lexer`（字节偏移无损扫描）、`green`（不可变绿树 + 构建器）、`red`（按需红树视图）。
- **无损词法器**：与 parser 使用的 `crate::lexer` 不同——后者以 `Vec<char>` 定位且默认丢弃空白/注释，无法重建源码。新词法器保留全部 trivia 与错误片段，对**任意**输入成立 `tokenize(src)` 拼接 == `src`（无法归类的字节产出至少消费一字符的 `Error` token，扫描必然前进）。
- **绿树可共享**：`GreenNode` 不含父指针，子树可被多处 `Arc` 共享；`GreenNode` 的 `Drop` 与 `write_text` 均为显式栈，50,000 层嵌套在 128 KiB 线程栈上可构造、遍历、析构。
- **红树无引用环**：`SyntaxNode` 持有 `Arc<GreenNode>` + `parent` + 绝对偏移，子视图按需构造、父节点不持有子红节点，因此随最后一个句柄释放即整体回收。
- **验收**：[tests/cst_lossless.rs](tests/cst_lossless.rs) 7 项——全仓 `.mora` 逐文件无损往返、token 连续覆盖、trivia/注释保留、残缺输入往返（未闭合字符串/非法字符/截断块/空文件）、红树偏移与父子链接一致、50k 层栈安全、绿子树共享计数。
- **结构门禁同步**：`pub fn` 普查上界 550 → **570**（`src/syntax/` 新增 15 个 public fn，实测 565；零引用基线未变）。

### P7 / E-1：OS 原生事件底座（epoll / kqueue / WSAPoll）取代 `1ms` 轮询

- **新增 `src/runtime/io_driver/`（零外部依赖）**：进程级 `Poller` 线程 + `IoRegistration`（析构自动注销）。三平台后端：Linux `epoll` + `eventfd`、macOS `kqueue` + `EVFILT_USER`、Windows 公开 `WSAPoll` + loopback UDP 唤醒对。
- **兴趣驱动，无自旋**：只有安装了等待者的 fd 才进入内核等待集；事件交付后立即解除兴趣（epoll `EPOLL_CTL_DEL` / kqueue `EV_ONESHOT` / WSAPoll 逐轮重建数组），因此既不需要 level-triggered 空转，也不需要 edge-trigger 排空约定。
- **`reactor.rs` 8 处 `sleep(1ms)` 全部删除**：`AsyncTcpListener::accept`、`AsyncTcpStream::write_all`/`read`、`MoraTcpStream::read_some`/`write_bytes`（含 `close_notify` 等待路径）改为 `io_driver::wait_ready(...)`。
- **取消与 deadline 语义不变且更精确**：`wait_ready` 用 `race2(cancelled, race2(ready, sleep(remaining)))` 合流。旧实现靠 `1ms` 循环重查 `status()` 才能发现 deadline；现在 deadline 由一次定时唤醒兑现，与轮询周期解耦。
- **验证**：新增 [tests/e1_native_io_driver.rs](tests/e1_native_io_driver.rs) 4 项：结构门禁（`reactor.rs` 中 `from_millis(1)` 出现次数为 0）、内核事件唤醒阻塞读、静默对端下 40ms deadline 精确兑现、取消在 20ms 内唤醒。三平台 `cargo check --lib --target` 全通过。

### 树架构 Stage A：GPU `KernelProgram` 共享内存站点值语义身份与 `MORABC02` v4（破坏性）

- **`SharedSiteId`（`src/common/kernel_ir.rs`）**：`KernelStmt::StoreShared` 与 `KernelExpr::LoadShared` 新增 `site_id` 字段。身份在 lowering 期由 `KernelLowerCtx` 单调分配；因表达式 lowering 走 `&self`（只读遍历），计数器取 `Cell<u32>`，不引入 `unsafe` 与全局静态。
- **`SharedBoundsProofs` 去生命周期（`src/typeck/hm/kernel_bounds.rs`）**：删除 `'a` 参数与 `SharedSiteKey::Store/Load(usize)` 指针键，改为 `HashMap<SharedSiteId, SharedAccessSafety>`。此前以 `std::ptr::from_ref` 取节点地址作键，程序一旦 `clone()` 或经字节码往返，地址全变、查表全部落空并被静默降级为 `NeedsRuntimeGuard`——已证明免守卫的 kernel 性能无声归零。现证明表与 `KernelProgram` 值语义解耦，可独立 `Clone`、可跨程序副本命中；未知或伪造 `SharedSiteId` 在 debug 与 release 下一律 fail-closed。
- **字节码 v4（`src/mir/control/codec.rs`）**：`BYTECODE_VERSION: 3 → 4`，载荷中 `StoreShared`/`LoadShared` 携带 `site_id: u32`。`KernelProgram::decode_bytes` 在尾部校验站点身份唯一，重复即按畸形字节码拒收，避免伪造载荷让两个访问点共享同一份边界证明。
- **不兼容变更**：v3 `.morac` / `mora build` 产物被直接拒收，须重新构建（无兼容解码桥）。
- **验证**：新增 3 项单元测试（`shared_site_ids_survive_clone_and_bytecode_roundtrip`、`unknown_shared_site_id_fails_closed`、`decoder_rejects_duplicate_shared_site_ids`）；`kernel_bounds` 测试集 10/10 通过。

### 语言语义修复（破坏性）：同名名义类型重复声明在类型检查期拒绝（[tests/p6_duplicate_nominal_types.rs](tests/p6_duplicate_nominal_types.rs)）

- **问题**：`struct` / `enum` / `trait` 同名重复声明此前**静默后写覆盖** —— 实测同一文件内两个 `struct P`（字段不同）时 `mora --check` 输出 `No type errors found.`。Mora 的名义类型共用单一符号命名空间（[src/typeck/imports.rs](src/typeck/imports.rs) 按裸名合并、SSA 全局亦按裸名分配），被覆盖后的布局会让 `lower_program` 按错误的结构体字段表分配全局，属于规范 §3.6「装不下就报错，不静默降级」禁止的隐式语义。
- **修复**：`HMInference::precompute_type_defs` 在本次推断内维护名义声明表（`struct`/`enum`/`trait` 共用同一命名空间），任一重复即产出 `TypeError::DuplicateNominalType { kind, name, first, duplicate }`（带首次与重复两处 `Span`），经 `check_mir::hm_to_external` 贯通到 CLI/LSP 诊断。新增 `NominalKind { Struct, Enum, Trait }` 与对应 `Display` 文案。
- **不兼容变更**：此前可编译通过的「同名名义类型重复声明」现在会编译失败。语言无「布局相同即同一类型」规则（名义类型），故不提供放行开关，也不保留旧行为；受影响的代码须重命名其中一个声明。
- **保留行为**：用户显式重声明内置算子 trait（`Add`/`Sub`/`Mul`/`Div`/`Mod`/`Pow`/`MatMul`/`Eq`/`Neg`）仍被允许 —— 内置 trait 预注册不算「本程序内的重复声明」。
- **验证**：新增 6 项测试（同文件 struct / enum / trait 重复、跨种类同名、不同名通过、内置 trait 覆盖通过）。

### P6-3A：零依赖 Presburger 形状求解器（`omega`-lite）与静态形状算术（`tests/p6_omega_solver_and_shapes.rs`）

- **零依赖仿射 / 单项式正规形（`src/typeck/hm/omega.rs`）**：新增 `AffineExpr`（$c_0 + \sum_i c_i v_i$，`i128` 溢出安全）与 `MonomialProduct`（交换单项式乘积，提取仿射因子内容 GCD 并按正维度消去公共因子）。`DimExpr::simplify` / `compatible_with` 统一改走 `omega::canonicalize_dim` / `dims_equiv`，从而静态证明加法交换/结合（`S1 + S2 == S2 + S1`）、逆元消去（`(S + P) - P == S`）、合并同类项（`D + D == 2 * D`）、常数分配（`2 * (A + B) == 2 * A + 2 * B`）与精确整除（`(2 * D + 4) / 2 == D + 2`），广播形状检查同样识别代数等价。
- **可判定整数线性求解器 `OmegaContext`**：Pugh 式整数高斯 + 幺模模数消元处理等式（含 GCD 不可满足判定，如 `2 * X == 3`）、GCD 向上取整收紧与反平行对收缩处理不等式、精确 Fourier-Motzkin 投影 + Real/Dark/Gray Shadow 整数完备检验；所有超步数 / 溢出 / 组合爆炸路径一律 fail-closed 返回 `Unknown`（绝不乐观判 True/False）。`unify_dim_at` 接入线性/单项式合一：唯一元变量求解（`2 * _d0 + 4 == 2 * S + 8 ⇒ _d0 = S + 2`）、整除性矛盾拒绝（`2 * D == 5` 编译期报错）、单项式消去（`H * DH == DH * H`），其余情形保留原结构化兜底。
- **静态 `Tensor::cat` 形状算术**：列表字面量输入逐项推断，仅对拼接轴累加 `D0 + D1 + ...`，其余轴经 HM/`omega` 合一（支持负轴归一化），并静态拒绝非拼接轴不匹配、越界轴、秩不一致与 DType/Device 不一致——`Tensor<f32, [B, S1, D], cpu>` 与 `Tensor<f32, [B, S2, D], cpu>` 沿轴 1 直接得到 `Tensor<f32, [B, S1 + S2, D], cpu>`，无需再绕行 `list<any>`。
- **静态 `reshape` 符号体积守恒**：`impl<const ...>` 作用域跟踪 `active_const_params`，目标形状可含符号维度；`omega::check_reshape_volume` 证明体积守恒（`[B, S, H * DH] ↔ [B, S, H, DH]`、`[B, 2 * S, D] ↔ [B, S, 2 * D]`），可证不等直接报错（`[B, S, H * DH] → [B, S, H, DH * 2]` 约简为 `1 != 2`）；`Unknown` 时保留签名但不做虚假断言。
- **符号切片 / 下标推导**：`stage3c::infer_tensor_slice` 在 `omega` 证明 `0 <= start < stop <= dim` 时精确推导符号切片长度 `stop - start`（`[B, S1 + S2, D][:, S1:, :] → [B, S2, D]`），静态拒绝可证空切片（`S1:S1`、`(S1 + 1):S1`）与可证越界符号下标（`x[0, S1 + S2, 0]`）；无法证明时保持原有动态路径（运行时边界检查仍为兜底）。
- **结构化维度诊断**：新增 `TypeError::UnsatisfiedDimConstraint { constraint, context, span }`，经 `check_mir::hm_to_external` 贯通到对外诊断（避免把维度矛盾伪装成普通类型不匹配）。
- **范围约束**：P6-3A 严格收敛在 `src/typeck/` 内，**零解析器 / 零字节码 / 零 VM / 零新语法**；`where` 维度守卫、`fin<N>` 有界索引与 GPU `kernel` 共享内存边界证明分别留待 P6-3B/C/D。
- **验证**：新增 [p6_omega_solver_and_shapes.rs](tests/p6_omega_solver_and_shapes.rs)（4 项：符号代数/广播、cat 形状算术与错误守卫、reshape 体积守恒、符号切片/下标）与 `omega.rs` 内 4 项单元测试；全仓 `cargo test --all-targets -j 4 --no-fail-fast` **233 套件 / 1688 passed / 0 failed / 1 ignored**，`cargo fmt --all -- --check` 0 diff、`cargo clippy --all-targets --all-features -- -D warnings` 0 warning；`pub_fn_zero_ref_census` 通过（0 新增零引用 `pub fn`），`Cargo.lock` 仍为 1 包（0 外部依赖）。

### P6-2：SciLean 风格符号伴随 `TensorComputeDag`、前后向联合融合与成本引导重算检查点（`tests/p6_symbolic_dag_autodiff.rs`）

- **多输出 `TensorComputeDag` 架构收口（`src/runtime/compute_dag.rs`）**：
  - 将 `TensorComputeDag` 输出泛化为 `outputs: Vec<usize>`，新增 `dag.output_count()` 与 `dag.run_multi(inputs...) -> list<Tensor>`，保留单输出 `dag.run(inputs...)` 并在多输出图上返回明确错误；同步升级 `DagMemoryPlan` 活跃区间、静态缓冲池着色、`DagPlanCache`、DAG 指纹/DOT 导出与全部 5 套执行后端，确保多输出 VRAM 槽彼此零别名、跨次 `run_multi` 零覆写。
- **全算子符号反向传播与图级联合融合（`src/runtime/compute_dag/autodiff.rs`、`src/runtime/autograd.rs`、`src/value/tensor.rs`）**：
  - 新增 `dag.autodiff(wrt_indices?)` 与一等内建 `trace_value_and_grad_dag(f, params, extra_inputs...)`（贯通 `BuiltinFnId::TraceValueAndGradDag`、`MORABC02` 编解码 tag 53、VM、LSP 及静态 HM `tensor_mutate` 纯度校验，并顺带修复 `infer_method_call` 长期忽略 `Signature::min_arity` 的类型检查缺陷）。
  - 补齐 `Tensor.log_softmax()` 及可追踪连续 `Slice ↔ Pad`、`Cat ↔ Slice`（`TapeOp`/`AutogradTape`/高阶微分/DAG 全链路）与全部 `DagOp` 符号 VJP 规则（含广播轴 `SumAxis`、`Gather ↔ ScatterAdd`、`Softmax`/`LogSoftmax`/`RmsNorm`/`LayerNorm`、`FusedLinearAct` 全 6 种激活解析求导与 `FusedRmsNormLinear`）；对非 `wrt` 输入自动执行死伴随裁剪，融合管线新增 Pass 0 纯子表达式 CSE 消除。
- **分块 FlashAttention-2 符号反向与全 5 后端 `StepPos`/`Sign` 算子融合（`src/runtime/compute_dag/flash_bwd.rs`、`src/runtime/simd_kernels.rs`、`src/runtime/native_jit.rs`、`src/runtime/gpu/{cuda,vulkan,vulkan_spirv,metal}.rs`）**：
  - 前向 `FusedFlashAttention` 保持不解融，按需配对发射 $O(S_q)$ 行级 `FlashAttentionLse` 与分块 `FlashAttentionGrad`（`dQ`/`dK`/`dV`/`dMask`），以 $O(B_r \cdot B_c)$ 局部栈分块重算注意力权重（支持 GQA/MQA、`k_is_transposed` 与广播因果掩码），零 $O(S_q \cdot S_k)$ 矩阵物化，单次执行内按输入元组缓存前向 LSE 与四梯度结果。
  - 在 CPU SIMD、严格 W^X x86-64 AVX2/SSE2 `native_jit`（`f64`/`f32` 无分支比较掩码，经 `native_wx_jit_step_pos_and_sign_avx2_sse2_f64_f32_exact` 含 `±0.0`/`±Inf`/`NaN` 逐位验证）与 CUDA PTX / Vulkan SPIR-V / Metal MSL（opcodes `25`/`26`）全后端落地 `FusedEwStep::StepPos`（ReLU 导数）与 `FusedEwStep::Sign`（Abs 导数），让反向激活导数直接融合进 `FusedElementwise` 命中原生 JIT 与 GPU 融合内核。
- **成本引导激活重算检查点（`src/runtime/compute_dag/checkpoint.rs`）**：
  - 新增 `dag.autodiff_checkpointed(wrt_indices?, vram_budget_bytes)` 与 `dag.checkpoint(vram_budget_bytes)`，基于 `DagCostModel` FLOPs/(bytes·span) 评分贪心挑选廉价长寿命前向中间节点，将其纯依赖闭包克隆至反向首个使用点之前（标记 `no_cse` 防止被融合 Pass 合并回前向），严格降低 `memory_plan()["planned_peak_bytes"]` 并暴露 `rematerialized_nodes` 统计。
- **纯 Mora `std/nn/optim.mora` `CompiledTrainStep`**：
  - 新增 `CompiledTrainStep` / `CompiledStepGrads` / `CompiledAdamWResult` 与 `compiled_train_step_new` / `forward_backward` / `step_adamw`（完整组合 `AdamW`、`clip_grad_norm` 与 `ProcessGroup.all_reduce_async`），端到端编译完整 `CausalLM`（RoPE + RMSNorm + GQA FlashAttention + SwiGLU）前反向联合图并在 6 步训练中与 eager `value_and_grad` + `AdamW` 数值对齐。
- **`tests/pub_fn_zero_ref_census.rs` 复核**：P6-2 净增 5 个已完整接线的公开方法（`autodiff`/`autodiff_checkpointed`/`log_softmax`/`output_count`/`run_multi`，总计 544，零引用保持 22 不变），普查上界收紧抬至 550。

### P6-1：Perceus / FBIP 最后使用所有权、借用推断与原地复用（`tests/p6_perceus_fbip_reuse.rs`）

- 方法分派统一解析借用和独占接收者。零维张量的 `.len()` 返回 0，自定义枚举的同名方法按其 `impl` 执行。成功且独占的模式分支可移动绑定，字符串追加复用左侧容量，异长列表拼接复用独占块。
- SSA 的最后使用标记可跨多个 64 位字。只读参数以**帧槽地址借用**（`FrameLoans` + `SlotAddress`）向下传递：调用点不再克隆 16 字节寄存器里的外层 `Arc<Value>`，被借用的槽由调用者持有；按值读取、闭包/`spawn`/`select` 捕获、续延截取（`snapshot_loans`）与尾调用（`inherit_tail_owners`）时物化为拥有的槽。指令级物化只在唯一分发点 `VmEngine::step_script` 执行，`inst_local_uses` 对未来新增指令**穷举分类**（无兜底分支，新增 `ControlInst` 必须显式表态）。效应处理屏障维护常数时间计数并保护所有权移动。
- `rms_norm` 和 `layer_norm` 共用**同一份与内存布局无关的数值定义**（先平移 origin、再按 magnitude 缩放后累计矩），CPU 主机路径与 CUDA/Vulkan/Metal 行内核按同一约定实现：对称矩阵与其转置视图、超大偏移（`65536.0±0.0039`）与 `[1e20, -1e20]` 溢出输入在 CPU / GPU 上给出一致结果；可复用独占、连续且未挂接任何活跃微分磁带的输入。专项测试同时检查反向梯度、前向方向导数、图追踪、布局/溢出不变性，以及标准库 AdamW 更新与 Transformer 推理。
- **零拷贝原地复用快路径（`src/value/`、`src/runtime/builtins/math.rs`）**：`Value::StructInstance.fields` 升级为 `Arc` 写时复制 `Dict`（克隆 $O(1)$）；`dict.set` / `dict.remove` / `list.push` / `list.set` 在 `Arc::strong_count == 1` 时原地改写底层 `HashMap` / 链表脊；`Tensor` 单元算子（含新增实例方法 `.log()` / `.sin()` / `.cos()` 及 `math.log` / `math.exp` / `math.sin` / `math.cos` / `math.sqrt` / `math.abs` / `math.tanh` 所有权流转路径 `call_math_method_fbip`）与二元算子在 5 项安全判据（唯一持有 / 连续独占 / 未被 autograd 磁带跟踪 / 非共享 KV CoW 页 / dtype·shape·device 一致）全部成立时复用 64B 主机缓冲或 GPU VRAM 缓冲。
- **`<main>` 全局槽所有权转移（本里程碑收口项）**：新增 `ControlProgram::preserve_globals_at_exit` 一等属性 —— 脚本 / AOT / 模块初始化器的全局在 `<main>` 返回后即死亡（可搬移），REPL chunk 与 `eval` 会把全局捕获进宿主环境（须保留）。据此 `let x = …; f(x)` 在 `x` 死亡后把所有权搬出全局槽，调用方由此获得唯一持有并触发原地复用；`std/mcp.mora` 的 `McpServer.tool` / `resource` / `prompt` 构建链据此由 O(n²) 降为 O(n)。
- **槽位活跃性共享分析 + 编译期安全网（`src/mir/control/liveness.rs`）**：优化器与 `verify_program` 共用同一份 `LocalSlot` / `GlobalSlot` 反向活跃性分析，任何会杀死仍存活槽位的所有权转移都在编译期报错，而非在运行期静默丢值。

#### 破坏性语义变更：脚本顶层绑定随 `<main>` 消亡

- `execute_program` 返回的 globals 现在持有 **`<main>` 返回后仍然存在的值**。脚本的顶层绑定在其最后一次读取处被 Perceus 所有权转移搬出全局槽，因此**脚本顶层绑定随 `<main>` 一同消亡** —— 这正是「`let x = …; f(x)` 复用 `x` 的缓冲区」得以成立的前提。
- **需要执行后仍能读到全局值的宿主走保留全局的路径**：REPL chunk 与 `eval` 经 `lower_program_with_dyn_globals` 编译，`ControlProgram::preserve_globals_at_exit` 为真，全部 `<main>` 私有全局留在槽内不变。
- 受影响的仓库内观察通道：`tests/executor_switch.rs::switch_while_break` 改为观察**程序返回值**（fixture 末表达式 `total + 1000i` → 1010），比原先回读全局更强地断言了 break 行为。
#### 随之重新评估的「否定性判据」

- `tests/index_read_matrix.rs::d361_index_assignment_has_no_reachable_syntax`：P6-1 为 `list` 实现了 `set(i, v)` 值语义方法后，原第四个候选写法 `xs.set(0, 9)` **不再**是「索引赋值的候选写法」（它是普通方法调用，不经过 `IndexAssign` 链路）。判据收敛为三种真正表达下标赋值的写法（`xs[0] = 9` / `xs.at(0) = 9` / `m["a"] = 2`）仍然不可达，并新增 `d361_list_set_is_a_value_semantics_method_not_index_assignment` 钉住 `list.set` 的值语义（原列表不变、返回新列表）。
- `tests/tier2_mir_expr_pipeline.rs`：变量的**最后一次**读取现在是所有权转移指令（`MoveGlobal` / `MoveLocal`），「变量引用降低为变量读取指令」的判据相应纳入这两条指令。
- `tests/signature_parity.rs`：新增的 `fbip_stats` / `fbip_reset_stats`（P6-1）与 `Ok` / `Err` / `try_call`（一等 `result<T, E>`）补进逐条对拍清单，签名表不再有未覆盖条目。
- `tests/spec_code_block_census.rs::d110_result_generic_annotation_is_rejected_not_silently_dropped`：`result<…>` 泛型标注现已**受支持且被 typeck 强制**（此前是被明确报错），判据随之改为「受支持 + 被强制」，并保留「不得静默丢弃」这一核心不变式。

#### P6-1 收尾：清除本次变更引入的零调用公开面，并偿还上游欠账

- **零调用 public API 一律不留（AGENTS.md §0）**：本里程碑新增的 `Dict` 类型有 10 个公开方法，其中 **5 个零调用**（`new` / `with_capacity` / `is_unique` / `id` / `as_hashmap`）；`List::is_unique` 同样零调用；另有一个被 P6-1 的 `eval_binary_fbip` 取代后**零调用**的孤儿 `flow::eval_binary_tracked`。三者一并删除 —— `as_hashmap` 与 `Deref<Target = HashMap>` 完全重复；`is_unique` 的唯一性判定已在 `set_owned` / `push_owned` 内部以 `Arc::get_mut` 实现；`eval_binary_tracked` 留下即是重复路径。删除后全仓 `pub fn` 从 538 降到 **535**，零引用集合（22 个）与 P6-1 之前**完全相同** —— P6-1 净增 20 个 public API 名称，**零引用增量为零**。
- **`tests/pub_fn_zero_ref_census.rs`**：按该文件自身契约（超上界 ⇒ 重做「零引用」分类）完成 P6-1 的二次分类 —— 逐个核实调用点（普查按名字计数，同名方法会互相遮蔽，故必须逐点核实）后确认新增 API 全部已接线；上界由 520 提到 **540**，保持「超界即触发重新分类」的紧箍咒而非一路放宽；文件头把 v0.104.6 的历史快照（含已删除的 `interpreter/` 等模块）与当前实测**分开记载**。
- **偿还 `145e15d`（一等 `result<T, E>`）遗留的测试欠账**：`tests/mora_syntax_forms.rs` 的语法形态速查表仍把 `result<number, string>` 标注记作 `Rejected` —— 改为 `Form::Ok`（解析层已支持），并**新增**一条真正不受支持的泛型样本 `map<number, number>`，继续钉住 D110「不受支持的泛型必须报错」这一不变式（速查表 `Rejected` 样本数保持 8 条，`d139_table_is_not_vacuous` 仍有余量）。
- **文档漂移修正**：`docs/mora-spec.md` §8.2 仍写「后缀 `?` 产生式……当前版本尚未启用」，实测 v0.112.0 G2 起 `result` / `option` / nullable 的后缀 `?` 错误传播**已完整接通**（Parser → HM → Control SSA IR → MORABC02 → VM；实测 `Err` 原样上抛、`Ok` 解包后继续），已改为准确描述；`tests/spec_ebnf_surface.rs` 的文件头同步修正（含两处指向已不存在的测试名的引用）。

- **GPU 用例在无硬件环境下正确跳过**：`Tensor::devices()` 只列出**真实硬件**，但被列出的设备仍可能因软件 Vulkan ICD / 驱动半装而**原生管线根本跑不起来**（上游 CI 的失败形态正是「vulkan:0 编译 SPIR-V 管线失败」）。实机 VRAM 复用断言之前先跑一个最小 kernel **探针**：设备未列出、或探针失败（即环境不具备条件）都跳过实机断言并打印原因；探针通过后才断言 —— 探针只判**环境可用性**，FBIP 链路一旦出错仍照常失败，不会把产品缺陷吞掉。`MORA_FORCE_CPU_EMULATION=1` 可在本地复现「无 GPU」形态。

- **结构体字段级所有权转移（`ControlInst::ProjectField { dst, receiver, field }`，取代旧的运行期探测式提取）**：`Value::StructInstance` 收敛为 `fields: Arc` 写时复制 `Dict`、`const_args: Arc<[(String, i64)]>` 与 `def: Arc<StructDefRuntime>`（克隆为 $O(1)$ `Arc::clone`）；`lower.rs` 在编译期携带名义结构体类型表（`struct_fields`、`task` 返回类型、`impl self` 目标、`let`/`assign`/构造器/链式投影推导），把**已证明**的结构体字段读直接降为 `ProjectField`（`MORABC02` opcode 59，无 `siblings` 数组、无运行期表探测）；`coalesce_struct_projection_loads` 合并 `<main>` 私有全局与函数局部槽的块内兄弟投影；运行时 `ProjectField` 经 `Arc::get_mut` 在唯一持有时以 `fields.remove_if_unique` 原地摘出字段，共享或在多发续延屏障下自动 $O(1)$ 克隆。零参 `impl` 方法与投影顺序无关性由 `p6_1_struct_projection_with_zero_arg_impl_method_and_continuation_is_sound` / `p6_1_struct_field_reuse_is_independent_of_projection_order` 钉住。
- **主计划判据逐条对齐**：① 「绝不修改共享的 RadixAttention CoW KV 页」在 Mora 的存储模型里是**结构性成立** —— KV 分配器只持有原始字节页（`AlignedByteBuffer` / `Arc<dyn DeviceVramBuffer>`），`write_kv` 经 `&Tensor` 借用**拷贝**写入，`read_kv` 用 `Tensor::from_raw` 物化新张量，`Tensor` 存储在所有权边界上不可能别名 KV 页。该事实已写进 `can_reuse_tensor_in_place` 的判据说明（原文自称 5 条却只列了 4 条），并落为可执行不变量 `p6_1_fbip_tensor_reuse_never_corrupts_shared_kv_cache_pages`（FBIP 复用链跑完后 KV 页必须逐位不变）。② 输出 `(dtype, shape, device)` 与候选缓冲的匹配在**调用点**落实：`eval_tensor_binary_fbip` 前置拒绝 dtype / device 不一致并比对 `a.shape == out_shape`，一元路径原地改写天然同形同型。③ 新增 `p6_1_std_http_router_builder_chain_reuses_route_spine_in_place` 与 `p6_1_fbip_reuse_keeps_branch_and_closure_aliases_intact`（分支 / 闭包别名零串写，且别名存活时 `dict_inplace_reuses` 必须为 0 —— 证明走的是拷贝路径）。

- **stdlib 绕法写法全部撤销，源码恢复自然形态**：既然原语到位，`std/net/http` 的 `Router.route` / `Router.use_middleware` 与 `std/mcp.mora` 的 `McpServer.tool` / `resource` / `prompt` 都不再需要「把字段提到局部量、并把被改字段放到最后读」的书写约束，全部恢复成 `Router(routes = self.routes.push(entry), middlewares = self.middlewares)` / `McpServer(name=self.name, …, tools=self.tools.set(name, t), …)` 这样的自然写法。实测：Router 64 条路由的构建链 `list_inplace_reuses` = **64**，McpServer 64 个 tool 的链 `dict_inplace_reuses` ≥ **60** —— 与绕法版本持平，但不再依赖源码顺序。
- **新增不变量 `p6_1_struct_field_reuse_is_independent_of_projection_order`**：同一个「被改字段先读 / 后读」的两份等价源码必须给出**完全相同**的原地复用次数（当前均为 64），把「复用行为不得由源码顺序决定」钉成可执行判据。

#### P6-1 收口：一致性重整与验收反例闭合（本轮）

- **单一真值源（借用物化）**：借入参数的按值物化从三处执行器（`exec_inst` / `exec_spawn` / `exec_select`）收敛到唯一指令分发点 `VmEngine::step_script`；`inst_local_uses` 改为对 `ControlInst` **穷举匹配**（61 个变体全部显式分类，删除 `_ => {}` 兜底），未来新增指令若未表态则编译失败。`Select` 的 `parent_locals` 快照与 `spawn`/闭包捕获均在物化之后取。
- **方法借用摘要单一真值源**：`liveness::method_receiver_borrows` / `method_arg_borrows` 同时供 `infer_param_borrows` 与 `verify_program` 使用；用户 `impl` 的 `param_borrows` 优先于内建方法名表，因此 `impl Verdict { task is_ok(self): Verdict }` 返回 `self` 时，包装函数 `return x.is_ok()` 的形参不再被误判为借用（`p6_1_custom_impl_method_borrow_summary_matches_runtime_dispatch`）。
- **借用零外层 `Arc` 克隆可观测**：`RegSlot` 手写 `Clone`，debug 构建对 `Heap(Arc<Value>)` 克隆做线程本地计数，并以 `fbip_stats().get("regslot_heap_clones")` 暴露（release 构建编译为空、恒为 0，避免热路径开销）；`p6_1_borrowed_calls_do_not_clone_the_outer_arc` 断言 9 次借入调用后计数为 0 且 `borrowed_call_elisions >= 9`。
- **`.morac` 格式边界显式化（破坏性变更）**：P6-1 为字节码增加逐函数借用摘要与任意元数 kill mask 后，`BYTECODE_VERSION` 由 `2` 升为 **`3`**；解码器版本不匹配时直接报 `unsupported bytecode version N (expected 3)`，不再把旧布局解码成错误入口。`v2` 产物必须从源码重建（`p6_1_morac_aot_bytecode_preserves_fbip_reuse` + `stale_bytecode_version_is_rejected_before_any_decode`）。
- **主机计算写回原显存**：对后端无原生内核的精度（如 Vulkan `f64`），`reuse_storage` 在保留 `DeviceVramBuffer` 的前提下经主机计算写回同一显存缓冲并计入 `tensor_vram_reuses`；`p6_1_gpu_unary_reuse_holds_for_every_supported_dtype` 在 CUDA/Vulkan × `f32/f64/f16/bf16` 全矩阵断言存储身份不变且复用计数为 1。
- **共享载荷零复制**：新增 `tests/p6_shared_payloads.rs`（3 项）以 100,003 字节载荷的全局分配计数证明内建 `result.is_ok()`、共享枚举 `Packet::Data(_)` 通配匹配与成功绑定分支都不复制载荷；模式解构收敛到 `src/runtime/vm/value_ops/pattern.rs` 的「先整体结构检查、成功后沿同一组投影收集绑定，仅独占字段允许移动」。
- **测试规模**：`tests/p6_perceus_fbip_reuse.rs` 由 19 项扩至 **29 项**，加 `tests/p6_shared_payloads.rs` 3 项，P6-1 专项共 **32 项**；新增 GPU 行归一化布局/溢出不变性与全精度/全设备一元复用回归。

## [0.112.0] — Phase P5 生产级端到端 LLM 栈：GPU `kernel` v2、RadixAttention 前缀缓存与 AVX2+FMA GEMM JIT、分布式 `ProcessGroup` v2、纯 Mora `std/nn/` 全栈与 `mora profile`/`mora bench` 工具链

在不引入任何外部 Cargo 依赖（保持 `Cargo.toml` / `Cargo.lock` 唯一 1 包、**0 生产依赖 / 0 测试依赖**）与严格 Rust stable 通道的前提下，完成 `v0.112.0`（Phase P5）全部五个核心里程碑（P5-1A/1B ~ P5-5），达成从零依赖纯 Mora BPE 分词、Transformer 训练、Safetensors/GGUF 权重序列化到 RadixAttention + OpenAI HTTP/SSE + MCP 服务的端到端生产闭环。

### P5-1A：模块清单 100% 闭环与循环每轮独立闭包变量捕获（`tests/inventory_100_percent_closure.rs`）

- **全仓统一错误类型 `MoraResult<T>`**：消除 `src/**/*.rs` 中剩余 36 处 `Result<..., String>` 签名，统一收口至 `MoraResult<T>`。
- **静态资源配额与统一环境 EffectRow**：为 `memory_pool` / `kv_allocator` / `set_quota` 补充编译期字节配额校验，在 I/O、网络与并发原语发射统一环境 `EffectRow` 标签（`io` / `async`），并修复 `HMInference::merge_rows` 行变量合并对称性。
- **JSON 底座收口与纯 Mora `std/json.mora`**：将 `current_merge_strategies` 从 `CoreRuntime` 迁入 `Environment`，合并 `src/lsp/json.rs` 至 `src/flow/json.rs`，新增内嵌纯 Mora 标准库 `std/json.mora`（支持编译期 `@tag(json=...)` 编解码）。
- **Go-1.22 式循环每轮独立闭包捕获**：新增 `ControlInst::FreshLocalCell(LocalSlot)`（`MORABC02` opcode 51），支持 `while` / `for` 循环体及循环内 `match` 分支模式绑定捕获变量的每轮独立单元分配，并验证 `--opt=2` 与 `.morac` 字节码往返执行。

### P5-1B：生产级 GPU `kernel` v2（共享内存、同步栅栏、2D/3D 网格与低精度/位运算）（`tests/p5_loop_scoping_and_gpu_kernel_v2.rs`）

- **共享内存、工作组栅栏与 2D/3D 发射几何**：`kernel` 块新增工作组局部共享内存 `shared tile: [f32|f64|i32; N]`、`sync_threads()` 栅栏、完整 2D/3D 网格启动 `k.launch([gx, gy, gz], [bx, by, bz], ...)` 及全部 15 个索引内建函数（`global_id_x/y/z`、`local_id_x/y/z`、`group_id_x/y/z`、`local_size_x/y/z`、`num_groups_x/y/z`）。
- **低精度与整型缓冲 + 全语言位运算**：新增 `buf<f16>`、`buf<bf16>`、`buf<u8>`、`buf<i32>` 缓冲类型与全语言 `&`/`|`/`^`/`<<`/`>>` 位运算（不与嵌套泛型 `>>` 冲突），`MORABC02` 与 `mora fmt` 完整支持。
- **四后端实机对等**：CUDA PTX 7.0（`.shared` / `bar.sync 0` / `cvt.f32.f16` / `bf16` 位移）、Vulkan SPIR-V 1.0（`Workgroup` 共享数组 / `OpControlBarrier` / 零扩展无锁 `OpAtomicAnd`+`OpAtomicOr` 亚字写回）、Metal MSL（`threadgroup` / `threadgroup_barrier`）与 CPU 协作式工作组模拟执行器（含分歧栅栏检测）；RTX 5070 实机 `cuda:0` + `vulkan:0` + CPU 验证 5/5 通过。

### P5-2：RadixAttention 内容寻址 KV 前缀缓存、GPU Swap-Out/Swap-In 与 AVX2+FMA `FusedLinearAct` 原生 JIT（`tests/p5_radix_kv_swap_and_jit_v2.rs`）

- **P5-2A RadixAttention 前缀树与自动显存换出/换入（`src/runtime/kv_cache.rs`）**：
  - `KVPageAllocator` 内建内容寻址 `RadixTrie`（`kv.cache_prefix(seq_id, tokens)`、`kv.match_prefix(tokens)`、`kv.attach_prefix(seq_id, tokens)`），统一活跃序列与前缀树引用计数，保留 `write_kv` 写时复制（CoW）隔离与 GPU 物理 VRAM 页常驻。
  - 配额/容量受限时自动按 LRU 淘汰非活跃前缀叶节点，支持 `swap_out(seq_id)`（GPU VRAM → 主机 RAM 卸载并释放物理显存页）与 `swap_in(seq_id)`（透明回传 GPU VRAM），`kv.stats()` 暴露 `prefix_cache_hits`、`prefix_cached_pages`、`prefix_evictions` 与 `swapped_seqs`。
- **P5-2B 严格 W^X x86-64 AVX2+FMA `FusedLinearAct` 微核原生 JIT（`src/runtime/native_jit.rs`）**：
  - 面向 `FusedLinearAct`（GEMM + bias + `relu`/`silu`/`gelu`/`tanh`/`sigmoid`/`none`）实现 `4×8`（`f32`）/ `4×4`（`f64`）及 `1×8`/`1×4` 寄存器分块 `vfmadd231ps`/`vfmadd231pd` 机器码生成器（仅用 Win64 & SysV 易失寄存器 `ymm0..ymm5`），严格执行 `RW → RX` 权限切换。
  - 接入 `CpuDeviceBackend::run_fused_linear_act_into` 并在 `dag.cost_report()` 报告 `native_jit_gemm_dispatches`；经 `MORA_DISABLE_NATIVE_JIT=1` 全形状全激活函数逐元素数值对等校验通过。

### P5-3：分布式 `ProcessGroup` v2（2 阶段带宽最优 Ring AllReduce、P2P、2D `split` 与异步重叠通信）（`tests/p5_distributed_v2.rs`）

- **2 阶段带宽最优 TCP Ring AllReduce（`src/runtime/distributed.rs`）**：实现真正 Scatter-Reduce + AllGather 两阶段环形归约，`stats()` 新增 `wire_bytes_sent` / `wire_bytes_recv`，4-rank 实测严格吻合 $2\frac{W-1}{W}S$ 理论最优通信量。
- **非阻塞 P2P、2D `split` 拓扑切分与异步通信重叠**：新增 `pg.send(tensor, dst)` / `pg.recv(src)`（支持 1F1B 流水线并行，`InProc` 保持 GPU VRAM 常驻，`TcpRing` 采用单字节 `CONN_KIND_RING`/`CONN_KIND_P2P` 帧复用）、`pg.split(color, key?)`（支持正交 `TP × DP` 2D 网格与动态 TCP 子环监听端口交换），以及发射保序的 `pg.all_reduce_async(tensor, op?) -> TaskHandle<Tensor>`（`ProcessGroup::allocate_seq` + `TcpRingState::acquire_io(seq)`，彻底消除多张量并发流水线归约竞态）。

### P5-4：纯 Mora `std/nn/` 完整 LLM 标准库、PyTree 自动微分、词法模块导入与 `mora profile`/`mora bench` CLI（`tests/p5_std_nn_llm_and_perf_cli.rs`）

- **纯 Mora `std/nn/` 四大标准库（内嵌于 `resolve_std_module`）**：
  - `std/nn/layers.mora`：编译期 Const Generic `Linear<const IN: int, const OUT: int>`、`Embedding`、`RMSNorm`、可微 `apply_rope`、`SwiGLU`、`GroupedQueryAttention`（可微 `forward` + `KVPageAllocator` RadixAttention `forward_cached`）、`TransformerBlock` 与完整 Llama/Qwen 架构 `CausalLM`（支持 `.safetensors`/`.gguf` 存取及 KV 缓存贪婪生成）。
  - `std/nn/optim.mora`：`cross_entropy_loss`、`cosine_lr_schedule`、`clip_grad_norm`、基于 `all_reduce_async` 的 `sync_grads_async`、`SGD` 与 `AdamW`。
  - `std/nn/tokenizer.mora`：256 字节无损 BPE `Tokenizer`（`train_bpe`、`encode`、RFC 3629 UTF-8 安全 `decode`、GGUF `tokenizer.ggml.*` 元数据往返）。
  - `std/nn/serving.mora` + `std/net/http.mora`（`open_sse_post`）：基于 `spawn` + `channel` + `KVPageAllocator` RadixAttention 的连续批处理 `ServingEngine`、OpenAI 兼容 HTTP + 实时 SSE 流式 `/v1/chat/completions`（含 `[DONE]`）+ `/v1/models` + `/metrics` + `/health`（挂载 `trace_http_middleware`），以及原生 `std/mcp` 推理工具服务。
- **编译器/VM 底层补强**：
  - 递归 PyTree `grad`/`value_and_grad`（`GradTreeSpec`），在 HM 类型检查与堆帧 VM 中一等支持 `list<Tensor>` 与 `dict<string, Tensor>` 任意层模型参数求导。
  - 真正词法级模块导入作用域（`ModuleGlobalsInner.imports`），保证传递 `import` 在 `impl` 方法、闭包、`parallel` 与 `spawn` 纤程中始终准确解析。
- **性能工程 CLI 工具链（`src/cli/profile.rs`、`src/cli/bench.rs`）**：
  - 新增 `mora profile <file.mora> [--out <trace.json>] [--summary] [--opt=<0|1|2>]`（一键激活 `TraceProfiler`、打印分类耗时摘要表并导出 Chrome Trace JSON）。
  - 新增 `mora bench [paths...] [--filter <pat>] [--iters <N>] [--warmup <W>] [--opt=<0|1|2>]`（自动发现 `*_bench.mora` / `bench_*.mora` 中零参 `task bench_*()` 并输出 `MIN`/`P50`/`P95`/`MEAN`/`OPS/SEC` 延迟分位表）。

### P5-5：旗舰端到端纯 Mora LLM 示例与全仓 CI 同步（`examples/llm_train_and_serve_e2e.mora`）

- 新增零外部副作用端到端旗舰示例 `examples/llm_train_and_serve_e2e.mora`（已纳入 `tests/p3_cli_fmt_test_and_examples.rs` 自动化类型检查、格式化校验与实跑门禁），单文件完整串起 BPE 训练 → Mini `CausalLM` + `AdamW` 训练收敛 → Safetensors & GGUF v3 零误差权重/词表往返 → 实时 OpenAI HTTP/SSE 流式推理 + RadixAttention 缓存命中 + MCP 工具 + `std/trace` 追踪。
- **原生异步 TLS 1.2/1.3 传输层粘包/分片状态机修复（`src/runtime/tls/`、`tests/p3_tls_and_https.rs`）**：
  - 修复 `MoraTlsStream::pump_decrypt` 仅在 `net_in` 非空时调用 `engine.decrypt` 的缺陷（消除 macOS/Linux OpenSSL Memory-BIO 握手尾包 `[ClientFinished | 1-RTT ApplicationData]` 粘包写入 `rbio` 后双端死锁），并将进展判定改为 `plain_buf.len() > prev_plain_len`（消除 `read_line_bytes` 跨记录分片行的空转循环），同时在 `from_handshake` 补充 `SECBUFFER_EXTRA` 连续握手记录推进。
  - 修复 OpenSSL（`openssl.rs`）与 Win32 Schannel（`schannel.rs`）在 `[ApplicationData | close_notify]` 或后握手控制记录粘包时的 `DecryptStatus::PeerClosed` 锁存、非应用记录连续排空及 Schannel `SEC_I_CONTEXT_EXPIRED`/`SEC_I_RENEGOTIATE` 原始控制记录误入明文缓冲问题，补充确定性 sans-IO 与流级回归单测。
- **一等 `result<T, E>` / `try_call` 原语闭环与纯 Mora `std/mcp` 错误隔离及客户端结果路径（`src/runtime/vm/`、`src/typeck/`、`std/mcp.mora`、`std/net/http.mora`）**：
  - 补齐源码级 `result<T, E>` 泛型注解解析、多态构造器 `Ok(v)`/`Err(e)`、`is_ok`/`is_err`/`unwrap`/`unwrap_or`/`unwrap_err`/`ok`/`err` 方法、`match` 模式解构与堆帧 VM `CombinatorFrame::TryCatch`（`try_call(f, args...) -> result<T, string>`，兼容同步抛错、`defer` 与 M:N 异步 `AwaitFuture` 挂起恢复）。
  - `std/mcp.mora`：`tools/call` 隔离用户工具处理器运行期异常与 `Err(...)` 返回并规范输出 `isError: true` 结果包（`resources/read` 与 `prompts/get` 异常隔离为 `-32603`），服务循环永不因业务异常崩溃；客户端 `call_http`/`call_https` 新增可配置 `timeout_ms`（覆盖连接与读写全链路）并返回 `result<dict<string, any>, string>`，完整拦截连接失败、超时、断连、HTTP 非 2xx 与非法 JSON。

## [0.111.0] — Phase P4 全栈深水区里程碑：编译期 Const Generics 与源码级 GPU `kernel`、16B 未装箱 VM 与 M:N 协作式纤程、代价模型与严格 W^X 原生 JIT、分布式集合通信与纳秒级 `std/trace`

在不引入任何外部 Cargo 依赖（保持 `Cargo.toml` / `Cargo.lock` 唯一 1 包、**0 生产依赖 / 0 测试依赖**）与严格 Rust stable 通道的前提下，完成 `v0.111.0`（Phase P4）全部四项核心架构里程碑。

### P4-1：编译期 Const Generics、Trait 运算符重载与源码级 GPU `kernel` 块（`tests/p4_const_generics_ops_and_gpu_kernels.rs`）

- **编译期 Const Generics（`struct` / `enum` / `impl` 全链路闭环）**：
  - 前端 `parser_v3` 与 `MirWitness` 新增 `const NAME: int` / `const NAME: usize` 泛型参数及显式整数实参（如 `struct Linear<const IN: int, const OUT: int>`、`Linear<4, 3>(...)`、`enum FixedBuf<const N: int>`）
  - 统一 HM 求解器新增 `Type::ConstInt(i64)` 并与 `Tensor<DType, [IN, OUT], dev>` 符号维度 `DimExpr::Symbolic` ↔ `DimExpr::Known` 双向统一，编译期直接拦截维度/常量不匹配
  - `ControlProgram` SSA IR（`CallGeneric`/`GetConstGeneric`/`RegisterEnum`）、`MORABC02` 字节码与堆帧 VM 完整保留 `StructInstance` / `EnumVariant` 运行期 `const_args`（支持从张量形状反推）供 `impl` 方法直接读取
- **9 个内置运算符 Trait 堆帧重载**：
  - 预注册 `Add`/`Sub`/`Mul`/`Div`/`Mod`/`Pow`/`MatMul`/`Eq`/`Neg` 9 个运算符 trait，覆盖 `+ - * / % ** @ == != -x` 静态推断与堆帧 VM 零 Rust 递归分派（含 `CombinatorFrame::BoolNot` 与默认结构化 `Eq` 回退，完整保留代数效应与定界续延安全）
- **一等源码级 GPU `kernel` 块（PTX / SPIR-V / Metal MSL / CPU 四后端零拷贝执行）**：
  - 新增 `kernel name(x: buf<f32>, ...) ... end` 上下文语法（`buf[idx] = expr` 严格限定于 `ParserScope::in_kernel_body`，不破坏不可变列表语义）、类型化 SSA `KernelProgram` IR（`src/common/kernel_ir.rs`）、FNV-1a 内容哈希及 `ControlInst::RegisterKernel` `MORABC02` AOT 往返编解码、`mora fmt` 规范排版与 HM/LSP 静态校验
  - 新增纯 Rust 四后端编译器 `src/runtime/gpu/kernel_compiler.rs`：CUDA PTX ISA 7.0（含 `f64` `exp`/`tanh`）+ `CudaDeviceBackend::launch_custom_kernel`、Vulkan SPIR-V 1.0 结构化 CFG 二进制流 + `VulkanDeviceBackend::launch_custom_kernel`、Metal MSL + `MetalDeviceBackend::launch_custom_kernel`（`newLibraryWithSource` + 标量打包），以及安全 CPU 并行执行器；RTX 5070 实机 `cuda:0` 与 `vulkan:0` 链式 3 核零 H2D/D2H 拷贝实测通过
  - 将 `CallAction::PushCombinator.combinator` 装箱为 `Box<CombinatorFrame>`（`CallAction` 尺寸 344B → 136B）

### P4-2：16 字节未装箱 `RegSlot` 寄存器文件与协作式 M:N 栈帧挂起（`tests/p4_unboxed_vm_and_fibers.rs`）

- **16 字节混合未装箱 `RegSlot`（`src/runtime/vm/continuation.rs`）**：
  - `ScriptFrame.regs` 与非共享 `LocalCell` 迁移至 16B `RegSlot`（`Nil | Bool | Int | Float | Boxed(Box<Value>)`，编译期断言 `size_of::<RegSlot>() == 16`），在 `VmEngine` 热路径实现 `Const`/`Copy`/`LoadLocal`/`StoreLocal`/`Unary`/`Binary`（`Int`/`Float`/`Bool`）/`Jump`/`Branch` 零装箱快路径
- **统一 `CapturedFrames` M:N 协作式栈帧挂起（`VmOutcome::Suspended` + `VmYield`）**：
  - 统一 `CapturedFrames = Vec<CallFrame>` 同时服务定界续延（`perform`/`handle`）与 `TaskScheduler` M:N 纤程调度；全部异步操作（`sleep`/`channel`/`select` via `CombinatorFrame::SelectResume`/`join`/`tcp_*`/`tls_*`）改为非阻塞 `CallAction::AwaitFuture(VmFuture)`
  - 引入 3 状态无竞态 `ExecutorTask`（`FIBER_STEP_BUDGET = 2048` 与 `fiber_stats()` 遥测），实测 2 条 OS 线程无死锁复用 120 条并发纤程（CPU 抢占、通道、选择、多客户端 TCP 与取消）及 16 步抢占下的多发代数效应完全等价

### P4-3：Roofline 代价模型优化器与零依赖严格 W^X x86-64 原生 JIT（`tests/p4_cost_model_and_native_jit.rs`）

- **DType 安全代数/布局化简与 `DagCostModel`（`src/runtime/compute_dag.rs`）**：
  - `TensorComputeDag::fuse()` 新增 Pass 0 代数与布局消除（`Transpose(Transpose(x)) -> x`、`Reshape(Reshape(x)) -> Reshape`、`x ** 2.0 -> x * x`、`x ** 1.0 -> x`、`-(-x) -> x`，以及严格受 `DType::is_int()` 保护的整数恒等式 `x + 0`/`x - 0`/`x * 1`/`x / 1`，绝不破坏 IEEE-754 浮点 `NaN`/`±Inf`/`-0.0` 语义）
  - 新增 `DagCostModel`（逐节点与全图 FLOPs、读写字节、算术强度、Roofline 瓶颈分类与融合节省字节），暴露 `dag.cost_report()` 贯穿 `Value`/`typeck`/`vm::builtins`
- **零依赖严格 W^X x86-64 原生机器码 Kernel 发射器（`src/runtime/native_jit.rs`）**：
  - 面向 `FusedElementwise` 算子链（含标量广播）的纯 Rust x86-64 AVX2（256-bit `4×f64`）+ SSE2（`1×f64`）跨 ABI（Windows x64 + System V AMD64）机器码生成器
  - 严格执行 `RW → RX` 权限切换（Windows `VirtualAlloc`/`VirtualProtect`、Unix `mmap`/`mprotect`，永不分配 `RWX`），内置 FNV-1a 内核缓存、`MORA_DISABLE_NATIVE_JIT=1` 开关与非 x86-64 优雅回退；长度 `0..257` 及 IEEE-754 边界值与 `simd_kernels` 逐比特一致

### P4-4：分布式 `ProcessGroup` 集合通信与纳秒级 `TraceProfiler`（`std/trace`，`tests/p4_distributed_and_profiler.rs`）

- **分布式张量集合通信 `ProcessGroup`（`src/runtime/distributed.rs`）**：
  - 新增一等 `Value::ProcessGroup` / `Type::ProcessGroup` 与 `process_group(world_size)`（进程内多 rank 异步协调器，保留 GPU VRAM 常驻、重复 rank 快速报错防死锁并自动回收已完成分代桶）及 `tcp_process_group(rank, world_size, addrs)`（基于 `AsyncIoReactor` TCP Socket 的 `MPGR` 二进制环网、`join2` 全双工传输与 `Send` 安全异步锁）
  - 实现 `all_reduce`（`sum`/`mean`/`max`/`min`）、`all_gather`、`broadcast`、`reduce_scatter`、`barrier`、`ranks`、`stats`，全部通过 `CallAction::AwaitFuture` 协作式调度（`world_size > worker_threads` 零阻塞）
- **计算图与服务统一纳秒剖析器（`src/runtime/profiler.rs` + `std/trace.mora`）**：
  - 新增全局纳秒单调 `TraceProfiler`（`profiler()`）与内嵌纯 Mora 标准库 `std/trace.mora`（含 `trace_start`/`trace_stop`/`trace_span`/`trace_service_span`/`trace_http_middleware`/`trace_summary`/`trace_chrome_json`）
  - 贯通 `ComputeDag.run_profiled()`、GPU `kernel` 派发、`KVPageAllocator` 页分配、`ProcessGroup` 集合通信与实时 `std/net/http` `Router` 中间件 5 大类别，原生导出标准 Chrome Trace Event JSON（`chrome://tracing` / Perfetto）
  - 同步接入 `BuiltinFnId` 标签 45/46/47（`MORABC02`）、HM 签名与 LSP 补全，全仓 5 项守卫套件 20/20 全绿

## [0.110.1] — P3 全栈闭环：GPU VRAM 常驻与原生 f16/bf16 全核、工具链 `mora fmt`/`mora test`、ML 权重标准库与零依赖原生 TLS/HTTPS

在不引入任何外部 Cargo 依赖（保持 `Cargo.toml` / `Cargo.lock` **0 生产依赖 / 0 测试依赖**）的前提下，完成 P3 全部三个子里程碑（P3-A GPU 全栈闭环、P3-B 工具链 CLI 与可运行示例、P3-C ML 权重与原生异步 TLS/HTTPS）。

### GPU 全栈闭环：持久化 VRAM 常驻、原生 `f16`/`bf16` 核与 Vulkan/Metal 全 5 核对等（`tests/p3_gpu_vram_and_kernels.rs`）

- **持久化 `DeviceVramBuffer`、零拷贝 VRAM-to-VRAM 计算图与物理显存 KV 页**：
  - `DeviceBackend` 新增 `DeviceVramBuffer` trait、`VramTelemetry` 与 5 个 `run_*_vram` 零拷贝显存直派钩子；`TensorStorage` 升级为硬件 GPU 持久化显存常驻 + `host_stale` 懒 D2H 同步 + 原位改写（`fill_`/`add_`/`mul_`）自动回传显存；语言与 HM/LSP/内省新增 `Tensor.is_vram_resident() -> bool`，并在 `Tensor::device_info()` 与 `dag.backend_info()` 实时暴露 `vram_residency`/`vram_live_buffers`/`vram_live_bytes`/`vram_h2d_copies`/`vram_d2h_copies`/`vram_hits`/`native_f16_dispatches`/`native_bf16_dispatches`
  - 修复 `compute_dag.rs` Pass 2 融合顺序（逆拓扑自顶向下匹配），使 `(X @ W + b).act()` 与 `RMSNorm + Linear + Act` 单遍融合为单个 `FusedLinearAct`/`FusedRmsNormLinear` 节点；链式 GPU DAG 实测 0 中间 H2D/D2H 拷贝
  - `KVPageAllocator` 为 `cuda:N`/`vulkan:N`/`metal:N` 活跃物理页分配真实 GPU `DeviceVramBuffer` 并在 `free_seq`/`evict_*` 时 RAII 回收，新增 `vram_backed` 与 `vram_bytes_allocated` 统计项
- **CUDA / Vulkan / Metal 原生 `f16`/`bf16` 核与全 5 核零回退**：
  - CUDA PTX ISA 7.0 扩展至 **13 套核**：原生 `f64`/`f32`/`f16`/`bf16` `MatMul` 与 `FusedLinearAct`，外加 `mora_cast_to_f64`/`mora_cast_from_f64` 显存内类型转换核，使全部 5 类融合核在 `f64`/`f32`/`f16`/`bf16` 下均 100% 驻留显存执行
  - 新增纯 Rust SPIR-V 1.0 生成器 `src/runtime/gpu/vulkan_spirv.rs`（零可选扩展），为 Vulkan 后端补齐全部 **6 条管线 / 全 5 类融合核**（含 broadcast 批量 ND `MatMul`、无竞争双元素/线程打包原生 `f16`/`bf16` `FusedLinearAct`、`FusedRmsNormLinear`、`FusedFlashAttention` 与 25 指令 `OpSwitch` 字节码 `FusedElementwise`），彻底消除宿主 `simd_kernels` 回退
  - Metal 后端升级为持久化 `MetalVramBuffer` + 6 套原生 MSL 核（`f32`/`f16`/`bf16` 线性/批量矩阵乘、`RMSNorm`、`FlashAttention`、`FusedElementwise`）

### 工具链 CLI（`mora fmt` / `mora test`）、一等 `assert`/`assert_eq` 与可运行示例（`tests/p3_cli_fmt_test_and_examples.rs`）

- **`mora fmt [paths...] [--check] [--stdout]`（`src/cli/fmt.rs`）**：
  - 与 `mora-lsp`（`src/lsp/providers/formatting.rs`）共享单一规范格式化器 `format_mora_source`，升级为地道紧凑排版（调用/成员/泛型/一元运算/`@tag(...)`/`else`/`trait` 签名与严格幂等性，同时完整保留行数、注释、空行与转义不变式），支持文件/目录递归、`--check`、`--stdout` 与 `-` 标准输入管道
- **`mora test [paths...] [--filter <pat>] [--jobs <N>]`（`src/cli/test_runner.rs`）与一等断言原语**：
  - 递归发现 `*_test.mora` / `test_*.mora`，经单遍编译与统一 HM 静态校验后，通过自研 `TaskScheduler` 并发隔离执行顶层断言与全部零参 `task test_*()`
  - 贯通 IR（`BuiltinFnId::{Assert, AssertEq}`）、`MORABC02` 字节码（标签 43/44）、VM、统一 HM 类型检查（`assert(bool, string?)` 与多态 `assert_eq(T, T, string?)`）及 LSP 补全
- **三大场景可运行 `examples/` 与权重标准库无冲突双导入**：
  - 新增 `examples/ai_compute_dag_and_autograd.mora`、`examples/ml_weights_safetensors_gguf.mora` 与 `examples/cloud_http_https_mcp.mora`
  - `std/nn/safetensors` 与 `std/nn/gguf` 补充无冲突前缀导出（`safetensors_*` / `gguf_*`，保留原短名别名），支持单脚本同时导入两模块完成 Safetensors → GGUF 转换与 Q8_0 量化

### ML 权重标准库与紧凑二进制张量原语（`tests/p3_std_nn_weights.rs`）

- **紧凑二进制 `Tensor` 与沙箱范围 I/O 原语**：
  - `Tensor` 新增 `t.to_bytes()`、`t.to_utf8()`、`Tensor::from_bytes(buf, shape, dtype, device?)`、`Tensor::from_utf8(s)` 与 `Tensor::cat(tensors, axis?)`（直读/直写 64 字节对齐 `AlignedByteBuffer` 小端硬件字节，零中间列表装箱）
  - `file` 内建模块新增 `file.read_binary(path)`、`file.read_binary_range(path, offset, len)`、`file.write_binary(path, buf)`（经 `CheckedPath` 与 `AsyncIoReactor::run_fs` 沙箱化异步执行并支持 `TaskContext` 协作取消）
  - 统一 HM 求解器新增 `Ret::ByteTensor` 与 `Tensor<u8, [?], cpu>` 静态校验，LSP 同步暴露 `Tensor::{from_bytes,from_utf8,cat}` 补全；`List.sort()` 补齐全字符串列表字典序排序，与 HM 签名对齐
- **纯 Mora `std/nn/safetensors`（[std/nn/safetensors.mora](std/nn/safetensors.mora)）**：
  - 完整实现 Hugging Face Safetensors 规范：8B LE 头长度前缀、100MB `HeaderTooLarge` DoS 防护、8B 对齐空格填充、全部 15 种官方 dtype（含 `F8_E4M3`/`F8_E5M2`/`BF16`/`F16`/`BOOL`）、`__metadata__`、以及严格的无重叠连续零空洞 `data_offsets` 安全校验
  - 支持懒加载头检视 `inspect(path)`、按名范围加载单张量至目标设备 `load_tensor(path, name, device?)`、全量 `load` / `save` / `encode` / `decode`
- **纯 Mora `std/nn/gguf`（[std/nn/gguf.mora](std/nn/gguf.mora)）**：
  - 完整实现 GGUF v2/v3 规范：`"GGUF"` 魔数与版本校验、全部 13 种 `gguf_type` 元数据（含递归 `ARRAY`）、自定义 `general.alignment`（默认 32B）、GGML 反转维度与 Mora 行主序自动互转
  - 支持 8 种未量化硬件张量类型（`F32`/`F16`/`BF16`/`F64`/`I8`/`I16`/`I32`/`I64`）、GGML 块量化格式 `Q8_0` & `Q4_0` 反量化及纯 Mora `quantize_q8_0`，以及指数增长前缀范围读 `inspect(path)` 与单张量懒加载 `load_tensor(path, name, device?)`

### 零依赖原生异步 TLS 1.2/1.3、联合流静态类型与 HTTPS / MCP-over-HTTPS（`tests/p3_tls_and_https.rs`）

- **跨平台动态加载共享底座与无锁 sans-IO 原生 TLS 引擎**：
  - 将 `DynLib` 从 `src/runtime/gpu/mod.rs` 抽提至共享 `src/common/dynlib.rs` 复用
  - 新增纯 Rust RFC 7468 PEM / Base64 / ASN.1 PKCS#1 & SEC1 → PKCS#8 解码器（`src/runtime/tls/pem.rs`）
  - 新增零依赖原生 OS TLS 1.2/1.3 引擎（`src/runtime/tls/{mod,schannel,openssl}.rs`）：Windows 动态加载 `secur32.dll` + `crypt32.dll` + `ncrypt.dll`（CNG 具名临时容器 `Drop` 自动 `NCryptDeleteKey` 回收 + 真实 `CertGetCertificateChain` / `CERT_CHAIN_POLICY_SSL` / `hExclusiveRoot` 专属 CA 校验 + ALPN）；Linux/macOS 动态加载 `libssl` + `libcrypto` Memory-BIO（纯内存 PEM 装载、SNI、`X509_VERIFY_PARAM_set1_host`/`ip_asc`、`SSL_VERIFY_PEER` 与 ALPN 协商）
  - 在 `MoraTcpListener` / `MoraTcpStream` 之上构建 `MoraTlsListener` / `MoraTlsStream`，全程不跨 `.await` 持锁，原生支持 `TaskContext` 协作取消与 `.close()` 立即唤醒
- **一等 TLS 类型、联合接收器方法派发与标准库升级**：
  - 语言内核新增 `Type::{TlsListener, TlsStream}`、`Value::{TlsListener, TlsStream}`、`BuiltinFnId::{TlsConnect, TlsListen}`（`MORABC02` 字节码标签 41/42 向后兼容）、`tls_listen` / `tls_connect` 及 `.accept`/`.read`/`.read_line`/`.read_bytes`/`.write`/`.write_bytes`/`.shutdown`/`.close`/`.tls_version`/`.cipher_suite`/`.alpn_protocol`，同步接入 LSP 补全与注册表/签名对拍守卫
  - `typeck::dispatch::method_signature` 与 HM 求解器新增非空 `Type::Union` 接收器公共方法合并推导及封闭传输句柄未知方法静态拦截，使 `tcp_stream | tls_stream` 与 `tcp_listener | tls_listener` 具备完备静态类型安全
  - 新增纯 Mora [std/net/tls.mora](std/net/tls.mora) 并扩展 [std/net/http.mora](std/net/http.mora)（`Router.serve_tls`、`serve_tls`、`https_request`/`https_get`/`https_post`/`https_post_chunked`/`open_https_sse`，Router/Chunked/Keep-Alive/413/SSE 全量复用至 HTTPS）与 [std/mcp.mora](std/mcp.mora)（`serve_https`、`call_https`）

## [0.110.0] — 全波次（Wave 1–4 + P1/P2）架构重铸与 AI-Native 静态类型语言定版

重新校准并完整兑现 Mora 核心定位：**AI-native 静态类型语言，面向大模型底层、计算图与算子、大模型推理/训练与资源动态调控，同时具备 Go 式云原生并发属性并对 HTTP 与 MCP 服务提供语言原语级友好支持**。

### Breaking 变更（Wave 1 移除硬编码耦合特性）

- **移除硬编码上层应用原语与语法**：
  - 移除 `with ... end` 运行时配置块（保留 `with` 仅作为 `match ... with ... end` 分支关键字）
  - 移除 `observe` / `span` / `prompt` / `document` 语句与内建
  - 移除 `TEA` (`model` / `msg` / `update` / `app` 及 `tea.*` 模块) 与 `transducer` 内建模块
  - 移除 `rel` / `solve` 与 `orchestrate` 语句
  - 移除 `ai` / `agent` / `web` / `xform` 内建模块与 `Router` / `McpServer` 硬编码运行时构造
  - 移除 CLI `record` / `replay` / `diff` / `snapshot` / `audit` 录制回放子命令
- **核心数值塔收敛与外部化**：
  - 核心运行时数值类型聚焦精确 `Int` (`i64`) 与 `Float` (`f64`)
  - 任意精度整数 `BigInt`（及 `999n` 核心字面量耦合）移出核心语言运行时，独立拆分至 workspace crate `mora-std-bigint`（对应标准库规划 `std/math/bigint`）
- **保留的核心与内建模块集合**：
  - 保留核心 FP 与元编程原语：`match ... with ... end`、`tail` 尾递归、`merge_with` / `parallel` / `worker` / `transaction`、`Cons`/`car`/`cdr`、`atom`/`deref`/`swap`、`quote`/`quasiquote`/`read`/`eval`/`macroexpand`/`apply`/`into`/`curry`/`compose`/`partial`/`uncurry`
  - 保留 Hindley-Milner 类型推导与代数效果（`effect` / `perform` / `handle`）
  - `value::MODULE_OBJECTS` 收敛为 7 个核心内建模块：`json`、`file`、`exec`、`math`、`stats`、`linalg`、`random`
- **文档与测试套件同步**：
  - 更新 `docs/mora-spec.md` 至 `v0.110.0` 架构边界
  - 同步收敛全工作区单元测试、EBNF/builtin/method/code-block `spec_*` 测试与 9 层管线一致性校验

### Wave 2 核心运行时增强（W2.3 & W2.4）

- **W2.3 迭代化编译执行、`O(1)` 尾调用优化与多段定界续延（`tests/w2_3_continuations_and_tco.rs`）**：
  - Pratt 与一元表达式编译迭代化（`emit_pratt_w` / `emit_unary_w`）以及深层控制流/witness/HM 迭代化处理，消除默认 OS 线程栈上的深递归爆栈
  - VM 尾调用帧复用（`O(1)` 栈空间支持 100,000+ 次尾递归调用）
  - 一等定界续延捕获与多发回溯重放（`handle` / `perform` / 显式多发 `resume` 及静态 HM 类型检查、闭包捕获、`list.map` 等高阶调用穿透）
- **W2.4 领域类型化错误体系、`tokio` 多线程调度器与异步 I/O Reactor（`tests/w2_4_scheduler_and_reactor.rs`）**：
  - 扩展领域枚举 `MoraError`（`Parse`、`Typeck`、`Runtime`、`Task`、`Channel`、`Cancelled`、`Timeout`、`Io`、`Serialization`、`Other`）与 `MoraResult<T>`（含 `kind_name`、`message`、`with_prefix`、`is_cancellation_or_timeout` 及 `std::io::Error` / `tokio::task::JoinError` 转换），全量直迁 `src/runtime/`、`src/interpreter/` 与 `src/cli/mod.rs`
  - 新增基于 `tokio` 多线程运行时的 `TaskScheduler`（`src/runtime/scheduler.rs`）：结构化并发 `TaskGroup`（析构自动 abort 清理、panic 传播为 `MoraError::Task`）、`TaskHandle`、分层取消与截止期传播 `TaskContext`（`child` / `with_timeout` / `cancel` / `status` / `cancelled`）、有界与无界通道（`ChannelSender` / `ChannelReceiver` 背压、关闭、上下文取消）、公平轮询 `select_channels` 与 `select2`、`spawn_mora_task` 及 `run_indexed_batch`
  - 新增 `AsyncIoReactor`、`AsyncTcpListener` 与 `AsyncTcpStream`（`src/runtime/reactor.rs`）：支持可取消 `sleep`、`timeout`、并发连接服务 `serve_connections` 与 `request_response`
  - `CoreRuntime` 与 `VmEngine` 深度集成：VM 循环协作式取消检查（取消/超时传播与 `transaction` 回滚保真），`parallel` worker 批执行迁移至 `TaskScheduler::run_indexed_batch`
- **Wave 2 架构遗留收口（`tests/w2_closure_concurrency_and_lsp.rs`）**：
  - 废除 HAMT `src/value/persistent.rs` 及 `Environment` 上的 `VectorClock`/`Conflict` 耦合，`Environment` 重构为扁平 `HashMap<String, Value>` + `Arc<Environment>` 父链，并从 `CoreRuntime` 拆出进程级共享服务 `EngineShared { scheduler, reactor }`（`src/runtime/core.rs`）
  - 彻底解散 `src/interpreter/` 目录与 `Interpreter` 门面：域函数与纯方法分派收敛至 `src/runtime/builtins/`，交互式 REPL 独立至 `src/cli/repl.rs`，同步迁移全仓 11 个集成测试文件
  - 端到端实现 Go 式并发原语：`Value::{Channel, TaskHandle, Context}`、`MoraChannel`（无缓冲 rendezvous 与有界 FIFO，`select_arms` 全局 ID 保序加锁公平多路选择）、`channel` / `context` / `sleep` 内建、上下文式 `spawn` / `select` (`case` / `timeout` / `default`) 语法及 `ControlInst::{Spawn, Select}`、`Type::{Channel, TaskHandle, Context}`（`Channel<T>` 严格不变、`TaskHandle<T>` 协变）与 HM 类型检查
  - 将 `src/lsp/providers/{hover,completion}.rs` 接入统一 HM 引擎 `typeck::check_mir::infer_program_types`，补齐 `RUNTIME_BUILTIN_NAMES`、`MODULE_OBJECTS` 与完整关键字清单，同步更新 `tests/lsp_hover_annotations.rs` 并保持显式类型标注与未解决回落 `<inferred>` 的诚实语义
  - 暴露一等非阻塞异步 TCP 原语（`MoraTcpListener` / `MoraTcpStream`、`Value::{TcpListener, TcpStream}`、`Type::{TcpListener, TcpStream}`、`tcp_listen(addr)`、`tcp_connect(addr, timeout_ms?, ctx?)` 及 `.accept(ctx?)` / `.read` / `.read_bytes` / `.read_line` / `.write` / `.write_bytes` / `.shutdown` / `.close` / `.local_addr` / `.peer_addr`），支持 `TaskContext` 协作取消与 `channel<tcp_stream>`/`spawn`/`select` 组合（新增 `tests/w2_tcp_networking.rs`）

### Wave 3 Stage 3A 数值字面量精度、运算符完备性与统一 HM 约束求解器

- **Track 3A-1（词法精度、运算符与 `Int` 返回语义统一）**：
  - 无后缀整数字面量（如 `1`、`42`）严格解析为精确 `Value::Int`；带小数点、科学计数法或浮点后缀（`1.0`、`1e5`、`1f32`）解析为 `Value::Float`
  - 支持数字下划线分隔（`1_000_000`、`1_000.5`）与严格位宽后缀白名单校验（`f`/`f16`/`f32`/`f64`/`bf16`/`fp8` 与 `i`/`i4`..`i64`/`u`/`u8`..`u64`），显式拒绝非法后缀（如 `1i7`、`1.5f7`）与超界溢出字面量
  - 完善右结合幂运算 `**`、矩阵乘 `@`（1D 点积 / 2D 矩阵乘 / 矩阵向量乘）、以及一元逻辑非 `!` / `not`
  - `range(...)`、`random.rand_int(...)` 与 `list.shape()` 统一返回精确 `Int` / `List<Int>`，与静态类型签名严格对齐
- **Track 3A-2（统一 `Span` 追踪 HM 约束求解器与类型代数完善）**：
  - 收敛为唯一类型检查入口 `check_program_witnesses`，引入 `TypeVarId::{Meta, Rigid}`、`Type::Error` 毒化哨兵、fail-closed `Type::Unknown`、`Type::BuiltinModule`、协变 `Result_` 与效果行包含（`EffectRow` subsumption）
  - 支持多字符泛型参数（如 `<TT, Tx>`）与刚性参数约束检查、限定 `let` 多态与 ML Value Restriction、预注册全部 `FnDef` / `MacroDef` 支持互递归、强制 `return_targets` 检查并封堵未定义自由函数/内建模块/大写关联调用逃逸；同步打通用户 `type` / `enum` / `struct` 类型标注解析与别名递归展开，清理残余 `123n`/`bidirectional` 陈旧文档与 `.mimosa` 缓存目录（新增 `tests/stage3a_precision_and_hm.rs` 覆盖）

### Wave 3 Stage 3B 一等硬件 `DType`、`Tensor` 底座与 5 项 AI-Native 静态检查（含 Wave 1/2 尾项清理）

- **Track 3B-1（硬件 `DType` 不擦除、真紧凑 64 字节对齐 `TensorStorage` 与算子互通）**：
  - 拆分 `src/common/dtype.rs` 实现精确位级编解码器（IEEE 754 `f16`、`bf16`、OCP `fp8`/`fp8_e4m3`、`fp8_e5m2` 与 4-bit 补码 `i4`，支持 `Bool` 掩码）与一等运行期标量 `Value::Scalar(ScalarValue)`（低位宽标量在 `ControlConst` / `CompiledPattern` / VM 算术与溢出检查中完整保留精度，不再退化为 64-bit 算术）
  - 补齐一等 `BuiltinOp::Neg` / `UnaryOp::Neg`（迭代化 `ChainTask` 支撑深层嵌套零爆栈，原生支持有符号标量与张量取负并静态拦截无符号/布尔取负）
  - 落地 64 字节缓存行对齐的真紧凑位宽存储 `AlignedByteBuffer`（`src/value/tensor.rs`，`i4` 按半字节 2 元素/字节打包、`fp8`/`i8`/`u8`/`bool` 按 1 字节、`f16`/`bf16`/`i16`/`u16` 按 2 字节、`f32` 按 4 字节、`f64` 按 8 字节），提供零拷贝步幅视图（`transpose` / `reshape` / 轴-0 索引 `t[i]`）、构造器（`tensor(...)`、`Tensor::{zeros,ones,full,eye,arange,randn,rand,from_list}`）、`.nbytes()` / `.byte_len()`、广播算术、1D/2D/批量 ND `@` 收缩与激活/归一化算子（`relu`/`gelu`/`silu`/`tanh`/`sigmoid`/`softmax`/`rms_norm`/`layer_norm`）
  - 打通 `linalg.*` / `math.*` / `stats.*` 对 `Value::Tensor` 与 `Value::Scalar` 的原生支持
- **Track 3B-2（统一 HM 求解器中的 5 项 AI-Native 静态检查与 LSP 同步）**：
  - 新增 `DimExpr` / `ShapeType` / `DeviceType` / `Type::Scalar(DType)` / `Type::Tensor { dtype, shape, device }` 与依赖维度多态合一（如 `[M, K] @ [K, N] -> [M, N]`）
  - 完整兑现 5 项编译期静态检查：`DType` 严格精度匹配（禁隐式跨精度混算）、`Shape` 静态广播/收缩/`reshape`/`transpose` 检查、`Device` 静态跨设备禁令、`Resource` 作用域化 + 源张量别名传播 + 跨函数原位修改检查、`Effect`（`tensor_mutate` 与 `random_random` 效果行追踪）
  - 同步更新 `src/lsp/providers/completion.rs` 暴露低位宽类型与 `Tensor::*` 补全，新增 `tests/stage3b_tensor_and_static_checks.rs`（含 13 项集成与 `proptest` 位级属性测试）并同步更新 `tests/stage3a_precision_and_hm.rs`
- **Wave 1/2 尾项清理**：
  - 将 `src/runtime/builtins/exec.rs` 统一切换至 `tokio::process::Command` + `tokio::sync::Semaphore` + `tokio::task::JoinSet`（经 `AsyncIoReactor` 调度，彻底移除手工 `std::thread` 与自制 `Condvar` 信号量）
  - 在 `src/error.rs` 增加 `MoraError::Spanned`、`with_span`、`span`、`from_type_error` / `from_type_errors` 统一带 `Span` 诊断边界
  - 归档过时文档 `docs/nine-layer-ir.md -> docs/_archive/nine-layer-ir.md`，并同步修复 35 个 CLI 集成测试对新版启动横幅（`并发与抽象`）的 stderr 过滤规则

### Wave 3 Stage 3C 名义类型、`trait`/`impl`、命名/默认参数、多维切片与反向自动微分

- **名义 `struct` / `enum` / `@tag` 与类型化模式匹配**：
  - 支持带默认值与 `@tag(key="val")` 元数据的 `struct`、泛型 `enum` 多载荷变体、`Struct::new`/`from_dict`/`schema`/`tags`/`fields`、`Enum::variants()`、`to_dict()` / `json()`（含 `omitempty`、字段重命名、`-` 跳过）以及 `Struct { ... }` / `Enum::Variant(...)` 解构匹配与静态校验。
- **源码级 `trait` / `impl` / `dyn Trait`**：
  - 前端、`ControlProgram` IR（`RegisterTrait`/`RegisterImpl`）与 HM 求解器打通 `trait Name<T>: Parent ... end`（含默认方法与超特征环检测）、`impl Trait for Target` / 固有 `impl Target`（含内建类型扩展）及 `dyn Trait` 强制转换静态实现校验。
- **Python 式默认参数与命名关键字参数**：
  - `task`、闭包、`impl` 方法、结构体构造与 `Tensor::*` 构造器支持 `name=expr` 关键字参数与默认参数惰性求值（`ControlInst::IsMissingArg`），编译期与 HM 求解器同步校验未知关键字、重复参数与缺失必选参数。
- **多维零拷贝 `TensorSlice` 与反向自动微分 `grad` / `value_and_grad` / `no_grad`**：
  - 支持 `t[0..2, :, -1]`、`t[..., None]`、`t[::-1]` 零拷贝步幅切片与静态形状/步长校验。
  - 新增 `src/runtime/autograd.rs`（`AutogradContext` / `AutogradTape` Wengert 反向 VJP 引擎），端到端支持标量与 Tensor 反向微分、`argnums` 与 `no_grad ... end` 上下文隔离，并在 HM 求解器静态禁止对含 `tensor_mutate` 原地变更或非浮点签名函数求导（新增 `tests/stage3c_traits_structs_slices_autograd.rs`）。
- **规范与测试收口**：
  - 同步 `docs/mora-spec.md` §14.2 EBNF 至 Wave 2/3C/4 全量正式文法（含 `struct`/`enum`/`@tag`、`trait`/`impl`、`select`/`spawn`、`no_grad`、`tensor_slice`、默认与命名参数及变体/结构体模式），清零 `tests/spec_ebnf_census.rs` 中 `EXPECTED_UNPARSEABLE` 豁免列表，并清理 `src/mir/hint.rs`、`README.md`、`CHANGELOG.md` 遗留表述。

### Wave 4 AI 原生计算图、显存页调度、纯 Mora HTTP/MCP 标准库与 `mora build` 单二进制

- **原生 `TensorComputeDag`、深度算子融合、SIMD 多线程内核、图缓存/Buffer 复用与高阶 AD（`tests/w4_compute_dag_jvp_fusion.rs`）**：
  - 新增 `src/runtime/compute_dag.rs` 与 `src/runtime/simd_kernels.rs`：
    - `DeviceBackend`（`CpuDeviceBackend` + 多设备模拟后端）搭载运行期自检稳定版硬件 SIMD（`AVX2+FMA` / `NEON` / 4 路展开标量回退）与 `std::thread::scope` 缓存分块（`MC=KC=NC=64`）多线程内核。
    - 4 遍算子融合管线：`FusedFlashAttention`（`Br=32, Bc=32` 分块在线 Softmax FlashAttention-2，零 `O(Sq*Sk)` 注意力分数矩阵分配，吸收 `Transpose`、支持 GQA/MQA 广播与因果掩码）、`FusedRmsNormLinear`（2D/批量 ND `RMSNorm [* gamma] + Linear [+ bias] [+ Act]`，零中间张量堆分配）、`FusedLinearAct` 与 `FusedElementwise` + DCE。
    - 编译期线性扫描活跃度分析 `DagMemoryPlan` 与物理可复用草稿区 `DagWorkspace`，配合挂接于 `EngineShared` 的线程安全结构指纹编译缓存 `DagPlanCache`（暴露 `.compile()` / `.memory_plan()` / `.cache_stats()` / `.cache_key()` / `.backend_info()`）。
  - 在 `src/runtime/autograd.rs` 与 `src/runtime/autograd_higher_order.rs` 升级多磁带 `Tensor.grad_nodes: Vec<TapeNodeId>`、`SumAxis`/`ScatterAdd` 伴随原语与 `backward_tracked`/`forward_jvp_tracked`（`create_graph = true`），端到端支持任意阶导数（`grad(grad(f))`、`grad(grad(grad(f)))`）、三模式精确 Hessian-Vector Product（前向套反向 `jvp(grad(f), x, v)`、反向套前向、反向套反向）及 `trace_dag(grad(f), x).compile()` 反向计算图融合；同步支持 `Tensor.transpose(-2, -1)` 负轴索引静态与运行期校验。
- **动态显存 KV-Cache 资源调度与通用张量 `MemoryPool`（`tests/w4_kv_cache_allocator.rs`）**：
  - 深化 `src/runtime/kv_cache.rs`：在 64 字节对齐紧凑物理页池 `kv_allocator(total_pages, page_tokens, num_heads, head_dim, dtype?, device?, max_bytes?)` 之上补齐硬字节配额（`max_bytes`/`set_quota`/`quota_bytes` 原子超限拒批）、序列优先级与抢占式驱逐（`alloc_seq(id, priority?)`/`set_priority`/`seq_priority`/`evict_preempt(max_victim_priority?)`/`reclaim_for(pages, req_priority)`）、以及上升沿水位线回调（`on_watermark(threshold, cb)`/`clear_watermarks`，带回差复位并通过堆帧 VM `CombinatorFrame::WatermarkCallbacks` 在解锁后无死锁执行）。
  - 新增 `src/runtime/memory_pool.rs` 与一等 `memory_pool(max_bytes, device?)`（`Value::MemoryPool` / `Type::MemoryPool` / LSP 补全）：64 字节缓存行对齐 2 次幂分桶 Slab 缓存池，支持 `alloc`/`zeros`/`full`/`release`（物理 `AlignedByteBuffer` 原地回收零 OS 重分配 + 释放句柄安全脱钩防 UB）/`trim`/`set_quota`/`on_watermark`/`clear_watermarks`/`active_bytes`/`cached_bytes`/`max_bytes`/`utilization`/`stats` 及并发 `spawn` 线程安全。
- **纯 Mora `std/net/http`（含 Router/Chunked/Keep-Alive/SSE）与 `std/mcp` 标准库（`tests/w4_std_http_and_mcp.rs`）**：
  - 升级 `src/typeck/imports.rs` 支持跨模块 `export` `struct`/`enum`/`trait`/`impl`/参数规范与菱形缓存传播，并在 `src/parser_v3/emit.rs` 预扫描导入名义类型。
  - 深化纯 Mora `std/net/http.mora`：新增声明式 `Router`（支持 `:param` 路径参数、`*` 通配、洋葱模型中间件、自动 `404`/`405 Method Not Allowed` + `Allow` 头）、HTTP/1.1 `Transfer-Encoding: chunked` 双向编解码（`chunked_response`/`post_chunked`/`send_chunked_request_on`）、可配置请求体硬字节上限 `max_body_bytes`（零无界分配直接返回 `413 Payload Too Large`）与 `Connection: keep-alive` 长连接单套接字多请求复用（`send_request_on` / `max_keepalive_requests`）。
  - 深化纯 Mora `std/mcp.mora`：补齐完整 `prompts/list` & `prompts/get` 能力与必填参数校验、基于名义 `Struct::schema()` 与 `@tag(json=..., desc=..., optional=...)` 的自动 JSON Schema 生成（`schema_from_struct`/`typed_tool`）及 `tools/call` 运行期参数校验（`-32602`），并新增 Stdio NDJSON 行协议传输（`handle_stdio_line`/`serve_stdio_lines`/`serve_stdio_channels`/`serve_stdio_stream`）。
  - 修复 `src/typeck/hm/infer.rs` 中开放元变量与 `nil` 判等（`x == nil` / `x != nil`）错误坍缩为 `Type::Nil` 的边界问题。
- **`mora build` 零源码 AOT 字节码单二进制交付与 `.morac`（`MORABC02`，`tests/w4_mora_build_single_binary.rs`）**：
  - 新增 `src/mir/control/codec.rs` 确定性 LEB128 变长二进制编解码器（`MORABC02` 魔数 + 版本 2 + 64-bit FNV-1a 校验和 + 深度/边界防篡改检查 + 加载期 `verify_program` 强制验证），完整覆盖 `ControlProgram` SSA IR 全指令/常量/模式/函数/表及 `CompiledPackage { opt_level, entry, modules }`。
  - 直接将 `src/cli/bundle.rs`、`src/runtime/core.rs` 与 `src/runtime/vm/engine.rs` 从旧 `MORABUNDLE01` 源码打包升级至 `MORABC02` 预编译二进制字节码（无双轨兼容层）：`mora build <file.mora> [-o <output>]` 与 `mora build <file.mora> --emit-bc [-o <out.morac>]` 在编译期完成入口及全部传递 `import` 闭包的解析、HM 静态检查与 SSA 优化，最终单二进制（`MORABC02TAIL` 校验尾）与 `.morac` 产物**零源码嵌入**；`mora <app.morac>` / `mora run <app.morac>` 及运行时 `import` 实现零词法/零语法/零 HM 的 `O(1)` 字节码直跑。
- **零依赖原生硬件 GPU `DeviceBackend`（CUDA PTX / Vulkan SPIR-V / Metal MSL）与设备探针（`tests/p2_hardware_gpu_backends.rs`）**：
  - 新增 `src/runtime/gpu/{mod,cuda,vulkan,metal}.rs`（**零新增 Cargo 依赖**，零 `nvcc` / CUDA Toolkit / Vulkan SDK 编译依赖）：跨平台动态库加载器 `DynLib`（Windows `LoadLibraryA`/`GetProcAddress`、Unix `libc::dlopen`/`dlsym`）+ 进程级 `HardwareBackendRegistry`（支持 `MORA_FORCE_CPU_EMULATION=1` 确定性回退至模拟后端）。
  - **NVIDIA CUDA Driver API 后端（`src/runtime/gpu/cuda.rs`）**：动态加载 `nvcuda.dll` / `libcuda.so.1`，通过 `cuModuleLoadDataEx` 驱动 PTX JIT 编译并执行全部 5 套原生 PTX ISA 7.0 (`sm_50`) `f64` 融合计算内核（`mora_matmul_f64` 2D/广播批量 GEMM、`mora_fused_linear_act_f64`、`mora_rms_inv_f64`+`mora_fused_rms_linear_act_f64`、`mora_fused_flash_attention_f64` 在线 Softmax FlashAttention-2、`mora_fused_ew_f64` 单次启动字节码融合广播链），配套 2 次幂分桶 `CudaVramArena` VRAM 复用池（已在 RTX 5070 Laptop GPU `sm_120` 实机通过全部 5 核 `< 2e-15` IEEE-754 双精度一致性验证）。
  - **Vulkan 1.0 Compute 后端（`src/runtime/gpu/vulkan.rs`）**：动态加载 `vulkan-1.dll` / `libvulkan.so.1` / `libMoltenVK.dylib`，内置纯 Rust SPIR-V 1.0 `GLCompute` 二进制着色器生成器（`emit_spirv_fused_linear_f32` 支持 `MatMul` 及全部 6 种融合激活）与完整 `VkDevice`/`VkBuffer`/`VkCommandBuffer`/`vkCmdDispatch` 硬件管线（已在 RTX 5070 实机与 CUDA 经 `spawn` 并发同跑验证）。
  - **Apple Metal 后端（`src/runtime/gpu/metal.rs`）**：在 macOS 动态加载 `Metal.framework` + `libobjc.A.dylib`，支持运行期 MSL 着色器编译与 `MTLComputeCommandEncoder` 硬件派发。
  - 扩充 `Device::Vulkan(u16)`（`"vulkan"` / `"vulkan:N"`，含 HM 静态跨设备隔离与 `Tensor<f32, [2, 3], vulkan:0>` 类型标注），新增 `Tensor::devices()` / `Tensor::device_info(device?)` 完整打通运行期、HM 静态类型检查、LSP 补全及 `ComputeDag.backend_info()` 硬件遥测字段（`driver`/`gpu_name`/`vram_bytes`/`compute_capability`/`multiprocessors`/`hardware_accelerated`/`driver_version`）。
- **全工作区第三方依赖彻底清零与纯 Mora `std/math/bigint` & `std/testing` 标准库（`tests/std_math_bigint_and_testing.rs`）**：
  - 用 Mora 语言自身完整实现 `std/math/bigint.mora`（基于 $10^9$ 规格化小端 limbs 的任意精度有符号整数 `BigInt`：支持加/减/乘、二分长除 `div_rem`/`checked_div`/`checked_rem`、快速幂 `pow`、模幂 `mod_pow`、欧几里得 `gcd`/`lcm`、`2..=36` 任意进制解析与格式化、`to_i64_checked`/`to_f64_lossy` 及固有方法链）与 `std/testing.mora`（基于环境确定性 PRNG 的属性测试生成与校验器 `prop_check`/`prop_check2`），并内嵌至 `resolve_std_module`（移除旧 `num-bigint`/`num-traits` 包装 crate）。
  - 新增 `src/common/sys.rs`（Unix POSIX C ABI 直连 `dlopen`/`dlsym`/`dlclose`/`setpgid`/`killpg`）与 `src/common/sync.rs`（基于 OS Futex 的无毒化恢复 `Mutex`/`RwLock` 与环安全 `<locked>` Debug 格式化），移除 `libc` 与 `parking_lot`。
  - 在 `src/runtime/scheduler.rs`、`src/runtime/reactor.rs` 与 `src/runtime/builtins/exec.rs` 自研零依赖多线程 `Future` 调度器、最小堆后台定时器（`sleep`/`sleep_until`）、`AsyncNotify`、非阻塞 `std::net` 异步 TCP 监听器/流与 `AsyncSemaphore` 子进程并发池，彻底移除 `tokio` 与 `proptest`，达成 **`Cargo.toml` 生产与测试外部依赖双清零（0 第三方 crate）**。

> **2026-11-21 同版本号重新发布**：本版本初次发布后并入了「注释校准」与
> 「`mora install` HTTP 状态校验 + `vendor/` 残留自动清扫」两项修复，
> 以**同一版本号**重新发布 —— 文末「发布后修复」四小节记录了这次重发的内容。

### 发布后修复 · `mora install` 校验 HTTP 状态（行为变更）

- **缺陷**：`curl -L -o dest url` 默认**不因 HTTP 错误失败** —— 404 / 502 的响应体（错误页）被原样写进目标文件，curl 退出码仍是 **0** ⇒ CLI 打印 `Installed`、写入 `mora.lock`：**404/502 被当成安装成功**，错误页以「已安装的包」形态留在 `vendor/`。本机实测：`curl -L -o` 对 404 返回 exit 0 且落盘 26 字节错误页；`-f` 则返回 exit 22 且不落盘。
- **修复**：新增 `src/cli/install.rs`（从 `main.rs` 抽出 `install_package` / `command_exists` / `update_lock`），确立四条契约 —— **只认 2xx**、**原子落地**（先写 `<dest>.part`，校验通过后 `rename`）、**失败即清理**（暂存文件必删，错误页不可能落盘）、**失败退出码非 0**（此前失败也返回 0）。
  - curl 路径改为 `curl -L -sS -f -o <dest> -w "%{http_code}"`：`-f` 禁止错误响应体落盘，`-w` 输出真实状态码，由 `status_is_success`（2xx）判定；
  - wget 路径以退出码判失败，并从 stderr 的 `ERROR 404: Not Found.` 解析状态码后报出；
  - 包名解析同步修正：`http://h/pkg.mora?token=abc` 现在得到 `pkg`（此前会落盘成 `vendor/pkg.mora?token=abc.mora`）；
  - `mora.lock` 仅在安装成功后写入。
- **判据**：新增 `tests/install_http_status.rs`（本地 HTTP 服务 + 真实 `mora install`）—— 404 / 502 ⇒ 退出码非 0、不打印 `Installed`、`vendor/` 下不留任何文件、不产生 `mora.lock`；200 ⇒ 退出码 0、包内容逐字落盘、`mora.lock` 登记 URL。单元测试覆盖包名解析 / 2xx 判定 / curl 与 wget 状态码解析。

### 发布后修复 · `vendor/` 历史残留自动清扫（补旧版 `install` 留下的遗留物）

- **背景**：初次发布时的 `mora install` 不校验 HTTP 状态 ⇒ 404/502 的**错误页响应体**被写进 `vendor/<pkg>.mora` 并登记进 `mora.lock`。这些文件在磁盘上与「正常安装的包」**无从区分**，直到有人真的 import 它。
- **清扫判据**（两条同时满足才删）：① **不是合法的 Mora 程序**（`ParserV3::compile` 失败 —— 装出来的包必须能编译）；② **是本工具装出来的**（登记在 `mora.lock`）**或**内容带 HTTP 错误页特征（文件**本身**以 `<!DOCTYPE html` / `<html` / `502 Bad Gateway` 等开头）。
  - 第 ① 条保证**项目自带的样例包不会被误删**（如本仓 `vendor/hello.mora` —— 能编译即保留）；
  - 第 ② 条保证**用户手写但写坏的包不会被越权删除**（既不在登记表、也不像错误页 ⇒ 一律保留）；
  - 判定用 `compile`（解析 + 降低）而**不是**类型检查：包 `import` 兄弟模块时类型检查会因模块缺失报错，但那是**环境问题**、不是文件损坏。
- **新增 `src/cli/vendor.rs`**：`mora.lock` 的读写（`LockFile`）+ 清扫（`sweep_vendor`）+ 残留判定；全部 `pub(crate)`，不扩公开 API 面。
- **触发方式**：① **每次 `mora install` 前自动清扫**（工具自己造成的垃圾，由工具自己收拾）；② 新增 `mora install --clean` 显式只清扫不安装。
- **连带清理**：被删包在 `mora.lock` 里的死条目一并清除；清扫报告逐条点名被删的包与被清的条目。
- **判据**：新增 `tests/vendor_prune.rs` —— 错误页残留被删、正常包保留、用户写坏的文件保留、`mora.lock` 死条目被清、install 前自动清扫生效、干净目录上的 `--clean` 是 no-op（不凭空造出登记表）。

### 发布后修复 · 会话级产物出库

- `build_output.txt` / `clippy_output.txt` / `fmt_output.txt`（构建门禁输出缓存）、`mora_logo_preview.png`（AI 图片生成产物）、`scripts/audit_stats.py`（会话级审计脚本）、`.v2c/plugin_root`（本机 ZCode 插件缓存路径）、`tests/.mimosa/hook-*/`（Mimosa 扫描缓存）—— 全部**取消 git 跟踪**（文件保留在本机），`.gitignore` 补 `.v2c/`。`git ls-files -ci --exclude-standard` 现为空。

### 发布后修复 · 全仓注释对齐 v0.110.0 现行架构

对齐 v0.110.0 三项架构变更后的**全仓注释事实源**。**仅注释改动，可执行代码零变更**（146 文件，+907 / −941 行）。

- **模块头统一**为 `//! v0.110.0: <当前职责一句话>` + 现行架构/不变量段落，删除「vX 把 A 从 B 迁到 C」流水账：覆盖 `src/{typeck,mir,parser_v3,runtime,lsp,flow,value,common}`、`build.rs`、`Cargo.toml`、`examples/`、`scripts/`。
- **清零退役引用**：`tokio` / `parking_lot` / `num-bigint` / `proptest` 依赖叙事、`src/interpreter/` 门面、AST（`ast_v2` / `MirExpr`）、9 层 FCFG·EHIR·DAG·JIT、`Interpreter`、`MirInst`、`EmitContext`、`h_app_def` / `h_assign` / `h_index_assign` 等 handler、`Value::TeaApp`、`Value::Agent`、`http_server` / `compress` / `audit` 模块、已下线的 `mora-std-bigint` crate 与 Rust 侧 `BigInt`。
- **修正事实性错误**（逐条 grep 核实后改正）：`WitnessKind` 实为 47 变体（原写 30）、`BuiltinKind` 13 变体（原写 26）、`MODULE_OBJECTS` 7 项（原写 23）、`len` 返回 `Type::Int`（原写 `Float`）、`DISPLAY_MAX_DEPTH`（原写 `MAX_DEPTH`）、`compute_dag` 为「4 种融合算子 / 3 遍 pass」（原写 4-pass）、`run_fs` 走阻塞线程池（原写非阻塞）、`Type::TypeVar` 现为 `TypeVarId`（原写 `char`）。
- **保留并标注有价值的考古**：自研 `Mutex` 的 `<locked>` 环断开器机制、D302/D320/D361 等历史事故复盘仍保留，但失效路径引用改指现行链路（`ControlInst::IndexAssign` → `runtime::vm::value_ops` 等），并统一加「历史」标记。
- **文档面同步**：`AGENTS.md`（Tokio 调度器、`proptest` dev-dep、已不存在的 `mora-std-bigint` crate）、`README.md`、`docs/mora-spec.md`（`tokio::process::Command` 等）、`docs/learning-plan.md`、`docs/architecture-diagram.md`、`docs/influences.md`。
- **验证**：`cargo fmt --all -- --check` ✅；`cargo clippy --all-targets --all-features -- -D warnings` ✅ 零告警；`cargo test --all-targets` ✅ 1519 passed / 0 failed；`git diff -U0` 过滤确认可执行代码改动 **0 行**。
- 说明：本章节的**主体**保留其发布时点的历史叙述（含当时的 `tokio` / `parking_lot` / `mora-std-bigint` 表述），不做追溯改写；`docs/_archive/**` 与根目录历史审计报告同理保留原样。

## 历史归档

`v0.110.0` 及更早的详细记录已拆分至 [`docs/archive/changelog/README.md`](docs/archive/changelog/README.md)。归档仅用于审计，不是当前规范或架构的事实源。
