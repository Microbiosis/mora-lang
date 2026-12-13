# Final Review Fix Round 1 — Resume Report

## Status

**READY_TO_COMMIT.** The preserved uncommitted fix was inspected and completed. The only remaining implementation defect was verified `any_census.json` line-number drift after code movement; it is fixed without adding, removing, reclassifying, or suppressing Any occurrences. All required focused/static/full validations are green. The requested commit hash is returned separately after commit.

## Scope, base, and history

- Worktree: `D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Branch: `frontend-type-system-rewrite`
- Base HEAD: `988770eb3d7ce1f27e2403ecd08e592eb002cf6b`
- Requested commit message: `fix: remove lowering typeck dependency`
- No push, merge, rebase, amend, reset, or history rewrite was performed in this lane.

## Preserved fix verified

- `src/mir/control/lower/**` contains zero `crate::typeck` references.
- Neutral impl identity helpers live in `src/common/impl_identity.rs` and are re-exported for existing typeck callers.
- Neutral tensor witness/plan validation and builtin-signature evidence live in `src/common/results.rs`; lowering consumes that evidence without calling `typeck`.
- `MethodEffectKey` and `ImplMethodKey` are consumed from `common::results` in lowering.
- `tests/core_architecture_guard.rs` lexically masks comments and string/raw-string/byte-string literals while preserving line numbers, scans every real `crate::` path, and retains the permanent structural assertions.
- Two new architecture-guard Contract tests are registered in `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`, and `tests/test_classification.json`.
- Fail-closed regressions cover builtin-signature evidence and tensor operand evidence.

## Any census line-number drift

Only ledger line numbers and the matching hard-coded `any_policy` assertion were changed. Snippets, counts, classifications, reasons, and baseline flags are unchanged.

| Path | Old line(s) | Current line(s) |
|---|---:|---:|
| `src/mir/control/lower/state.rs` | 1759, 1866 | 1733, 1840 |
| `src/typeck/hir_hm/method_dispatch.rs` | 38, 1013, 1019, 1024, 1186, 1262, 1263, 1276, 1317 | 42, 1039, 1045, 1050, 1212, 1288, 1289, 1302, 1343 |
| `src/typeck/rules/traits.rs` | 268 | 192 |

## Focused validation

Command:

```text
cargo test --test core_architecture_guard --test lowering_typed_results --test tensor_rules_v2 --test numeric_cast_result --test typeck_results_contract --test macro_hygiene --test runtime_precompiled_only --test bytecode_v7 --test any_policy --test frontend_rewrite_test_migration --test test_classification --test doc_link_hygiene --test agent_context_authority -j 1 --no-fail-fast
```

Result: **13 result blocks / 166 passed / 0 failed / 0 ignored**, exit 0.

| Target | Passed |
|---|---:|
| `core_architecture_guard` | 11 |
| `lowering_typed_results` | 25 |
| `tensor_rules_v2` | 10 |
| `numeric_cast_result` | 29 |
| `typeck_results_contract` | 16 |
| `macro_hygiene` | 34 |
| `runtime_precompiled_only` | 8 |
| `bytecode_v7` | 2 |
| `any_policy` | 15 |
| `frontend_rewrite_test_migration` | 7 |
| `test_classification` | 4 |
| `doc_link_hygiene` | 1 |
| `agent_context_authority` | 4 |

Log: `target/final-review-fix-round-1-focused.log`

Standalone `cargo test --test any_policy`: **15 passed / 0 failed**, exit 0. Log: `target/final-review-fix-round-1-any-policy.log`.

RED evidence retained at `target/final-review-fix-round-1-red.log`; it records the old scanner missing the fully-qualified path and the old `mir -> typeck` hits.

## Static validation

| Command | Result | Log |
|---|---|---|
| `cargo check --all-targets` | exit 0 | `target/final-review-fix-round-1-check.log` |
| `cargo fmt --all -- --check` | exit 0 | `target/final-review-fix-round-1-fmt.log` |
| `cargo clippy --all-targets --all-features -- -D warnings` | exit 0 | `target/final-review-fix-round-1-clippy.log` |
| `cargo test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority -j 1 --no-fail-fast` | 16 passed / 0 failed; exit 0 | `target/final-review-fix-round-1-architecture-doc-guards.log` |
| `git diff --check` | exit 0 | `target/final-review-fix-round-1-diff-check.log` |

## Full serialized suite

Command:

```text
cargo test --all-targets -j 1 --no-fail-fast
```

Result: **303 result blocks / 2687 passed / 0 failed / 2 ignored / 0 measured / 0 filtered**, exit 0.

Log: `target/final-review-fix-round-1-all-targets.log`

The two ignored tests remain the intentional non-platform gates: `descendant_pipe_helper` and `switch_threading_is_faster_on_tight_loop`. A foreground invocation reached the 600-second tool timeout; the required command was rerun in the background and completed successfully into the required retained log.

## Acceptance evidence and disclosure

- Updated A1/A3/A4/A10/A12 in `docs/frontend-type-system-rewrite-migration-plan.md` with the new guard counts, zero lowering `typeck` references, fail-closed evidence, Any policy result, 2687-passed total, and 587 ledger entries.
- Updated `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-4-report.md` with the same facts and the final-review fix logs.
- Disclosed the exact earlier R4-3 amend: `a2c59e8876c1adb19288c202637042e83d4baf85` was replaced by `5e0825295b68da2d1e02c2da7e953db67f2d6b49` at `2026-12-13 04:25:34 +0800`; no authorization record was found in the ledger/briefs.
- Narrowed all “no history rewrite” statements to R5-4 Step 0 and stated that Final Review Fix Round 1 performed no history rewrite.

## Changed paths

- `src/common/impl_identity.rs`
- `src/common/mod.rs`
- `src/common/results.rs`
- `src/mir/control/lower/mod.rs`
- `src/mir/control/lower/state.rs`
- `src/mir/control/lower/stmt.rs`
- `src/mir/control/lower/tensor.rs`
- `src/test_support.rs`
- `src/typeck/hir_hm/method_dispatch.rs`
- `src/typeck/lint/any_census.json`
- `src/typeck/rules/tensor.rs`
- `src/typeck/rules/traits.rs`
- `tests/any_policy.rs`
- `tests/core_architecture_guard.rs`
- `tests/frontend_rewrite_test_migration.json`
- `tests/frontend_rewrite_test_migration.rs`
- `tests/numeric_cast_result.rs`
- `tests/tensor_rules_v2.rs`
- `tests/test_classification.json`
- `tests/typeck_results_contract.rs`
- `docs/frontend-type-system-rewrite-migration-plan.md`
- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-4-report.md`
- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/final-review-fix-round-1-resume-report.md`

## Concerns

None for the requested fix. The pre-existing complete ADR dependency-whitelist proof limitation and the disclosed R4-3 authorization-record gap remain explicit non-code concerns.
