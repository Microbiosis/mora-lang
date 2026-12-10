# Task R3-3 Report — Compile-Time Hygienic Macros

## Status

DONE. Compile-time hygienic macro expansion is implemented over owned HIR, integrated before production typechecking/lowering, covered by Contract tests, and verified by the required serialized full suite. Fix Round 1 closes imported-template, bidirectional-hygiene, structured-diagnostic, spawn-target, and total-budget findings. Runtime macro symbols and the language-level `macroexpand` builtin are removed.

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

## Original concerns (resolved by Fix Round 1)

- **Diagnostic projection — resolved:** structured `Diagnostic` values now remain attached to `TypeError` and `MoraError::TypeckDiagnostics`; CLI formatting and LSP publication retain labels, notes, `SourceId`, and expansion backtraces.
- **Cross-module macro templates — resolved:** `ModuleGraph` owns exported template clones and publishes direct/transitive visible templates to graph-aware elaboration before typechecking and lowering.
- **Free identifier policy — resolved:** templates capture the sequential definition-site top-level environment, caller-local binders are deconflicted in both directions, and identifiers absent from that environment remain hygienically unbound.

## Fix Round 1

Base HEAD: `8d86badcb95a700cf5acdd0fcb88b7fa2926066d`.

### Root-cause fixes

- **Imported macros:** `ModuleGraph` now clones exported macro bodies into graph-owned `MacroTemplate` storage, publishes deterministic direct/transitive visible template maps, and augments them with the definition module's imported binding environment. Graph-aware elaboration merges those templates with local templates before inference and lowering, so imported calls never become runtime-undefined calls.
- **Bidirectional hygiene and definition-site closure:** template collection records the sequential top-level environment visible at each macro definition. Template hygiene resolves free identifiers against that environment, preserves known macro/builtin callees, and gensyms genuinely unbound identifiers. A caller deconfliction pass alpha-renames shadowing caller binders while preserving their references, preventing both caller-to-macro and macro-to-caller capture.
- **Structured diagnostics:** `TypeError` carries an optional full `Diagnostic`; `MoraError::TypeckDiagnostics` preserves structured payloads through the unified pipeline error. Imported-module prefixes update both text and structured messages. CLI formatting renders primary/secondary labels, notes, source identities, and suggestions. LSP expands macros during cached tree construction and publishes structured diagnostics with exact source ranges and expansion backtraces.
- **Spawn targets:** a direct macro invocation used as a `spawn` target is normalized to an expression target and passes through the ordinary macro expansion traversal before typechecking/lowering.
- **Total budget:** deterministic `E3204` exhaustion now includes an explicit budget note and fails closed; the regression performs 4,097 expansions against the 4,096 limit.

### Failing-first evidence

`tests/macro_hygiene.rs` gained seven regressions before production changes. The retained red run at `target/r3-3-fix-round-1-red.log` reports:

```text
running 16 tests
9 passed; 7 failed; 0 ignored
```

The failures reproduced imported runtime-undefined calls, both hygiene counterexamples, flattened production diagnostics, unexpanded spawn targets, and the missing structured budget note.

### A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 422
new_passed      = 2173 - 0 + 422 = 2595
```

The seven Fix Round 1 additions are:

- `imported_macros_expand_across_transitive_module_graph`
- `macro_free_identifiers_use_the_definition_site_top_level_closure`
- `macro_builtin_callees_do_not_capture_caller_local_bindings`
- `imported_macro_free_identifiers_keep_their_definition_module_binding`
- `macro_diagnostics_keep_structure_and_traceability_in_production_boundaries`
- `spawn_target_macro_calls_expand_before_typechecking_and_lowering`
- `total_expansion_budget_fails_closed_with_structured_diagnostics`

`tests/macro_hygiene.rs` remains classified as `Contract`; its classification note now names imported templates, definition-site hygiene, structured diagnostics, spawn targets, and budgets.

### Focused verification

```text
cargo test --test macro_hygiene --test module_graph --test library_module_rules \
  --test core_architecture_guard --test lsp_syntax_diagnostics \
  --test lsp_diagnostic_positions_e2e
70 passed; 0 failed; 0 ignored
log: target/r3-3-fix-round-1-related.log

cargo test --test frontend_rewrite_test_migration --test test_classification
11 passed; 0 failed; 0 ignored
log: target/r3-3-fix-round-1-a10.log
```

The first full run exposed one obsolete caller-capture assertion in `macro_body_typeck.rs` and a public-API census overrun caused by five new internal helpers. The assertion was migrated to the definition-site closure contract, the helpers were narrowed to `pub(crate)`, and the census bound was left unchanged.

### Final verification

```text
cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-3-fix-round-1-clippy.log

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-3-fix-round-1-all-targets.log
exit code: 0
result groups: 296
passed: 2595
failed: 0
ignored: 2
measured: 0
filtered: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-3-fix-round-1-all-targets.log`.

No normative conflict was found between the Accepted ADR, the fix brief, and the existing contracts. No R3-4 or later work was implemented.

## Fix Round 2

Base HEAD: `7c786e84ece530af47c019aace723a7961805cf5`.

### Root-cause fixes

- **Export-name consistency:** caller deconfliction now records internal-to-public export aliases in `HirProgram`; MIR pre-scan and statement lowering resolve the internal declaration while interning the original public export name. `src/mir/control/lower/exports.rs` centralizes alias and closure-export publication, so hygiene renames no longer leak through runtime exports.
- **Full definition-site closure:** `MacroTemplate` now retains private top-level bindings and a shared definition-module macro environment. Exported-template collection prepares source-unspellable closure exports for private helpers, graph projection publishes those helper symbols, and lowering emits their runtime export instructions. Exported macros therefore retain private task, value-producing, and macro helpers without making them public source-level imports.
- **Lexical shadowing:** caller deconfliction protects builtin and macro names, records top-level renames, and hygiene resolves definition-site globals through the recorded rename map. Top-level builtin shadowing no longer captures macro free callees, and caller-local bindings can shadow macro names without triggering expansion.
- **Diamond/re-export ordering:** transitive macro visibility now uses path-sensitive recursive traversal without a shared sibling `visited` set. Later imports overwrite earlier visible macro names deterministically, matching the existing value-import shadowing rule.
- **Graph inference ordering:** `ModuleGraph::resolve` expands a cloned module HIR with its imported template environment before projecting exported symbols and lowering metadata. Macro-dependent exported result types are therefore inferred from expanded HIR rather than projected as `Any`.
- **Graph-aware LSP diagnostics:** LSP document construction resolves the same compile-time `ModuleGraph` and analyzes the root through the graph-aware macro environment. Imported nested macro failures retain `E3201`, primary/secondary labels, notes, and expansion backtraces in the LSP diagnostic model.

Fix Round 1 behavior remains covered: imported and transitive expansion, spawn targets, `E3204`, fresh `NodeId` allocation, scope/frame propagation, recursion limits, structured diagnostics, and runtime-symbol removal.

### Failing-first evidence

The retained RED run at `target/r3-3-fix-round-2-red.log` reports:

```text
tests/macro_hygiene.rs
running 24 tests
16 passed; 8 failed; 0 ignored

tests/module_graph.rs
running 21 tests
20 passed; 1 failed; 0 ignored
```

The failures reproduced export-name corruption, missing private task/value/macro helpers, builtin and macro-name capture, incorrect diamond shadowing, missing graph-aware LSP diagnostics, and macro-dependent exports projecting as `Any`.

### A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 431
new_passed      = 2173 - 0 + 431 = 2604
```

Fix Round 2 adds nine passed regressions:

- `exported_offset_name_survives_caller_deconfliction`
- `imported_macro_private_task_helper_remains_in_definition_closure`
- `imported_macro_private_value_producer_remains_in_definition_closure`
- `imported_macro_private_macro_helper_remains_in_definition_closure`
- `top_level_builtin_shadowing_does_not_capture_macro_callees`
- `caller_bindings_shadow_macro_names_without_expansion`
- `diamond_reexport_macro_shadowing_follows_import_order`
- `lsp_imported_macro_diagnostics_match_cli_structure`
- `graph_expands_macros_before_export_symbol_inference`

`tests/frontend_rewrite_test_migration.json` registers all nine as `regression_test` entries for `Task R3-3 Fix Round 2`; the A10 guard expects 431 additions and 2604 passed tests. `tests/test_classification.json` keeps `tests/macro_hygiene.rs` and `tests/module_graph.rs` as `Contract` and expands their notes to cover closure publication, export aliases, lexical shadowing, path-sensitive re-export ordering, pre-inference expansion, and graph-aware LSP diagnostics.

### Focused verification

```text
cargo test --test frontend_rewrite_test_migration --test test_classification
11 passed; 0 failed; 0 ignored
log: target/r3-3-fix-round-2-a10.log

cargo test --test macro_hygiene --test module_graph --test library_module_rules \
  --test core_architecture_guard --test lsp_syntax_diagnostics \
  --test lsp_diagnostic_positions_e2e
79 passed; 0 failed; 0 ignored
log: target/r3-3-fix-round-2-focused.log
```

### Final verification

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-3-fix-round-2-clippy.log

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-3-fix-round-2-all-targets.log
exit code: 0
result groups: 296
passed: 2604
failed: 0
ignored: 2
measured: 0
filtered: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-3-fix-round-2-all-targets.log`.

### Concerns

None. No R3-4 or later work was implemented.

## Fix Round 3

Base HEAD: `3541d6123a1a4a28ae188effeb485467f72e60ad`.

### Root-cause fixes

- **Later-import-wins nested environments:** imported templates now overwrite earlier imported names in source import order while local helper macros remain lexically dominant. Graph aggregation uses the same deterministic rule.
- **Sequential caller-rename propagation:** macro templates retain the declaring `NodeIdRef` for every visible top-level binding. Caller deconfliction therefore updates each template with the rename of the exact declaration visible at that definition, including sequential `len` shadowing and value/macro-name `answer` shadowing.
- **Module-scoped closure identities:** graph modules are prepared once after caller deconfliction. Closure exports are named `$mora_macro_closure_{module_id}_{internal_name}` and keyed by the final internal declaration, so private helpers cannot collide across modules and renamed private `len` bindings remain reachable from MIR.
- **Exported definition-site capture:** exported macros capture local exported bindings through the same module-local closure aliases as private bindings. MIR keeps the public export name primary while publishing the closure identity as an additional symbol export, and runtime import finalization publishes both names from the same global cell.
- **Reverse export aliases:** graph symbol and lowering projection map deconflicted internal declaration names back to public export names for values, callables, nominal declarations, and impl targets.
- **Bounded graph traversal:** visible macro templates are precomputed once per `ModuleId` in topological order. Named symbol/effect vectors and module lowering metadata are deduplicated during graph merging, eliminating exponential diamond-path revisitation without changing later-import-wins semantics.

### Failing-first evidence

The retained RED run at `target/r3-3-fix-round-3-red.log` reports:

```text
tests/macro_hygiene.rs
running 30 tests
24 passed; 6 failed; 0 ignored

tests/module_graph.rs
running 23 tests
21 passed; 2 failed; 0 ignored
```

The eight failures reproduced nested first-import-wins behavior, missing sequential rename propagation for `len` and `answer`, cross-module private-helper collisions, stale private-`len` closure metadata, exported `OFFSET` capture from the wrong module, internal-name leakage through imported symbols, and exponential 45-module diamond traversal.

### A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 439
new_passed      = 2173 - 0 + 439 = 2612
```

Fix Round 3 adds eight passed regressions:

- `nested_macro_environment_uses_later_import_wins`
- `top_level_len_shadowing_keeps_the_definition_binding`
- `macro_name_answer_shadowing_keeps_the_definition_value`
- `imported_macro_private_helpers_are_module_scoped`
- `imported_macro_private_len_closure_tracks_the_renamed_binding`
- `imported_macro_exported_binding_stays_in_its_definition_module`
- `graph_projection_reverses_export_aliases_for_bindings_and_callables`
- `diamond_macro_visibility_traversal_is_bounded`

`tests/frontend_rewrite_test_migration.json` registers all eight as `regression_test` entries for `Task R3-3 Fix Round 3`; the A10 guard expects 439 additions and 2612 passed tests. `tests/test_classification.json` keeps `tests/macro_hygiene.rs` and `tests/module_graph.rs` as `Contract` and records the new closure, alias, ordering, and traversal contracts.

### Focused verification

```text
cargo test --test macro_hygiene --test module_graph --no-fail-fast
53 passed; 0 failed; 0 ignored

cargo test --test frontend_rewrite_test_migration --test test_classification
11 passed; 0 failed; 0 ignored

cargo test --test any_policy --test r2_vertical_slice --no-fail-fast
16 passed; 0 failed; 0 ignored
```

The first complete suite exposed only stale line references in the reviewed Any census after inserting the graph alias-projection helper. The census and its explicit-contract assertions were updated to the new verified line numbers; no Any classification or density policy changed.

### Final verification

```text
cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-3-fix-round-3-clippy.log

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-3-fix-round-3-all-targets.log
exit code: 0
result groups: 296
passed: 2612
failed: 0
ignored: 2
measured: 0
filtered: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-3-fix-round-3-all-targets.log`.

### Concerns

None. No R3-4 or later work was implemented. No push or merge was performed.

## Fix Round 4

Base HEAD: `a80cf1512387ba179ca2e304f71466853f6e8599`.

### Root-cause fixes

- **Public callable contracts beside closure aliases:** module projection no longer replaces a public callable declaration with its runtime closure-export identity. It publishes both names with the same arity, parameter specification, and effect row, so captured exported callables retain their public contract while closure aliases remain runtime-reachable.
- **Sequential same-name declaration identity:** caller deconfliction now records the exact declaring `NodeIdRef` for every visible top-level binding, including consecutive declarations with the same source name. Public export aliases are still created only when the internal name actually changes.
- **Module-local imported definition-site closures:** imported macro closure targets are forwarded into the importing module, and referenced imported bindings are captured through module-local closure aliases before template refresh. Transitive macro imports therefore retain the definition module's binding instead of resolving a same-named binding in a later importing module.

### Failing-first evidence

The retained RED run at `target/r3-3-fix-round-4-red.log` reports:

```text
tests/macro_hygiene.rs
running 33 tests
30 passed; 3 failed; 0 ignored
```

The three failures reproduced the missing public callable metadata, sequential same-name declarations collapsing to the later value (`4` instead of `3`), and an imported definition-site binding resolving to the importer's value (`102` instead of `42`).

The three Fix Round 4 regressions are:

- `exported_captured_callable_keeps_its_public_contract`
- `sequential_same_name_bindings_keep_definition_identity`
- `imported_definition_site_binding_gets_module_local_closure`

### A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 442
new_passed      = 2173 - 0 + 442 = 2615
```

`tests/frontend_rewrite_test_migration.json` registers all three Fix Round 4 tests as `regression_test` entries for `Task R3-3 Fix Round 4`; the A10 guard expects 442 additions and 2615 passed tests. `tests/test_classification.json` keeps `tests/macro_hygiene.rs` as `Contract` and records public callable metadata, sequential declaration identity, and module-local imported closure forwarding.

### Final verification

```text
cargo test --test macro_hygiene
33 passed; 0 failed; 0 ignored

cargo test --test frontend_rewrite_test_migration --test test_classification
11 passed; 0 failed; 0 ignored

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-3-fix-round-4-clippy.log

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-3-fix-round-4-all-targets.log
exit code: 0
result groups: 296
passed: 2615
failed: 0
ignored: 2
measured: 0
filtered: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-3-fix-round-4-all-targets.log`.

### Concerns

None. No R3-4 or later work was implemented. No push or merge was performed.

## Fix Round 5

Base HEAD: `8f22d1fdbd3b0a10672a494ec135c7640660e10e`.

### Root-cause fixes

- **Private-helper imported capture:** imported binding discovery now scans every local macro template in the definition module, not only exported templates. A private helper that references an imported definition-site value therefore causes the defining module to create the same module-local closure alias as a direct exported reference.
- **Private-helper closure publication:** closure-alias metadata and runtime closure-export publication now include private helper templates. The existing all-template rename propagation and environment refresh then rewrite helper references to the published module-local closure identity before expansion.
- **Definition-module isolation preserved:** imported templates are not recaptured against the importing module. They retain their own definition-module closure identities, while direct imported capture, private task/value/macro helpers, public callable contracts, sequential identity, graph traversal, and diagnostics remain unchanged.

### Failing-first evidence

The retained RED run at `target/r3-3-fix-round-5-red.log` reports:

```text
tests/macro_hygiene.rs
running 34 tests
33 passed; 1 failed; 0 ignored
```

The failure reproduced an imported `OFFSET` referenced only by a private helper macro resolving to the later caller-visible value:

```text
left: Int(102)
right: Int(42)
```

The Fix Round 5 regression is:

- `imported_definition_site_binding_is_captured_through_private_macro_helper`

### A10 accounting

```text
baseline_passed = 2173
removed         = 0
added           = 443
new_passed      = 2173 - 0 + 443 = 2616
```

`tests/frontend_rewrite_test_migration.json` registers the Fix Round 5 test as a `regression_test` entry for `Task R3-3 Fix Round 5`; the A10 guard expects 443 additions and 2616 passed tests. `tests/test_classification.json` keeps `tests/macro_hygiene.rs` as `Contract` and records imported definition-site capture through private helper macro templates.

### Final verification

```text
cargo test --test macro_hygiene --test frontend_rewrite_test_migration --test test_classification
34 macro_hygiene + 11 A10/classification passed; 0 failed; 0 ignored

cargo fmt --all
PASS

cargo fmt --all -- --check
PASS

cargo clippy --all-targets --all-features -- -D warnings
PASS
log: target/r3-3-fix-round-5-clippy.log

cargo test --all-targets -j 1 --no-fail-fast
log: target/r3-3-fix-round-5-all-targets.log
result groups: 296
passed: 2616
failed: 0
ignored: 2
measured: 0
filtered: 0

git diff --check
PASS
```

The complete serialized all-target log is retained at `target/r3-3-fix-round-5-all-targets.log`.

### Concerns

None. No R3-4 or later work was implemented. No push or merge was performed.

## Final acceptance

- Final verdict: **APPROVE / clean**
- Final HEAD: `60669c27698c9975816e59ab6801fceaf43c6dc5`
- Full suite: 296 groups, 2616 passed, 0 failed, 2 ignored
- Final re-review: `task-R3-3-fix-round-5-rereview.md`

## Final gate and cleanup

- Final plan gate: exit code 0; verdict **PASS / clean** (`pre-R4-4` profile).
- Gate log: `task-R3-3-gate.log`.
- Cleanup: exit code 0; removed 23,123 files, 13.2 GiB total.
- Cleanup log: `.superpowers/sdd/cleanup.log`.
- Post-cleanup `target/`: absent.
