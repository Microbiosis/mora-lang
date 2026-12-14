# Frontend & Type-System Rewrite — Integration Progress

Date: 2026-12-14
Branch: `main`
Verified code commit: `df7569d4e69c4bf444e65461e5a08285b452a9ba`

> **Status**: Descriptive traceability ledger for the frontend/type-system rewrite on `main`. Not a language contract (Normative contracts live in `docs/decisions/frontend-type-system-rewrite.md`, `docs/mora-spec.md`, and `docs/core-kernel-contract.md`).

---

## 1. Timeline: Baseline → R0–R5 → Convergence → Plan-Conformance Fixes

| Stage | Dates | Key Commits | Outcome |
|---|---|---|---|
| **Pinned baseline** | 2026-12-03 – 2026-12-04 | `31f4814` (baseline), `48f6033` (R0-1 record) | Clean checkout baseline: 271 targets, 2,173 passed / 0 failed / 1 ignored on Windows (+3 `#[cfg(unix)]`, total 2,176 non-ignored `#[test]`). Toolchain: `rustc 1.100.0`, `cargo 1.100.0`, `x86_64-pc-windows-msvc`. |
| **R0: Probes, ledger, preflight, migrator** | 2026-12-04 | `08ef67f`..`528bb31` | Windows junction test stabilized, 70 defect probes classified & gated, A10 migration ledger initialized, R5 guard-shape preflight checklist delivered (`03ebd97`), v2 migrator skeleton delivered (`7414729`). |
| **R1: Core frontend contracts** | 2026-12-05 | `23efb84`..`a6de22f` | Neutral IDs/spans/diagnostics, single v2 lossless lexer, resilient Red-Green CST, owned HIR, canonical v2 formatter. |
| **R2: Bidirectional typeck + lowering slice** | 2026-12-07 – 2026-12-09 | `8e44f56`..`5a92657` | Bidirectional HM + `TypeArena`, `common::TypeckResults`, conclusion-driven fail-closed lowering, S0–S3 slice (labeled loops, `Result<T, CastError>` numeric casts, `L3001`, nullable dict index, negative dim static errors, `any` policy). |
| **R3: Modules, macros, precompiled runtime** | 2026-12-10 – 2026-12-12 | `53190fe`..`ace66a9` | Compile-time `ModuleGraph`, library HIR whitelist (`e6144bc`), compile-time hygienic macros, removal of `SourceCompiler`, `eval`, REPL, `Value::Code`, `preserve_globals_at_exit`. |
| **R4: Tensor, LSP, stdlib, normative docs** | 2026-12-12 – 2026-12-13 | `993b808`..`e36f2eb` | Tensor rules v2, incremental CST + snapshot LSP, stdlib/examples/conformance migration, R4-4 normative doc updates (`c0e66f9`..`204fae4`). |
| **R5: Cutover, v7 bytecode, phase retirement** | 2026-12-13 | `e5a7aa4` (R5-1 v7), `cdb4ac9`/`1cd8abe`/`83f7083` (R5-2 cutover), `01475ee` (R5-3 retirement), `988770e` (R5-4 acceptance) | `MORABC02` v7 with v6 rejection, single v2 production pipeline, legacy stack deleted (16/16 paths, 9/9 transitional differential tests removed), `CURRENT_PHASE`/`ALLOW`/`CUTOVER_COMPLETE` retired. R5-4 Step 0 interactive rebase skipped (unauthorized); recorded as explicit deviation in ADR §13.1 and migration plan. |
| **Final Review Fix Round 1 & Authorized History Cleanup** | 2026-12-13 | `8ac9357` (remove lowering `typeck` dep), `9c3764e`/`d51db2d`/`2ddb6df`/`e505d86`/`e67694d` | Removed `mir/control/lower → typeck`; authorized rebase (`history-cleanup-record.md`) removed earlier unauthorized R4-3 amend `5e08252` while preserving original `a2c59e8` as ancestor of `HEAD`; final plan gate passed and approved `target/` cleanup executed (`23,761 files / 14.5 GiB`). |
| **Dependency whitelist increments (D1–D5)** | 2026-12-13 | `ff08a5d`..`4e691c7` | Lexical dependency scanner (`690c090`, `47ed0ae`), `common → error` removed (`87a973f`), neutral builtin/JSON/numeric/version/type-error contracts moved to `common` (`5645fc8`, `754c276`, `b09d6ce`, `912b265`, `821efc6`), `typeck → error` & `hir → error` removed (`7d9aebc`, `2965b70`), syntax projection injected into `ModuleGraph` (`4e691c7`). |
| **Full dependency convergence & ACP fixes (4c–9)** | 2026-12-14 | `f3676ab` (convergence), `3d97116` (ACP review fixes), `8d05894` (scanner brace grouping), `51e623c` (Task 76 example memory script), `df7569d` (pre-merge workspace records) | Macro templates in `src/hir/macros/` + expansion in `src/macro/`; MIR/LSP local errors; `value`/`flow` folded into `src/runtime/value/**` & `src/runtime/value_ops/**`; CLI/pipeline facade; 0 whitelist violations, 0 cycles, 0 production `test_support` edges; reliable `scripts/measure_example_memory.ps1` + `tests/example_memory_measurement.rs`. |
| **Independent ACP plan-consistency audit** | 2026-12-14 | `agy-plan-consistency.md` (committed in plan-conformance fix) | Independent Antigravity ACP audit returned **`NOT MATCH`** on `df7569d` due to 5 guard/ledger/doc defects: unsatisfiable `stamp == HEAD` check in `agent_context_authority.rs`, stale hardcoded A10 ledger (+92 net tests behind), missing traceability/deleted `target/` log citations, descriptive doc/path drift, and unchecked ADR §16.2 / unrecorded §13.1 deviation. |
| **Plan-conformance fixes** | 2026-12-14 | Single fix commit on `main` (parent `df7569d`) | Replaced `stamp == HEAD` with satisfiable 40-hex Git-ancestor + content/whitelist guard; performed single authorized post-R5 A10 ledger reset (Rule 5) with live repo vs Git baseline reconciliation; fixed architecture/plan/contract doc drift & File Structure paths; added this progress file, committed `agy-plan-consistency.md`, regenerated `scripts/measure_example_memory.ps1`; ticked 11 verified ADR §16.2 items, documented explicit reasons for 3 unchecked items, and recorded ADR §13.1 R5 multi-commit deviation. |

---

## 2. ACP Review Rounds & Verdicts

| Round | Date | Scope | Verdict | Resolution |
|---|---|---|---|---|
| Final whole-branch review (R5-4) | 2026-12-13 | `mir/lower → typeck`, scanner coverage, R4-3 amend disclosure | Fix required → Re-review **APPROVE** (`2ddb6df`) | Resolved in `8ac9357` and authorized history cleanup `9c3764e`. |
| Dependency convergence ACP review (4c–9) | 2026-12-14 | `f3676ab` full ADR whitelist convergence & MIR constant folding | Fix required → Fixed (`3d97116`, `8d05894`) | Added `tests/mir_constant_folding_contract.rs` and brace-group scanner fix. |
| Independent ACP plan-consistency audit | 2026-12-14 | Whole-plan conformance check on `df7569d` (`agy-plan-consistency.md`) | **`NOT MATCH`** (implementation present & green; 3 Critical / 5 Important / 5 Minor guard/ledger/doc discrepancies) | Resolved in plan-conformance fix commit; details in `plan-conformance-fix-report.md`. |

---

## 3. Final Validation Summary (Reproducible Commands)

All historical `target/*.log` files from earlier stages were removed by approved build-artifact cleanup (`scripts/clean_build_artifacts.ps1`, gitignored `target/`). Every result below is reproducible on demand via committed commands:

- `cargo fmt --all -- --check`: **PASS** (exit 0)
- `cargo check --all-targets`: **PASS** (exit 0)
- `cargo clippy --all-targets --all-features -- -D warnings`: **PASS** (exit 0)
- Focused guards: **77 passed / 0 failed / 0 ignored**
  - `core_architecture_guard`: 42/42 (0 whitelist violations, 0 cycles, 0 `test_support` production edges)
  - `agent_context_authority`: 6/6 (40-hex ancestor stamp, negative stamp checks, ADR/plan authority separation, whitelist rows, no `TYPECK --> VM`)
  - `doc_link_hygiene`: 2/2 (normative + migration-plan local links & active docs `src/` links)
  - `test_classification`: 4/4 (100% test file coverage, valid classes, explicit Known-defect inventory)
  - `frontend_rewrite_test_migration`: 8/8 (live repo vs Git baseline `31f4814` reconciliation; 800 entries: `20 eval_removed`, `14 repl_removed`, `92 migrated_to_new_frontend`, `31 semantic_change_replacement`, `643 added`; `2173 - 34 + 643 = 2782`)
  - `any_policy`: 15/15
- Full serialized suite (`cargo test --all-targets -j 1 --no-fail-fast`): **311 result blocks / 2,782 passed / 0 failed / 2 ignored / 0 measured / 0 filtered** (exit 0)
  - Intentional ignored tests (2): `tests/defect_probe_gates.rs::descendant_pipe_helper` (subprocess helper), `tests/switch_threaded.rs::switch_threading_is_faster_on_tight_loop` (release-only perf guard).
  - Platform-gated tests: 3 `#[cfg(unix)]` tests in `src/runtime/builtins/exec.rs` (unchanged from baseline; accounted for uniformly by source-level A10 scanning).
- Flagship examples & release build (`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure_example_memory.ps1`): **PASS** (exit 0, verified on `df7569d`, binary SHA-256 `98CB0784CFDE0977E84C4ACA4193CA3D48D699FA060F4A3089E94CBC59C481F7`, self-check `83,087,360` bytes):
  - `cargo build --release --bin mora`: exit 0, wall `41.9545467s` (threshold `≤ 60.506s`)
  - `examples/llm_train_and_serve_e2e.mora`: exit 0, `1.1938386s`, PeakWorkingSet64 `24,158,208` bytes
  - `examples/ai_compute_dag_and_autograd.mora`: exit 0, `1.2173254s`, PeakWorkingSet64 `185,528,320` bytes
  - `examples/cloud_http_https_mcp.mora`: exit 0, `0.3383112s`, PeakWorkingSet64 `15,728,640` bytes
  - `examples/ml_weights_safetensors_gguf.mora`: exit 0, `0.2275462s`, PeakWorkingSet64 `12,505,088` bytes

---

## 4. Artifact Cleanup & Retained Items

- Approved build-artifact cleanup removed `.worktrees/` and historical `target/` logs; `target/` remains gitignored and regenerable via the commands in §3.
- Committed SDD traceability records in `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/` now include `integration-progress.md`, `agy-plan-consistency.md`, and `plan-conformance-fix-report.md` alongside the historical task/cleanup reports.
- Pre-existing untracked workspace paths `.commandcode/` and `formal/`, plus retained `stash@{0}`, were left untouched per constraints.
