# Task R2-4 Report — Checked Numeric Cast Results and L3001

## Status

DONE. R2-4 and Fix Rounds 1–2 are implemented and the complete serialized all-target suite is green. Fix Round 1 retains an authentic pre-implementation red log at `target/r2-4-fix-round-1-red.log`; Fix Round 2 retains `target/r2-4-fix-round-2-red.log` with 19 passes and 4 expected failures before implementation.

Original resume base HEAD: `e08f8854bb512300cbca90fb19a773b58cb7adc5`

Fix Round 1 base HEAD: `7680db4642f5fb58d0aa06e2de9898a0ad9464a0`

## Scope

Implemented R2-4 only. No R2-5 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

The inherited 33-file partial diff and untracked numeric cast files were preserved. Resume work completed the missing guard/A10 integration and corrected two architecture-guard issues exposed by the full suite:

- Runtime conversion adaptation moved to `Value` so `src/runtime/builtins/numeric.rs` stays within the runtime/value non-growth budget while `common::numeric_cast` remains the single semantic owner.
- Numeric plan resolution/validation now returns a compact `CastPlanError` instead of `Result<_, String>`, and crate-internal helpers use `pub(crate)` so the zero-`Result<String>` and public-API census guards remain green.

## Implementation

### Structured cast model

- `src/common/numeric_cast.rs`
  - Adds `CastError::{NotRepresentable, Overflow, NonFinite}`.
  - Adds `CastPlan::{As, ToInt, ToFloat, ToDType}` with explicit source/target dtypes and checked/total classification.
  - Owns the scalar matrix, exact representability checks, truncation toward zero, RNE quantization, constant folding, and plan validation.
  - Adds internal `CastPlanError` for fail-closed plan resolution and consistency failures.
- `src/common/results.rs`
  - Adds `CastKind::As` and an optional `CastPlan` on `CastConclusion`.
  - Keeps method-name recognition candidate-only; dispatch evidence remains mandatory.
- `src/common/types/type_def.rs`, `src/typeck/model/*`, `src/hir/type_syntax.rs`
  - Add first-class `Type::CastError` and register the payload-free `CastError` enum layout.
- `src/hir/*`
  - Adds `HirExprKind::NumericCast` and updates clone/walk/lowering coverage.
  - Numeric `as` is preserved as an explicit HIR node instead of being ignored.
- `src/typeck/rules/numeric.rs`
  - Resolves method and `as` plans, folds numeric constants, and emits L3001.
- `src/typeck/hir_hm/*`, `src/typeck/elaborate.rs`
  - Record checked cast conclusions and plans, refine static `to_dtype` targets, fold valid constants to `Ok`, reject invalid constants, and publish non-blocking diagnostics.
- `src/mir/control/lower/{expr,state}.rs`
  - Consume only structured cast conclusions/plans.
  - Missing plans, wrong variants, source/target drift, and result-type drift fail closed with structured internal errors.
  - Checked casts lower to the runtime checked-cast primitive; total casts lower to exact conversion; constants retain their Result type.
- `src/value.rs`, `src/runtime/builtins/numeric.rs`
  - `Value` adapts exact numeric payloads to runtime scalar/Result values.
  - Checked `as` returns `result::Ok(T)` or `result::Err(CastError)`.
  - `to_int`/`to_float` keep pure `T` and map failures to runtime `MoraError`.
  - `to_dtype`/`to` perform explicit RNE quantization and reject overflow/NaN/Inf.
- `src/pipeline.rs`, `src/hir/typed.rs`
  - Publish L3001 warnings through elaboration, eval, and LSP paths.
  - Typed HIR rejects error diagnostics while retaining warnings.

## Scalar matrix

| Source → target | Static type | Runtime semantics |
|---|---|---|
| Same scalar → itself | `T` | Identity total mapping. |
| `f16`/`bf16`/`fp8`/`f32` → `float` | `float` | Exact widening to f64. |
| `i8`/`i16`/`i32`/`u8`/`u16`/`u32` → `float` | `float` | Exact widening to f64. |
| `i64`/`u64` → `float` | `Result<float, CastError>` | Exact f64 representability check. |
| Any non-identity numeric → integer | `Result<TargetInt, CastError>` | Finite check, truncate toward zero, target-range check. |
| Any non-identity numeric → `f16`/`bf16`/`fp8`/`f32` | `Result<TargetFloat, CastError>` | Exact representability check; no quantization. |
| Low-width integers → `i64` | `i64` except `u64 → i64` | `u64 → i64` is checked; other integer widenings are total. |
| Low-width integers → other integer widths | `Result<TargetInt, CastError>` | Range check without truncation, wrapping, or saturation. |

Constants use the same plan and exact primitive as runtime evaluation. Valid checked constants fold to `Ok(value)` while keeping `Result<T, CastError>`; invalid constants fail during elaboration.

`to_dtype`/`to` are explicit lossy RNE quantization and return pure `T`. `to_int`/`to_float` are pure `T` plus runtime `MoraError`.

## L3001 reachability rule

L3001 is a non-blocking warning emitted when `to_int` or `to_float` consumes a value not proven compile-time trusted.

Trusted origins include numeric literals, variables bound from trusted expressions, unary/binary expressions over trusted operands, checked casts over trusted input, and pure conversions over trusted receivers. Function parameters, loop variables, open call results, indexing/field projections, and other runtime-dependent origins are untrusted. The analysis walks real HIR, respects lexical shadowing and branch-local environments, and publishes warnings through normal elaboration/LSP diagnostic channels.

## New Contract tests

`tests/numeric_cast_result.rs` is classified as Contract and contains eight tests:

1. `checked_cast_has_result_type_and_constants_fail_statically`
2. `scalar_matrix_distinguishes_total_and_checked_conversions`
3. `float_to_int_truncates_and_reports_all_cast_errors`
4. `constant_folding_to_ok_preserves_result_type`
5. `to_dtype_and_to_use_round_to_nearest_even`
6. `to_int_and_to_float_keep_pure_types_runtime_errors_and_l3001`
7. `missing_cast_conclusion_fails_closed_in_lowering`
8. `vm_aot_and_optimizer_preserve_cast_parity`

The tests use real parse/HIR/typeck/lowering/runtime boundaries and include optimizer-level, MORABC02 AOT, and native-JIT-enabled/disabled parity checks.

## TDD and guard evidence

The inherited partial diff already contained `tests/numeric_cast_result.rs` before resume implementation. The first resumed focused run passed 32 tests, so no authentic historical red log was available to retain. No red evidence was fabricated.

Guard-driven failures observed during resume were fixed and rerun:

- `target/r2-4-guards.log` records the initial runtime/value growth and A10 expected-list failures.
- An intermediate all-target run exposed the zero-`Result<String>` and public-function census guards; both were corrected by structured `CastPlanError` and crate-internal visibility.
- `target/r2-4-post-guard-fix.log` records the repaired guard and focused suites: 54 passed, 0 failed, 0 ignored.
- `target/r2-4-relevant-tests.log` records 236 passed, 0 failed, 1 ignored across 19 relevant targets.

## A10 accounting

All eighteen R2-4 passed tests are registered as `added`; `tests/numeric_cast_result.rs` is classified as Contract. Fix Round 1 adds ten regression tests and strengthens the existing parity test.

```text
baseline_passed = 2173
removed = 0
added = 303
new_passed = 2173 - 0 + 303 = 2476
```

`tests/frontend_rewrite_test_migration.rs` expects 303 ledger entries and 2476 passed tests. The A10 ledger and classification guards pass.

## Verification

```text
cargo test --test numeric_cast_result --test int_overflow_semantics --test numeric_tower --test opt_soundness --no-fail-fast
32 passed; 0 failed; 0 ignored

cargo test --test numeric_cast_result --test int_overflow_semantics --test numeric_tower --test opt_soundness --test numeric_width_suffix --test numeric_tower_div_mod --test numeric_positional_args --test equality_container_numeric_tower --test match_numeric_patterns --test stage3b_tensor_and_static_checks --test strong_typing --test lowering_typed_results --test typeck_results_contract --test hir_lowering_regression --test conformance_matrix --test defect_probe_gates --test core_architecture_guard --test frontend_rewrite_test_migration --test builtin_gaps --no-fail-fast
236 passed; 0 failed; 1 ignored

cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-4-all-targets.log
exit: 0
summaries: 288
passed: 2466
failed: 0
ignored: 2
expected_passed: 2466
A10: confirmed

git diff --check
PASS
```

## Concerns

- None for Fix Round 1. The earlier missing-red-log concern is resolved by `target/r2-4-fix-round-1-red.log`, which records 18 focused tests with 7 passes and 11 expected failures before implementation.

## Fix Round 1 — Numeric Cast Review Findings

### Scope

Implemented only the six R2-4 review fixes and strengthened parity evidence. No R2-5 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

### Root fixes

1. **Full `u64` constants**: `ConstantValue::TypedInt` now carries `i128`, folding preserves the complete unsigned payload, and lowering emits `ScalarValue::U64` without saturating through `i64`.
2. **Authoritative conversion dispatch**: removed the name-based scalar `to`/`to_dtype` shortcut. Inherent/trait resolution now precedes built-ins, named arguments are validated against the resolved signature, and runtime concrete impl dispatch precedes numeric built-ins.
3. **Total float widening**: unchecked `as` uses a dedicated total runtime primitive, preserving NaN and infinity for low-precision float → `float` in both constant and runtime paths.
4. **Unified RNE overflow**: integer and float sources share the same post-quantization domain check. Table-driven f16/fp8 tests cover max-finite, round-down, midpoint, and overflow boundaries; E4M3FN ties at 464 to the even max-finite value and overflows only above it.
5. **L3001 trust**: method results are untrusted unless an explicit trusted conversion rule applies. Match pattern bindings are installed before guards/bodies, unpack bindings shadow outer names in their lexical body, and outer trust is restored in else branches.
6. **Fail-closed lowering**: cast conclusions must match the expression form and method resolution/member evidence. User-defined methods, ordinary calls, fields, and non-cast expressions cannot carry numeric cast plans; builtin signature evidence and plan kind are cross-checked before rewriting.

### Parity evidence

Scalar casts remain VM-only: `runtime/native_jit.rs` compiles tensor `FusedElementwise`/GEMM kernels, while `runtime/vm/mod.rs` documents a single `ControlProgram` VM execution kernel. The strengthened `vm_aot_and_optimizer_preserve_cast_parity` test therefore verifies optimizer levels None/Basic/Aggressive plus MORABC02 AOT, includes full-width `u64` and non-finite total widening, and confirms the native-JIT kill switch does not introduce a hidden scalar tier.

### TDD and focused evidence

```text
target/r2-4-fix-round-1-red.log
18 tests; 7 passed; 11 failed; 0 ignored
All 11 failures corresponded to the review findings or strengthened parity probe.

target/r2-4-fix-round-1-focused.log
18 passed; 0 failed; 0 ignored

target/r2-4-fix-round-1-relevant.log
17 targets; 225 passed; 0 failed; 0 ignored

target/r2-4-fix-round-1-guards.log
5 targets; 37 passed; 0 failed; 0 ignored
```

### Final verification

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-4-fix-round-1-all-targets.log
exit: 0
summaries: 288
passed: 2476
failed: 0
ignored: 2
expected_passed: 2476
A10: confirmed

git diff --check
PASS
```

## Fix Round 2 — Scalar Trait Dispatch and Named Conversion Arguments

### Scope

Implemented only the three R2-4 Fix Round 2 review findings and their regressions. No R2-5 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

Base HEAD: `c965bb447482a4e94717ae7df1d976342682b4a6`

### Root fixes

1. **Authoritative scalar trait-default resolution**: trait declaration methods now match implementors through the same receiver target-key projection used by inherent and trait-impl dispatch. `Convert for int` defaults therefore resolve before builtin candidates, record `MethodOwner::Trait` plus trait evidence, and do not fabricate numeric cast conclusions. Explicit impl methods still precede defaults, and builtin conversions remain the fallback when no user trait default applies.
2. **Builtin scalar keyword validation**: `to_dtype`/`to` validate keyword names against the builtin signature before values are flattened into positional dispatch slots. The exact user-visible parameter is `target`; unknown names, duplicate keywords, positional/keyword collisions, and keywords on zero-argument `to_int`/`to_float` are static errors. Lowering normalizes the already-validated `target` keyword to the runtime positional slot, including non-literal targets.
3. **Fail-closed trait-default cast plans**: because scalar defaults are now trait-owned rather than `MethodOwner::External`, the existing lowering guard rejects any numeric cast conclusion attached to them with a structured internal error before dispatch can be rewritten.

### New Contract regressions

`tests/numeric_cast_result.rs` remains classified as Contract and adds five tests:

1. `scalar_trait_default_to_dtype_controls_type_and_runtime`
2. `scalar_trait_default_to_int_controls_type_and_runtime`
3. `builtin_scalar_conversion_named_arguments_are_validated`
4. `spurious_cast_plan_on_scalar_trait_default_fails_closed`
5. `builtin_scalar_conversions_remain_available_without_user_traits`

The trait-default tests assert both the checked result type and runtime value, and the `to_dtype` case directly asserts `MethodOwner::Trait`, trait evidence, and the absence of a cast conclusion.

### TDD and focused evidence

```text
target/r2-4-fix-round-2-red.log
23 tests; 19 passed; 4 failed; 0 ignored
Failures: scalar trait-default to_dtype type, builtin keyword validation,
scalar trait-default to_int type, and spurious trait-default cast-plan lowering.
The no-trait builtin control passed before implementation.

target/r2-4-fix-round-2-focused.log
23 passed; 0 failed; 0 ignored

target/r2-4-fix-round-2-relevant.log
8 targets; 149 passed; 0 failed; 0 ignored
```

### A10 accounting

All five new passed tests are registered as `added` regression tests. The ledger now contains 308 entries and the expected passed count is 2481.

```text
baseline_passed = 2173
removed = 0
added = 308
new_passed = 2173 - 0 + 308 = 2481
```

`tests/frontend_rewrite_test_migration.rs` expects 308 ledger entries and 2481 passed tests. The A10 ledger and classification guards pass.

### Final verification

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-4-fix-round-2-all-targets.log
exit: 0
summaries: 288
passed: 2481
failed: 0
ignored: 2
expected_passed: 2481
A10: confirmed

git diff --check
PASS
```

### Concerns

- None for Fix Round 2.
