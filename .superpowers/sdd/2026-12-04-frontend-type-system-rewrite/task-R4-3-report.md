# Task R4-3 Report — Migrate std, examples and conformance to v2

## Status

Implementation complete; final formatting, Clippy, serialized all-target suite, flagship example, and diff checks are green.

## Scope and architecture

- Migrated all 31 versioned Mora files (`std` 16, `examples` 5, `tests/conformance` 10) to the v2 surface.
- Kept the single `ControlProgram` compilation/execution path. No runtime source compiler, source fallback, request-time analysis, or legacy HIR alias was added.
- Replaced `HirStmtKind::Import` / `Export` with `Module` / `Use` / `Public` and updated every producer and consumer.
- Extended the shared lossless CST parser for v2 named functions, `mod` / `use` / `pub`, `let mut`, `#[tag(...)]`, and brace-delimited declarations/control flow.
- Preserved module visibility, imported signatures/effect rows, library top-level rules, cycle detection, and deterministic ModuleGraph ordering.

## Delivered files

### Migration and CLI

- `src/migrate/mod.rs`
- `src/migrate/rules.rs`
- `src/migrate/corpus.rs`
- `src/migrate/diagnostic.rs`
- `src/cli/migrate.rs`
- `src/cli/mod.rs`
- `src/main.rs`
- `tests/corpus_migration.rs`

### Frontend and HIR

- `src/syntax/kind.rs`
- `src/syntax/lexer.rs`
- `src/syntax/lexer/keywords.rs`
- `src/syntax/parser.rs`
- `src/syntax/parser/decorators.rs`
- `src/syntax/parser/lookahead.rs`
- `src/syntax/parser/unpack.rs`
- `src/syntax/format.rs`
- `src/hir/node.rs`
- `src/hir/clone.rs`
- `src/hir/walk.rs`
- `src/hir/lower/mod.rs`
- `src/hir/lower/stmt.rs`
- `src/hir/lower/expr.rs`
- `src/pipeline.rs`
- `src/mir/control/lower/stmt.rs`
- `src/mir/control/lower/state.rs`
- `src/typeck/**`
- `src/lsp/analysis/index.rs`
- `src/lsp/providers/completion.rs`

### Corpus and tests

- `std/**/*.mora`
- `examples/**/*.mora`
- `tests/conformance/*.mora`
- `tests/corpus_migration.rs`
- `tests/conformance_matrix.rs`
- `tests/cst_hir_frontend_gaps.rs`
- `tests/cst_hir_statement_parity.rs`
- `tests/frontend_gaps.rs`
- `tests/frontend_rewrite_test_migration.json`
- `tests/frontend_rewrite_test_migration.rs`
- `tests/test_classification.json`
- `tests/stage3c_traits_structs_slices_autograd.rs`
- Other affected HIR/typecheck/LSP tests updated only for the renamed HIR variants.

## Mechanical migration

The completed migrator covers:

- `task` → `fn`
- `import` → `mod`
- `export` → `pub` for `fn`, `let`, `struct`, `enum`, `type`, `trait`, `impl`, and `macro`
- `use` dependency parsing and ModuleGraph closure
- `assign place = expr` → `place = expr`
- `@tag(...)` → `#[tag(...)]`
- legacy `end` / `then` / `with` / `in` block delimiters → braces where required by the migrated corpus
- labels → `'label`
- legacy `--` comments remain supported by the skeleton, but the already-completed R1-6 corpus comment migration was not repeated.

The corpus pass is CST-guided: it derives block boundaries from the existing lossless CST, preserves untouched source bytes, maps diagnostic spans through prior edits, and fails closed on lexical/CST errors, malformed headers, invalid literals, partially written casts, and unsupported contextual constructs.

Residual corpus fixes:

- Added the missing outer `end` around the nested `compose` closure in `tests/conformance/functions_closures.mora` before mechanical migration.
- Fixed brace-form `unpack` lowering so the body is recognized after `{` and the following statement is not consumed.
- Fixed v2 effect-row and type parsing to stop before `{` / `#[`.
- Added brace-form `impl`, `trait`, `struct`, `enum`, `macro`, `kernel`, `if`, `for`, `while`, `match`, `select`, `unpack`, and closure handling required by the corpus.
- Added `Hash` token support and `#[tag]` parsing/lowering while retaining the legacy `@tag` parser for non-versioned tests until R5-2.

## HIR representation

- `HirStmtKind::Module(String)` and `HirStmtKind::Use(String)` are the only module-dependency nodes.
- `HirStmtKind::Public { names, decl }` is the only visibility wrapper.
- Updated clone/drop/walk, pipeline import discovery, ModuleGraph, library rules, macro expansion/hygiene/templates, typechecking, MIR lowering/state, and LSP symbol projection.
- No `HirStmtKind::Import` or `HirStmtKind::Export` remains.

## LSP

- Canonical completion keywords now recommend `fn`, `mod`, `use`, `pub`, `mut`, and the remaining v2 surface.
- Removed recommendations for `task`, `import`, `export`, `assign`, `then`, `end`, `do`, and `with`.
- Extended the existing completion contract test to assert both additions and removals.

## TDD evidence

Initial RED run:

```text
cargo test --test corpus_migration
2 passed; 3 failed
```

The failures were the expected legacy corpus parse failures, missing exported-declaration migration, and missing pipe-clean CLI. Full output: `target/r4-3-red.log`.

Focused GREEN runs:

```text
cargo test --test corpus_migration --test conformance_matrix --test std_library_conformance --test migrate_v2_skeleton
47 passed; 0 failed

cargo test --test module_graph --test library_module_rules --test std_library_module_rules \
  --test module_return_types_match_runtime --test module_methods_introspection \
  --test module_methods_d175 --test module_method_signatures \
  --test module_method_groups_single_table --test b3_cross_module_nominal \
  --test macro_hygiene --test macro_body_typeck --test lsp_incremental \
  --test lsp_no_reparse --test lsp_syntax_diagnostics
all passed

cargo test --test runtime_precompiled_only --test w2_5_closure_and_safety
21 passed; 0 failed

cargo test --lib
548 passed; 0 failed

cargo test --test test_classification --test frontend_rewrite_test_migration --test cli_help_completeness
13 passed; 0 failed
```

Example execution:

```text
cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
E2E LLM Train-Serialize-Serve PASS
```

The example completed tokenizer training, mini causal LM training, Safetensors/GGUF round-trip, live HTTP/SSE serving, RadixAttention, MCP, and trace stages.

## Classification and A10

- Registered `tests/corpus_migration.rs` as `Contract` in `tests/test_classification.json`.
- Added all eight new passed tests to `tests/frontend_rewrite_test_migration.json` as `Task R4-3`.
- Updated the A10 expectation to `2_659` passed tests (`2_173 - 34 + 520`).
- Updated exact ledger counts to 558 entries / 520 additions.

## Resume verification fixes

- Split named-function and parameter parsing into `src/syntax/parser/functions.rs`, keeping `src/syntax/parser.rs` within the 2,000-line architecture budget.
- Formatted all 31 versioned corpus files with the shared v2 formatter; standard-library and example format gates now pass.
- Updated standard-library dependency scanning to read v2 `Module` / `Use` HIR nodes instead of the removed `import` spelling.
- Migrated the ADR-superseded `p1_union` and `v3_16_fn_decl` probes to v2 syntax and updated their declared expectations without promoting superseded behavior to Contract.
- Updated the syntax-form table for named `fn` support and retained a rejected legacy arrow-return form.

## Final verification

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
PASS: 299 result blocks; 2,659 passed; 0 failed; 2 ignored; 0 measured; 0 filtered
log: target/r4-3-all-targets.log (4,457 lines)

cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
PASS: E2E LLM Train-Serialize-Serve PASS
log: target/r4-3-flagship.log

git diff --check
PASS
```

## Commit

Commit message: `feat: migrate Mora corpus to frontend v2`.

## Concerns

None at implementation level. The legacy CST spellings remain parseable for the existing non-versioned test corpus until the planned R5-2 cutover, but they lower into the same v2 HIR nodes; there is no dual HIR representation or runtime compatibility path.

## Fix Round 1 final completion

The independent review's three blocking findings were addressed at the frontend boundary rather than preserved as compatibility behavior:

- Canonical named functions now use `fn name(...) -> T [effect_row]`; omitted rows are implicit `pure`, tuple returns and built-in/declared effect labels are covered, and the legacy `: T ! row` form is rejected.
- The v2 parser/HIR path no longer dispatches `task`, `import`, `export`, `@tag`, or `assign`; the mechanical migrator projects legacy tokens only while producing v2 source.
- `let mut` is represented in HIR and preserved through clone/walk/typecheck/lowering. Reassigned corpus bindings were migrated, mutable local/field/index assignment executes, and immutable roots fail with structured compile-time diagnostics.
- Versioned corpus files and affected Rust test sources were migrated to the canonical v2 surface; negative tests now assert rejection of removed forms.

### RED/GREEN evidence

The remaining-target focused log recorded 106 result blocks with 1,086 passed, 7 failed, and 4 ignored before the final fixes. The five historically failing targets were rerun first and are all green:

```text
cargo test --test stress_runtime_and_ai --test test_classification \
  --test frontend_rewrite_test_migration --test any_policy \
  --test migrate_v2_skeleton --no-fail-fast
5 result blocks; 70 passed; 0 failed; 0 ignored
log: target/r4-3-fix-round-1-final-five-targets.log
```

Final verification:

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
PASS: 300 result blocks; 2,669 passed; 0 failed; 2 ignored; 0 measured; 0 filtered
exit: 0
log: target/r4-3-fix-round-1-all-targets.log (4,474 lines)

cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
PASS: E2E LLM Train-Serialize-Serve PASS
exit: 0
log: target/r4-3-fix-round-1-flagship.log

git diff --check
PASS
```

No CRLF/LF-only diff noise remained after the final checks.

### A10 and classification reconciliation

- Updated the A10 expectation to `2_669 = 2_173 - 34 + 530`.
- Updated the migration ledger to 568 entries / 530 additions and registered the six Fix Round 1 tests added after the R4-3 base commit: five canonical-syntax/migration contracts in `tests/corpus_migration.rs` and the double-minus lexer regression in `tests/lexer_char_comment_blocks.rs`.
- Updated `tests/test_classification.json` notes for the canonical corpus, syntax-form, lexer, and `let mut` contracts; the existing Contract classifications remain intact.
- Recomputed the final counts directly from all 300 `test result:` blocks in the complete serialized log.

Commit message: `fix: align corpus migration with frontend v2 syntax`.

## Fix Round 2 final completion

The independent re-review's two blocking findings were fixed at their owning boundaries:

- Effect analysis now applies ADR §7's omitted-row default in both row computation and body validation. `None` remains the lossless HIR representation of source omission, but it is no longer an inference bypass: functions, impl methods, and trait default bodies without a row are checked against `EffectRow::Empty`, and effectful bodies are rejected with the same diagnostic shape as explicit `pure`.
- LSP assignment projection now traverses every `HirPlace::Index` expression while preserving source order, the root-place reference, and RHS traversal. Index variables therefore participate in references, hover, definition, and rename.
- Effectful standard-library and test fixtures were migrated to explicit rows rather than grandfathering inferred behavior. In-memory codecs remain pure; file/network/TLS, channel/spawn, random, and tensor-mutation effects are declared at their real boundaries.

### RED/GREEN evidence

The new regressions were first run against the unfixed implementation:

```text
cargo test --test effect_row_spec --test lsp_no_reparse --no-fail-fast
2 targets failed
- omitted_effect_row_rejects_effectful_body: expected implicit-pure diagnostic, got no errors
- assignment_index_expression_supports_references_hover_and_rename: rename returned [], expected declaration and both uses
log: target/r4-3-fix-round-2-red.log
```

A diagnostic serialized all-target run then isolated the remaining migration work:

```text
300 result blocks; 2,665 passed; 7 failed; 2 ignored
log: target/r4-3-fix-round-2-diagnostic-all-targets.log
```

After adding the explicit rows and rerunning the affected targets, the focused effect-row, corpus, LSP, typeck, and lowering suite was green:

```text
11 result blocks; 143 passed; 0 failed; 0 ignored
log: target/r4-3-fix-round-2-focused.log
```

Final verification:

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r4-3-fix-round-2-clippy.log

cargo test --all-targets -j 1 --no-fail-fast
PASS: 300 result blocks; 2,672 passed; 0 failed; 2 ignored; 0 measured; 0 filtered
exit: 0
log: target/r4-3-fix-round-2-all-targets.log (4,476 lines)

cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
PASS: E2E LLM Train-Serialize-Serve PASS
exit: 0
log: target/r4-3-fix-round-2-flagship.log

git diff --check
PASS
```

### A10 and classification reconciliation

- Updated the A10 expectation to `2_672 = 2_173 - 34 + 533`.
- Updated the migration ledger to 571 entries / 533 additions and registered the three Fix Round 2 tests: omitted-row pure success, omitted-row effectful failure, and assignment-index navigation.
- Added per-test Regression classifications for those three tests and updated the effect-row/LSP file notes.

Commit message: `fix: enforce pure defaults and LSP place projection`.

## Final acceptance

- Final verdict: **APPROVE / clean**
- Final HEAD: `09359a1357d8be613ccfa3508cd15d96896d104a`
- Full serialized suite: `target/r4-3-fix-round-2-all-targets.log`; 300 result blocks; 2,672 passed, 0 failed, 2 ignored; exit 0.
- Flagship example: `cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora`; `E2E LLM Train-Serialize-Serve PASS`; exit 0; log: `target/r4-3-fix-round-2-flagship.log`.
- Independent Fix Round 2 re-review: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-3-fix-round-2-rereview.md`; **APPROVE / clean**.
- Preconditions: HEAD matches the supplied approved implementation HEAD, the re-review range ends at that HEAD, the worktree is clean before bookkeeping, and no R4-4 work has started.

## Final gate and cleanup

- Final plan gate: **PASS**, exit code `0`, review verdict `clean`, run from acceptance HEAD `5e0825295b68da2d1e02c2da7e953db67f2d6b49`.
- Gate log: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-3-gate.log`.
- Gate suite: 302 result blocks; 2,684 passed, 0 failed, 2 ignored; exit 0.
- Cleanup: **PASS**, exit code `0`; removed 24,668 files, 14.3 GiB total.
- Cleanup log: `.superpowers/sdd/cleanup.log`.
- Cleanup note: the first cleanup attempt exited `101` because `target/CACHEDIR.TAG` was missing; the standard Cargo cache-directory tag was restored and the cleanup script was rerun successfully. `target/` is absent.
- Worktree was clean before final gate/cleanup bookkeeping.
