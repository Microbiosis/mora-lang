# Phase 6 Slice P6-17 Report — Close G5 Any rule_gap entries

- Branch/worktree: `p6/stage-d2` at `D:/Github/mora-p6-d2` (base `f4397063`)
- Commit subject: `fix(typeck): close final 55 G5 Any rule_gaps and lock rule_gap == 0 permanently`

## Files changed

- `src/common/builtins/tables.rs` — added private `rigid`/`forall` scheme helpers and exact runtime TLS config union `dict<string, string | bool | list<string> | nil>`; converted `compose`, `partial`, `channel`, `tensor`, `grad`, `value_and_grad`, `jvp`, `trace_dag`, `trace_value_and_grad_dag`, `Ok`, `Err`, `try_call` to `Type::ForAll` rigid schemes; deleted dead callable `math`/`stats`/`linalg` marker entries.
- `src/typeck/methods/mod.rs` — `curry`/`deref` return types mint fresh inference variables instead of `Any`.
- `src/typeck/methods/registry/methods.rs` — `list.{map,filter,reduce}` callbacks as `ForAll F`; `dict.json`/`string.json` delegate to `builtin_methods::json_result_type()`; `ComputeDag.run/run_multi/run_profiled` inputs, `on_pressure` callbacks, `TraceProfiler.record` args, tensor `fill_/add_/mul_` RHS as rigid schemes; exact runtime unions for `autodiff`/`autodiff_checkpointed`, `cost_report`, `run_profiled`, `profiler.events`/`summary`; exact `index_select` indices and `reshape` shapes; scalar `to_dtype`/`to` uses `dtype_method_result(None)`.
- `src/typeck/ext_methods/{mod,resource,runtime}.rs`, `src/typeck/ext_methods/tests.rs` — exported the exact runtime dict/list types for `cost_report`, `run_profiled`, `TraceProfiler.events`, `TraceProfiler.summary` (drops 8 explicit records whose `Any` values were replaced with finite unions); updated unit expectations.
- `src/typeck/builtin_methods/mod.rs` — re-exported `dict::json_result_type` as the single JSON interop boundary.
- `src/typeck/hir_hm/expr/call.rs` — instantiate `ForAll` builtin parameters and return schemes per call site.
- `src/typeck/hir_hm/effect_row.rs` — spawn receiver uses the recorded expression type, otherwise `TaskHandle<Unknown>` at declaration layer.
- `src/typeck/hir_hm/env.rs` — imported trait default receivers use `TraitObject<Def>`; `random.rand_choice`/`random.shuffle` ambient effect signatures are polymorphic `list<'T> -> 'T` / `list<'T>`; added private `rigid_t`/`list_of_rigid_t`.
- `src/typeck/hir_hm/expr/builtin.rs` — unreachable non-derivative fallback returns `Unknown`.
- `src/typeck/hir_hm/expr/control.rs` — spawn of `Task/Closure/Builtin` yields a fresh result variable; `perform`/`handle` instantiate effect signatures per use site.
- `src/typeck/hir_hm/expr/mod.rs` — unary trait-object overload yields a fresh result variable; `Tensor::cat` list-literal recorded type folds `promote_list_elem` (heterogeneous tensors widen to `DynTensor`); embedding/rope `NotApplicable` fallbacks return `Unknown`; dynamic-size `Tensor::*` fallback returns unranked `Tensor<fresh dtype, Unranked, fresh device>`.
- `src/typeck/hir_hm/method_dispatch.rs` — missing random effect signature and explicit-`any` receivers return fresh metavariables; random method signatures instantiate their effect scheme.
- `src/typeck/hir_hm/signature.rs` — unannotated trait/impl dispatch params and returns use `Unknown` instead of `Any` (work types already used fresh metavariables).
- `src/typeck/solver/mod.rs` — added `EffectSignature::instantiate(&mut HMInference)` (crate-private) to instantiate rigid signature variables into fresh metavariables with shared mapping.
- `src/typeck/lint/any_census.json` — removed all 70 `rule_gap` entries (72 occurrences) and 8 satisfied explicit records; relocated all remaining explicit records to live lines/snippets after formatting.
- `tests/any_policy.rs` — flipped the permanent assertion to `rule_gap == 0`; updated total occurrences 302 → 222, files 45 → 42, explicit-contract coordinates; density-lint census assertion now expects empty diagnostics on a zero-`rule_gap` census.
- `tests/signature_parity.rs` — outer-constructor check peels `Type::ForAll` binders before comparing with runtime constructor names.
- `tests/common_builtins.rs` — removed deleted `math`/`stats`/`linalg` entries from the expected builtin list.

## Red/green evidence

- Red (pre-existing from prior session): `tests/any_policy.rs` asserted `rule_gap == 0` and failed against the 70 remaining groups; `signature_parity` failed on the new `ForAll` schemes (`forall` vs `list`/`result`/`channel`/`dict`).
- Green: `cargo test --test any_policy` 17 passed; `signature_parity` 7 passed; `core_architecture_guard` 44 passed; `pub_fn_zero_ref_census` 4 passed; `frontend_rewrite_test_migration` 8 passed; focused method/builtin/TLS/cost-model/profiler/tensor tests passed.

## Census & ledger before/after

| Metric | Before P6-17 | After P6-17 | Derivation |
|---|---:|---:|---|
| Ledger entries | 279 | 201 | -70 `rule_gap` entries -8 satisfied explicit records |
| Tracked occurrences | 302 | 222 | -72 `rule_gap` occurrences -8 explicit `Any` occurrences |
| Files with occurrences | 45 | 42 | `hir_hm/env.rs`, `hir_hm/signature.rs`, `methods/mod.rs` now have zero occurrences |
| `rule_gap` entries | 70 | **0** | 48 G5 + 22 `hir_hm` closed with real rules |
| `rule_gap` occurrences | 72 | **0** | permanent `any_policy` assertion |
| `explicit_contract` entries | 209 | 201 | -4 tightened runtime-report types x2 file/test pairs |
| `explicit_contract` occurrences | 230 | 222 | same -8 occurrences |

Baseline metadata unchanged (354 occurrences / 46 files). `rule_gap == 0` across the whole `src/` tree, including all 22 `hir_hm` groups, closed without reclassification.

## Validation

- `cargo fmt --all -- --check` → exit 0
- `cargo check --all-targets` → exit 0
- `cargo clippy --all-targets --all-features -- -D warnings` → exit 0
- `cargo test --lib typeck::` → 288 passed
- `cargo test --test any_policy --test core_architecture_guard --test pub_fn_zero_ref_census --test frontend_rewrite_test_migration --test common_builtins --test signature_parity --test std_library_conformance --test p3_std_nn_weights --test tensor_rules_v2 --test conformance_matrix` → all passed
- `cargo test --test signature_parity --test trait_effect_v2 --test hir_hm_effects --test hir_hm_family6 --test frontend_gaps --test p6_tensor_indexing_and_rope --test p3_tls_and_https --test p4_cost_model_and_native_jit --test p4_distributed_and_profiler` → all passed
- `cargo test --test signature_parity ...` plus earlier focused signature/method suites (`common_builtins`, `builtin_signature_census`, `functional_builtins_signatures`, `signature_no_over_tightening`, `builtin_registry_consistency`, `dict_set_signature`, `list_method_signatures`, `list_methods`, `builtin_gaps`, `module_method_signatures`, `module_method_groups_single_table`, `module_return_types_match_runtime`, `dict_index_nullable`, `negative_dim`) → all passed

## Deferred to merge (core/** fence)

- `src/typeck/core/**` untouched (Stage B owns it). Deferred to the merge:
  - `core/{call,method_dispatch}.rs` must instantiate `Type::ForAll` builtin/method parameter and return schemes via `HMInference` per call site (same as `hir_hm/expr/call.rs` and `hir_hm/method_dispatch.rs`).
  - `core` effect `perform`/`handle` consumers must call `EffectSignature::instantiate`.
  - `core` method dispatch for explicit-`any` receivers should mint fresh result metavariables rather than `Type::Any`.
- `src/typeck/hir_hm/` remains present on this branch (deleted by Stage B); all its 22 `rule_gap` entries were closed with real rules.

## Plan-vs-tree conflicts and rulings

1. P6-16 already closed 7 synchronized G5 entries, so the live G5 remainder was 48 entries / 50 occurrences; P6-17 closed those plus the 22 `hir_hm` groups (70 entries / 72 occurrences total) to satisfy the tree-wide `rule_gap == 0` assertion.
2. Plan line coordinates were stale after formatter/edits; census was re-bound to live lines/snippets and all `tests/any_policy.rs` explicit-contract coordinates updated.
3. Prior uncommitted edits had already tightened `cost_report`/`run_profiled`/`profiler.events`/`profiler.summary` and their tests, removing 8 explicit-contract `Any` occurrences; those ledger records were removed (not reclassified) and counts updated.
4. `signature_parity` compares outer constructors of runtime values; with polymorphic builtins/methods represented as `Type::ForAll`, the test now peels the binder before comparing. The contract (declared outer shape == runtime shape) is unchanged.
5. `any_policy::default_and_custom_density_limits_emit_l3002_deterministically` previously asserted a tightened config produced warnings from the census's `rule_gap` occurrences; with `rule_gap == 0` the census legitimately emits none, so that assertion now asserts emptiness while direct `AnyDensityConfig::lint` coverage remains.
6. `EffectSignature` gained a crate-private `instantiate` method (one new `pub(crate) fn`, not a `pub fn`), keeping the public API census unchanged; `pub_fn_zero_ref_census` and `core_architecture_guard` pass.
