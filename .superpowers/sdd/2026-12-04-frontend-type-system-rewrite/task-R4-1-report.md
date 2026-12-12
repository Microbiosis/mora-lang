# Task R4-1 Report — Complete Tensor/DType/Shape/Device Rules

## Status

**DONE.** Tensor/DType/Shape/Device rules now have a dedicated public domain owner, checked tensor witnesses emit typed lowering plans, and MIR lowering consumes and validates both witness and plan evidence fail-closed.

Base HEAD: `ace66a992dd3b8e9d1ec9f5d30e15705adbc4b5e`.

No R4-2 or later task was implemented. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Scope and ownership

- Added `src/typeck/rules/tensor.rs` as the only public Tensor/DType/Shape/Device domain entrypoint.
- Kept the accepted type-layer shape algebra home in `src/typeck/tensor_rules/**`, as required by `ADR-runtime-value-shape`; `rules::tensor` re-exports and orchestrates those rules instead of creating a second algebra implementation.
- Migrated inference, module-method rules, annotation validation, and tests from the former public `typeck::tensor_rules` path to `typeck::rules::tensor`.
- Left value-layer runtime shape code untouched.
- Added neutral `TensorLoweringOperation` / `TensorLoweringPlan` conclusions and the `tensor_lowering_plans` `TypeckResults` table.
- Elaboration emits one plan for every tensor-valued expression from its checked type, tensor witness, and HIR operation.
- MIR lowering requires both `tensor_witnesses` and `tensor_lowering_plans`, validates metadata/operation consistency, reuses binary operators and method names from the checked plan, and rejects missing or tampered evidence with structured internal errors.

## Semantics and evidence completed

- Positive static dimension validation for constructors and reshape.
- DType compatibility and floating-point-only method checks.
- Device compatibility, including cross-device arithmetic and matmul rejection.
- Static matmul shape/dtype/device inference and typed plan emission.
- Deterministic dtype/device-sensitive tensor method dispatch through checked method resolutions.
- Witness/plan production and MIR consumption.
- Fail-closed lowering for missing witnesses, missing plans, tampered witness metadata, and tampered plan operations.

## Tests, classification, and A10

`tests/tensor_rules_v2.rs` adds 10 Contract tests:

- `tensor_rule_owner_is_the_only_public_domain_entrypoint`
- `tensor_rules_reject_non_positive_static_dimensions`
- `tensor_rules_reject_cross_device_arithmetic_and_matmul`
- `tensor_matmul_infers_static_shape_dtype_device_and_plan`
- `tensor_method_dispatch_is_dtype_and_device_sensitive`
- `tensor_witness_and_lowering_plan_are_produced_and_consumed`
- `missing_tensor_witness_fails_closed_in_lowering`
- `missing_tensor_lowering_plan_fails_closed_in_lowering`
- `tampered_tensor_witness_fails_closed_in_lowering`
- `tampered_tensor_lowering_plan_fails_closed_in_lowering`

`tests/test_classification.json` registers the new file as Contract. The A10 ledger now contains 536 entries: 498 additions, 34 removals, and 4 count-neutral semantic replacements. All 10 new tests are registered, and the exact addition list matches 498/498 entries.

```text
baseline_passed = 2173
removed         = 34
added           = 498
new_passed      = 2173 - 34 + 498 = 2637
```

The Any census received only line-reference refreshes caused by moved code; it remains 369 occurrences across 53 files with the fixed baseline unchanged at 354 occurrences across 46 files.

## Verification

RED evidence was retained before implementation:

```text
cargo test --test tensor_rules_v2 --no-fail-fast
log: target/r4-1-red.log
result: compilation failed on the missing tensor lowering plan API and test-support mutation hooks
```

Required focused tensor/GPU-boundary matrix:

```text
cargo test --test tensor_rules_v2 --test p6_tensor_indexing_and_rope --test p6_dtype_device_generics_and_unpack --test stage3b_tensor_and_static_checks
log: target/r4-1-focused.log
exit code: 0
passed: 34   (10 tensor_rules_v2 + 5 p6_tensor_indexing_and_rope + 6 p6_dtype_device_generics_and_unpack + 13 stage3b_tensor_and_static_checks)
failed: 0
ignored: 0
```

Focused A10/classification/TypeckResults/Any-policy guards:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification --test typeck_results_contract --test any_policy
log: target/r4-1-guards.log
exit code: 0
passed: 42   (7 migration ledger + 4 classification + 16 typeck results + 15 Any policy)
failed: 0
ignored: 0
```

Full serialized all-target suite:

```text
cargo test --all-targets -j 1 --no-fail-fast
log: target/r4-1-all-targets.log
exit code: 0
result blocks: 296
passed: 2637
failed: 0
ignored: 2
measured: 0
filtered: 0
```

Final static gates:

```text
cargo fmt --all -- --check
PASS
log: target/r4-1-fmt.log

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r4-1-clippy.log

git diff --check
PASS
log: target/r4-1-diff-check.log
```

## Concerns

None.

## Final acceptance

- Final verdict: **APPROVE / clean**
- Final HEAD: `2ec2b292d80bb774211410d3bd2f296a50d20182`
- Serialized full suite: 296 result blocks, 2637 passed, 0 failed, 2 ignored
- Final re-review: `task-R4-1-rereview.md`

## Final gate and cleanup

- Final plan gate: **PASS**, exit code `0`, review verdict `clean`.
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-1-gate.log`.
- Cleanup: **PASS**, exit code `0`; removed 20018 files, 13.8 GiB total.
- Cleanup log: `.superpowers/sdd/cleanup.log`.
- Cleanup note: the first attempt exited `101` because `target/CACHEDIR.TAG` was missing; the standard Cargo cache-directory tag was restored and the cleanup script was rerun successfully. `target/` is absent.
