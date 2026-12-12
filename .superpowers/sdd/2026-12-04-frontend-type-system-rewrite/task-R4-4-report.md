# Task R4-4 Report — Migrate Normative Docs and Toolchain Documentation

## Status

Implementation complete with one explicitly recorded R5 concern. The R4-4 documentation guards, formatting, Clippy, complete serialized all-target suite, and diff checks are green.

## Scope

- Migrated `docs/mora-spec.md`, `docs/core-kernel-contract.md`, `docs/influences.md`, `docs/std-library-spec.md`, `README.md`, `CHANGELOG.md`, and `docs/architecture-diagram.md` to the frontend v2 / `MORABC02` v7 contract.
- Preserved historical material and added only new `CHANGELOG.md` entries.
- Made ADR transitions explicit for `ADR-macro-expansion-phase`, `ADR-strong-typing-policy`, `ADR-library-declaration-only`, the defect remediation mapping, the P6 plan, and the tree architecture plan.
- Updated `docs/README.md` and `docs/frontend-type-system-rewrite-migration-plan.md` so the Accepted ADR, Descriptive plan, and current R0–R5 status are distinguishable.
- Added `tests/doc_link_hygiene.rs` and registered its documentation contract in A10 and test classification.

## Documentation review corrections

- Kept the normative R5 target dependency DAG in `docs/core-kernel-contract.md` while explicitly separating it from current implementation state.
- Corrected `docs/architecture-diagram.md` §1.1 to record the actual production dependency scan instead of claiming that `common → error`, `mir → typeck`, `lsp → runtime/value`, and the runtime/value/flow cycles were already removed.
- Clarified that `src/common/results.rs` owns the neutral `TypeckResults` container and `src/hir/results.rs` is only the `NodeIdRef` specialization.
- Changed the core contract's final checklist to R5 acceptance criteria rather than asserting that every R5 item was already complete.
- Marked the ADR §16.1 core-contract and architecture-diagram items complete for R4-4 while leaving R5 implementation items unchecked.
- Updated the migration plan to show R0–R4 complete and R5 in progress, including the remaining dependency convergence and phase-mechanism retirement.
- Removed current-tense claims that `parallel` / `worker` / `transaction` / `atom` are already provided as v2 core primitives; the spec now states the normative standard-library direction without pretending R5 is complete.
- Normalized `README.md`, `docs/influences.md`, and `docs/mora-spec.md` from CRLF to LF without discarding substantive edits.

## Test and classification updates

- Updated the EBNF census/parity/surface/wellformedness guards for `fn`, `mod`, `use`, `pub`, effect rows, numeric `Result`, and removal of core `parallel` / `worker` / `transaction` productions.
- Replaced the remaining legacy `then` and closure-`end` examples in `tests/spec_ebnf_surface.rs` with canonical v2 forms and strengthened the named-function pipe assertion.
- Reclassified `tests/mora_syntax_forms.rs` as Characterization because it records transitional parser acceptance, including legacy spellings that remain until R5-2. Its non-vacuity guard and heterogeneous-literal type-check assertion remain Contract overrides.
- Updated the EBNF test classification notes to describe the v2 contracts they now enforce.

## TDD and focused evidence

The retained initial RED log is `target/r4-4-red.log`:

```text
docs_do_not_advertise_removed_runtime_features ... FAILED
docs/mora-spec.md still advertises removed runtime feature "mora --repl"
0 passed; 1 failed
```

Final focused documentation guards:

```text
cargo test --test doc_link_hygiene --test agent_context_authority --test readme_code_block_census --test spec_ebnf_census --test spec_ebnf_parity --test spec_ebnf_surface --test spec_ebnf_wellformedness
21 passed; 0 failed; 0 ignored
```

A10 and classification guards:

```text
cargo test --test test_classification --test frontend_rewrite_test_migration
11 passed; 0 failed; 0 ignored
```

Core architecture guard after the documentation-heading correction:

```text
cargo test --test core_architecture_guard
8 passed; 0 failed; 0 ignored
```

## A10 reconciliation

`tests/frontend_rewrite_test_migration.json` now contains:

```text
572 entries
534 added
20 eval_removed
14 repl_removed
4 semantic_change_replacement
```

The accounting identity is exact:

```text
2,673 = 2,173 - (20 + 14) + 534
```

The new `tests/doc_link_hygiene.rs::docs_do_not_advertise_removed_runtime_features` test is registered as an R4-4 `added` / `new_coverage` entry and the file is classified as Contract.

## Final verification

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
PASS: 301 result blocks; 2,673 passed; 0 failed; 2 ignored; 0 measured; 0 filtered
exit: 0
log: target/r4-4-all-targets.log (4,482 lines)

git diff --check
PASS
```

The first complete all-target attempt found one root-cause documentation failure: `tests/core_architecture_guard.rs` requires the exact heading `## 11. cutover 完成判据`. The heading was restored while retaining the R5-status clarification, the focused guard passed, and the complete suite was rerun to the green result above.

## Commit

Commit message: `docs: migrate normative docs to frontend v2`.

## Concerns

R5 target dependency convergence is not implemented yet. Current production code still has `common → error`, `error ↔ typeck`, `mir → typeck`, `mir/control/lower → value`, `lsp → runtime/value`, and runtime/value/flow cycles; the phase constants also remain. These are explicitly recorded in `docs/architecture-diagram.md` and `docs/core-kernel-contract.md` as R5 work, not hidden as completed R4-4 behavior.

## Fix Round 1

Independent review findings were addressed without amending the Accepted ADR:

- Replaced the R5 dependency table in `docs/core-kernel-contract.md` with the ADR §3.1 whitelist, recorded the separate ADR §4.2 `error → common` edge, and explicitly separated current production cycles from the R5 target.
- Replaced the legacy `--` comment in `docs/mora-spec.md`, migrated the `match expr with ... end` example in `docs/influences.md` to brace-form v2, and changed the current strong-typing example from `import "bad_mod"` to `mod "bad_mod"`.
- Qualified both parser-state passages: production still uses the lossless parser and accepts transitional legacy forms until R5-2; the normative v2 target remains distinct.
- Extended `tests/doc_link_hygiene.rs` to lock the exact ADR dependency rows, parser qualification, and removal of the reviewed legacy examples.

Fix Round 1 verification:

```text
cargo test --test doc_link_hygiene --test agent_context_authority --test readme_code_block_census
7 passed; 0 failed; 0 ignored

cargo test --test spec_ebnf_census --test spec_ebnf_parity --test spec_ebnf_surface --test spec_ebnf_wellformedness --test test_classification --test frontend_rewrite_test_migration --test core_architecture_guard
33 passed; 0 failed; 0 ignored

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
PASS: 301 result blocks; 2,673 passed; 0 failed; 2 ignored; 0 measured; 0 filtered
exit: 0
log: target/r4-4-fix-round-1-all-targets.log (4,482 lines)

git diff --check
PASS
```

## Fix Round 2

The independent re-review found that the parser-state qualification still grouped `task` and `import` with accepted transitional forms. Source and test evidence shows that the production lossless lexer classifies `task` and `import` as identifiers (`src/syntax/lexer/keywords.rs:86-95`), rejects named `task` declarations (`tests/mora_syntax_forms.rs:39-43`), and retains only `then` branches, unbraced `end`-terminated blocks, and `do … end` blocks as accepted historical forms (`src/syntax/parser.rs:799-864`, `src/syntax/parser.rs:1000-1069`, `src/syntax/parser.rs:1189-1219`, `src/syntax/parser/functions.rs:6-35`, `src/syntax/parser/select.rs:14-60`). Focused test evidence for those forms includes `tests/e2e.rs:674-759` and `tests/w2_4_scheduler_and_reactor.rs:474-526`.

- Narrowed both `docs/mora-spec.md` parser-state passages and both `docs/core-kernel-contract.md` parser-state passages to the accepted `then` / unbraced `end` / `do … end` forms.
- Explicitly recorded that `task` and `import` are ordinary identifiers in the production lossless lexer and that named `task` declarations and `import` declarations are not accepted.
- Kept the normative v2 target and the R5-2 production cutover distinct from current parser behavior.
- Updated `tests/doc_link_hygiene.rs` to lock the narrowed acceptance list, the `task` / `import` classification and rejection, and the removal of the overbroad wording.

Fix Round 2 verification:

```text
cargo test --test doc_link_hygiene
RED: 0 passed; 1 failed; 0 ignored
log: target/r4-4-fix-round-2-red.log

cargo test --test doc_link_hygiene --test mora_syntax_forms --test agent_context_authority --test readme_code_block_census --test spec_code_block_census
12 passed; 0 failed; 0 ignored
log: target/r4-4-fix-round-2-focused-docs.log

cargo test --test spec_ebnf_census --test spec_ebnf_parity --test spec_ebnf_surface --test spec_ebnf_wellformedness --test test_classification --test frontend_rewrite_test_migration --test core_architecture_guard
33 passed; 0 failed; 0 ignored
log: target/r4-4-fix-round-2-focused-guards.log

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
PASS: 301 result blocks; 2,673 passed; 0 failed; 2 ignored; 0 measured; 0 filtered
exit: 0
log: target/r4-4-fix-round-2-all-targets.log (4,482 lines)

git diff --check
PASS
```

No new concerns were introduced. The previously recorded R5 dependency-convergence work remains outstanding and is still explicitly documented as future R5 work.

## Final acceptance

- Verdict: **APPROVE / clean**.
- Final approved implementation HEAD: `f983ad60de5ce4e8712ae7781585bdab7a2443c5`.
- Independent Fix Round 2 re-review: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-4-fix-round-2-rereview.md`.
- Full serialized suite: `cargo test --all-targets -j 1 --no-fail-fast` — 301 result blocks; 2,673 passed; 0 failed; 2 ignored; 0 measured; 0 filtered; exit 0; log `target/r4-4-fix-round-2-all-targets.log` (4,482 lines).
- Documentation guards: `cargo test --test doc_link_hygiene --test mora_syntax_forms --test agent_context_authority --test readme_code_block_census --test spec_code_block_census` — 12 passed; 0 failed; 0 ignored; log `target/r4-4-fix-round-2-focused-docs.log`.
- Contract/classification/architecture guards: `cargo test --test spec_ebnf_census --test spec_ebnf_parity --test spec_ebnf_surface --test spec_ebnf_wellformedness --test test_classification --test frontend_rewrite_test_migration --test core_architecture_guard` — 33 passed; 0 failed; 0 ignored; log `target/r4-4-fix-round-2-focused-guards.log`.
- Formatting, Clippy, and `git diff --check`: PASS.

## Final gate and cleanup

- Final plan gate: exit 0; verdict **PASS** (`post-R4-4`, review verdict `clean`).
- Preserved gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-4-gate.log`.
- Cleanup: the first invocation exited 101 because `target/CACHEDIR.TAG` was missing after the gate; after restoring the standard Cargo cache-directory signature, the exact cleanup command was rerun and exited 0.
- Cleanup totals: 20,248 files removed; 13.9 GiB total.
- Post-cleanup verification: `target/` absent; worktree clean.
