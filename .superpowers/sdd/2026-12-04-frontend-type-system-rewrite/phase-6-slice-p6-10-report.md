# Phase 6 — Slice P6-10 Report

## Scope

Finalization (`core/finish.rs`), the module-aware entry points, and the conformance parity gate.

## What changed per file

- `src/typeck/core/finish.rs` (new): `FinishState` (everything a consumed checker contributes),
  `Checker::into_finish_state` (releases the arena borrow, computes `top_bindings` from the root
  scope), and `build_output(arena, state) -> CoreCheckOutput` (applies the final substitution and
  writes expr/binding/return/effect/cast/method-resolution/trait-resolution/kernel tables into the
  interned `TypeckResults`).
- `src/typeck/core/mod.rs`: replaced the thin `check_program` with the full pipeline plus the
  module-aware entry points `check_program_with_modules`, `check_program_with_imported`,
  `check_module`, `run_inference` (import collision diagnostics, `lint_untrusted_conversions`, and
  `known_named_types`).
- `src/typeck/core/check.rs`, `infer.rs`: the unreachable catch-all `_ => unsupported_expr` arm is
  removed now that all 26 `HirExprKind` variants are covered; `CoreError::unsupported_expr` deleted.
- `tests/bidirectional_typeck.rs`: new test
  `core_checks_all_ten_conformance_fixtures_with_populated_interned_results` (all 10 fixtures check
  with 0 errors and populated arena/symbol tables).
- `tests/frontend_rewrite_test_migration.{json,rs}`: `added` entry; `EXPECTED_NEW_PASSED`
  2807 → 2808.
- `tests/pub_fn_zero_ref_census.rs`: scale bound moved tightly 825 → 830 with the measured value
  (826, three new audited entry points) documented.

## Validation

- `cargo fmt --all -- --check`: clean; `cargo check --all-targets`: clean.
- lib 561, bidirectional_typeck 31, any_policy 16, core_architecture_guard 44,
  frontend_rewrite_test_migration 8, pub_fn_zero_ref_census 4 — all pass.

## Notes

- Unused-import warnings introduced by the ported modules are cleaned up in the P6-11 cutover
  commit together with the production switch.

