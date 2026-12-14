# Mora Frontend and Type System Rewrite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rewrite Mora's frontend and type system into a single, sound, AI-native static pipeline whose structured type conclusions are consumed by MIR lowering.

**Architecture:** Keep Red-Green CST and Owned HIR; add neutral `common` contracts for identities, diagnostics, type arenas and `TypeckResults`; use bidirectional checking plus HM generalization; resolve all modules and hygienic macros at compile time; lower only from typed conclusions; keep the VM execution core but remove all runtime source compilation.

**Tech Stack:** Rust stable, edition 2024, zero external Cargo dependencies, existing Red-Green/CST/HIR/ControlProgram infrastructure.

## Global Constraints

- Approved design: `docs/decisions/frontend-type-system-rewrite.md` and `docs/frontend-type-system-rewrite-migration-plan.md`.
- Baseline: clean commit `31f481402081e9bfb46c610f456c04255259ebce`; 2173 passed tests, 0 failed, 1 ignored after junction stabilization.
- `CURRENT_PHASE = cutover`; R0–R5 are Descriptive sub-stages; `ALLOW` stays empty; R5 retires the phase mechanism.
- No compatibility layer for old syntax, old Rust API, old bytecode, runtime macros, `eval`, REPL, `SourceCompiler`, `Value::Code`, or `preserve_globals_at_exit`.
- Runtime VM execution core, scheduler, reactor, TLS and GPU backends are not rewritten; runtime source-compilation entry points are removed.
- Core files stay at or below 2000 effective lines; `runtime/` and `value/` only shrink.
- Every test is classified in `tests/test_classification.json`; Known-defect tests carry removal conditions.
- Temporary test files use only `src/test_support.rs` `TempDir` / `TempFile`.
- Every behavior change is TDD: failing test first, then implementation, then focused and full verification.
- After every Subagent task review passes, run `scripts/clean_build_artifacts.ps1` for the execution worktree before starting the next task; pass `-Worktree` when execution uses a different path.
- After every task review passes and before the next task starts, run `scripts/plan_task_gate.ps1` with the completed task ID, report path, execution worktree, and `-ReviewVerdict clean`; this implementation plan remains the sole acceptance standard. The full-mode gate commands, in order, are `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets -j 1 --no-fail-fast`, and the phase-specific architecture gate. Before R4-4 the architecture gate is `cargo test --test core_architecture_guard --test agent_context_authority`; from R4-4 onward it is `cargo test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority`. A task executed before R4-4 may declare `**Gate Profile:** pre-R4-4`; otherwise the profile follows plan order. A post-R4-4 gate fails closed if `tests/doc_link_hygiene.rs` is missing.
- Do not touch the user's 62 pre-existing staged files except where an approved task explicitly requires the same path; preserve unrelated staged content.

---

## File Structure

| Path | Responsibility |
|---|---|
| `src/common/ids.rs` | `SourceId`, `ModuleId`, `SymbolId`; private `NodeId` remains in `hir` |
| `src/common/diagnostic.rs` | Stable `Diagnostic`, severity, labels, notes, suggestions |
| `src/common/source.rs` | `SourceText`, `SourceProvider` trait and source mapping |
| `src/common/types/arena.rs` | `TypeArena`, `TypeId`, interning and resolution |
| `src/common/results.rs` | Neutral `TypeckResults` tables keyed by `NodeId` |
| `src/syntax/lexer.rs` | Single v2 lexer; `--` tokenizes as two unary minus tokens |
| `src/syntax/parser.rs`, `src/syntax/parser/**` | Resilient v2 parser and lossless CST |
| `src/syntax/format.rs` | Semantics-preserving canonical formatter |
| `src/hir/**` | Owned HIR, identity, spans, type syntax, walk and typed program |
| `src/typeck/core/**` | Bidirectional `check`/`infer`, HM generalization, environments |
| `src/typeck/rules/{numeric,tensor,effects,traits,builtins}.rs` | Domain-owned type rules |
| `src/typeck/modules/{graph,source,library_rules}.rs` | Compile-time ModuleGraph and library rules |
| `src/hir/macros/template.rs`, `src/macro/{expand,hygiene}.rs` | Compile-time hygienic macro templates (HIR) and expansion/hygiene algorithms (`macro` layer) |
| `src/mir/control/lower/**` | Lowers only from `TypedHirProgram` plus `common::TypeckResults` |
| `src/lsp/analysis.rs`, `src/lsp/document.rs` | Read-only analysis snapshots and incremental CST updates |
| `tests/defect_probe_gates.rs`, `tests/fixtures/defect_probes/manifest.json` | 70-probe layered gate |
| `tests/frontend_rewrite_test_migration.json` | Test deletion/migration ledger for A10 |
| `tests/runtime_precompiled_only.rs` | Asserts no runtime source compiler or dynamic code entry |
| `tests/lowering_typed_results.rs` | Asserts lowering consumes conclusions and fails closed |

## Phase R0 — Baseline, Probes and Migration Tooling

### Task R0-1: Pin the clean baseline and isolate execution

**Files:**
- Create: `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite-baseline.md`
- Modify: none

**Interfaces:**
- Consumes: commit `31f481402081e9bfb46c610f456c04255259ebce`.
- Produces: recorded toolchain, hardware, test log and release-build log.

- [ ] **Step 1: Verify the baseline commit and clean tree**

```bash
git rev-parse HEAD
git status --porcelain
```

Expected: HEAD is `31f481402081e9bfb46c610f456c04255259ebce`; status is empty in the isolated execution worktree.

- [ ] **Step 2: Record baseline commands and outputs**

```bash
rustc -Vv
cargo -V
cargo build --release --bin mora
cargo test --all-targets -j 2 --no-fail-fast
```

- [ ] **Step 3: Commit the baseline record**

```bash
git add docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite-baseline.md
git commit -m "docs: pin frontend rewrite baseline"
```

### Task R0-2: Stabilize the Windows junction test

**Files:**
- Modify: `tests/w2_5_closure_and_safety.rs`
- Test: `tests/w2_5_closure_and_safety.rs::fs_confined_blocks_symlink_junction_and_dangling_target_escape`

**Interfaces:**
- Consumes: existing `create_dir_link` helper.
- Produces: deterministic junction test or explicit platform gate.

- [ ] **Step 1: Add a repeated-run regression test**

```rust
#[test]
fn junction_security_probe_is_deterministic_across_repeated_runs() {
    for _ in 0..8 {
        fs_confined_blocks_symlink_junction_and_dangling_target_escape();
    }
}
```

- [ ] **Step 2: Run it and confirm the current flake**

```bash
cargo test --test w2_5_closure_and_safety junction_security_probe_is_deterministic_across_repeated_runs -- --nocapture
```

Expected: at least one iteration fails with `mklink /J failed` before the fix.

- [ ] **Step 3: Fix path quoting or add a platform gate**

Implement `create_dir_link` with `cmd /C mklink /J` arguments that cannot be parsed as switches, or gate the test with a documented Windows capability probe. Do not silently ignore failures.

- [ ] **Step 4: Verify stability**

```bash
cargo test --test w2_5_closure_and_safety -- --nocapture
```

Expected: all tests pass in eight repeated runs.

- [ ] **Step 5: Commit**

```bash
git add tests/w2_5_closure_and_safety.rs
git commit -m "test: stabilize Windows junction security probe"
```

### Task R0-3: Create the 70-probe manifest and layered gate

**Files:**
- Create: `tests/fixtures/defect_probes/manifest.json`
- Create: `tests/defect_probe_gates.rs`
- Create: `tests/fixtures/defect_probes/v3_53_to_int_saturation.mora` (补录遗漏：isolated worktree 初始为 68/70)
- Create: `tests/fixtures/defect_probes/v3_54_to_float_precision.mora` (补录遗漏：isolated worktree 初始为 68/70)
- Modify: `tests/test_classification.json`

**Interfaces:**
- Consumes: exactly 70 `.mora` files under `tests/fixtures/defect_probes/`; file lists are validated against actual isolated-worktree coverage, not assumed complete.
- Produces: `ProbeManifest { probes: Vec<ProbeEntry> }` with `classification`, `platform`, `expect`, `diagnostic_code`, `span`.

- [ ] **Step 1: Write the manifest schema test**

```rust
#[test]
fn probe_manifest_has_exactly_seventy_classified_entries() {
    let manifest = ProbeManifest::load("tests/fixtures/defect_probes/manifest.json").unwrap();
    assert_eq!(manifest.probes.len(), 70);
    assert!(manifest.probes.iter().all(|p| !p.classification.is_empty()));
    assert!(manifest.probes.iter().all(|p| p.expect.is_some()));
}
```

- [ ] **Step 2: Run it and confirm the missing manifest**

```bash
cargo test --test defect_probe_gates probe_manifest_has_exactly_seventy_classified_entries
```

Expected: FAIL because the manifest does not exist.

- [ ] **Step 3: Create the manifest and gate runner**

Implement `ProbeManifest::load`, platform filtering, command execution, exit-code matching, diagnostic-code matching and span matching. Slow, GPU, Linux and deadlock probes use static guards or explicit platform gates.

- [ ] **Step 4: Verify all probes match their declared expectations**

```bash
cargo test --test defect_probe_gates -- --nocapture
```

Expected: 70/70 entries classified and matched.

- [ ] **Step 5: Commit**

```bash
git add tests/fixtures/defect_probes/manifest.json tests/defect_probe_gates.rs tests/fixtures/defect_probes/v3_53_to_int_saturation.mora tests/fixtures/defect_probes/v3_54_to_float_precision.mora tests/test_classification.json
git commit -m "test: add layered defect probe gates"
```

### Task R0-4: Create the test migration ledger and A10 guard

**Files:**
- Create: `tests/frontend_rewrite_test_migration.json`
- Create: `tests/frontend_rewrite_test_migration.rs`
- Modify: `tests/test_classification.json`

**Interfaces:**
- Consumes: baseline passed-test count `2173`; R0-3 net additions (`+16` passed tests).
- Produces: `TestMigrationLedger { entries: Vec<TestMigrationEntry> }` and `validate_ledger(new_passed_count)` enforcing `new_passed = 2173 - removed + added`.

- [ ] **Step 1: Write the ledger validation test**

```rust
#[test]
fn migration_ledger_matches_baseline_delta() {
    let ledger = TestMigrationLedger::load("tests/frontend_rewrite_test_migration.json").unwrap();
    assert!(ledger.validate(2173, 2173).is_err()); // 23 registered additions through R0-4
    assert!(ledger.validate(2173, 2172).is_err());
    assert!(ledger.validate(2173, 2196).is_ok()); // 16 prior + 7 R0-4 guard tests
}
```

- [ ] **Step 2: Run it and confirm the missing ledger**

```bash
cargo test --test frontend_rewrite_test_migration migration_ledger_matches_baseline_delta
```

Expected: FAIL because the ledger does not exist.

- [ ] **Step 3: Implement the ledger schema and guard**

Use fields `test_name`, `category`, `reason`, `related_item`, and `added_kind` for added entries. Categories are `eval_removed`, `repl_removed`, `migrated_to_new_frontend`, `semantic_change_replacement`, `added`; `added_kind` is `new_coverage`, `migration_test`, or `regression_test`. Backfill the 16 prior added passed tests plus the 7 R0-4 guard tests and validate against 2196.

- [ ] **Step 4: Verify the guard**

```bash
cargo test --test frontend_rewrite_test_migration
```

Expected: validation passes for matching counts and fails for missing reasons or count mismatches.

- [ ] **Step 5: Commit**

```bash
git add tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs tests/test_classification.json
git commit -m "test: add frontend rewrite migration ledger"
```

### Task R0-5: Write the R5 guard-shape preflight checklist

**Files:**
- Create: `docs/superpowers/plans/2026-12-04-r5-guard-shape.md`
- Modify: `docs/frontend-type-system-rewrite-migration-plan.md`
- Modify: `tests/core_architecture_guard.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`
- Modify: `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: migration plan §3.9; A10 ledger invariant `new_passed = 2173 - removed + added`.
- Produces: executable checklist of assertions to delete, retain and add; ledger registration for the new guard test.

- [ ] **Step 1: Add a documentation guard test**

```rust
#[test]
fn r5_guard_shape_checklist_covers_phase_retirement() {
    let plan = include_str!("../docs/superpowers/plans/2026-12-04-r5-guard-shape.md");
    assert!(plan.contains("CURRENT_PHASE"));
    assert!(plan.contains("ALLOW"));
    assert!(plan.contains("CUTOVER_COMPLETE"));
    assert!(plan.contains("TypeckResults"));
    assert!(plan.contains("BYTECODE_VERSION"));
}
```

- [ ] **Step 2: Run it and confirm the missing checklist**

```bash
cargo test --test core_architecture_guard r5_guard_shape_checklist_covers_phase_retirement
```

Expected: FAIL because the checklist file does not exist.

- [ ] **Step 3: Write the checklist**

Copy the approved §3.9 items into an executable checklist grouped by deleted phase assertions, retained structural assertions, and same-change-set text/artifact assertions.

- [ ] **Step 4: Verify**

```bash
cargo test --test core_architecture_guard r5_guard_shape_checklist_covers_phase_retirement
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add docs/superpowers/plans/2026-12-04-r5-guard-shape.md docs/frontend-type-system-rewrite-migration-plan.md tests/core_architecture_guard.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "docs: add R5 guard shape preflight"
```

### Task R0-6: Add the mechanical v2 migration skeleton

**Files:**
- Create: `src/migrate/{mod,rules,diagnostic}.rs`
- Modify: `src/lib.rs`
- Test: `tests/migrate_v2_skeleton.rs`
- Modify: `tests/test_classification.json`
- Modify: `tests/frontend_rewrite_test_migration.json`
- Modify: `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: current CST/token spans for old Mora syntax; A10 ledger invariant `new_passed = 2173 - removed + added`.
- Produces: `migrate_source(source: &str) -> Result<String, Vec<MigrationDiagnostic>>`; `MigrationDiagnostic { old_span, new_span, reason }`; ledger entries for all new passed tests.

- [ ] **Step 1: Write independent failing mapping tests**

```rust
#[test]
fn migrates_task_keyword() {
    assert_eq!(migrate_source("task f()\nend").unwrap(), "fn f() {\n}");
}

#[test]
fn migrates_import_and_export_keywords() {
    assert_eq!(migrate_source("import \"m\"\nexport task f()\nend").unwrap(), "mod \"m\"\npub fn f() {\n}");
}

#[test]
fn migrates_assign_to_place_assignment() {
    assert_eq!(migrate_source("assign x = 1").unwrap(), "x = 1");
}

#[test]
fn migrates_tag_attributes() {
    assert_eq!(migrate_source("x: int @tag(json=\"x\")").unwrap(), "x: int #[tag(json=\"x\")]");
}

#[test]
fn migrates_line_comments_and_labels() {
    assert_eq!(migrate_source("-- c\nouter: for x in xs\nend").unwrap(), "// c\n'outer: for x in xs {\n}");
}

#[test]
fn unsupported_construct_returns_structured_diagnostic() {
    let errors = migrate_source("unsupported_syntax").unwrap_err();
    assert!(errors.iter().any(|d| d.old_span.start <= 0 && !d.reason.is_empty()));
}
```

- [ ] **Step 2: Run and confirm the migration module is missing**

```bash
cargo test --test migrate_v2_skeleton
```

Expected: FAIL because `migrate_source` does not exist.

- [ ] **Step 3: Implement the mapping-table skeleton**

Implement one rule per mapping with independent unit coverage. Preserve old spans and emit `MigrationDiagnostic` for unsupported constructs; never silently skip input. Do not migrate the full corpus in this task.

- [ ] **Step 4: Verify focused tests, classification and static checks**

```bash
cargo test --test migrate_v2_skeleton --test test_classification
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/migrate src/lib.rs tests/migrate_v2_skeleton.rs tests/test_classification.json tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat: add mechanical v2 migration skeleton"
```

## Phase R1 — Core Frontend Contracts

### Task R1-1: Add neutral identities, source texts and structured diagnostics

**Files:**
- Create: `src/common/ids.rs`
- Create: `src/common/source.rs`
- Create: `src/common/span.rs`
- Create: `src/common/diagnostic.rs`
- Modify: `src/common/mod.rs`
- Test: `tests/common_contracts.rs`

**Interfaces:**
- Produces: `SourceId`, `ModuleId`, `SymbolId`, `SourceSpan`, `SourceText`, `SourceProvider`, `Diagnostic`, `Severity`, `Label`, `Suggestion`.

- [ ] **Step 1: Write failing contract tests**

```rust
#[test]
fn identities_are_distinct_and_diagnostics_are_structured() {
    let source = SourceId::new(1);
    let module = ModuleId::new(1);
    let symbol = SymbolId::new(1);
    assert_eq!(source.get(), 1);
    assert_eq!(module.get(), 1);
    assert_eq!(symbol.get(), 1);
    let span = SourceSpan::new(source, 0, 0);
    let diagnostic = Diagnostic::new("E0001", Severity::Error, "bad type", span);
    assert_eq!(diagnostic.code, "E0001");
    assert!(diagnostic.labels.is_empty());
}
```

- [ ] **Step 2: Run and confirm missing modules**

```bash
cargo test --test common_contracts identities_are_distinct_and_diagnostics_are_structured
```

Expected: FAIL because `common::{ids,source,diagnostic}` do not exist.

- [ ] **Step 3: Implement the neutral contracts**

Define newtype IDs with private fields and constructors; define `SourceSpan { source_id, start, end }` with byte-range validation; define `SourceText { source_id, text, line_index }` and map `SourceSpan` to line/byte-column; define `SourceProvider` with `resolve(ModuleId) -> Option<SourceText>`; define structured diagnostics whose primary span, labels and suggestions all use `SourceSpan`.

- [ ] **Step 4: Verify**

```bash
cargo test --test common_contracts
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/common/ids.rs src/common/source.rs src/common/span.rs src/common/diagnostic.rs src/common/mod.rs tests/common_contracts.rs
git commit -m "feat: add neutral frontend identities and diagnostics"
```

### Task R1-2: Add `TypeArena` and stable `TypeId`

**Files:**
- Create: `src/common/types/arena.rs`
- Modify: `src/common/types/mod.rs`
- Test: `tests/type_arena.rs`

**Interfaces:**
- Consumes: existing `Type`.
- Produces: `TypeId`, `TypeArena::{intern,resolve,len}`.

- [ ] **Step 1: Write the failing interning test**

```rust
#[test]
fn equal_types_share_a_stable_id() {
    let mut arena = TypeArena::new();
    let a = arena.intern(Type::Int);
    let b = arena.intern(Type::Int);
    let c = arena.intern(Type::String);
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert_eq!(arena.resolve(a), &Type::Int);
}
```

- [ ] **Step 2: Run and confirm the missing arena**

```bash
cargo test --test type_arena equal_types_share_a_stable_id
```

Expected: FAIL because `TypeArena` does not exist.

- [ ] **Step 3: Implement interning**

Use a `Vec<Type>` plus `HashMap<Type, TypeId>`; preserve insertion order and deterministic IDs; implement `resolve` with a meaningful `expect`.

- [ ] **Step 4: Verify**

```bash
cargo test --test type_arena
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/common/types/arena.rs src/common/types/mod.rs tests/type_arena.rs
git commit -m "feat: add interned type arena"
```

### Task R1-3: Replace the lexer with one v2 implementation

**Files:**
- Modify: `src/syntax/lexer.rs`
- Create: `src/syntax/lexer/scan.rs`
- Create: `src/syntax/lexer/keywords.rs`
- Test: `tests/lexer_v2.rs`

**Interfaces:**
- Produces: `lex(source: &str, source_id: SourceId) -> Vec<Lexeme>`; `Lexeme { kind, text, span }`.

- [ ] **Step 1: Write failing lexer tests**

```rust
#[test]
fn double_minus_is_two_unary_tokens_and_comments_are_removed() {
    let tokens = lex("--1 // comment\n/* block */ let mut x = 1", SourceId::new(1));
    assert_eq!(tokens[0].kind, TokenKind::Minus);
    assert_eq!(tokens[1].kind, TokenKind::Minus);
    assert_eq!(tokens[2].kind, TokenKind::IntLiteral);
    assert!(!tokens.iter().any(|t| t.text.contains("comment")));
}
```

- [ ] **Step 2: Run and confirm old lexer behavior**

```bash
cargo test --test lexer_v2 double_minus_is_two_unary_tokens_and_comments_are_removed
```

Expected: FAIL because `--` is still treated as a line comment.

- [ ] **Step 3: Implement the single lexer**

Move scanning into `lexer/scan.rs`, keywords into `lexer/keywords.rs`; remove duplicate lexer paths; emit byte-accurate spans; treat `--` as two `-` tokens; support `//` and `/* */`.

- [ ] **Step 4: Verify lexer and existing syntax tests**

```bash
cargo test --test lexer_v2 --test cst_parse --test cst_lossless
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/syntax/lexer.rs src/syntax/lexer/scan.rs src/syntax/lexer/keywords.rs tests/lexer_v2.rs
git commit -m "feat: replace lexer with single v2 implementation"
```

### Task R1-4: Enforce lossless, non-silent CST parsing

**Files:**
- Modify: `src/syntax/parser.rs`
- Modify: `src/syntax/parser/**`
- Modify: `src/syntax/{green,red,reparse,lexer}.rs`
- Modify: `src/syntax/mod.rs`
- Modify: `src/pipeline.rs`
- Modify: `src/lsp/{document,server}.rs`
- Modify: `src/hir/lower/mod.rs`
- Modify: `src/common/ids.rs`
- Modify: `src/migrate/rules.rs`
- Test: `tests/{cst_v2,cst_incremental,pipeline_e2e,lsp_syntax_diagnostics}.rs`

**Interfaces:**
- Consumes: trivia-preserving `Vec<LosslessLexeme>` from the shared scanner; significant-token `Lexeme` remains the v2 parser/type API.
- Produces: `parse(source_id, lexemes) -> GreenNode`, `reparse(old, edit) -> GreenNode`; production pipeline/LSP callers must pass a real `SourceId`.

- [ ] **Step 1: Write failing parser invariants**

```rust
#[test]
fn parser_never_silently_discards_unexpected_tokens() {
    let source = "for x in xs junk junk2 end";
    let cst = parse_source(source);
    assert!(cst.has_error_node());
    assert!(cst.text() == source);
    assert!(cst.diagnostics().iter().any(|d| d.code == "E1001"));
}
```

- [ ] **Step 2: Run and confirm current silent bump**

```bash
cargo test --test cst_v2 parser_never_silently_discards_unexpected_tokens
```

Expected: FAIL because the current `for` header skips junk tokens.

- [ ] **Step 3: Implement fail-visible parsing**

Every consumed token must belong to a CST node or an `ErrorNode`; no `bump`-to-delimiter loops without node creation; preserve source text exactly; add contextual recovery messages/anchors for missing constructs; propagate real `SourceId` through pipeline/LSP; add incremental reparse tests for unchanged sibling reuse and nonzero source IDs.

- [ ] **Step 4: Verify**

```bash
cargo test --test cst_v2 --test cst_lossless --test cst_incremental
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/syntax/parser.rs src/syntax/parser src/syntax/green.rs src/syntax/red.rs src/syntax/reparse.rs src/syntax/lexer.rs src/syntax/mod.rs src/pipeline.rs src/lsp/document.rs src/lsp/server.rs src/hir/lower/mod.rs src/common/ids.rs src/migrate/rules.rs tests/cst_v2.rs tests/cst_incremental.rs tests/pipeline_e2e.rs tests/lsp_syntax_diagnostics.rs
git commit -m "feat: make CST parsing lossless and fail-visible"
```

### Task R1-5: Preserve Owned HIR identity and typed syntax boundaries

**Files:**
- Modify: `src/hir/{id,node,program,span,scope,type_syntax,typed,walk}.rs`
- Test: `tests/hir_identity_v2.rs`

**Interfaces:**
- Consumes: v2 CST.
- Produces: `HirProgram`, private non-`Clone` `NodeId`, `HirSpan`, `TypeAst`, `TypedHirProgram`.

- [ ] **Step 1: Write failing HIR invariant tests**

```rust
#[test]
fn hir_node_ids_are_unique_and_types_cannot_use_recovery_values() {
    let hir = parse_hir("let x: Unknown = 1").unwrap();
    assert!(hir.diagnostics().iter().any(|d| d.code == "E2001"));
    let ids: Vec<_> = hir.walk().map(|node| node.id()).collect();
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(ids.len(), unique.len());
}
```

- [ ] **Step 2: Run and confirm missing validation**

```bash
cargo test --test hir_identity_v2 hir_node_ids_are_unique_and_types_cannot_use_recovery_values
```

Expected: FAIL because `Unknown` annotations are not rejected at the HIR boundary.

- [ ] **Step 3: Implement HIR boundaries**

Keep `NodeId` private and non-`Clone`; reject `Unknown`/`Error` in source type syntax; preserve macro scopes and expansion provenance; ensure `TypedHirProgram` can only be constructed after zero production diagnostics.

- [ ] **Step 4: Verify**

```bash
cargo test --test hir_identity_v2 --test hir_clone --test hir_type_syntax
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/hir tests/hir_identity_v2.rs
git commit -m "feat: harden owned HIR identity and type syntax"
```

### Task R1-6: Make formatting semantics-preserving

> **Plan amendment (user-approved 2026-12-06):** The mechanical migration of legacy `--` line comments to `//` in `std/**/*.mora` and `examples/**/*.mora` is moved from R4-3 into this task. R1-6 makes the formatter consume v2 CST, where `--` is two unary minus tokens, so the comment-only corpus migration is a prerequisite for a green full suite. All other corpus migration remains R4-3 work.
>
> **LSP formatter amendment (user-approved 2026-12-06):** R1-6 also owns the formatter-specific v2 CST cache used by full-document LSP formatting. Modify only the LSP formatting provider/document formatter path, preserve the no-request-reparse invariant, and leave production parse/execute selection plus general LSP analysis snapshots to R5-2 and R4-2 respectively.

**Files:**
- Modify: `src/syntax/format.rs`
- Modify: `src/lsp/providers/formatting.rs`, `src/lsp/document.rs` (formatter-specific v2 CST cache only)
- Modify: `std/**/*.mora`, `examples/**/*.mora` (mechanical `--` → `//` comment migration only)
- Test: `tests/cst_format_v2.rs` (LSP formatter regression coverage)

**Interfaces:**
- Consumes: v2 CST.
- Produces: `format_cst(&GreenNode) -> String`.

- [ ] **Step 1: Write failing format tests**

```rust
#[test]
fn formatter_preserves_double_minus_and_is_idempotent() {
    let source = "let x=--1\n";
    let once = format_source(source);
    let twice = format_source(&once);
    assert_eq!(once, twice);
    assert!(once.contains("- -1") || once.contains("-(-1)"));
}
```

- [ ] **Step 2: Run and confirm semantic corruption**

```bash
cargo test --test cst_format_v2 formatter_preserves_double_minus_and_is_idempotent
```

Expected: FAIL because current fmt emits `--1`.

- [ ] **Step 3: Implement CST-based formatting**

Format only from CST token structure; insert whitespace to prevent token merging; preserve comments; never retokenize formatted text as a semantic check.

- [ ] **Step 4: Migrate legacy line comments required by the v2 formatter**

Mechanically migrate every legacy `--` line comment in `std/**/*.mora` and `examples/**/*.mora` to `//`. Do not change code semantics. Verify no legacy `--` comment lines remain in those trees.

- [ ] **Step 4a: Make LSP formatting consume the cached v2 CST**

Cache the formatter-specific v2 CST in the LSP document and update it incrementally with document edits. Full-document formatting must use that cache and must not reparse on the formatting request. Add a regression proving `let x=--1` formats as `let x = - -1` through LSP while `//` comments remain comments. Do not change production parse/execute selection or implement the general R4-2 analysis snapshot.

- [ ] **Step 5: Verify full corpus idempotence and probe stdout/exit parity**

```bash
cargo test --test cst_format_v2 --test cst_format
cargo test --all-targets -j 1 --no-fail-fast
```

Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add src/syntax/format.rs src/lsp/providers/formatting.rs src/lsp/document.rs tests/cst_format_v2.rs std examples
git commit -m "fix: make formatter semantics-preserving"
```

## Phase R2 — Type System and Lowering Vertical Slice

### Task R2-1: Implement bidirectional checking with HM generalization

**Files:**
- Create: `src/typeck/core/{mod,check,infer,generalize,env}.rs`
- Modify: `src/typeck/mod.rs`
- Test: `tests/bidirectional_typeck.rs`

**Interfaces:**
- Consumes: `HirProgram`, `TypeArena`.
- Produces: `Checker::check(expr, expected)`, `Checker::infer(expr)`, `generalize(env, ty)`.

- [ ] **Step 1: Write failing bidirectional tests**

```rust
#[test]
fn expected_type_flows_into_literals_and_let_is_polymorphic() {
    let env = Checker::new();
    assert_eq!(env.check("nil", &Type::Optional(Box::new(Type::Int))), Type::Optional(Box::new(Type::Int)));
    let id = env.infer("fn(x) x");
    assert!(matches!(id, Type::ForAll(..)));
}
```

- [ ] **Step 2: Run and confirm the missing core**

```bash
cargo test --test bidirectional_typeck expected_type_flows_into_literals_and_let_is_polymorphic
```

Expected: FAIL because `typeck::core` does not exist.

- [ ] **Step 3: Implement `check`, `infer` and generalization**

`check` pushes the expected type into literals, collections, branches and calls; `infer` synthesizes fresh metavariables; `generalize` quantifies only free rigid variables not present in the environment.

- [ ] **Step 4: Verify HM and soundness regressions**

```bash
cargo test --test bidirectional_typeck --test type_soundness --test strong_typing
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/core src/typeck/mod.rs tests/bidirectional_typeck.rs
git commit -m "feat: add bidirectional type checker core"
```

### Task R2-2: Move `TypeckResults` to `common` and define producers

**Files:**
- Create: `src/common/results.rs` (neutral generic `TypeckResults<K>` container; `hir` specializes it with its sealed `NodeIdRef`)
- Modify: `src/hir/id.rs`, `src/hir/mod.rs`, `src/hir/results.rs`, `src/hir/typed.rs`
- Modify: `src/hir/span.rs` (macro-provenance producers/consumers; neutral `SourceSpan`)
- Modify: `src/typeck/elaborate.rs`, `src/typeck/hir_hm/**` (real producers and final-substitution projection)
- Test: `tests/typeck_results_contract.rs`

> **R2-2 review correction:** `NodeIdRef` remains sealed in `hir`; `common::TypeckResults` is generic over its key so the neutral layer does not depend on `hir`. Neutral macro provenance uses `SourceSpan`, not the legacy point-only `Span`.

**Interfaces:**
- Produces: `TypeckResults` with expression, binding, return, effect, method/trait, cast, constant, tensor witness, macro provenance and module export tables.

- [ ] **Step 1: Write failing table contract tests**

```rust
#[test]
fn every_typed_expression_has_a_result_and_each_table_has_a_producer() {
    let typed = elaborate("let x = 1 + 2").unwrap();
    let results = typed.results();
    assert_eq!(results.expr_types.len(), typed.program().expression_count());
    assert!(results.producer_census().iter().all(|(_, count)| *count > 0));
}
```

- [ ] **Step 2: Run and confirm the old HIR-owned side tables**

```bash
cargo test --test typeck_results_contract every_typed_expression_has_a_result_and_each_table_has_a_producer
```

Expected: FAIL because `TypeckResults` still lives in `hir` and has zero-producer tables.

- [ ] **Step 3: Implement the neutral result contract**

Move the struct to `src/common/results.rs`; re-export from `hir` only if needed for transition; populate every table from the checker; remove zero-producer tables; add `producer_census` for guards.

- [ ] **Step 4: Verify**

```bash
cargo test --test typeck_results_contract --test conformance_matrix
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/common/results.rs src/hir/results.rs src/hir/typed.rs src/typeck/elaborate.rs tests/typeck_results_contract.rs
git commit -m "feat: move typed results to common contract"
```

### Task R2-3: Make lowering consume typed conclusions and fail closed

**Files:**
- Modify: `src/mir/control/lower/{mod,expr,stmt,state}.rs`
- Test: `tests/lowering_typed_results.rs`

**Interfaces:**
- Consumes: `TypedHirProgram`, `&common::TypeckResults`.
- Produces: `lower_typed(typed: &TypedHirProgram, results: &TypeckResults) -> MoraResult<ControlProgram>`.

- [ ] **Step 1: Write failing lowering tests**

```rust
#[test]
fn lowering_uses_method_resolution_and_rejects_missing_results() {
    let typed = elaborate("let x = \"a\".upper()").unwrap();
    let program = lower_typed(&typed, typed.results()).unwrap();
    assert!(program.verify().is_ok());
    let mut missing = typed.results().clone();
    missing.method_resolutions.clear();
    assert!(lower_typed(&typed, &missing).is_err());
}
```

- [ ] **Step 2: Run and confirm conclusions are ignored**

```bash
cargo test --test lowering_typed_results lowering_uses_method_resolution_and_rejects_missing_results
```

Expected: FAIL because clearing method resolutions still lowers successfully.

- [ ] **Step 3: Implement conclusion-driven lowering**

Read method/trait resolution, numeric cast plans, tensor witnesses and effect rows from `TypeckResults`; return a structured internal error when a required conclusion is missing; never fall back to name guessing.

- [ ] **Step 4: Verify equivalence and fail-closed behavior**

```bash
cargo test --test lowering_typed_results --test opt_soundness --test conformance_matrix
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/mir/control/lower tests/lowering_typed_results.rs
git commit -m "feat: lower from structured type conclusions"
```

### Task R2-4: Implement numeric `as` Result semantics and conversion lint

**Files:**
- Create: `src/typeck/rules/numeric.rs`
- Modify: `src/runtime/builtins/numeric.rs`, `src/mir/control/lower/expr.rs`
- Test: `tests/numeric_cast_result.rs`

**Interfaces:**
- Produces: `CastPlan`, `CastError::{NotRepresentable,Overflow,NonFinite}`, `to_int/to_float` reachability lint.

- [ ] **Step 1: Write failing numeric tests**

```rust
#[test]
fn checked_cast_has_result_type_and_constants_fail_statically() {
    assert!(check("let x = 1e19 as int").is_err());
    assert_eq!(infer("let x = 1 as int"), Type::Result_(Box::new(Type::Int), Box::new(Type::CastError)));
    assert!(lint("external.to_int()").iter().any(|d| d.code == "L3001"));
}
```

- [ ] **Step 2: Run and confirm no-op casts**

```bash
cargo test --test numeric_cast_result checked_cast_has_result_type_and_constants_fail_statically
```

Expected: FAIL because non-dyn `as` is still a no-op.

- [ ] **Step 3: Implement the scalar matrix and cast plans**

Use the approved matrix; float-to-int truncates toward zero; constants fail at compile time or fold to `Ok` while keeping Result type; `to_dtype/to` use RNE; `to_int/to_float` keep pure `T` plus runtime `MoraError` and emit lint on untrusted reachability.

- [ ] **Step 4: Verify VM/JIT/optimizer parity**

```bash
cargo test --test numeric_cast_result --test int_overflow_semantics --test numeric_tower --test opt_soundness
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/rules/numeric.rs src/runtime/builtins/numeric.rs src/mir/control/lower/expr.rs tests/numeric_cast_result.rs
git commit -m "feat: implement checked numeric cast results"
```

### Task R2-5: Implement labeled loops end to end

**Files:**
- Modify: `src/syntax/parser.rs`, `src/hir/{node,lower/stmt}.rs`, `src/mir/control/lower/stmt.rs`
- Test: `tests/labeled_loops.rs`

**Interfaces:**
- Produces: `LabelId`, `Break { label }`, `Continue { label }`; compile-time jump-target resolution.

- [ ] **Step 1: Write failing label tests**

```rust
#[test]
fn labeled_break_targets_nearest_visible_loop_and_cannot_cross_function() {
    assert_eq!(run("'outer: loop { loop { break 'outer } } 7"), 7);
    assert!(check("'outer: loop { fn f() { break 'outer } }").is_err());
    assert!(check("break 1 + 2").is_err());
}
```

- [ ] **Step 2: Run and confirm labels are ignored**

```bash
cargo test --test labeled_loops labeled_break_targets_nearest_visible_loop_and_cannot_cross_function
```

Expected: FAIL because `break 'outer` exits only the inner loop.

- [ ] **Step 3: Implement label parsing, HIR identity and MIR targets**

Labels use `'outer:`; namespace is independent from variables; resolver binds to the nearest visible loop in the same function; non-label suffixes are syntax errors.

- [ ] **Step 4: Verify nested loops and conformance**

```bash
cargo test --test labeled_loops --test nested_loop_jumps --test continue_semantics
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/syntax/parser.rs src/hir src/mir/control/lower/stmt.rs tests/labeled_loops.rs
git commit -m "feat: implement labeled loop jumps"
```

### Task R2-6: Fix dict indexing, unknown methods and negative dimensions

**Files:**
- Modify: `src/typeck/rules/builtins.rs`, `src/typeck/tensor_rules/**`
- Test: `tests/dict_index_nullable.rs`, `tests/negative_dim.rs`

**Interfaces:**
- Produces: `dict[index] -> V | nil`; static unknown-method diagnostics; positive dimension validation.

- [ ] **Step 1: Write failing soundness tests**

```rust
#[test]
fn dict_index_is_nullable_and_invalid_dimensions_are_static_errors() {
    assert_eq!(infer("d[k]"), Type::Optional(Box::new(Type::Int)));
    assert!(check("d.foo()").is_err());
    assert!(check("tensor([1], shape=[-1])").is_err());
}
```

- [ ] **Step 2: Run and confirm current holes**

```bash
cargo test --test dict_index_nullable --test negative_dim
```

Expected: FAIL because dict index returns `V`, unknown dict methods pass, and negative dimensions are accepted.

- [ ] **Step 3: Implement the rules**

Return `V | nil`; list available methods in unknown-method diagnostics; reject known dimensions `< 1`; keep dynamic dict-key method dispatch only for explicitly dynamic key sets.

- [ ] **Step 4: Verify migrated corpus**

```bash
cargo test --test dict_index_nullable --test negative_dim --test strong_typing --test type_soundness
```

Expected: PASS after call-site migration.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/rules/builtins.rs src/typeck/tensor_rules tests/dict_index_nullable.rs tests/negative_dim.rs
git commit -m "fix: close dict and dimension soundness holes"
```

### Task R2-7: Audit `Any`/`Unknown`/`Error` and add module density lint

**Files:**
- Create: `tests/any_policy.rs`
- Create: `src/typeck/lint/any_density.rs`
- Modify: `src/typeck/mod.rs`
- Test: `tests/any_policy.rs`

**Interfaces:**
- Consumes: 301 `Type::Any` occurrences / 46 files at clean baseline.
- Produces: classification census and per-module `any` density lint.

- [ ] **Step 1: Write failing census and lint tests**

```rust
#[test]
fn any_census_is_complete_and_density_lint_is_configurable() {
    let census = AnyCensus::run("src").unwrap();
    assert_eq!(census.baseline_occurrences(), 301);
    assert_eq!(census.unclassified().len(), 0);
    assert!(lint_module("std/example.mora", 0).iter().any(|d| d.code == "L3002"));
}
```

- [ ] **Step 2: Run and confirm missing audit**

```bash
cargo test --test any_policy any_census_is_complete_and_density_lint_is_configurable
```

Expected: FAIL because no census or density lint exists.

- [ ] **Step 3: Implement classification and lint**

Classify each occurrence as explicit contract or rule gap; forbid new implicit `Type::Any` insertion; reject `Unknown`/`Error` in public signatures and LSP snapshots; read per-module density limits from configuration.

- [ ] **Step 4: Verify**

```bash
cargo test --test any_policy --test strong_typing
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add tests/any_policy.rs src/typeck/lint/any_density.rs src/typeck/mod.rs
git commit -m "feat: audit dynamic type boundaries and add any density lint"
```

### Task R2-8: Close the R2 vertical slice

**Files:**
- Create: `tests/r2_vertical_slice.rs`
- Modify: `tests/test_classification.json`

**Interfaces:**
- Consumes: R2-1 through R2-7.
- Produces: one end-to-end gate for A1–A9.

- [ ] **Step 1: Write the vertical acceptance test**

```rust
#[test]
fn r2_slice_passes_static_numeric_label_dict_and_format_gates() {
    run_probe_manifest("tests/fixtures/defect_probes/manifest.json").unwrap();
    assert!(check("let x = 1e19 as int").is_err());
    assert_eq!(run("'outer: loop { loop { break 'outer } } 7"), 7);
    assert_eq!(infer("d[k]"), Type::Optional(Box::new(Type::Int)));
    assert_eq!(format_source("let x=--1"), format_source("let x = - -1"));
}
```

- [ ] **Step 2: Run and identify remaining gaps**

```bash
cargo test --test r2_vertical_slice -- --nocapture
```

Expected: FAIL until all R2 tasks are integrated.

- [ ] **Step 3: Fix integration gaps without widening scope**

Only modify R2-owned modules and tests; do not start ModuleGraph, macro or LSP work.

- [ ] **Step 4: Verify full focused suite**

```bash
cargo test --test r2_vertical_slice --test defect_probe_gates --test numeric_cast_result --test labeled_loops --test dict_index_nullable --test negative_dim --test any_policy
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add tests/r2_vertical_slice.rs tests/test_classification.json
git commit -m "test: close R2 frontend type system slice"
```

## Phase R3 — Modules, Macros and Advanced Type Semantics

### Task R3-1: Implement compile-time `ModuleGraph` and source providers

**Files:**
- Create: `src/typeck/modules/graph.rs`
- Create: `src/typeck/modules/source.rs`
- Modify: `src/typeck/modules/mod.rs`, `src/pipeline.rs`
- Test: `tests/module_graph.rs`

**Interfaces:**
- Consumes: `SourceProvider`, `ModuleId`, `HirProgram`.
- Produces: `ModuleGraph::{resolve,topological_order,exports}`.

- [ ] **Step 1: Write failing module graph tests**

```rust
#[test]
fn module_graph_rejects_cycles_and_resolves_transitive_exports() {
    assert!(ModuleGraph::from_sources(&[("a", "mod b"), ("b", "mod a")]).is_err());
    let graph = ModuleGraph::from_sources(&[("a", "mod b"), ("b", "pub fn f() -> int { 1 }")]).unwrap();
    assert_eq!(graph.exports("b").unwrap().len(), 1);
}
```

- [ ] **Step 2: Run and confirm the missing graph**

```bash
cargo test --test module_graph module_graph_rejects_cycles_and_resolves_transitive_exports
```

Expected: FAIL because `ModuleGraph` does not exist.

- [ ] **Step 3: Implement graph resolution**

Resolve file, embedded std, virtual and test sources through `SourceProvider`; assign stable `ModuleId`; detect cycles, duplicates, visibility and export signature mismatches; produce deterministic topological order.

- [ ] **Step 4: Verify**

```bash
cargo test --test module_graph --test conformance_matrix
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/modules/graph.rs src/typeck/modules/source.rs src/typeck/modules/mod.rs src/pipeline.rs tests/module_graph.rs
git commit -m "feat: add compile-time module graph"
```

### Task R3-2: Enforce library module HIR top-level rules

**Files:**
- Create: `src/typeck/modules/library_rules.rs`
- Modify: `src/typeck/modules/mod.rs`
- Test: `tests/library_module_rules.rs`

**Interfaces:**
- Consumes: `ModuleGraph`, `HirProgram`.
- Produces: `validate_library_module(&HirProgram) -> Vec<Diagnostic>`.

- [ ] **Step 1: Write failing HIR whitelist tests**

```rust
#[test]
fn library_modules_allow_private_declarations_but_not_top_level_bindings() {
    assert!(validate_library_module(parse_hir("fn hidden() -> int { 1 }")).is_ok());
    assert!(validate_library_module(parse_hir("let x = 1")).is_err());
    assert!(validate_library_module(parse_hir("let mut x = 1")).is_err());
    assert!(validate_library_module(parse_hir("pub let X = 1")).is_ok());
    assert!(validate_library_module(parse_hir("fn main() {}")).is_err());
}
```

- [ ] **Step 2: Run and confirm incomplete rules**

```bash
cargo test --test library_module_rules library_modules_allow_private_declarations_but_not_top_level_bindings
```

Expected: FAIL because `let mut` and non-public constants are not rejected by an HIR whitelist.

- [ ] **Step 3: Implement the whitelist**

Allow private/public declarations and public compile-time constants; reject private `let`/`let mut`, non-public constants and `fn main`; emit clause-linked diagnostics.

- [ ] **Step 4: Verify all library suites**

```bash
cargo test --test library_module_rules --test std_library_module_rules --test std_library_conformance
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/modules/library_rules.rs src/typeck/modules/mod.rs tests/library_module_rules.rs
git commit -m "feat: enforce library module HIR whitelist"
```

### Task R3-3: Implement compile-time hygienic macros

**Files:**
- Create: `src/typeck/macros/{template,expand,hygiene}.rs`
- Modify: `src/typeck/mod.rs`, `src/hir/{clone,scope,span}.rs`
- Test: `tests/macro_hygiene.rs`

**Interfaces:**
- Consumes: Owned HIR macro definitions and calls.
- Produces: `expand_macros(hir: HirProgram, ids: &mut NodeIdGen) -> Result<HirProgram, Vec<Diagnostic>>`.

- [ ] **Step 1: Write failing hygiene tests**

```rust
#[test]
fn macro_expansion_is_hygienic_and_preserves_call_site_backtrace() {
    let expanded = expand_macros(parse_hir("macro m(x) quote(x) end\nlet x = 1\nm(x + 1)")).unwrap();
    assert!(expanded.diagnostics().is_empty());
    assert!(expanded.expansion_table().backtrace().len() >= 2);
    assert!(check("macro m() quote(x) end\nlet x = 1\nm()").is_err());
}
```

- [ ] **Step 2: Run and confirm runtime-only macros**

```bash
cargo test --test macro_hygiene macro_expansion_is_hygienic_and_preserves_call_site_backtrace
```

Expected: FAIL because no compile-time expansion exists.

- [ ] **Step 3: Implement template, gensym and expansion frames**

Represent templates as HIR; substitute parameters; allocate fresh `NodeId`; propagate `MacroScopeSet`; record call-site and definition-site spans; enforce recursion limit.

- [ ] **Step 4: Verify single-track behavior**

```bash
cargo test --test macro_hygiene --test core_architecture_guard
```

Expected: PASS; runtime macro symbols remain absent.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/macros src/typeck/mod.rs src/hir tests/macro_hygiene.rs
git commit -m "feat: add compile-time hygienic macros"
```

### Task R3-4: Remove runtime source compilation, REPL and code values

**Files:**
- Modify: `src/runtime/core.rs`, `src/runtime/vm/{engine,builtins,continuation}.rs`
- Modify: `src/cli/mod.rs`, `src/pipeline.rs`
- Delete: `src/cli/repl.rs`
- Modify: `src/value/display.rs`, `src/value/**`
- Modify: `src/mir/control/{liveness,opt}.rs`, `src/mir/control/codec/**`
- Modify: `src/test_support.rs`
- Test: `tests/runtime_precompiled_only.rs`

**Interfaces:**
- Deletes: `SourceCompiler`, `SourceCompileMode`, `with_source_compiler`, `execute_program_with_compiler`, `run_main_task_with_compiler`, `compile_eval_source`, `compile_repl_chunk`, `Value::Code`, `preserve_globals_at_exit`.
- Produces: runtime APIs that accept only precompiled `ControlProgram`.

- [ ] **Step 1: Write failing removal tests**

```rust
#[test]
fn runtime_has_no_source_compiler_or_dynamic_code_entry() {
    let source = std::fs::read_to_string("src/runtime/core.rs").unwrap();
    assert!(!source.contains("SourceCompiler"));
    assert!(!source.contains("with_source_compiler"));
    assert!(!std::path::Path::new("src/cli/repl.rs").exists());
}
```

- [ ] **Step 2: Run and confirm legacy entry points**

```bash
cargo test --test runtime_precompiled_only runtime_has_no_source_compiler_or_dynamic_code_entry
```

Expected: FAIL because the legacy APIs and REPL still exist.

- [ ] **Step 3: Delete the dynamic path end to end**

Remove compiler closures, eval/REPL builtins, `Value::Code`, `preserve_globals_at_exit` field and branches; update tests and `placeholder_control`; keep only precompiled module execution.

- [ ] **Step 4: Verify runtime and migration ledger**

```bash
cargo test --test runtime_precompiled_only --test frontend_rewrite_test_migration --test conformance_matrix
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/runtime src/cli src/pipeline.rs src/value src/mir/control src/test_support.rs tests/runtime_precompiled_only.rs tests/frontend_rewrite_test_migration.json
git commit -m "refactor: remove runtime source compilation and REPL"
```

### Task R3-5: Complete trait, effect and module advanced semantics

**Files:**
- Create: `src/typeck/rules/{traits,effects}.rs`
- Modify: `src/typeck/core/**`, `src/typeck/modules/**`
- Test: `tests/trait_effect_v2.rs`

**Interfaces:**
- Consumes: bidirectional core, ModuleGraph, effect-row syntax.
- Produces: trait coherence, method resolution, effect-row set unification and residual rows.

- [ ] **Step 1: Write failing advanced semantics tests**

```rust
#[test]
fn trait_coherence_and_effect_rows_are_static() {
    assert!(check("impl T for A {}\nimpl T for A {}").is_err());
    assert_eq!(infer("fn f() -> int io, async { 1 }"), Type::Fn(.., EffectRow::from(["io", "async"])));
    assert!(check("fn f() -> int pure { perform io() }").is_err());
}
```

- [ ] **Step 2: Run and confirm gaps**

```bash
cargo test --test trait_effect_v2 trait_coherence_and_effect_rows_are_static
```

Expected: FAIL until coherence and effect-row checking are unified.

- [ ] **Step 3: Implement domain rules**

Move trait and effect logic into dedicated rule modules; use unordered effect-label sets; forbid effect/type name collisions; preserve cross-module signatures.

- [ ] **Step 4: Verify**

```bash
cargo test --test trait_effect_v2 --test algebraic_effects --test type_soundness
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/rules/traits.rs src/typeck/rules/effects.rs src/typeck/core src/typeck/modules tests/trait_effect_v2.rs
git commit -m "feat: complete trait and effect type semantics"
```

## Phase R4 — AI-native Rules, LSP and Corpus Migration

### Task R4-1: Complete Tensor/DType/Shape/Device rules

**Files:**
- Create: `src/typeck/rules/tensor.rs`
- Modify: `src/typeck/tensor_rules/**`, `src/mir/control/lower/**`
- Test: `tests/tensor_rules_v2.rs`

**Interfaces:**
- Consumes: `TypeckResults` tensor witnesses.
- Produces: static shape/device/dtype checks and typed lowering plans.

- [ ] **Step 1: Write failing tensor rule tests**

```rust
#[test]
fn tensor_rules_reject_negative_dims_and_cross_device_mixing() {
    assert!(check("tensor([1], shape=[-1])").is_err());
    assert!(check("cpu_tensor + cuda_tensor").is_err());
    assert_eq!(infer("matmul(a, b)"), Type::Tensor(..));
}
```

- [ ] **Step 2: Run and confirm remaining tensor gaps**

```bash
cargo test --test tensor_rules_v2 tensor_rules_reject_negative_dims_and_cross_device_mixing
```

Expected: FAIL until all tensor rules consume structured witnesses.

- [ ] **Step 3: Implement the tensor rule owner**

Consolidate shape algebra, dtype/device checks and method resolution under `typeck/rules/tensor.rs`; emit witnesses consumed by lowering; do not move value-layer runtime shape code.

- [ ] **Step 4: Verify tensor and GPU-boundary suites**

```bash
cargo test --test tensor_rules_v2 --test p6_tensor_indexing_and_rope --test p6_dtype_device_generics_and_unpack --test stage3b_tensor_and_static_checks
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/typeck/rules/tensor.rs src/typeck/tensor_rules src/mir/control/lower tests/tensor_rules_v2.rs
git commit -m "feat: complete tensor type rules and lowering witnesses"
```

### Task R4-2: Build read-only LSP analysis snapshots and incremental updates

**Files:**
- Create: `src/lsp/analysis.rs`
- Modify: `src/lsp/document.rs`, `src/lsp/server.rs`, `src/lsp/providers/**`
- Test: `tests/lsp_incremental.rs`, `tests/lsp_no_reparse.rs`

**Interfaces:**
- Consumes: CST reparse, HIR rebuild, partial type analysis.
- Produces: `AnalysisSnapshot { diagnostics, symbols, types, hover, references }`.

- [ ] **Step 1: Write failing LSP determinism tests**

```rust
#[test]
fn did_change_reparses_only_changed_module_and_requests_do_not_retypecheck() {
    let mut doc = CachedDocumentTree::open("a.mora", "let x = 1");
    doc.did_change("b.mora", "let y = 2");
    assert_eq!(doc.parse_calls("a.mora"), 1);
    assert_eq!(doc.typecheck_calls(), 1);
    doc.hover("a.mora", 4);
    assert_eq!(doc.typecheck_calls(), 1);
}
```

- [ ] **Step 2: Run and confirm request-time analysis**

```bash
cargo test --test lsp_incremental did_change_reparses_only_changed_module_and_requests_do_not_retypecheck
```

Expected: FAIL because requests still invoke analysis.

- [ ] **Step 3: Implement snapshot-only providers**

CST updates incrementally; HIR/type analysis rebuilds deterministically; providers read only `AnalysisSnapshot`; rename is scope-aware; coordinates use one conversion entry.

- [ ] **Step 4: Verify LSP suites**

```bash
cargo test --test lsp_incremental --test lsp_no_reparse --test w2_closure_concurrency_and_lsp
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/lsp tests/lsp_incremental.rs tests/lsp_no_reparse.rs
git commit -m "feat: add deterministic read-only LSP analysis"
```

### Task R4-3: Migrate std, examples and conformance to v2

**Files:**
- Modify: `std/**/*.mora`, `examples/**/*.mora`, `tests/conformance/*.mora`
- Modify: `src/migrate/**`
- Create: `src/cli/migrate.rs`
- Test: `tests/corpus_migration.rs`

**Interfaces:**
- Consumes: R0-6 `src/migrate/**` skeleton, old CST and migration rules.
- Produces: migrated `.mora` corpus and residual semantic diagnostics.

- [ ] **Step 1: Write failing corpus tests**

```rust
#[test]
fn all_versioned_mora_files_parse_and_format_idempotently() {
    for path in versioned_mora_files() {
        let source = std::fs::read_to_string(&path).unwrap();
        let parsed = parse_source(&source);
        assert!(parsed.diagnostics().is_empty(), "{path}");
        assert_eq!(format_source(&source), format_source(&format_source(&source)));
    }
}
```

- [ ] **Step 2: Run and confirm old syntax failures**

```bash
cargo test --test corpus_migration all_versioned_mora_files_parse_and_format_idempotently
```

Expected: FAIL on old syntax.

- [ ] **Step 3: Implement and run the mechanical migrator**

Migrate `task`→`fn`, `import/export`→`mod/use/pub`, `assign`→`place = expr`, `@tag`→`#[tag]`, blocks and labels; then fix residual semantics with compiler diagnostics. The mechanical `--` → `//` comment migration for `std/` and `examples/` was already completed in R1-6 per the approved R1-6 amendment; do not duplicate it here.

- [ ] **Step 4: Verify stdout/exit parity and full corpus**

```bash
cargo test --test corpus_migration --test conformance_matrix --test std_library_conformance
cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add std examples tests/conformance src/migrate src/cli/migrate.rs tests/corpus_migration.rs
git commit -m "feat: migrate Mora corpus to frontend v2"
```

### Task R4-4: Migrate normative docs and toolchain documentation

**Files:**
- Modify: `docs/mora-spec.md`, `docs/core-kernel-contract.md`, `docs/influences.md`
- Modify: `docs/std-library-spec.md`, `README.md`, `CHANGELOG.md`
- Modify: `docs/architecture-diagram.md`
- Test: `tests/doc_link_hygiene.rs`, `tests/agent_context_authority.rs`

**Interfaces:**
- Consumes: approved ADR §16 checklist.
- Produces: normative docs matching v2 and R5 target contract.

- [ ] **Step 1: Write failing documentation assertions**

```rust
#[test]
fn docs_do_not_advertise_removed_runtime_features() {
    let spec = include_str!("../../docs/mora-spec.md");
    let influences = include_str!("../../docs/influences.md");
    let readme = include_str!("../../README.md");
    assert!(!spec.contains("mora --repl"));
    assert!(!influences.contains("REPL 驱动开发"));
    assert!(!readme.contains("mora --repl"));
}
```

- [ ] **Step 2: Run and confirm stale docs**

```bash
cargo test --test doc_link_hygiene docs_do_not_advertise_removed_runtime_features
```

Expected: FAIL because REPL and runtime homoiconality are still documented.

- [ ] **Step 3: Update docs without rewriting history**

Apply ADR §16; add new CHANGELOG entries only; update architecture stamp after code verification; keep old ADR status transitions explicit.

- [ ] **Step 4: Verify documentation guards**

```bash
cargo test --test doc_link_hygiene --test agent_context_authority --test readme_code_block_census
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add docs/mora-spec.md docs/core-kernel-contract.md docs/influences.md docs/std-library-spec.md docs/architecture-diagram.md README.md CHANGELOG.md
git commit -m "docs: migrate normative docs to frontend v2"
```

## Phase R5 — Single Cutover, Bytecode v7 and Guard Retirement

### Task R5-1: Upgrade bytecode to v7 and synchronize both version constants

**Files:**
- Modify: `src/mir/control/codec/{mod,encode,decode}.rs`
- Modify: `tests/core_architecture_guard.rs`
- Modify: `tests/p6_struct_layout_and_result.rs`
- Create: `tests/bytecode_v7.rs`

**Interfaces:**
- Produces: `BYTECODE_VERSION = 7` in codec and guard; v6 rejection fixture; v7 round-trip.

- [ ] **Step 1: Write failing v7 tests**

```rust
#[test]
fn v7_roundtrips_and_v6_is_rejected_before_decode() {
    let bytes = encode_package(&sample_program()).unwrap();
    assert_eq!(&bytes[8..10], &7u16.to_le_bytes());
    assert!(decode_package(&sample_v6_bytes()).is_err());
}
```

- [ ] **Step 2: Run and confirm v6**

```bash
cargo test --test bytecode_v7 v7_roundtrips_and_v6_is_rejected_before_decode
```

Expected: FAIL because the current version is 6.

- [ ] **Step 3: Upgrade the wire format and both constants**

Add typed conclusion payload fields required by lowering; update checksum/layout; set codec and guard constants to 7; add a consistency assertion; migrate v6-specific tests.

- [ ] **Step 4: Verify codec, bundle and execution**

```bash
cargo test --test bytecode_v7 --test p6_struct_layout_and_result --test w4_mora_build_single_binary --test core_architecture_guard
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/mir/control/codec tests/core_architecture_guard.rs tests/p6_struct_layout_and_result.rs tests/bytecode_v7.rs
git commit -m "feat: upgrade bytecode to v7"
```

### Task R5-2: Perform the single production cutover and delete the old stack

**Files:**
- Modify: `src/pipeline.rs`, `src/lib.rs`, `src/cli/mod.rs`
- Delete: old lexer/parser/typeck/formatter/runtime macro paths listed in ADR §16
- Modify: `tests/core_architecture_guard.rs`
- Test: `tests/cutover_v2.rs`

**Interfaces:**
- Produces: one production pipeline: source provider → ModuleGraph → CST → HIR → macros → typeck → typed results → lowering → v7 → runtime.

- [ ] **Step 1: Write failing cutover tests**

```rust
#[test]
fn only_v2_pipeline_entrypoints_remain() {
    assert!(!std::path::Path::new("src/cli/repl.rs").exists());
    assert!(!source_contains("src", "SourceCompiler"));
    assert!(!source_contains("src", "Value::Code"));
    assert!(compile_source("let x = 1").is_ok());
}
```

- [ ] **Step 2: Run and confirm old entry points**

```bash
cargo test --test cutover_v2 only_v2_pipeline_entrypoints_remain
```

Expected: FAIL until old paths are deleted.

- [ ] **Step 3: Switch the pipeline and delete old implementations**

Wire the v2 modules into `pipeline`; remove old lexer/parser/typeck/formatter/runtime macro code; update all call sites; keep no compatibility branch.

- [ ] **Step 4: Verify full suite and examples**

```bash
cargo test --all-targets -j 2 --no-fail-fast
cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
cargo run --bin mora -- examples/ai_compute_dag_and_autograd.mora
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src tests docs/core-kernel-contract.md docs/architecture-diagram.md
git commit -m "refactor: cut over to frontend v2 pipeline"
```

### Task R5-3: Retire the phase mechanism and rewrite guards as structural assertions

**Files:**
- Modify: `tests/core_architecture_guard.rs`
- Modify: `docs/core-kernel-contract.md`
- Test: `tests/core_architecture_guard.rs`

**Interfaces:**
- Deletes: `CURRENT_PHASE`, `ALLOW`, `CUTOVER_COMPLETE`, phase-specific tests.
- Produces: permanent structural guards for dependencies, typed results, macros, runtime precompiled-only, v7 and old-stack deletion.

- [ ] **Step 1: Write failing structural guard tests**

```rust
#[test]
fn frontend_v2_structural_invariants_hold_without_phase_state() {
    assert!(!source_contains("tests/core_architecture_guard.rs", "CURRENT_PHASE"));
    assert!(!source_contains("tests/core_architecture_guard.rs", "CUTOVER_COMPLETE"));
    assert_eq!(bytecode_version_in_codec(), bytecode_version_in_guard());
    assert!(dependency_edges_are_clean());
}
```

- [ ] **Step 2: Run and confirm phase constants remain**

```bash
cargo test --test core_architecture_guard frontend_v2_structural_invariants_hold_without_phase_state
```

Expected: FAIL because phase constants still exist.

- [ ] **Step 3: Remove phase scaffolding and retain structural assertions**

Apply the R0 preflight checklist; delete ALLOW machinery; keep dependency, ownership, bytecode, no-dynamic-code and deletion-ledger assertions; update contract text.

- [ ] **Step 4: Verify guard and authority suites**

```bash
cargo test --test core_architecture_guard --test agent_context_authority --test doc_link_hygiene
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add tests/core_architecture_guard.rs docs/core-kernel-contract.md
git commit -m "refactor: retire cutover phase scaffolding"
```

### Task R5-4: Run full acceptance, performance and documentation gates

**Files:**
- Modify: `docs/frontend-type-system-rewrite-migration-plan.md`
- Modify: `docs/architecture-diagram.md`
- Test: all targets

**Interfaces:**
- Consumes: R0–R5 deliverables.
- Produces: A1–A12 acceptance record and updated architecture commit stamp.

- [ ] **Step 0: Squash R5 preparation commits into one atomic cutover commit**

```bash
git rebase -i HEAD~3
```

Combine R5-1, R5-2 and R5-3 into one commit containing new-stack wiring, old-stack deletion, bytecode v7, guard rewrite, phase retirement, contract text and architecture stamp. Resolve conflicts without dropping any structural assertion.

- [ ] **Step 1: Run full tests**

```bash
cargo test --all-targets -j 2 --no-fail-fast
```

Expected: exit 0; no failed tests; test-count delta matches `tests/frontend_rewrite_test_migration.json`.

- [ ] **Step 2: Run formatting, clippy and architecture guards**

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority
```

Expected: all exit 0.

- [ ] **Step 3: Run performance baseline**

```bash
cargo build --release --bin mora
cargo test --all-targets -j 2 --no-fail-fast
```

Expected: release wall ≤ 60.506s, peak working set ≤ 3,521,970,176 bytes, full-test wall ≤ 517.108s on the pinned environment.

- [ ] **Step 4: Run flagship examples**

```bash
cargo run --bin mora -- examples/llm_train_and_serve_e2e.mora
cargo run --bin mora -- examples/ai_compute_dag_and_autograd.mora
cargo run --bin mora -- examples/cloud_http_https_mcp.mora
cargo run --bin mora -- examples/ml_weights_safetensors_gguf.mora
```

Expected: all exit 0 with existing semantic assertions passing.

- [ ] **Step 5: Update acceptance record and architecture stamp**

Mark A1–A12 with evidence paths; set `docs/architecture-diagram.md` `Last verified commit` to the cutover commit; record any platform-gated probes.

- [ ] **Step 6: Commit**

```bash
git add docs/frontend-type-system-rewrite-migration-plan.md docs/architecture-diagram.md
git commit -m "docs: record frontend v2 acceptance"
```

### Task 61: Establish the plan-driven task gate

**Gate Profile:** pre-R4-4

**Files:**
- Create: `scripts/plan_task_gate.ps1`
- Create: `tests/plan_task_gate.rs`
- Modify: `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md`
- Modify: `tests/test_classification.json`
- Modify: `tests/frontend_rewrite_test_migration.json`
- Modify: `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: this implementation plan, a task report, a review verdict, and an execution worktree.
- Produces: a fail-closed structural and full-mode gate with phase-aware architecture commands, worktree-controlled Git/Cargo execution, strict completion-token validation, ignored logging, and A10-registered Contract tests.

- [ ] **Step 1: Add failing Contract tests**
- [ ] **Step 2: Implement plan/report validation and phase-aware command selection**
- [ ] **Step 3: Enforce worktree CWD and clean-worktree logging invariants**
- [ ] **Step 4: Register tests in A10 and run focused/full verification**
- [ ] **Step 5: Commit only the Task 61 files and this plan amendment**

## Plan Self-Review

- Spec coverage: R0 covers baseline/probes/ledger/guard preflight; R1 covers CST/HIR/diagnostics/formatter; R2 covers bidirectional typing, typed results, lowering, numeric, labels, dict/dimensions and Any policy; R3 covers ModuleGraph, library rules, macros, dynamic-code removal and advanced semantics; R4 covers Tensor, LSP, corpus and docs; R5 covers v7, cutover, phase retirement and acceptance.
- Placeholder scan: no TBD/TODO; every task names files, interfaces, failing test, implementation and verification.
- Type consistency: `TypeckResults` is always `common::TypeckResults`; `lower_typed` always takes `&TypedHirProgram` and `&TypeckResults`; `SourceCompiler`, `Value::Code` and `preserve_globals_at_exit` are deletion-only symbols.
- Execution boundary: this plan does not authorize implementation or git mutations; execute only after the user chooses an execution mode and an isolated worktree.
