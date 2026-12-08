# Task R2-7 Report — Dynamic Type Boundary Audit and Any Density Lint

## Status

DONE_WITH_CONCERNS. R2-7 is implemented, A10/classification metadata is exact, and the serialized all-target suite is green. No R2-8 or later task was started. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

The concerns are audited debt rather than gate failures: 147 occurrences remain classified as `rule_gap`, and the default density policy intentionally emits `L3002` for `src/typeck/methods/registry/tables.rs` until its reviewed limit is raised or its rule gaps are removed.

## Scope

Implemented the R2-7 dynamic-type policy and its boundary enforcement:

- `src/typeck/lint/any_density.rs` (new): deterministic source census, reviewed ledger, fail-closed drift audit, density configuration, and `L3002`.
- `src/typeck/lint/any_census.json` (new): immutable baseline metadata plus reviewed occurrence groups.
- `src/typeck/lint/mod.rs` (new): static-policy lint module registration.
- `src/typeck/mod.rs`: exposes the lint module.
- `src/typeck/elaborate.rs`: rejects recovery types in public signatures for both normal elaboration and LSP analysis.
- `src/hir/typed.rs`: filters `Unknown`/`Error` from typed HIR and LSP snapshot projections; adds a unit regression.
- `std/os.mora`, `std/net/tls.mora`, `std/trace.mora`: precise public return types replace inferred recovery/excessively dynamic signatures.
- `tests/any_policy.rs` (new): 11 Contract tests covering census, drift, configuration, public signatures, LSP snapshots, and density diagnostics.
- `tests/frontend_rewrite_test_migration.{json,rs}`: A10 updated from 358 to 370 additions and from 2531 to 2543 expected passes.
- `tests/test_classification.json`: registers `tests/any_policy.rs` as Contract.
- `tests/pub_fn_zero_ref_census.rs`: documents the measured 772-public-function census and raises the structural bound from 750 to 775.

## Census and ledger design

`AnyCensus::run` scans Rust source text under `<root>/src` for literal `Type::Any` occurrences. Files, occurrences, and diagnostics are sorted deterministically, and paths are normalized to repository-relative forward-slash form.

The reviewed ledger groups occurrences by `(path, line, trimmed source line)`. Each group records:

- exact occurrence count;
- `explicit_contract` or `rule_gap` classification;
- a non-empty review reason;
- whether the group belongs to the reviewed baseline.

The audit fails closed in both directions:

1. A scanned occurrence without an exact reviewed group is rejected as unclassified drift.
2. A reviewed group whose count no longer matches the source is rejected as stale.

This prevents silent acceptance of new implicit `Type::Any` insertion while still permitting explicit reviewed dynamic contracts. Ledger and density JSON inputs validate schema version, normalized repository-relative paths, positive counts, and baseline/file-count consistency.

## Baseline reconciliation

The immutable clean baseline is commit `31f481402081e9bfb46c610f456c04255259ebce`:

```text
baseline occurrences = 301
baseline files       = 46
```

The current repository census is:

```text
current occurrences = 319
current files       = 52
reviewed groups     = 293
net occurrences     = +18
net files           = +6
```

Reconciliation:

```text
301 baseline occurrences
-  2 original baseline groups no longer present as reviewed baseline groups
+ 20 newly reviewed occurrences
= 319 current occurrences
```

One original group was replaced in `src/typeck/hir_hm/method_dispatch.rs` without changing that file's total, and one was removed from `src/typeck/hir_hm/signature.rs` (7 → 6). Six files newly contain `Type::Any`, producing the 46 → 52 file growth. The ledger retains 299 baseline-marked occurrences and adds 20 reviewed occurrences.

## Classification counts and implicit-Any drift guard

Current occurrence-weighted classification totals are:

```text
explicit_contract = 172
rule_gap          = 147
total             = 319
```

`explicit_contract` covers intentional dynamic interoperability, reflection, fail-closed boundary checks, and tests pinning explicit dynamic behavior. `rule_gap` covers fallbacks, erased container/value types, and other precision gaps that remain open.

The drift guard is tested with real temporary source trees:

- a new unclassified `Type::Any` fails with its repository-relative path and line;
- a new implicit insertion fails as unclassified;
- an exact explicit-contract ledger entry remains allowed;
- a stale reviewed group fails even when its source still contains `Type::Any`;
- invalid baseline totals and escaping/non-normal paths are rejected.

## Public signature and LSP recovery rejection

`validate_public_signatures` runs after both `elaborate` and `analyze_for_lsp`. It rejects `Unknown` and `Error` in exported function parameters, return types, exported bindings, and missing inferred return conclusions. `has_recovery_type` recursively checks containers, tuples, unions, arrows, generic arguments, trait objects, and tensor dtypes, so nested recovery sentinels cannot hide inside an otherwise concrete public contract.

Explicit `Type::Any` remains a permitted public dynamic contract; the policy rejects recovery sentinels, not intentional dynamism.

`src/hir/typed.rs` applies the same recursive recovery predicate through `is_user_presentable`. Typed HIR and `AnalysisSnapshot` now omit recovery-typed expressions and bindings instead of exposing `Unknown`/`Error` to LSP clients. The new unit test `hir::typed::tests::lsp_projection_filters_recovery_from_entries_and_bindings` pins binding filtering.

## Std signature migration

The new public-signature gate exposed inferred recovery or overly dynamic std returns. Affected signatures were migrated directly, without exemptions:

- `std/os.mora`: `env` now returns `string | nil`.
- `std/net/tls.mora`: server/client config dictionaries now use precise value unions for strings, string lists, and booleans.
- `std/trace.mora`: `trace_http_middleware` now returns `closure`.

The complete all-target suite confirms the migrated std modules and their consumers remain green.

## Density configuration and L3002

`AnyDensityConfig` has deterministic defaults:

```text
default_max = 32
module_limits = {}
```

Only non-comment `rule_gap` occurrences contribute to density. A module at or below its limit produces no diagnostic. Above the limit, the policy emits one stable warning:

```text
L3002: module '<path>' has <count> dynamic-type occurrences, exceeding density limit <limit>
```

Custom JSON configuration can set `default_max` and per-module overrides. Paths must be normalized and repository-relative. With defaults, `src/typeck/methods/registry/tables.rs` has 34 counted rule gaps and emits one `L3002`; raising its module limit to 34 clears the diagnostic, as verified by the Contract tests.

## Tests and classification

`tests/any_policy.rs` contains 11 Contract tests:

1. `any_census_is_complete_and_density_lint_is_configurable`
2. `baseline_count_and_file_count_are_recorded_correctly`
3. `every_occurrence_is_classified_and_unclassified_drift_fails`
4. `new_implicit_any_insertion_fails_the_audit`
5. `explicit_contract_entries_remain_allowed`
6. `stale_reviewed_ledger_group_fails_the_audit`
7. `ledger_and_density_configuration_reject_invalid_baselines_and_paths`
8. `unknown_error_public_signatures_are_rejected`
9. `explicit_any_public_signatures_remain_allowed`
10. `lsp_snapshots_do_not_expose_unknown_error`
11. `default_and_custom_density_limits_emit_l3002_deterministically`

The additional unit test in `src/hir/typed.rs` is covered by that file's existing Contract classification. `tests/test_classification.json` registers the new integration target as Contract.

## TDD and focused evidence

`target/r2-7-red.log` retains the authentic pre-implementation focused run:

```text
any_policy: 3 passed; 5 failed; 0 ignored
```

The failures were the intended missing behavior: incomplete classification, missing density policy behavior, missing public-signature recovery rejection, and LSP snapshots exposing recovery types.

`target/r2-7-focused.log` records the required focused matrix across `any_policy`, strong typing, typeck results, bidirectional inference, typed HIR, and LSP targets:

```text
10 summaries; 364 passed; 0 failed; 0 ignored
```

`target/r2-7-post-format-focused.log` records the post-format A10/classification/focused check:

```text
3 summaries; 21 passed; 0 failed; 0 ignored
```

Fresh report-and-commit verification reran only the relevant focused targets:

```text
cargo test --test frontend_rewrite_test_migration --test any_policy
11 + 7 passed; 0 failed; 0 ignored

cargo test --test test_classification
4 passed; 0 failed; 0 ignored
```

## Guard evidence

The full-suite log confirms both structural guards affected by R2-7:

```text
tests/inventory_100_percent_closure.rs
5 passed; 0 failed; 0 ignored
inventory_100_guard_zero_result_string_and_no_legacy_duplicates: ok

tests/pub_fn_zero_ref_census.rs
4 passed; 0 failed; 0 ignored
d386_pub_fn_census_scale_is_stable: ok
```

`AnyLintError` replaces `Result<_, String>` in the new lint module. The public-function census measures 772 names; the bound is 775 with the 25-name R2-7 increase documented in the guard.

## A10 accounting

All 370 ledger entries are `added`; there are 0 removals. Every entry has a unique test name, non-empty reason, non-empty related item, and valid `added_kind`.

```text
baseline_passed = 2173
removed         = 0
added           = 370
new_passed      = 2173 - 0 + 370 = 2543
```

Added-kind totals are:

```text
new_coverage   = 116
migration_test = 11
regression_test = 243
```

R2-7 contributes 12 new passed tests: 11 in `tests/any_policy.rs` and one unit test in `src/hir/typed.rs`. The prior totals were 358 additions and 2531 expected passes.

## Final verification

The complete serialized suite was already green and was not rerun because no executable code changed during report-and-commit finalization.

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

git diff --check
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r2-7-all-targets.log
summaries: 292
passed: 2543
failed: 0
ignored: 2
measured: 0
filtered: 0
FAILED markers: 0
final target: examples/lsp_smoke.rs
A10 expected_passed: 2543
```

## Concerns

- 147 reviewed `rule_gap` occurrences remain. They are explicitly tracked debt, not unclassified drift.
- The default density policy emits one intentional `L3002` for `src/typeck/methods/registry/tables.rs` (34 counted rule gaps versus the default limit of 32). This is a policy signal, not a failing gate.
- No normative-document conflict or blocking implementation concern was found.
