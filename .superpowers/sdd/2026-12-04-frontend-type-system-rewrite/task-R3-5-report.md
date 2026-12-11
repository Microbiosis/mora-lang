# Task R3-5 Report — Complete Trait, Effect and Module Advanced Semantics

## Status

**DONE.** Trait coherence, deterministic method resolution, effect-row set semantics, residual rows, namespace-collision rejection, and cross-module effect signatures are implemented and verified. A10 and classification metadata now match the 2601-pass suite.

Base HEAD: `0d36f92992384cf9c0c3a294adeab920fe0cbcdb`.

No R4-1 or later task was implemented. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Scope and rule ownership

- `src/typeck/rules/traits.rs` owns trait-impl coherence identities, duplicate detection, and receiver-sensitive trait-method resolution.
- `src/typeck/rules/effects.rs` owns effect-row normalization, unordered union, open-tail preservation, residual computation, effective rows, forbidden-label checks, and effect/type namespace collisions.
- `src/typeck/hir_hm/**` delegates trait and effect decisions to those owners instead of embedding duplicate policy in inference, dispatch, prescan, or signature code.
- `src/typeck/modules/**` preserves exported impl identities and generic arguments, reports cross-module coherence/namespace conflicts, and sanitizes imported effect rows through the effect-rule owner.
- `tests/trait_effect_v2.rs` adds 8 Contract tests covering the complete R3-5 semantics matrix.

## Semantics completed

### Local and cross-module impl coherence

- Impl identity includes the trait name, trait generic arguments, target type, and target generic arguments.
- Local duplicate/conflicting impls are rejected before method-signature prescan; the later duplicate is skipped so it cannot overwrite the first declaration.
- Exported impl records retain module provenance. Repeated diamond projections with the same origin are deduplicated, while distinct declarations remain visible and are rejected deterministically.
- Inherent impls are not treated as trait-coherence pairs.

### Deterministic static, dynamic, and concrete method resolution

- Static trait contracts use the shared trait-object dispatcher and select the most-derived declaration first.
- Concrete receivers collect visible matching impl roots, sort and deduplicate them, then use the shared concrete trait dispatcher.
- Explicit impl methods take precedence over trait defaults; the shared neutral dispatcher supplies stable ordering and ambiguity handling.
- Generic `number` method rows remain fallbacks only. An exact `int` or `float` impl row is authoritative and is not merged with the generic fallback.

### Unordered effect labels, open tails, and residual rows

- Effect labels are normalized as unordered deduplicated sets; `io, async, io` is equivalent to `async, io`.
- A single open tail is preserved. Two unrelated open tails produce a fresh open row rather than silently equating the original variables.
- Closed annotations remain authoritative contracts; open annotations are refined by the inferred body row.
- Handlers remove absorbed labels and retain the unordered residual row, including any open tail.
- Pure/closed annotations reject performed labels outside their allowed set.

### Effect/type name-collision rejection

- Local struct, enum, type-alias, trait, and effect declarations share a mutually exclusive type/effect namespace.
- Imported visible names are checked against local declarations, and graph export merging rejects collisions between imported declaration kinds.
- Diagnostics identify the colliding name and, for graph conflicts, the originating modules.

### Cross-module function, trait, impl, and default effect signatures

- Exported function rows retain normalized labels and open tails.
- Trait method contracts, explicit impl method rows, and trait-default rows survive graph projection and import.
- Impl exports retain trait/target generic arguments needed for coherence and dispatch.
- Imported row sanitization delegates to `rules::effects::normalize`, preventing import-boundary drift.
- The cross-module contract test verifies function, trait, impl, default-method, static/dynamic dispatch, and binding conclusions together.

## Classification, census, and A10 accounting

- `tests/test_classification.json` registers `tests/trait_effect_v2.rs` as `Contract`.
- `src/typeck/lint/any_census.json` and `tests/any_policy.rs` received the required line-reference refresh. The census remains 364 occurrences across 51 files; the fixed baseline remains 354 occurrences across 46 files. R3-5 introduced no new `Any` occurrence.
- The A10 ledger now contains 500 entries: 462 additions, 34 removals, and 4 count-neutral semantic replacements.
- R3-5 adds exactly the 8 passed tests from `tests/trait_effect_v2.rs`.

```text
baseline_passed = 2173
removed         = 34   (20 eval_removed + 14 repl_removed)
added           = 462
new_passed      = 2173 - 34 + 462 = 2601
```

The A10 guard's exact addition list matches the ledger: 462/462 entries, with no missing or extra names.

## Verification

The retained pre-refresh log was independently aggregated and matched the brief:

```text
log: target/r3-5-all-targets.log
result blocks: 295
passed: 2601
failed: 0
ignored: 2
measured: 0
filtered: 0
```

Because the A10 guard is executable test code and required a metadata refresh, the serialized full suite was rerun rather than relying only on the retained log:

```text
cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-5-all-targets-final.log
exit code: 0
result blocks: 295
passed: 2601
failed: 0
ignored: 2
measured: 0
filtered: 0
```

Focused trait/effect matrix:

```text
cargo test --test trait_effect_v2 --test algebraic_effects --test type_soundness
log: target/r3-5-focused-final.log
exit code: 0
passed: 41   (8 trait_effect_v2 + 11 algebraic_effects + 22 type_soundness)
failed: 0
ignored: 0
```

Focused A10 and classification guards:

```text
cargo test --test frontend_rewrite_test_migration --test test_classification
log: target/r3-5-a10-classification-final.log
exit code: 0
passed: 11   (7 migration ledger + 4 classification)
failed: 0
ignored: 0
```

Final static gates:

```text
cargo fmt --all -- --check
PASS
log: target/r3-5-fmt-final.log

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-5-clippy-final.log

git diff --check
PASS
log: target/r3-5-diff-check-final.log
```

## Concerns

None. The earlier `target/r3-5-focused.log` is a superseded pre-fix failure log; the final focused and full-suite logs above are the acceptance evidence.
