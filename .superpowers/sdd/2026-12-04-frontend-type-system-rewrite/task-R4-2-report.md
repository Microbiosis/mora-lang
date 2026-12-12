# R4-2 Report

## Status

Status: COMPLETE

Base HEAD: `9e54df1b1ebf44ad06b55583c6a825399f8a8a95`

## Implementation

- Added a read-only `AnalysisSnapshot { diagnostics, symbols, types, hover, references }` as the shared analysis result for LSP providers.
- Added incremental CST reuse: unchanged subtrees and unchanged modules are reused, while only the changed module is reparsed.
- Added deterministic HIR/type rebuilding from the analysis snapshot; a deterministic snapshot rebuild matches a fresh open.
- Request handlers consume the snapshot without parse-hirelaborate, formatter-counter, or typecheck work at request time.
- Made rename and references scope-aware for shadowed bindings and consolidated position conversion into one implementation path.
- Reused the formatter cache across applicable updates and preserved structured macro provenance in snapshot diagnostics.
- Kept explicit-`any` visible to hover while filtering `any` from the completion projection.

## Verification

- Full suite: `target/r4-2-all-targets.log`; 298 result blocks; 2646 passed, 0 failed, 2 ignored; exit 0.
- Focused post-merge: 28 passed, 0 failed.
- `cargo fmt --all -- --check`: passed.
- `cargo clippy --all-targets --all-features -- -D warnings`: passed.
- `git diff --check`: passed.

## A10 and Census Facts

- A10: 545 entries = 507 additions + 34 removals + 4 semantic replacements.
- A10 reconciliation: `2173 - 34 + 507 = 2646`.
- `any` census: 369 occurrences across 53 files; baseline was 354 occurrences across 46 files.
- `pub fn` census: measured 787; allowed range `[250, 790]`.

## New Contract Tests

- `tests/lsp_incremental.rs::analysis_snapshot_exposes_all_provider_channels`
- `tests/lsp_incremental.rs::did_change_reuses_unchanged_cst_subtrees_and_formatter_cache`
- `tests/lsp_incremental.rs::did_change_reparses_only_changed_module_and_requests_do_not_retypecheck`
- `tests/lsp_incremental.rs::deterministic_snapshot_rebuild_matches_fresh_open`
- `tests/lsp_no_reparse.rs::hover_uses_the_binding_in_the_cursor_scope`
- `tests/lsp_no_reparse.rs::rename_and_references_are_scope_aware_for_shadowed_parameters`
- `tests/lsp_no_reparse.rs::all_request_handlers_leave_parse_hirelaborate_and_formatter_counters_unchanged`
- `tests/lsp_no_reparse.rs::position_conversion_has_one_implementation_path`
- `tests/lsp_no_reparse.rs::snapshot_diagnostics_keep_structured_macro_provenance`

## Fix Round 1 — Multiline Parameter Symbols

Base HEAD: `1e98c3b2e59d29f143ce382c119e10ec4eea7b14`

### Implementation

- Added an exact source-aware identifier span to `HirParam`; HIR lowering now records the real CST identifier token range for task, method, and closure parameters.
- Preserved parameter spans through explicit HIR clone/reidentification and represented synthetic MIR-only parameters with an empty source anchor.
- Replaced first-line header scanning in the LSP symbol projection with the parameter's exact source range. Parameters are declared in lexical scope before body traversal for functions, trait/impl methods, and closures.
- Kept the fix scoped to currently valid syntax: multiline `task`, methods declared with `task` inside `impl`, closures, and a single-line `task` control. Top-level `fn` grammar remains R4-3 work.
- Updated the dynamic-`any` census line references after the synthetic-parameter constructor added one source line.

### Regressions

- `tests/lsp_incremental.rs::multiline_parameter_symbols_are_exact_and_deterministic_across_rebuild`
- `tests/lsp_no_reparse.rs::multiline_task_parameters_support_rename_references_definition_and_hover`
- `tests/lsp_no_reparse.rs::multiline_method_parameters_support_rename_references_definition_and_hover`
- `tests/lsp_no_reparse.rs::multiline_closure_parameters_support_rename_references_definition_and_hover`
- `tests/lsp_no_reparse.rs::single_line_task_parameter_navigation_is_unchanged`

The exact-symbol regression checks all nine parameters across a multiline task, method, and closure in both rebuilt and fresh snapshots. Navigation regressions exercise rename and references from both declaration and body use, plus definition and hover. Existing scope/shadowing and request-time no-reparse tests remain green.

RED evidence is retained at `target/r4-2-fix-round-1-red.log`. The original partial method case used invalid top-level-style `fn` syntax inside `impl`; it was corrected to the valid method form (`task`) per the resume brief's scope correction.

### Verification

- Focused matrix: `target/r4-2-fix-round-1-focused.log`; 40 passed, 0 failed.
- Classification and A10 guards: 11 passed, 0 failed.
- Full serialized suite: `target/r4-2-fix-round-1-all-targets.log`; 298 result blocks; 2651 passed, 0 failed, 2 ignored; exit 0.
- `cargo fmt --all -- --check`: passed.
- `cargo clippy --all-targets --all-features -- -D warnings`: passed.
- `git diff --check`: passed.

### A10 and Classification

- A10: 550 entries = 512 additions + 34 removals + 4 semantic replacements.
- A10 reconciliation: `2173 - 34 + 512 = 2651`.
- All five new passed tests are registered in the A10 ledger and have explicit `Regression` classification overrides.

## Final acceptance

- Final verdict: **APPROVE / clean**
- Final HEAD: `fb758b12182a8751e3af85e3ba81bb07a8757b07`
- Full serialized suite: `target/r4-2-fix-round-1-all-targets.log`; 298 result blocks; 2651 passed, 0 failed, 2 ignored; exit 0.
- Independent re-review: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-2-fix-round-1-rereview.md`; **APPROVE / clean**.
- Preconditions: final HEAD matches the approved implementation HEAD, the re-review range ends at that HEAD, the worktree is clean, and no R4-3 implementation report exists.

## Final gate and cleanup

- Final plan gate: **PASS**, exit code `0`, review verdict `clean`.
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-2-gate.log`.
- Gate suite: 300 result blocks; 2663 passed, 0 failed, 2 ignored; exit 0.
- Cleanup: **PASS**, exit code `0`; removed 23310 files, 14.1 GiB total.
- Cleanup log: `.superpowers/sdd/cleanup.log`.
- Cleanup note: the first cleanup attempt exited `101` because `target/CACHEDIR.TAG` was missing; the standard Cargo cache-directory tag was restored and the cleanup script was rerun successfully. `target/` is absent.
