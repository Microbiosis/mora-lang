# Task R5-3 Report — Retire Phase Mechanism and Rewrite Structural Guards

## Status

**DONE_WITH_CONCERNS.** The phase mechanism is retired from the active core guard and contract, the permanent structural guard is green, and the full serialized suite passes. The concern is that the repository still has ADR dependency-convergence edges outside the guard's existing `use crate::` matrix; this task does not claim those edges are resolved.

Base HEAD: `4d88d2ace1cf74032efd6dc684314993ccab8646`.

No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Implementation

- Removed `CURRENT_PHASE`, `CUTOVER_COMPLETE`, the `Allow` type, the `ALLOW` table, all allow/phase helper functions, and the phase-only allow-list test from `tests/core_architecture_guard.rs`.
- Removed the R0-5 phase-checklist test and the transitional `ApiStatus` scaffolding.
- Renamed and simplified the dependency guard to `dependency_edges_are_clean`; every forbidden edge in the existing matrix now fails directly with no exemption path.
- Added `frontend_v2_structural_invariants_hold_without_phase_state` as the permanent aggregate structural guard. It verifies:
  - the active guard and contract contain no retired phase tokens or allow machinery;
  - the dependency matrix has zero forbidden `use crate::` edges;
  - `TypeckResults` has one neutral definition in `src/common/results.rs`, is produced by `typeck`, and is mandatorily consumed by `lower_typed`;
  - compile-time hygienic macro expansion exists and runtime macro symbols are absent;
  - runtime execution accepts precompiled `ControlProgram` values and precompiled modules only;
  - `SourceCompiler`, dynamic eval/REPL helpers, runtime code-data variants, and related symbols are absent;
  - codec and guard bytecode versions are both 7, the version gate rejects mismatches, and the v6 rejection fixture/test remains present;
  - all legacy paths, legacy symbols, and old migration-gate test files remain deleted.
- Updated `docs/core-kernel-contract.md` to describe permanent invariants rather than a phase model, renamed the deletion and criteria sections, and removed all active phase constants and allow semantics.
- Updated `tests/doc_link_hygiene.rs` only to follow the renamed contract deletion-list heading.
- Updated A10 and classification:
  - the aggregate guard replaces the baseline phase allow-list test and the R0-5 phase-checklist test;
  - `tests/frontend_rewrite_test_migration.json` records it as `semantic_change_replacement`;
  - expected passed count is now 2,685;
  - `tests/test_classification.json` keeps the guard file as Contract and documents the permanent invariant coverage.

No replacement progress mechanism was introduced.

## TDD evidence

The new structural guard was added before the implementation rewrite and failed for the required reason:

```text
cargo test --test core_architecture_guard frontend_v2_structural_invariants_hold_without_phase_state
log: target/r5-3-red.log
result: FAILED (0 passed, 1 failed)
reason: retired phase scaffolding remains: CURRENT_PHASE
```

After the rewrite, the exact same command passes:

```text
cargo test --test core_architecture_guard frontend_v2_structural_invariants_hold_without_phase_state
result: 1 passed, 0 failed, 8 filtered out
```

## Focused verification

```text
cargo test --test core_architecture_guard --test agent_context_authority --test doc_link_hygiene
PASS: 14 passed, 0 failed, 0 ignored

cargo test --test frontend_rewrite_test_migration --test test_classification
PASS: 11 passed, 0 failed, 0 ignored
```

Combined focused run:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification \
  --test core_architecture_guard --test agent_context_authority --test doc_link_hygiene
PASS: 25 passed, 0 failed, 0 ignored
```

Static and diff gates:

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

git diff --check
PASS
```

## Full serialized suite

```text
cargo test --all-targets -j 1 --no-fail-fast
log: target/r5-3-all-targets.log
exit code: 0
result blocks: 303
passed: 2685
failed: 0
ignored: 2
measured: 0
filtered: 0
```

Log evidence:

```text
lines: 4507
sha256: 9cbe01e2296b3bf7576939817cb3588e8bc692e12faf6f12cb503316977a38c8
```

A10 accounting matches the full suite:

```text
baseline_passed = 2173
removed         = 34
added           = 546
new_passed      = 2173 - 34 + 546 = 2685
ledger entries  = 585
```

## Changed paths

- `tests/core_architecture_guard.rs`
- `docs/core-kernel-contract.md`
- `tests/doc_link_hygiene.rs`
- `tests/frontend_rewrite_test_migration.json`
- `tests/frontend_rewrite_test_migration.rs`
- `tests/test_classification.json`
- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-3-report.md`

## Concerns

1. Full ADR dependency convergence remains unfinished. Production code still contains `common → error`, `error ↔ typeck`, `mir → typeck`, `mir/control/lower → value`, `lsp → runtime/value`, and runtime/value/flow coupling. The permanent guard preserves the existing strict `use crate::` forbidden-edge matrix, but it does not prove the complete ADR whitelist. `docs/core-kernel-contract.md` now states this limitation explicitly and points to `docs/architecture-diagram.md` §1.1 rather than claiming false completion.
2. The aggregate guard is intentionally source-structural and complements, rather than replaces, the behavioral suites `lowering_typed_results`, `macro_hygiene`, `runtime_precompiled_only`, and `bytecode_v7`.

## Final acceptance

- Verdict: **APPROVE / clean**; R5-3 is **COMPLETE**.
- Final approved implementation HEAD: `61ed970cbbe85d985d00ef2a2878323eae9bab7c`.
- Independent review: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-3-review.md` — **APPROVE**, reviewed commit `61ed970cbbe85d985d00ef2a2878323eae9bab7c`, with no open Critical or Important findings.
- Full serialized suite: `cargo test --all-targets -j 1 --no-fail-fast` — exit 0; 303 result blocks; 2,685 passed; 0 failed; 2 ignored; 0 measured; 0 filtered; log `target/r5-3-all-targets.log`, SHA-256 `9cbe01e2296b3bf7576939817cb3588e8bc692e12faf6f12cb503316977a38c8`. The retained log hash was rechecked during final acceptance.
- Guard results: `cargo test --test core_architecture_guard frontend_v2_structural_invariants_hold_without_phase_state` passed 1/1; the combined focused guard, authority, documentation, migration, and classification run passed 25/25; `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, and `git diff --check` passed.
- The existing R5-3 concerns above remain explicitly out of scope; this acceptance does not claim complete ADR dependency convergence.
- No R5-4 work has started.
