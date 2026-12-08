# Task R2-6 Report — Dict Indexing, Unknown Methods, Positive Dimensions

## Status

DONE_WITH_CONCERNS. R2-6, Fix Round 1, and Fix Round 2 are implemented and the complete serialized all-target suite is green. No R2-7 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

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
- `tests/dict_index_nullable.rs` (new): 6 original Contract tests; Fix Round 1 adds 3 Regression tests.
- `tests/negative_dim.rs` (new): 7 original tests (6 Contract, 1 Regression); Fix Round 1 adds 3 Regression tests and 1 Contract test.
- A10 ledger, expected test inventory, and test classification updated for all 21 new passed tests.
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

## New tests and classification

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

All 21 new passed tests are registered as `added`. The file-level classes remain Contract for `tests/dict_index_nullable.rs`, `tests/negative_dim.rs`, and `src/typeck/tensor_rules/tests.rs`. Eight R2-6 tests have explicit Regression overrides: the original `negative_dimension_annotations_fail_at_hir_boundary` regression plus the seven Fix Round 1 defect regressions. `non_empty_arange_forms_remain_accepted` remains Contract.

```text
baseline_passed = 2173
removed = 0
added = 358
new_passed = 2173 - 0 + 358 = 2531
```

`tests/frontend_rewrite_test_migration.rs` expects 358 ledger entries and 2531 passed tests. The original R2-6 full-suite count matched 2523 before Fix Round 1; the final count is recorded below.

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

## Fix Round 1

### Completed findings

- Static integer dimension expressions are evaluated for constructor shapes, `eye`, `arange`, annotations, and `reshape`; known values below 1 are rejected.
- Static float dimensions at or below zero use the same positive-dimension violation instead of bypassing integer-only checks.
- `arange` rejects statically empty positional and named integer/float ranges, equal bounds, and non-positive steps. Named-only `stop` and `start` use the single-bound layout; step-only named calls still validate the step before bounds.
- Nullable union method dispatch no longer skips `Nil`. Known and unknown methods on concrete `V | nil` require explicit narrowing, while guarded non-nil calls remain valid.
- `dict[index]`, effect-row index projection, `dict.get` builtin typing, and the method registry now share `rules::builtins::dict_index_type`. The canonical rule collapses redundant `Any | nil` to `Any`, preserving the explicit dynamic JSON boundary without weakening concrete optional checks.
- Existing concrete optional callsites in `std/net/http.mora`, `examples/ml_weights_safetensors_gguf.mora`, and affected tests now use explicit nil guards. The zero-extent annotation test asserts the canonical positive-dimension diagnostic.
- `negative_dimension_annotations_fail_at_hir_boundary` has an explicit Regression classification override.
- `v3_28_negative_dim` keeps its Regression classification and canonical-test reason; the stale R2-6 removal condition is removed.

### New passed tests

1. `tests/dict_index_nullable.rs::nullable_dict_receiver_requires_explicit_narrowing`
2. `tests/dict_index_nullable.rs::unknown_methods_on_optional_concrete_members_fail_statically`
3. `tests/dict_index_nullable.rs::dict_index_and_get_share_the_nullable_read_rule`
4. `tests/negative_dim.rs::constant_dimension_expressions_are_evaluated_across_boundaries`
5. `tests/negative_dim.rs::float_dimensions_are_rejected_when_non_positive`
6. `tests/negative_dim.rs::statically_empty_arange_forms_are_rejected`
7. `tests/negative_dim.rs::non_empty_arange_forms_remain_accepted`
8. `src/typeck/tensor_rules/tests.rs::assoc_arange_named_stop_uses_single_bound_layout`

### TDD evidence

`target/r2-6-fix-round-1-red.log` retains the original focused failures for nullable method dispatch, constant/float dimensions, empty `arange`, and named-only `stop` result typing. The resume audit added `Tensor::arange(step=0)` to the empty-range table and appended its authentic failing run before fixing the step-only slot path. It also appended the failing `dict<string, any>.get` expectation before canonicalizing redundant `Any | nil` to `Any`.

### A10 delta

```text
Fix Round 1 added = 8
total added = 350 + 8 = 358
new_passed = 2173 - 0 + 358 = 2531
```

### Focused verification

```text
cargo test --test negative_dim --test dict_index_nullable
11 + 9 passed; 0 failed; 0 ignored

cargo test --lib typeck::tensor_rules::tests
43 passed; 0 failed; 0 ignored

cargo test --test frontend_rewrite_test_migration --test test_classification --test defect_probe_gates --no-fail-fast
28 passed; 0 failed; 1 ignored

cargo test --test p3_tls_and_https --test p4_distributed_and_profiler --test p5_std_nn_llm_and_perf_cli --test p6_bytes_and_byte_scan --test p6_perceus_fbip_reuse --test w4_std_http_and_mcp --no-fail-fast
58 passed; 0 failed; 0 ignored

cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-6-fix-round-1-all-targets.log
exit: 0
summaries: 291
passed: 2531
failed: 0
ignored: 2
expected_passed: 2531
A10: confirmed

git diff --check
PASS
```

## Fix Round 2

### Classification correction

Added explicit Regression overrides for the seven Fix Round 1 tests whose A10 entries declare `added_kind: "regression_test"`:

1. `tests/dict_index_nullable.rs::nullable_dict_receiver_requires_explicit_narrowing`
2. `tests/dict_index_nullable.rs::unknown_methods_on_optional_concrete_members_fail_statically`
3. `tests/dict_index_nullable.rs::dict_index_and_get_share_the_nullable_read_rule`
4. `tests/negative_dim.rs::constant_dimension_expressions_are_evaluated_across_boundaries`
5. `tests/negative_dim.rs::float_dimensions_are_rejected_when_non_positive`
6. `tests/negative_dim.rs::statically_empty_arange_forms_are_rejected`
7. `src/typeck/tensor_rules/tests.rs::assoc_arange_named_stop_uses_single_bound_layout`

The valid-behavior test `tests/negative_dim.rs::non_empty_arange_forms_remain_accepted` remains Contract. The original `negative_dimension_annotations_fail_at_hir_boundary` Regression override is unchanged. No tests were added or removed; the A10 ledger remains at 358 entries and 2531 expected passed tests.

### Verification

```text
cargo test --test dict_index_nullable --test negative_dim --test strong_typing --test type_soundness --test frontend_rewrite_test_migration --test test_classification --test defect_probe_gates --no-fail-fast
7 targets; 87 passed; 0 failed; 1 ignored

cargo test --lib typeck::tensor_rules::tests
43 passed; 0 failed; 0 ignored; 504 filtered out

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-6-fix-round-2-all-targets.log
exit: 0
summaries: 291
passed: 2531
failed: 0
ignored: 2
expected_passed: 2531
A10: confirmed

git diff --check
PASS
```

## Final Acceptance Verdict

Verdict: **APPROVE**. R2-6 acceptance is approved with no open Critical or Important findings. Full-suite baseline: 291 summaries; 2531 passed; 0 failed; 2 ignored.

The stale `docs/decisions/strong-typing-policy.md` exemption is explicitly superseded by the newer Accepted ADR and is non-blocking. Normative-document synchronization remains outside R2-6 and is deferred to the planned R4-4 migration.

## Final Plan Gate and Cleanup

The verdict-only report update was committed as `f8b0dd9a9c4451bd4780b51cbeaeca442868198a` before the gate so the full-mode gate saw a clean worktree. This results append was made after cleanup because the report is tracked.

### Plan gate

- Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/plan_task_gate.ps1 -PlanPath docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md -TaskId R2-6 -ReportPath .superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R2-6-report.md -ReviewVerdict clean -Worktree D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Exit code: `0`
- Result: `PASS`
- Mode: full (`ValidateOnly: False`)
- Gate profile: `pre-R4-4`
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R2-6-gate.log` (entry at `2026-12-08T09:31:55.3941008+00:00`)
- Passed commands: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets -j 1 --no-fail-fast`, and `cargo test --test core_architecture_guard --test agent_context_authority`.
- Full-suite result: 291 summaries; 2531 passed; 0 failed; 2 ignored.
- Architecture guard result: 2 summaries; 12 passed; 0 failed; 0 ignored.

### Cleanup

- Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/clean_build_artifacts.ps1 -Worktree D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Exit code: `0`
- Result: removed `19454` files, `11.4 GiB` total.
- `target/` is absent after cleanup; the preserved gate log remains present.
- Cleanup log: `.superpowers/sdd/cleanup.log` (entry at `2026-12-08T09:32:54.7185551+00:00`).

No push, merge, or main-checkout modification was performed. R2-7 and later tasks were not started.
