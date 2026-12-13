# Task R5-2 Report — Single Production Cutover and Old-Stack Deletion

## Status

**DONE_WITH_CONCERNS.** R5-2 is implemented and green. The production frontend has one v2 path, the remaining old frontend files are deleted, runtime execution remains precompiled-only, and the full serialized suite passes. The concerns are limited to the predecessor lane's missing original RED artifact and the explicitly separate R5-3 dependency/phase-retirement work.

Base HEAD: `90d7068b57c2e8d11c0a5dc748bc3864b8738ecd`.

The uncommitted cutover edits from the timed-out `lane_4e0e529b` were preserved and completed. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Production pipeline

Production compilation now has only the v2 path:

```text
source provider → ModuleGraph → CST → HIR → macros → typeck → typed results → lowering → v7 → runtime
```

Concrete evidence:

- `src/pipeline.rs` is the sole production compiler orchestrator. It resolves the compile-time module graph, parses lossless CST, lowers owned HIR, expands compile-time hygienic macros, elaborates typed results, calls `lower_typed(&typed, typed.results())`, optimizes/verifies, and emits precompiled `ControlProgram` v7 modules.
- `src/lib.rs` exports `syntax` and no longer exports the deleted `lexer`.
- `src/cli/mod.rs` documents and uses only the v2 pipeline; no REPL, eval, dynamic source compiler, or runtime fallback remains.
- `src/syntax/lexer.rs` classifies `task`, `import`, `then`, `end`, and `do` as ordinary identifiers in production. Historical block forms are rejected by the v2 parser.
- The mechanical migrator is the only consumer of `parse_legacy` / `ParseMode::LegacyMigration`. It reuses the same CST parser implementation under an explicit migration-only mode; production entrypoints never call it. This is not a second production parser or runtime compatibility path.
- `src/value.rs` and `src/flow.rs` remain permanent runtime value/operation layers, not old frontend code.

## Old-stack deletion

The following paths are absent and guarded by `tests/core_architecture_guard.rs` and `tests/cutover_v2.rs`:

```text
src/lexer.rs
src/parser.rs
src/parser_v3/
src/formatter.rs
src/runtime/macros.rs
src/cli/repl.rs
src/mir/witness.rs
src/mir/control/lower.rs
src/typeck/check.rs
src/typeck/check_mir.rs
src/typeck/hm/
src/typeck/dispatch.rs
src/lsp/providers/parsed_doc_v3.rs
```

The following symbols/paths are absent from `src/`:

```text
SourceCompiler
SourceCompileMode
with_source_compiler
execute_program_with_compiler
run_main_task_with_compiler
compile_eval_source
compile_repl_chunk
Value::Code
preserve_globals_at_exit
BuiltinFnId::{Eval,Quote,Read}
ControlInst::Quasiquote
eval_quasiquote
crate::lexer
mora::lexer
```

Runtime imports execute only from the precompiled module table. Missing modules fail closed with a `precompiled module` error; runtime performs zero source reads and zero source compilation.

## Implementation completed after resume

- Moved literal decoding from the deleted lexer into `src/syntax/literal.rs`, preserving numeric suffix, range, string, byte-string, char, and escape diagnostics. HIR and the migrator now share this decoder.
- Introduced a typed `LiteralError` instead of `Result<_, String>`, preserving the repository's zero-string-error-signature guard.
- Split statement/block parsing into `src/syntax/parser/statements.rs`, keeping `src/syntax/parser.rs` under the 2,000-effective-line architecture budget without adding an `ALLOW` entry.
- Fixed effect-row recovery so an invalid label does not consume the following `{`, preventing a spurious second HIR translation error.
- Restored v2 `spawn { ... }` closure parsing; only the removed `spawn do ... end` form remains migration-only.
- Migrated remaining tests and generated fixtures from historical `then`/`end`/`do` forms to canonical v2 braces, including match/select regression tables, optimizer loops, continuation closures, scheduler parallel workers, TCP spawn closures, and CLI vendor syntax checks.
- Updated `src/cli/vendor.rs` to require complete v2 function structure instead of accepting an EOF-truncated function signature.

## Tests and classification

`tests/cutover_v2.rs` adds six Contract tests covering:

1. only v2 pipeline entrypoints and successful `compile_source("let x = 1")` execution;
2. deleted legacy files/symbols;
3. removed keywords as ordinary identifiers;
4. rejection of historical block forms;
5. canonical v2 function/branch execution;
6. precompiled-only runtime modules and fail-closed typed-result consumption.

`tests/core_architecture_guard.rs` now includes the deleted lexer/parser/formatter/runtime-macro/REPL paths in the strict deletion ledger. Dependency, bytecode-v7, typed-result, macro, runtime-precompiled, and old-stack guards pass.

A10 accounting matches the full suite:

```text
baseline_passed = 2173
removed         = 34
added           = 543
new_passed      = 2173 - 34 + 543 = 2682
ledger entries  = 581
```

`tests/test_classification.json` classifies `tests/cutover_v2.rs` as Contract. `tests/frontend_rewrite_test_migration.{json,rs}` registers all six R5-2 additions and expects exactly 2,682 passed tests.

## Verification

### Full serialized suite

```text
cargo test --all-targets -j 1 --no-fail-fast
log: target/r5-2-all-targets.log
exit code: 0
result blocks: 303
passed: 2682
failed: 0
ignored: 2
measured: 0
filtered: 0
```

The initial resumed run had 24 failures across 16 targets; all were repaired and the final run is green. Resume-session RED evidence is retained at `target/r5-2-red.log`.

### Focused cutover and architecture suites

```text
cargo check --all-targets
PASS

cargo test --test cutover_v2 --test core_architecture_guard \
  --test lowering_typed_results --test macro_hygiene \
  --test runtime_precompiled_only --test bytecode_v7 \
  --test frontend_rewrite_test_migration --test test_classification \
  --test doc_link_hygiene
PASS: 96 passed, 0 failed, 0 ignored
```

### Static gates

```text
cargo fmt --all -- --check
PASS
log: target/r5-2-fmt.log

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r5-2-clippy.log

git diff --check
PASS
log: target/r5-2-diff-check.log
```

### Flagship examples

```text
cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
PASS: E2E LLM Train-Serialize-Serve PASS
log: target/r5-2-example-llm.log

cargo run --bin mora -- examples/ai_compute_dag_and_autograd.mora
PASS: device discovery, grad/jvp/HVP, fused DAG, flash attention, and KV-cache paging completed
log: target/r5-2-example-ai-dag.log
```

## Documentation updates

- `docs/architecture-diagram.md`: single v2 pipeline, literal decoder, exact full-suite counts, old-stack deletion, retained value/flow layers, and explicit separation of later dependency-convergence work.
- `docs/core-kernel-contract.md`: production v2 parser behavior, 12-path strict deletion ledger, and deleted lexer/parser/formatter/runtime-macro/REPL entry.
- `docs/mora-spec.md`: removed transitional parser-acceptance wording; documents v2 identifier classification and rejection of historical forms.
- `docs/decisions/frontend-type-system-rewrite.md` §16: A10 and classification items marked complete.
- `CHANGELOG.md`: single v2 production frontend and old-stack deletion entry.
- `tests/frontend_rewrite_test_migration.{json,rs}` and `tests/test_classification.json`: A10/classification synchronization.

## Concerns

1. The timed-out predecessor lane did not retain its original RED log. `target/r5-2-red.log` reconstructs the actual resume-session failures observed before repair; it is not the predecessor's original artifact.
2. R5-3 phase-mechanism retirement and the remaining ADR dependency-convergence edges are not implemented by R5-2. `docs/architecture-diagram.md` records them as separate follow-up work rather than claiming completion.
3. No production, runtime, test, or verification failure remains in the R5-2 scope.

## Fix Round 1 — ModuleGraph before root CST/HIR

**Status: DONE_WITH_CONCERNS.** The independent review's blocking pipeline-order finding is fixed and all required verification is green. The concerns are unchanged and outside this fix: the predecessor's original RED artifact is unavailable, and R5-3/dependency convergence remains separate work.

Base commit: `d90e2132f92e143f8e38e16029e0855ccb93ba5f`.

### Implementation

- Added `src/syntax/imports.rs::discover_module_imports`, a lexical projection over the shared v2 lexer that finds only top-level `mod`/`use` specifiers. It is not a parser; the existing CST/HIR path remains authoritative.
- Refactored `ModuleGraph::resolve` to accept root source text instead of `root_hir`. It now performs deterministic discovery and graph closure first, then parses/validates imported modules through the single CST/HIR path.
- Added `ModuleGraph::bind_root_program` to verify that HIR import paths match lexical discovery and to bind root export metadata after root parsing.
- Updated `pipeline::compile_source_with_diagnostics` and `pipeline::check_source` to the exact production order: source provider → ModuleGraph resolution/closure → root CST/HIR → root binding → macros/typeck/lowering.
- Updated LSP graph construction to resolve before root HIR lowering while retaining the supplied CST identity and one HIR build per document snapshot.
- Fixed bare `use` path projection so the HIR import path excludes the `UseKw` token and matches lexical discovery.
- Added `tests/core_architecture_guard.rs::production_module_graph_precedes_root_cst_hir`, which structurally rejects any production root CST/HIR construction before ModuleGraph resolution.
- Strengthened the existing graph-before-root regression to prove a cyclic graph error wins over an invalid root CST diagnostic.
- Added graph discovery tests for top-level-only `mod`/`use` scanning and bare `use` root binding.

### A10 and classification

```text
baseline_passed = 2173
removed         = 34
added           = 546
new_passed      = 2173 - 34 + 546 = 2685
ledger entries  = 584
```

`tests/frontend_rewrite_test_migration.{json,rs}` registers the three Fix Round 1 additions and expects exactly 2,685 passed tests. `tests/test_classification.json` keeps the architecture and module-graph suites as Contract and documents the new order/discovery coverage.

### Verification

RED evidence:

```text
log: target/r5-2-fix-round-1-red.log
structural guard: FAILED as expected
graph-before-root-syntax regression: FAILED as expected
```

Focused suites:

```text
cargo test -j 1 --no-fail-fast \
  --test pipeline_e2e --test pipeline_conformance --test pipeline_equivalence \
  --test module_graph --test macro_hygiene --test typeck_results_contract \
  --test bidirectional_typeck --test type_soundness --test lowering_typed_results \
  --test lowering_new_path --test runtime_precompiled_only --test bytecode_v7 \
  --test cutover_v2 --test core_architecture_guard \
  --test frontend_rewrite_test_migration --test test_classification \
  --test doc_link_hygiene --test lsp_incremental --test lsp_no_reparse \
  --test lsp_syntax_diagnostics
PASS: 20 result blocks / 263 passed / 0 failed / 0 ignored
log: target/r5-2-fix-round-1-focused.log
```

Static gates:

```text
cargo fmt --all -- --check
PASS; log: target/r5-2-fix-round-1-fmt.log

cargo clippy --all-targets --all-features -- -D warnings
PASS; log: target/r5-2-fix-round-1-clippy.log

git diff --check
PASS; log: target/r5-2-fix-round-1-diff-check.log
```

Full serialized suite:

```text
cargo test --all-targets -j 1 --no-fail-fast
exit code: 0
result blocks: 303
passed: 2685
failed: 0
ignored: 2
measured: 0
filtered: 0
log: target/r5-2-fix-round-1-all-targets.log
```

The first foreground invocation hit the 600-second command limit after 195 green result blocks; the complete serialized rerun was executed in the background and finished green with the counts above.

Flagship examples:

```text
cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
PASS: E2E LLM Train-Serialize-Serve PASS
log: target/r5-2-fix-round-1-example-llm.log

cargo run --bin mora -- examples/ai_compute_dag_and_autograd.mora
PASS: device discovery, grad/jvp/HVP, fused DAG, flash attention, and KV-cache paging completed
log: target/r5-2-fix-round-1-example-ai-dag.log
```

### Documentation updates

- `docs/architecture-diagram.md`: records lexical graph discovery/closure before root CST/HIR, imported-module validation, root binding, the structural guard, and the 2,685-test verified baseline.
- `docs/core-kernel-contract.md`: documents the two-phase ModuleGraph boundary and root binding invariant.
- `CHANGELOG.md`: records the production order fix.
- A10/classification ledgers: updated for all three new Contract tests.

### Fix Round 1 concerns

1. The predecessor lane's original RED artifact remains unavailable; `target/r5-2-fix-round-1-red.log` is the actual Fix Round 1 RED evidence.
2. R5-3 phase-mechanism retirement and the remaining ADR dependency-convergence edges are not implemented by this fix.
3. No production, runtime, focused-test, full-suite, static-gate, or flagship-example failure remains in the Fix Round 1 scope.

## Fix Round 2 — Bundle lexical discovery before root parsing

**Status: DONE_WITH_CONCERNS.** The remaining `mora build` production-order violation is fixed and all required verification is green. The concerns are unchanged and outside this fix: the predecessor lane's original RED artifact is unavailable, and R5-3/dependency convergence remains separate work.

Base commit: `b1ce454ecfb05ab369a319345ed91bbd8648e100`.

### Implementation

- Replaced `cli::bundle::collect_import_sources`'s `pipeline::import_paths` call with `syntax::discover_module_imports`. Bundle collection now performs deterministic depth-first lexical discovery over the shared v2 lexer and never constructs root CST/HIR.
- Removed the now-unused `pipeline::import_paths` / `top_import_paths` root-parsing helper, eliminating the production API that could reintroduce the violation.
- Kept `compile_package` ordered as lexical source collection → `pipeline::compile_source`; ModuleGraph still owns closure, imported-module CST/HIR validation, visibility/export checks, cycle detection, deterministic ordering, and fail-closed diagnostics.
- Extended `tests/core_architecture_guard.rs::production_module_graph_precedes_root_cst_hir` to cover the bundle collector and `compile_package` entrypoint. It rejects root CST/HIR parsing in bundle collection and requires lexical collection before production compilation.
- Added `tests/w4_mora_build_single_binary.rs::w4_mora_build_resolves_import_cycles_before_invalid_root_syntax`, proving a ModuleGraph cycle diagnostic wins over invalid root syntax and that no executable is emitted.

### A10 and classification

```text
baseline_passed = 2173
removed         = 34
added           = 547
new_passed      = 2173 - 34 + 547 = 2686
ledger entries  = 585
```

`tests/frontend_rewrite_test_migration.{json,rs}` registers the Fix Round 2 regression and expects exactly 2,686 passed tests. `tests/test_classification.json` classifies the new test as Regression and records that the structural guard covers pipeline and bundle production entrypoints.

### Verification

RED evidence:

```text
log: target/r5-2-fix-round-2-red-guard.log
structural guard: FAILED as expected (bundle collection must use lexical module discovery)

log: target/r5-2-fix-round-2-red-bundle.log
bundle regression: FAILED as expected (root Unexpected character won before ModuleGraph cycle validation)
```

Focused suites:

```text
cargo test -j 1 --no-fail-fast \
  --test w4_mora_build_single_binary --test p6_bytes_and_byte_scan \
  --test pipeline_e2e --test pipeline_conformance --test pipeline_equivalence \
  --test module_graph --test cutover_v2 --test core_architecture_guard \
  --test runtime_precompiled_only --test bytecode_v7 \
  --test frontend_rewrite_test_migration --test test_classification \
  --test doc_link_hygiene
PASS: 13 result blocks / 103 passed / 0 failed / 0 ignored
log: target/r5-2-fix-round-2-focused.log
```

Static gates:

```text
cargo fmt --all -- --check
PASS; log: target/r5-2-fix-round-2-fmt.log

cargo clippy --all-targets --all-features -- -D warnings
PASS; log: target/r5-2-fix-round-2-clippy.log

git diff --check
PASS; log: target/r5-2-fix-round-2-diff-check.log
```

Full serialized suite:

```text
cargo test --all-targets -j 1 --no-fail-fast
exit code: 0
result blocks: 303
passed: 2686
failed: 0
ignored: 2
measured: 0
filtered: 0
log: target/r5-2-fix-round-2-all-targets.log
```

Flagship examples:

```text
cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
PASS: E2E LLM Train-Serialize-Serve PASS
log: target/r5-2-fix-round-2-example-llm.log

cargo run --bin mora -- examples/ai_compute_dag_and_autograd.mora
PASS: device discovery, grad/jvp/HVP, fused DAG, flash attention, and KV-cache paging completed
log: target/r5-2-fix-round-2-example-ai-dag.log
```

### Documentation updates

- `docs/architecture-diagram.md`: records bundle lexical pre-collection before root compilation, the broadened production-entrypoint guard, the new regression, and the 2,686-test verified baseline.
- `docs/core-kernel-contract.md`: requires bundle collection to use lexical discovery and forbids root CST/HIR parsing in that phase.
- `CHANGELOG.md`: records the bundle collection order fix and broadened guard.
- A10/classification ledgers: updated for the new Regression test and 2,686 expected passed tests.

### Fix Round 2 concerns

1. The predecessor lane's original RED artifact remains unavailable; the Fix Round 2 RED logs above are the actual evidence for this round.
2. R5-3 phase-mechanism retirement and the remaining ADR dependency-convergence edges are not implemented by this fix.
3. No production, runtime, focused-test, full-suite, static-gate, or flagship-example failure remains in the Fix Round 2 scope.

## Final acceptance

- Verdict: **APPROVE / clean**; R5-2 is **COMPLETE**.
- Final approved implementation HEAD: `a555f070ccde9a2460e036ee8e09f5bbb1a5d62d`.
- Independent Fix Round 2 re-review: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-2-fix-round-2-rereview.md` — **APPROVE**, reviewed commit `a555f070ccde9a2460e036ee8e09f5bbb1a5d62d`, no new Critical/Important findings.
- Full serialized suite: `cargo test --all-targets -j 1 --no-fail-fast` — 303 result blocks; 2,686 passed; 0 failed; 2 ignored; 0 measured; 0 filtered; exit 0; log `target/r5-2-fix-round-2-all-targets.log` (3,599 lines; SHA-256 `70180FBD430872D34BDD460D42CF4D50E2684460A80B95AE16CBD145DC7764A9`).
- Flagship example `examples/llm_train_and_serve_e2e.mora`: **PASS** — `E2E LLM Train-Serialize-Serve PASS`; log `target/r5-2-fix-round-2-example-llm.log` (15 lines; SHA-256 `42B1226C6B1C4C0FEC1774C684958DF6AA4D7A944B8690376191AE6A1FD6ED11`).
- Flagship example `examples/ai_compute_dag_and_autograd.mora`: **PASS** — device discovery, grad/jvp/HVP, fused DAG, flash attention, and KV-cache paging completed; log `target/r5-2-fix-round-2-example-ai-dag.log` (18 lines; SHA-256 `5B5A43C94DE93715976ACE3760DF48502A78697A1F52E4DFFFA5D90D2CF7B8F3`).
- Additional verification: Fix Round 2 focused suites, `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, and `git diff --check` are green.
- No R5-3 work has started.
- Bookkeeping: this report is tracked acceptance documentation; the final gate and cleanup logs are ignored workspace artifacts.

## Final gate and cleanup

- Final plan gate: exit 0; verdict **PASS** (`post-R4-4`, review verdict `clean`).
- Preserved gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-2-gate.log` (3,661 lines; SHA-256 `32DE1EA9D31AF867D6788B84072A91EA69038619168147BAF1B66FC0052F203E`).
- Cleanup: after restoring the standard Cargo `CACHEDIR.TAG` signature, the exact cleanup command exited 0.
- Cleanup totals: 23,827 files removed; 14.4 GiB total.
- Post-cleanup verification: `target/` absent; preserved gate log present.
