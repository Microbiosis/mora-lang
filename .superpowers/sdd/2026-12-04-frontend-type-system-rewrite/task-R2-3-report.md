# Task R2-3 Report — Lower from Structured Type Conclusions

## Status

DONE. `lower_typed` now explicitly consumes `TypeckResults`, fails closed on missing or inconsistent required conclusions, and all callsites are migrated without a compatibility shim.

Base HEAD: `06669ca95ffd6e1d344f4cd61c6a6c6b58ad2aaa`

## Implementation

- `src/mir/control/lower/mod.rs`
  - `lower_typed(typed: &TypedHirProgram, results: &TypeckResults)` is the only standard entrypoint.
  - `lower_typed_with_dyn_globals(typed, results, dyn_names)` uses the same conclusion-driven constructor and verifier.
- `src/mir/control/lower/state.rs`
  - `ProgramLowerer` borrows the neutral result contract for the whole lowering session.
  - Added node-scoped conclusion validation, declaration-scoped method effect validation, dynamic-dispatch boundary classification, and structured internal error formatting.
  - Literal emission now uses `ConstantConclusion` instead of re-deriving `ControlConst` from `Literal`.
- `src/mir/control/lower/expr.rs`
  - Method calls consume resolution evidence to select `ModuleCall` versus `MethodCall` and to derive struct field projection.
  - `DynTrait` consumes its checked cast target for `MakeDynTrait`.
  - Spawn method targets validate the same method/trait evidence.
- `src/mir/control/lower/stmt.rs`
  - Every `ImplDef` method requires its `method_effect_rows` entry before its body is lowered.
- `src/mir/control/lower/{pattern,unpack}.rs`
  - Mechanical lifetime migration for the result-borrowing `ProgramLowerer`.
- Directly affected callsites and support:
  - `src/pipeline.rs`: imported modules, main compilation, and eval pass `typed.results()` explicitly; eval populates elaboration-owned conclusions before lowering.
  - `src/test_support.rs`: lenient test lowering populates the same conclusions and passes results explicitly.
  - `src/typeck/elaborate.rs`: `populate_result_tables` is crate-visible so eval/test support use the single elaboration owner.
  - `src/hir/typed.rs`, `src/common/results.rs`: crate-private test hooks allow integration tests to clear one conclusion table without making the production contract mutable.
  - `tests/lowering_new_path.rs`: uses the real elaboration boundary and the new signature.
  - `tests/core_architecture_guard.rs`, `docs/core-kernel-contract.md`, `docs/tree_architecture_design_plan.md`: locked signature and source location updated.

No R2-4 numeric `as` semantics or later-task implementation was added.

## Conclusion-consumption inventory

| Conclusion | Lowering consumer | Required where | Fail-closed check |
|---|---|---|---|
| `expr_types` | `ProgramLowerer::validate_expr` | Every lowered expression node | Missing type is an internal error with node/span context. |
| `method_resolutions` | Method-call validation and `push_method_call` | Statically closed receiver method sets | Missing resolution, method-name mismatch, or incompatible receiver is rejected. Explicit dynamic receiver boundaries retain runtime dispatch. |
| `trait_resolutions` | Trait-owner method validation | `MethodOwner::Trait` | Missing evidence or trait/method/receiver mismatch is rejected. |
| `cast_conclusions` | Cast validation and `DynTrait` lowering | Every `DynTrait`; method/free-function casts when recorded | `DynTrait` requires `CastKind::DynTrait`; source/target must match checked expression types; the checked target drives `MakeDynTrait`. |
| `tensor_witnesses` | Tensor expression validation | Every expression whose checked type is `Type::Tensor` | Missing witness or dtype/shape/device mismatch is rejected. |
| `expr_effects` | Method/perform/handle validation | `MethodCall`, `Perform`, `Handle` | Missing row is rejected with node context. |
| `method_effect_rows` | `ImplDef` method lowering | Every impl method body | Missing row reports the full declaration key and source span. |
| `constant_conclusions` | Literal validation and emission | Every literal expression | Missing value/type conclusion or literal mismatch is rejected; emission uses the conclusion value. |

### Dynamic dispatch boundary

Method resolution is not required for receiver types that the checker explicitly treats as open/runtime-dispatched: `Any`, `Unknown`, `Error`, type variables, numeric scalars, `Dict`, `DynTensor`, trait objects, and unions containing an open member. This preserves existing dynamic semantics while ensuring closed receivers (nominal structs, strings, containers with checked method sets, builtin modules, etc.) cannot fall back to name guessing.

## Fail-closed error design

Errors use the existing structured `MoraError::Other` variant with a stable internal-error payload:

```text
internal error: lowering requires `<table>` conclusion for node #<id> at line <n> column <n>: <detail>
internal error: lowering found inconsistent `<table>` conclusion for node #<id> at line <n> column <n>: <detail>
internal error: lowering requires `method_effect_rows` conclusion for declaration `impl<...>::<method>` at line <n> column <n>
```

The payload identifies the missing/inconsistent table, node identity, source position, and declaration when applicable. Lowering never calls type inference and never uses a method/module name to replace absent resolution evidence.

## TDD evidence

`tests/lowering_typed_results.rs` was written before production changes using only real `HirProgram`/`HirExpr` constructors and the existing elaboration/inference boundary. The first run failed for the intended missing API:

```text
error[E0061]: lower_typed takes 1 argument but 2 were supplied
error[E0425]: cannot find function clear_lowering_conclusion in mora::test_support
```

After implementation, the target passed 10/10. The tests also exposed and guided migration of eval/lenient paths that had not populated elaboration-owned constant/tensor conclusions, and preservation of explicit dynamic method-dispatch boundaries.

## New Contract tests

1. `resolved_method_call_uses_resolution_evidence_and_preserves_behavior`
2. `clearing_method_resolutions_fails_closed_without_name_fallback`
3. `module_method_name_does_not_replace_a_missing_resolution`
4. `missing_trait_resolution_fails_closed`
5. `missing_dyn_trait_cast_conclusion_fails_closed`
6. `missing_tensor_witness_fails_closed`
7. `missing_expression_effect_row_fails_closed`
8. `missing_constant_conclusion_fails_closed`
9. `missing_method_effect_row_reports_the_declaration`
10. `valid_specialized_conclusions_lower_and_dynamic_entrypoint_is_equivalent`

`tests/lowering_typed_results.rs` is classified as Contract.

## A10 accounting

All ten new passed tests are registered as `added`; the new file is classified as Contract.

```text
baseline_passed = 2173
removed = 0
added = 274
new_passed = 2173 - 0 + 274 = 2447
```

`tests/frontend_rewrite_test_migration.rs` expects 274 ledger entries and 2447 passed tests.

## Verification

```text
cargo test --test lowering_typed_results --test opt_soundness --test conformance_matrix
14 passed; 0 failed; 0 ignored

cargo test --lib mir::control
16 passed; 0 failed; 0 ignored

cargo test --test lowering_new_path
25 passed; 0 failed; 0 ignored

cargo test --test pipeline_e2e
22 passed; 0 failed; 0 ignored

cargo test --test core_architecture_guard
8 passed; 0 failed; 0 ignored

cargo test --test frontend_rewrite_test_migration --test test_classification
11 passed; 0 failed; 0 ignored

cargo test --test strong_typing --test typeck_results_contract
33 passed; 0 failed; 0 ignored

cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-3-all-targets.log
exit: 0
summaries: 287
passed: 2447
failed: 0
ignored: 2
expected_passed: 2447
A10: confirmed

git diff --check
PASS
```

The first complete all-target run found one existing CLI expectation that treated an unknown module method as a runtime error. R2-3 correctly rejects the missing method resolution at compile time; `tests/exec_parallel_arity_and_validation.rs` now asserts exit 2 and checks the structured `PipelineError::Other` payload. The final complete serialized suite is green.

## Scope notes

- Current HIR has no dedicated numeric `as` expression node. `DynTrait` casts therefore fail closed when their conclusion is absent; method/free-function cast conclusions are validated whenever the checker records them. Numeric `as` result semantics and conversion lint remain R2-4.
- Pattern literals have no `NodeId` and no pattern-conclusion table in the current neutral contract; expression literal lowering is conclusion-driven, while pattern compilation retains its existing syntactic matching representation.
- No push, merge, or main-checkout modification was performed.
