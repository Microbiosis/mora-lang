# Phase 6 — Slice P6-9 Report

## Scope

`Unpack`/Skolem escape checking (`core/unpack.rs`) and the complete statement checker over all 30
`HirStmtKind` variants (`core/stmt.rs` + `infer_stmt` dispatch).

## What changed per file

- `src/typeck/core/unpack.rs` (new): `display_skolem`, `find_escaped_skolem`,
  `find_escaped_skolem_in_dim`, and `infer_unpack` (Skolem minting for `D`/`Dev`/dimension
  symbols, witness bindings, four-channel escape check: block value, `return` target, outer
  lexical bindings, immediate returns). The generic-argument kind predicates moved to a single
  definition in `call_generic.rs` and are imported here.
- `src/typeck/core/stmt.rs` (new): `infer_callable_body`, `infer_impl_def`, `infer_trait_def`,
  `infer_return`, `infer_assign`, `infer_place_type`, `infer_place_indexes`, `infer_while`,
  `infer_loop`, `loop_element_type`, and `check_struct_field_metadata` (duplicate fields, `@tag`
  validation, field default compatibility).
- `src/typeck/core/infer.rs`: `infer_stmt` now covers every `HirStmtKind` (Block, Let, Expr,
  FnDef, Public, Return, Assign, ImplDef, TraitDef, While, Loop, StructDef, KernelDef, MacroDef,
  NoGrad, Defer, Parallel, Worker, Transaction, Eval, Aggregate, Select, and the declaration/no-op
  variants) with no wildcard arm; `Unpack` dispatch added.
- `src/typeck/core/check.rs`: `Unpack` joins the infer-then-constrain check group.
- `src/typeck/core/env.rs`: `bindings_in_outer_scopes(depth)` snapshot for the escape check.
- `src/typeck/core/mod.rs`: module registrations.
- `src/typeck/lint/any_census.json` + `tests/any_policy.rs`: 3 new `explicit_contract` entries in
  `unpack.rs` (explicit dynamic dtype/device/scrutinee); live totals 366 → 369 occurrences,
  54 → 55 files; `rule_gap` unchanged.
- `tests/bidirectional_typeck.rs`: new test
  `core_rejects_unpack_skolem_escape_and_checks_statements`.
- `tests/frontend_rewrite_test_migration.{json,rs}`: `added` entry; `EXPECTED_NEW_PASSED`
  2806 → 2807.

## Validation

- `cargo fmt --all -- --check`: clean; `cargo check --all-targets`: clean.
- lib 561, bidirectional_typeck 30, any_policy 16, core_architecture_guard 44,
  frontend_rewrite_test_migration 8, pub_fn_zero_ref_census 4 — all pass.

## Plan-vs-tree conflict ruled on

The plan's P6-9 test source used `unpack d as <D, S, V>(t) { t }`. The tree grammar is
`unpack <expr> as <var>: Tensor<D, [S], Dev> { body } [else { fallback }]`; the test uses the tree
grammar and asserts the same escape rejection plus the statement coverage.

