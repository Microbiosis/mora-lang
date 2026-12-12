# R4-2 Report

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
