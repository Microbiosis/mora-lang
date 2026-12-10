# Task R3-2 Report — Enforce Library Module HIR Top-Level Rules

## Status

DONE_WITH_CONCERNS. The R3-2 HIR whitelist, clause-linked diagnostics, module-graph/pipeline enforcement, root/executable boundary, std verification, tests, A10 accounting, and required full-suite gate are complete and green.

Base HEAD: `c3f8a4da675da9cfd49165aa32b040982dfd539b`.

No R3-3 or later task was implemented. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Scope

R3-2 changes:

- `src/typeck/modules/library_rules.rs` (new): `validate_library_module(&HirProgram) -> Vec<Diagnostic>`.
- `src/typeck/modules/mod.rs`: public module wiring.
- `src/typeck/modules/graph.rs`: validate every resolved non-root module immediately after HIR parsing.
- `tests/library_module_rules.rs` (new): 11 Contract tests over real CST/HIR/graph/pipeline boundaries.
- `tests/module_graph.rs`: migrate two invalid library fixtures into declaration bodies while preserving their type/effect assertions.
- `tests/fixtures/mod_a.mora` and `tests/fixtures/mod_export.mora`: replace private top-level bindings with private declarations, preserving visibility-negative assertions.
- `tests/w2_5_closure_and_safety.rs`: move the intentional imported type error into a valid exported function body.
- `src/typeck/lint/any_census.json`: line-only refresh for two existing occurrences after `mod.rs` grew by two lines.
- `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`, and `tests/test_classification.json`: A10 and Contract classification for all 11 new tests.
- This report.

## HIR whitelist

Validation reads only `HirProgram::stmts` and real `HirStmtKind` values; it does not inspect source strings or duplicate the HIR model.

Allowed top-level forms:

- `FnDef` except `main`;
- `StructDef`;
- `EnumDef`;
- `TraitDef`;
- `ImplDef`;
- `TypeAlias`;
- `KernelDef`;
- `MacroDef`;
- `EffectSig`;
- private `Import`;
- `Export` wrapping any allowed declaration;
- `Export` wrapping `Let` only when the initializer is a compile-time constant.

Compile-time constants are validated iteratively over HIR expressions:

- `Literal`;
- `List` with constant elements;
- `Tuple` with constant elements;
- `Dict` with constant keys and values.

The current production HIR represents public items as `HirStmtKind::Export` and both constants and runtime bindings as `HirStmtKind::Let`; there is no separate HIR `Const` variant. `let mut` is also represented by `Let` in the current HIR, so the private-binding rule rejects it without a source-level special case.

## Diagnostics

All diagnostics are `Severity::Error`, retain the HIR `SourceSpan` and `SourceId`, include a primary label at the same span, and link the relevant `docs/std-library-spec.md` clause in both message and notes.

| Code | Clause | Condition |
|---|---|---|
| `E3100` | S3.1 | Any other top-level executable statement |
| `E3101` | S3.4 | Private top-level `Let` / `let mut` / non-public constant |
| `E3102` | S2.2 | Public `Let` with a non-constant or missing initializer |
| `E3103` | S3.3 | `FnDef` named `main`, private or public |

## Library/root boundary

`ModuleGraph::resolve` validates only newly parsed non-root modules. The synthetic/caller-supplied root is never passed to `validate_library_module`, so root `main` and root top-level bindings retain their existing executable behavior. The dedicated root test compiles and checks a root with both a top-level binding and `main`.

## Graph/pipeline integration

For each imported module, `ModuleGraph::resolve` now:

1. parses the real CST into HIR with the resolved `SourceId`;
2. calls `validate_library_module`;
3. converts each diagnostic into a path-qualified `ModuleSyntaxError` retaining the original `SourceSpan`, stable code, clause, and rendered line/column;
4. returns before export projection, nested graph typechecking, or lowering when library rules fail.

Both `compile_source_with_diagnostics` and `check_source` resolve this graph before root or imported elaboration. The pipeline regression test proves an imported private binding is reported before both a root type error and an imported-body type error.

## Std and fixture migration

No `std/**.mora` source migration was required. All 16 std modules pass the production validator, and the existing `std_library_module_rules` and `std_library_conformance` suites remain green.

The first full-suite run exposed expected migration fallout in non-std fixtures: private top-level bindings in `mod_a.mora`/`mod_export.mora`, an intentionally invalid library body in `w2_5_closure_and_safety.rs`, and two Any-census line drifts. The fixtures now express the same visibility/type-error contracts through valid declarations. Two existing `module_graph.rs` fixtures were likewise moved into function bodies; the effect test uses a `! pure` function contract so it still proves imported trait-default effect rows reach body validation.

## TDD evidence

The new target was written before the implementation. The initial compile failure for the missing module was followed by an assertion-level RED run against an empty validator stub:

```text
target/r3-2-red.log
running 11 tests
4 passed; 7 failed; 0 ignored
```

The seven failures were the missing binding/main/executable rejection, public non-constant rejection, graph enforcement, and pre-typecheck imported validation. Root behavior, declaration allowances, public constants, and the std corpus already passed.

## Focused verification

```text
cargo test --test library_module_rules --test std_library_module_rules --test std_library_conformance --test module_graph
11 library_module_rules + 20 module_graph + 1 std_library_conformance + 1 std_library_module_rules passed
0 failed; 0 ignored
```

After full-suite fixture repair:

```text
cargo test --test any_policy --test e2e --test keyword_declaration_sites --test nine_layer_unblocked --test pipeline_conformance --test pipeline_e2e --test r2_vertical_slice --test tier1_typeck_mir --test w2_5_closure_and_safety
145 passed; 0 failed; 0 ignored
```

A10/classification verification:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification
7 migration-ledger + 4 classification tests passed
0 failed; 0 ignored
```

## A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 406
new_passed      = 2173 - 0 + 406 = 2579
```

All 11 R3-2 tests are registered as `added` / `new_coverage` and the target is classified as `Contract`:

- `library_modules_allow_private_declarations_but_not_top_level_bindings`
- `library_modules_allow_public_and_private_declaration_forms`
- `library_modules_allow_public_compile_time_constants`
- `library_modules_reject_private_bindings_with_spans_and_rule_ids`
- `library_modules_reject_public_non_constants_with_clause_diagnostics`
- `library_modules_reject_main_with_clause_diagnostics`
- `library_modules_reject_other_top_level_executable_statements`
- `root_executable_main_and_top_level_bindings_remain_valid`
- `module_graph_enforces_library_rules_before_export_projection`
- `imported_library_modules_are_validated_before_typechecking_or_lowering`
- `standard_library_modules_pass_production_hir_rules`

## Final verification

```text
cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-2-all-targets.log
exit code: 0
result groups: 295
passed: 2579
failed: 0
ignored: 2
measured: 0
filtered: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-2-all-targets.log`.

## Concerns

- The Accepted frontend rewrite ADR targets v2 `fn`/`pub`/`const` syntax, while the current production CST/HIR still enters through legacy `task`/`export` syntax. R3-2 enforces the semantic boundary on the real current HIR shapes and does not implement the later syntax cutover. The current legacy parser also lowers `let mut` to a `Let` plus assignment statement, so validation can emit `E3101` plus `E3100`; the module is still rejected before typechecking/lowering.
- `validate_library_module` and `ModuleGraphError::Syntax` retain structured diagnostics and `SourceSpan`, but the existing `PipelineError::Syntax(String)` boundary renders them into text. Preserving structured library diagnostics through CLI/LSP is an existing pipeline-wide limitation outside R3-2's stated file scope.

## Final acceptance verdict

Verdict: **APPROVE**. The independent R3-2 acceptance review has no open High or Critical findings. Verified full-suite baseline: 295 result groups; 2579 passed; 0 failed; 2 ignored.

Non-blocking findings:

- **Medium — diagnostic flattening.** `validate_library_module` and `ModuleGraphError::Syntax` retain structured diagnostics and `SourceSpan`, but the existing `PipelineError::Syntax(String)` boundary renders them into text. Preserving structured library diagnostics through CLI/LSP remains an existing pipeline-wide limitation outside R3-2's stated scope.
- **Low — legacy `let mut` diagnostic noise.** The current legacy parser lowers `let mut` to `Let` plus an assignment statement, so validation can emit both `E3101` and `E3100`. The module is still rejected before typechecking or lowering; the duplicate diagnostic noise is non-blocking for the current HIR semantics.

## Final plan gate and cleanup

The verdict-only report update was committed as `ccd37ba` before the full-mode gate so `scripts/plan_task_gate.ps1` saw a clean worktree. This results append was committed afterward as report bookkeeping.

### Plan gate

- Exit code: `0`
- Result: `PASS`
- Mode: full (`ValidateOnly: False`)
- Explicit `-PlanPath`: `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`
- Gate profile: `pre-R4-4`
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R3-2-gate.log`
- Passed commands: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets -j 1 --no-fail-fast`, and `cargo test --test core_architecture_guard --test agent_context_authority`.
- Full-suite result: 295 result groups; 2579 passed; 0 failed; 2 ignored.
- Architecture guard result: 2 result groups; 12 passed; 0 failed; 0 ignored.

### Cleanup

- Final exit code: `0`
- Result: removed `19747` files, `12.0 GiB` total.
- `target/` is absent after cleanup; the preserved gate log remains present.
- Cleanup log: `.superpowers/sdd/cleanup.log` (successful entry at `2026-12-10T01:58:02.3884208+00:00`).
- The first cleanup attempt exited `101` because `target/CACHEDIR.TAG` was missing. The standard cache-directory signature was restored, then cleanup was rerun successfully. Both the failed attempt and successful retry are preserved in the cleanup log.

No push, merge, main-checkout modification, R3-3 work, or later task was performed.
