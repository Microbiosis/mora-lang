# Task R2-8 Report — Close the R2 Frontend Type-System Vertical Slice

## Status

DONE_WITH_CONCERNS. The R2-8 vertical acceptance test is present and passes, A10/classification metadata is exact, and the required focused matrix is green. Final serialized all-target verification is recorded below.

No R3 or later task was implemented. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

Base HEAD: `32b0e3a8bdc9c35c614d9e07aa8aecfb6226a387`.

## Scope

R2-8 adds one end-to-end Contract gate, `tests/r2_vertical_slice.rs::r2_slice_passes_static_numeric_label_dict_and_format_gates`, and closes the R2 test/accounting metadata:

- `tests/r2_vertical_slice.rs` (new): one integrated acceptance test consuming R2-1 through R2-7.
- `tests/test_classification.json`: registers the new target as Contract.
- `tests/frontend_rewrite_test_migration.json`: registers the new passed test as `added` / `new_coverage`.
- `tests/frontend_rewrite_test_migration.rs`: updates the exact ledger inventory and expected passed count.
- This report: records R2-owned A1–A9 coverage, integration evidence, verification, A10, log path, and concerns.

The existing vertical test was not restarted, discarded, or replaced.

## R2-owned A1–A9 coverage matrix

A6–A8 are listed to make the phase boundary explicit. They are not R2-owned acceptance claims and were not implemented by R2-8.

| ID | R2 ownership / status | Evidence |
|---|---|---|
| A1 | Covered through the R0 probe gate and consumed by R2-8 | `tests/defect_probe_gates.rs` validates exactly 70 classified manifest entries and fixture coverage. The vertical test invokes the complete probe gate; the focused matrix independently passes it. |
| A2 | Covered by the R2 static type/lowering slice | Compile-error probes retain exit 2; runtime-error probes retain exit 1; success probes retain exit 0. R2-8 directly rejects numeric overflow, unknown dict methods, and non-positive dimensions statically. Full-suite `strong_typing` and `type_soundness` targets provide additional corpus evidence. |
| A3 | Covered by R2-2/R2-3 | `common::TypeckResults` has real producers and lowering consumers. The vertical test lowers a resolved method, verifies the `ControlProgram`, and proves that clearing `method_resolutions` fails closed. Full-suite `lowering_typed_results` and `core_architecture_guard` cover the complete conclusion-consumption boundary. |
| A4 | Covered by R2-7 | The vertical test runs the repository Any census, requires every occurrence to be classified, and requires default density linting to be clean. `tests/any_policy.rs` covers census drift, constructor families, public-signature recovery rejection, LSP projection filtering, and `L3002`. |
| A5 | Shared R1 foundation consumed by R2-8 | The vertical test proves CST lossless round-trip, HIR node-count/uniqueness, non-zero CST source identity, independent `NodeIdGen` instances, and formatter idempotence. Full-suite `cst_format`, `hir_identity`, and `hir_incremental` provide corpus-level evidence. |
| A6 | Not R2-owned; R3-3/R3-4 scope | Compile-time hygienic macros and removal of runtime code-data entry points are later-phase deliverables. R2-8 does not claim or implement them. |
| A7 | Not R2-owned; R3-1/R3-2/R3-4 scope | `ModuleGraph`, library top-level rules, and precompiled-only runtime module closure are later-phase deliverables. R2-8 does not claim or implement them. |
| A8 | Not R2-owned; R5-1 scope | Bytecode v7 and v6 rejection belong to the cutover phase. R2-8 does not claim or implement them. |
| A9 | Covered by the integrated R2 slice | The focused matrix passes numeric casts/L3001 (29), labeled loops (22), nullable dict indexing/unknown methods (9), positive dimensions (11), the 70-probe gate (17 passed, 1 ignored helper), and Any policy (15). The vertical test executes the integrated path end to end. |

The implementation plan's R2-8 interface says “one end-to-end gate for A1–A9,” while its scope instruction forbids starting macro, ModuleGraph, or later work and the acceptance matrix assigns A6–A8 to R3/R5. This report follows the explicit phase ownership and records the mismatch rather than silently claiming A6–A8 coverage.

## Integration evidence

The single R2-8 test verifies one continuous frontend-to-runtime path:

1. Runs the complete 70-probe layered gate.
2. Elaborates one polymorphic identity at `int` and `string`, checks producer callsite evidence, and requires a conclusion for every typed expression.
3. Uses the real bidirectional `Checker` to check a list against `list<int>`.
4. Parses a combined dict/labeled-loop fixture losslessly, checks HIR node identity/count/source identity, and checks independent node-id generators.
5. Lowers and verifies a resolved string method, then proves missing `method_resolutions` fails closed.
6. Rejects `1e19 as int` statically, gives `1.9 as int` the checked `Result<int, CastError>` type, and emits the non-blocking `L3001` warning for untrusted `to_int`.
7. Executes a nested labeled break through `ControlProgram` verification, VM execution, and `run_main_task`.
8. Infers nullable dict indexing, rejects an unknown static dict method with available-method guidance, and rejects zero dimensions while accepting positive dimensions.
9. Audits all implicit Any constructor occurrences and requires clean default density linting.
10. Proves formatter idempotence for the `--1` token-boundary fixture.

No production implementation gap remained when the inherited vertical test was finalized.

## TDD and focused evidence

R2-8 adds acceptance coverage only; it does not change production behavior. The vertical test already existed and passed before finalization, so no new red run is claimed or fabricated. Authentic R2-1 through R2-7 TDD and fix-round evidence remains in their task reports and `target/r2-*-red.log` / `target/r2-*-fix-round-*-red.log` logs.

A10/classification verification:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification
7 + 4 passed; 0 failed; 0 ignored
```

Required focused matrix:

```text
cargo test --test r2_vertical_slice --test defect_probe_gates --test numeric_cast_result --test labeled_loops --test dict_index_nullable --test negative_dim --test any_policy
log: target/r2-8-focused.log
7 targets; 104 passed; 0 failed; 1 ignored
```

The ignored test is the existing descendant-pipe subprocess helper in `defect_probe_gates`, not a skipped acceptance probe.

## A10 accounting and classification

Exactly one new R2-8 passed test is registered:

```text
tests/r2_vertical_slice.rs::r2_slice_passes_static_numeric_label_dict_and_format_gates
category: added
added_kind: new_coverage
class: Contract
```

Current ledger totals:

```text
baseline_passed = 2173
removed         = 0
added           = 375
new_passed      = 2173 - 0 + 375 = 2548
```

`tests/frontend_rewrite_test_migration.rs` expects 375 ledger entries and 2548 passed tests. The ledger and classification guards pass, including exact test-file coverage, unique names, non-empty reasons, valid added kinds, and override-target existence.

## Final verification

The complete serialized suite was already green and was not rerun during report-and-commit finalization because no executable code changed.

```text
cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-8-all-targets.log
exit code: 0
targets: 293
passed: 2548
failed: 0
ignored: 2
measured: 0
filtered: 0
A10 expected_passed: 2548
```

Fresh report-and-commit metadata verification:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification
7 + 4 passed; 0 failed; 0 ignored
```

The retained final checks are green:

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

git diff --check
PASS
```

## Concerns

- A6–A8 are explicitly outside R2 ownership; the R2-8 plan's “A1–A9” wording is broader than the phase-scoped implementation instruction and acceptance-matrix ownership.
- R2-7 retains 133 reviewed `rule_gap` Any occurrences. They are classified, reviewed debt rather than unclassified drift; default density linting is clean.
- R2-6 records that `docs/decisions/strong-typing-policy.md` still contains the pre-rewrite dict unknown-method exemption. The newer Accepted frontend rewrite ADR supersedes it; normative-document synchronization remains outside R2-8.

## Final acceptance verdict

APPROVE. Independent acceptance review found no open Critical or Important findings. The verified full-suite precondition is 293 targets, 2548 passed, 0 failed, and 2 ignored. No R3-1 or later task was started.

## Final Plan Gate and Cleanup

The verdict-only report update was committed as `da21b75b76dd33962fd6a616ed000023327092ca` before the gate so the full-mode gate saw a clean worktree. This results append was made after cleanup because the report is tracked.

### Plan gate

- Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/plan_task_gate.ps1 -PlanPath docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md -TaskId R2-8 -ReportPath .superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R2-8-report.md -ReviewVerdict clean -Worktree D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Exit code: `0`
- Result: `PASS`
- Mode: full (`ValidateOnly: False`)
- Gate profile: `pre-R4-4`
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R2-8-gate.log` (entry at `2026-12-09T05:12:44.2457520+00:00`)
- Passed commands: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets -j 1 --no-fail-fast`, and `cargo test --test core_architecture_guard --test agent_context_authority`.
- Full-suite result: 293 targets; 2548 passed; 0 failed; 2 ignored.
- Architecture guard result: 2 targets; 12 passed; 0 failed; 0 ignored.

### Cleanup

- Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/clean_build_artifacts.ps1 -Worktree D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Exit code: `0`
- Removed: `19710` files, `11.5 GiB` total.
- Cleanup log: `.superpowers/sdd/cleanup.log` (entry at `2026-12-09T05:13:45.1616888+00:00`)
- `target/` is absent after cleanup; the preserved gate log remains present.

No push, merge, main-checkout modification, R3-1 work, or later task was performed.
