# Phase 6 — Slice P6-3 Implementation Report

- **Date:** 2026-12-14
- **Branch:** `main`
- **Base HEAD:** `a306a29b90a71bc14067e38aa66f5b322487473e`
- **Commit:** `372c480dcf3dd8e8e85873dd83ce46a85c5d6dc7`
- **Commit Message:** `feat(solver): intern substitution cache and environments on TypeArena and SymbolId`
- **Authoritative Inputs:**
  - `docs/superpowers/plans/2026-12-14-frontend-type-system-rewrite-phase-6-bidirectional-core.md` (Global Constraints, §1.3–§1.4, §2.2–§2.3, Slice P6-3, §4, §6.2)
  - `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-decisions.md` (**OD-4 = Option A** signed off)
  - `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-slice-p6-1-report.md`
  - `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-slice-p6-2-report.md`

---

## 1. Per-File Changes

1. **`src/typeck/solver/unify.rs`** (+149/-83)
   - Interned `Substitution` internal maps onto `TypeArena` IDs backed by copy-on-write `arena: Arc<TypeArena>` (`mapping: HashMap<TypeVarId, TypeId>`, `row_mapping: HashMap<String, EffectRowId>`, `shape_mapping: HashMap<TypeVarId, ShapeId>`, `device_mapping: HashMap<TypeVarId, DeviceId>`), preserving pure value semantics on unification backtracking while keeping non-mutating `Substitution::clone()` O(1) for the arena.
   - Added generation-stamped `apply_id` memoization fields (`revision: u64`, `apply_cache_revision: u64`, `apply_cache: HashMap<TypeId, TypeId>`) and implemented `pub fn apply_id(&mut self, arena: &mut TypeArena, id: TypeId) -> TypeId`.
   - Routed every binding mutation (`bind`, `bind_if_absent`, `bind_row`, `bind_dim`, `bind_shape`, `bind_device`, plus `extend_at` and `compose` via `clone_without_cache`) through `invalidate_cache()`, bumping `revision`, clearing `apply_cache`, and updating `apply_cache_revision`.
   - Updated `lookup`, `lookup_row`, `apply_shape`, `apply_device`, `apply_with_bound`, `occurs_in_subst`, `unify_dim_at`, `unify_shape_at`, `unify_device_at`, and unit tests to resolve through `arena` / `lookup`, keeping `fn unify(` as the single guarded definition.

2. **`src/typeck/solver/env.rs`** (+67/-26)
   - Moved `TypeEnv::bindings` from `HashMap<String, Type>` to `HashMap<SymbolId, TypeId>` with zero per-scope `SymbolTable`/`TypeArena` duplication.
   - Updated `add`, `get`, `all_bindings`, `contains`, and `free_variables` to operate against caller-owned `SymbolTable` and `TypeArena`, added `pub(crate)` ID-level accessors `get_id(&self, sym: SymbolId) -> Option<TypeId>` and `all_binding_ids(&self)`, preserved `enter_scope` / `exit_scope` unchanged for `pub_fn_zero_ref_census`, and updated unit tests (exercising `contains` and `all_bindings`).

3. **`src/typeck/solver/mod.rs`** (+12/-2)
   - Added `pub arena: TypeArena` and `pub symbols: SymbolTable` fields to `HMInference`.
   - Added `pub fn fresh_type_var_id_interned(&mut self) -> TypeId` and wired `HMInference::fresh_type_var(&mut self) -> Type` through it so every freshly minted metavariable is interned in `HMInference::arena`.

4. **`src/typeck/mod.rs`** (+0/-47)
   - Deleted the dead legacy `pub struct SymbolTable` (and its unused `HashMap` / `Type` imports) at lines 40–85.

5. **`src/typeck/modules/mod.rs`** (+2/-1)
   - Updated `ImportedModuleSymbols::apply_to_hm` (the sole production caller of `hm.env.add`) to pass `&mut hm.symbols, &mut hm.arena` directly into `hm.env.add(...)`.

6. **`src/typeck/core/env.rs`** (+24/-13)
   - Adapted `core::Env` to own a single shared `symbols: SymbolTable` and `arena: TypeArena` across all `scopes: Vec<TypeEnv>` (`HashMap<SymbolId, TypeId>`).
   - Updated `define`, `lookup`, and `free_variables_with` to intern/lookup via `SymbolId` and `TypeId` directly (avoiding binding `String`/`Type` cloning during generalization) while preserving the public `Env::new()` and `Env::define(String, Type)` contract.

7. **`src/typeck/core/mod.rs`** (+4/-3)
   - Wired `Checker::intern_success` through `self.inference.subst.apply_id(self.arena, raw_id)` before `validate_success_type`, giving `Substitution::apply_id` a live production caller in `src/`.

8. **`tests/type_arena.rs`** (+98/-0)
   - Added contract test `solver_substitution_applies_and_caches_interned_type_ids` covering `Substitution::apply_id` caching and idempotence, cache invalidation on `bind_row` and tensor `ShapeId`/`DeviceId` unification, `HMInference::{arena, symbols, fresh_type_var_id_interned}`, and `TypeEnv` `SymbolId`/`TypeId` operations (`add`, `get`, `contains`, `free_variables`, `all_bindings`).

9. **`src/typeck/lint/any_census.json`** (+26/-26)
   - Re-bound the 26 post-`cargo fmt` shifted line coordinates across `src/typeck/modules/mod.rs` (2), `src/typeck/solver/mod.rs` (5), and `src/typeck/solver/unify.rs` (19); all classifications, counts, and snippets remained identical.

10. **`tests/frontend_rewrite_test_migration.json`** (+7/-0) & **`tests/frontend_rewrite_test_migration.rs`** (+1/-1)
    - Registered `tests/type_arena.rs::solver_substitution_applies_and_caches_interned_type_ids` as `category: "added"`, `added_kind: "new_coverage"`, `related_item: "Phase 6 P6-3 / ADR §4.1, §6.2"`.
    - Updated `EXPECTED_NEW_PASSED` from `2_790` to `2_791` (derived `EXPECTED_ALL_NON_IGNORED`: `2_793 -> 2_794`).

Untouched invariants verified: `src/typeck/hir_hm/**`, `src/runtime/**` (including `src/runtime/vm/value_ops/pattern.rs` 256/256), `tests/pub_fn_zero_ref_census.rs`, `tests/any_policy.rs`, `tests/test_classification.json` (no new test file created), `.commandcode/`, `formal/`, and `stash@{0}` were all left untouched.

---

## 2. Failing-Test-First (TDD) Evidence

1. Added `solver_substitution_applies_and_caches_interned_type_ids` to `tests/type_arena.rs` before modifying any `src/` file.
2. Ran:
   ```powershell
   $env:RUSTUP_HOME = 'D:\.rustup'; $env:CARGO_HOME = 'D:\.cargo'
   cargo test --test type_arena solver_substitution_applies_and_caches_interned_type_ids
   ```
3. Observed 25 compile-time failures (exit code `1`):
   - `E0599: no method named 'apply_id' found for struct 'Substitution'` (6 sites)
   - `E0599: no method named 'fresh_type_var_id_interned' found for struct 'HMInference'` (2 sites)
   - `E0609: no field 'arena' / 'symbols' on type 'HMInference'` (12 sites)
   - `E0061: wrong argument count on TypeEnv::{add, contains, get, free_variables, all_bindings}` (5 sites)
4. After implementing the solver/core changes and running `cargo fmt --all`, ran the unit tests and guards prior to census/ledger re-binding and observed:
   - `tests/type_arena.rs`: `3 passed; 0 failed`
   - `tests/bidirectional_typeck.rs`: `22 passed; 0 failed`
   - `cargo test --lib typeck::solver`: `63 passed; 0 failed`
   - `cargo test --lib typeck::core`: `2 passed; 0 failed`
   - `tests/core_architecture_guard.rs`: `42 passed; 0 failed`
   - `tests/pub_fn_zero_ref_census.rs`: `4 passed; 0 failed`
   - `tests/any_policy.rs`: `10 passed; 5 failed` (reporting the exact 26 shifted line groups in `modules/mod.rs`, `solver/mod.rs`, `solver/unify.rs`)
   - `tests/frontend_rewrite_test_migration.rs`: `7 passed; 1 failed` (`left: 2794, right: 2793`), proving exact `+1` live non-ignored `#[test]` delta.

---

## 3. A10 Test Migration Ledger Derivation

All counts were derived directly from the live tree scanner in `tests/frontend_rewrite_test_migration.rs` and `Group-Object category` over `tests/frontend_rewrite_test_migration.json` against Git baseline `31f481402081e9bfb46c610f456c04255259ebce` (`2173` Windows-runnable / `2176` cross-platform non-ignored with `3` `#[cfg(unix)]` tests).

| Metric | Before P6-3 (`a306a29`) | Delta | After P6-3 (`372c480`) | Derivation |
|---|---:|---:|---:|---|
| `eval_removed` | 20 | 0 | 20 | `Group-Object category` on `frontend_rewrite_test_migration.json` |
| `repl_removed` | 14 | 0 | 14 | `Group-Object category` on `frontend_rewrite_test_migration.json` |
| `removed` (`eval + repl`) | 34 | 0 | 34 | `20 + 14` |
| `migrated_to_new_frontend` | 92 | 0 | 92 | Net 0 (1-to-1 relocation) |
| `semantic_change_replacement` | 31 | 0 | 31 | Net 0 (1-to-1 replacement) |
| `added` | 651 | +1 | 652 | +1 `new_coverage` test in `tests/type_arena.rs` |
| Total ledger entries | 808 | +1 | 809 | `20 + 14 + 92 + 31 + 652` |
| `EXPECTED_NEW_PASSED` (Windows) | 2790 | +1 | 2791 | `2173 - 34 + 652 = 2791` (matches full suite `passed=2791`) |
| `EXPECTED_ALL_NON_IGNORED` (cross-platform) | 2793 | +1 | 2794 | `2176 - 34 + 652 = 2794` (matches live scanner `2794`) |

---

## 4. `pub fn` Census & `typeck::SymbolTable` Deletion Effect

Measured directly over `src/**/*.rs` using the exact algorithm in `tests/pub_fn_zero_ref_census.rs`:

- **Unique `pub fn` names in `src/`:** `820` → **`820`** (net **`0`**; scale bound `[250, 825]` untouched):
  - **Removed (`-2`):** Deleting dead `src/typeck/mod.rs::SymbolTable` removed `pub fn push_scope` and `pub fn pop_scope` from the unique `pub fn` set (the remaining 3 methods `new`, `define`, `lookup` still exist as `pub fn` in other modules).
  - **Added (`+2`):** `Substitution::apply_id` (`src/typeck/solver/unify.rs`, `n=3` in `src/` — wired in `src/typeck/core/mod.rs::Checker::intern_success` and exercised in `tests/type_arena.rs`) and `HMInference::fresh_type_var_id_interned` (`src/typeck/solver/mod.rs`, `n=2` in `src/` — wired in `HMInference::fresh_type_var` and exercised in `tests/type_arena.rs`).
- **Zero-reference `pub fn` count in `src/`:** `41` → **`41`** (net **`0`**, well within untouched `[20, 60]`):
  - Deleting `typeck::SymbolTable` produced **0** change to the zero-ref count (rather than `-2`), because `push_scope` and `pop_scope` already had `n > 1` text occurrences in `src/` from private/`pub(super)`/`pub(crate)` methods of the same name in `src/macro/hygiene.rs`, `src/typeck/core/env.rs`, and `src/typeck/hir_hm/env.rs`, so neither was counted as zero-ref at `a306a29`.
  - Both newly added `pub fn`s (`apply_id` `n=3`, `fresh_type_var_id_interned` `n=2`) and retained `TypeEnv::all_bindings` (`n=2`) have `n >= 2` in `src/`.
  - `TypeEnv::{enter_scope, exit_scope}` remain at `n=1` (`d386_representative_zero_reference_functions` 8/8 pass).
- **`#[allow(dead_code)]` in `src/`:** **`0`** (unchanged).

---

## 5. `Any` Census Numbers & Post-`cargo fmt` Re-Binding Table

All 26 moved entry groups retained their exact prior `path`, `constructor`, `snippet`, `count`, `classification`, `reason`, and `baseline` fields. Zero new occurrences were added and zero `rule_gap` entries were reclassified.

| File | Entries | Old Line(s) | Post-`fmt` Line(s) | Classification |
|---|---:|---|---|---|
| `src/typeck/modules/mod.rs` | 2 (2 occs) | 677, 750 | **678, 751** | `rule_gap` |
| `src/typeck/solver/mod.rs` | 4 (4 occs) | 594, 598, 601, 603 | **604, 608, 611, 613** | `rule_gap` |
| `src/typeck/solver/mod.rs` | 1 (1 occ) | 605 | **615** | `explicit_contract` (`any_tensor`) |
| `src/typeck/solver/unify.rs` | 19 (31 occs) | 127(×2), 520–526, 597–598, 794, 848, 975, 990, 1060, 1434, 1437, 1438 | **218(×2), 596–602, 673–674, 864, 915, 1042, 1057, 1127, 1500, 1503, 1504** | `explicit_contract` |

- `src/typeck/core/mod.rs` lines 48, 51, 409 did not shift.
- `tests/any_policy.rs` required 0 edits (none of its hardcoded coordinates reference `modules/mod.rs`, `solver/mod.rs`, or `solver/unify.rs`).
- **Derived census totals (verified by `tests/any_policy.rs` 15/15):**
  - Immutable baseline (`31f481402081e9bfb46c610f456c04255259ebce`): **354** occurrences across **46** files.
  - Live tree census: **346** entry groups / **369** occurrences across **53** files — **224** `explicit_contract` groups (**245** occs) + **122** `rule_gap` groups (**124** occs); **0** unclassified, **0** stale.

---

## 6. Verification Outputs

Toolchain: `RUSTUP_HOME=D:\.rustup`, `CARGO_HOME=D:\.cargo`, `rustc 1.100.0 (0ef1bc386 2026-11-09)` (`stable-x86_64-pc-windows-msvc`).

| Command | Result | Summary |
|---|---|---|
| `cargo fmt --all -- --check` | **PASS** (exit 0) | Clean formatting across workspace |
| `cargo check --all-targets` | **PASS** (exit 0) | All lib/bin/example/test targets check cleanly (9.94s) |
| `cargo clippy --all-targets --all-features -- -D warnings` | **PASS** (exit 0) | 0 warnings (17.95s) |
| `cargo test --test type_arena --test bidirectional_typeck --test core_architecture_guard --test pub_fn_zero_ref_census --test frontend_rewrite_test_migration -j 1 --no-fail-fast` | **PASS** (exit 0) | **79 passed, 0 failed**: `bidirectional_typeck` 22/22; `core_architecture_guard` 42/42 (allowlist 0 violations, `FILE_BUDGET_LINES <= 2000`, `RUNTIME_BASELINE` untouched incl. `pattern.rs` 256/256); `frontend_rewrite_test_migration` 8/8; `pub_fn_zero_ref_census` 4/4 (unique `pub fn` = 820 in `[250, 825]`, zero-ref = 41 in `[20, 60]`, `#[allow(dead_code)]` = 0); `type_arena` 3/3 |
| `cargo test --test any_policy -j 1 --no-fail-fast` | **PASS** (exit 0) | **15 passed, 0 failed** (346 groups / 369 occs / 53 files; 122 `rule_gap` groups / 124 occs; 0 unclassified; 0 stale) |
| `cargo test --all-targets -j 1 --no-fail-fast` | **PASS** (exit 0) | **311 test blocks, 2791 passed, 0 failed, 2 ignored, 0 measured, 0 filtered out** (duration `10m14.7s`) |

---

## 7. Plan-vs-Tree Conflicts & Rulings

### Conflict 1: Plan path date in prompt vs on-disk file
- **Prompt text:** Cites `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite-phase-6-bidirectional-core.md`.
- **Live tree:** The authoritative Phase 6 plan on disk (and cited by `phase-6-decisions.md`, `phase-6-slice-p6-1-report.md`, and `phase-6-slice-p6-2-report.md`) is `docs/superpowers/plans/2026-12-14-frontend-type-system-rewrite-phase-6-bidirectional-core.md`.
- **Ruling:** Used the live on-disk authoritative plan `docs/superpowers/plans/2026-12-14-frontend-type-system-rewrite-phase-6-bidirectional-core.md`.

### Conflict 2: Additional directly required files beyond Slice P6-3's enumerated file list
- **Plan text:** Slice P6-3's Files / `git add` list (lines 574–581, 647) lists `src/typeck/solver`, `src/typeck/mod.rs`, `src/typeck/core`, `tests/type_arena.rs`, `tests/pub_fn_zero_ref_census.rs`, and `tests/frontend_rewrite_test_migration.{json,rs}`, omitting `src/typeck/modules/mod.rs` and `src/typeck/lint/any_census.json`.
- **Live tree:** Moving `TypeEnv` to `HashMap<SymbolId, TypeId>` against `HMInference::{symbols, arena}` requires updating the single external `hm.env.add(...)` call site at `src/typeck/modules/mod.rs:194`, and editing `modules/mod.rs`, `solver/mod.rs`, and `solver/unify.rs` shifts 26 tracked `Any` census coordinates in `src/typeck/lint/any_census.json` (governed by plan §6.2 Risk #5). Conversely, `tests/pub_fn_zero_ref_census.rs` required zero edits because the net unique `pub fn` delta was `0` (`820` within `[250, 825]`) and zero-ref stayed `41` (`[20, 60]`).
- **Ruling:** Included `src/typeck/modules/mod.rs` and `src/typeck/lint/any_census.json` in the single Slice P6-3 commit (zero compatibility shims, `AGENTS.md` §0) and left `tests/pub_fn_zero_ref_census.rs` untouched.

### Conflict 3: Effect of deleting `typeck::SymbolTable` on zero-reference `pub fn` count
- **Plan text:** Step 3 #4 (line 632) states that deleting `src/typeck/mod.rs::SymbolTable` removes `push_scope`/`pop_scope` as "2 zero-ref `pub fn`s".
- **Live tree:** In `tests/pub_fn_zero_ref_census.rs`, reference counting matches identifier names across `src/`. Because `push_scope` and `pop_scope` already existed as non-`pub` methods in `src/macro/hygiene.rs`, `src/typeck/core/env.rs`, and `src/typeck/hir_hm/env.rs`, they had `n > 1` and were **not** in the zero-ref set (`41`). Deleting `typeck::SymbolTable` therefore removed `2` unique `pub fn` names (`820 -> 818`) while changing zero-ref by `0` (`41 -> 41`), and adding wired `apply_id` (`n=3`) and `fresh_type_var_id_interned` (`n=2`) kept the final counts at `820` unique / `41` zero-ref.
- **Ruling:** Recorded exact measured values without modifying any guard bounds or assertions in `tests/pub_fn_zero_ref_census.rs`.
