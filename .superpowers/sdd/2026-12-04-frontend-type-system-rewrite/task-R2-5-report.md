# Task R2-5 Report — Labeled Loops End to End

## Status

DONE. R2-5 is implemented and the complete serialized all-target suite is green. No R2-6 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Scope

Implemented labeled loops across the parser, owned HIR, and Control SSA MIR:

- `src/syntax/parser.rs`
- `src/syntax/parser/loops.rs` (new parser submodule, keeping `parser.rs` within the 2000-effective-line budget)
- `src/hir/node.rs`, `src/hir/mod.rs`, `src/hir/lower/{mod,stmt}.rs`
- `src/hir/{clone,walk,kernel}.rs` and type-checker pattern matches updated for the new HIR shape
- `src/mir/control/lower/{state,stmt}.rs`
- `tests/labeled_loops.rs` (new Contract test target)
- A10 ledger, expected test inventory, test classification, and the two directly affected defect probes

## Label identity and resolution design

### `LabelId`

`LabelId` is a non-zero `u32` newtype derived from the label token's unique source byte offset plus one. It is independent of variable names and stable across explicit HIR reidentification/cloning. Loop declarations and jump references therefore keep pointing at the same loop without introducing a variable-namespace side table.

### HIR shape

- `HirStmtKind::Loop` and `HirStmtKind::While` carry `label: Option<LabelId>`.
- `HirStmtKind::Break { label: Option<LabelId> }` and `HirStmtKind::Continue { label: Option<LabelId> }` replace the old string sentinel.
- `loop {}` is represented as `while true {}` in HIR, so it shares the established loop typechecking, MIR lowering, label identity, and jump-target path rather than creating a second runtime loop semantic.

### Nearest-visible resolution

HIR lowering walks the CST ancestor chain from each labeled jump:

- the nearest enclosing `for` / `while` / `loop` with the same label wins;
- duplicate nested spellings shadow outer labels;
- `FnDef`, `ClosureExpr`, `KernelDef`, and `MacroDef` are function boundaries and are never crossed for resolution;
- if a same-named label exists only beyond a function boundary, the diagnostic says it cannot cross a function boundary;
- otherwise the label is reported as unresolved;
- no unresolved label falls back to the innermost loop.

### MIR targets

`LoopTargets` now carries `Option<LabelId>` alongside the continue/break basic blocks. Labeled jumps search the current function's loop stack from innermost to outermost for the resolved `LabelId`; unlabeled jumps still use only the last loop. Missing labeled targets fail closed during MIR lowering instead of silently selecting another loop.

GPU kernel loops have no label-capable kernel IR representation, so labeled kernel loops are rejected visibly rather than silently dropping the label.

## Parser behavior

- Accepts `'outer:` only before `for`, `while`, or `loop`.
- Keeps the label as a direct `Lifetime` child token of the loop CST node.
- Parses `break 'outer` and `continue 'outer` as label-only jump suffixes.
- Rejects `break 1 + 2`, `continue value`, `break 'outer + 1`, and other non-label suffixes with contextual CST diagnostics.
- Leaves `return <expr>` parsing unchanged.
- Preserves existing unlabeled `for` / `while` behavior.

## New Contract tests

`tests/labeled_loops.rs` contains 12 tests:

1. `labeled_break_targets_nearest_visible_loop_and_cannot_cross_function`
2. `labeled_continue_targets_the_correct_loop`
3. `nested_labels_resolve_to_the_nearest_visible_loop`
4. `label_and_variable_namespaces_do_not_collide`
5. `cross_function_label_jumps_are_rejected`
6. `non_label_jump_suffixes_are_syntax_errors`
7. `unlabeled_break_and_continue_behavior_is_unchanged`
8. `labeled_infinite_loop_break_runs_following_statement`
9. `hir_accepts_labeled_loops_and_jumps`
10. `unresolved_labels_fail_during_hir_lowering`
11. `unsupported_kernel_labels_fail_visibly`
12. `parser_accepts_labels_only_on_loops`

The tests use real CST, HIR, pipeline/lowering, verifier, VM, and `run_main_task` boundaries. The HIR test directly asserts distinct label identities and exact break/continue target equality.

## TDD evidence

`target/r2-5-red.log` retains the authentic pre-implementation focused run:

```text
running 11 tests
1 passed; 10 failed; 0 ignored
```

The unlabeled regression passed before implementation; every new labeled-loop behavior failed for the expected missing parser/HIR/MIR support. The additional kernel-label negative test was also observed failing before kernel rejection was implemented.

The first full-suite run exposed two defect probes that intentionally recorded the old silent-suffix behavior (`v3_39_break_label` and `v3_49_break_expr_suffix`). Both were converted from Known-defect success probes to Regression compile-error probes with exact parse diagnostics, as required by the new contract. The final full suite is green.

## A10 accounting

All 12 new passed tests are registered as `added`; the file is classified as Contract.

```text
baseline_passed = 2173
removed = 0
added = 326
new_passed = 2173 - 0 + 326 = 2499
```

`tests/frontend_rewrite_test_migration.rs` expects 326 ledger entries and 2499 passed tests. The A10 ledger and classification guards pass.

## Verification

```text
cargo test --test labeled_loops --test nested_loop_jumps --test continue_semantics --test frontend_rewrite_test_migration --test hir_lowering_regression --test cst_hir_frontend_gaps --test lowering_new_path --test core_architecture_guard --no-fail-fast
log: target/r2-5-focused.log
8 targets; 128 passed; 0 failed; 0 ignored

cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-5-all-targets.log
exit: 0
summaries: 289
passed: 2499
failed: 0
ignored: 2
expected_passed: 2499
A10: confirmed

git diff --check
PASS
```

## Concerns

None. Labeled GPU kernel loops are explicitly rejected as unsupported; no label semantics are silently discarded.

## Fix Round 1 — Shared Boundaries and Fail-Closed Jump Lowering

### Scope

Implemented only the R2-5 Fix Round 1 findings and their regressions. No R2-6 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

Base HEAD: `69f382021214407f57a383dae63ce8f2de749214`

### Root fixes

- Added `src/hir/boundaries.rs` as the authoritative control-function boundary definition for CST and HIR. It covers functions, closures, kernels, macros, `no_grad`, `defer`, `handle` bodies/handlers, `select` arms, workers, transactions, and worker-bearing `parallel` sequence segments.
- MIR now derives child `FunctionKind`s from the same boundary definition through `src/mir/control/lower/function_kind.rs`; parallel worker detection also lives in the shared module. Worker-free `parallel` bodies remain inline and preserve valid outer-label jumps.
- HIR label resolution stops at every shared boundary while still reporting the source-level label name and span. MIR's fallback unresolved-label diagnostic no longer prints internal `LabelId` values.
- Direct `parse_hir` now rejects CST recovery nodes and expression suffixes on `break` / `continue` with a spanned `HirLowerError` instead of returning a successful `HirProgram`.
- LSP's existing fail-closed projection now receives those HIR errors, leaving both the symbol tree and typed snapshot empty for malformed jumps. A dedicated `CachedDocumentTree` regression verifies this behavior.

### Regression coverage

`tests/labeled_loops.rs` now contains 22 tests. Fix Round 1 adds ten integration tests: six requested construct regressions, worker-bearing parallel sequence rejection, worker-free parallel preservation, local-label preservation inside boundaries, and direct `parse_hir` malformed-suffix rejection. `src/lsp/document.rs` adds one LSP snapshot regression.

The boundary tests exercise both `break` and `continue`; handle and transaction tests cover both body/handler and body/compensation. Every rejection asserts HIR and pipeline/MIR agreement, a source span, the source label name, and no `LabelId` leakage.

The explicit `unlabeled_break_and_continue_behavior_is_unchanged` override is now Regression. All new defect-counterexample tests also have explicit Regression overrides; valid-behavior coverage remains Contract.

### TDD evidence

`target/r2-5-fix-round-1-red.log` retains the authentic pre-implementation focused run:

```text
tests/labeled_loops.rs: 14 passed; 8 failed; 0 ignored
LSP malformed-jump test: 0 passed; 1 failed; 0 ignored
```

The eight integration failures are the six requested boundaries, worker-bearing parallel sequences, and direct malformed-suffix lowering. The LSP failure demonstrates that invalid jump HIR previously produced a nonempty symbol tree.

### A10 accounting

Fix Round 1 adds 11 passed tests. Current totals:

```text
baseline_passed = 2173
removed = 0
added = 337
new_passed = 2173 - 0 + 337 = 2510
```

`tests/frontend_rewrite_test_migration.rs` now expects 337 ledger entries and 2510 passed tests. The A10 ledger and classification guards pass.

### Verification

```text
cargo test --test labeled_loops --test nested_loop_jumps --test continue_semantics --test hir_lowering_regression --test cst_hir_frontend_gaps --test lowering_new_path --test lsp_syntax_diagnostics --no-fail-fast
7 targets; 135 passed; 0 failed; 0 ignored

cargo test --test core_architecture_guard --test labeled_loops --test frontend_rewrite_test_migration --test test_classification --no-fail-fast
4 targets; 41 passed; 0 failed; 0 ignored

cargo fmt --all
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-5-fix-round-1-all-targets.log
summaries: 289
passed: 2510
failed: 0
ignored: 2
expected_passed: 2510
A10: confirmed

git diff --check
PASS
```

### Concerns

None for Fix Round 1.

## Final Acceptance Verdict

Verdict: **APPROVE**. R2-5 acceptance is approved with no open Critical or Important findings. Full-suite baseline: 289 summaries; 2510 passed; 0 failed; 2 ignored.

The full-mode gate requires an empty `git status --porcelain`; this verdict was therefore committed as `760aac559d8cff571d6ad94f389fd021917cc346` before the gate ran.

## Final Plan Gate and Cleanup

### Plan gate

- Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/plan_task_gate.ps1 -PlanPath docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md -TaskId R2-5 -ReportPath .superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R2-5-report.md -ReviewVerdict clean -Worktree D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Exit code: `0`
- Result: `PASS`
- Mode: full (`ValidateOnly: False`)
- Gate profile: `pre-R4-4`
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R2-5-gate.log` (entry at `2026-12-08T03:07:23.2431140+00:00`)
- Passed commands: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets -j 1 --no-fail-fast`, and `cargo test --test core_architecture_guard --test agent_context_authority`.
- Full-suite result: 289 summaries; 2510 passed; 0 failed; 2 ignored.

### Cleanup

- Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/clean_build_artifacts.ps1 -Worktree D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Exit code: `0`
- Result: removed `22514` files, `11.5 GiB` total.
- `target/` is absent after cleanup; the preserved gate log remains present.
- Cleanup log: `.superpowers/sdd/cleanup.log` (entry at `2026-12-08T03:08:28.8293444+00:00`).

No push, merge, or main-checkout modification was performed. R2-6 and later tasks were not started.
