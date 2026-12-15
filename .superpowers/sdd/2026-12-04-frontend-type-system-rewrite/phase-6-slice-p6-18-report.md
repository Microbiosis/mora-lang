# Phase 6 Slice P6-18 Report — Wire L3002 AnyDensityConfig through elaborate, pipeline, CLI, and LSP

- Branch/worktree: `p6/stage-d2` at `D:/Github/mora-p6-d2` (base `1ebeb284`)
- Commit subject: `feat(pipeline/cli): wire L3002 AnyDensityConfig through elaborate, pipeline, CLI, and LSP`
- Decision: OD-3 **Option A** (per-module explicit `any` density lint in compiled `.mora` modules; Rust `AnyCensus` remains the separate `src/` guard).

## Files changed

- `src/typeck/lint/any_density.rs` — added `AnyDensityConfig::from_file(path: &Path)`, HIR walker `count_hir_explicit_any(program: &HirProgram) -> usize` (counts explicit `any`, bare `tensor`, and dynamic device annotations across statements, declarations, and expression TypeHints), and `lint_hir_any_density(module_path, program, config) -> Vec<Diagnostic>` (crate-private helpers).
- `src/typeck/elaborate.rs` — added `elaborate_with_density_config` / `elaborate_with_graph_and_density_config` (crate-private); `elaborate`, `elaborate_imported`, `elaborate_with_graph`, `elaborate_imported_with_graph` keep their exact signatures as delegates using default density and module path; L3002 warnings are appended to `output.diagnostics` and recorded as non-blocking warnings on the typed program's HIR diagnostics; `analyze_for_lsp` and `analyze_graph_module_for_lsp` append `lint_hir_any_density` warnings to returned diagnostics.
- `src/pipeline.rs` — re-exported `AnyDensityConfig` and `AnyLintError`; added `CompileOptions { opt, any_density, module_path }` (Default derived); added `check_source_with_options` and `compile_source_with_options`; locked 2-arg `check_source`, 3-arg `compile_source`, and `compile_source_with_diagnostics` signatures preserved as thin delegates; imported modules are elaborated with their graph module path and the density policy.
- `src/main.rs` — parses `--any-density-config <path>` and `--any-density-config=<path>` (stripped alongside `--opt=N`), loads config through `mora::pipeline::AnyDensityConfig::from_file` with exit code 2 on missing/invalid config, passes `CompileOptions` into `check_source_with_options` / `compile_source_with_options`, emits L3002 through existing `emit_non_blocking_diagnostics`, and documents the flag in `--help`.
- `src/typeck/lint/any_census.json` — classified the 4 constructor tokens introduced by the HIR density counter itself (`Type::Any` ×2, `DeviceType::Any` ×2) as `explicit_contract`; no `rule_gap` entries added (still 0).
- `tests/any_policy.rs` — added `l3002_any_density_config_is_wired_through_pipeline_and_cli` covering pipeline `check_source_with_options`, CLI `--check`, direct file run with `--any-density-config=...`, exit code 2 on missing config, and LSP `AnalysisSnapshot` L3002 warning; updated census totals 222→226 occurrences / 42→43 files.
- `tests/core_architecture_guard.rs` — added `l3002_density_config_routes_through_pipeline_and_cli_only` guard (pipeline facade symbols, density helpers, elaborate wiring, CLI routing without typeck imports, LSP diagnostics consumption); updated `production_module_graph_precedes_root_cst_hir` to check the options-aware pipeline implementations and verify locked delegates forward to them.
- `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs` — registered the 2 new tests as `added/new_coverage`, incremented `EXPECTED_NEW_PASSED` 2799 → 2801.

## Red/green evidence

- Added the pipeline/CLI/LSP integration test covering the required L3002 contract; green after wiring (pipeline diagnostics, CLI stderr, LSP warning severity, and missing-config exit code 2 all pass).
- `tests/any_policy.rs` 18 passed; `tests/core_architecture_guard.rs` 45 passed; `tests/frontend_rewrite_test_migration.rs` 8 passed; `tests/lsp_incremental.rs` 7 passed; `tests/pub_fn_zero_ref_census.rs` 4 passed.

## Census & ledger before/after

| Metric | Before P6-18 | After P6-18 | Derivation |
|---|---:|---:|---|
| `any_census` entries | 201 | 205 | +4 `explicit_contract` entries for HIR density counter constructor matches |
| `any_census` occurrences | 222 | 226 | +4 same occurrences |
| Files with occurrences | 42 | 43 | `src/typeck/lint/any_density.rs` now tracked |
| `rule_gap` entries / occurrences | 0 / 0 | 0 / 0 | unchanged |
| A10 ledger entries | — | +2 | new P6-18 tests |
| `EXPECTED_NEW_PASSED` | 2799 | 2801 | +2 added tests |
| `pub fn` census | 821 | 824 | +3 public fns (`AnyDensityConfig::from_file`, `check_source_with_options`, `compile_source_with_options`); internal helpers kept `pub(crate)`; scale/zero-ref bounds untouched and passing |

## Validation

- `cargo fmt --all -- --check` → exit 0
- `cargo check --all-targets` → exit 0
- `cargo clippy --all-targets --all-features -- -D warnings` → exit 0
- `cargo test --test any_policy --test core_architecture_guard --test frontend_rewrite_test_migration --test lsp_incremental --test pub_fn_zero_ref_census` → all passed
- `cargo test --lib` → 560 passed
- `cargo test --test conformance_matrix --test std_library_conformance --test p3_std_nn_weights --test frontend_gaps --test hir_typed --test p3_cli_fmt_test_and_examples` → all passed

## Deferred to merge (core/** fence)

- `src/typeck/core/**` untouched (Stage B owns it). In this branch `TypeckResults` has no diagnostics table, so L3002 warnings are recorded on the typed program's `HirProgram` diagnostics and flow through `TypedHirProgram::program().diagnostics()` and LSP diagnostics; if Stage B introduces `TypeckResults::diagnostics`, forward these warnings there in the merge.
- `src/lsp/document.rs` needed no edit in this branch: `analyze_for_lsp` / `analyze_graph_module_for_lsp` now return L3002 warnings, `DocumentTree` stores them in `hir_diagnostics`, and `lsp::server::diagnostics_from_tree` publishes them into the LSP `AnalysisSnapshot` (verified by the new integration test).
- `mora build` (`src/cli/bundle.rs`) keeps its guard-pinned `pipeline::compile_source` entrypoint and is not passed `--any-density-config`; the P6-18 goal scope is `--check` / `run` / direct `<file.mora>`, and adding bundle option APIs would exceed the `pub fn` census bound.

## Plan-vs-tree conflicts and rulings

1. Plan listed modifying `src/lsp/document.rs`; in this tree `analyze_for_lsp` / `analyze_graph_module_for_lsp` diagnostics already flow into `DocumentTree::hir_diagnostics` → `diagnostics_from_tree` → `lsp::analysis::AnalysisSnapshot.diagnostics`, so wiring in `elaborate.rs` was sufficient and verified end-to-end.
2. Plan wording referenced `results.diagnostics`; current `TypeckResults` has no diagnostics field (Stage B owns `core/` / results changes). L3002 warnings are carried on the typed program's HIR diagnostics, which `main.rs` already passes to `emit_non_blocking_diagnostics`.
3. `pub fn` census bound `250..=825` must stay untouched; only 3 new public functions were exposed (`from_file`, `check_source_with_options`, `compile_source_with_options`) and internal helpers stayed `pub(crate)`, landing at 824.
4. The HIR density counter itself names `Type::Any` / `DeviceType::Any` as match patterns; those 4 tokens were classified `explicit_contract` in `any_census.json` (not reclassified from any rule_gap).
5. `production_module_graph_precedes_root_cst_hir` was updated to scan the new options-aware implementations (`compile_source_with_options`, `check_source_with_options`) and verify the locked delegates forward to them; ordering invariant (ModuleGraph → root CST/HIR → root binding) is unchanged.
