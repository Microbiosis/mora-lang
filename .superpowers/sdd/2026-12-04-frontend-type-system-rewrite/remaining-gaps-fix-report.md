# Remaining Plan-Conformance Gaps Fix Report

Date: 2026-12-14
Branch: `main`
Base commit before fix: `023e8eb1dbdc2505fcf625cd56589d619b384a5f`

## Status

**COMPLETE.** All three remaining ADR §16.2 items (`std/manifest.json`, `tests/conformance_matrix.rs` + `tests/conformance/*.mora`, and `tests/hir_incremental.rs` vs ADR §9) have been resolved honestly in code, fixtures, manifest, ledger, and documentation. ADR §16 is now **42/42 checked** (`§16.1`: 16/16, `§16.2`: 26/26, 0 unchecked). All static gates, all 7 focused guards (**65 passed / 0 failed**), and the full serialized test suite (**311 result blocks / 2,783 passed / 0 failed / 2 ignored**) pass on `main`.

---

## 1. Changes per Item

### Item A — Refresh `std/manifest.json` and stale `@tag` prose (`std/manifest.json`, `std/json.mora`, `std/mcp.mora`)
- **`std/manifest.json`**:
  - `json` library: replaced stale `bridge` reference to deleted `src/flow/json.rs` with the actual current host implementation paths `src/common/json/` and `src/runtime/value/json.rs`.
  - `std_json` library: rewrote `degrade`, `why`, and `bridge` to describe the real current mechanism — `#[tag(json = "...")]` field metadata and the `json_encode_tagged` / `json_decode_tagged` runtime tag dictionary (`dict<string, dict<string, string>>`, obtainable via nominal struct `T::tags()` or supplied explicitly) — removing all references to removed `@tag(...)` syntax and non-existent `Struct::tags()`.
  - Recorded post-rewrite verification using the file's existing `conformance.review` convention (`"at": "2026-12-14"` and verified ancestor commit `023e8eb1dbdc2505fcf625cd56589d619b384a5f` in `conformance.review.note`) on `json`, `std_json`, and `mcp` without inventing non-schema fields.
- **`std/json.mora`** and **`std/mcp.mora`** (comment-only edits, zero behavioral changes):
  - Updated header and doc comments in `std/json.mora` to reference `#[tag(json = "...")]`, the runtime `dict<string, dict<string, string>>` tags contract, and `common::json` instead of removed `@tag(json=...)`, `Struct::tags()`, and `flow::json`.
  - Updated `std/mcp.mora` line 92 doc comment from `@tag(json=..., desc=..., optional=...)` to `#[tag(json = "...", desc = "...", optional = "...")]`.
- **Verification**: `tests/std_library_conformance.rs` (1/1, untouched guard), `tests/std_library_format.rs` (1/1, verifying canonical `mora fmt` S6.1 preservation), and `tests/std_library_tiers.rs` (5/5) all pass.

### Item B — Real six-stage verification in `tests/conformance_matrix.rs` and v2 fixture completion (`tests/conformance_matrix.rs`, 9 files under `tests/conformance/*.mora`)
- **Pre-existing v2 strong-typing defects found in 8 of the 10 fixtures**:
  - When previously run via `mora::test_support::elaborate_lenient`, 8 fixtures silently failed real typechecking due to heterogeneous trailing summary lists `[...]` (strong typing requires homogeneous `list<T>`), missing v2 effect-row declarations (`fn work` performing `async` via `sleep`; `fn ask_name` performing `Ask`; `fn log_and_ask` performing `Log, Ask`), a handler/body return type mismatch in `effects_handlers.mora`, and an unhandled top-level `log_and_ask("lbl")` call.
  - Fixed all 8 fixtures (plus stale comments in `functions_closures.mora` and `modules_visibility.mora`) while preserving every paradigm construct: converted trailing heterogeneous summary lists to homogeneous `list<string>` with `str(...)` (matching `traits_dyn_overload.mora`), declared exact v2 effect rows (`async`, `Ask`, `Log, Ask`), aligned handler/body return types, and wrapped `log_and_ask("lbl")` in nested `handle Ask` / `handle Log` handlers. All 10 fixtures now pass strict `compile_source` and exit 0 on `mora`.
- **`Elaborate` stage locked (`StageState::Asserted`, removed `AssertedTransitional` and `elaborate_lenient`)**:
  - Runs production `mora::typeck::hir_hm::infer_program` asserting **0 type errors** and **100% HIR expression node coverage**.
  - Runs production `mora::typeck::elaborate::elaborate(program, None)` to produce `TypedHirProgram`.
  - Enforces fail-closed conclusion consumption on every fixture:
    1. `lower_typed(&typed, &TypeckResults::new())` must fail closed with `"internal error"` citing `expr_types` or `method_effect_rows`.
    2. For every fixture exercising specialized lowering tables (`method_resolutions`, `trait_resolutions`, `cast_conclusions`, `tensor_witnesses`, `tensor_lowering_plans`, `method_effect_rows`), clears each table via `mora::test_support::clear_lowering_conclusion` and asserts `lower_typed` fails closed with `"internal error"` naming the cleared table (27 fail-closed conclusion checks total across the 10 fixtures).
- **Comment-immune `REQUIRED_SOURCE` structural checks**:
  - Added `code_without_comments(source: &str)` using Mora's lossless lexer (`mora::syntax::tokenize`, excluding `SyntaxKind::Comment` tokens).
  - Replaced comment-only fragments `"task "` (`functions_closures`) and `"! pure"` (`effects_handlers`) with real code-level v2 constructs (`"fn add"`, `"factor = 3"`, `"-> int pure"`, `"-> string Ask"`, `"fn work(x: int) -> int async"`).
  - Added regression guard `tests/conformance_matrix.rs::required_source_matching_ignores_comments` proving line and block comments cannot satisfy `REQUIRED_SOURCE`.
- **`Vm` stage (`StageState::Asserted`, 10/10 runnable)**:
  - Classified every fixture explicitly via `VmClassification::Runnable(...)`.
  - Compiles each fixture through production `mora::pipeline::compile_source(&source, None, OptLevel::None)` (resolving and precompiling `mod "std/io"` into `precompiled_modules`, zero `SourceCompiler`), executes on the v7 VM via `execute_program` + `run_main_task`, and asserts exact expected return values on all 10 fixtures.
- **`Lsp` stage (`StageState::Asserted`, 10/10 verified)**:
  - Verified from source (`src/lsp/analysis.rs`, `src/lsp/document.rs`, `src/lsp/server.rs`, `src/lsp/providers/*`) that the prior skip reason (`CachedDocumentTree / elaborate_for_lsp 尚未实现`) was completely stale.
  - Asserts for all 10 fixtures: `CachedDocumentTree::open` produces 0 syntax/CST/HIR/type errors, non-empty `AnalysisSnapshot.types`, and 0 leaked `Type::Unknown` / `Type::Error` recovery types; editing an unrelated peer module leaves `parse_calls` and CST/snapshot `Arc` pointers unchanged; incremental `did_change` on the fixture reuses unchanged top-level CST green nodes (`Arc::ptr_eq`) and matches a fresh open deterministically; and request handlers (`document_symbol_v3`, `hover_v3`, `semantic_tokens_v3`) on `DocumentState::for_test` leave `mora::lsp::document::build_counts()` unchanged.
- **Matrix summary**: **60 / 60** stage assertions passed (10 fixtures × 6 stages), **0 transitional**, **0 skipped**.

### Item C — Resolve `tests/hir_incremental.rs` vs. ADR §9 (`docs/decisions/frontend-type-system-rewrite.md`, `docs/frontend-type-system-rewrite-migration-plan.md`)
- **Investigation**: Verified across `src/hir/`, `src/syntax/reparse.rs`, and `src/lsp/document.rs` (lines 369–388: *"语义层没有增量算法：HIR 与类型推断都以整份新文本为输入"*) that HIR has no incremental diff/patch path, matching Normative ADR §3 and §9 (*"CST 增量重解析；HIR 与类型检查全量确定性重建"*).
- **Decision**: Did **not** create a misnamed or vacuous `tests/hir_incremental.rs`. Reconciled Normative ADR §16.2 line 487 and Descriptive migration plan §4.1 A5 row so both explicitly record the ADR §3/§9 decision and map A5's real invariants to the existing passing test files (`tests/cst_format.rs`, `tests/cst_format_v2.rs`, `tests/cst_incremental.rs`, `tests/hir_identity.rs`, `tests/hir_identity_v2.rs`, `tests/hir_clone.rs`, and `tests/lsp_incremental.rs`).

---

## 2. ADR §16.2 Final State for All Three Items

Programmatically counted on `docs/decisions/frontend-type-system-rewrite.md`: `§16.1` = **16/16 checked**, `§16.2` = **26/26 checked**, **0 unchecked** (42/42 total).

1. **Line 482 (`tests/conformance_matrix.rs` & `tests/conformance/*.mora`)**: `[x]` — all 10 fixtures pass strict production `infer_program` + `elaborate` (0 errors, 100% node coverage), fail-closed lowering conclusion consumption, comment-stripped `REQUIRED_SOURCE`, precompiled v7 VM execution, and `CachedDocumentTree` / zero-reparse LSP checks (60/60 asserted, 0 transitional, 0 skipped).
2. **Line 487 (`tests/cst_format.rs`, `tests/hir_identity.rs`, `tests/hir_incremental.rs`)**: `[x]` — explicitly records the ADR §3/§9 vs filename conflict (no HIR incremental path exists; CST is incrementally reparsed and HIR/typeck are deterministically rebuilt in full) and cites the real A5 deliverables (`cst_format`, `cst_format_v2`, `cst_incremental`, `hir_identity`, `hir_identity_v2`, `hir_clone`, `lsp_incremental`), reconciled with migration plan §4.1 A5.
3. **Line 496 (`std/manifest.json`)**: `[x]` — `json` host path updated to `src/common/json/` + `src/runtime/value/json.rs`, `std_json` rewritten for `#[tag(json = "...")]` + runtime tag dictionary contract, stale `@tag` prose fixed in `std/json.mora` & `std/mcp.mora`, verified commit `023e8eb1dbdc2505fcf625cd56589d619b384a5f` recorded in `conformance.review`, and stdlib guards pass.

---

## 3. A10 Migration Ledger Counts (Before / After & Derivation)

All counts are derived programmatically from Git baseline `31f481402081e9bfb46c610f456c04255259ebce`, the live `src/` + `tests/` lexical test scanner in `tests/frontend_rewrite_test_migration.rs`, and JSON category aggregation over `tests/frontend_rewrite_test_migration.json`.

| Metric | Before (`023e8eb`) | After (this fix) | Delta |
|---|---:|---:|---:|
| Baseline Windows-runnable passed (`31f4814`) | 2,173 | 2,173 | 0 |
| `eval_removed` | 20 | 20 | 0 |
| `repl_removed` | 14 | 14 | 0 |
| `migrated_to_new_frontend` | 92 | 92 | 0 |
| `semantic_change_replacement` | 31 | 31 | 0 |
| `added` | 643 | **644** | **+1** (`tests/conformance_matrix.rs::required_source_matching_ignores_comments`) |
| Total ledger entries | 800 | **801** | **+1** |
| Arithmetic (`2173 - 34 + added`) | 2,782 | **2,783** | **+1** |
| Cross-platform non-ignored `#[test]` (`+ 3 #[cfg(unix)]`) | 2,785 | **2,786** | **+1** |
| Measured serialized suite passed (`--all-targets -j 1`) | 2,782 | **2,783** | **+1** |

No new test file was created (`tests/conformance_matrix.rs` was already classified as `Contract` in `tests/test_classification.json`, verified 4/4).

---

## 4. Validation Results

Toolchain: `rustc 1.100.0 (0ef1bc386 2026-11-09)` / `cargo 1.100.0 (3acc79c0c 2026-11-05)` on `x86_64-pc-windows-msvc` (`RUSTUP_HOME=D:\.rustup`, `CARGO_HOME=D:\.cargo`).

| # | Command | Exit | Exact Output Summary |
|---|---|---:|---|
| 1 | `cargo fmt --all -- --check` | 0 | Clean (0 diffs) |
| 2 | `cargo check --all-targets` | 0 | Finished `dev` profile in `15.00s` (0 errors) |
| 3 | `cargo clippy --all-targets --all-features -- -D warnings` | 0 | Finished `dev` profile in `16.39s` (0 warnings) |
| 4 | `cargo test --all-targets -j 1 --no-fail-fast` | 0 | **311 result blocks / 2,783 passed / 0 failed / 2 ignored / 0 measured / 0 filtered** (`878.236s` wall) |
| 5 | `cargo test --test conformance_matrix --test frontend_rewrite_test_migration --test test_classification --test std_library_conformance --test core_architecture_guard --test agent_context_authority --test doc_link_hygiene -j 1 --no-fail-fast` | 0 | **65 passed / 0 failed / 0 ignored**: `agent_context_authority` 6/6, `conformance_matrix` 2/2 (60/60 stage assertions), `core_architecture_guard` 42/42, `doc_link_hygiene` 2/2, `frontend_rewrite_test_migration` 8/8, `std_library_conformance` 1/1, `test_classification` 4/4 |
| 6 | `cargo test --test std_library_conformance --test std_library_format --test std_library_tiers -j 1 --no-fail-fast` | 0 | **7 passed / 0 failed**: `std_library_conformance` 1/1, `std_library_format` 1/1, `std_library_tiers` 5/5 |

---

## 5. Conflicts Between Plan Text and Tree (Authority Decisions)

| # | Conflict | Authority Levels | Decision & Resolution |
|---|---|---|---|
| 1 | Migration plan §4.1 A5 row and ADR §16.2 line 487 listed literal deliverable `tests/hir_incremental.rs`, while Normative ADR §3 & §9 mandate incremental CST reparse with deterministic full HIR/typeck rebuild and `src/hir/` + `src/lsp/document.rs` implement no HIR incremental path. | Normative ADR §3 & §9 vs. filename artifact in ADR §16.2 & Descriptive migration plan §4.1 A5. | **ADR §3/§9 governs.** Did not create a misnamed `tests/hir_incremental.rs`; reconciled both ADR §16.2 line 487 and migration plan §4.1 A5 to the actual passing test files (`cst_format`, `cst_incremental`, `hir_identity`, `hir_clone`, `lsp_incremental`). |
| 2 | `tests/conformance_matrix.rs` skipped `Stage::Lsp` claiming `CachedDocumentTree / elaborate_for_lsp 尚未实现` and marked `Stage::Elaborate` as `AssertedTransitional` via `elaborate_lenient` because 8 fixtures retained pre-v2-strong-typing heterogeneous lists / missing effect rows. | Normative ADR §9, §13.1, §16.2 & live codebase (`src/lsp/analysis.rs`, `src/lsp/document.rs`, `src/typeck/elaborate.rs`) vs. stale test harness & partially migrated fixtures. | **ADR & live production APIs govern.** Completed v2 typing on the fixtures, removed `elaborate_lenient` and `AssertedTransitional`, and enabled real locked assertions across all 6 stages (`CST`, `HIR`, `Elaborate` + fail-closed lowering, `Lower`, `VM`, `LSP`). |
| 3 | `std/manifest.json` and `std/{json,mcp}.mora` comments still cited deleted `src/flow/json.rs` and removed `@tag(json=...)` syntax, while `src/common/json/`, `src/runtime/value/json.rs`, and `#[tag(...)]` (with nominal `T::tags()` / runtime dict contract) are the actual implementation. | Normative ADR §3.1, §5, §16.2 & live source tree vs. Descriptive `std/manifest.json` & `.mora` comments. | **ADR & live source tree govern.** Updated `std/manifest.json` and `.mora` comments to match actual paths and `#[tag(...)]` + runtime dictionary contract, with zero behavioral changes. |

---

## 6. Remaining Open Gaps

None for the three ADR §16.2 items — all 3 are closed honestly with real, non-vacuous assertions and 0 skipped stages in `tests/conformance_matrix.rs`.
Pre-existing non-blocking architectural boundaries noted in `docs/architecture-diagram.md` (LSP partial analysis mode, unimplemented trait `out`/`einsum`, runtime internal module-level DAG outside §3.1 scope) remain documented as designed.
Untracked `.commandcode/`, `formal/`, pre-existing SDD harness files, and `stash@{0}` were left untouched per constraints.
