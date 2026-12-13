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
