# Plan-Conformance Fix Report

Date: 2026-12-14
Branch: `main`
Base commit before fix: `df7569d4e69c4bf444e65461e5a08285b452a9ba`

## Status

**COMPLETE.** All five work items in `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/plan-conformance-fix-brief.md` are implemented and verified. All static gates, all six focused guards (77/77), the full serialized test suite (311 result blocks / 2,782 passed / 0 failed / 2 ignored), and the flagship-example peak-memory measurement script pass on `main`.

---

## 1. Changes per Work Item

### Work Item 1 — Satisfiable architecture commit-stamp guard (`tests/agent_context_authority.rs`, `docs/architecture-diagram.md`, `tests/doc_link_hygiene.rs`)
- Replaced the structurally unsatisfiable `assert_eq!(stamp, git_head())` check in `tests/agent_context_authority.rs::architecture_document_is_descriptive_and_commit_stamped` with a satisfiable, equally strong Git-ancestor drift guard:
  - Extracts `> **Last verified commit**: \`<sha>\`` and requires a canonical 40-hex lowercase SHA.
  - Verifies via `git cat-file -t <stamp>` that the SHA names an existing Git commit object, and via `git merge-base --is-ancestor <stamp> HEAD` that it is an ancestor of `HEAD`.
  - Retains all existing content assertions (`**Status**: Descriptive`, `**Last verified commit**:`, `pipeline::compile_source`, `运行期不读取源码`, `MORABC02 v7`, `已知边界`, stale-narrative exclusions) and adds exact verification of the 12 ADR §3.1 dependency whitelist rows plus explicit rejection of the contradictory `TYPECK --> VM` edge and uncommitted `"本工作树修复"` wording.
- Added two Contract tests to `tests/agent_context_authority.rs`:
  - `architecture_stamp_guard_rejects_missing_malformed_and_unreachable_commits`: proves missing, short, non-hex, uppercase, and non-existent 40-hex SHAs fail.
  - `frontend_rewrite_adr_and_migration_plan_preserve_authority_separation`: enforces Accepted ADR (`docs/decisions/frontend-type-system-rewrite.md`) vs Descriptive plan (`docs/frontend-type-system-rewrite-migration-plan.md`) separation and registers both in `authority_paths_exist`.
- Updated `docs/architecture-diagram.md`'s `Last verified commit` to `df7569d4e69c4bf444e65461e5a08285b452a9ba` (whose production code tree is verified by the full serialized suite and all focused guards, and which remains an ancestor of the fix commit).
- Extended `tests/doc_link_hygiene.rs::docs_do_not_advertise_removed_runtime_features` to also verify local markdown links inside `docs/frontend-type-system-rewrite-migration-plan.md`.

### Work Item 2 — Single post-R5 A10 ledger reset & live repository enforcement (`tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`, `docs/frontend-type-system-rewrite-migration-plan.md`)
- Performed the single formal post-R5 reset permitted by migration plan §4.3 rule 5, upgrading the ledger to `schema_version = 2` with explicit `baseline_commit`, `naming_convention`, `reset_date`, and `reset_authority`.
- Adopted one deterministic canonical naming convention across the entire ledger: `<repo-relative-path>::[<nested-mod>::...]<fn_name>`.
- Added required 1-to-1 `replacement` targets for `migrated_to_new_frontend` and `semantic_change_replacement` entries so relocations and semantic renames remain zero-net-delta while being exhaustively reconciled against the live repository.
- Replaced the stale 548-item hardcoded string list in `tests/frontend_rewrite_test_migration.rs` with a live lexical Rust test scanner + Git baseline (`31f481402081e9bfb46c610f456c04255259ebce`) reconciler:
  - Strips comments, raw/byte/regular strings, and char literals, then extracts every non-ignored `#[test]` in `src/` and `tests/` independently of host OS `#[cfg(...)]` gating (so the 3 `#[cfg(unix)]` tests and 1 `#[cfg(windows)]` test never cause cross-platform false failures).
  - Enforces §4.3 rule 4 directly against the live repository: exact set equality between `baseline \ current` and non-`added` ledger entries, and between `current \ baseline` and `added ∪ replacement`.
  - Added `ledger_reconciliation_rejects_unregistered_additions_and_removals` proving unregistered additions, unregistered removals, and stale ledger entries fail immediately.
- Recorded the dated reset trace (old numbers, new numbers, reason, rule-5 authority, and naming convention) in `docs/frontend-type-system-rewrite-migration-plan.md` §4.3.

### Work Item 3 — Descriptive documentation drift (`docs/frontend-type-system-rewrite-migration-plan.md`, `docs/architecture-diagram.md`, `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`, `docs/core-kernel-contract.md`)
- `docs/frontend-type-system-rewrite-migration-plan.md`:
  - Updated header `Last verified commit` to `df7569d4e69c4bf444e65461e5a08285b452a9ba` (no self-referential commit hash).
  - Updated §3.9 architecture pointer, §4.2 A1–A12 guard/suite counts (`core_architecture_guard` 42/42, `doc_link_hygiene` 2/2, `agent_context_authority` 6/6, `frontend_rewrite_test_migration` 8/8, `test_classification` 4/4, `any_policy` 15/15; full suite 311 blocks / 2,782 passed / 0 failed / 2 ignored), §4.4 measurements, and §8 status (including explicit note that authorized history cleanup `9c3764e` already removed `5e08252` while retaining `a2c59e8` as ancestor of `HEAD`).
  - Explicitly noted the baseline release-build measurement divergence between §2 (`30.253s` / `1,760,985,088` bytes) and `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite-baseline.md` (`34.91s`, peak memory not measured) without fabricating or overwriting either record.
- `docs/architecture-diagram.md`:
  - Aligned body wording and §四 evidence rows with verified commit `df7569d4e69c4bf444e65461e5a08285b452a9ba` (removed stale `f3676ab` and `"本工作树修复"` phrasing).
  - Removed the contradictory `TYPECK --> VM` edge from the top-level Mermaid diagram.
- `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`:
  - Fixed File Structure table paths: `src/typeck/modules/{graph,source,rules}.rs` → `src/typeck/modules/{graph,source,library_rules}.rs`, and `src/typeck/macros/{template,expand,hygiene}.rs` → `src/hir/macros/template.rs`, `src/macro/{expand,hygiene}.rs`.
- `docs/core-kernel-contract.md` §10:
  - Replaced citations to deleted gitignored `target/dependency-convergence-*.log` files and non-existent `acp-review-fix-brief.md` with honest reproducible commands and committed SDD records (`integration-progress.md`, `plan-conformance-fix-report.md`).

### Work Item 4 — Restore evidence traceability & regenerate memory measurement
- Created `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/integration-progress.md` summarizing the complete committed trajectory: baseline → R0–R5 → authorized history cleanup → D1–D5 dependency increments → 4c–9 convergence → ACP review rounds and verdicts → final reproducible validation numbers → artifact cleanup policy.
- Included `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/agy-plan-consistency.md` in the fix commit.
- Replaced all stale `target/*.log` persistence claims in `docs/frontend-type-system-rewrite-migration-plan.md`, `docs/architecture-diagram.md`, and `docs/core-kernel-contract.md` with honest on-demand reproducible committed commands (`scripts/measure_example_memory.ps1`, `cargo build --release --bin mora`, `cargo test --all-targets -j 1 --no-fail-fast`, and focused guard commands).
- Re-executed `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure_example_memory.ps1 -OutputDirectory target/example-memory-measurement/2026-12-14-plan-conformance` on `df7569d` and recorded exact fresh results in migration plan §4.4 and `integration-progress.md`.

### Work Item 5 — ADR §16.2 checklist & ADR §13.1 R5 single-changeset deviation
- `docs/decisions/frontend-type-system-rewrite.md` §13.1:
  - Added an explicit deviation record documenting that R5 landed across ordered commits (`e5a7aa4`, `cdb4ac9`, `1cd8abe`, `83f7083`, `01475ee` plus convergence/memory/restore commits `f3676ab`, `3d97116`, `8d05894`, `51e623c`, `df7569d`) rather than a single squashed changeset because Step 0 interactive rebase was unauthorized and published `main` history must not be rewritten, while confirming all 12 permanent structural invariants hold.
  - Mirrored this deviation in `docs/frontend-type-system-rewrite-migration-plan.md` §3.0, §3.6, §3.9, and §8.
- `docs/decisions/frontend-type-system-rewrite.md` §16.2:
  - Ticked **11** verified-done items (`[x]`): R0 R5 guard-shape checklist (`2026-12-04-r5-guard-shape.md`), `tests/agent_context_authority.rs`, `tests/doc_link_hygiene.rs`, `tests/strong_typing.rs` + `tests/type_soundness.rs`, `tests/defect_probe_gates.rs` + 70-entry manifest, `tests/lowering_typed_results.rs`, `tests/{macro_hygiene,module_graph,bytecode_v7,lsp_incremental,lsp_no_reparse}.rs`, `tests/library_module_rules.rs`, `tests/runtime_precompiled_only.rs`, `tests/e2e*.rs`/`*eval*`/`*quasiquote*` migration & deletion registration, and `tests/p6_struct_layout_and_result.rs` v7 migration.
  - Left **3** items unchecked (`[ ]`) with explicit, file-verified reasons inline in ADR §16.2:
    1. `tests/conformance_matrix.rs`: 10 fixtures migrated to v2 and `SourceCompiler` removed, but `tests/conformance_matrix.rs` still marks `Stage::Elaborate` as `AssertedTransitional` (permissive bridge instead of fail-closed conclusion consumption), skips `Stage::Vm` and `Stage::Lsp`, and retains stale comment-matching fragments (`"task "`, `"! pure"`).
    2. `tests/cst_format.rs`, `tests/hir_identity.rs`, `tests/hir_incremental.rs`: `cst_format`, `cst_format_v2`, `hir_identity`, `hir_identity_v2`, `cst_incremental`, and `lsp_incremental` exist and pass, but literal `tests/hir_incremental.rs` does not exist because ADR §3/§9 specifies incremental CST reparse with deterministic full HIR rebuild.
    3. `std/manifest.json`: not refreshed after the rewrite/dependency convergence — line 434 still references deleted `src/flow/json.rs` and lines 461–468 still reference legacy `@tag(json=...)` syntax, with no post-rewrite verified commit.

---

## 2. Git-Derived A10 Reset Numbers & Derivation Method

All counts were derived programmatically from Git object state (`git ls-tree -r <rev> src tests` + `git cat-file --batch`) and the live working tree (`src/` + `tests/`), using identical comment/string stripping and `mod` nesting tracking in both the Python generator and the Rust guard (`tests/frontend_rewrite_test_migration.rs`).

| Metric | Baseline (`31f4814`) | Pre-fix `HEAD` (`df7569d`) | Post-fix Tree |
|---|---:|---:|---:|
| Total `#[test]` items in `src/` + `tests/` | 2,177 | 2,784 | 2,787 |
| `#[ignore]` tests | 1 | 2 | 2 |
| Non-ignored `#[test]` across all platforms | 2,176 | 2,782 | 2,785 |
| Unchanged `#[cfg(unix)]` tests (`src/runtime/builtins/exec.rs`) | 3 | 3 | 3 |
| Windows-runnable non-ignored tests | **2,173** | **2,779** | **2,782** |

Set difference (`baseline_non_ignored` vs `post_fix_non_ignored`):
- Common unchanged canonical IDs: **2,019** (`2,016` Windows-runnable + `3` `#[cfg(unix)]`).
- Disappeared baseline canonical IDs (`baseline \ current`): **157**
  - `eval_removed`: **20**
  - `repl_removed`: **14** (`removed_count = 20 + 14 = 34`)
  - `migrated_to_new_frontend`: **92** (exact 1-to-1 file/module relocations during dependency convergence: `src/value/**` → `src/runtime/value/**`, `src/flow/**` → `src/runtime/value_ops/**`, `src/flow/numeric/**` → `src/common/numeric/**`, `src/flow/json.rs` → `src/common/json/tests.rs` & `src/runtime/value/json.rs`, `src/mir/control/codec/mod.rs` → `src/test_support/codec_tests.rs`)
  - `semantic_change_replacement`: **31** (exact 1-to-1 replacements for v2 syntax, v7 bytecode, retired phase guards, neutral builtin/numeric contracts, and precompiled-only runtime)
- Appeared canonical IDs (`current \ baseline`): **766**
  - Matched by `migrated_to_new_frontend.replacement`: **92**
  - Matched by `semantic_change_replacement.replacement`: **31**
  - `added`: **643** (`640` present on `df7569d` + `3` added in this commit: 2 in `tests/agent_context_authority.rs`, 1 in `tests/frontend_rewrite_test_migration.rs`)
- Total ledger entries: `20 + 14 + 92 + 31 + 643` = **800** (up from stale frozen 587 at `8ac9357`).
- Exact reconciliation:
  - Windows baseline arithmetic: `2,173 - 34 + 643 = 2,782` (matches live serialized suite `2,782 passed` exactly).
  - Cross-platform non-ignored arithmetic: `2,176 - 34 + 643 = 2,785` (matches live source scanner `2,785` exactly).

---

## 3. Validation Summary

All validation commands ran with pinned toolchain `rustc 1.100.0 (0ef1bc386 2026-11-09)` / `cargo 1.100.0 (3acc79c0c 2026-11-05)` on `x86_64-pc-windows-msvc`:

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | Clean (0 diffs) |
| `cargo check --all-targets` | 0 | Clean (`6.42s`) |
| `cargo clippy --all-targets --all-features -- -D warnings` | 0 | Clean (`7.58s`, 0 warnings) |
| Focused guards (`core_architecture_guard`, `agent_context_authority`, `doc_link_hygiene`, `test_classification`, `frontend_rewrite_test_migration`, `any_policy`) | 0 | **77 passed / 0 failed / 0 ignored** (`core_architecture_guard` 42/42, `agent_context_authority` 6/6, `doc_link_hygiene` 2/2, `test_classification` 4/4, `frontend_rewrite_test_migration` 8/8, `any_policy` 15/15) |
| `cargo test --all-targets -j 1 --no-fail-fast` | 0 | **311 result blocks / 2,782 passed / 0 failed / 2 ignored / 0 measured / 0 filtered** (`495.664s` wall, below `517.108s` threshold) |
| `scripts/measure_example_memory.ps1 -OutputDirectory target/example-memory-measurement/2026-12-14-plan-conformance` | 0 | `MEASUREMENT_PASS`; self-check `83,087,360` B; `cargo build --release --bin mora` `41.9545467s`; binary SHA-256 `98CB0784CFDE0977E84C4ACA4193CA3D48D699FA060F4A3089E94CBC59C481F7`; examples: LLM `24,158,208` B (`1.194s`), AI DAG `185,528,320` B (`1.217s`), Cloud HTTP/MCP `15,728,640` B (`0.338s`), ML Weights `12,505,088` B (`0.228s`) |

---

## 4. Conflicts Between Plan Text and Observed Reality (Authority Resolution)

Per `AGENTS.md` and `docs/decisions/agent-context-authority.md` §3, every conflict was classified by authority level before resolving:

| # | Conflict | Authority Levels | Decision & Resolution |
|---|---|---|---|
| 1 | `tests/agent_context_authority.rs` asserted `Last verified commit == HEAD`, which no commit containing the updated doc can satisfy, causing a live Contract failure on `df7569d`. | Contract guard (implementation defect) vs Normative ADR `agent-context-authority.md` §6 (commit-stamped drift guard). | Fixed guard code to require a 40-hex lowercase SHA naming an existing commit that is an ancestor of `HEAD` (`git cat-file -t` + `git merge-base --is-ancestor`), plus exact whitelist rows and forbidden-edge absence, and stamped `df7569d`. |
| 2 | Migration plan §4.3 rule 4 required unregistered additions/removals to fail A10, but `tests/frontend_rewrite_test_migration.rs` checked a stale hardcoded 548-item list frozen at `8ac9357` (92 net tests behind `df7569d`). | Descriptive migration plan §4.3 rules 4–5 vs stale test guard. | Executed the single authorized post-R5 reset under §4.3 rule 5, derived all 800 entries from Git against `31f4814`, unified canonical naming, enforced rule 4 directly against the live repo, and recorded the dated reset trace in §4.3. |
| 3 | Normative ADR §13.1 required R5 to land in a single changeset, whereas R5 landed across `e5a7aa4`..`01475ee` plus convergence/memory/restore commits `f3676ab`..`df7569d` on published `main`. | Normative ADR §13.1 vs immutable published Git history (and repository rule forbidding rewriting published history). | Preserved published history intact; recorded an explicit deviation note next to Normative ADR §13.1 and mirrored it in migration plan §3.0/§3.6/§3.9/§8 while verifying all 12 structural invariants hold. |
| 4 | Top-level Mermaid flowchart in `docs/architecture-diagram.md` drew `TYPECK --> VM`, contradicting Normative ADR §3.1 and enforced `core_architecture_guard`. | Normative ADR §3.1 + enforced code vs Descriptive `architecture-diagram.md`. | Removed `TYPECK --> VM` from `docs/architecture-diagram.md` and added a guard assertion in `tests/agent_context_authority.rs` preventing its reintroduction. |
| 5 | Implementation plan File Structure table listed `src/typeck/modules/rules.rs` and `src/typeck/macros/{template,expand,hygiene}.rs`, whereas converged source lives in `library_rules.rs`, `src/hir/macros/template.rs`, and `src/macro/{expand,hygiene}.rs`. | Descriptive plan table vs actual converged source tree (conforming to Normative ADR §3.1). | Updated Descriptive File Structure table paths to match the converged source tree. |
| 6 | Active docs (`migration-plan.md`, `architecture-diagram.md`, `core-kernel-contract.md` §10) cited deleted gitignored `target/*.log` files and missing `acp-review-fix-brief.md` as preserved evidence. | Descriptive evidence citations vs actual clean workspace (where `target/` is gitignored and cleaned). | Replaced missing-log claims with honest on-demand reproducible commands, regenerated the flagship-example memory measurement, and added committed `integration-progress.md`. |
| 7 | ADR §16.2 left 14 items unchecked; 3 of them (`conformance_matrix.rs` transitional stage, literal `tests/hir_incremental.rs`, and unrefreshed `std/manifest.json`) are genuinely not met as written. | Normative ADR §16.2 checklist vs actual codebase files. | Ticked only the 11 verified-done items and left the 3 unmet items explicitly unchecked with factual, file-cited reasons rather than falsely checking them off. |
| 8 | Baseline release build recorded `30.253s` / `1,760,985,088` bytes in migration plan §2 vs `34.91s` (peak memory not measured) in `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite-baseline.md`. | Two Descriptive historical baseline records; raw `r0-1-evidence/` logs absent. | Preserved both records without overwriting either and added an explicit cross-reference note in migration plan §2. |

---

## 5. Remaining Concerns

1. **Three legitimately unchecked ADR §16.2 items remain open for follow-up work** (explicitly documented in ADR §16.2):
   - `tests/conformance_matrix.rs` still marks `Stage::Elaborate` as `AssertedTransitional`, skips `Stage::Vm` and `Stage::Lsp`, and retains stale comment probes (`"task "`, `"! pure"`).
   - Literal `tests/hir_incremental.rs` does not exist (incremental behavior is covered by `tests/cst_incremental.rs` and `tests/lsp_incremental.rs` because HIR uses deterministic full rebuild per ADR §3/§9).
   - `std/manifest.json` still references deleted `src/flow/json.rs` (line 434) and legacy `@tag(json=...)` syntax (lines 461–468).
2. **Untracked workspace items intentionally left untouched** per constraints:
   - `.commandcode/` and `formal/` (untracked).
   - Pre-existing untracked SDD harness/helper files in `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/` (`acp-plan-conformance-fix.jsonl`, `agy-plan-consistency.jsonl`, `agy-plan-consistency-prompt.txt`, `plan-conformance-fix-brief.md`, `plan-conformance-fix-prompt.txt`, `run-acp-plan-conformance-fix.ps1`, `run-agy-plan-consistency.ps1`, `stash-conflict-resolution-brief.md`, `stash-conflict-resolution-report.md`).
   - Retained `stash@{0}` in Git.
3. **Historical plan checkboxes** in `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md` (0/172) and `docs/superpowers/plans/2026-12-04-r5-guard-shape.md` (0/15) remain as original execution templates; completion status is tracked in `docs/frontend-type-system-rewrite-migration-plan.md` §3.9/§7 and `integration-progress.md`.
