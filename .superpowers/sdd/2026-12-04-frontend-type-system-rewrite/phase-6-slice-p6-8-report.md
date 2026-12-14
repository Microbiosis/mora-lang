# Phase 6 — Slice P6-8 Report

## Scope

Bidirectional closures and the control/effect expression family (`Match`, `Spawn`, `Perform`,
`Handle`, `Try`, `Select` arms) in `typeck::core`.

## What changed per file

- `src/typeck/core/control.rs` (new): `infer_spawn`, `infer_spawn_expression_target`,
  `infer_perform`, `find_perform_result_type`, `infer_handle`, `infer_try`, `infer_select`,
  `infer_match`, `merge_match_arm`, plus the new bidirectional entry points `check_match`
  (expected pushed into every arm body, guards checked as `bool`, exhaustiveness validated),
  `check_closure` (expected curried arrow unrolled into parameter types and return type; unannotated
  parameters adopt the expected types; annotated ones are constrained against them; body checked
  against the expected return type), and `check_spawn` (expected `task_handle<T>` payload pushed
  into the spawned call/method-call/expression target). A bare `closure`/`task`/`builtin` spawn
  target now yields a fresh metavariable instead of `task_handle<any>`.
- `src/typeck/core/pattern.rs` (new): pattern binding with payload/field propagation, variant arity,
  exhaustiveness for enums/result/bool/nil, static-scrutinee checks.
- `src/typeck/core/infer.rs`: dispatch arms for `Match`, `Spawn`, `Perform`, `Handle`, `Try`;
  `infer_branch` and `infer_closure` made `pub(super)` for the control walk.
- `src/typeck/core/check.rs`: `Closure` → `check_closure`, `Match` → `check_match`, `Spawn` →
  `check_spawn`, `Perform`/`Handle`/`Try` → infer + subtype.
- `src/typeck/core/call.rs`: arguments with a statically annotated parameter are now checked via
  `check_or_recover` (pushes expected arrow types into closure arguments).
- `src/typeck/core/mod.rs`: `push_scope`/`pop_scope`, `infer_stmt_or_recover`, `check_or_recover`.
- `src/typeck/lint/any_census.json` + `tests/any_policy.rs`: 5 new `explicit_contract` entries
  (control/pattern dynamic-boundary recognitions); live totals 361 → 366 occurrences, 52 → 54 files.
  `rule_gap` unchanged; the spawn `Type::Any` fallback was replaced by a fresh metavariable (real rule).
- `tests/bidirectional_typeck.rs`: new test
  `core_pushes_expected_arrow_into_unannotated_closure_and_checks_match_effects_and_spawn`.
- `tests/frontend_rewrite_test_migration.{json,rs}`: `added` entry; `EXPECTED_NEW_PASSED` 2805 → 2806.

## Validation

- `cargo fmt --all -- --check`: clean; `cargo check --all-targets`: clean.
- lib 561, bidirectional_typeck 29, any_policy 16, core_architecture_guard 44,
  frontend_rewrite_test_migration 8, pub_fn_zero_ref_census 4 — all pass.
- clippy: only the planned dead-code set remains (P6-9..P6-11).

## Plan-vs-tree conflict ruled on

The plan's P6-8 test source used `effect Ask() -> int` and `handle Ask {..} with |k| {..}`, which
the HIR lowering rejects. The tree's grammar is `effect Ask(): int` and `handle Ask { body } {
handler }` (the resume parameter is the fixed `resume` / `__arg0`). The test uses the tree grammar;
the semantics asserted are the plan's.

