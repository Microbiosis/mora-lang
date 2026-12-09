# Task R3-1 Report — Compile-Time ModuleGraph and Source Providers

## Status

DONE_WITH_CONCERNS. The compile-time module graph, source provider, pipeline integration, 11 Contract tests, A10 accounting, and final verification matrix are complete and green.

Base HEAD: `5a92657e64e613271b73706e2396ed62fe8213cd`.

No R3-2 or later task was implemented. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Scope

R3-1 adds:

- `src/typeck/modules/source.rs`: compile-time source providers and stable module identity mapping.
- `src/typeck/modules/graph.rs`: module closure resolution, validation, deterministic ordering, and transitive exports.
- `src/typeck/modules/mod.rs`: public module wiring.
- `src/pipeline.rs`: graph resolution before typechecking/lowering and dependency-first module compilation.
- `tests/module_graph.rs`: 11 Contract tests covering source providers, identity, graph validation, exports, and pipeline integration.
- `tests/test_classification.json`: Contract classification for the new test target.
- `tests/frontend_rewrite_test_migration.json` and `.rs`: A10 registration of the 11 new passed tests and the new expected total of 2559.
- `src/typeck/lint/any_census.json`: line-only refresh for three existing, already-classified `Type::Any` occurrences after line movement.
- This report.

The inherited ModuleGraph implementation was preserved and finalized rather than restarted.

## Source-provider design

`ModuleSourceProvider` is the compile-time specifier-resolution boundary. It returns `ResolvedModuleSource`, which carries:

- a stable `ModuleId`;
- a canonical identity string;
- the resolved module path;
- a `SourceKind` (`Root`, `File`, `EmbeddedStd`, `Virtual`, or `Test`);
- owned `SourceText` with its `SourceId`.

`CompileTimeSourceProvider` resolves in this order:

1. registered virtual/test sources;
2. embedded standard-library sources;
3. filesystem sources.

In-memory registrations are canonicalized and validated up front. Canonical duplicate paths are rejected instead of silently replacing a source. Resolved `SourceText` is cached by `ModuleId`, so repeated imports observe one immutable source version and one `SourceId` for the whole compilation. The provider also implements the neutral `SourceProvider::resolve(ModuleId)` contract.

After graph resolution, `ModuleGraph::source_snapshot()` projects every resolved alias to its owned source text. Downstream typechecking consumes that snapshot and does not rediscover module source.

## ModuleId identity

`stable_module_id` derives a process-independent 32-bit FNV-1a handle from a canonical identity:

- `memory:<canonical-path>` for virtual/test sources;
- `std:<canonical-path>` for embedded std sources;
- `file:<canonical-file-path>` for filesystem sources;
- `root:<root>` for the synthetic root.

The graph treats a hash collision between distinct identities as a compile-time error. It never silently merges two modules because their handles collide.

## Graph resolution and validation

`ModuleGraph::resolve` performs a breadth-first closure walk from the root HIR:

1. Parse each newly discovered module with its resolved `SourceId`.
2. Record canonical identity, path, aliases, source snapshot, HIR, and direct imports.
3. Reject `ModuleId` collisions, duplicate paths, and conflicting source snapshots for one path.
4. Reject parse diagnostics before root typechecking.
5. Run deterministic depth-first topological sorting and reject cycles with a concrete cycle path.
6. Compute complete deterministic transitive exports.

Export validation includes:

- conflicting duplicate exported signatures in one module;
- private declarations that conflict with an exported signature;
- ambiguous type-namespace exports across modules;
- deterministic transitive export propagation with origin tracking.

Flat value imports preserve the language's existing later-import-wins shadowing semantics. This was required by the final full suite: `std/nn/layers.mora` imports both `std/nn/safetensors` and `std/nn/gguf`, which intentionally expose same-named value aliases with different signatures. The graph now rejects type-namespace ambiguity without falsely rejecting those legitimate value imports.

## Pipeline integration

Both production entry points resolve the complete graph before typechecking or lowering:

- `compile_source_with_diagnostics`;
- `check_source`.

Compilation then:

1. takes the graph's immutable source snapshot;
2. compiles every non-root module once in dependency-first topological order;
3. prefixes imported-module diagnostics with the canonical module path;
4. optimizes and verifies each module `ControlProgram`;
5. emits all aliases needed by runtime import into `CompiledProgram::modules`;
6. typechecks and lowers the root against the same snapshot.

The focused pipeline tests prove cycles and imported-source precheck failures are rejected before root typechecking/lowering, and that precompiled modules are emitted in deterministic dependency order.

## TDD and focused evidence

The R3-1 task sequence specified failing graph tests before implementation. Base HEAD contains neither `graph.rs`, `source.rs`, nor `tests/module_graph.rs`, so the new target could not compile before the implementation existed. No separate red-phase log was retained; this report does not fabricate one.

Final focused matrix:

```text
cargo test --test module_graph --test conformance_matrix
11 module_graph tests + 1 conformance test passed
0 failed; 0 ignored
```

A10/classification verification:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification
7 migration-ledger tests + 4 classification tests passed
0 failed; 0 ignored
```

The 11 R3-1 tests are:

- `module_graph_rejects_cycles_and_resolves_transitive_exports`
- `file_embedded_std_virtual_and_test_sources_resolve_through_provider`
- `module_ids_and_topological_order_are_stable_across_runs`
- `duplicate_module_path_aliases_are_rejected`
- `graph_rejects_conflicting_duplicate_module_path`
- `graph_enforces_visibility_and_deterministic_import_shadowing`
- `graph_rejects_export_signature_mismatches`
- `transitive_exports_are_complete_and_deterministic`
- `pipeline_rejects_invalid_imports_before_typechecking_or_lowering`
- `pipeline_compiles_modules_in_deterministic_dependency_order`
- `pipeline_check_rejects_cycles_before_typechecking`

An inherited twelfth test for imported-source precheck diagnostics was consolidated into the pipeline pre-typecheck validation test. Its assertion was preserved, while the R3-1 target again matches the required 11-test A10 inventory.

## A10 accounting and classification

```text
baseline_passed = 2173
removed         = 0
added           = 386
new_passed      = 2173 - 0 + 386 = 2559
```

All 11 R3-1 tests are registered as `added` / `new_coverage` and the target is classified as `Contract`. The migration ledger expects 386 entries and 2559 passed tests. The final serialized suite matches that expected total exactly.

The Any census remains at 372 classified occurrences across 52 files; only three existing ledger line numbers changed.

## Final verification

The first full-suite run exposed four root causes, all fixed before the final run:

1. legitimate flat value-import shadowing was incorrectly rejected as ambiguous;
2. `parse_module` used the forbidden `Result<_, String>` signature;
3. three existing Any census entries had stale line numbers;
4. the resulting std import failures propagated into example and NN test targets.

Final commands and results:

```text
cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-1-all-targets.log
exit code: 0
result groups: 294
passed: 2559
failed: 0
ignored: 2
measured: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-1-all-targets.log`.

## Concerns

- The production pipeline now precompiles the complete graph closure, but the VM still contains the older source-reading/lazy-compile fallback in `src/runtime/vm/engine.rs` (`ControlInst::Import`, approximately lines 3185-3212). The migration plan assigns complete removal of runtime source compilation and uncompiled module fallback to R3-4, while the Accepted frontend rewrite ADR requires that eventual end state. The original R3-1 brief also says runtime must not resolve source modules, so this remains an explicit normative/phase-scope conflict rather than a claimed R3-1 completion. It was not implemented because this task explicitly forbids R3-2 or later work.
- Stable `ModuleId` uses a 32-bit FNV-1a handle. Collision detection is fail-closed, but very large module ecosystems may eventually encounter a collision and receive a compile-time error.
- The original inherited R3-1 implementation had no standalone red-phase log. Fix Round 1 retains its failing regression evidence at `target/r3-1-fix-round-1-red.log`.

## Final verdict

R3-1 is complete within its explicit phase scope and all required gates are green. The runtime fallback concern is carried forward to R3-4 and prevents an unqualified DONE status.

## Fix Round 1

Base HEAD: `2e4f3bffc98297d22dd68e3500055a44ca8de860`.

Fix Round 1 completes the R3-1 export and diagnostic boundaries without implementing R3-2 or later work:

- `ModuleExport` now carries impl ownership and deterministic qualified impl-method exports. Methods are visible through explicit `export impl`, exported targets, or exported traits, and propagate transitively.
- Conflicting impl method signatures are rejected within a module and across transitive imports.
- `ModuleGraph` now projects graph-resolved HIR into `ImportedModuleSymbols` and lowering metadata once, in topological order. Pipeline root and imported-module elaboration consume those tables instead of re-entering the legacy source collector.
- `CompileTimeSourceProvider::resolve` counts registered/resolved identities and returns `None` for ambiguous FNV-1a handles. The regression uses the real `module_139599`/`module_322382` collision and a collision under the provider's `memory:` identity prefix.
- Imported parse failures use structured `ModuleGraphError::Syntax` values with source path, message, and `SourceSpan`; the pipeline preserves `PipelineError::Syntax`.
- Root identity and path maps are seeded before import resolution, so custom-provider collisions with the root fail closed.

Six tests were added to `tests/module_graph.rs`, bringing the target to 17 tests:

- `graph_exports_direct_and_transitive_impl_methods`
- `pipeline_typechecks_transitive_graph_impl_exports`
- `graph_rejects_conflicting_impl_signatures`
- `source_provider_resolve_is_collision_safe`
- `pipeline_preserves_imported_syntax_diagnostics`
- `graph_detects_root_identity_and_path_collisions`

The syntax-diagnostic and root-collision tests have Regression overrides; the remaining Fix Round 1 tests are covered by the target's Contract classification.

### TDD evidence

The first focused red run completed with 11 passed and 5 failed tests. The failures were the missing impl exports, missing impl mismatch rejection, collision-unsafe `SourceProvider::resolve`, imported syntax diagnostics downgraded to `Typeck`, and root identity/path collisions escaping detection. Complete evidence is retained at:

```text
target/r3-1-fix-round-1-red.log
```

### A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 392
new_passed      = 2173 - 0 + 392 = 2565
```

The Any census remains at 372 classified occurrences across 52 files. Fix Round 1 only refreshed stale line numbers for the existing `src/pipeline.rs` and `src/typeck/modules/hir.rs` occurrences and the three matching `tests/any_policy.rs` assertions.

### Final verification

```text
cargo test --test module_graph --test frontend_rewrite_test_migration --test test_classification
17 module_graph + 7 migration + 4 classification tests passed
0 failed; 0 ignored

cargo test --test any_policy --test r2_vertical_slice
15 any_policy + 1 r2_vertical_slice tests passed
0 failed; 0 ignored

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-1-fix-round-1-all-targets.log
result groups: 294
passed: 2565
failed: 0
ignored: 2
measured: 0

git diff --check
PASS
```

No push, merge, branch, tag, rebase, or main-checkout mutation was performed. The R3-4 runtime-fallback concern and the fail-closed 32-bit FNV-1a collision tradeoff remain explicit concerns.

## Fix Round 2

Base HEAD: `0df7afb69569e5ab9519c378e4f98e4568503444`.

Fix Round 2 closes the imported-body validation and trait-default effect projection gaps without implementing R3-2 or later work:

- `check_source` now elaborates every non-root graph module in deterministic dependency-first order using the graph-owned symbol tables. Imported diagnostics retain their module path and original line/column, and diagnostics from all imported modules are returned before root diagnostics.
- Graph symbol projection now invokes the shared `project_trait_default_effect_rows` after merging dependency symbols and after merging each module's own declarations. Imported trait-default rows therefore reach concrete targets transitively, while explicit impl methods keep their own rows.
- Effect inference now projects imported trait-default declarations onto local implementors before its fixed-point dispatch table is built. This makes top-level effect validation in imported module bodies see the same rows that conclusion projection publishes, including supertrait defaults, without overriding explicit methods.
- The Any census received line-only refreshes for the existing `src/pipeline.rs` and `src/typeck/hir_hm/effect_row.rs` occurrences after the production edits.

Three tests were added to `tests/module_graph.rs`, bringing the target to 20 tests:

- `pipeline_check_rejects_imported_module_body_type_errors`
- `graph_projects_computed_imported_trait_default_effect_rows`
- `pipeline_check_rejects_unhandled_imported_trait_default_effects`

The imported-body type-error and unhandled-effect tests have Regression overrides. The graph projection test is covered by the target's Contract classification.

### TDD evidence

The focused red run completed with 17 passed and 3 failed tests. The failures were skipped imported-body typechecking, missing concrete-target trait-default rows, and accepted unhandled imported trait-default effects. Complete evidence is retained at:

```text
target/r3-1-fix-round-2-red.log
```

### A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 395
new_passed      = 2173 - 0 + 395 = 2568
```

The Any census remains at 372 classified occurrences across 52 files. Fix Round 2 only refreshed the two stale line numbers listed above.

### Final verification

```text
cargo test --test module_graph --test lowering_typed_results --test hir_hm_effects --test hir_hm_family4 --test effect_row_spec
20 module_graph + 21 lowering_typed_results + 22 hir_hm_effects + 20 hir_hm_family4 + 11 effect_row_spec tests passed
0 failed; 0 ignored

cargo test --test frontend_rewrite_test_migration --test test_classification
7 migration + 4 classification tests passed
0 failed; 0 ignored

cargo test --test any_policy --test r2_vertical_slice
15 any_policy + 1 r2_vertical_slice tests passed
0 failed; 0 ignored

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-1-fix-round-2-all-targets.log
result groups: 294
passed: 2568
failed: 0
ignored: 2
measured: 0

git diff --check
PASS
```

The first full-suite attempt exposed only the two expected Any-census line drifts, plus the `r2_vertical_slice` target that consumes the same census. After the line-only census refresh, focused checks and the complete serialized suite passed.

No push, merge, branch, tag, rebase, or main-checkout mutation was performed. The R3-4 runtime-fallback concern and the fail-closed 32-bit FNV-1a collision tradeoff remain explicit concerns.

## Final acceptance verdict

Verdict: **APPROVE**. The R3-1 acceptance review has no open Critical or Important findings. Full-suite baseline: 294 result groups; 2568 passed; 0 failed; 2 ignored. The R3-4 runtime fallback remains explicitly out of scope for R3-1.

## Final plan gate and cleanup

The verdict-only report update was committed before the full-mode gate because `scripts/plan_task_gate.ps1` requires an empty `git status --porcelain`. This results append was committed afterward as report bookkeeping.

### Plan gate

- Exit code: `0`
- Result: `PASS`
- `-ValidateOnly`: not used
- Explicit `-PlanPath`: `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R3-1-gate.log`
- Passed commands: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets -j 1 --no-fail-fast`, and `cargo test --test core_architecture_guard --test agent_context_authority`.
- Full-suite result: 294 result groups; 2568 passed; 0 failed; 2 ignored.

### Cleanup

- Exit code: `0`
- Result: removed `19664` files, `12.0 GiB` total.
- `target/` is absent after cleanup.
- Cleanup log: `.superpowers/sdd/cleanup.log` (entry at `2026-12-09T18:11:53.9640146+00:00`).
- No push, merge, or main-checkout modification was performed. The final report bookkeeping is the only tracked modification.
