# Task R2-6 Report — Dict Indexing, Unknown Methods, Positive Dimensions

## Status

DONE_WITH_CONCERNS. R2-6 is implemented and the complete serialized all-target suite is green. No R2-7 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

The only concern is documentary: `docs/decisions/strong-typing-policy.md` still contains the pre-rewrite dict unknown-method exemption. The Accepted `docs/decisions/frontend-type-system-rewrite.md` §6.5 explicitly supersedes that exemption; this task follows the newer Accepted ADR. Normative-document synchronization remains outside the R2-6 file scope.

## Scope

Implemented the R2-6 soundness rules and migrated affected callsites:

- `src/typeck/rules/builtins.rs` (new): dict indexing and dynamic-key boundary rules.
- `src/typeck/rules/mod.rs`: registers the built-in rule module.
- `src/typeck/hir_hm/expr/mod.rs`: dict index inference returns `V | nil`.
- `src/typeck/hir_hm/effect_row.rs`: effect-row receiver projection uses the same nullable dict index type.
- `src/typeck/hir_hm/type_util.rs`: static-key dicts have closed method sets.
- `src/typeck/hir_hm/tests.rs`: updated dict index and closed-method boundary expectations.
- `src/typeck/tensor_rules/{dim,assoc,method,rule}.rs`: positive-dimension validation and diagnostics.
- `tests/dict_index_nullable.rs` (new): 6 Contract tests.
- `tests/negative_dim.rs` (new): 7 Contract tests.
- A10 ledger, expected test inventory, and test classification updated for all 13 new passed tests.
- Affected std libraries, fixtures, and tests migrated to explicit optional handling or explicit dynamic dict-key dispatch.
- Defect probes `p9_unknownmethod`, `v3_01_dict_any`, `v3_24_dict_missing_key_type`, and `v3_31_dict_index_static_type` updated to the new contracts.

## Rule ownership

### Dict rules

`src/typeck/rules/builtins.rs` owns two pure rules:

- `dict_index_type(V)` returns `Union(V, Nil)`, matching `dict.get`.
- `dict_has_closed_method_set(K)` is true unless `K` is explicitly dynamic.

The dynamic key boundary accepts only:

- `Type::Any`; or
- the empty-union spelling produced by nested `any` type hints.

A static value type does not open key dispatch: `dict<string, any>` still rejects unknown methods. Only an explicitly dynamic key type such as `dict<any, any>` retains runtime key-name dispatch.

HIR inference and effect-row receiver projection both call the same dict index rule. The existing method-dispatch diagnostic path now applies to static-key dicts and lists the built-in method names.

Diagnostic shape:

```text
Type mismatch: expected known method on 'dict<string, int>', got unknown method '.bogus()'; available methods: get, json, keys, len, remove, set, values
```

### Positive-dimension rules

`src/typeck/tensor_rules/dim.rs` owns the positive-dimension predicate and `RuleViolation::NonPositiveDimension`. The rule is consumed by:

- constructor shape arguments in `assoc.rs` (`zeros`, `ones`, `randn`, `rand`, `full`, `from_bytes`);
- nested-list shapes for `tensor` / `from_list`;
- `eye` dimensions and statically computed `arange` lengths;
- `reshape` target dimensions in `method.rs`.

Symbolic and runtime dimensions remain open. Known dimensions below 1 are rejected before result-type synthesis or runtime fallback.

Diagnostic shape:

```text
Type mismatch: expected positive tensor dimension (>= 1), got dimension 0
```

Negative values use the same diagnostic with the concrete negative value.

## Callsite migration

- Closure-valued dicts used for key-name method dispatch are now explicitly typed `dict<any, any>`.
- Dict indexing consumers use optional annotations, non-nil guards, `match`, or `.get` with explicit missing-key handling.
- Test statistics/report dictionaries use `.get` plus explicit assertions instead of treating missing keys as present.
- `std/nn/safetensors.mora` and `std/nn/gguf.mora` use `.get` and return explicit errors for missing tensor entries.
- `std/nn/layers.mora` uses a checked state-dict accessor that asserts on missing required tensors.
- The directly affected E2E, closure, optimizer, profiler, tensor, and std tests were migrated without preserving unsound bare-`V` expectations.
- `v3_31_dict_index_static_type` remains Characterization because the ADR-superseded probe guard requires it; the normative Optional(V) contracts live in `tests/dict_index_nullable.rs`.

## New Contract tests

`tests/dict_index_nullable.rs`:

1. `dict_index_is_nullable_and_invalid_dimensions_are_static_errors`
2. `dict_index_is_optional_for_representative_key_and_value_types`
3. `dict_index_annotation_requires_optional_value`
4. `unknown_dict_method_is_rejected_with_available_method_guidance`
5. `explicitly_dynamic_dict_key_dispatch_still_runs`
6. `static_dict_value_any_does_not_enable_key_dispatch`

`tests/negative_dim.rs`:

1. `negative_and_zero_constructor_dimensions_are_static_errors`
2. `positive_constructor_dimensions_remain_accepted`
3. `zero_dimension_annotations_are_static_errors`
4. `negative_dimension_annotations_fail_at_hir_boundary`
5. `reshape_rejects_non_positive_target_dimensions`
6. `dynamic_dimensions_are_not_rejected_statically`
7. `tensor_rule_never_synthesizes_a_zero_dimension_shape`

The tests exercise real CST/HIR lowering, HIR inference, pipeline typechecking, the pure tensor-rule boundary, and VM execution for dynamic dict dispatch.

## TDD evidence

`target/r2-6-red.log` retains the authentic pre-implementation focused run:

```text
dict_index_nullable: 1 passed; 5 failed; 0 ignored
negative_dim:         4 passed; 3 failed; 0 ignored
total:               5 passed; 8 failed; 0 ignored
```

The failures observed were the intended holes: bare `V` dict indexing, missing nullable-annotation rejection, missing unknown-method diagnostics, missing dynamic-key boundary enforcement, accepted non-positive constructor dimensions, and missing reshape/rule rejection.

## A10 accounting

All 13 new passed tests are registered as `added`; both new files are classified as Contract.

```text
baseline_passed = 2173
removed = 0
added = 350
new_passed = 2173 - 0 + 350 = 2523
```

`tests/frontend_rewrite_test_migration.rs` expects 350 ledger entries and 2523 passed tests. The A10 ledger and classification guards pass, and the full-suite count matches exactly.

## Verification

```text
cargo test --test dict_index_nullable --test negative_dim --test strong_typing --test type_soundness
log: target/r2-6-required-focused.log
4 targets; 52 passed; 0 failed; 0 ignored

cargo test --lib typeck::tensor_rules::tests
42 passed; 0 failed; 0 ignored

cargo test --test defect_probe_gates --no-fail-fast
17 passed; 0 failed; 1 ignored

cargo test --test frontend_rewrite_test_migration --test test_classification --no-fail-fast
11 passed; 0 failed; 0 ignored

cargo test --test std_library_conformance --test p3_std_nn_weights --test p6_dtype_device_generics_and_unpack --test p6_perceus_fbip_reuse --test p6_struct_layout_and_result --test p6_symbolic_dag_autodiff --no-fail-fast
6 targets; 60 passed; 0 failed; 0 ignored

cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-6-all-targets.log
exit: 0
summaries: 291
passed: 2523
failed: 0
ignored: 2
expected_passed: 2523
A10: confirmed

git diff --check
PASS
```

## Concerns

- `docs/decisions/strong-typing-policy.md` still describes the old dict unknown-method exemption. The newer Accepted frontend rewrite ADR supersedes it; the stale normative text should be synchronized during the planned normative-document migration. No implementation or test concern remains.
