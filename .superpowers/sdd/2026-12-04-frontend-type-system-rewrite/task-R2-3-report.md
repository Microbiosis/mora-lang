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
| `method_resolutions` | Method-call validation and `push_method_call` | Statically closed receiver method sets | Missing resolution, method-name mismatch, incompatible receiver, or contradictory member/owner evidence is rejected. `MethodMember` selects `ProjectField` versus `MethodCall`; explicit dynamic receiver boundaries retain runtime dispatch. |
| `trait_resolutions` | Trait-owner method validation | `MethodOwner::Trait` | Missing evidence or trait/method/receiver mismatch is rejected. |
| `cast_conclusions` | Cast validation and `DynTrait` lowering | Every `DynTrait`; method/free-function casts when recorded | `DynTrait` requires `CastKind::DynTrait`; source/target must match checked expression types; the checked target drives `MakeDynTrait`. |
| `tensor_witnesses` | Tensor expression validation | Every expression whose checked type is `Type::Tensor` | Missing witness or dtype/shape/device mismatch is rejected. |
| `expr_effects` | Method/perform/handle/spawn validation | `MethodCall`, `Perform`, `Handle`, `Spawn` | Missing row is rejected with node context. |
| `method_effect_rows` | `ImplDef` method lowering, spawn-target validation, trait-default lowering | Every impl method body, spawned declared method, and trait default body; imported declarations use the same keys | Missing row reports the full declaration key or spawn node; trait-default declarations are required before their bodies lower. |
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

All seventeen R2-3 passed tests (ten original plus seven Fix Round 1) are registered as `added`; the new file is classified as Contract.

```text
baseline_passed = 2173
removed = 0
added = 281
new_passed = 2173 - 0 + 281 = 2454
```

`tests/frontend_rewrite_test_migration.rs` expects 281 ledger entries and 2454 passed tests.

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

## Fix Round 1

### H1 — resolution evidence selects field projection versus method call

`MethodResolution` now carries both `MethodOwner` and `MethodMember` through the neutral contract. The checker records field syntax as `MethodMember::Field` and registered method dispatch as `MethodMember::Method`; lowering validates the member, receiver, method name, owner, and trait evidence before selecting `ProjectField` or `MethodCall`. Runtime nominal dispatch checks concrete impl methods before its callable-field fallback, so a field/method name collision cannot change checked method-call behavior.

Evidence: `field_and_method_name_collision_uses_checked_member_resolution` asserts the checked `string` result, inherent owner/method member, separate field resolution, both SSA opcodes, verification, and runtime `String("method")`.

### H2 — spawn targets require expression and method effect conclusions

`Spawn` is now part of `validate_expr`'s effect-conclusion requirement. `validate_spawn_target` validates method/trait resolution and requires the spawned declaration's `method_effect_rows` entry at the spawn node.

The first complete suite exposed the root cause behind the focused green result: exported std methods such as `Router::serve_listener` had effect rows in imported `ImplMethodTypeSig`s, but those rows never reached the importing program's neutral `TypeckResults`. Fix Round 1 propagates exported inherent/trait-default rows through `ImportedModuleSymbols`, seeds method-dispatch effect analysis with them, and merges them into `TypeckResults` without treating imported declarations as local impl-contract definitions.

Evidence: `clearing_spawn_expression_effect_row_fails_closed`, `clearing_spawned_method_effect_row_fails_at_the_spawn_node`, and `imported_method_effect_rows_feed_spawn_lowering`. The last test splits the trait default and inherent method across two virtual modules, asserts the declaration and cross-module implementation keys, and verifies lowering. The previously failing live HTTP/SSE examples now pass.

### H3 — trait default bodies require exported effect rows

Trait-default rows are emitted under `(trait, trait, method)` and projected to visible implementing targets under `(trait, target, method)`. `TraitDef` lowering calls `require_trait_default_effect_row` before lowering a default body. The producer census now records three real `insert_method_effect_row` callsites in `env.rs` (local/imported rows, default declarations, and default projections).

Evidence: `clearing_trait_default_method_effect_row_fails_closed` and `spawn_uses_trait_default_method_effect_row`; `producer_census_covers_every_table_with_real_callsite_evidence` passes. The public-function census was reclassified for the two wired test-support entry points `elaborate_lenient` and `clear_lowering_method_effect_row`; its upper bound moves from 745 to 750 with measured count 747.

### M1 — conformance matrix executes lowering

`Stage::Lower` is `Asserted`, not skipped. Every fixture now goes through `elaborate_lenient`, production `lower_typed`, and `verify_program`, with structured assertions for a Main entry, nonempty functions/blocks, and reported SSA function/block counts. Lowering regressions therefore fail the matrix.

Evidence: `conformance_matrix_parse_lower_and_type_coverage` passes after the red run retained in `target/r2-3-fix-round-1-red.log`.

### SSA equivalence evidence

`tests/fixtures/r2_3_ssa_equivalence.mora` exercises a nominal struct, inherent method, closure, branch, call, and field projection. The checked-in `.morac` golden was independently rebuilt with the preserved pre-change binary at `target/r2-3-pre-change-target/debug/mora.exe`; both files have SHA-256 `b4de4f500e18431a8de9b6fd3b93caafb7387489478b03baa14b348d0e020958`. `pre_change_control_program_golden_matches_current_lowering` rebuilds current bytecode, compares the complete `MORABC02` bytes, and compares runtime stdout/stderr.

### Fix Round 1 red evidence

The original H1–H3/M1 red run is retained at `target/r2-3-fix-round-1-red.log`. A follow-up red run in the same log proves the imported-row root cause: `imported_method_effect_rows_feed_spawn_lowering` initially failed because `("", "Router", "serve")` was absent from `TypeckResults`.

### Fix Round 1 verification

```text
cargo test --test lowering_typed_results --test conformance_matrix --test typeck_results_contract --test frontend_rewrite_test_migration
41 passed; 0 failed; 0 ignored

cargo test --test p3_cli_fmt_test_and_examples p3_all_examples_typecheck_and_run_cleanly
1 passed; 0 failed; 0 ignored

cargo test --test p5_std_nn_llm_and_perf_cli p5_4a_serving_http_sse_radix_attention_and_mcp
1 passed; 0 failed; 0 ignored

cargo test --test p6_bytes_and_byte_scan p6_http_multibyte_utf8_and_binary_bytes_response_roundtrip
1 passed; 0 failed; 0 ignored

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-3-fix-round-1-all-targets.log
summaries: 287
passed: 2454
failed: 0
ignored: 2
expected_passed: 2454
A10: confirmed (2173 - 0 + 281 = 2454)

git diff --check
PASS
```

## Fix Round 2

### H1 — dynamic field evidence survives erased receivers

Both method-lowering paths previously required a static struct layout before emitting `ProjectField`; otherwise checked `MethodMember::Field` evidence fell through to `MethodCall`. The chain path could also recover a static slot from register provenance even when the checked receiver was `Any`, defeating erasure.

Lowering now selects `ProjectField` directly from checked `MethodMember::Field` evidence for zero-argument field reads. `slot: Some` is derived only from a checked nominal receiver and its declared layout; dynamic or erased receivers emit `slot: None`. Callable fields with arguments remain method calls, and no method-name heuristic is used.

Evidence: `dynamic_any_field_collision_projects_field_without_static_slot` asserts an `Any` receiver with `MethodMember::Field`, requires `ProjectField { slot: None }`, verifies the program, and executes the colliding field read as `Int(7)` rather than the inherent method result.

### Important — supertrait default effect rows are projected through implementors

Trait-default effect projection previously matched only direct implementors. A shared cycle-safe `trait_chain_contains` helper now drives both method resolution and effect-row projection. Local finalization and imported-symbol projection walk the full supertrait chain and insert the declaring trait key, such as `("Parent", "Point", "describe")`, while preserving explicit impl-method overrides.

Evidence:

- `spawn_uses_supertrait_default_method_effect_row` checks both the declaration and projected rows, lowers and verifies `spawn p.describe()`, and returns `String("parent")` at runtime.
- `imported_supertrait_default_method_effect_rows_feed_spawn_lowering` checks imported `Child: Parent` metadata, the `Child for Point` pair, the projected `Parent` row in imported symbols and `TypeckResults`, and successful spawned-method lowering.

### A10 and producer census

Three Contract regressions were added in `tests/lowering_typed_results.rs`; the file classification note now includes dynamic fields and direct/supertrait import projection.

```text
baseline_passed = 2173
removed = 0
added = 284
new_passed = 2173 - 0 + 284 = 2457
```

`tests/frontend_rewrite_test_migration.rs` now expects 284 ledger entries and 2457 passed tests. The producer census is unchanged: no result table was added, and `method_effect_rows` still has the same three real `insert_method_effect_row` callsites in `env.rs`; `producer_census_covers_every_table_with_real_callsite_evidence` passes.

### Fix Round 2 red evidence

`target/r2-3-fix-round-2-red.log` retains the pre-fix run: 17 passed, 3 failed, 0 ignored. The failures were exactly the missing dynamic `ProjectField { slot: None }` and the missing local/imported `("Parent", "Point", "describe")` rows.

### Fix Round 2 verification

```text
cargo test --test lowering_typed_results --test frontend_rewrite_test_migration --test test_classification --test typeck_results_contract --test hir_hm_family4 --test lowering_new_path --test conformance_matrix
93 passed; 0 failed; 0 ignored

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-3-fix-round-2-all-targets.log
summaries: 287
passed: 2457
failed: 0
ignored: 2
expected_passed: 2457
A10: confirmed (2173 - 0 + 284 = 2457)

git diff --check
PASS
```

## Fix Round 3

### Important — imported defaults project after local impls are known

Import pre-scan copied exported default rows but could not project them onto root-local implementors added later. `Inferencer::finish` now feeds both imported default declarations and local `trait_default_effect_rows` through the existing supertrait-chain projection after the complete local/imported impl set and trait hierarchy are known. The existing explicit-method guard still prevents a default projection from replacing an override, and imported/imported plus local/local projection keep the same code path.

Evidence: `imported_supertrait_default_effect_rows_project_to_local_impls_without_overriding_explicit_methods` imports `Parent` and `Child: Parent`, defines local `Point`/`impl Child for Point`, and asserts:

- imported `Child: Parent` metadata is visible while the local impl pair is absent during pre-scan;
- `("Parent", "Point", "describe")` reaches `TypeckResults` with the imported default's `async` row;
- a local explicit `Child for Override` method keeps its own `pure` row and does not gain a `Parent` default row;
- `lower_typed` and `verify_program` succeed;
- the full pipeline compiles the virtual import closure and runtime returns `String("parent")`.

### A10 and producer census

One Contract regression was added in `tests/lowering_typed_results.rs`; its classification note now includes local implementors and explicit override preservation.

```text
baseline_passed = 2173
removed = 0
added = 285
new_passed = 2173 - 0 + 285 = 2458
```

`tests/frontend_rewrite_test_migration.rs` now expects 285 ledger entries and 2458 passed tests. The producer census is unchanged: no result table or `insert_method_effect_row` callsite was added, so `method_effect_rows` still has three real callsites in `env.rs`; `producer_census_covers_every_table_with_real_callsite_evidence` passes.

### Fix Round 3 red evidence

`target/r2-3-fix-round-3-red.log` retains the pre-fix run: 0 passed, 1 failed, 0 ignored. The failure is the intended missing `("Parent", "Point", "describe")` projection.

### Fix Round 3 verification

```text
cargo test --test lowering_typed_results --test frontend_rewrite_test_migration --test test_classification --test typeck_results_contract --test hir_hm_family4 --test lowering_new_path --test conformance_matrix
94 passed; 0 failed; 0 ignored

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-3-fix-round-3-all-targets.log
summaries: 287
passed: 2458
failed: 0
ignored: 2
expected_passed: 2458
A10: confirmed (2173 - 0 + 285 = 2458)

git diff --check
PASS
```

The first all-target attempt hit one unrelated transient reactor failure (`async_io_reactor_tcp_multiplexing_sleep_and_timeout`, `Cancelled("task group aborted")`). The exact test and its full 8-test target passed on immediate rerun; the failed attempt is retained at `target/r2-3-fix-round-3-all-targets-attempt-1.log`, and the complete serialized rerun above is green.

## Final re-review

Verdict: **CLEAN**. All R2-3 findings are ADDRESSED; no new Critical or Important findings remain. Full-suite baseline: 287 summaries; 2458 passed; 0 failed; 2 ignored.

## Final plan gate and cleanup

The full-mode gate ran before this final report-bookkeeping append because `scripts/plan_task_gate.ps1` requires an empty `git status --porcelain` and this report is tracked. The clean re-review above was recorded before cleanup.

### Plan gate

- Exit code: `0`
- Result: `PASS`
- `-ValidateOnly`: not used
- Explicit `-PlanPath`: `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R2-3-gate.log`
- Passed commands: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets -j 1 --no-fail-fast`, and `cargo test --test core_architecture_guard --test agent_context_authority`.
- Full-suite result: 287 summaries; 2458 passed; 0 failed; 2 ignored.

### Cleanup

- Exit code: `0`
- Result: removed `23427` files, `11.7 GiB` total.
- `target/` is absent after cleanup.
- Cleanup log: `.superpowers/sdd/cleanup.log` (entry at `2026-12-07T13:49:58.2738461+00:00`).
- No push, merge, or main-checkout modification was performed. The final report bookkeeping is the only tracked modification.
