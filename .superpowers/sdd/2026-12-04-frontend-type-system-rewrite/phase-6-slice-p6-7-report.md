# Phase 6 — Slice P6-7 Report

## Scope

Full call resolution (`core/call.rs`, `core/call_builtin.rs`, `core/call_generic.rs`) and unified
method/trait/tensor/kernel dispatch (`core/method_dispatch.rs`) ported into `typeck::core`.

## What changed per file

- `src/typeck/core/prelude.rs` (new): single spelling of the checker's shared import vocabulary
  (HIR node types, type model, tensor rules, effects rules, solver error/solver helpers). Re-exports
  only, so the single owner of each rule is unchanged.
- `src/typeck/core/mod.rs`: declares `call`, `call_builtin`, `call_generic`, `method_dispatch`,
  `prelude`; adds `Binding`, `CallableKind`, `DispatchResult`; `bind_current`/`bind_base` now take a
  `Binding`; adds `Checker::lookup` (owned binding clone) and `Checker::infer_or_recover`;
  `record_field_resolution` records `MethodOwner::Inherent` for declared struct fields.
- `src/typeck/core/call.rs` (new): direct calls for every `HirCallee` form (`Name`, `GenericName`,
  `Var`, `Method`, `Evaluated`, `Builtin`), named-argument slot alignment and default parameters,
  struct/enum constructors, nominal associated calls, bidirectional `check_call` (constrain the
  resolved result against the expected type), `fresh_unresolved_tensor` (fresh dtype/rank/device
  metavariables instead of `Tensor<any, _, any>`), `callee_effect_row`, `is_result_like_enum`.
- `src/typeck/core/call_builtin.rs` (new): builtin function call signatures, AD/resource builtins,
  memory-pool quota checks. `try_call` now returns `result<f_ret, string>` (real rule, no `any`),
  and the derivative/trace result match is exhaustive (no `_ => Type::Any`).
- `src/typeck/core/call_generic.rs` (new): generic-argument kind predicates, `validate_generic_arg_kinds`,
  `validate_type_annotation_kinds`, `infer_generic_fn_call`, `infer_dyn_tensor_pack`, static
  dtype/device provenance, `infer_tensor_assoc_call`, and `substitute_type_params_preserving`.
- `src/typeck/core/method_dispatch.rs` (new): the dispatch chain (inherent → trait impl → trait default →
  `TraitMethodTable` → builtin/ext/net methods → tensor rules → kernel launch), method/field/trait
  evidence recording, cast-method conclusions, the single explicit-`any` receiver rule.
- `src/typeck/core/infer.rs`: `Call` goes through `infer_direct_call` + `record_call_cast`; `MethodCall`
  goes through `infer_method_call`; the stub `infer_call`/`check_call`/`ensure_callable` are deleted.
- `src/typeck/core/check.rs`: `MethodCall` is checked via infer + subtype.
- `src/typeck/core/prescan.rs`, `signature.rs`: bind through `Binding`.
- `src/typeck/lint/any_census.json` + `tests/any_policy.rs`: 21 new reviewed `explicit_contract`
  occurrences (recognizing the user-written dynamic boundary) recorded; live totals 340 → 361
  occurrences, 48 → 52 files. `rule_gap` count unchanged (no reclassification).
- `tests/bidirectional_typeck.rs`: new test
  `core_resolves_named_default_generic_and_trait_method_calls`; `unsupported_hir_fails_closed` body
  restated on an unknown method of a closed receiver and a receiverless legacy callee target (name
  kept, so the A10 ledger arithmetic is unchanged).
- `tests/frontend_rewrite_test_migration.{json,rs}`: `added` entry for the new test;
  `EXPECTED_NEW_PASSED` 2804 → 2805 (`2173 - 34 + 666`).

## Red/Green

- Red: before the port, `check_call` rejected named args / non-`Var|Name|Evaluated` callees and
  `MethodCall` was `UnsupportedHir`; the P6-7 test exercises named args, defaults, trait impl method
  dispatch and `Ok(n)`.
- Green: `cargo test --lib --test bidirectional_typeck` → lib 561 passed, bidirectional_typeck 28 passed.

## Validation

- `cargo fmt --all -- --check`: clean.
- `cargo check --all-targets`: clean.
- Focused guards: bidirectional_typeck 28, any_policy 16, core_architecture_guard 44,
  frontend_rewrite_test_migration 8, pub_fn_zero_ref_census 4; lib 561.
- `cargo clippy --all-targets --all-features -- -D warnings`: still fails only on the planned
  dead-code set owned by P6-8..P6-11 (no other lint).

## Plan-vs-tree conflicts ruled on

1. The plan lists one `core/call.rs` (<1300 eff lines). The ported call logic plus builtin and
   generic/tensor call forms are ~1750 effective lines, so it is split into `call.rs`,
   `call_builtin.rs`, `call_generic.rs` (each well under the 2000-line guard).
2. The plan's P6-7 test (named args, defaults, trait method, `Ok`) required `HirCallee::Var` and
   `HirCallee::Method` handling that the ported code did not have; `Var` now resolves through the
   lexical binding (polymorphic `let` bindings work), `Method` fails closed.
3. `Type::any_tensor()` fabrications in the ported dispatch were replaced by
   `fresh_unresolved_tensor()` (fresh dtype/shape/device metavariables) and the missing ambient
   random signature now yields a fresh metavariable. No new `rule_gap` entries were added.

