# Task R3-4 Report — Remove Runtime Source Compilation and REPL

## Status

DONE. Runtime execution now consumes only precompiled `ControlProgram` values and registered precompiled modules. Dynamic eval/REPL compilation, runtime code values, runtime quasiquote execution, and the global-preservation switch are removed. A10 and classification metadata match the verified 2593-pass baseline.

Base HEAD: `fbda7ff10674f8046ad6d9e9c2a152ea53e74667`.

No R3-5 or later task was implemented. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Scope

R3-4 changes:

- `src/cli/repl.rs` deleted; `src/cli/mod.rs`, `src/cli/profile.rs`, and `src/main.rs` no longer expose or inject a REPL/source compiler.
- `src/pipeline.rs`: removed `compile_eval_source` and `compile_repl_chunk`.
- `src/runtime/core.rs`, `src/runtime/vm/{mod,engine,builtins,continuation,value_ops,loans}.rs`: removed source-compiler injection, eval call frames/actions, runtime source import fallback, quasiquote execution, and reflective eval-local snapshots.
- `src/value.rs`, `src/value/display.rs`, `src/runtime/builtins/{impls,mod,registry}.rs`: removed `Value::Code`, `BuiltinKind::Eval`, and `eval`/`quote`/`read` builtin IDs, signatures, registry entries, and dispatch.
- `src/mir/control/**`: removed `ControlInst::Quasiquote`, `ControlQqSegment`, dynamic-global lowering, `local_names`, `preserve_globals_at_exit`, related codec payloads, and liveness/optimizer branches.
- `src/hir/lower/expr.rs` and `src/typeck/methods/mod.rs`: runtime `quote` now fails closed and dynamic-code builtin signatures are removed.
- `src/test_support.rs`: test runtimes no longer inject a compiler; added precompiled bundle helpers.
- `tests/runtime_precompiled_only.rs` added with 8 Contract tests.
- Existing runtime/import/e2e/CLI/census tests and fixtures migrated to precompiled module execution or explicit removal contracts.
- `tests/frontend_rewrite_test_migration.{json,rs}` and `tests/test_classification.json`: A10 and classification updates.
- `src/typeck/lint/any_census.json` and `tests/any_policy.rs`: reviewed census refresh.
- This report.

## Deleted dynamic APIs and runtime branches

The following public and internal entry points are absent from `src/`:

- `SourceCompiler`, `SourceCompileMode`, `with_source_compiler`;
- `execute_program_with_compiler`, `run_main_task_with_compiler`;
- `compile_eval_source`, `compile_repl_chunk`;
- `lower_typed_with_dyn_globals`, `ProgramLowerer::new_with_dyn_globals`;
- `Value::Code`, `BuiltinFnId::{Eval,Quote,Read}`, `BuiltinKind::Eval`;
- `ControlInst::Quasiquote`, `ControlQqSegment`;
- `preserve_globals_at_exit` and its codec/liveness/optimizer branches.

Runtime branches removed end to end:

- `CallAction::EvalSource` and `CallFrame::EvalRestore`;
- `VmEngine::{schedule_eval,compile_eval_source}` and compiler propagation into compensation/parallel workers;
- `ControlInst::Import` source lookup/read/compile fallback; absent modules now fail with `missing precompiled module`;
- runtime quote/read/eval builtin implementations and registry names;
- quasiquote rendering/interpolation and VM execution;
- `snapshot_local_value` used only for reflective eval snapshots;
- dynamic global binding/lowering and local-name codec metadata used for eval scope materialization;
- `program_mentions_eval` and preserve-globals exit seeds in Perceus ownership analysis.

The CLI no longer accepts `--repl`; invoking `mora` without a script prints usage and exits nonzero. `run_file` and `profile` execute the compiled entry and registered module table directly through `execute_program` / `run_main_task`.

## Precompiled test-support migration

`src/test_support.rs::pipeline::runtime()` now returns a plain `CoreRuntime` without a source compiler. New helpers compile an entry point and its complete import closure:

- `compile_bundle`;
- `compile_bundle_with_opt`;
- `compile_bundle_with_modules`.

Each returns `(ControlProgram, HashMap<String, Arc<ControlProgram>>)`; tests attach the module map with `CoreRuntime::with_precompiled_modules` before execution. This keeps runtime imports source-free and makes missing precompiled modules a fail-closed runtime error.

Migration covers the affected import/execution suites, including `g6_std_os_io_and_checked_path`, `inventory_100_percent_closure`, `p3_*`, `p4_distributed_and_profiler`, `p5_std_nn_llm_and_perf_cli`, `p6_*`, `std_math_bigint_and_testing`, `w2_5_closure_and_safety`, and `w4_std_http_and_mcp`. The imported-module test now separately proves compile-time type errors and runtime rejection of an absent precompiled module.

## Golden, census, classification, and A10 updates

- Regenerated `tests/fixtures/r2_3_ssa_equivalence.morac` for the reduced codec payload.
- Deleted `tests/fixtures/e2e/eval.mora` and `tests/fixtures/e2e/quasiquote.mora`; removed runtime homoiconicity sections from `tests/fixtures/e2e/lisp.mora`.
- Updated CLI help, builtin registry/signature, spec EBNF, pipeline equivalence, SSA, and tempdir-hygiene expectations for the removed surface.
- Refreshed `src/typeck/lint/any_census.json` and `tests/any_policy.rs`: 364 occurrences across 51 files; the fixed baseline remains 354 occurrences across 46 files. Removed eval host-binding and dynamic builtin signature entries, and updated shifted line references.
- `tests/test_classification.json` removes the deleted `diag_eval`, `repl_eof_exit`, and `repl_multiline` file entries and classifies `tests/runtime_precompiled_only.rs` as `Contract`.
- `tests/frontend_rewrite_test_migration.rs` now expects 2593 passed tests, 492 ledger entries, 454 additions, the exact 34 removals, and the exact 4 count-neutral semantic replacements.

## A10 accounting and deleted/added test verification

```text
baseline_passed = 2173
removed         = 34   (20 eval_removed + 14 repl_removed)
added           = 454
new_passed      = 2173 - 34 + 454 = 2593
```

R3-4 adds 11 net-new passed tests: 8 in `tests/runtime_precompiled_only.rs` and 3 static rejection tests for runtime quasiquote, HIR runtime quote, and removed source-surface forms. The existing `valid_specialized_conclusions_lower_and_dynamic_entrypoint_is_equivalent` entry is renamed to `valid_specialized_conclusions_lower_and_execute`; it remains in the added set and is not counted as a new test.

Four semantic replacements are count-neutral:

- BOM-less REPL input → BOM-less file input;
- REPL chunk global preservation → script dead-global ownership transfer;
- eval callback snapshot → first-class closure snapshot;
- combined imported-module typeck/runtime rejection → compile-time type error plus runtime missing-precompiled-module rejection.

An independent source comparison, including the untracked new test file, found 16 raw added and 39 raw removed test functions. Accounting for the four replacement pairs and the one renamed existing addition maps exactly to the ledger's 12 R3-4 added entries, 34 removed entries, and 4 replacements. The A10 guard's exact addition/removal/replacement lists pass.

## Verification

The full suite was not rerun during this report-and-commit subtask because no executable code changed. The retained log was independently aggregated:

```text
cargo test --all-targets -j 2 --no-fail-fast
log: target/r3-4-all-targets.log
exit code: 0
result blocks: 294
passed: 2593
failed: 0
ignored: 2
measured: 0
filtered: 0
```

Failed-target repair evidence:

```text
log: target/r3-4-failed-targets.log
targets: 18/18
passed: 152
failed: 0
```

Focused A10/classification/runtime verification:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification --test runtime_precompiled_only
log: target/r3-4-a10-classification.log
passed: 19
failed: 0
ignored: 0
```

Final static gates:

```text
cargo fmt --all -- --check
PASS
log: target/r3-4-fmt.log

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-4-clippy.log

git diff --check
PASS
log: target/r3-4-diff-check.log
```

## Known documentation follow-up for R4-4

Normative and toolchain documentation were intentionally not rewritten in R3-4. R4-4 must remove stale claims that the language/runtime currently provides `mora --repl`, runtime `eval`/`quote`/`read`, runtime quasiquote execution, and `Value::Code`, and must document compile-time macro quasiquote as the remaining meta-programming path.

Expected R4-4 surfaces include `docs/mora-spec.md`, `docs/core-kernel-contract.md`, `docs/influences.md`, `docs/std-library-spec.md`, `README.md`, `CHANGELOG.md`, and `docs/architecture-diagram.md`, with `tests/doc_link_hygiene.rs` guarding the removed-feature claims.

## Concerns

No R3-4 code or verification concern remains. The only pending item is the planned R4-4 documentation migration. No push or merge was performed.

## Fix Round 1 — Codec v7 and Serialized Verification

Status: **DONE**.

R3-4 necessarily introduced the v7 wire layout: it removed `preserve_globals_at_exit` and `local_names` from the codec payload while `BYTECODE_VERSION` was still 6. Fix Round 1 advances `BYTECODE_VERSION` to 7 without placeholder fields or compatibility decoding branches. Older artifacts are rejected at the version gate and must be rebuilt from source.

Changes:

- Added `tests/fixtures/r2_3_ssa_equivalence_v6.morac`, the real v6 artifact from `fbda7ff`, and strengthened `stale_bytecode_version_is_rejected_before_any_decode` to require the exact version-gate diagnosis before payload decoding. RED evidence is retained at `target/r3-4-fix-round-1-red.log`; against v6 the fixture reached incompatible payload decoding instead of the version gate.
- Updated codec round-trip/header assertions and the CLI header test to v7, regenerated `tests/fixtures/r2_3_ssa_equivalence.morac`, and updated the wire-version comment.
- A10 and classification metadata are unchanged because no net tests were added or removed; two existing tests were renamed from v6 to v7. The verified baseline remains 2593 passed tests, 492 ledger entries, and 454 additions. Focused A10 and classification guards passed 7/7 and 4/4.
- R5-1 remains responsible for the final v7 typed-conclusion payload fields, dual-constant synchronization, and full v7 acceptance. Those later-task changes were not implemented here.

Final serialized verification:

```text
cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-4-fix-round-1-all-targets.log
exit code: 0
result blocks: 294
passed: 2593
failed: 0
ignored: 2
measured: 0
filtered: 0
```

Final static gates:

```text
cargo fmt --all -- --check
PASS
log: target/r3-4-fix-round-1-fmt.log

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-4-fix-round-1-clippy.log

git diff --check
PASS
log: target/r3-4-fix-round-1-diff-check.log
```

No R3-5 or later task was implemented. No push or merge was performed.

## Final Acceptance

- Final verdict: **APPROVE / clean**
- Final HEAD: `e5cfc153f8c98ef1d5dde62edad078b2328e407d`
- Serialized full suite: 294 result blocks, 2593 passed, 0 failed, 2 ignored
- Final re-review: `task-R3-4-fix-round-1-rereview.md`

## Final Gate and Cleanup

- Final plan gate: **PASS**, exit code 0, review verdict `clean`.
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R3-4-gate.log`.
- Cleanup: exit code 0; removed 22957 files, 13.1GiB total.
- Cleanup log: `.superpowers/sdd/cleanup.log`.
- Cleanup note: the first invocation was refused because `target/CACHEDIR.TAG` was missing. The standard cache-directory tag was restored and the cleanup command was rerun successfully.
