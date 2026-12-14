# Suspicion-Driven Plan-Conformance Audit Report

- **Date**: 2026-12-14
- **Workspace**: `D:/Github/mora-lang` (`main`)
- **Audited Base HEAD**: `fe9698e5c428711e69dfd572a95c6cb4627b5798`
- **Normative Sources Checked**:
  - `docs/decisions/frontend-type-system-rewrite.md` (`ADR-frontend-type-system-rewrite`, Accepted)
  - `docs/decisions/agent-context-authority.md` (`ADR-agent-context-authority`, Accepted)
  - `docs/core-kernel-contract.md`
  - `docs/mora-spec.md`
- **Descriptive / Plan Sources Checked**:
  - `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`
  - `docs/frontend-type-system-rewrite-migration-plan.md`
  - `docs/architecture-diagram.md`
  - `docs/p6_v0113_master_plan.md`

---

## 1. Verdicts on the Three Questioned Items

### Item 1: LSP Partial Analysis Mode

- **Verdict**: **Implemented under different names (`analyze_for_lsp` / `analyze_graph_module_for_lsp` / `elaborate_for_lsp`), NOT missing — BUT accompanied by three real implementation/test gaps and one doc framing defect (all fixed in this change).**
- **Normative ADR Text**:
  - `docs/decisions/frontend-type-system-rewrite.md:111-114` (§3): `CST 增量重解析 → HIR 全量确定性重建 → partial 类型分析 → AnalysisSnapshot + structured Diagnostics`
  - `docs/decisions/frontend-type-system-rewrite.md:187` (§4.3): `` `TypedHirProgram` 只有在本程序没有生产诊断时才可构造；LSP 使用独立 partial 分析模式，不进入 lowering。 ``
  - `docs/decisions/frontend-type-system-rewrite.md:337-339` (§9): `CST 增量重解析；HIR 与类型检查全量确定性重建。` / `生产入口 fail-closed；LSP 使用独立 partial 分析模式。` / `LSP 只读 AnalysisSnapshot 与 Diagnostic，请求期不重新解析/推断。`
- **Tree Evidence (Why `grep partial src/lsp/` missed it)**:
  - Production fail-closed path lives in `src/typeck/elaborate.rs:40-136` (`elaborate`, `elaborate_with_graph`, `finish_elaborate`): rejects any error (`if !errors.is_empty() { return Err(errors); }`) and gates `TypedHirProgram::elaborate_with_imports` (`src/hir/typed.rs:135-162`) on zero `Severity::Error` diagnostics and 100% expression-node type coverage.
  - Independent LSP partial analysis lives in **`src/typeck/elaborate.rs:141-189`** (`elaborate_for_lsp`, `analyze_for_lsp`, `analyze_graph_module_for_lsp`, with doc comment at line 166 `"retain the LSP channel's partial-result behavior"`), invoked by `src/lsp/document.rs` (lines 479 & 494 pre-fix). It skips `TypedHirProgram`'s coverage gate, never enters lowering, and projects valid user-presentable conclusions via `AnalysisSnapshot::from_results` (`src/hir/typed.rs:284-310`), stripping `Any`/`Unknown`/`Error`/`Meta` via `is_user_presentable` (`src/hir/typed.rs:318-381`).
  - Exact boundary: partial analysis operates at the **type-analysis** layer; on syntax / HIR lowering errors (`parse_hir_from_cst` returning `Err`, `src/hir/lower/mod.rs:347-355`), `DocumentTree` retains all CST/HIR diagnostics and clears HIR to empty.
- **Confirmed Gaps Found Around Item 1 (Fixed)**:
  1. **Zero end-to-end LSP partial-analysis test coverage**: Neither `tests/lsp_incremental.rs` nor `tests/lsp_no_reparse.rs` tested that a file containing both a valid binding and a type error still yields valid binding types and hover while publishing the type diagnostic without leaking recovery types.
  2. **Hardcoded Error severity in LSP**: `src/lsp/server.rs:836` (`source_diagnostic`) hardcoded `severity: 1`, misreporting `Severity::Warning` diagnostics (such as `L3001`) as LSP Error (`1`) instead of Warning (`2`).
  3. **Leftover pre-cutover dual-CST build & stale legacy comments**: `src/lsp/document.rs:4-5, 338-341, 374-396` still parsed and incrementally reparsed TWO identical v2 CSTs (`cst` via `tokenize` and `formatter_cst` via `tokenize_v2`, both calling `ScanMode::V2Lossless` in `src/syntax/lexer.rs:285-310`), dropping `source_id` on `formatter_cst` and carrying stale comments claiming `cst` was `"生产 legacy 无损 CST"` / `"didChange 走 legacy 增量重解析"`.
  4. **Misleading doc framing**: `docs/frontend-type-system-rewrite-migration-plan.md:314` grouped `"LSP partial 分析"` under `"已登记的非阻塞边界"` as though it were an unimplemented limitation rather than an implemented Normative ADR §9 design feature.

---

### Item 2: Trait `out` Parameters and Compile-Time `einsum`

- **Verdict**: **Genuinely out-of-scope for the frontend/type-system rewrite** (belongs to the separate Descriptive P6-4 / P6-5 roadmap).
- **Normative / Plan Text Evidence**:
  - `docs/decisions/frontend-type-system-rewrite.md` §2.1 (lines 63-77) and §2.2 (lines 79-85): neither trait `out` parameters nor compile-time `einsum` is in the rewrite scope.
  - `docs/decisions/frontend-type-system-rewrite.md` Supersedes/Amends table (line 43), §14 (line 429), and §16.1 (line 459): explicitly absorbs only `类型结论侧表与宏工作` from `docs/p6_v0113_master_plan.md` P6-4/P6-5, and explicitly leaves `"其它 P6 能力"` outside this rewrite (`其它 P6 能力保留，但必须围绕新前端重新安排接口与验收`).
  - `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md` (all 1,821 lines, R0-1 through R5-4 + Task 61): 0 mentions of trait `out` parameters or `einsum`.
  - `docs/mora-spec.md` (Normative) and `docs/core-kernel-contract.md` (Normative): 0 mentions of trait `out` parameters or `einsum`.
- **Origin**: `docs/p6_v0113_master_plan.md` (Descriptive, lines 36-37, 182-207, 222-227; amendment header line 3) and `docs/archive/design-history/p6-v0113-master-plan-2026-11-27.md` (Historical).
- **Tree Evidence**: Neither feature exists in `src/`; `docs/architecture-diagram.md:215-216` accurately marks them as unimplemented roadmap items.

---

### Item 3: Runtime Module-Level DAG & Consistency of the Three "已登记非阻塞边界"

- **Verdict**: **Guard and docs do NOT over-claim runtime module-level DAG (compliant with ADR §3.1 & §13.1 Invariant 12)**; minor cross-doc grouping/wording inconsistency cleaned up.
- **Normative Text Evidence**:
  - `docs/decisions/frontend-type-system-rewrite.md:140` (§3.1) and `:424` (§13.1 Invariant 12): explicitly states the guard proves only the 12-layer logical DAG and explicit runtime boundaries, does not treat `value`/`value_ops`/`vm`/`scheduler` as separate logical layers, and must not claim runtime module-level DAG is proven.
- **Guard Behavior Evidence (`tests/core_architecture_guard.rs`)**:
  - `logical_layer_of_source` (line 516) maps all `src/runtime/**` to `"runtime"`; `logical_layer_of_target` (line 537) maps all `crate::runtime::*` to `"runtime"`.
  - `dependency_allowlist_hits` (lines 1144-1146) skips `source == target`, so intra-runtime edges are not cycle-checked, while all cross-layer edges from `"runtime"` are restricted to `["runtime", "common", "error", "mir"]` (excluding `mir/lower`, `hir`, `syntax`, `typeck`, `macro`, `lsp`, `pipeline`, `app`, `test_support`).
  - `logical_cycles` (lines 1186-1234) proves acyclicity strictly over the 12 logical layers.
- **Cross-Doc Consistency Check**:
  - `docs/architecture-diagram.md:172` and `:189` match the guard accurately (`逻辑层 DAG 无环`, `不宣称 runtime 模块级 DAG`), but line 216 omitted the runtime DAG scope from its `已知边界` bullet while `docs/frontend-type-system-rewrite-migration-plan.md:314` lumped all three together and claimed no other gaps existed.
  - `docs/core-kernel-contract.md` §4 accurately said `逻辑层 DAG 必须无环`, and now explicitly states the ADR §3.1 / §13.1 #12 runtime module-level DAG boundary as well.

---

## 2. Additional Silent Plan Divergences Found by Adversarial Sweep

| ID | Category | Normative / Plan Claim | Tree Evidence | Verdict / Disposition |
|---|---|---|---|---|
| **D1** | Missing A9 test deliverable | `docs/frontend-type-system-rewrite-migration-plan.md:153,165`: `"下表中的测试文件都是交付物；验收时文件缺失即失败"` — A9 cites `tests/fmt_semantics.rs`. | `tests/fmt_semantics.rs` does not exist; formatter semantics live in `tests/cst_format.rs`, `tests/cst_format_v2.rs`, `tests/r2_vertical_slice.rs`. | **Real doc/guard gap — FIXED**: aligned A9 to actual delivered files and added `migration_plan_a1_to_a12_deliverable_files_exist` guard in `tests/agent_context_authority.rs`. |
| **D2** | Non-blocking `L3001` lint dropped by CLI & mis-leveled by LSP | ADR §6.4 (`:266`): `` `to_int`/`to_float` 可达性 lint 警告必须交付，不阻断编译 ``; ADR §4.2 (`:156`): CLI and LSP share one diagnostic model. | `src/typeck/hir_hm/api.rs:126` & `src/typeck/elaborate.rs:106-108` attach `L3001` (`Severity::Warning`) onto `TypedHirProgram`, but `src/main.rs:227-228` (`run_file`) and `src/main.rs:278-281` (`run_check`) silently discarded `typed.program().diagnostics()`; `src/lsp/server.rs:836` hardcoded `severity: 1` (Error). | **Real implementation gap — FIXED**: CLI now emits non-blocking warnings to `stderr` while exiting 0; LSP maps `Severity::{Error,Warning,Information,Hint}` to `1..=4`; regression tests added in `tests/numeric_cast_result.rs` and `tests/lsp_incremental.rs`. |
| **D3** | Bidirectional core (`src/typeck/core/`) & `TypeArena`/`TypeId` unwired from production | ADR §4.1 (`:149`), §6.1 (`:213`), §6.2 (`:221-222`); `docs/core-kernel-contract.md` §2 (`:37`); Plan R1-2, R2-1. | `src/typeck/elaborate.rs:44,57,86,154,179` calls `hir_hm::infer_program_*` only. `src/typeck/core/**` has **0 production callers** (used only by `tests/bidirectional_typeck.rs` and `tests/r2_vertical_slice.rs`). `TypeArena`/`TypeId` (`src/common/types/arena.rs`) has **0 callers** in `hir_hm`, `solver`, `common::results`, `elaborate`, or `mir/lower`; `src/common/results.rs:491-529` stores owned `Type` values. | **MAJOR OPEN GAP**: cannot be safely faked or swapped in one audit run; left explicitly open, removed over-claims from `docs/architecture-diagram.md` and `docs/core-kernel-contract.md` §2, and recorded in `docs/frontend-type-system-rewrite-migration-plan.md` §8. |
| **D4** | `SymbolId` unused in production | ADR §4.1 (`:150`): `` `SymbolId`：符号表内稳定标识，运行时字节码只消费符号 ID。 `` | `SymbolId` (`src/common/ids.rs:72`) has **0 production callers** in `src/` (only tested in `tests/common_contracts.rs:6,14,23`). | **OPEN GAP**: recorded explicitly in `docs/architecture-diagram.md` and `docs/frontend-type-system-rewrite-migration-plan.md` §8. |
| **D5** | 122 `Type::Any` `rule_gap` entries remain open & `L3002` not wired to CLI | ADR §6.3 (`:226-230`), §13.1 #3 (`:415`); Migration Plan §4.1 A4 (`:160`: `"隐式 Any 插入点为 0"`) & §4.2 A4 (`:179`: `"PASS ... 隐式 Any 拒绝"`). | `src/typeck/lint/any_census.json` contains **122 `rule_gap` entries** (including active silent fallbacks such as `src/common/numeric_cast.rs:136`, `src/typeck/hir_hm/expr/builtin.rs:337`, `src/typeck/hir_hm/expr/mod.rs:615,822,876`); `tests/any_policy.rs:196` asserts `counts[RuleGap] > 0`; `AnyDensityConfig` (`L3002`) is called only by tests, not CLI/pipeline. | **OPEN GAP + DOC OVER-CLAIM FIXED**: Migration Plan §4.2 A4 changed from `PASS` to `PARTIAL` with exact counts (354 baseline / 369 current / 122 open `rule_gap`), and recorded in §8 and `docs/architecture-diagram.md`. |
| **D6** | `check_source` omitted from contract/guard locked signatures; `ModuleParseError` naming mismatch | ADR §4.2 (`:160,166`): locks `check_source` signature and names `ModuleParseError`. | `src/pipeline.rs:707` implements `check_source` with exact signature, but `docs/core-kernel-contract.md` §3 and `tests/core_architecture_guard.rs::LOCKED_SIGNATURES`/`LOCKED_APIS` omitted it. Module errors are named `ModuleError` (`src/typeck/modules/error.rs:7`) and `ModuleGraphError`/`ModuleSyntaxError` (`src/typeck/modules/graph.rs`), not `ModuleParseError`. | **`check_source` FIXED** in `docs/core-kernel-contract.md` and `tests/core_architecture_guard.rs`; `ModuleParseError` vs `ModuleError` naming drift recorded as open doc/API alignment gap. |
| **D7** | ADR §10 v7 bytecode payload wording vs codec design | ADR §10 (`:351`): `"新字节码载荷记录必要的类型/方法/转换计划，运行期仍只执行 ControlProgram。"`. | `src/mir/control/codec/mod.rs:25-29` documents that lowering materializes cast/dispatch/ownership/kernel conclusions into `ControlProgram` instructions directly, without serializing redundant source-keyed `TypeckResults` tables. | **Design clarification (no code defect)**: v7 materializes conclusions in IR rather than adding unused metadata tables. |
| **D8** | Stale `Last verified commit` stamps & optimistic §8 Concerns summary | `docs/architecture-diagram.md:5` stamped `df7569d...` (2 commits behind); `docs/frontend-type-system-rewrite-migration-plan.md:5` stamped `023e8eb...` (1 commit behind) and `:314` claimed only 3 non-blocking boundaries remained. | `HEAD` was `fe9698e5c428711e69dfd572a95c6cb4627b5798` and real open gaps D3–D6 existed. | **FIXED**: stamps updated to `fe9698e5c428711e69dfd572a95c6cb4627b5798` and open gaps reported honestly. |
| **D9** | Weak required-symbol probes in `tests/core_architecture_guard.rs` | Guard claimed to enforce locked APIs in target files and `expand_macros` existence. | `tests/core_architecture_guard.rs:2398-2400,2543,2580,2842` used unmasked `code_contains(probe)` across all `src/` files — a comment or string literal anywhere in `src/` would satisfy `LOCKED_APIS` and `expand_macros`. | **Real guard weakness — FIXED**: `LOCKED_APIS` now checks `production_code(&read_text(api.target_file))` and `expand_macros` checks `production_code(&read_text("src/macro/expand.rs"))`. |

---

## 3. Changes Made in This Commit

1. **LSP Severity, Single v2 CST, and Partial Analysis Tests**:
   - `src/lsp/server.rs`: added `lsp_severity()` mapping `Severity::{Error, Warning, Information, Hint}` to `1..=4` inside `source_diagnostic()`.
   - `src/lsp/document.rs`, `src/lsp/providers/formatting.rs`, `src/lsp/providers/mod.rs`, `src/syntax/reparse.rs`: removed duplicate `formatter_cst` parse/reparse and dead `incremental_reparse_v2` plus stale `"legacy CST"` comments; unified `DocumentTree` onto one v2 `cst` shared by HIR, diagnostics, and formatting.
   - `tests/lsp_incremental.rs`: updated CST reuse test to inspect unified `cst`, and added Contract tests `partial_analysis_preserves_valid_bindings_and_hover_alongside_type_errors` and `warning_diagnostics_keep_lsp_warning_severity`.
2. **CLI Non-Blocking Warning Delivery (`L3001`)**:
   - `src/main.rs`: added `emit_non_blocking_diagnostics()` invoked from `run_check` and `run_file` so `Severity::Warning` (including `L3001`), `Information`, and `Hint` diagnostics are printed to `stderr` without blocking exit code `0`.
   - `tests/numeric_cast_result.rs`: added Contract test `cli_check_emits_non_blocking_l3001_warning_and_exits_zero`.
3. **Architecture & Authority Guard Hardening**:
   - `docs/core-kernel-contract.md`: locked `check_source` in §3, recorded ADR §3.1/§13.1 #12 runtime module-level DAG proof scope in §4, and aligned §2 row 4 honestly with `hir_hm` production reality.
   - `tests/core_architecture_guard.rs`: added `check_source` to `LOCKED_SIGNATURES` and `LOCKED_APIS`; hardened `LOCKED_APIS` and `expand_macros` probes to inspect masked `production_code()` in their exact target files.
   - `tests/agent_context_authority.rs`: added Contract guard `migration_plan_a1_to_a12_deliverable_files_exist` asserting every `tests/...` deliverable cited in migration plan §4.1 exists on disk.
4. **Honest Documentation Alignment & A10 Ledger Reconciliation**:
   - `docs/architecture-diagram.md` & `docs/frontend-type-system-rewrite-migration-plan.md`: updated `Last verified commit` to `fe9698e5c428711e69dfd572a95c6cb4627b5798`, fixed A9 (`tests/fmt_semantics.rs` → `tests/cst_format.rs`/`tests/cst_format_v2.rs`/`tests/r2_vertical_slice.rs`), downgraded A4 from `PASS` to `PARTIAL` pending 122 `rule_gap`s, separated the 3 design/scope boundaries from real open ADR gaps, and synchronized A10 counts.
   - `tests/frontend_rewrite_test_migration.json` & `tests/frontend_rewrite_test_migration.rs`: registered all 4 new Contract tests (`2173 - 34 + 648 = 2787`, 805 ledger entries, live-tree reconciled).

---

## 4. Validation Results

All checks run with local stable toolchain `rustc 1.100.0 (0ef1bc386 2026-11-09)`:

- `cargo fmt --all -- --check` — **PASS** (exit 0)
- `cargo check --all-targets` — **PASS** (exit 0)
- `cargo clippy --all-targets --all-features -- -D warnings` — **PASS** (exit 0)
- Focused guards (`-j 1 --no-fail-fast`) — **PASS** (exit 0):
  - `agent_context_authority`: 7 passed / 0 failed
  - `any_policy`: 15 passed / 0 failed
  - `core_architecture_guard`: 42 passed / 0 failed
  - `doc_link_hygiene`: 2 passed / 0 failed
  - `frontend_rewrite_test_migration`: 8 passed / 0 failed (`2173 - 34 + 648 = 2787`)
  - `lsp_incremental`: 7 passed / 0 failed
  - `lsp_no_reparse`: 12 passed / 0 failed
  - `numeric_cast_result`: 30 passed / 0 failed
  - `pub_fn_zero_ref_census`: 4 passed / 0 failed
  - `test_classification`: 4 passed / 0 failed
- Full serialized test suite (`cargo test --all-targets -j 1 --no-fail-fast`) — **PASS**:
  - Exit 0; **311 result blocks / 2787 passed / 0 failed / 2 ignored** (exact match with A10 ledger `2173 - 34 + 648 = 2787`).

---

## 5. Remaining Open Gaps (Explicitly Unclosed)

These are real divergences between Normative ADR `docs/decisions/frontend-type-system-rewrite.md` and the current tree that were **NOT** falsely ticked off or papered over:

1. **Production bidirectional checker (`src/typeck/core/`) & `TypeArena`/`TypeId` integration (ADR §4.1, §6.1, §6.2)**: `elaborate.rs` still runs `hir_hm` over cloned `Type` values; `src/typeck/core/**` and `src/common/types/arena.rs` have 0 production callers.
2. **`SymbolId` integration (ADR §4.1)**: `src/common/ids.rs::SymbolId` has 0 production callers across symbol tables, lowering, bytecode, and VM.
3. **122 open `rule_gap` `Any` fallbacks & production `L3002` wiring (ADR §6.3, §13.1 #3, A4)**: `src/typeck/lint/any_census.json` still carries 122 `rule_gap` entries (e.g., `src/common/numeric_cast.rs:136`, `src/typeck/hir_hm/expr/builtin.rs:337`, `src/typeck/hir_hm/expr/mod.rs:615,822,876`), and `AnyDensityConfig` (`L3002`) is not wired into CLI/pipeline configuration.
4. **ADR §4.2 `ModuleParseError` naming mismatch**: ADR §4.2 names `ModuleParseError`, while the tree implements `ModuleError` (`src/typeck/modules/error.rs`) and `ModuleGraphError`/`ModuleSyntaxError` (`src/typeck/modules/graph.rs`); requires an explicit ADR amendment or type rename.
