# Phase 6 Slice P6-16 Report — Close G4 Any rule_gap entries

- Branch/worktree: `p6/stage-d2` at `D:/Github/mora-p6-d2` (base `9b66bd5`)
- Commit subject: `fix(typeck): close 21 G4 Any rule_gap entries in tensor, container, and concurrency methods`

## Files changed

- `src/typeck/builtin_methods/tensor.rs` — module doc rewritten to the precise fresh-variable fallback (the doc line counted as two census occurrences); `to_dtype`/`to_device`/`to` mint fresh `Type::TypeVar(Meta)` / `DeviceType::Var(Meta)` via `&mut HMInference`; `to_list` derives nested `list<` scalar `>` from rank+dtype via `tensor_rules::to_list_type`; `DynTensor.to_list` uses a fresh element metavariable.
- `src/typeck/builtin_methods/dict.rs` — `dict.set` returns `dict<K, V | fresh>`; JSON projection moved to single `json_result_type()` boundary (re-exported in `builtin_methods/mod.rs` for P6-17 `methods.rs` reuse).
- `src/typeck/builtin_methods/list.rs` — `flatten` recursively strips nested list layers and preserves the innermost element type (`pub(crate) fn flattened_element`).
- `src/typeck/builtin_methods/mod.rs` — `builtin_method_type` takes `&mut HMInference`; re-exports `flattened_element` for the dispatch table.
- `src/typeck/builtin_methods/tests.rs`, `src/typeck/ext_methods/tests.rs` — test helpers pass a fresh `HMInference`; expectations updated to fresh metas / nested `to_list` / `flatten` / `set` union; dispatch-parity assertions instantiate `ForAll` schemes before comparison.
- `src/typeck/ext_methods/concurrency.rs`, `src/typeck/ext_methods/mod.rs` — `Context.spawn` fallback returns `TaskHandle<fresh>`; `ext_method_type` takes `&mut HMInference`.
- `src/typeck/tensor_rules/assoc.rs`, `container.rs`, `method.rs`, `mod.rs` — dynamic dtype/device args mint fresh metavariables; `from_bytes` dynamic dtype fresh; `cat_fallback_type` returns `DynTensor` or evidence-preserving `Tensor`, rejects non-tensor list elements; `promote_list_elem` widens mismatched tensors to `DynTensor`; `to_list_type` owns nested list derivation; `tensor_method_rule`/`tensor_assoc_type` accept `&mut HMInference`.
- `src/typeck/methods/module_rules.rs` — threads `&mut HMInference` into `tensor_method_rule` (linalg transpose).
- `src/typeck/methods/registry/methods.rs` — synchronized the dispatch-scheme mirrors of the G4 rules: `list.flatten` return, `dict.set` value/return as `ForAll V2`, `Context.spawn` `ForAll F/T`, `Tensor.to_list` via `to_list_type`, `DynTensor.to_list` as `ForAll T. list<T>`.
- `src/typeck/rules/tensor.rs` — re-exports `to_list_type`.
- `src/typeck/hir_hm/method_dispatch.rs`, `src/typeck/hir_hm/expr/mod.rs` — live single-track caller updates: `resolve_method(&mut self)`, pass `&mut self.hm`, `check_dispatch_method_call`/`method_call_spec` fallback instantiate `ForAll` via `HMInference::instantiate_if_forall`.
- `src/typeck/lint/any_census.json` — 21 G4 + 7 synchronized G5 rule_gap entries removed; relocated lines re-bound; relocated JSON boundary entry preserved as explicit_contract.
- `tests/any_policy.rs` — added `group_g4_tensor_container_and_concurrency_have_zero_rule_gaps`; updated census totals and shifted explicit-contract coordinates.
- `tests/dict_index_nullable.rs`, `tests/negative_dim.rs` — call-site signature updates for `&mut HMInference`.
- `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs` — registered the new test as `added/new_coverage`, `EXPECTED_NEW_PASSED 2798 -> 2799`.

## Red/green evidence

- Red: `cargo test --test any_policy group_g4_tensor_container_and_concurrency_have_zero_rule_gaps` failed listing all 21 G4 rule_gap occurrences (dict.rs:21, list.rs:47, tensor.rs:14 x2/120/153/162/164/168/172/176/178, concurrency.rs:60, assoc.rs:380/612/641, container.rs:103/112, method.rs:367/400/415).
- Green: focused tests pass (see below), including G4 zero-rule-gap test and existing `groups_g2_and_g3_have_zero_rule_gaps`.

## Census & ledger before/after

| Metric | Before P6-16 | After P6-16 | Derivation |
|---|---:|---:|---|
| Ledger entries | 318 | 279 | -21 G4 rule_gap -7 synchronized G5 rule_gap -12 explicit old entries +1 relocated JSON explicit boundary entry = -39 |
| Tracked occurrences | 341 | 302 | 100 rule_gap -> 72 (-21 G4 -7 sync); 241 explicit -> 230 (-11 net: removed doc/test assertion literals; 1 relocated JSON boundary retained) |
| Files with occurrences | 48 | 45 | `builtin_methods/tensor.rs`, `builtin_methods/list.rs`, `ext_methods/concurrency.rs` now have zero `Any` occurrences |
| `rule_gap` entries | 98 | 70 | 98 - 21 G4 - 7 synchronized G5 |
| `rule_gap` occurrences | 100 | 72 | 2 remaining x2-count entries (tables.rs) |
| `explicit_contract` entries | 220 | 209 | -12 removed old literals/relocated old json line +1 new json boundary entry |
| `explicit_contract` occurrences | 241 | 230 | -12 old literals +1 relocated JSON boundary |

Remaining 70 rule_gap entries = 22 in `src/typeck/hir_hm/**` (to close in P6-17 while `hir_hm` still exists in this branch) + 48 G5 entries in `tables.rs`/`methods/mod.rs`/`methods/registry/methods.rs`.

## Validation

- `cargo fmt --all -- --check` → exit 0
- `cargo clippy --all-targets --all-features -- -D warnings` → exit 0
- `cargo test --test any_policy` → 17 passed
- `cargo test --lib typeck::` → 288 passed
- `cargo test --test tensor_rules_v2 --test p6_tensor_indexing_and_rope --test dict_set_signature --test list_method_signatures --test list_methods --test signature_parity --test dict_index_nullable --test negative_dim --test builtin_gaps` → all passed
- `cargo test --test std_library_conformance` → 1 passed (includes `std/nn/gguf.mora`, `std/nn/safetensors.mora`)
- `cargo test --test p3_std_nn_weights` → 3 passed
- `cargo test --test conformance_matrix` → 2 passed
- `cargo test --test core_architecture_guard` → 44 passed
- `cargo test --test pub_fn_zero_ref_census` → 4 passed
- `cargo test --test frontend_rewrite_test_migration` → 8 passed

## Deferred to merge (core/** fence)

- Stage B owns `src/typeck/core/**` and `src/typeck/core/{call,method_dispatch}.rs` do not exist in this branch's `core/` tree yet. Deferred to the merge:
  - pass `&mut HMInference` to `builtin_method_type`, `ext_method_type`, `tensor_assoc_type`, `tensor_method_rule`, `module_method_rule` from core call/method dispatch;
  - instantiate `Type::ForAll` schemes from `tables.rs` / `methods/registry/methods.rs` via `HMInference::instantiate_if_forall` when checking call args and projecting return types in `core/{call,method_dispatch}.rs`.
- In this branch the live production path is `hir_hm`; its callers were updated and the dispatch parity tests are green.

## Plan-vs-tree conflicts and rulings

1. Plan line numbers for G4 files were from `088dc98`; rulings follow live census coordinates at `9b66bd5` (e.g. `tensor.rs` doc line 14, `to_list` 120/153, `to_dtype/to_device/to` 162-178, `assoc.rs` 380/612/641).
2. Plan P6-16 listed only G4 files, but Contract parity tests (`registered_types_match_hm_dispatch_table`, `dispatch_known_methods_are_all_registered_on_builtin_receivers`, `list_string_matches_dispatch_signatures`, `container_table_matches_dispatch_signatures`) require the mirrored dispatch signatures in `methods/registry/methods.rs` to move with the G4 rules. Ruling: synchronized 7 G5 entries (`list.flatten`, `dict.set` value/return, `Context.spawn` fn/return, `Tensor.to_list`, `DynTensor.to_list`) in this commit instead of weakening the contract tests. Consequently P6-17 closes the remaining 48 G5 entries (+22 `hir_hm` entries still present in this branch).
3. Plan mentioned `elaborate`/pipeline changes only for P6-18; no pipeline edits here.
