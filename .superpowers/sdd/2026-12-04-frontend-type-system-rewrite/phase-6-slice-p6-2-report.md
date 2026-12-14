# Phase 6 — Slice P6-2 Implementation Report

- **Date:** 2026-12-14
- **Branch:** `main`
- **Base HEAD:** `76a444b517c879f06ab87a75752bf10a4e158e22`
- **Commit Message:** `feat(common): intern TypeckResults side tables on TypeId and SymbolId`
- **Authoritative Inputs:**
  - `docs/superpowers/plans/2026-12-14-frontend-type-system-rewrite-phase-6-bidirectional-core.md` (Global Constraints, §1.3–§1.4, §2.2–§2.3, Slice P6-2, §4, §5.2, §6.2)
  - `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-decisions.md` (**OD-4 = Option A** signed off)
  - `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-slice-p6-1-report.md`

---

## 1. Per-File Changes

1. **`src/common/results.rs`** (+158/-58)
   - Added owned `arena: TypeArena` and `symbols: SymbolTable` fields to `TypeckResults<K>` inside `typeck_result_tables!` along with `TypeckResults::with_arena(arena, symbols)`.
   - Interned node and declaration side tables onto stable IDs: `expr_types: HashMap<K, TypeId>`, `bindings: HashMap<K, TypeId>`, `expr_effects: HashMap<K, EffectRowId>`, `fn_return_types: HashMap<SymbolId, TypeId>`, `method_return_types: HashMap<MethodReturnKey, TypeId>`, `method_effect_rows: HashMap<MethodEffectKey, EffectRowId>`.
   - Interned conclusion value structs onto stable IDs: `MethodResolution { receiver: TypeId, method: SymbolId, .. }`, `TraitResolution { receiver: TypeId, trait_name: SymbolId, method: SymbolId, .. }`, `CastConclusion { source: TypeId, target: TypeId, .. }` (`Copy`), `ConstantConclusion { value, ty: TypeId }`, `TensorWitness { dtype: TypeId, shape: ShapeId, device: DeviceId }` (`Copy`), `TensorLoweringPlan { operation, result: TensorWitness, operands: Option<(TypeId, TypeId)> }`, `ModuleExportConclusion<K> { node: K, names: Vec<SymbolId>, kind }`.
   - Added arena/symbol accessors (`arena`, `arena_mut`, `symbols`, `symbols_mut`), ID getters (`expr_type_id`, `binding_id`, `expr_effect_id`, `fn_return_type_id`), and resolvers (`resolve_type`, `resolve_shape`, `resolve_device`, `resolve_effect_row`, `resolve_symbol`), reducing existing read projections (`expr_type`, `binding`, `expr_effect`, `fn_return_type`, `fn_return_types`, `method_return_type`, `method_effect_row`, `method_effect_rows`) to direct arena/symbol lookups.
   - Updated `validate_tensor_witness`, `validate_tensor_lowering_plan`, and `TraitResolution::matches_method_resolution` to accept `&TypeArena` (and `&SymbolTable`) and compare interned IDs directly.

2. **`src/common/numeric_cast.rs`** (+11/-9)
   - Updated `validate_plan(arena: &TypeArena, cast: &CastConclusion)` to resolve `cast.source` and `cast.target` via `arena`.

3. **`src/hir/results.rs`** (+10/-0)
   - Extended unit tests to exercise `expr_type_id`, `resolve_type`, `symbols().lookup`, `fn_return_type_id`, and `resolve_symbol` on `hir::TypeckResults`.

4. **`src/hir/typed.rs`** (+11/-4)
   - Updated `TypedHirProgram::try_new`, `TypedHirProgram::snapshot`, `AnalysisSnapshot::from_results`, and `binding_nodes` to read `expr_type_id` / `binding_id` and resolve through `results.resolve_type(...)`.

5. **`src/typeck/elaborate.rs`** (+25/-22)
   - Updated `populate_result_tables` to read `expr_type_id`, intern `TensorWitness` components (`dtype`, `shape`, `device`) into `results.arena_mut()`, record `ConstantConclusion` with `ty: ty_id`, intern struct/enum nominal names via `results.symbols_mut().intern` + `results.arena_mut().intern_nominal`, and intern `ModuleExportConclusion.names` as `Vec<SymbolId>`.

6. **`src/typeck/rules/tensor.rs`** (+26/-15)
   - Updated `emit_lowering_plan` and `validate_lowering_plan` to pass `TypeId` and `Option<(TypeId, TypeId)>` operands to `validate_tensor_lowering_plan(results.arena(), ...)`, resolving types only for domain broadcast/matmul checks.

7. **`src/typeck/hir_hm/mod.rs`** (+29/-3), **`src/typeck/hir_hm/expr/mod.rs`** (+1/-1), **`src/typeck/hir_hm/method_dispatch.rs`** (+14/-14), **`src/typeck/hir_hm/env.rs`** (+25/-4)
   - Added temporary crate-internal `PendingMethodResolution`, `PendingTraitResolution`, and `PendingCastConclusion` staging records in `hir_hm` (scheduled for deletion with `hir_hm` in P6-11) and updated `Inferencer::finish()` in `env.rs` to intern receiver/source/target `TypeId`s and method/trait `SymbolId`s into `TypeckResults`.

8. **`src/mir/control/lower/state.rs`** (+56/-45), **`src/mir/control/lower/expr.rs`** (+20/-11), **`src/mir/control/lower/tensor.rs`** (+15/-8)
   - Updated `ProgramLowerer::validate_expr`, method/trait/cast/constant validation, expression lowering, and tensor witness/plan validation to query `expr_type_id` / `expr_effect_id`, compare `TypeId`s directly (`cast.target != target_id`, `cast.source != source_id`, `constant.ty != expected_ty_id`, `resolution.receiver != receiver_ty_id`), resolve `method` via `results.resolve_symbol(...)`, and pass `results.arena()` to `numeric_cast::validate_plan` and tensor validators.

9. **`src/test_support.rs`** (+49/-8)
   - Updated `set_lowering_cast_conclusion`, `set_lowering_tensor_witness`, and `set_lowering_tensor_plan` to intern provided `Type`/`ShapeType`/`DeviceType` values into `typed.results_mut().arena_mut()` before inserting ID-backed conclusions.

10. **`tests/typeck_results_contract.rs`** (+116/-15)
    - Added contract test `typeck_results_stores_interned_type_and_symbol_ids` covering `arena()`, `expr_type_id()`, `binding_id()`, `expr_effect_id()`, `symbols().lookup()`, `fn_return_type_id()`, `TensorWitness` (`TypeId`/`ShapeId`/`DeviceId`), `ModuleExportConclusion` (`Vec<SymbolId>`), and `TypeckResults::with_arena`.
    - Updated existing contract assertions to resolve interned `TypeId`, `ShapeId`, `DeviceId`, and `SymbolId` fields via `results`.

11. **`tests/lowering_typed_results.rs`** (+6/-3), **`tests/numeric_cast_result.rs`** (+31/-34), **`tests/tensor_rules_v2.rs`** (+29/-13)
    - Updated contract tests to resolve `SymbolId`/`TypeId` fields and call the interning `test_support::set_lowering_*` helpers.

12. **`src/typeck/lint/any_census.json`** (+10/-10) & **`tests/any_policy.rs`** (+1/-1)
    - Re-bound the 10 shifted `Type::Any` coordinates in `src/hir/typed.rs`, `src/mir/control/lower/state.rs`, and `src/typeck/hir_hm/env.rs` (post-`cargo fmt`), keeping every prior classification and confirming `src/typeck/hir_hm/env.rs:278` remains live at line 278.
    - Updated the explicit-contract assertion line in `tests/any_policy.rs:529` (`src/mir/control/lower/state.rs`: `1844 -> 1855`).

13. **`tests/frontend_rewrite_test_migration.json`** (+7/-0) & **`tests/frontend_rewrite_test_migration.rs`** (+1/-1)
    - Registered `tests/typeck_results_contract.rs::typeck_results_stores_interned_type_and_symbol_ids` as `category: "added"`, `added_kind: "new_coverage"`, `related_item: "Phase 6 P6-2 / ADR §4.1, §6.2"`.
    - Updated `EXPECTED_NEW_PASSED` from `2_789` to `2_790` (derived `EXPECTED_ALL_NON_IGNORED` from `2_792` to `2_793`).

14. **`tests/pub_fn_zero_ref_census.rs`** (+10/-3)
    - Audited all 11 newly added unique `pub fn` names on `common::results::TypeckResults` (all wired in `src/` with `2..360` references each), documented the measured census (`809 -> 820` unique `pub fn`; zero-ref in `src/` dropped `46 -> 41` within `[20, 60]`), and tightened the scale upper bound from `810` to `825`.

15. **`.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-slice-p6-2-report.md`** (created)
    - This slice report.

Untouched invariants verified: `src/runtime/**` (including `src/runtime/vm/value_ops/pattern.rs` 256/256), `src/typeck/core/**`, `tests/test_classification.json` (no new test file created), `.commandcode/`, `formal/`, and `stash@{0}` were left untouched.

---

## 2. Failing-Test-First & Bookkeeping Verification Evidence

1. **Initial TDD red test (earlier ACP session):**
   - Added `typeck_results_stores_interned_type_and_symbol_ids` to `tests/typeck_results_contract.rs` before editing `src/`, failing to compile on missing `arena()`, `expr_type_id()`, `binding_id()`, `expr_effect_id()`, `fn_return_type_id()`, `resolve_type()`, `resolve_shape()`, `resolve_device()`, `resolve_effect_row()`, `resolve_symbol()`, `symbols()`, and `with_arena()`.
   - Note on earlier interrupted ACP sessions: session 1 stopped after passing POSIX-style `/D:/...` paths to `edit_file`; session 2 completed the 18-file implementation so `cargo check --all-targets` passed, then died on a malformed PowerShell read (`tests/frontend_rewrite_test_migration.js` instead of `.json`).
2. **Pre-bookkeeping guard failures observed in this finishing session:**
   - Ran `$env:RUSTUP_HOME = 'D:\.rustup'; $env:CARGO_HOME = 'D:\.cargo'; cargo test --test any_policy --test frontend_rewrite_test_migration --test pub_fn_zero_ref_census -j 1 --no-fail-fast`:
     - `tests/any_policy.rs`: **10 passed; 5 failed**, all reporting 10 unclassified shifted coordinates (`src/hir/typed.rs:355, 508, 512, 517`, `src/mir/control/lower/state.rs:1750, 1857`, `src/typeck/hir_hm/env.rs:562, 563, 568, 569`).
     - `tests/frontend_rewrite_test_migration.rs`: **7 passed; 1 failed** (`ledger_backfills_all_post_baseline_passed_additions`: `left: 2793, right: 2792`), proving an exact `+1` live non-ignored `#[test]` delta.
     - `tests/pub_fn_zero_ref_census.rs`: **3 passed; 1 failed** (`d386_pub_fn_census_scale_is_stable`: `` `pub fn` 总数 820 超出 [250, 810] ``), while `d386_zero_reference_pub_fn_count_is_bounded` (`41` in `[20, 60]`), `d386_representative_zero_reference_functions`, and `d386_no_dead_code_allow_attributes` (`0`) all passed.
3. **Post-`cargo fmt` line-shift verification:**
   - `cargo fmt --all -- --check` initially failed (exit 1) across 5 files, including a 3-line-to-1-line `format!(...)` collapse at `src/mir/control/lower/state.rs:200` (`-2` lines), which shifted `state.rs`'s two `Type::Any` sites from `1750`/`1857` to `1748`/`1855`. Both `src/typeck/lint/any_census.json` and `tests/any_policy.rs:529` were re-bound to `1748`/`1855` after `cargo fmt --all`.

---

## 3. `Any` Census Re-Binding Table

All 10 moved entries retained their exact prior `path`, `constructor`, `snippet`, `count`, `classification`, `reason`, and `baseline` flags; zero new `Type::Any`/`Type::any_tensor()`/`DeviceType::Any` occurrences were added and zero `rule_gap` entries were reclassified.

| File | Old Line | Pre-`fmt` Line | Final Line | Classification | Constructor | Snippet Verified |
|---|---:|---:|---:|---|---|---|
| `src/hir/typed.rs` | 350 | 355 | **355** | `explicit_contract` | `type_any` | `Type::Any` |
| `src/hir/typed.rs` | 501 | 508 | **508** | `explicit_contract` | `type_any` | `results.insert_fn_return_type("any_fn".to_string(), Type::Any);` |
| `src/hir/typed.rs` | 505 | 512 | **512** | `explicit_contract` | `type_any` | `results.insert_fn_return_type("nested_fn".to_string(), Type::List(Box::new(Type::Any)));` |
| `src/hir/typed.rs` | 510 | 517 | **517** | `explicit_contract` | `type_any` | `generics: vec![Type::Any],` |
| `src/mir/control/lower/state.rs` | 1737 | 1750 | **1748** | `explicit_contract` | `type_any` | `Type::Any \| Type::Unknown \| Type::TypeVar(crate::common::types::TypeVarId::Meta(_)),` |
| `src/mir/control/lower/state.rs` | 1844 | 1857 | **1855** | `explicit_contract` | `type_any` | `Type::Any` |
| `src/typeck/hir_hm/env.rs` | 541 | 562 | **562** | `rule_gap` | `type_any` | `vec![Type::List(Box::new(Type::Any))],` |
| `src/typeck/hir_hm/env.rs` | 542 | 563 | **563** | `rule_gap` | `type_any` | `Type::Any,` |
| `src/typeck/hir_hm/env.rs` | 547 | 568 | **568** | `rule_gap` | `type_any` | `vec![Type::List(Box::new(Type::Any))],` |
| `src/typeck/hir_hm/env.rs` | 548 | 569 | **569** | `rule_gap` | `type_any` | `Type::List(Box::new(Type::Any)),` |

- **Finding on `src/typeck/hir_hm/env.rs:278` (`rule_gap`):** **Still present at line 278 unchanged** (`receiver_ty: Type::Any,`, `baseline: true`). Because all edits to `src/typeck/hir_hm/env.rs` started at line 416 (`Inferencer::finish`), line 278 did not move and was not removed; its entry remains bound at line 278.
- **Additional consumer update:** `tests/any_policy.rs:529` updated `("src/mir/control/lower/state.rs", 1844, "Type::Any")` → `("src/mir/control/lower/state.rs", 1855, "Type::Any")`.
- **Derived census totals (verified by `AnyCensus::run` and `tests/any_policy.rs`):**
  - Immutable baseline (`31f481402081e9bfb46c610f456c04255259ebce`): **354** occurrences across **46** files (unchanged).
  - Live tree census: **346** entry groups / **369** total occurrences across **53** files (unchanged):
    - `explicit_contract`: **224** entry groups / **245** occurrences
    - `rule_gap`: **122** entry groups / **124** occurrences (unchanged; 0 added, 0 reclassified)
  - Unclassified occurrences: **0**; stale ledger groups: **0**.

---

## 4. A10 Test Migration Ledger Derivation

All counts were derived directly from the live tree scan in `tests/frontend_rewrite_test_migration.rs` and `Group-Object category` on `tests/frontend_rewrite_test_migration.json` against Git baseline `31f481402081e9bfb46c610f456c04255259ebce` (`2173` Windows-runnable / `2176` cross-platform non-ignored with `3` `#[cfg(unix)]` tests).

| Metric | Before P6-2 (`76a444b`) | Delta | After P6-2 | Derivation |
|---|---:|---:|---:|---|
| `eval_removed` | 20 | 0 | 20 | `Group-Object category` on `frontend_rewrite_test_migration.json` |
| `repl_removed` | 14 | 0 | 14 | `Group-Object category` on `frontend_rewrite_test_migration.json` |
| `removed` (`eval + repl`) | 34 | 0 | 34 | `20 + 14` |
| `migrated_to_new_frontend` | 92 | 0 | 92 | Net 0 (1-to-1 relocation) |
| `semantic_change_replacement` | 31 | 0 | 31 | Net 0 (1-to-1 replacement) |
| `added` | 650 | +1 | 651 | +1 `new_coverage` test in `tests/typeck_results_contract.rs` |
| Total ledger entries | 807 | +1 | 808 | `20 + 14 + 92 + 31 + 651` |
| `EXPECTED_NEW_PASSED` (Windows) | 2789 | +1 | 2790 | `2173 - 34 + 651 = 2790` (matches full suite `PASSED=2790`) |
| `EXPECTED_ALL_NON_IGNORED` (cross-platform) | 2792 | +1 | 2793 | `2176 - 34 + 651 = 2793` (matches live scanner `2793`) |

---

## 5. `pub fn` Census Numbers

Measured directly over `src/**/*.rs` using the exact algorithm in `tests/pub_fn_zero_ref_census.rs`:

- **Unique `pub fn` names in `src/`:** `809` (at `76a444b`) → **`820`** (net **+11** unique names, **0** removed).
  - All 11 newly added unique `pub fn` names are in `src/common/results.rs` (required by Slice P6-2 Interfaces / OD-4 Option A) and every single one is actively referenced in `src/` (`>= 2` matches) and exercised by `tests/typeck_results_contract.rs`:
    `arena` (173), `arena_mut` (17), `binding_id` (12), `expr_effect_id` (3), `expr_type_id` (20), `fn_return_type_id` (3), `resolve_symbol` (4), `resolve_type` (86), `symbols` (360), `symbols_mut` (7), `with_arena` (2).
  - Note: `TypeckResults::{resolve_shape, resolve_device, resolve_effect_row}` share names with existing `TypeArena` methods from P6-1 and added 0 unique names.
- **Zero-reference `pub fn` count in `src/`:** `46` → **`41`** (**-5**, well within the untouched `[20, 60]` bound).
  - P6-2 wired 5 of P6-1's `TypeArena` methods into production `src/`: `intern_shape` (`n=3`), `intern_device` (`n=3`), `intern_effect_row` (`n=3`), `resolve_effect_row` (`n=9`), `intern_nominal` (`n=3`).
- **`#[allow(dead_code)]` in `src/`:** **`0`** (untouched check passes).
- **Representative zero-ref assertions:** **8/8 pass** (untouched).
- **Scale bound update:** Tightened from `[250, 810]` to **`[250, 825]`** (measured `820` + 5 margin, following the documented audit-and-rebound protocol).

---

## 6. Validation Outputs

Toolchain: `RUSTUP_HOME=D:\.rustup`, `CARGO_HOME=D:\.cargo`, `rustc 1.100.0 (0ef1bc386 2026-11-09)` (`stable-x86_64-pc-windows-msvc`).

| Command | Result | Summary |
|---|---|---|
| `cargo fmt --all -- --check` | **PASS** (exit 0) | Clean formatting across workspace |
| `cargo check --all-targets` | **PASS** (exit 0) | All lib/bin/example/test targets check cleanly (18.26s) |
| `cargo clippy --all-targets --all-features -- -D warnings` | **PASS** (exit 0) | 0 warnings (31.46s) |
| `cargo test --test any_policy --test frontend_rewrite_test_migration --test pub_fn_zero_ref_census --test core_architecture_guard --test typeck_results_contract --test lowering_typed_results --test tensor_rules_v2 --test numeric_cast_result -j 1 --no-fail-fast` | **PASS** (exit 0) | **151 passed, 0 failed**: `any_policy` 15/15; `core_architecture_guard` 42/42 (allowlist 0 violations, `FILE_BUDGET_LINES <= 2000`, `RUNTIME_BASELINE` untouched); `frontend_rewrite_test_migration` 8/8; `lowering_typed_results` 25/25; `numeric_cast_result` 30/30; `pub_fn_zero_ref_census` 4/4; `tensor_rules_v2` 10/10; `typeck_results_contract` 17/17 |
| `cargo test --all-targets -j 1 --no-fail-fast` | **PASS** (exit 0) | **311 test blocks, 2790 passed, 0 failed, 2 ignored, 0 measured, 0 filtered out** (duration 16m51s) |

---

## 7. Plan-vs-Tree Conflicts & Rulings

### Conflict 1: `pub fn` census scale bound vs Slice P6-2 required public APIs
- **Plan text:** Global Constraints (line 28) still references `[250, 800]`, and Slice P6-2's Files / `git add` list (lines 483–491, 564) omits `tests/pub_fn_zero_ref_census.rs`. At the same time, Slice P6-2 Interfaces (line 506) explicitly requires adding `with_arena`, `arena`, `arena_mut`, `symbols`, `symbols_mut`, `expr_type_id`, `binding_id`, `expr_effect_id`, `fn_return_type_id`, `resolve_type`, `resolve_shape`, `resolve_device`, `resolve_effect_row`, and `resolve_symbol` as `pub fn` on `common::results::TypeckResults<K>`.
- **Live tree:** P6-1 already moved the scale ceiling to `810` for measured `809`. Adding P6-2's 11 new unique `pub fn` names brought the measured unique `pub fn` count to `820` (exceeding `810`), while wiring 5 P6-1 `TypeArena` methods and reducing zero-ref from `46` to `41`.
- **Ruling:** Follow the documented audit-and-rebound protocol in `tests/pub_fn_zero_ref_census.rs` (same precedent as P6-1): keep all required public contract methods on `TypeckResults<K>`, record the full audit and measured numbers (`820` unique / `41` zero-ref) in the guard comment, move only the scale bound tightly from `810` to `825`, and leave `[20, 60]`, representative zero-ref assertions, and `#[allow(dead_code)] == 0` untouched.

### Conflict 2: Additional modified files beyond Slice P6-2's enumerated file list
- **Plan text:** Slice P6-2's Files and `git add` lists (lines 483–491, 564) enumerate `src/typeck/hir_hm/env.rs` and `tests/any_policy.rs`, but do not list `src/typeck/hir_hm/{mod,expr/mod,method_dispatch}.rs`, `src/typeck/lint/any_census.json`, `tests/numeric_cast_result.rs`, `tests/tensor_rules_v2.rs`, or `tests/pub_fn_zero_ref_census.rs`.
- **Live tree:** Changing `MethodResolution`, `TraitResolution`, `CastConclusion`, `TensorWitness`, and `TensorLoweringPlan` to interned IDs requires: (a) crate-internal staging structs in `hir_hm/{mod,expr/mod,method_dispatch}.rs` until `hir_hm` is deleted in P6-11, (b) updating direct test callers in `tests/numeric_cast_result.rs` and `tests/tensor_rules_v2.rs`, (c) re-binding shifted `Type::Any` coordinates in `src/typeck/lint/any_census.json` (required by plan §6.2 Risk #5 alongside `tests/any_policy.rs`), and (d) updating `tests/pub_fn_zero_ref_census.rs` per Conflict 1.
- **Ruling:** Include all of these directly required files in the single Slice P6-2 commit with zero compatibility shims (`AGENTS.md` §0).

### Conflict 3: Pre-`fmt` vs post-`fmt` `state.rs` `Type::Any` coordinates
- **Controller handoff vs live tree:** The unformatted working tree placed `src/mir/control/lower/state.rs`'s two `Type::Any` occurrences at lines `1750` and `1857`. Running `cargo fmt --all` collapsed a 3-line `format!(...)` at line `200` to 1 line (`-2` lines), moving those two occurrences to lines `1748` and `1855`.
- **Ruling:** Re-bind `src/typeck/lint/any_census.json` and `tests/any_policy.rs:529` to the post-`cargo fmt` lines (`1748` and `1855`) so `cargo fmt --all -- --check` and `cargo test --test any_policy` both pass cleanly on the committed tree.
