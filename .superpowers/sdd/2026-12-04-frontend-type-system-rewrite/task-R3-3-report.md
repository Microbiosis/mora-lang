# Task R3-3 Report — Compile-Time Hygienic Macros

## Status

DONE_WITH_CONCERNS. Compile-time hygienic macro expansion is implemented over owned HIR, integrated before production typechecking/lowering, covered by Contract tests, and verified by the required serialized full suite. Runtime macro symbols and the language-level `macroexpand` builtin are removed.

Base HEAD: `8a0adcb7e89cc82582b0c39e4cdf6969cb38eec5`.

No R3-4 or later task was implemented. No push, merge, branch, tag, rebase, or main-checkout mutation was performed.

## Scope

R3-3 changes:

- `src/typeck/macros/{template,expand,hygiene}.rs` (new): owned-HIR template collection, deterministic expansion, hygiene, diagnostics, and limits.
- `src/typeck/macros/mod.rs` (new): public `expand_macros` and `MAX_RECURSION_DEPTH`.
- `src/typeck/mod.rs`: public macro module wiring.
- `src/hir/clone.rs`: expansion-aware reidentification and argument splicing modes.
- `src/hir/scope.rs`: scope-parent helper.
- `src/hir/span.rs`: expansion-frame iteration and fill-only frame propagation.
- `src/typeck/elaborate.rs`: expansion before all production elaboration entry points.
- `src/pipeline.rs`: expansion before eval-source inference/lowering.
- Runtime/MIR/value/typeck registry files: remove `Value::Macro`, `FunctionKind::Macro`, `GlobalKind::Macro`, `RegisterMacro`, `BuiltinFnId::Macroexpand`, `CallAction::MacroExpand`, VM dispatch, codec tags, and the `macroexpand` signature.
- `tests/macro_hygiene.rs` (new): 9 Contract tests.
- Existing macro/builtin/e2e tests and fixtures: migrate runtime-macro expectations to direct compile-time macro calls or fixed-depth macro composition.
- `tests/core_architecture_guard.rs`: require real compile-time expansion evidence and forbid runtime macro symbols.
- `tests/frontend_rewrite_test_migration.{json,rs}`, `tests/test_classification.json`: A10 and Contract classification for all new tests.
- `src/typeck/lint/any_census.json`, `tests/any_policy.rs`: reviewed census refresh after removing the `macroexpand` dynamic signature.
- `CHANGELOG.md`, `docs/core-kernel-contract.md`, `docs/decisions/macro-expansion-phase.md`, `docs/mora-spec.md`: record the semantic cutover and supersede the old runtime-macro ADR.
- This report.

## Template and expansion design

`collect_templates` walks top-level HIR statements, removes `MacroDef` (including `Export`-wrapped macro definitions) from executable HIR, and retains their owned bodies in a deterministic `BTreeMap`. Forward references therefore work without source-string parsing. Duplicate definitions, duplicate parameters, nested definitions, and excessive template depth fail during collection.

`expand_macros` uses an explicit mutable traversal stack over expressions and statements. A call is a macro call only when its direct named callee exists in the template table. Caller arguments expand in the caller context first; positional and named arguments are then aligned against the template parameter list. The template body is cloned with fresh node identity, a fresh expansion scope, and a fresh expansion frame. Parameter placeholders are replaced with freshly cloned caller expressions, including evaluated callees when a parameter is used as the callee. Macro calls become ordinary HIR blocks, so no runtime macro fallback exists.

Non-macro programs retain their original node IDs and spans. Macro-generated nodes receive fresh IDs from the supplied `NodeIdGen`; the allocator is process-global monotonic, so independent generators cannot collide.

## Hygiene, scopes, and spans

The hygiene pass gives every template-local binder a source-unspellable `$mora_macro_*` name and rewrites only references resolved to that binder. Macro parameters use internal `$mora_param_*` placeholders until substitution. Call-site arguments are spliced after hygiene and therefore retain caller identity. Free template identifiers are gensymed rather than accidentally resolved against caller bindings.

Every template instance receives a fresh `MacroScopeSet` whose parent is the call-site scope. Nested expansions create child scopes and child expansion frames. `CloneCtx::new_splice` preserves an argument's existing lexical scope and only fills an expansion frame when the argument does not already carry a more precise nested frame.

`ExpansionTable` stores `ExpansionFrame { call_site, def_site, macro_name, parent }`. Both positions are source-aware `SourceSpan`s. `backtrace` returns outer-to-inner frames, allowing diagnostics and provenance consumers to recover both the template definition and the concrete call chain.

## Diagnostics and limits

| Code | Condition |
|---|---|
| `E3200` | Duplicate macro definition |
| `E3201` | Macro arity, duplicate argument, unknown argument, or missing argument |
| `E3202` | Recursive expansion depth limit |
| `E3203` | Duplicate parameter, nested definition, or excessive template depth |
| `E3204` | Total expansion budget |

Limits are deterministic:

- `MAX_RECURSION_DEPTH = 64`;
- `MAX_TOTAL_EXPANSIONS = 4096`;
- `MAX_TEMPLATE_DEPTH = 512`.

Limit diagnostics include primary call-site labels, secondary definition-site labels, and notes. Direct `expand_macros` callers receive structured `Diagnostic` values.

## Pipeline integration and runtime-symbol removal

Expansion runs at the start of:

- `typeck::elaborate::elaborate`;
- `elaborate_imported`;
- `elaborate_with_graph` / `elaborate_imported_with_graph`;
- `pipeline::compile_eval_source` before inference and lowering.

MIR lowering now fails closed if an unexpanded `MacroDef` reaches it. Runtime macro values, function/global kinds, registration instructions, builtin IDs, call actions, VM handlers, and codec tags are removed. Removed codec tag numbers are left as rejected gaps rather than renumbering unrelated v7 payloads.

The architecture guard now checks for the real `expand_macros` implementation, requires the compile-time Contract tests and fixtures, and rejects runtime macro symbol probes in `src/`.

## TDD evidence

`tests/macro_hygiene.rs` was written before the implementation. The initial RED log is retained at `target/r3-3-red.log`:

```text
running 9 tests
2 passed; 7 failed; 0 ignored
```

The seven failures covered missing expansion frames, substitution/fresh IDs, nested scopes, dual-span backtrace, recursion diagnostics, compile-time arity errors, and runtime-symbol absence. The final focused run is:

```text
cargo test --test macro_hygiene --test core_architecture_guard
8 core_architecture_guard + 9 macro_hygiene passed
0 failed; 0 ignored
```

## Migration of existing runtime-macro tests

The following existing expectations were semantically incompatible with the Accepted R3-3 single-track design and were migrated rather than retained as compatibility tests:

- `builtin_silent_defaults.rs`: direct macro calls now prove correct arity and compile-time arity rejection.
- `e2e_builtins_v087.rs`: direct macro calls cover zero/multiple parameters and nesting; removed `macroexpand` calls prove the builtin no longer resolves.
- `builtin_census_gapfill.rs`: macro arity is checked at expansion time; the unconstrained-builtin test retains only `swap`.
- `macro_body_typeck.rs`: invalid and valid macro bodies are exercised through invoked macros, so typechecking sees expanded HIR.
- `macro_advanced.mora` and `executor_switch.rs`: runtime-recursive factorial macros are replaced by fixed-depth macro composition; recursive expansion is covered by the structured `E3202` test.

## A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 415
new_passed      = 2173 - 0 + 415 = 2588
```

The 415 additions are the previous 406 post-baseline tests plus these 9 R3-3 Contract tests:

- `macro_expansion_is_hygienic_and_preserves_call_site_backtrace`
- `parameter_substitution_and_fresh_node_id_allocation_are_deterministic`
- `caller_and_macro_binders_are_hygienic_in_both_directions`
- `nested_macro_expansion_propagates_scope_and_parent_frames`
- `definition_site_and_call_site_spans_form_a_nested_backtrace`
- `recursion_limit_failure_has_structured_diagnostics`
- `unknown_macro_arity_and_type_errors_fail_at_compile_time`
- `runtime_macro_symbols_remain_absent_from_compiled_programs`
- `non_macro_program_identity_and_diagnostics_are_preserved`

`tests/macro_hygiene.rs` is classified as `Contract`.

## Final verification

```text
cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-3-all-targets.log
exit code: 0
result groups: 296
passed: 2588
failed: 0
ignored: 2
measured: 0
filtered: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-3-all-targets.log`.

## Concerns

- **Diagnostic projection:** `expand_macros` returns structured `Diagnostic` values, but `expand_macros_for_typeck` projects them into the existing `TypeError` channel as code/byte-range/message text. Labels, notes, and source identities remain available to direct macro API callers but are flattened at the production typecheck boundary.
- **Cross-module macro templates:** expansion is currently per `HirProgram`. Exported macro metadata remains visible to ModuleGraph, but invoking an imported macro from another module is not yet wired to import the template body into the caller's expansion table. Local and same-module nested macros are fully covered.
- **Free identifier policy:** template-local binders and parameters are hygienic, and free identifiers cannot capture caller bindings. The current implementation treats unresolved free identifiers as hygienically unbound unless they name known global callables; it does not model a definition-site lexical closure over arbitrary outer local variables.
