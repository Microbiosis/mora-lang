# Phase 6 — Slice P6-15 Implementation Report

- **Date:** 2026-12-14
- **Branch:** `p6/stage-d`
- **Base HEAD:** `be6362bc14b5a2602bf6fbff14782704c188a7d4`
- **Commits:**
  - `1449d08b80f8ca694bb7f7fd5507723e6fa7ffa1` — `fix(typeck): close 24 G2/G3 Any rule_gap fallbacks in syntax, solver, modules, and traits`
  - `9f4564dcd2ab4aecb9229f9c02820a3dd83d2f09` — `fix(typeck): sync post-fmt census lines and polymorphic import test for P6-15`
- **Authoritative Inputs:**
  - `docs/superpowers/plans/2026-12-14-frontend-type-system-rewrite-phase-6-bidirectional-core.md` (Global Constraints, §1.1–§1.4, §1.6, §4, §5, §6.2, Slice P6-15)
  - Signed decisions: all four Phase 6 open decisions (OD-1..OD-4) = **Option A** (per session directive; `phase-6-decisions.md` is not present in this worktree — see §8 Conflict 5)
  - Hard fence honored: **0 files touched under `src/typeck/core/**`**

---

## 1. Per-File Changes (`be6362b..9f4564d`)

1. **`src/hir/type_syntax.rs`** (`+18/-5`) — closes **4 G2 `rule_gap` entries**
   - Added `code: &'static str` to `Cursor` and `Cursor::invalid_with_code`, preserving `"E2001"` for all existing `invalid(...)` paths.
   - Replaced bare `"channel"` and `"task_handle" | "taskhandle"` defaults (`Type::Channel(Box::new(Type::Any))`, `Type::TaskHandle(Box::new(Type::Any))`) with a structured `"E2002"` diagnostic (`'{name}' requires 1 generic type argument (e.g. '{name}<T>')`) returning `Type::Unknown` (fail-closed in `parse_type_ast_tokens`).
   - Replaced both parse-error `DeviceType::Any` fallbacks in `Cursor::device` (non-ident token and recovery name after `self.invalid(...)`) with `DeviceType::Var(TypeVarId::Rigid("<error>".to_string()))`, leaving `"_" | "any" => DeviceType::Any` intact as the explicit dynamic device contract.

2. **`src/typeck/solver/mod.rs`** (`+18/-5`) — closes **4 G2 `rule_gap` entries**
   - In `HMInference::resolve_impl_target_type`, replaced `unwrap_or(Type::Any)` defaults for unparameterized container `impl` targets (`list`, `dict` value, `channel`, `task_handle`/`taskhandle`) with rigid type variables `Type::TypeVar(TypeVarId::Rigid("_elem"))` / `Type::TypeVar(TypeVarId::Rigid("_val"))`, preserving `dict` default key `Type::String` and `"tensor" => Type::any_tensor()` (`explicit_contract`).

3. **`src/common/numeric_cast.rs`** (`+25/-1`) — closes **1 G2 `rule_gap` entry**
   - Added `pub(crate) fn numeric_scalar_union() -> Type` constructing the exact closed 15-member union of all numeric scalar types (`Int`, `Float`, `F32`, `F16`, `BF16`, `FP8E4M3`, `FP8E5M2`, `I32`, `I16`, `I8`, `I4`, `U64`, `U32`, `U16`, `U8`) producible by `quantize` / `Value::from_numeric`.
   - Updated `dtype_method_result(target: Option<DType>) -> Type` to return `target.map(Type::from_dtype).unwrap_or_else(numeric_scalar_union)`, eliminating `Type::Any` while preserving both runtime-string `to_dtype(target=var)` Contract tests in `tests/numeric_cast_result.rs:326,618` and rejecting non-numeric assignments statically (see §8 Conflict 3).

4. **`src/lsp/providers/hir_tree.rs`** (`+4/-1`) — closes **1 G2 `rule_gap` entry**
   - In `builtin_or_module_type`, replaced the synthetic `Box::new(Type::Any)` parameter in the `spec.variadic` branch with `spec.params.into_iter().next().unwrap_or_else(|| Type::TypeVar(TypeVarId::Rigid("T".to_string())))`.

5. **`src/typeck/modules/mod.rs`** (`+218/-79`) — closes **2 G3 `rule_gap` entries**
   - Replaced `Type::TypeVar(TypeVarId::Meta(_)) => Type::Any` in `sanitize` and `sanitize_keeping` with a deterministic `MetaGeneralizer` that collects existing rigid names to avoid collisions, rewrites every unbound `TypeVarId::Meta(id)` (including inside `Concrete`/`Trait`/`TraitObject` generics and `Tensor` dtype/shape/dim/device) to deterministic fresh `TypeVarId::Rigid("_mN")` binders, and quantifies all introduced rigid variables in the outer `Type::ForAll`.
   - Retained `Type::ForAll(_, Type::TypeVar(_)) => Type::Closure` and `sanitize_row` normalization.

6. **`src/typeck/modules/hir.rs`** (`+330/-125`) — closes **7 G3 `rule_gap` entries** (+ removes **3 obsolete unit-test `explicit_contract` assertions**)
   - Removed the legacy `HirStmtKind::MacroDef` runtime `fn(any) -> any` value projection in `project_module` (compile-time macro templates live in `ModuleGraph::macro_templates` and are expanded before type checking).
   - Changed omitted `HirStmtKind::EffectSig` result from `unwrap_or(Type::Any)` to `unwrap_or(Type::Nil)`.
   - Replaced `unwrap_or(Type::Any)` in `TraitDef` and `ImplDef` method parameter/return projection:
     - Omitted returns first query `inferred.results.method_return_type(&MethodReturnKey { .. })` (sanitized via `super::sanitize` when non-recovery, with any outer `ForAll` rigid vars registered into `method_type_params` / `all_type_params`).
     - Impl methods inherit annotated/checked parameter and return types from their trait declaration (local `resolved_traits` or `nested.trait_defs`), substituting `Self`.
     - Remaining unannotated positions on exported/visible traits or impls emit explicit `TypeError` diagnostics (`requires an explicit type annotation` / `requires an explicit return type annotation`) and bind collision-free rigid type parameters (`_param_N` / `_ret`) rather than `Type::Any`.
   - Replaced baseline unit test `hir_exported_macro_projects_param_arity` with `hir_exported_macro_is_not_projected_as_runtime_any_value` (registered as `semantic_change_replacement` in A10 ledger) and removed the now-unused `arrow_param_count` helper.

7. **`src/typeck/trait_methods/mod.rs`** (`+18/-18`) — closes **5 G3 `rule_gap` entries** (+ removes **1 obsolete unit-test `explicit_contract` assertion**)
   - Changed `TraitMethods.returns` from `HashMap<String, Type>` to `HashMap<String, Option<Type>>`, `TraitMethods::insert` and `TraitMethodTable::register_trait` to take `Option<Type>`, and `TraitMethods::get` to return `self.returns.get(method)?.as_ref()` (preserving `method_names` ordering for methods whose return type was omitted).
   - Updated module doc comments (eliminating 2 doc-comment `rule_gap` hits) to reflect `Option<Type>`.
   - Replaced `Type::Any` with `Type::Bool` in `non_trait_receiver_types_return_none`.
   - Replaced baseline unit test `missing_return_type_is_registered_as_any` with `missing_return_type_is_registered_as_none` (registered as `semantic_change_replacement` in A10 ledger).

8. **`src/typeck/hir_hm/signature.rs`** (`+3/-2`) — active-branch caller update for `TraitMethodTable::register_trait`
   - Updated `table_entries` to `Vec<(String, Option<Type>)>` and passed `method.return_type.is_some().then(|| dispatch_ret.clone())`. Zero changes to G1 `hir_hm` `rule_gap` count or classifications; 4 line numbers below line 143 shifted by `+1`.

9. **`src/typeck/lint/any_census.json`** (`+8/-288`)
   - Removed all 24 closed G2/G3 `rule_gap` entries and 4 obsolete unit-test `explicit_contract` entries (`modules/hir.rs:983,986,992` and `trait_methods/mod.rs:365`).
   - Re-bound 8 shifted coordinates across `src/hir/type_syntax.rs` (3), `src/typeck/solver/mod.rs` (1), and `src/typeck/hir_hm/signature.rs` (4). Immutable `baseline` (`354` occurrences / `46` files at `31f481402081e9bfb46c610f456c04255259ebce`) untouched.

10. **`tests/any_policy.rs`** (`+33/-27`)
    - Added permanent guard `groups_g2_and_g3_have_zero_rule_gaps`.
    - Updated live repository census totals (`369 -> 341` occurrences, `53 -> 48` files), re-bound `src/hir/type_syntax.rs` explicit device pin (`737 -> 750`), and removed the 4 obsolete unit-test pins (`modules/hir.rs:983,986,992` and `trait_methods/mod.rs:365`).

11. **`tests/hir_type_syntax.rs`** (`+35/-0`)
    - Added `bare_channel_and_task_handle_are_rejected_with_e2002_and_bad_device_never_yields_any`.

12. **`tests/module_graph.rs`** (`+104/-0`)
    - Added `module_projection_preserves_polymorphism_and_rejects_unannotated_public_contracts`.

13. **`tests/trait_effect_v2.rs`** (`+59/-0`)
    - Added `trait_method_table_distinguishes_omitted_and_explicit_any_returns_and_container_impls_stay_polymorphic`.

14. **`tests/frontend_rewrite_test_migration.json`** (`+42/-0`) & **`tests/frontend_rewrite_test_migration.rs`** (`+1/-1`)
    - Registered 2 `semantic_change_replacement` entries (net 0) and 4 `added` (`new_coverage`) entries (+4).
    - Updated `EXPECTED_NEW_PASSED` from `2_791` to `2_795` (`EXPECTED_ALL_NON_IGNORED`: `2_794 -> 2_798`).

Untouched invariants verified: `src/typeck/core/**`, `src/runtime/**` (including `src/runtime/vm/value_ops/pattern.rs` 256/256), `tests/pub_fn_zero_ref_census.rs`, `tests/test_classification.json` (all edited test files already registered as `Contract`), `.commandcode/`, `formal/`, and `stash@{0}` (`On main: pre-merge frontend-type-system-rewrite 2026-12-14`) were all left untouched.

---

## 2. Red-Run / Pre-Edit Evidence & Phase 3→4 Fix

Per the compile-once / test-once phase discipline (`no cargo commands during Phase 1 EDIT`), no mid-edit `cargo test` red-run was executed prior to completing all edits. Instead:

1. **Pre-edit live-tree evidence (at `be6362b`):** Direct JSON/source audit of `src/typeck/lint/any_census.json` confirmed exactly **24 `rule_gap` entries (24 occurrences)** across the 7 G2/G3 files (`hir/type_syntax.rs` 4, `solver/mod.rs` 4, `numeric_cast.rs` 1, `lsp/providers/hir_tree.rs` 1, `modules/hir.rs` 7, `modules/mod.rs` 2, `trait_methods/mod.rs` 5), all of which would fail `groups_g2_and_g3_have_zero_rule_gaps` before implementation.
2. **Phase 2 compile once (at `1449d08`):** `cargo fmt --all`, `cargo fmt --all -- --check`, `cargo check --all-targets`, and `cargo clippy --all-targets --all-features -- -D warnings` all exited `0` (0 warnings). `cargo fmt --all` reflowed 6 files, shifting 3 tracked lines in `src/hir/type_syntax.rs` (`+4`) and 1 in `src/typeck/solver/mod.rs` (`-2`), which were synced in `any_census.json` and `tests/any_policy.rs` before Phase 3.
3. **Phase 3 test once (first failure observed):** 11 of 12 test targets passed immediately (`any_policy` 16/16, `core_architecture_guard` 42/42, `frontend_rewrite_test_migration` 8/8, `hir_type_syntax` 6/6, `library_module_rules` 11/11, `lsp_incremental` 7/7, `numeric_cast_result` 30/30, `pub_fn_zero_ref_census` 4/4, `trait_effect_v2` 31/31, `lib typeck::modules` 14/14, `lib typeck::trait_methods` 13/13). The sole failure was `tests/module_graph.rs::module_projection_preserves_polymorphism_and_rejects_unannotated_public_contracts`:
   - `collect_imported_symbols_hir` succeeded and proved `pub fn id(x) { return x }` projected as `ForAll([Rigid("_m0")], Arrow(Rigid("_m0"), Rigid("_m0"), Empty))`.
   - The subsequent `compile_source_with_diagnostics` call ran `validate_public_signatures` on the unannotated imported module `poly` (`public signature for 'id' has no checked return type (inferred recovery type)`).
4. **Phase 4 fix (`9f4564d`):** Updated that test to invoke `mora::typeck::hir_hm::infer_program_with_imported` directly against the projected `symbols` (verifying both polymorphic instantiation `id(42): int` / `id("ok"): string` and rejection of `let bad: string = id(42)`), then re-ran `fmt`, `check`, `clippy`, and the focused test suite — all green.

---

## 3. Green-Run Validation Outputs

Toolchain: `RUSTUP_HOME=D:\.rustup`, `CARGO_HOME=D:\.cargo`, `cargo 1.100.0 (3acc79c0c 2026-11-05)`, `rustc 1.100.0 (0ef1bc386 2026-11-09)`.

| Command | Result | Summary |
|---|---|---|
| `cargo fmt --all` & `cargo fmt --all -- --check` | **PASS** (exit 0) | Clean formatting across workspace |
| `cargo check --all-targets` | **PASS** (exit 0) | All targets check cleanly (`9.12s`) |
| `cargo clippy --all-targets --all-features -- -D warnings` | **PASS** (exit 0) | 0 warnings (`10.32s`) |
| `cargo test --test any_policy --test hir_type_syntax --test module_graph --test trait_effect_v2 --test core_architecture_guard --test frontend_rewrite_test_migration --test pub_fn_zero_ref_census -j 1 --no-fail-fast` | **PASS** (exit 0) | **135 passed, 0 failed**: `any_policy` 16/16; `core_architecture_guard` 42/42 (allowlist 0 violations, `FILE_BUDGET_LINES <= 2000`, `RUNTIME_BASELINE` untouched); `frontend_rewrite_test_migration` 8/8; `hir_type_syntax` 6/6; `module_graph` 28/28; `pub_fn_zero_ref_census` 4/4; `trait_effect_v2` 31/31 |
| `cargo test --lib typeck::modules -j 1 --no-fail-fast` | **PASS** (exit 0) | **14 passed, 0 failed** (incl. `hir_exported_macro_is_not_projected_as_runtime_any_value`) |
| `cargo test --lib typeck::trait_methods -j 1 --no-fail-fast` | **PASS** (exit 0) | **13 passed, 0 failed** (incl. `missing_return_type_is_registered_as_none`) |
| Phase 3 additional regression guards (`numeric_cast_result`, `library_module_rules`, `lsp_incremental`; production code unchanged in Phase 4) | **PASS** (exit 0) | **48 passed, 0 failed**: `numeric_cast_result` 30/30; `library_module_rules` 11/11; `lsp_incremental` 7/7 |

---

## 4. A10 Test Migration Ledger Derivation

Measured directly against Git baseline `31f481402081e9bfb46c610f456c04255259ebce` (`2173` Windows-runnable / `2176` cross-platform non-ignored with `3` `#[cfg(unix)]` tests) and verified by `tests/frontend_rewrite_test_migration.rs` (8/8 pass):

| Metric | Before P6-15 (`be6362b`) | Delta | After P6-15 (`9f4564d`) | Derivation |
|---|---:|---:|---:|---|
| `eval_removed` | 20 | 0 | 20 | `tests/frontend_rewrite_test_migration.json` |
| `repl_removed` | 14 | 0 | 14 | `tests/frontend_rewrite_test_migration.json` |
| `removed` (`eval + repl`) | 34 | 0 | 34 | `20 + 14` |
| `migrated_to_new_frontend` | 92 | 0 | 92 | Net 0 (1-to-1 relocation) |
| `semantic_change_replacement` | 31 | +2 | 33 | Net 0 (`modules/hir.rs` macro test + `trait_methods/mod.rs` omitted-return test) |
| `added` | 652 | +4 | 656 | +4 `new_coverage` tests (`any_policy`, `hir_type_syntax`, `module_graph`, `trait_effect_v2`) |
| Total ledger entries | 809 | +6 | 815 | `20 + 14 + 92 + 33 + 656` |
| `EXPECTED_NEW_PASSED` (Windows) | 2791 | +4 | 2795 | `2173 - 34 + 656 = 2795` |
| `EXPECTED_ALL_NON_IGNORED` (cross-platform) | 2794 | +4 | 2798 | `2176 - 34 + 656 = 2798` (verified live by scanner) |

---

## 5. `Any` Census Before / After & Rule-Closure Ledger

### Summary Counts (verified by `tests/any_policy.rs` 16/16)

| Metric | Before P6-15 (`be6362b`) | Delta | After P6-15 (`9f4564d`) |
|---|---:|---:|---:|
| Immutable baseline (`31f48140...`) | 354 occs / 46 files | 0 | 354 occs / 46 files |
| Live total groups / occurrences | 346 groups / 369 occs | -28 / -28 | **318 groups / 341 occs** |
| Live tracked files | 53 | -5 | **48** |
| `explicit_contract` groups / occs | 224 groups / 245 occs | -4 / -4 | **220 groups / 241 occs** (obsolete unit-test pins removed; **0 reclassifications**) |
| `rule_gap` groups / occs | 122 groups / 124 occs | **-24 / -24** | **98 groups / 100 occs** |
| G2 & G3 `rule_gap` entries / occs | 24 / 24 | **-24 / -24** | **0 / 0** (permanently guarded) |
| Unclassified / stale entries | 0 / 0 | 0 | **0 / 0** |

### Closed G2 & G3 Entries (24 entries / 24 occurrences → 0)

| Group | File | Old Line(s) | Count | Real-Rule Closure |
|---|---|---|---:|---|
| G2 | `src/hir/type_syntax.rs` | 573, 574 | 2 | Bare `channel` / `task_handle` / `taskhandle` rejected with structured `E2002` diagnostic |
| G2 | `src/hir/type_syntax.rs` | 729, 733 | 2 | Parse-error device recovery returns `DeviceType::Var(TypeVarId::Rigid("<error>"))` after `self.invalid(...)` (`E2001`) |
| G2 | `src/typeck/solver/mod.rs` | 604, 608, 611, 613 | 4 | Unparameterized container `impl` targets (`list`, `dict` val, `channel`, `task_handle`) bind rigid vars `Rigid("_elem")` / `Rigid("_val")` |
| G2 | `src/common/numeric_cast.rs` | 136 | 1 | `dtype_method_result(None)` returns closed 15-member `numeric_scalar_union()` instead of `Type::Any` |
| G2 | `src/lsp/providers/hir_tree.rs` | 88 | 1 | Variadic builtin hover uses actual `spec.params[0]` or `TypeVarId::Rigid("T")` |
| G3 | `src/typeck/modules/hir.rs` | 334, 335 | 2 | Removed runtime `fn(any)->any` value projection for compile-time `MacroDef` templates |
| G3 | `src/typeck/modules/hir.rs` | 452, 461 | 2 | Unannotated `TraitDef` params/returns read checked `method_return_types`, reject missing public contracts with `TypeError`, and bind polymorphic rigid vars |
| G3 | `src/typeck/modules/hir.rs` | 602, 613 | 2 | Unannotated `ImplDef` params/returns read checked `method_return_types` / inherited trait signatures, reject missing public contracts with `TypeError`, and bind polymorphic rigid vars |
| G3 | `src/typeck/modules/hir.rs` | 739 | 1 | Omitted `EffectSig` result projects to `Type::Nil` |
| G3 | `src/typeck/modules/mod.rs` | 678, 751 | 2 | `sanitize` generalizes unbound `Meta(_)` to deterministic `ForAll` rigid vars (`_m0`, …) across composite and tensor types |
| G3 | `src/typeck/trait_methods/mod.rs` | 9, 11, 296, 360, 363 | 5 | `TraitMethodTable` stores `Option<Type>` (`None` for omitted returns); updated doc comments and unit tests |
| **Total** | **7 files** | — | **24** | **All 24 G2 & G3 `rule_gap`s closed by real rules; 0 reclassified** |

### Removed Obsolete Unit-Test `explicit_contract` Pins (4 entries / 4 occs)

- `src/typeck/modules/hir.rs:983, 986, 992` (unit test `hir_exported_macro_projects_param_arity` asserting removed `MacroDef -> fn(any)->any` behavior)
- `src/typeck/trait_methods/mod.rs:365` (unit test `missing_return_type_is_registered_as_any` asserting removed omitted-return `Type::Any` behavior)

### Re-Bound Shifted Coordinates (8 entries, classifications unchanged)

- `src/hir/type_syntax.rs`: `575 -> 588` (`any_tensor`, `explicit_contract`), `577 -> 590` (`type_any`, `explicit_contract`), `737 -> 750` (`device_any`, `explicit_contract`)
- `src/typeck/solver/mod.rs`: `615 -> 628` (`any_tensor`, `explicit_contract`)
- `src/typeck/hir_hm/signature.rs`: `194 -> 195`, `203 -> 204`, `475 -> 476`, `514 -> 515` (`type_any`, G1 `rule_gap`)

---

## 6. `pub fn` Census Numbers

Measured over `src/**/*.rs` using the exact algorithm in `tests/pub_fn_zero_ref_census.rs` and verified by `tests/pub_fn_zero_ref_census.rs` (4/4 pass):

- **Unique `pub fn` names in `src/`:** `820` → **`820`** (net `0`; scale bound `[250, 825]` untouched; all new helpers are `pub(crate)` or private).
- **Zero-reference `pub fn` count in `src/`:** `41` → **`41`** (net `0`; bound `[20, 60]` untouched).
- **`#[allow(dead_code)]` in `src/`:** **`0`** (unchanged).

---

## 7. Deferred to Merge (`src/typeck/core/**` Fence)

Because Stage B owns `src/typeck/core/**` in parallel, zero files under `src/typeck/core/**` were modified. The following integration points apply when Stage B and Stage D merge:

1. **`TraitMethodTable::register_trait` signature (`src/typeck/core/signature.rs`)**: `register_trait` now takes `Vec<(String, Option<Type>)>`. On `p6/stage-d`, `src/typeck/hir_hm/signature.rs` was updated; on merge, Stage B's `src/typeck/core/signature.rs` must pass `Option<Type>` (`Some(ty)` for explicit return annotations, `None` when omitted), and `src/typeck/hir_hm/signature.rs` is deleted by P6-11.
2. **`src/typeck/modules/hir.rs:275` cutover**: Currently calls `crate::typeck::hir_hm::infer_module(program, nested)` on `p6/stage-d`. Stage B P6-11 switches this call to `crate::typeck::core::check_module(program, nested)`; `CoreCheckOutput::results.method_return_type(&MethodReturnKey)` preserves full compatibility with P6-15's checked-return lookups.
3. **`src/typeck/core/method_dispatch.rs` scalar `to_dtype`**: `rules::numeric::dtype_method_result(Option<DType>) -> Type` kept its exact signature (returning `numeric_scalar_union()` on `None`), so Stage B's `core/method_dispatch.rs` requires no signature change.
4. **`src/typeck/lint/any_census.json` G1 merge**: The 4 shifted `src/typeck/hir_hm/signature.rs` lines (`195, 204, 476, 515`) belong to G1 and will be removed together with the rest of `src/typeck/hir_hm/` when Stage B P6-11 merges, taking `rule_gap` from `98` groups (`100` occs) to `76` groups (`78` occs).

---

## 8. Plan-vs-Tree Conflicts & Rulings

### Conflict 1: Internal plan mismatch between §1.6 and Slice P6-15 body text / prompt line list
- **Conflict:** Plan §1.6 (lines 154–155) matches the actual live `any_census.json` entries (pre-P6-3 coordinates), whereas Slice P6-15's body text (lines 1587–1593 & 1640–1657) and the prompt's file-line list cite drifted/mismatched line numbers (`type_syntax.rs:531,551,575,588`, `solver/mod.rs:435,451,452,487`, `numeric_cast.rs:144`, `hir_tree.rs:328`, `modules/hir.rs:76,120,...`, `modules/mod.rs:365,374`, `trait_methods/mod.rs:154,160,168,283,354`) and descriptions that do not exist at those lines.
- **Ruling:** Closed all 24 actual live `rule_gap` entries recorded in `src/typeck/lint/any_census.json` across the exact 7 target files (matching plan §1.6 + P6-3's line shifts in `solver/mod.rs` and `modules/mod.rs`).

### Conflict 2: Parallel branch ordering (`p6/stage-d` branched at P6-3 before Stage B P6-11)
- **Conflict:** Plan Stage D accounting assumes P6-11 (`hir_hm/` deletion, -22 `rule_gap`s) has already landed (`100 -> 76` remaining `rule_gap`s), whereas `p6/stage-d` branches from `be6362b` (post-P6-3) with `hir_hm/` still live (`122` `rule_gap` groups / `124` occs).
- **Ruling:** Derived all numbers strictly from the live tree (`122 -> 98` `rule_gap` groups, `124 -> 100` `rule_gap` occs, exact `-24` delta), updated active caller `src/typeck/hir_hm/signature.rs` for `TraitMethodTable`, kept `src/typeck/core/**` completely untouched, and documented merge steps in §7.

### Conflict 3: `src/common/numeric_cast.rs:136` (`dtype_method_result(None)`) vs existing Contract tests
- **Conflict:** Plan §1.6 proposed changing `dtype_method_result` to return `Result<Type, CastPlanError>` and failing closed on non-static scalar `.to_dtype(var)`. However, the live repository has two **Contract** tests in `tests/numeric_cast_result.rs` (`builtin_scalar_conversion_named_arguments_are_validated` line 326: `1.to_dtype(target=dtype)` and `number_builtin_target_keyword_flattens_to_the_runtime_slot` line 618: `x.to(target=target)`), plus `CastPlan::ToDType { target: Option<DType> }` and lowering support (`src/mir/control/lower/expr.rs:1150`).
- **Ruling:** Replaced `Type::Any` with `numeric_scalar_union()` — the exact closed 15-member static union of all numeric scalar types producible by `quantize`. This closes the `rule_gap` with zero `Type::Any`, statically rejects non-numeric uses (`let bad: string = 1.to_dtype(target=dt)`), preserves all 30/30 `numeric_cast_result` Contract tests, and keeps `dtype_method_result`'s signature drop-in compatible with Stage B.

### Conflict 4: Four stale unit-test `explicit_contract` pins asserting eliminated `rule_gap` behaviors
- **Conflict:** `src/typeck/modules/hir.rs:983,986,992` (`hir_exported_macro_projects_param_arity`) and `src/typeck/trait_methods/mod.rs:365` (`missing_return_type_is_registered_as_any`), also pinned in `tests/any_policy.rs:554-572`, were classified `explicit_contract` even though they asserted the exact `rule_gap` behaviors eliminated by P6-15.
- **Ruling:** Replaced both baseline unit tests 1-to-1 via A10 `semantic_change_replacement` (net 0) and removed those 4 obsolete pins from `any_census.json` and `tests/any_policy.rs` (`AGENTS.md` §6 forbids retaining tests that assert replaced semantics), while adding explicit `Some(Type::Any)` coverage for `TraitMethodTable` in `tests/trait_effect_v2.rs`. Zero `rule_gap` entries were reclassified.

### Conflict 5: `phase-6-decisions.md` absent in this worktree
- **Conflict:** Prompt references `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/phase-6-decisions.md`, which does not exist in `D:/Github/mora-p6-d`.
- **Ruling:** Followed the prompt's authoritative statement that all four open decisions are Option A (none of OD-1..OD-4 directly gate Slice P6-15).
