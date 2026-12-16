# Phase M0 实施报告（中端/后端改造）

> **Status**: Descriptive（实施报告，非契约）
>
> **Date**: 2026-12-16
>
> **Plan**: [midend-backend-rewrite-migration-plan.md](../../midend-backend-rewrite-migration-plan.md) · **ADR**: [midend-backend-rewrite.md](../../decisions/midend-backend-rewrite.md)

## 1. 结论摘要

- M0-1…M0-6 六个任务的产物均已落盘；ADR 已由 Owner 于 2026-12-16 批准启动 M0 后转为 `Accepted`，批准证据登记在 ADR 头部 `**Approval**`（本会话 `mvs_9fa3b559943241018636804cf87fccd6` 用户消息「请按以上已确认的计划方案实现，并运行相关测试。」）。
- 所有可运行的定向门禁通过：形式化三条（`lake build` / `AxiomCheck.lean` / `check_coverage.py`）、文档/权威/架构守卫、测试分类与双迁移台账、探针门禁（83 条）、JSON/LSP/D292/d371 定向测试、`cargo test --lib`、`cargo fmt --all -- --check`、改动范围定向 clippy、release `lsp_smoke`。
- **未运行且不声称通过**：全量 `cargo test --all-targets -j 1 --no-fail-fast` 与全量 `cargo clippy --all-targets --all-features -- -D warnings`。原因：捕获时 D 盘可用约 62.7 GB、现有 `target/` 已占约 30.6 GB，而仓库记录全量构建曾产生约 104 GB pdb；M0 计划要求先获 Owner 单独同意，本轮未获得该单独同意，已作为 blocker 登记在基线文档 §4 与本报告 §4。

## 2. 产物与修改文件清单

### M0-1 治理留痕
- `docs/decisions/midend-backend-rewrite.md`：Status `Proposed` → `Accepted`，新增 `**Approval**` 行（2026-12-16，会话与原话摘录），更新权威说明。
- `docs/midend-backend-rewrite-migration-plan.md`：Decision 状态、性质与治理规则同步 Accepted。
- `docs/README.md`：ADR 索引状态更新为 Accepted，并登记 M0 三份 plans 产物。

### M0-2 基线与阈值
- 新增 `docs/superpowers/plans/2026-12-16-midend-backend-rewrite-baseline.md`（工具链/硬件/release 构建/六旗舰示例/单二进制/固定 grep 实测/四次微基准×3/B18 单一数值阈值/全量 blocker）。
- 新增 `tests/fixtures/midend_bench/{tight_loop,tail_recursion,method_dispatch,f32_dag}.mora`。
- 修改 `scripts/measure_example_memory.ps1`：`$Examples` 补齐 6 个旗舰示例；增加启动后立即采样以覆盖短进程；summary 示例数动态化。
- 修改 `docs/midend-backend-rewrite-migration-plan.md` §5 M0-2 / §6 B18：引用基线文档并写入单一数值阈值。

### M0-3 契约定稿
- `docs/decisions/midend-backend-rewrite.md`：§3.1 追加纯数据类型/re-export 清单、`MoraError`/`CompilerError` 精确拆分、`mora_rt_program_load` 签名/错误码/校验顺序/只读一次性装载合同；§4.5 冻结完整 v9 schema（64 字节头、段目录、ModuleExports、MirTypeTable、ModuleMetadata、全部 v9 opcode/保留区间、DebugSpanTable、ModuleImageAbiDescriptor）；§5 追加完整 M6c Linker Contract；§8 重写为 CLI/API 终态与迁移路径表。
- `docs/midend-backend-rewrite-migration-plan.md`：§3.2 装载合同、§4.1 v9 schema 摘要、§4.5 Linker Contract、§4.7 CLI/API 终态表同步冻结。
- `formal/mora_midend/PLAN_COVERAGE.md`：来源 ADR 状态标注同步为 Accepted 2026-12-16。

### M0-4 白名单与守卫预演
- 新增 `docs/superpowers/plans/2026-12-16-midend-guard-shape.md`：三处白名单零漂移核对、M0–M3 保持项、M4 切换项、M7 退役项、14 条负例自测矩阵、临时文件 `test_support::{TempDir,TempFile}` 约束。
- `tests/core_architecture_guard.rs` 未修改。

### M0-5 探针、迁移台账与 D292/d371
- JSON 拆分：`src/common/json/{value,parser,serializer,tests}.rs`（移除 `Number(f64)`，新增 `Int(i64)`/`Float(f64)`、`as_f64`；解析整数精确入 `Int`，超 i64 有限值回退 `Float`，非有限报 overflow；Serializer 用 `Debug` 保持 Float 小数点/指数，非有限输出 `null`）。
- LSP/整数接线：`src/lsp/providers/{position,folding,semantic,symbols,completion}.rs`、`src/lsp/server.rs`、`src/typeck/lint/any_density.rs`（协议整数字段改 `Int`；`json_usize` 仅接受 `Int`）。
- 测试/分类：`tests/common_json_contract.rs`、`tests/json_serializers_disagree.rs`（Known-defect → Contract，两个测试改名 + 新增 1 个精度往返测试）、`tests/lsp_transport_and_json.rs`（d371 改名并断言 `Int(9007199254740993)` 精确往返）、`tests/lsp_no_reparse.rs`、`tests/w2_5_closure_and_safety.rs`、`tests/lsp_negative_position.rs`、`tests/stage3b_tensor_and_static_checks.rs`、`tests/test_classification.json`。
- 中后端迁移台账：新增 `tests/midend_backend_rewrite_test_migration.json`（schema_version 2、baseline `3fe7120…`、11 条目：3 个 D292/d371 改名替换 + 1 个 D292 新增 + 6 个台账守卫新增 + 1 个探针计数测试改名替换）与 `tests/midend_backend_rewrite_test_migration.rs`（6 个测试：算术、Git 基线实时对账、负例、schema 规则、分类/前端台账联动、TempDir loader 负例）。
- 前端台账：`tests/frontend_rewrite_test_migration.json` 登记 M0 替换/新增条目（探针计数测试原本为 frontend-baseline 之后 `added`，直接更新为当前测试名；D292/d371 改名与 7 个新增条目）；`tests/frontend_rewrite_test_migration.rs` 常量 `EXPECTED_NEW_PASSED 2830 → 2837`、`EXPECTED_ALL_NON_IGNORED 2833 → 2840`。
- 探针：`tests/fixtures/defect_probes/manifest.json` 由 70 条扩到 83 条；新增 13 个 `m0_*.mora` fixtures（深非尾递归、GPU 全局越界、JIT 结构键、DAG 真实计时、epoll 兴趣切换、Tuple、嵌套左值、模块单次初始化、fin、where、数值转换、CombinatorFrame 消失、p4 抢占/取消），全部 `guard: static_only` + `static_contains` + 分类/移除条件；`tests/defect_probe_gates.rs` 计数测试改名并断言 83；`tests/test_classification.json` 同步分类说明。

### M0-6 形式化门禁
- `formal/mora_midend/` 模型未改动；三条门禁通过（见 §3）。

### 额外处理的既有冲突（显式登记）
- `docs/architecture-diagram.md` 在 `3fe7120` 把提交戳标签改为 `Last verified code commit`，但 `tests/agent_context_authority.rs` 契约逐字要求 `**Last verified commit**:`，导致基线即失败。本轮仅把该元数据标签恢复为 `**Last verified commit**:`（保留原验证提交 `a9eb2df…` 与全部终态条文不变），未按 M0 非目标修改其架构/终态内容；全量终态同步仍留 M7。

### 独立验证后修正（ce30d30 之后）
- 独立 verifier 复核 `ce30d30` 发现 M0-3 冻结文本两处阻塞矛盾并已修正：① ADR §5 仍残留旧 3 参数 `mora_rt_program_load(...) -> handle/err` 描述，已改为引用 §3.1 的唯一 4 参数签名/错误码合同并删除重复旧摘要；② `CompilerError::Spanned { source: Box<MoraError> }` 无法包裹已迁入 `CompilerError` 的 `Parse`/`Typeck`/`TypeckDiagnostics`，已改为 `Box<CompilerError>` 并补 `From<MoraError>` 边界转换。
- 同轮补齐非阻塞项：冻结 `ModuleImage` 64 字节头 + 16 字节段目录二进制布局（ADR §3.1，计划 §3.2 同步）；清理计划 §0 旧标题与 M0 完成时措辞；将 `f32_dag` 阈值改为 `≤ 144.9 ms`、几何平均阈值改为 `≤ 166.6 ms`，使 `≥1.25×`/`≥1.50×` 的倍率说明精确成立（计划与基线同步）。
- 第二轮独立复核发现并清理的残留：ADR §3.1 装载流程句仍用旧 3 参数 `(ptr, len, abi_version)`（已统一为 4 参数并指向精确签名）；计划 §10 仍写批准前流程（已更新为 M0 已启动/后续阶段输入）；`ModuleImage` 装载校验明确仅要求各段 `offset % 8 == 0`，并冻结各字段错误的稳定错误码归属（ADR §3.1）。

## 3. 验证命令与结果

| 验证项 | 命令 | 结果 |
|---|---|---|
| 形式化构建 | `cd formal/mora_midend; lake build` | exit 0，`Build completed successfully (29 jobs).` |
| 公理检查 | `lake env lean AxiomCheck.lean` | exit 0；关键定理仅依赖 `propext` / `Classical.choice` 或无公理 |
| 覆盖检查 | `python check_coverage.py` | exit 0，`COVERAGE CHECK PASSED`（41 任务、B1–B18、16 不变量、无禁用词、无 sorry、关键定理齐全） |
| 库单测 | `cargo +1.100.0 test --lib --no-fail-fast` | 562 passed / 0 failed / 0 ignored |
| 权威/链接/架构守卫 | `cargo +1.100.0 test --test agent_context_authority --test doc_link_hygiene --test core_architecture_guard --no-fail-fast` | 7 + 2 + 48 passed / 0 failed |
| 探针门禁 | `cargo +1.100.0 test --test defect_probe_gates --no-fail-fast` | 17 passed / 0 failed / 1 ignored（既有 subprocess helper）；83 条 manifest 与 fixtures 一一对应 |
| 台账/分类 | `cargo +1.100.0 test --test test_classification --test frontend_rewrite_test_migration --test midend_backend_rewrite_test_migration --no-fail-fast` | 4 + 8 + 6 passed / 0 failed |
| JSON/LSP 定向 | `common_json_contract`(6)、`json_serializers_disagree`(4)、`lsp_transport_and_json`(9)、`lsp_no_reparse`(12)、`w2_5_closure_and_safety`(13)、`lsp_negative_position`(4)、`stage3b_tensor_and_static_checks`(13)、`lsp_syntax_diagnostics`(12)、`lsp_utf16_positions`(5)、`lsp_formatting_fidelity`(16)、`lsp_position_single_entry`(4)、`lsp_incremental`(7)、`cst_lsp_incremental`(3)、`lsp_semantic_token_legend`(6)、`typeck_results_contract`(18)、`json_writer_conformance`(5)、`json_utf8_strings`(6)、`json_number_roundtrip`(4)、`conformance_matrix`(2) | 全部 passed / 0 failed |
| 格式 | `cargo +1.100.0 fmt --all; cargo +1.100.0 fmt --all -- --check` | exit 0 |
| 定向 clippy | `cargo +1.100.0 clippy --lib --test midend_backend_rewrite_test_migration --test defect_probe_gates --test json_serializers_disagree --test lsp_transport_and_json --test common_json_contract --test lsp_no_reparse --test w2_5_closure_and_safety -- -D warnings` | exit 0 |
| release 构建 | `$env:RUSTUP_TOOLCHAIN='1.100.0'; cargo build --release --bin mora` | exit 0，54.71s；二进制 13,071,360 bytes；SHA-256 `70B1D5DE…11064` |
| 六旗舰示例 | `./scripts/measure_example_memory.ps1 -OutputDirectory target/midend-baseline` | `MEASUREMENT_PASS`；6/6 exit 0，峰值最大 178,053,120 bytes（记录于基线文档 §6） |
| 微基准 | 4 fixtures × 3 次 release 运行 | 全部 exit 0；中位数 786.0 / 72.5 / 378.4 / 181.2 ms；几何平均 250.0158 ms；单二进制 13,074,060 bytes、运行峰值 5,996,544 bytes |
| 固定 grep | 5 条 `git grep -l … -- tests/` | 132 / 101 / 22 / 38 / 24，与 §2.2 参考值一致 |
| LSP smoke | `cargo +1.100.0 build --release --bin mora-lsp; cargo +1.100.0 run --release --example lsp_smoke -- ./target/release/mora-lsp` | exit 0，`[client] ALL E2E CHECKS PASSED` |

测试计数更新：`tests/frontend_rewrite_test_migration.rs` 的 `EXPECTED_NEW_PASSED = 2837`、`EXPECTED_ALL_NON_IGNORED = 2840`（基线 2830 Windows-runnable + 3 `#[cfg(unix)]`）；`tests/midend_backend_rewrite_test_migration.rs` 同口径（`BASELINE_PASSED = 2830`、`BASELINE_UNIX_ONLY = 3`、`EXPECTED_NEW_PASSED = 2837`、`EXPECTED_ALL_NON_IGNORED = 2840`）。

## 4. 未验证项与原因

1. **全量 `cargo test --all-targets -j 1 --no-fail-fast`**：未运行。D 盘可用 62.7 GB、`target/` 已 30.6 GB、既有 ~104 GB pdb 风险，且未获 Owner 单独运行许可；基线文档 §4 已登记 blocker，未声称全量通过或具体 target/test 数。
2. **全量 `cargo clippy --all-targets --all-features -- -D warnings`**：未运行（同上磁盘风险）；仅运行改动范围定向 clippy 并通过，不声称全量 clippy 为绿。
3. **全仓历史测试的全量回归**：仅运行上述 M0 定向测试与 `--lib` 562 项；其余未逐一二进制运行，留待磁盘/许可允许时补跑全量门禁。
4. **Tier 2/3 Linux/aarch64/macOS 与 GPU 运行时探针**：本机无对应 runner/GPU probe 环境；新探针均为 `static_only` 静态守卫并已登记 Known-defect/Characterization 与 removal_condition，未伪造运行通过。
5. **M1–M7 实现**：按计划不在 M0 实施；M0-3 冻结的 v9 schema/CLI/API/Linker 契约将在后续阶段实现与对拍。

## 5. 残留风险

- M0 后全量基线仍缺失（全量测试/全量 clippy 未跑）；在磁盘余量允许并获得 Owner 同意后应优先补跑并记录原始结果。
- 13 个新探针为静态形状守卫，不代表当前运行时行为已验证；若 M1–M5 改变对应实现，须按 removal_condition 迁移为可执行 Contract/Regression 探针。
- `docs/architecture-diagram.md` 仅修复了提交戳标签冲突，其架构图/终态条文与 `AGENTS.md`/`core-kernel-contract.md`/`mora-spec.md` 的完整终态同步仍按计划在 M7 完成。
- 基线实测包含 M0 工作树改动（JSON/LSP 整数表示，无性能热路径变化）；产品锚定仍为 `3fe7120`。
