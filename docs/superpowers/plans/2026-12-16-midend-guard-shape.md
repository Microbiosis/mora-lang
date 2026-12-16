# Midend/Backend Guard-Shape Preflight Checklist（M0-4）

> **Status**: Descriptive（M0-4 守卫预演清单；M4 切换实现时逐项执行，M0 不修改 `tests/core_architecture_guard.rs`）
>
> **Date**: 2026-12-16
>
> **Source**: [ADR-midend-backend-rewrite](../../decisions/midend-backend-rewrite.md) §3.1/§3.2/§5、[迁移计划 v3.0](../../midend-backend-rewrite-migration-plan.md) §3.1/§8、`formal/mora_midend/MoraMidend/Plan/Layers.lean`、`tests/core_architecture_guard.rs`

## 1. 白名单三处核对结果（M0-4）

核对对象：ADR §3.2 表、计划 §3.1 表、Lean `MoraMidend.Plan.Layers.layerDeps`（16 个节点：13 永久层 + `mora-rt-common`/`mora-asm` 共享 crate + `interp` 过渡层）。

| 层 / crate | ADR §3.2 | 计划 §3.1 | Lean `layerDeps` | 一致性 |
|---|---|---|---|---|
| `app` | `app, common, error, lsp, pipeline, backend, runtime, interp(仅过渡)` | 同左 | `[.app, .common, .error, .lsp, .pipeline, .backend, .runtime, .interp]` | 一致 |
| `common` | `common, mora-rt-common（仅 re-export 纯数据类型）` | 同左 | `[.common, .rtCommon]` | 一致 |
| `error` | `error, mora-rt-common（M4 拆分完成后生效）` | 同左 | `[.error, .rtCommon]` | 一致（两段式：M0–M3 现行 `error->common` 保持，M4 切换） |
| `syntax` | `syntax, common` | 同左 | `[.syntax, .common]` | 一致 |
| `hir` | `hir, syntax, common` | 同左 | `[.hir, .syntax, .common]` | 一致 |
| `macro` | `macro, hir, common` | 同左 | `[.macro, .hir, .common]` | 一致 |
| `typeck` | `typeck, hir, common` | 同左 | `[.typeck, .hir, .common]` | 一致 |
| `mir` | `mir, common`（排除 `src/mir/control/lower/**`） | 同左 | `[.mir, .common]` | 一致 |
| `mir/lower` | `mir/lower, hir, common, mir` | 同左 | `[.mirLower, .hir, .common, .mir]` | 一致 |
| `lsp` | `lsp, syntax, hir, typeck, macro, common` | 同左 | `[.lsp, .syntax, .hir, .typeck, .macro, .common]` | 一致 |
| `pipeline` | `pipeline, common, syntax, hir, macro, typeck, mir, mir/lower` | 同左 | `[.pipeline, .common, .syntax, .hir, .macro, .typeck, .mir, .mirLower]` | 一致（无 `backend`） |
| `backend`（新增） | `backend, common, mir, mora-asm` | 同左 | `[.backend, .common, .mir, .moraAsm]` | 一致（无 `runtime`/`pipeline`/`app`） |
| `runtime` | 6 子层白名单 + `mora-rt-common`（含纯边界 `MoraError`/纯数据类型）+ `mora-asm`；禁 root `common`/`mir`/frontend/backend | 同左 | `[.runtime, .rtCommon, .moraAsm]` | 一致 |
| `mora-rt-common` | `mora-rt-common` | 同左 | `[.rtCommon]` | 一致 |
| `mora-asm` | `mora-asm, mora-rt-common` | 同左 | `[.moraAsm, .rtCommon]` | 一致 |
| `interp`（过渡，M7 删除） | `interp, common, error, mir, mora-rt-common, runtime（经 mora-rt 公共 API）` | 同左 | `[.interp, .common, .error, .mir, .rtCommon, .runtime]` | 一致 |

关键结构性断言（Lean 已机检）：`layerDag_acyclic`、`permanentLayers_length = 13`、`runtimeSublayerDag_acyclic`、`sixRtLayers_length = 6`、`app_no_direct_mir`、`pipeline_no_direct_backend`、`backend_no_direct_runtime`、`backend_no_direct_pipeline`、`runtime_no_direct_mir`、`runtime_no_direct_common`、`runtime_no_direct_backend`、`runtime_deps_spec`、`error_deps_spec`、`common_deps_spec`、`interp_deps_spec`。

结论：三处白名单零漂移；M0-4 不改写表文本，不新增/重命名任务 ID。

## 2. M0–M3 保持项（现行为，不改 `tests/core_architecture_guard.rs`）

- 现行 12 层 `DEPENDENCY_ALLOWLIST` 与 `runtime` 现行允许依赖（含 `error`/`mir` 过渡边）保持全绿；M0–M3 不提前切 13 层/workspace 扫描。
- `BYTECODE_VERSION = 8` 的 codec/守卫双常量一致性断言保持；v9 代码与守卫切换分别在 M2a/M4 实施。
- `RUNTIME_BASELINE`、`LOCKED_SIGNATURES`、`REQUIRED_DOC_SECTIONS`、`FILE_BUDGET_LINES = 2000`、`LEGACY_SYMBOLS`、`LEGACY_STACK_PATHS` 继续按现行规则检查 `src/` 与契约文档。
- `mora run/test/profile/bench` 默认优化级、pipeline/CLI 过渡入口、`src/runtime/vm/**` 解释器与 `MORABC02` v8 在 M0–M3 仍可存在；M0 禁改 M1–M7 实现。
- M0-4 交付仅为本预演文档；`tests/core_architecture_guard.rs` 文件在本阶段保持零改动，源码树不创建 `crates/`、`src/backend/`、`src/interp/`。

## 3. M4 切换项（守卫实现预告清单）

- [ ] **扫描范围**：从仅 `src/` 扩到 workspace 全部成员（`crates/mora-rt-common`、`crates/mora-asm`、`crates/mora-rt` 与根 crate），扫描每个生产 `.rs` 文件的 `mod`/`use`/路径引用，排除注释/字符串/测试属性块与 `test_support` 测试路径（仅生产代码）。
- [ ] **完整 13 层 + 共享 crate + `interp` 映射**：按 ADR §3.2 表替换现行 12 层 `DEPENDENCY_ALLOWLIST`；未列边、未知层、跨 crate 反向边 fail closed。
- [ ] **Runtime 6 子层 DAG**：`crates/mora-rt/src/**` 映射到 `rt_data → rt_sys → rt_compute → rt_device → rt_builtins → rt_exec` + `rt_abi` 薄边界；同层依赖允许，未列/反向边 fail closed；`rt_compute/{compute_dag/ir,autograd/tape}` 叶子；`rt_abi` 不得依赖 `mir`/frontend/`backend`。
- [ ] **`app`/`backend`/`pipeline` 边**：`app` 允许 `backend` 且 `app → mir` 路径引用为 0；`pipeline` 不直接依赖 `backend`；`backend` 不依赖 `pipeline`/`app`/`runtime`；按 ADR §8 的 `CompiledProgram`/`backend::compile_program` 终态签名检查。
- [ ] **`error`/`common` 两阶段切换**：M4 拆分完成后 `error → mora-rt-common`（不再 `error → common`）；`common → mora-rt-common` 仅允许 re-export 纯数据类型；`MoraError` 仅纯边界变体，`CompilerError` 留根。
- [ ] **`runtime` 隔离**：`mora-rt` 0 依赖 root `common`/`mir`/frontend（`syntax`/`hir`/`typeck`/`lsp`/`pipeline`）/`backend`/`omega`/`common::source`；0 外部 Cargo crate；`Cargo.lock` 无新增第三方依赖。
- [ ] **规模预算**：全核心/`backend`/`crates/**` 每文件有效行 ≤2000（含 `src/runtime/**`）；删除扁平 `RUNTIME_BASELINE` 及其豁免逻辑，超限即 fail closed。
- [ ] **守卫自检真实性**：`target_file`/`code_probe` 必须真实读取目标文件且不得用注释/字符串伪装命中；守卫测试自身临时文件仅用 `test_support::{TempDir, TempFile}`；新增/改写测试按分类与迁移台账登记。
- [ ] **版本/编解码**：`tests/core_architecture_guard.rs` 与 `mora::mir::control::codec::BYTECODE_VERSION` 双常量切到 `9`；`tests/bytecode_v9.rs` 覆盖 v6/v7/v8 载荷解码前拒绝与 v9 往返确定性；v8 旧测试/守卫同步。
- [ ] **v9 结构守卫**：0 `Register*`/`LoadDyn`/`DefineDyn`/`AssignDyn`/`ExportDyn`/`DynGlobal`/`Import{path}`/`Pipe`/`EvalAssert`/`Aggregate`/字符串伪转换方法/运行期泛型字符串解析/动态 `MethodCall`；`ModuleMetadata` 只读、`CallingConv`/效应状态机/`DebugSpanTable`/`exec_static_dag` 结构守卫。
- [ ] **并发/I/O 守卫**：非顶层 `scheduler.block_on == 0`、`CombinatorFrame` 清零、热循环深克隆为 0；与 M4/M5 实现同变更集落地。
- [ ] **M4 验证**：`cargo test --test core_architecture_guard` 新规则全绿；负例矩阵 §5 全部按预期 fail。

## 4. M7 退役项（守卫预告清单）

- [ ] `rt_interp` 模块、解释器循环、`MORABC02TAIL`、`try_load_embedded_bundle`、`run_bundled_program`、旧宿主复制拼接 `bundle.rs`、`.morac` 直接执行入口全部删除且扫描为 0；全仓唯一执行器为 `src/backend/**` 原生后端（W^X 或原生二进制经 `rt_abi`/`mora-rt`），无第二后端/回退开关。
- [ ] `LEGACY_STACK_PATHS`/`LEGACY_SYMBOLS` 对 `VmEngine`/`ScriptFrame` 等旧栈路径/符号保持 0 残留；`CallFrame::DeferDrain`、`Value::{Cons,Compose,Partial,Curry}`、`MergeStrategy`、`EvalAssert`/`Aggregate` 旧路径清零。
- [ ] `LOCKED_SIGNATURES` 切换为终态签名（`CompiledProgram`/`backend::compile_program`/`verify_program(&LinkedPackage)`/`verify_module_ir`/`ModulePackage`/`encode_package`/`decode_package`；删除 `execute_program`/`run_main_task` 旧锁死项）；`REQUIRED_DOC_SECTIONS` 同步终态管线章节。
- [ ] 文档同步：`AGENTS.md` §1.2、`docs/core-kernel-contract.md`（§1–§5/§7–§11）、`docs/architecture-diagram.md`（新图 + 40-hex stamp）、`docs/mora-spec.md`、`README.md`、`CHANGELOG.md`、`docs/README.md` §0、`std/manifest.json`；M7 前不改这些 Normative 终态条文。
- [ ] M7 验证：`cargo test --test core_architecture_guard`、`cargo test --test agent_context_authority --test doc_link_hygiene`、`lsp_smoke`、全量门禁与 `standard_library_*`/`conformance_matrix` 全绿。

## 5. 负例自测矩阵（M4 守卫实现时逐条验证）

| # | 注入的违规（测试夹具） | 期望守卫结论（fail closed） |
|---|---|---|
| 1 | 未登记层路径（如 `src/unknown_layer/x.rs`）引用合法层 | 报错 `unknown layer`，非零 problem |
| 2 | `app` 直接 `use crate::mir::...` / 引用 `crate::mir` 路径 | 报错 `app -> mir` 禁止边 |
| 3 | `pipeline` 直接 `use crate::backend::...` | 报错 `pipeline -> backend` 禁止边 |
| 4 | `backend` 直接 `use crate::runtime::...` 或依赖 `mora_rt` | 报错 `backend -> runtime` 禁止边 |
| 5 | `runtime` 直接依赖 root `common`/`mir` 或 `common::source`/`omega` | 报错 `runtime -> root common/mir/...` |
| 6 | M4 拆分后 `error` 仍依赖 `common`（不经 `mora-rt-common`） | 报错 `error -> common` 禁止边（M4 前应作为现行为保留，M4 后 fail） |
| 7 | workspace crate 反向依赖（如 `mora-rt-common -> mora-rt` 或 `mora-rt -> backend`） | 报错跨 crate 反向边/禁止层 |
| 8 | Runtime 子层反向依赖（如 `rt_data -> rt_sys`、`rt_sys -> rt_compute`、`rt_exec -> rt_data` 之外未列边、`rt_abi -> mir`） | 报错 Runtime 6 子层 DAG 违规 |
| 9 | 单文件有效行 >2000（含注释/空白排除口径） | 报错文件预算超限，无 `RUNTIME_BASELINE` 豁免 |
| 10 | v9 IR 含 `RegisterStruct`/`LoadDyn`/`Pipe`/`MethodCall`/字符串伪转换方法 | verifier/结构守卫报旧指令/旧动态回退非 0 |
| 11 | 生产代码模块 `use crate::test_support::...` 或 `#[cfg(test)]` 外引用 `test_support` | 报错生产 `test_support` 依赖（测试/测试辅助块允许） |
| 12 | 守卫 `target_file`/`code_probe` 指向缺失文件或只在注释/字符串中出现探针文本 | 报错 `target_file` 未真实读取/探针未命中 |
| 13 | `decode_package` 接受 v8/v7 载荷，或版本常量与 `BYTECODE_VERSION = 9` 不一致 | 报错版本门/旧版拒收失败 |
| 14 | 新增测试未登记 `test_classification.json`/迁移台账，或未登记的删除/改名 | 分类守卫/台账对账测试失败 |

负例夹具与临时文件必须使用 `src/test_support.rs` 的 `TempDir`/`TempFile`；禁止在别处直接调用 `std::env::temp_dir()`；每项负例在 M4 以真实测试登记分类（Contract/Regression），不得以 `ALLOW`/放宽断言代替。

## 6. M0-4 验证记录

- `python formal/mora_midend/check_coverage.py`：PASS（41 任务、B1–B18、16 不变量、无禁用词、无 `sorry`/`admit`、关键定理齐全）。
- `cargo test --test core_architecture_guard`：48 passed / 0 failed / 0 ignored（M0-4 执行记录）；本阶段未修改 `tests/core_architecture_guard.rs`。
