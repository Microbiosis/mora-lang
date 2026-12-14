# Mora Frontend & Type System Rewrite — Phase 6 (Bidirectional Core, `TypeArena`/`TypeId`, `SymbolId`, `Any` Closure & Error Alignment) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make `src/typeck/core` Mora's single production bidirectional type checker over `HirProgram` + `TypeArena` (`TypeId`) + `SymbolTable` (`SymbolId`), delete `src/typeck/hir_hm/` completely, drive `SymbolId` end-to-end from symbol tables through lowering and bytecode into the VM, close all 122 `any_census.json` `rule_gap` entries and wire `L3002` into CLI/pipeline, and resolve the ADR §4.2 `ModuleParseError` naming mismatch.

**Architecture:** Extend `src/common/types/arena.rs` with full ID interning (`TypeId`, `ShapeId`, `DeviceId`, `EffectRowId`, `NominalId`) and `src/common/ids.rs` with a neutral `SymbolTable` (`SymbolId`). Intern solver state (`src/typeck/solver/**`) and neutral conclusions (`src/common/results.rs::TypeckResults<K>`) on those IDs. Move pure shared rules (`branch`, `type_util`, effect-row fixed-point) out of `hir_hm` into `core` / `rules/effects`, complete `src/typeck/core/**` across all 26 `HirExprKind` and 30 `HirStmtKind` variants with real bidirectional `check(expected)` / `infer()` + multi-error recovery, then cut over `elaborate.rs`, `modules/hir.rs`, `PRODUCER_CENSUS`, and all tests in one atomic slice while deleting `src/typeck/hir_hm/`. Replace `mir::control::ir::SymId`/`SymbolTable` and raw IR symbol strings with `common::ids::{SymbolId, SymbolTable}` through lowering, codec, and VM. Close every `rule_gap` entry with real polymorphic/static rules (zero reclassification dodges), wire `L3002` through `pipeline` into CLI/LSP, and align `ModuleParseError`.

**Tech Stack:** Rust stable, edition 2024, zero external Cargo dependencies, existing Red-Green CST, Owned HIR, `common::TypeckResults<K>`, `ControlProgram` SSA IR, `MORABC02` codec, and stackful VM.

## Global Constraints

- Normative contracts: `AGENTS.md`, `docs/decisions/frontend-type-system-rewrite.md` (`ADR-frontend-type-system-rewrite`, Accepted), `docs/decisions/agent-context-authority.md` (`ADR-agent-context-authority`, Accepted), `docs/core-kernel-contract.md`, `docs/mora-spec.md`.
- Anchor commit for this plan: `088dc9878dd74d3cab2307a75c1886a03b647d48` on `main` (311 test blocks / 2787 passed / 0 failed / 2 ignored; A10 ledger `2173 - 34 + 648 = 2787`).
- **Route A (non-negotiable):** `src/typeck/core` becomes the single production type checker. `src/typeck/hir_hm` is deleted on cutover — no compatibility facade, no dual-track entry point, no shim delegating `core` to `hir_hm` (`AGENTS.md` §0, ADR §13.1 #7).
- **12-layer dependency allowlist (ADR §3.1, enforced by `tests/core_architecture_guard.rs:444-475`):**
  - `common` → `common` only.
  - `typeck` → `typeck`, `hir`, `common` (never `error`, `macro`, `mir`, `runtime`).
  - `mir` → `mir`, `common`.
  - `mir/lower` → `mir/lower`, `hir`, `common`, `mir` (0 references to `crate::typeck`).
  - `runtime` → `runtime`, `common`, `error`, `mir` (never `mir/lower`, `hir`, `typeck`, `syntax`).
  - `app` (`src/main.rs`, `src/cli/**`) → `app`, `common`, `error`, `lsp`, `pipeline`, `runtime` (never `typeck` directly; CLI options for `L3002` MUST route through `src/pipeline.rs`).
- **File size budgets (`tests/core_architecture_guard.rs:69-155, 2227-2287`):**
  - Every file in `src/{syntax,hir,typeck,mir,common}/**` MUST stay `<= 2000` effective (non-blank) lines.
  - Every file in `src/runtime/**` MUST stay `<= RUNTIME_BASELINE` (only shrink, never grow; no unregistered new files under `src/runtime/`). Critical current headrooms measured at `088dc98`: `engine.rs` 3813/3982 (+169), `builtins.rs` 5399/5462 (+63), `mod.rs` 157/205 (+48), `continuation.rs` 828/852 (+24), `core.rs` 390/400 (+10), **`value_ops/pattern.rs` 256/256 (+0 headroom)**.
- **Public API & dead-code census (`tests/pub_fn_zero_ref_census.rs:194-277`):**
  - `#[allow(dead_code)]` MUST stay strictly `0` across `src/`.
  - Prefer `pub(crate)` / `pub(super)` / private visibility for internal checker helpers so unique `pub fn` count stays within `[250, 800]` (currently ~791) and zero-reference `pub fn` count stays within `[20, 60]`. Preserve `TypeEnv::{enter_scope, exit_scope}` (`src/typeck/solver/env.rs:63,68`) and `TypeError::from_span_with_detail` (`src/common/type_error.rs:69`).
- **Single-source-of-truth guards (`tests/core_architecture_guard.rs:157-195, 2079-2220`):**
  - `DATA_MODEL_TYPES` (`pub enum Type {`, `pub enum ShapeType {`, `pub enum DeviceType {`, `pub enum EffectRow {`, `pub struct TypeHint(`) remain uniquely defined in `src/common/`.
  - `SOLVER_FUNCTIONS` (`fn unify(`, `fn generalize(`, `fn dims_equiv(`) remain uniquely defined once each (not duplicated in `core`).
  - `SHAPE_ALGEBRA_HOME` (`src/typeck/tensor_rules/`) remains sole owner of type-level shape algebra; `src/runtime/compute_dag.rs` remains sole owner of value-level shape functions.
- **Locked signatures (`docs/core-kernel-contract.md:54-70`, `tests/core_architecture_guard.rs:244-332`):**
  - `parse_hir`, `HirLowerError`, `elaborate`, `elaborate_for_lsp`, `lower_typed`, `CompiledProgram`, `compile_source`, `check_source`, `verify_program`, `encode_package`, `decode_package` keep their exact locked signatures unless an ADR amendment is explicitly approved.
- **TDD & Audit discipline:**
  - Every slice writes its failing test first, verifies the failure, implements the complete rule/change, updates `src/typeck/lint/any_census.json` (whenever any tracked line/count shifts), updates `tests/test_classification.json` and `tests/frontend_rewrite_test_migration.{json,rs}` (A10 ledger) for every added/migrated `#[test]`, and passes `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, focused guards, and full tests before committing.
  - All temporary test files use `crate::test_support::{TempDir, TempFile}` exclusively.
  - No `unwrap()` in production code; use `expect("meaningful message")`.

---

## 1. Gap Inventory (Evidence-Based at `088dc98`)

### 1.1 High-Level ADR-to-Tree Gap Matrix

| Gap ID | ADR Clause | Normative Requirement | Current Tree Evidence (`file:line`) | Required Change |
|---|---|---|---|---|
| **D3** | ADR §6.1 (`docs/decisions/frontend-type-system-rewrite.md:213-216`), §13.1 #7 (`:419`) | Bidirectional `check(expected)` / `infer()` + HM generalization as single production checker; no dual-track | `src/typeck/elaborate.rs:44,57,86,154,179` and `src/typeck/modules/hir.rs:275` call `hir_hm::infer_program_*` / `infer_module` (inference-only, 16 files / ~9,800 eff lines). `src/typeck/core/**` (5 prod files / 1,421 eff lines) has **0 production callers** and covers 12/26 `HirExprKind` and 7/30 `HirStmtKind`; `core/{mod,check,infer}.rs` still imports helpers from `hir_hm` (`core/mod.rs:23`, `core/check.rs:6`, `core/infer.rs:6`). | Complete `typeck::core` over all 26 `HirExprKind` and 30 `HirStmtKind` with true bidirectional checking, multi-error recovery, explicit-`any` boundary, and full side-table emission; move pure shared rules out of `hir_hm`; switch `elaborate.rs` and `modules/hir.rs` to `core`; delete `src/typeck/hir_hm/` and guard its absence. |
| **D3'** | ADR §4.1 (`:149`), §6.2 (`:220-222`) | Solver, conclusion side tables, and caches internally use `TypeArena`-interned `TypeId`; shapes, devices, effect rows, and nominals referenced by stable IDs | `src/common/types/arena.rs:9-48` defines `TypeId(u32)` and `TypeArena` (types only; no `ShapeId`/`DeviceId`/`EffectRowId`/`NominalId`), with **0 production callers**. `src/common/results.rs:489-530` stores owned `Type`, `EffectRow`, `ShapeType`, `DeviceType` in all 17 tables. `src/typeck/solver/{mod,unify,env}.rs` stores/clones owned `Type` directly (`unify.rs:15-23`, `env.rs:11-17`). | Extend `TypeArena` with `ShapeId`/`DeviceId`/`EffectRowId`/`NominalId`; store `TypeArena` + ID-valued side tables inside `common::TypeckResults<K>`; intern `HMInference`/`Substitution`/`TypeEnv` via `TypeArena`; make `mir/control/lower` consume IDs with arena resolution. |
| **D4** | ADR §4.1 (`:150`) | `SymbolId` is the stable identity in symbol tables; runtime bytecode consumes only symbol IDs | `src/common/ids.rs:72` defines `SymbolId(u32)` with **0 production callers**. `src/typeck/mod.rs:50` has an unused legacy `SymbolTable(Vec<HashMap<String, Type>>)`. `src/mir/control/ir/mod.rs:26,54` defines a separate `SymId(pub u32)` + `SymbolTable`. `GlobalMeta.name` (`ir/mod.rs:392`) and `CompiledPattern` (`ir/mod.rs:441-460`) still carry raw `String` symbol names in IR/codec (`codec/encode.rs:1288`) and VM (`vm/engine.rs:382,1093,1320`, `vm/mod.rs:64,83,98`, `vm/value_ops/pattern.rs:108-220`). | Add neutral `SymbolTable` (`SymbolId`) to `src/common/ids.rs`; remove legacy `typeck::SymbolTable`; use `SymbolId` in `typeck::solver::env`, `typeck::core::env`, and `TypeckResults`; replace `mir::control::ir::SymId`/`SymbolTable` with `common::ids::{SymbolId, SymbolTable}` across IR/lower/opt/liveness/codec/VM; eliminate raw `String` symbol fields in `GlobalMeta`/`CompiledPattern` (see Open Decision **OD-2**). |
| **D5** | ADR §6.3 (`:226-230`), §13.1 #3 (`:415`) | `any` explicit only; no silent fallback to `any` on missing rules; configurable per-module `any` density lint (`L3002`) | `src/typeck/lint/any_census.json` has **122 `rule_gap` entries** (124 occurrences) across 24 files; `tests/any_policy.rs:196` asserts `counts[RuleGap] > 0`. `AnyDensityConfig` (`src/typeck/lint/any_density.rs:416-475`) has **0 production callers** in `src/pipeline.rs` or `src/main.rs`. | Close all 122 `rule_gap` entries (124 occurrences) with real static/polymorphic rules (no reclassification dodge); flip `any_policy.rs` guard to assert `rule_gap == 0`; wire `L3002` into `elaborate` / `pipeline` / CLI `--any-density-config` / LSP (see Open Decision **OD-3**). |
| **D6** | ADR §4.2 (`:160`) | Neutral compiler error set includes `ModuleParseError` retaining structured `Diagnostic`/`SourceSpan`; `PipelineError` aggregates neutral domain errors | `src/typeck/modules/error.rs:7` names `ModuleError`; `src/typeck/modules/graph.rs:53,79` names `ModuleSyntaxError` / `ModuleGraphError`. `src/pipeline.rs:138` flattens syntax errors into `PipelineError::Syntax(String)`. `src/typeck/core/mod.rs:35` `CoreError` uses legacy point-only `Span` instead of neutral `Diagnostic` / `SourceSpan`. | Align `ModuleParseError` per Open Decision **OD-1** (recommended: rename `ModuleSyntaxError` → `ModuleParseError` carrying `Diagnostic`/`SourceSpan`, retain structured span through `ModuleGraphError` and `PipelineError`); project `core::CoreError` to neutral `Diagnostic` + `TypeError`. |

### 1.2 HIR Coverage Inventory (`HirExprKind` & `HirStmtKind`): `core` vs `hir_hm`

All 26 `HirExprKind` variants are defined at `src/hir/node.rs:294-396`; all 30 `HirStmtKind` variants at `src/hir/node.rs:402-533`.

#### Expressions (`HirExprKind`, 26 variants)

| # | Variant (`src/hir/node.rs`) | `hir_hm` Owner (`file:line`) | Current `core` (`file:line`) | Phase 6 Target in `core` (Bidirectional Semantics) | Target Slice |
|---|---|---|---|---|---|
| 1 | `Literal` (`:295`) | `hir_hm/expr/mod.rs:36` | `core/check.rs:61`, `core/infer.rs:44` | `check`: push expected into `nil`/numeric literals; `infer`: `literal_type` + constant conclusion | P6-6 |
| 2 | `Variable` (`:296`) | `hir_hm/expr/mod.rs:37,152` | `core/check.rs:65`, `core/infer.rs:45` | Add `Enum::Variant` unit-constructor lookup, builtin value lookup, `active_const_params` / `active_dtype_witnesses`, `ForAll` instantiation | P6-6 |
| 3 | `Binary` (`:297`) | `hir_hm/expr/mod.rs:38,540-600` | `core/check.rs:138`, `core/infer.rs:68,160` | Add `rules::tensor::{tensor_binary_rule, tensor_matmul_rule, list_binary_broadcast}`, trait operator overloads (`Add`/`Sub`/`Mul`/`Div`/`Mod`), deferred `pending_numerics` | P6-6 |
| 4 | `Call` (`:302`) | `hir_hm/expr/mod.rs:41`, `expr/call.rs:13-1183`, `expr/builtin.rs:1-340` | `core/check.rs:126`, `core/infer.rs:54,247` (partial: no `GenericName`/`Method`/`Builtin`, no `named_args`, no defaults, no struct/enum ctors) | Full `HirCallee` (all 6 variants), named/default arg alignment, struct/enum constructors, `Tensor::*` / `DynTensor::pack`, builtin & AD/resource rules, bidirectional arg checking + return checking | P6-7 |
| 5 | `MethodCall` (`:307`) | `hir_hm/expr/mod.rs:61`, `method_dispatch.rs:1-1612` | Missing (`core/check.rs:143`, `core/infer.rs:71`) | Unified dispatch chain (inherent → trait impl → trait default → `TraitMethodTable` → `builtin_methods` → module → `ext_methods` → `net_methods` → `tensor_rules` → `kernel` launch), recording `MethodResolution`, `TraitResolution`, `CastConclusion` | P6-7 |
| 6 | `Closure` (`:313`) | `hir_hm/expr/mod.rs:74`, `expr/control.rs` | `core/check.rs:131`, `core/infer.rs:59,326` (no `check` param push, no defaults, no explicit type params) | **True bidirectional lambda checking**: when `check(Closure, Arrow(p, r, eff))`, push `p` into unannotated params and `check_stmt(body, r)`; support defaults, explicit `type_params`, effect inference | P6-8 |
| 7 | `Match` (`:318`) | `hir_hm/expr/mod.rs:88`, `pattern.rs:1-541` | Missing | `check`: push `expected` into every arm body; `infer`: join arm types via `branch::decide_branch_join`; pattern binding & exhaustiveness/variant-arity check | P6-8 |
| 8 | `Unpack` (`:324`) | `hir_hm/expr/mod.rs:89`, `expr/unpack.rs:1-946` | Missing | Foundation #4 existential elimination (`DynTensor` → Skolem `D#uN`/`Dev#uN`/`S#uN`), 4-channel Skolem escape check, `check` pushes `expected` into `body` & `else_branch` | P6-9 |
| 9 | `If` (`:329`) | `hir_hm/expr/mod.rs:50` | `core/check.rs:110`, `core/infer.rs:49,107` | Retain bidirectional branch push & `nil` narrowing from `core/branch.rs`; record condition/branch nodes | P6-6 |
| 10 | `Or` (`:334`) | `hir_hm/expr/mod.rs:81` | `core/check.rs:138`, `core/infer.rs:65` | Bool operands & result (matching `hir_hm` bool-constraint semantics) | P6-6 |
| 11 | `And` (`:338`) | `hir_hm/expr/mod.rs:81` | `core/check.rs:138`, `core/infer.rs:65` | Bool operands & result | P6-6 |
| 12 | `List` (`:342`) | `hir_hm/expr/mod.rs:55` | `core/check.rs:70`, `core/infer.rs:46,78` | `check`: push element type; `infer`: homogeneous element unification + numeric/tensor promotion (`rules::tensor::promote_list_elem` using `DynTensor` on heterogeneous tensors) | P6-6 |
| 13 | `Dict` (`:344`) | `hir_hm/expr/mod.rs:56` | `core/check.rs:83`, `core/infer.rs:47,86` | `check`: push key/value types; `infer`: key/value unification + `rules::builtins` | P6-6 |
| 14 | `Tuple` (`:346`) | `hir_hm/expr/mod.rs:57` | `core/check.rs:97`, `core/infer.rs:48,99` | Retain bidirectional element check; record all children | P6-6 |
| 15 | `Index` (`:348`) | `hir_hm/expr/mod.rs:58` | Missing | `list[int] -> T`, `dict[K] -> V | nil` (`rules::builtins::dict_index_type`), `string[int] -> char`, `bytes[int] -> u8`, `tuple[const_i] -> Ti` | P6-6 |
| 16 | `Field` (`:353`) | `hir_hm/expr/mod.rs:59` | Missing | Struct layout lookup with generic arg substitution; records `MethodResolution { member: Field, .. }` | P6-6 |
| 17 | `DynTrait` (`:357`) | `hir_hm/expr/mod.rs:134`, `diagnostics.rs:7-45` | Missing | Validate `impl Trait for T`, record `CastConclusion { kind: DynTrait, .. }`, return `Type::TraitObject` | P6-6 |
| 18 | `NumericCast` (`:363`) | `hir_hm/expr/mod.rs:103-133` | Missing | Delegate to `rules::numeric::{as_plan, result_type}`, record `CastConclusion { kind: As, plan: Some(plan) }`, `check` constrains against expected | P6-6 |
| 19 | `TensorSlice` (`:367`) | `hir_hm/expr/mod.rs:143` | Missing | Delegate tensor slicing to `rules::tensor::tensor_slice_rule`, list/string/bytes slice to receiver-preserving rule | P6-6 |
| 20 | `Try` (`:371`) | `hir_hm/expr/mod.rs:102` | Missing | Unwrap `Result<T, E>` / `T | nil` / nominal `Result`/`Option`, check enclosing return compatibility, `check` pushes `expected` into `Ok` payload | P6-8 |
| 21 | `Perform` (`:374`) | `hir_hm/expr/mod.rs:95`, `expr/control.rs:69` | Missing | Check effect signature arity & parameter types via `check_expr`, return declared result type | P6-8 |
| 22 | `Handle` (`:378`) | `hir_hm/expr/mod.rs:96` | Missing | `check`: push `expected` into `body`; bind `k_param` (`resume: fn(Res) -> BodyTy`) and handler args from `EffectSignature` | P6-8 |
| 23 | `Quasiquote` (`:384`) | `hir_hm/expr/mod.rs:145` | Missing | Check template segments (unexpanded compile-time macro template bodies), produce `Type::String` | P6-6 |
| 24 | `Pipe` (`:387`) | `hir_hm/expr/mod.rs:144` | Missing | Infer `left`, pipe into `right` (named callee as first arg, or callable value application), `check` constrains result | P6-6 |
| 25 | `Spawn` (`:391`) | `hir_hm/expr/mod.rs:94`, `expr/control.rs:10-63` | Missing | Check all 3 `HirSpawnTarget` forms (`Call`, `MethodCall`, `Expr`), record method resolution on `spawn_id`, return `TaskHandle<T>`; `check` unwraps `TaskHandle<expected_T>` | P6-8 |
| 26 | `Block` (`:395`) | `hir_hm/expr/mod.rs:146` | `core/check.rs:137`, `core/infer.rs:64` | Retain bidirectional `check_stmt` / `infer_stmt` | P6-6 |

#### Statements (`HirStmtKind`, 30 variants)

| # | Variants (`src/hir/node.rs:402-533`) | `hir_hm` Owner (`src/typeck/hir_hm/stmt.rs`) | Current `core` (`src/typeck/core/{check,infer}.rs`) | Target Slice |
|---|---|---|---|---|
| 1–7 | `Block`, `Let`, `Assign`, `FnDef`, `Return`, `Public`, `Expr` | `stmt.rs:11-45` | Partial in `core/check.rs:171-211`, `core/infer.rs:364-602` (missing `let` `init_body` + mutability + binding recording; missing `Assign` mutability & place field/index checking; missing `FnDef` const/dtype/device generics, defaults, effect row) | P6-5, P6-9 |
| 8–11 | `Loop`, `While`, `Break`, `Continue` | `stmt.rs:36-42,232-233` | Missing | P6-9 |
| 12–16 | `StructDef`, `EnumDef`, `TypeAlias`, `TraitDef`, `ImplDef` | `stmt.rs:32-33,48-131,225-226,580-750` + `prescan.rs` + `signature.rs` | Missing | P6-5, P6-9 |
| 17–19 | `KernelDef`, `MacroDef`, `EffectSig` | `stmt.rs:132-183,229` | Missing (`KernelDef` delegates to `typeck::kernel::check_kernel_def`) | P6-5, P6-9 |
| 20–30 | `NoGrad`, `Defer`, `Module`, `Use`, `Parallel`, `Worker`, `Transaction`, `Eval`, `Aggregate`, `Commit`, `Rollback`, `Select` | `stmt.rs:184-233` | Missing (`Select` checks recv/send/timeout/default arms in `control.rs`) | P6-8, P6-9 |

### 1.3 Domain-Rule Owners (`src/typeck/rules/**` & Supporting Tables)

| Domain (ADR §6.1) | Current Owner File(s) | Status | Phase 6 Action |
|---|---|---|---|
| `solver` | `src/typeck/solver/{mod,unify,generalize,env,error,row,util}.rs` | Production, uses cloned `Type` | Keep sole owner of `unify`/`generalize`/row/omega delegation; wire `TypeArena` (`TypeId`/`ShapeId`/`DeviceId`/`EffectRowId`) + `SymbolId` (Slice P6-3). |
| `numeric` | `src/typeck/rules/numeric.rs`, `src/common/numeric_cast.rs` | Production (`as_plan`, `fold_constant`, `L3001`) | Keep sole owner; close `numeric_cast.rs:136` `rule_gap` (Slice P6-15). |
| `tensor` | `src/typeck/rules/tensor.rs`, `src/typeck/tensor_rules/{mod,assoc,container,dim,elementwise,matmul,method,rule,shared}.rs` | Production (`SHAPE_ALGEBRA_HOME`) | Keep sole owner; update `emit_lowering_plan` for `TypeId`/`ShapeId`/`DeviceId` (Slice P6-2); close 8 `rule_gap`s (Slice P6-16). |
| `effects` | `src/typeck/rules/effects.rs` (pure set/collision) + **split** with `src/typeck/hir_hm/effect_row.rs` (1732 eff lines fixed-point) | Split across `rules/effects` and `hir_hm` | Consolidate into `src/typeck/rules/effects/{mod,row,fixed_point,receiver}.rs` as the single owner (Slice P6-4). |
| `traits` | `src/typeck/rules/{traits,trait_coherence}.rs`, `src/typeck/trait_methods/mod.rs` | Production | Keep sole owner; close 5 `trait_methods` `rule_gap`s (Slice P6-15). |
| `modules` | `src/typeck/modules/{mod,graph,hir,library_rules,source,error}.rs` | Production (`hir.rs:275` calls `hir_hm::infer_module`) | Switch `hir.rs:275` to `core::check_module` (Slice P6-11); close 9 `rule_gap`s (Slice P6-15); align `ModuleParseError` (Slice P6-19). |
| `builtins` | `src/typeck/rules/builtins.rs`, `src/common/builtins/tables.rs`, `src/typeck/{methods,builtin_methods,ext_methods,net_methods}/**` | Production | Keep single owner; eliminate duplicate `Type::Any` placeholders in `tables.rs` & `methods/registry/methods.rs` (Slices P6-16, P6-17). |
| `kernel` | `src/typeck/kernel/mod.rs` | Production | Keep sole owner; invoke from `core/stmt.rs` & `core/method_dispatch.rs` (Slices P6-7, P6-9). |

### 1.4 `TypeckResults` Table Shape & Lowering Consumption

Current `src/common/results.rs:489-530` declares 17 tables (all storing owned `Type`/`EffectRow`/`String`):

| Category | Table Name | Current Value / Key Type | Target Interned Representation (Slice P6-2) | Lowering Consumer (`src/mir/control/lower/`) |
|---|---|---|---|---|
| Container | *(new fields)* | *(none)* | `arena: TypeArena`, `symbols: SymbolTable` | All lowering checks resolve via `results.resolve_type(id)` / `results.resolve_symbol(sym)` |
| `node_tables` | `expr_types` | `Type` | `TypeId` | `state.rs:94,175`, `expr.rs:577,1260`, `tensor.rs:63,70` |
| `node_tables` | `bindings` | `Type` | `TypeId` | `hir/typed.rs:406` (LSP snapshot), `elaborate.rs:537,575` |
| `node_tables` | `expr_effects` | `EffectRow` | `EffectRowId` | `state.rs:160` |
| `node_tables` | `method_resolutions` | `MethodResolution { receiver: Type, method: String, .. }` | `MethodResolution { receiver: TypeId, method: SymbolId, .. }` | `state.rs:180,343`, `expr.rs:135,1200` |
| `node_tables` | `trait_resolutions` | `TraitResolution { receiver: Type, trait_name: String, method: String, .. }` | `TraitResolution { receiver: TypeId, trait_name: SymbolId, method: SymbolId, .. }` | `state.rs:234,250` |
| `node_tables` | `cast_conclusions` | `CastConclusion { source: Type, target: Type, .. }` | `CastConclusion { source: TypeId, target: TypeId, .. }` | `state.rs:141,261,372`, `expr.rs` |
| `node_tables` | `constant_conclusions` | `ConstantConclusion { value, ty: Type }` | `ConstantConclusion { value, ty: TypeId }` | `state.rs:149`, `expr.rs:576` |
| `node_tables` | `tensor_witnesses` | `TensorWitness { dtype: Type, shape: ShapeType, device: DeviceType }` | `TensorWitness { dtype: TypeId, shape: ShapeId, device: DeviceId }` | `tensor.rs:38,52` |
| `node_tables` | `tensor_lowering_plans` | `TensorLoweringPlan { operation, result, operands: Option<(Type, Type)> }` | `TensorLoweringPlan { operation, result, operands: Option<(TypeId, TypeId)> }` | `tensor.rs:56` |
| `node_tables` | `macro_provenance` | `MacroProvenance` | `MacroProvenance` (unchanged `SourceSpan`) | Diagnostic/LSP mapping |
| `node_tables` | `module_exports` | `ModuleExportConclusion<K> { node, names: Vec<String>, kind }` | `ModuleExportConclusion<K> { node, names: Vec<SymbolId>, kind }` | Export checks |
| `node_tables` | `compiled_kernels` | `Arc<KernelProgram>` | `Arc<KernelProgram>` | `lower/kernel.rs` |
| `decl_tables` | `fn_return_types` | `String => Type` | `SymbolId => TypeId` | `hir/typed.rs:300`, `elaborate.rs:548` |
| `decl_tables` | `method_return_types` | `MethodReturnKey => Type` | `MethodReturnKey => TypeId` | `typeck/modules/hir.rs` |
| `decl_tables` | `method_effect_rows` | `MethodEffectKey => EffectRow` | `MethodEffectKey => EffectRowId` | `state.rs:356,563,584` |
| `registries` | `struct_defs`, `enum_defs` | `NominalRegistry<StructTypeDef/EnumTypeDef>` | Indexed alongside `NominalId` in `TypeArena` | `elaborate.rs:297,329` |

### 1.5 Symbol Identity Path (`SymbolId` vs `SymId` vs Raw `String`)

| Layer | Current Identity Mechanism (`file:line`) | Gap | Target Slice |
|---|---|---|---|
| `common` | `src/common/ids.rs:72` `pub struct SymbolId(u32)` — 0 callers; no `SymbolTable` | Missing neutral `SymbolTable` | P6-1 |
| `typeck` | `src/typeck/mod.rs:50` dead `SymbolTable(Vec<HashMap<String, Type>>)`; `solver/env.rs:13` `HashMap<String, Type>`; `core/env.rs:13` wraps `TypeEnv`; `results.rs:517` `HashMap<String, Type>` | String-keyed symbol tables | P6-2, P6-3, P6-4 |
| `mir/control/ir` | `src/mir/control/ir/mod.rs:26` duplicate `pub struct SymId(pub u32)`; `:54` duplicate `SymbolTable`; `:392` redundant `GlobalMeta.name: String`; `:442-458` `CompiledPattern` raw `String` keys/type/variant/struct names | Duplicate `SymId` type + raw `String` identifiers in IR | P6-12, P6-14 |
| `mir/control/lower` | `lower/state.rs:47,622` uses `mir::SymbolTable` / `SymId`, `global_by_name: HashMap<String, GlobalSlot>`; `lower/pattern.rs:71-101` clones `String`s into `CompiledPattern`; `lower/exports.rs:43-47` sets both `meta.sym` and `meta.name` | Independent interner from `TypeckResults`; raw `String`s in `GlobalMeta`/`CompiledPattern` | P6-12, P6-13, P6-14 |
| `mir/control/codec` | `codec/encode.rs:101,1275-1289`, `codec/decode.rs:139,1027-1059`: writes/reads `SymId` as `var_u32`, plus `GlobalMeta.name` and `CompiledPattern` raw strings | Uses `SymId` instead of `common::ids::SymbolId`; serializes raw symbol strings | P6-12, P6-14 (see **OD-2**) |
| `runtime/vm` | `vm/engine.rs:382-386,1093,1320`, `vm/mod.rs:64,83,98`, `vm/builtins.rs:4952`, `vm/continuation.rs:759,784`, `vm/value_ops/pattern.rs:108-220`: reads `meta.name`, `pattern` strings, and `symbols.resolve(SymId)` | Mixes `SymId` and raw `meta.name` / `CompiledPattern` strings; `pattern.rs` has **0 effective-line headroom** against `RUNTIME_BASELINE` | P6-13, P6-14 |

### 1.6 Complete Inventory of the 122 `any_census.json` `rule_gap` Entries (124 Occurrences)

Verified directly against `src/typeck/lint/any_census.json` at `088dc98` (total census: 346 entry groups / 369 occurrences = 224 `explicit_contract` groups / 245 occurrences + **122 `rule_gap` groups / 124 occurrences**).

| Group | Domain & Exact Files (`file:lines`) | Entries / Occs | Root Cause | Real-Rule Closure Strategy (No Reclassification Dodge) | Target Slice |
|---|---|---|---|---|---|
| **G1** | `hir_hm` internal fallbacks: `hir_hm/signature.rs:127,137,194,203,475,514` (6); `hir_hm/env.rs:278,541,542,547,548` (5); `hir_hm/expr/mod.rs:615,822,876,931,1039` (5); `hir_hm/method_dispatch.rs:42,1289,1343` (3); `hir_hm/effect_row.rs:718` (1); `hir_hm/expr/builtin.rs:337` (1); `hir_hm/expr/control.rs:51` (1) | 22 / 22 | Unannotated method sigs defaulted to `Any`; `random_{choice,shuffle}` monomorphic `list<any>`; tensor assoc/AD `_ => Any` fallbacks; `spawn` approximated as `TaskHandle<Any>` | Delete `src/typeck/hir_hm/` in P6-11 after implementing real rules in `core`: polymorphic `TypeVar`s for unannotated private methods / `random_{choice,shuffle}`; trait table lookup for `dyn Trait` unary ops; `DynTensor` / fresh `TypeVar` for `Tensor::cat`; exhaustive match for AD builtins (`try_call -> Result<T, string>`); real solved `TaskHandle<T>` in `rules::effects`; single explicit-`any` receiver rule in `core/method_dispatch.rs` only for user-written `any`. | P6-11 |
| **G2** | HIR type syntax, solver target resolution, numeric cast, LSP helper: `hir/type_syntax.rs:573,574,729,733` (4); `typeck/solver/mod.rs:594,598,601,603` (4); `common/numeric_cast.rs:136` (1); `lsp/providers/hir_tree.rs:88` (1) | 10 / 10 | Bare `channel`/`task_handle` defaulted to `<Any>`; device parse errors recovered to `DeviceType::Any`; unparameterized `impl Trait for list/dict/channel/task_handle` defaulted to `Any`; `dtype_method_result(None)` fell back to `Any`; LSP variadic hover synthesized `Any` | Reject bare `channel`/`task_handle` with structured `E2002` diagnostic (0 bare uses in `std/` or `examples/` verified); parse-error device recovery returns `DeviceType::Var(TypeVarId::Rigid("<error>"))` after `self.invalid(...)`; `resolve_impl_target_type` binds rigid params `Rigid("_elem")`/`Rigid("_val")`; `dtype_method_result` returns `Result<Type, CastPlanError>` (fail closed on non-static scalar `.to_dtype(var)`); LSP hover renders actual `spec.params[0]` / `Rigid("T")`. | P6-15 |
| **G3** | Module projection & trait method table: `typeck/modules/hir.rs:334,335,452,461,602,613,739` (7); `typeck/modules/mod.rs:677,750` (2); `typeck/trait_methods/mod.rs:9,11,296,360,363` (5, incl. 2 comments + 2 unit tests) | 14 / 14 | `MacroDef` projected as runtime `fn(any)->any`; unannotated trait/impl params/returns projected as `Any`; `EffectSig` omitted result projected as `Any`; `modules::sanitize` erased unresolved `Meta(_)` to `Any`; `TraitMethodTable` stored `Any` for omitted returns | Remove runtime value projection for `MacroDef` (compile-time templates live in `ModuleGraph::macro_templates`); `EffectSig` omitted result is `Type::Nil`; read checked `method_return_types` / polymorphic `Rigid` vars for trait/impl signatures (reject unannotated public contracts); `sanitize` generalizes unbound `Meta(_)` to `ForAll` rigid vars instead of erasing to `Any`; `TraitMethodTable` stores `Option<Type>` and updates doc comments + tests. | P6-15 |
| **G4** | Tensor rules, builtin container/tensor methods, concurrency ext: `builtin_methods/tensor.rs:14(x2),120,153,162,164,168,172,176,178` (10, incl. 4 comment hits); `builtin_methods/dict.rs:21` (1); `builtin_methods/list.rs:47` (1); `ext_methods/concurrency.rs:60` (1); `tensor_rules/assoc.rs:380,612,641` (3); `tensor_rules/container.rs:103,112` (2); `tensor_rules/method.rs:367,400,415` (3) | 21 / 21 | Dynamic dtype/device args fell back to `Type::Any`/`DeviceType::Any`; `Tensor.to_list` erased `dtype`; heterogeneous tensor lists fabricated `Tensor<Any, Unranked, Any>`; `list.flatten`/`dict.set`/`Context.spawn` returned `Any` | Dynamic dtype/device args mint fresh `TypeVar` (`Type::TypeVar(fresh)` / `DeviceType::Var(fresh)`) preserving known shape/dtype/device without disabling device mismatch checking (verified compatible with `safetensors.mora:337`, `gguf.mora:501`, `p6_tensor_indexing_and_rope.rs:347`); `promote_list_elem` widens mismatched tensors to `Type::DynTensor`; `cat_fallback_type` rejects non-tensor lists (`None`); `Tensor.to_list` returns nested/elem `list<D>` (`DynTensor.to_list` returns `list<int | float | bool | list<...>>` or polymorphic `Rigid("T")`); `list<list<U>>.flatten() -> list<U>`; `dict<K,V>.set(k, v: V2) -> dict<K, V | V2>`; `Context.spawn(fn() -> T) -> TaskHandle<T>`; clean comments in `builtin_methods/tensor.rs`. | P6-16 |
| **G5** | Neutral builtin signature tables & method registry: `common/builtins/tables.rs:14,25,193,233,251,272,294,308,322,323,324,326,333,334,343,344,424,425(x2),431,432(x2),438,439,445,446,447` (25 entries / 27 occs); `typeck/methods/mod.rs:141,209` (2); `typeck/methods/registry/methods.rs:83,134,161,239,241,266,474,570,572,773,780,787,795,796,830,835,837,877,1061,1181,1193,1198,1318,1338,1351,1419,1441,1483` (28) | 55 / 57 | Monomorphic `Signature` placeholders used `Type::Any` for polymorphic builtins (`Ok`, `Err`, `channel`, `try_call`, `compose`, `partial`, `curry`, `deref`, `grad`/`jvp`/`trace_dag`, `list.{map,filter,reduce,flatten}`, `dict.set`, `Context.spawn`, `tensor`); stale `math`/`stats`/`linalg` entries; coarse `dict<string, Any>` for finite-schema runtime dicts (`tls_*`, `cost_report`, `run_profiled`, `TraceProfiler`); duplicated `dict.json`/`string.json` | Delete dead `math`/`stats`/`linalg` callable entries (`tables.rs:445-447`); express polymorphic builtins/methods via `ForAll` rigid type variables (`TypeVarId::Rigid("T")`, `"E"`, `"U"`, `"D"`, `"S"`, `"Dev"`) instantiated with fresh metavariables in `builtin_call_spec`/`method_call_spec`; give exact static union types verified against `src/runtime/vm/builtins.rs` for `tls_*` config (`dict<string, string | bool | list<string> | nil>`), `ComputeDag.{autodiff,autodiff_checkpointed,cost_report,run,run_multi,run_profiled}`, `TraceProfiler.{record,events,summary}`, `KVAllocator`/`MemoryPool.on_pressure`, and tensor methods (`index_select`, `reshape`, `fill_/add_/mul_`); fail closed on scalar `to_dtype` without static dtype; delegate `dict.json`/`string.json` to the single existing `builtin_methods::dict::json_result_type()` boundary (no duplicate `Type::Any` in `methods.rs`). | P6-17 |
| **Total** | **24 files** | **122 / 124** | — | **All 122 `rule_gap` entries (124 occurrences) → 0** | P6-11, P6-15..17 |

### 1.7 `L3002` (`AnyDensityConfig`) & D6 (`ModuleParseError`) Gaps

- **`L3002` (`src/typeck/lint/any_density.rs:416-475`)**: Only invoked by `tests/any_policy.rs:153-166,580-617`. Neither `src/typeck/elaborate.rs`, `src/pipeline.rs`, `src/main.rs`, nor `src/lsp/document.rs` counts explicit `any` density in compiled `.mora` modules or exposes `--any-density-config <path>`.
- **D6 (`ModuleParseError`)**: ADR §4.2 (`docs/decisions/frontend-type-system-rewrite.md:160`) names `ModuleParseError`, while the codebase has `ModuleError` (`src/typeck/modules/error.rs:7`), `ModuleSyntaxError` (`src/typeck/modules/graph.rs:53`), and `ModuleGraphError` (`src/typeck/modules/graph.rs:79`).

---

## 2. Target Architecture

### 2.1 Module Ownership Map (Post-Phase 6)

```text
src/common/
  ids.rs              ← SourceId, ModuleId, SymbolId, SymbolTable (single neutral symbol interner)
  types/arena.rs      ← TypeArena, TypeId, ShapeId, DeviceId, EffectRowId, NominalId
  results.rs          ← TypeckResults<K> owning TypeArena + SymbolTable; all 17 tables store IDs
  diagnostic.rs       ← Diagnostic, Severity, Label, Suggestion (neutral CLI/LSP contract)
  type_error.rs       ← TypeError carrying Option<Diagnostic>
  numeric_cast.rs     ← CastPlan, CastError, fail-closed dtype_method_result -> Result<Type, CastPlanError>
  builtins/tables.rs  ← Polymorphic (ForAll/Rigid) & exact-union builtin signatures (0 rule_gap Any)

src/typeck/
  mod.rs              ← Exports core, elaborate, rules, solver, modules, lint, methods, ... (NO hir_hm, NO legacy SymbolTable)
  elaborate.rs        ← Sole elaboration facade (production fail-closed + LSP partial) calling typeck::core ONLY
  core/               ← SOLE production bidirectional type checker
    mod.rs            ← Checker<'arena>, CoreError, CoreCheckOutput, public check_program* / check_module entry points
    env.rs            ← Lexical scopes keyed by SymbolId storing TypeId + mutability + Callable
    generalize.rs     ← generalize(env, ty) & generalize_id(arena, env, TypeId)
    branch.rs         ← Single owner of if nil-narrowing, branch join, equality rule (moved from hir_hm)
    type_util.rs      ← Single owner of literal_type, is_generalizable_value, type predicates
    prescan.rs        ← Nominal/trait/impl/effect/alias prescanning, coherence, hierarchy, completeness
    signature.rs      ← Two-stage polymorphic FnDef/Trait/Impl signatures (0 Any fallbacks)
    check.rs          ← Bidirectional check(expr, expected: TypeId) & check_expr / check_stmt
    infer.rs          ← Bidirectional infer(expr) & infer_expr (literals, vars, ops, collections, index, field, casts, slice, pipe)
    call.rs           ← Direct/generic/named/default/builtin/AD/resource/struct/enum call checking
    control.rs        ← Bidirectional Closure, Match, Spawn, Perform, Handle, Try, Select
    pattern.rs        ← Pattern checking, payload propagation, exhaustiveness/arity validation
    unpack.rs         ← Foundation #4 DynTensor unpack, Skolem escape checking, witness provenance
    method_dispatch.rs← Unified method/field/trait/tensor/kernel dispatch & MethodResolution/TraitResolution emission
    stmt.rs           ← All 30 HirStmtKind variants, @tag validation, mutability/place assignment, KernelDef
    diagnostics.rs    ← CoreError -> neutral Diagnostic/TypeError projection & internal poison recovery
    finish.rs         ← flush_numerics, effect-row refresh/contracts, final subst into TypeArena -> TypeckResults
    tests.rs          ← Migrated 59 unit tests from deleted hir_hm/tests.rs + bidirectional unit tests
  solver/             ← HMInference, Substitution, TypeEnv interned on TypeArena/TypeId/SymbolId
  rules/
    effects/          ← mod.rs, row.rs, fixed_point.rs, receiver.rs (single owner of all effect rules)
    numeric.rs        ← Numeric matrix, constant folding, L3001
    tensor.rs         ← Tensor lowering plans & domain re-exports (+ tensor_rules/** shape algebra home)
    traits.rs         ← Trait coherence & dispatch order (+ trait_coherence.rs, trait_methods/mod.rs)
    builtins.rs       ← Dict/container domain rules
  modules/            ← ModuleGraph, ModuleParseError (OD-1), ModuleSourceProvider, library_rules, hir projection
  lint/               ← any_density.rs (Mora-module L3002 + Rust-source AnyCensus with 0 rule_gaps), any_census.json

src/mir/control/
  ir/                 ← Uses crate::common::ids::{SymbolId, SymbolTable} (NO duplicate SymId/SymbolTable)
  lower/              ← Consumes TypeId/EffectRowId/ShapeId/DeviceId/SymbolId from common::TypeckResults
  codec/              ← Serializes/deserializes SymbolId & SymbolTable (OD-2 governs v8 vs v7)

src/runtime/vm/       ← Consumes ControlProgram::symbols (common::ids::SymbolTable) & SymbolId (<= RUNTIME_BASELINE)
src/pipeline.rs       ← Exposes AnyDensityConfig facade & check_source_with_options; aggregates ModuleParseError
src/main.rs           ← CLI --any-density-config <path> routed through pipeline -> emit_non_blocking_diagnostics (L3002)
```

### 2.2 Exact Public Checker & Arena Signatures

```rust
// src/common/ids.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymbolId(u32);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolTable {
    names: Vec<String>,
    index: HashMap<String, SymbolId>,
}
impl SymbolTable {
    pub fn new() -> Self;
    pub fn intern(&mut self, name: &str) -> SymbolId;
    pub fn lookup(&self, name: &str) -> Option<SymbolId>;
    pub fn resolve(&self, id: SymbolId) -> &str;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn as_slice(&self) -> &[String];
    pub fn from_names(names: Vec<String>) -> Self;
}

// src/common/types/arena.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectRowId(u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NominalId(u32);

#[derive(Debug, Clone, Default)]
pub struct TypeArena { /* Vec + HashMap interners for Type, ShapeType, DeviceType, EffectRow, SymbolId */ }
impl TypeArena {
    pub fn new() -> Self;
    pub fn intern(&mut self, ty: Type) -> TypeId;
    pub fn resolve(&self, id: TypeId) -> &Type;
    pub fn intern_shape(&mut self, shape: ShapeType) -> ShapeId;
    pub fn resolve_shape(&self, id: ShapeId) -> &ShapeType;
    pub fn intern_device(&mut self, device: DeviceType) -> DeviceId;
    pub fn resolve_device(&self, id: DeviceId) -> &DeviceType;
    pub fn intern_effect_row(&mut self, row: EffectRow) -> EffectRowId;
    pub fn resolve_effect_row(&self, id: EffectRowId) -> &EffectRow;
    pub fn intern_nominal(&mut self, name: SymbolId) -> NominalId;
    pub fn resolve_nominal(&self, id: NominalId) -> SymbolId;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
}

// src/typeck/core/mod.rs
pub struct Checker<'arena> { /* arena: &'arena mut TypeArena, symbols: SymbolTable, hm: HMInference, env: Env, ... */ }
impl<'arena> Checker<'arena> {
    pub fn new(arena: &'arena mut TypeArena) -> Self;
    pub fn check(&mut self, expr: &HirExpr, expected: TypeId) -> Result<TypeId, CoreError>;
    pub fn infer(&mut self, expr: &HirExpr) -> Result<TypeId, CoreError>;
    pub fn check_program(&mut self, program: &HirProgram) -> Result<TypeId, CoreError>;
    pub fn resolve(&self, id: TypeId) -> &Type;
    pub fn define(&mut self, name: String, ty: Type);
}

// src/typeck/core/generalize.rs
pub fn generalize(env: &Env, ty: &Type) -> Type;
pub fn generalize_id(arena: &mut TypeArena, env: &Env, ty: TypeId) -> TypeId;

// Production entry points exposed by src/typeck/core/mod.rs to elaborate.rs & modules/hir.rs:
pub struct CoreCheckOutput {
    pub results: TypeckResults, // crate::hir::results::TypeckResults (interned on TypeId/EffectRowId/SymbolId)
    pub errors: Vec<TypeError>,
    pub diagnostics: Vec<Diagnostic>,
    pub top_bindings: Vec<(SymbolId, TypeId)>,
    pub fn_effect_rows: HashMap<SymbolId, EffectRowId>,
    pub method_effect_rows: HashMap<MethodEffectKey, EffectRowId>,
    pub method_dispatch_rows: HashMap<(String, String), EffectRowId>,
    pub imported_infos: Vec<ImportedModuleInfo>,
    pub known_named_types: HashSet<String>,
}
pub fn check_program(program: &HirProgram) -> CoreCheckOutput;
pub fn check_program_with_modules(program: &HirProgram, virtual_modules: Option<&VirtualModules>) -> CoreCheckOutput;
pub fn check_program_with_imported(program: &HirProgram, imported: &ImportedModuleSymbols) -> CoreCheckOutput;
pub fn check_module(program: &HirProgram, imported: &ImportedModuleSymbols) -> CoreCheckOutput;
```

### 2.3 Data Flows

#### `TypeId` Flow: Solver → `TypeckResults` → Lowering & LSP

```text
HirProgram (NodeIdRef, TypeHint)
  │
  ▼
typeck::core::Checker (owns &mut TypeArena)
  ├── check_expr(expr, expected: TypeId) / infer_expr(expr) -> TypeId
  ├── solver::HMInference / Substitution (maps TypeVarId -> TypeId, ShapeId, DeviceId, EffectRowId; caches apply_id)
  └── finish.rs: applies final Substitution via arena, records TypeId / EffectRowId / ShapeId / DeviceId into TypeckResults
  │
  ▼
common::TypeckResults<NodeIdRef> (owns TypeArena + SymbolTable)
  ├── expr_types: HashMap<NodeIdRef, TypeId>
  ├── bindings: HashMap<NodeIdRef, TypeId>
  ├── expr_effects: HashMap<NodeIdRef, EffectRowId>
  ├── tensor_witnesses: HashMap<NodeIdRef, TensorWitness { dtype: TypeId, shape: ShapeId, device: DeviceId }>
  ├── cast_conclusions / method_resolutions / trait_resolutions / constant_conclusions (all TypeId)
  │
  ├──► mir/control/lower (O(1) TypeId/ShapeId/DeviceId validation; resolve_type() only for structural match / diagnostics)
  └──► lsp::AnalysisSnapshot (projects user-presentable resolved Type; strips Unknown/Error/Meta/Any)
```

#### `SymbolId` Flow: Symbol Tables → Lowering → Bytecode → VM

```text
typeck::core::Env & TypeckResults::symbols (common::ids::SymbolTable)
  │  interns every variable, function, method, trait, field, export name -> SymbolId
  ▼
mir/control/lower::ProgramLowerer (seeds SymbolTable from results.symbols().clone())
  │  all ControlFunction::{name, params}, UpvalueDesc::sym, GlobalMeta::sym,
  │  ControlInst::{LoadDyn, MethodCall, ProjectField, RegisterStruct, ...},
  │  CompiledPattern (OD-2) carry common::ids::SymbolId
  ▼
ControlProgram { symbols: common::ids::SymbolTable, functions, entry, globals }
  │
  ▼
mir/control/codec (encodes/decodes symbols table + SymbolId::get() as var_u32; no SymId)
  │
  ▼
runtime::vm (consumes SymbolId + program.symbols.resolve(SymbolId); never reads raw IR strings)
```

### 2.4 Error Model & D6 Alignment

- **`core::CoreError` → neutral `Diagnostic` / `TypeError`**:
  - `CoreError` gains `source_span: Option<SourceSpan>` and `code: &'static str` (stable codes: `E3001` type mismatch, `E3002` unbound variable, `E3003` arity/call error, `E3004` unsupported/malformed HIR, `E3005` disallowed implicit `any`).
  - `CoreError::into_diagnostic(&self) -> Diagnostic` produces a full structured `common::diagnostic::Diagnostic` with primary `SourceSpan`.
  - `CoreError::into_type_error(&self) -> TypeError` preserves both `line`/`column`/`message` AND `diagnostic: Some(self.into_diagnostic())` so CLI and LSP consume identical structured diagnostics.
  - In single-expression mode (`Checker::{check, infer, check_program}`), `CoreError` is returned fail-closed immediately (preserving all `tests/bidirectional_typeck.rs` contracts).
  - In whole-program mode (`check_program_with_imported` / `elaborate` / `analyze_for_lsp`), `Checker` accumulates all errors into `Vec<TypeError>` and returns internal `Type::Error` poison for failed subexpressions so multi-error diagnostics and LSP partial snapshots work cleanly, while `elaborate` rejects any `TypeError` or recovery type in public signatures (`validate_public_signatures`) and `AnalysisSnapshot::from_results` strips all `Unknown`/`Error`/`Meta`/`Any`.
- **D6 (`ModuleParseError`)**:
  - Under **OD-1 Option A (recommended)**: Rename `ModuleSyntaxError` (`src/typeck/modules/graph.rs:53`) to `ModuleParseError { pub path: String, pub message: String, pub span: Option<SourceSpan>, pub diagnostic: Option<Diagnostic> }`, update `ModuleGraphError::Parse(ModuleParseError)`, keep `ModuleError` as internal `ModuleIoError` or fold into `ModuleParseError` (`Io` / `Parse`), and retain `Option<SourceSpan>` / `Diagnostic` across `PipelineError`.

### 2.5 Temporary Coexistence & Dual-Track Elimination Strategy

- **Slices P6-1 .. P6-3**: Neutral foundations (`TypeArena`, `SymbolTable`, `TypeckResults`, `solver`). Production still has one checker (`hir_hm`).
- **Slices P6-4 .. P6-10**: `src/typeck/core/**` is built up slice-by-slice with direct unit & parity tests (`tests/bidirectional_typeck.rs`, `tests/core_typeck_*.rs`). Shared pure logic (`branch.rs`, `type_util.rs`, `rules/effects/**`) is **moved** out of `hir_hm` so `hir_hm` calls the single owner in `core`/`rules` — **zero duplicated rules** even during construction. Production (`elaborate.rs` and `modules/hir.rs`) remains single-track throughout.
- **Slice P6-11 (Atomic Cutover)**: In a single commit, flip `elaborate.rs`, `modules/hir.rs`, `PRODUCER_CENSUS`, `test_support.rs`, and all integration tests to `typeck::core`, migrate the 59 unit tests from `hir_hm/tests.rs` to `core/tests.rs` (1-to-1 in A10 ledger), **delete `src/typeck/hir_hm/` completely**, and add `"src/typeck/hir_hm"` to `LEGACY_STACK_PATHS` in `tests/core_architecture_guard.rs`. From P6-11 onward, dual-track is impossible.

---

## 3. Ordered Implementation Slices

### Stage A — Neutral Identity, Arena & Solver Foundations

#### Slice P6-1: Extend `TypeArena` with sub-component IDs and add neutral `SymbolTable` in `src/common/`

**Goal:** Establish the complete neutral ID interning surface (`TypeId`, `ShapeId`, `DeviceId`, `EffectRowId`, `NominalId`, `SymbolId`, `SymbolTable`) in `src/common/` with deterministic insertion-order IDs.

**Files:**
- Modify: `src/common/ids.rs`
- Modify: `src/common/types/arena.rs`
- Modify: `src/common/types/mod.rs`
- Test: `tests/common_contracts.rs`, `tests/type_arena.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `crate::common::types::{Type, ShapeType, DeviceType, EffectRow}`, `crate::common::ids::SymbolId`.
- Produces:
  - `pub struct SymbolTable` in `src/common/ids.rs` with `new`, `intern(&mut self, &str) -> SymbolId`, `lookup(&self, &str) -> Option<SymbolId>`, `resolve(&self, SymbolId) -> &str`, `len`, `is_empty`, `as_slice`, `from_names`.
  - `pub struct ShapeId(u32)`, `pub struct DeviceId(u32)`, `pub struct EffectRowId(u32)`, `pub struct NominalId(u32)` and `get(self) -> u32` on all five IDs (including `TypeId::get`).
  - `TypeArena::{intern_shape, resolve_shape, intern_device, resolve_device, intern_effect_row, resolve_effect_row, intern_nominal, resolve_nominal}` + `#[derive(Debug, Clone)]` on `TypeArena`.

- [ ] **Step 1: Write the failing contract tests**

Add to `tests/common_contracts.rs`:
```rust
#[test]
fn symbol_table_interns_deterministically_and_roundtrips() {
    let mut table = mora::common::ids::SymbolTable::new();
    let a = table.intern("alpha");
    let b = table.intern("beta");
    let a2 = table.intern("alpha");
    assert_eq!(a, a2);
    assert_ne!(a, b);
    assert_eq!(table.lookup("beta"), Some(b));
    assert_eq!(table.lookup("missing"), None);
    assert_eq!(table.resolve(a), "alpha");
    assert_eq!(table.resolve(b), "beta");
    let rebuilt = mora::common::ids::SymbolTable::from_names(table.as_slice().to_vec());
    assert_eq!(rebuilt.lookup("alpha"), Some(a));
    assert_eq!(rebuilt.resolve(b), "beta");
}
```
Add to `tests/type_arena.rs`:
```rust
#[test]
fn type_arena_interns_shapes_devices_effect_rows_and_nominals() {
    use mora::common::ids::SymbolId;
    use mora::common::types::{DeviceType, DimExpr, EffectRow, ShapeType, TypeArena};
    use mora::common::Device;

    let mut arena = TypeArena::new();
    let s1 = arena.intern_shape(ShapeType::Ranked(vec![DimExpr::Known(4)]));
    let s2 = arena.intern_shape(ShapeType::Ranked(vec![DimExpr::Known(4)]));
    assert_eq!(s1, s2);
    assert_eq!(arena.resolve_shape(s1), &ShapeType::Ranked(vec![DimExpr::Known(4)]));

    let d1 = arena.intern_device(DeviceType::Concrete(Device::Cpu));
    let d2 = arena.intern_device(DeviceType::Concrete(Device::Cpu));
    assert_eq!(d1, d2);
    assert_eq!(arena.resolve_device(d1), &DeviceType::Concrete(Device::Cpu));

    let e1 = arena.intern_effect_row(EffectRow::Cons("io".to_string(), Box::new(EffectRow::Empty)));
    let e2 = arena.intern_effect_row(EffectRow::Cons("io".to_string(), Box::new(EffectRow::Empty)));
    assert_eq!(e1, e2);
    assert_eq!(
        arena.resolve_effect_row(e1),
        &EffectRow::Cons("io".to_string(), Box::new(EffectRow::Empty))
    );

    let n1 = arena.intern_nominal(SymbolId::new(3));
    let n2 = arena.intern_nominal(SymbolId::new(3));
    assert_eq!(n1, n2);
    assert_eq!(arena.resolve_nominal(n1), SymbolId::new(3));
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --test common_contracts --test type_arena`
Expected: FAIL to compile (`SymbolTable`, `intern_shape`, `intern_device`, `intern_effect_row`, `intern_nominal` do not exist).

- [ ] **Step 3: Implement `SymbolTable` and extended `TypeArena`**

1. In `src/common/ids.rs`, implement `SymbolTable` using `names: Vec<String>` and `index: HashMap<String, SymbolId>` with checked `u32::try_from(self.names.len()).expect("symbol table exceeded u32 ID capacity")`. Keep `resolve(&self, id: SymbolId) -> &str` returning `self.names.get(id.0 as usize).map(String::as_str).unwrap_or("<unknown>")` (matching `mir::control::ir::SymbolTable` semantics for Slice P6-12 drop-in replacement).
2. In `src/common/types/arena.rs`, add `TypeId::get(self) -> u32`, define `ShapeId`, `DeviceId`, `EffectRowId`, `NominalId`, add `#[derive(Debug, Clone)]` to `TypeArena`, add parallel `Vec` + `HashMap` interners for shapes, devices, effect rows, and nominals, and re-export the 4 new IDs in `src/common/types/mod.rs`.
3. Register the 2 new `added` tests (`added_kind: "new_coverage"`) in `tests/frontend_rewrite_test_migration.json` and update `EXPECTED_NEW_PASSED` in `tests/frontend_rewrite_test_migration.rs`.

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test common_contracts --test type_arena --test core_architecture_guard --test frontend_rewrite_test_migration --test pub_fn_zero_ref_census
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/common/ids.rs src/common/types/arena.rs src/common/types/mod.rs tests/common_contracts.rs tests/type_arena.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(common): add neutral SymbolTable and extend TypeArena with component IDs"
```

---

#### Slice P6-2: Intern `TypeckResults` side tables on `TypeId`/`EffectRowId`/`ShapeId`/`DeviceId`/`SymbolId` and update lowering & LSP consumers

**Goal:** Make `common::TypeckResults<K>` own a `TypeArena` and `SymbolTable` and store stable interned IDs in all conclusion tables; make `mir/control/lower` and `lsp` consume IDs with arena resolution.

**Files:**
- Modify: `src/common/results.rs`
- Modify: `src/common/numeric_cast.rs` (`validate_plan` taking `&TypeArena`)
- Modify: `src/hir/results.rs`, `src/hir/typed.rs`
- Modify: `src/typeck/rules/tensor.rs`, `src/typeck/elaborate.rs`, `src/typeck/hir_hm/env.rs` (temporary producer update until P6-11)
- Modify: `src/mir/control/lower/{state,expr,tensor}.rs`
- Modify: `src/test_support.rs`
- Test: `tests/typeck_results_contract.rs`, `tests/lowering_typed_results.rs`, `tests/any_policy.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `common::ids::{SymbolId, SymbolTable}`, `common::types::{TypeArena, TypeId, ShapeId, DeviceId, EffectRowId}`.
- Produces:
  - `TypeckResults<K>` fields: `arena: TypeArena`, `symbols: SymbolTable`, plus ID-typed tables:
    - `expr_types: HashMap<K, TypeId>`, `bindings: HashMap<K, TypeId>`, `expr_effects: HashMap<K, EffectRowId>`
    - `fn_return_types: HashMap<SymbolId, TypeId>`, `method_return_types: HashMap<MethodReturnKey, TypeId>`, `method_effect_rows: HashMap<MethodEffectKey, EffectRowId>`
    - `MethodResolution { receiver: TypeId, method: SymbolId, owner, member, method_effect_key, has_builtin_signature }`
    - `TraitResolution { receiver: TypeId, trait_name: SymbolId, method: SymbolId, surface }`
    - `CastConclusion { source: TypeId, target: TypeId, kind, plan }`
    - `ConstantConclusion { value, ty: TypeId }`
    - `TensorWitness { dtype: TypeId, shape: ShapeId, device: DeviceId }`
    - `TensorLoweringPlan { operation, result: TensorWitness, operands: Option<(TypeId, TypeId)> }`
    - `ModuleExportConclusion<K> { node: K, names: Vec<SymbolId>, kind: ExportKind }`
  - Methods on `TypeckResults<K>`: `with_arena(arena: TypeArena, symbols: SymbolTable) -> Self`, `arena(&self) -> &TypeArena`, `arena_mut(&mut self) -> &mut TypeArena`, `symbols(&self) -> &SymbolTable`, `symbols_mut(&mut self) -> &mut SymbolTable`, `expr_type_id(&self, id: K) -> Option<TypeId>`, `binding_id(&self, id: K) -> Option<TypeId>`, `expr_effect_id(&self, id: K) -> Option<EffectRowId>`, `fn_return_type_id(&self, sym: SymbolId) -> Option<TypeId>`, `resolve_type(&self, id: TypeId) -> &Type`, `resolve_shape(&self, id: ShapeId) -> &ShapeType`, `resolve_device(&self, id: DeviceId) -> &DeviceType`, `resolve_effect_row(&self, id: EffectRowId) -> &EffectRow`, `resolve_symbol(&self, id: SymbolId) -> &str`, plus existing read projections (`expr_type`, `binding`, `expr_effect`, `fn_return_type`) implemented strictly as 1-line arena lookups.

- [ ] **Step 1: Write failing contract tests**

Add to `tests/typeck_results_contract.rs`:
```rust
#[test]
fn typeck_results_stores_interned_type_and_symbol_ids() {
    let program = simple_program();
    let typed = elaborate(program, None).expect("simple program elaborates");
    let results = typed.results();
    assert!(!results.arena().is_empty());
    let nodes = expression_nodes(typed.program());
    let first_id = results
        .expr_type_id(nodes[0].0)
        .expect("expression must have an interned TypeId");
    let second_id = results
        .expr_type_id(nodes[1].0)
        .expect("equal expression type must share an interned TypeId");
    assert_eq!(first_id, second_id, "equal int conclusions must share one TypeId");
    assert_eq!(results.resolve_type(first_id), &Type::Int);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test typeck_results_contract typeck_results_stores_interned_type_and_symbol_ids`
Expected: FAIL to compile (`arena()`, `expr_type_id()`, `resolve_type()` do not exist).

- [ ] **Step 3: Refactor `TypeckResults<K>` and update all producers/consumers**

1. In `src/common/results.rs`:
   - Add `arena: TypeArena` and `symbols: SymbolTable` to `TypeckResults<K>` inside `typeck_result_tables!`.
   - Convert the 10 value/key structs and table declarations above to store `TypeId`, `ShapeId`, `DeviceId`, `EffectRowId`, `SymbolId`.
   - Update `validate_tensor_witness(arena: &TypeArena, ty: TypeId, witness: &TensorWitness)` and `validate_tensor_lowering_plan(arena: &TypeArena, ty: TypeId, witness: &TensorWitness, plan: &TensorLoweringPlan, expected_op, expected_operands: Option<(TypeId, TypeId)>)` to compare interned IDs directly (`witness.dtype == dtype_id`, `plan.operands == expected_operands`).
   - Update `TraitResolution::matches_method_resolution(&self, arena: &TypeArena, symbols: &SymbolTable, resolution: &MethodResolution, trait_name: &str)`.
   - Keep `PRODUCER_CENSUS` synchronized with exact callsite strings.
2. In `src/common/numeric_cast.rs`, update `validate_plan(arena: &TypeArena, cast: &CastConclusion)` to resolve `cast.source`/`cast.target` via `arena`.
3. In `src/typeck/hir_hm/env.rs` (`finish()`), intern recorded types/rows/symbols into `results` via `insert_*_id` (or `results.arena_mut().intern(...)`).
4. In `src/typeck/elaborate.rs` (`populate_result_tables`) and `src/typeck/rules/tensor.rs` (`emit_lowering_plan`, `validate_lowering_plan`), populate and validate `TensorWitness`/`TensorLoweringPlan`/`ConstantConclusion`/`ModuleExportConclusion` via `TypeId`/`ShapeId`/`DeviceId`/`SymbolId`.
5. In `src/mir/control/lower/{state,expr,tensor}.rs`:
   - `state.rs::validate_expr` reads `expr_type_id`, compares `method_resolution.receiver` via `TypeId` (with `resolve_type` only for union/meta fallback check), compares `method_resolution.method` via `results.resolve_symbol(resolution.method) == method`, passes `TypeId`s to `tensor::validate_tensor_witness` / `validate_tensor_lowering_plan`, and validates `CastConclusion` through `validate_plan(results.arena(), cast)`.
   - `expr.rs` uses `results.resolve_type(constant.ty)` and `results.expr_type_id(...)`.
6. Update `src/hir/typed.rs` (`AnalysisSnapshot::from_results` resolving `TypeId` and `SymbolId` via `results`), `src/test_support.rs`, `tests/typeck_results_contract.rs`, and `tests/lowering_typed_results.rs`.
7. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test typeck_results_contract --test lowering_typed_results --test tensor_rules_v2 --test numeric_cast_result --test conformance_matrix --test core_architecture_guard --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/common/results.rs src/common/numeric_cast.rs src/hir/results.rs src/hir/typed.rs src/typeck/rules/tensor.rs src/typeck/elaborate.rs src/typeck/hir_hm/env.rs src/mir/control/lower src/test_support.rs tests/typeck_results_contract.rs tests/lowering_typed_results.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(common): intern TypeckResults side tables on TypeId and SymbolId"
```

---

#### Slice P6-3: Intern `typeck::solver` (`HMInference`, `Substitution`, `TypeEnv`) on `TypeArena`/`TypeId`/`SymbolId` and delete dead `typeck::SymbolTable`

**Goal:** Satisfy ADR §6.2 ("求解器、结论侧表和缓存内部使用 `TypeArena` intern 的 `TypeId`") and ADR §4.1 (`SymbolId` in solver environments), while deleting the dead `src/typeck/mod.rs::SymbolTable`.

**Files:**
- Modify: `src/typeck/solver/unify.rs`
- Modify: `src/typeck/solver/env.rs`
- Modify: `src/typeck/solver/mod.rs`
- Modify: `src/typeck/mod.rs` (delete dead `pub struct SymbolTable` at lines 49-85)
- Modify: `src/typeck/core/{mod,env}.rs` (adapt `Env` to `SymbolTable` + `TypeId`)
- Test: `tests/type_arena.rs`, `tests/pub_fn_zero_ref_census.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `common::types::{TypeArena, TypeId, ShapeId, DeviceId, EffectRowId}`, `common::ids::{SymbolId, SymbolTable}`.
- Produces:
  - `Substitution::apply_id(&mut self, arena: &mut TypeArena, id: TypeId) -> TypeId` (backed by generation-stamped `apply_cache: HashMap<TypeId, TypeId>`, invalidated whenever `bind`/`bind_row`/`bind_dim`/`bind_shape`/`bind_device` mutates the substitution).
  - `Substitution` internal maps storing `TypeId`, `ShapeId`, `DeviceId`, `EffectRowId` (alongside arena-backed `apply(&self, ty: &Type) -> Type` during transition, or `apply_in(&self, arena: &TypeArena, ty: &Type) -> Type`).
  - `HMInference` owning `pub arena: TypeArena` and `pub symbols: SymbolTable` with `fresh_type_var_id_interned(&mut self) -> TypeId`.
  - `TypeEnv` storing `HashMap<SymbolId, TypeId>` internally (keeping `enter_scope`/`exit_scope` for `pub_fn_zero_ref_census`).

- [ ] **Step 1: Write the failing solver interning test**

Add to `tests/type_arena.rs`:
```rust
#[test]
fn solver_substitution_applies_and_caches_interned_type_ids() {
    use mora::common::Span;
    use mora::common::types::{Type, TypeArena, TypeVarId};
    use mora::typeck::solver::unify::{Constraint, SpannedConstraint, Substitution, solve_spanned};

    let mut arena = TypeArena::new();
    let v = TypeVarId::Meta(0);
    let list_v = arena.intern(Type::List(Box::new(Type::TypeVar(v.clone()))));
    let constraint = SpannedConstraint::new(
        Constraint::Eq(Box::new(Type::TypeVar(v)), Box::new(Type::Int)),
        Span::new(1, 1),
    );
    let mut subst = solve_spanned(&constraint, &Substitution::new()).expect("solves");
    let resolved_first = subst.apply_id(&mut arena, list_v);
    let resolved_second = subst.apply_id(&mut arena, list_v);
    assert_eq!(resolved_first, resolved_second);
    assert_eq!(arena.resolve(resolved_first), &Type::List(Box::new(Type::Int)));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test type_arena solver_substitution_applies_and_caches_interned_type_ids`
Expected: FAIL (`Substitution::apply_id` does not exist).

- [ ] **Step 3: Implement arena-interned solver state and remove legacy `typeck::SymbolTable`**

1. In `src/typeck/solver/unify.rs`:
   - Add `apply_cache: HashMap<TypeId, TypeId>` and `revision: u64` to `Substitution`.
   - Implement `pub fn apply_id(&mut self, arena: &mut TypeArena, id: TypeId) -> TypeId` which checks `self.apply_cache`, applies substitution to `arena.resolve(id)`, interns the result into `arena`, caches `(id, resolved_id)`, and returns `resolved_id`. Clear `apply_cache` whenever any mapping is inserted/merged.
   - Keep `fn unify(` as the single guarded definition in `src/typeck/solver/unify.rs`.
2. In `src/typeck/solver/env.rs`:
   - Change `TypeEnv` internals to hold `symbols: SymbolTable` (or accept `&mut SymbolTable` / store `HashMap<SymbolId, TypeId>` + `TypeArena` reference in `HMInference`), keeping `add`/`get`/`contains`/`all_bindings`/`free_variables`/`enter_scope`/`exit_scope` working cleanly.
3. In `src/typeck/solver/mod.rs`:
   - Add `pub arena: TypeArena` and `pub symbols: SymbolTable` to `HMInference`.
4. In `src/typeck/mod.rs`:
   - Delete lines 44-85 (`pub struct SymbolTable` — verified 0 production callers and 0 test callers, and check `pub_fn_zero_ref_census`: removing `push_scope`/`pop_scope` from dead `typeck::SymbolTable` removes 2 zero-ref `pub fn`s safely within `[20, 60]`).
5. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test type_arena --test bidirectional_typeck --test core_architecture_guard --test pub_fn_zero_ref_census --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/solver src/typeck/mod.rs src/typeck/core tests/type_arena.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(solver): intern substitution cache and environments on TypeArena and SymbolId"
```

---

### Stage B — Complete Bidirectional `src/typeck/core` Over All HIR Constructs (Route A)

#### Slice P6-4: Consolidate pure shared rules (`branch`, `type_util`, `rules::effects`) and establish `core` recovery, explicit-`any` boundary & `CoreCheckOutput`

**Goal:** Eliminate `core → hir_hm` reverse dependencies by moving `branch.rs` and `type_util.rs` into `core` and moving the effect-row fixed-point solver into `src/typeck/rules/effects/`; add `CoreCheckOutput`, structured `CoreError::into_diagnostic`, multi-error accumulation, and ADR §6.3 explicit-`any` boundary support to `Checker`.

**Files:**
- Create: `src/typeck/core/branch.rs` (moved from `src/typeck/hir_hm/branch.rs`)
- Create: `src/typeck/core/type_util.rs` (moved from `src/typeck/hir_hm/type_util.rs`)
- Create: `src/typeck/core/diagnostics.rs`
- Create: `src/typeck/rules/effects/{mod,row,fixed_point,receiver}.rs` (migrating `src/typeck/rules/effects.rs` + `src/typeck/hir_hm/effect_row.rs` split into <1000-line files; `hir_hm` temporarily delegates to `rules::effects` until P6-11)
- Delete: `src/typeck/rules/effects.rs`, `src/typeck/hir_hm/branch.rs`, `src/typeck/hir_hm/type_util.rs`, `src/typeck/hir_hm/effect_row.rs`
- Modify: `src/typeck/hir_hm/mod.rs` (import from `core::{branch,type_util}` and `rules::effects` until P6-11 deletion)
- Modify: `src/typeck/core/{mod,check,infer,env}.rs`
- Modify: `src/typeck/lint/any_census.json`, `tests/any_policy.rs` (path update for moved `effect_row.rs:718` — and fix `effect_row.rs:718` `TaskHandle<Any>` immediately in `rules/effects/receiver.rs` or track cleanly until P6-11)
- Test: `tests/bidirectional_typeck.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `common::types::{TypeArena, TypeId}`, `common::ids::{SymbolId, SymbolTable}`, `common::diagnostic::Diagnostic`, `common::type_error::TypeError`.
- Produces:
  - `src/typeck/core/mod.rs`: `CoreCheckOutput`, `CoreError::{into_diagnostic, into_type_error, code}`, `Checker::record_expr(&mut self, id: NodeIdRef, ty: TypeId)`, `Checker::push_error(&mut self, error: CoreError)`, `Checker::allow_explicit_any` flag (distinguishing user-written explicit `any` annotation per ADR §6.3 from disallowed implicit `Type::Any` insertion).
  - `src/typeck/rules/effects`: single owner of `union`, `residual`, `effective_row`, `forbidden_labels`, `normalize`, `is_open`, `program_type_and_effect_names`, `visible_name_collisions`, `compute_effect_rows`, `refresh_effect_rows`, `EffectImplMethod`, `EffectReceiverTables`, `RowTables`.

- [ ] **Step 1: Write failing tests for `CoreError -> Diagnostic`, explicit `any` boundary, and zero `core -> hir_hm` imports**

Add to `tests/bidirectional_typeck.rs`:
```rust
#[test]
fn core_error_projects_to_structured_diagnostic_with_stable_code() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let bad = builder.variable("unbound_xyz");
    let mut checker = Checker::new(&mut arena);
    let err = checker.infer(&bad).expect_err("unbound variable must fail");
    let diag = err.into_diagnostic();
    assert_eq!(diag.code, "E3002");
    assert_eq!(diag.severity, mora::common::diagnostic::Severity::Error);
    assert!(diag.message.contains("unbound_xyz"));
}

#[test]
fn core_allows_explicit_user_any_annotation_in_program_mode_but_rejects_implicit_any() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir("let x: any = 1\nx\n", &mut ids).expect("parse");
    let output = mora::typeck::core::check_program(&program);
    assert!(output.errors.is_empty(), "explicit `any` annotation is legal per ADR §6.3: {:?}", output.errors);
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test bidirectional_typeck core_error_projects_to_structured_diagnostic_with_stable_code`
Expected: FAIL (`into_diagnostic` and `check_program` module function do not exist).

- [ ] **Step 3: Move shared rules and wire `CoreCheckOutput` + `diagnostics.rs`**

1. Move `hir_hm/branch.rs` → `core/branch.rs` and `hir_hm/type_util.rs` → `core/type_util.rs`. Remove all `use crate::typeck::hir_hm::*` lines from `src/typeck/core/**`.
2. Split `rules/effects.rs` + `hir_hm/effect_row.rs` into `src/typeck/rules/effects/{mod.rs, row.rs, fixed_point.rs, receiver.rs}` (each <800 effective lines). Replace `hir_hm/effect_row.rs:718`'s `TaskHandle<Type::Any>` in `receiver.rs` with lookup from `tables.receivers.expr_types` (returning `None` on first pre-pass before type inference, resolved on `refresh_effect_rows` — immediately eliminating 1 `rule_gap`!).
3. Add `src/typeck/core/diagnostics.rs` implementing `CoreError::code`, `CoreError::into_diagnostic(&self) -> Diagnostic`, `CoreError::into_type_error(&self) -> TypeError`, and `externalize_hm_error` (preserving `SourceSpan` when `HirSpan.source_span` is present).
4. In `src/typeck/core/mod.rs`, add `CoreCheckOutput`, `pub fn check_program(program: &HirProgram) -> CoreCheckOutput`, `recorded_exprs: Vec<(NodeIdRef, TypeId)>`, `recorded_bindings: Vec<(NodeIdRef, TypeId)>`, `errors: Vec<TypeError>`, and `allow_explicit_any: bool` (false in `Checker::new` strict unit mode so existing `tests/bidirectional_typeck.rs` rejection tests pass; true in `check_program*` for explicit user-written `TypeHint(Type::Any)` annotations while keeping `Type::Unknown`/`Type::Error` strictly internal poison).
5. Update `src/typeck/lint/any_census.json` (removing the closed `effect_row.rs:718` entry) and `tests/any_policy.rs` current total count (369 → 368).
6. Register the 2 new tests in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test bidirectional_typeck --test effect_row_spec --test effect_row_receiver_environments --test any_policy --test core_architecture_guard --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/core src/typeck/rules/effects src/typeck/hir_hm src/typeck/lint/any_census.json tests/bidirectional_typeck.rs tests/any_policy.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "refactor(typeck): consolidate branch, type_util, and effect_row rules under core and rules/effects"
```

---

#### Slice P6-5: Implement `core` declaration prescanning, nominal layouts, trait hierarchy/coherence, and polymorphic two-stage signatures

**Goal:** Port declaration prescanning (`StructLayout`, `EnumLayout`, `TypeAlias`, `EffectSig`, `TraitDef`, `ImplDef`, `FnDef`, `KernelDef`, `MacroDef`, builtin value seeding, `ImportedModuleSymbols` injection) and two-stage signatures into `src/typeck/core/{prescan,signature}.rs` using `TypeId`/`SymbolId` and **zero** `Type::Any` fallbacks for unannotated signatures.

**Files:**
- Create: `src/typeck/core/prescan.rs`
- Create: `src/typeck/core/signature.rs`
- Modify: `src/typeck/core/mod.rs`
- Test: `tests/bidirectional_typeck.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `crate::typeck::rules::traits::{local_impl_records, duplicate_impls, impl_binders, impl_key}`, `crate::typeck::rules::effects`, `crate::typeck::modules::ImportedModuleSymbols`.
- Produces:
  - `Checker::with_imports(arena: &'arena mut TypeArena, imported: &ImportedModuleSymbols) -> Self`
  - `Checker::prescan_program(&mut self, program: &HirProgram)` (duplicate nominal check, impl coherence, builtin value seeding, effect-row pre-pass, fn/struct/enum/alias/effect/method signature prescanning, trait hierarchy cycle check, impl completeness check).
  - Polymorphic `MethodSignature` where unannotated method parameter/return types use fresh `TypeVarId::Meta` (`work_params`/`work_ret` generalized after body checking) instead of `Type::Any`!

- [ ] **Step 1: Write failing prescan/signature tests**

Add to `tests/bidirectional_typeck.rs`:
```rust
#[test]
fn core_prescan_rejects_duplicate_nominals_and_cyclic_supertraits() {
    let mut ids = NodeIdGen::new();
    let dup = mora::hir::parse_hir("struct Point { x: int }\nenum Point { A }\n", &mut ids).expect("parse");
    let out = mora::typeck::core::check_program(&dup);
    assert!(!out.errors.is_empty(), "duplicate struct/enum name must be rejected");

    let mut ids2 = NodeIdGen::new();
    let cyc = mora::hir::parse_hir("trait A : B { fn f(self) -> int }\ntrait B : A { fn g(self) -> int }\n", &mut ids2).expect("parse");
    let out2 = mora::typeck::core::check_program(&cyc);
    assert!(
        out2.errors.iter().any(|e| e.message.contains("cyclic")),
        "cyclic supertraits must be rejected: {:?}",
        out2.errors
    );
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test bidirectional_typeck core_prescan_rejects_duplicate_nominals_and_cyclic_supertraits`
Expected: FAIL (`core::check_program` does not prescan `StructDef`/`EnumDef`/`TraitDef` yet).

- [ ] **Step 3: Implement `prescan.rs` and `signature.rs`**

1. Implement `src/typeck/core/prescan.rs` (<500 effective lines): `collect_top_level_names`, `seed_ambient_effect_signatures` (using polymorphic `ForAll([T], fn(list<T>) -> T)` for `random_rand_choice` and `ForAll([T], fn(list<T>) -> list<T>)` for `random_shuffle` — zero `Type::Any`!), `check_duplicate_nominal_declarations`, `check_impl_coherence`, `seed_builtin_value_names`, `prescan_fn_defs`, `prescan_callable_decls`, `prescan_type_aliases`, `prescan_struct_layouts`, `prescan_enum_layouts`, `prescan_effect_signatures`, `check_trait_hierarchy`, `check_impl_trait_completeness`, `inject_imported`, `inject_imported_nominals`.
2. Implement `src/typeck/core/signature.rs` (<900 effective lines): `prescan_method_signatures`, `register_trait_methods`, `register_impl_methods`, `instantiate_trait_contract_type`, `resolve_declared_type`. Unannotated parameter/return types in trait/impl methods use `TypeVarId::Meta` (work variables resolved during body checking and generalized afterwards) — NEVER `unwrap_or(Type::Any)`.
3. Wire `prescan_program` into `core::check_program` and add `Checker::with_imports`.
4. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test bidirectional_typeck --test any_policy --test core_architecture_guard --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/core tests/bidirectional_typeck.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(typeck/core): add declaration prescanning, coherence, and polymorphic signatures"
```

---

#### Slice P6-6: Implement `core` bidirectional expression checking & inference for operators, collections, indexing, fields, casts, slices, pipes, and quasiquotes

**Goal:** Extend `src/typeck/core/{check,infer}.rs` to handle `Index`, `Field`, `DynTrait`, `NumericCast`, `TensorSlice`, `Pipe`, `Quasiquote`, full `Binary` (numeric tower with `pending_numerics`, tensor binary/matmul, list broadcast, operator trait overloads), full `Variable` (`Enum::Variant`, const/dtype/device witnesses), and full `List`/`Dict`/`Tuple`/`If`.

**Files:**
- Modify: `src/typeck/core/check.rs`
- Modify: `src/typeck/core/infer.rs`
- Modify: `src/typeck/core/mod.rs`
- Test: `tests/bidirectional_typeck.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `rules::numeric::{as_plan, result_type}`, `rules::tensor::{tensor_binary_rule, tensor_matmul_rule, tensor_slice_rule, list_binary_broadcast, promote_list_elem}`, `rules::builtins::dict_index_type`, `core::branch`.
- Produces: Bidirectional `check_expr` / `infer_expr` coverage for 18 of 26 `HirExprKind`s (all non-Call/MethodCall/Control/Unpack expressions), recording `expr_types`, `cast_conclusions`, and `Field` `method_resolutions`.

- [ ] **Step 1: Write failing bidirectional tests for casts, indexing, fields, slices, and pipes**

Add to `tests/bidirectional_typeck.rs`:
```rust
#[test]
fn core_checks_numeric_cast_dict_index_struct_field_and_pipe() {
    let mut ids = NodeIdGen::new();
    let src = r#"
struct Boxed { value: int }
fn inc(n: int) -> int { n + 1 }
let b = Boxed(value = 41)
let d: dict<string, int> = {"k": b.value}
let maybe: int | nil = d["k"]
let casted: result<int, CastError> = 1.9 as int
let piped: int = b.value |> inc
"#;
    let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
    let out = mora::typeck::core::check_program(&program);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
    assert!(!out.results.producer_census().is_empty());
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test bidirectional_typeck core_checks_numeric_cast_dict_index_struct_field_and_pipe`
Expected: FAIL (`Field`, `Index`, `NumericCast`, `Pipe` return `UnsupportedHir`).

- [ ] **Step 3: Implement expression rules in `check.rs` and `infer.rs`**

1. `NumericCast`: delegate to `rules::numeric::{as_plan, result_type}`, record `CastConclusion { source: TypeId, target: TypeId, kind: CastKind::As, plan: Some(plan) }`, constrain against `expected` in `check_expr`.
2. `Index`: `list<T>[int] -> T`, `dict<K, V>[K] -> dict_index_type(V)`, `string[int] -> char`, `bytes[int] -> Scalar(U8)`, `tuple[const_lit] -> elem_i`; check index operand against expected index type (`Type::Int` / `K`).
3. `Field`: resolve nominal `StructLayout` with generic instantiation, record `MethodResolution { member: Field, owner: Inherent, .. }`, validate field existence fail-closed.
4. `DynTrait`: validate `impl Trait for T`, record `CastConclusion { kind: DynTrait, .. }`, return `Type::TraitObject`.
5. `TensorSlice`: tensor receiver → `rules::tensor::tensor_slice_rule`, list/string/bytes → receiver type; check slice axis bounds are `int`.
6. `Binary`: add tensor binary/matmul (`rules::tensor`), list broadcast (`list_binary_broadcast`), trait operator overload (`Add`/`Sub`/`Mul`/`Div`/`Mod`, using trait table for `dyn Trait` — zero `Type::Any` fallback), and `pending_numerics` deferral for unconstrained numeric tower metavariables.
7. `Pipe` & `Quasiquote`: infer `left` and pass into `right` callee/value; infer `Quasiquote` segments and return `Type::String`.
8. Record every visited expression's `TypeId` in `recorded_exprs`.
9. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test bidirectional_typeck --test core_architecture_guard --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/core tests/bidirectional_typeck.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(typeck/core): implement bidirectional expr checking for ops, indexing, fields, casts, slices, and pipes"
```

---

#### Slice P6-7: Implement `core` full call resolution (`call.rs`) and unified method/trait/tensor/kernel dispatch (`method_dispatch.rs`)

**Goal:** Implement complete `HirExprKind::Call` (all 6 `HirCallee` forms, named/default args, struct/enum constructors, `Tensor::*` / `DynTensor::pack`, builtin & AD/resource builtins) and `HirExprKind::MethodCall` (full dispatch chain recording `MethodResolution`, `TraitResolution`, `CastConclusion`) in `src/typeck/core/{call,method_dispatch}.rs`.

**Files:**
- Create: `src/typeck/core/call.rs`
- Create: `src/typeck/core/method_dispatch.rs`
- Modify: `src/typeck/core/{mod,check,infer}.rs`
- Test: `tests/bidirectional_typeck.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `typeck::methods`, `typeck::builtin_methods`, `typeck::ext_methods`, `typeck::net_methods`, `typeck::trait_methods`, `typeck::rules::{tensor, numeric, traits, builtins}`, `typeck::kernel`.
- Produces:
  - `Checker::check_call(&mut self, id: NodeIdRef, callee: &HirCallee, args: &[HirExpr], named_args: &[(String, HirExpr)], expected: Option<TypeId>, span: Span) -> TypeId`
  - `Checker::check_method_call(&mut self, id: NodeIdRef, receiver: &HirExpr, method: &str, args: &[HirExpr], named_args: &[(String, HirExpr)], expected: Option<TypeId>, span: Span) -> TypeId`
  - Populates `recorded_method_resolutions`, `recorded_trait_resolutions`, `recorded_casts` with interned `TypeId`/`SymbolId`.

- [ ] **Step 1: Write failing bidirectional call & method dispatch tests**

Add to `tests/bidirectional_typeck.rs`:
```rust
#[test]
fn core_resolves_named_default_generic_and_trait_method_calls() {
    let mut ids = NodeIdGen::new();
    let src = r#"
trait Greet { fn hello(self) -> string }
struct User { name: string }
impl Greet for User { fn hello(self) -> string { self.name } }
fn add(a: int, b: int = 10) -> int { a + b }
let u = User(name = "mora")
let s: string = u.hello()
let n: int = add(b = 5, a = 3)
let ok: result<int, string> = Ok(n)
"#;
    let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
    let out = mora::typeck::core::check_program(&program);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test bidirectional_typeck core_resolves_named_default_generic_and_trait_method_calls`
Expected: FAIL (`MethodCall`, named args, default params, `Ok` constructor unsupported in `core`).

- [ ] **Step 3: Implement `call.rs` and `method_dispatch.rs` without `rule_gap` `Type::Any` fallbacks**

1. Create `src/typeck/core/call.rs` (<1300 eff lines):
   - All 6 `HirCallee` variants: `Name`, `GenericName` (with `Type`/`DType`/`Device`/`ConstInt` kind validation), `Var`, `Method`, `Evaluated`, `Builtin` (`Print`, `Assert`, `Not`, `Neg` with unary trait overload from trait table, `Length`).
   - Named/default parameter alignment via `fn_param_specs`; bidirectional checking of each positional & named argument against its parameter `TypeId` (`check_expr(arg, param_ty_id)`).
   - Struct constructors (positional + named + field default completeness check), Enum variant constructors (with bidirectional expected-enum type push into generic params!), `Tensor::*` associated constructors (using `DynTensor` / fresh `TypeVar` instead of `Type::any_tensor()`), `DynTensor::pack`.
   - Builtin calls via `typeck::methods::builtin_call_spec`, AD/resource builtins (`grad`, `value_and_grad`, `jvp`, `trace_dag`, `trace_value_and_grad_dag`, `try_call`, `memory_pool`, `kv_allocator`) with exhaustive match (no `_ => Type::Any`; `try_call` returns `Result<f_ret, string>`).
2. Create `src/typeck/core/method_dispatch.rs` (<1500 eff lines):
   - Exact dispatch chain: inherent impl → trait impl (most-derived via `rules::traits`) → trait default → `TraitMethodTable` → `builtin_methods` → module methods (`json`/`file`/`exec`/`math`/`stats`/`linalg`/`random`) → `ext_methods` → `net_methods`.
   - Special-cased tensor method checking (`rules::tensor::tensor_method_rule`, in-place mutation/autograd aliasing checks), GPU kernel `.launch`/`.emit_spirv_words` checks (`typeck::kernel`), numeric cast methods (`to_int`/`to_float`/`to_dtype`/`to`/`to_device`) recording `CastConclusion`.
   - Explicit `any` receiver rule (ONLY when receiver is explicitly `Type::Any` from user annotation, audited as explicit dynamic contract per ADR §6.3; closed receivers reject unknown methods with available-method suggestions).
   - Record `MethodResolution` & `TraitResolution` with `TypeId` and `SymbolId` on every checked call node.
3. Keep both files strictly `<= 1500` effective lines (well under the 2000-line budget).
4. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test bidirectional_typeck --test core_architecture_guard --test any_policy --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/core tests/bidirectional_typeck.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(typeck/core): implement full call resolution and unified method dispatch"
```

---

#### Slice P6-8: Implement `core` bidirectional closures, `Match`/patterns, `Spawn`, `Perform`, `Handle`, `Try`, and `Select`

**Goal:** Complete all control-flow and algebraic-effect expression checking in `src/typeck/core/{control,pattern}.rs`, including true bidirectional lambda checking (`check(Closure, Arrow(params, ret, eff))`) and expected-type pushing through `Match` arms, `Handle` bodies, `Try` payloads, and `Spawn` targets.

**Files:**
- Create: `src/typeck/core/control.rs`
- Create: `src/typeck/core/pattern.rs`
- Modify: `src/typeck/core/{mod,check,infer}.rs`
- Test: `tests/bidirectional_typeck.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `core::branch::decide_branch_join`, `rules::effects`, `core::call`, `core::method_dispatch`.
- Produces:
  - `Checker::check_closure(&mut self, type_params: &[String], params: &[HirParam], body: &HirStmt, expected: Option<TypeId>, span: Span) -> TypeId`
  - `Checker::check_match(&mut self, scrutinee: &HirExpr, arms: &[HirMatchArm], expected: Option<TypeId>, span: Span) -> TypeId`
  - `Checker::check_spawn`, `Checker::check_perform`, `Checker::check_handle`, `Checker::check_try`, `Checker::infer_select`.

- [ ] **Step 1: Write failing bidirectional closure, match, effect, and spawn tests**

Add to `tests/bidirectional_typeck.rs`:
```rust
#[test]
fn core_pushes_expected_arrow_into_unannotated_closure_and_checks_match_effects_and_spawn() {
    let mut ids = NodeIdGen::new();
    let src = r#"
effect Ask() -> int
fn apply_int(f: fn(int) -> int, x: int) -> int { f(x) }
let doubled: int = apply_int(fn(n) { n + n }, 21)
let matched: int | nil = match doubled {
  42 => nil
  other => other
}
let handled: int = handle Ask {
  perform Ask() + 1
} with |k| {
  k(41)
}
let h: task_handle<int> = spawn apply_int(fn(x) { x }, 7)
"#;
    let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
    let out = mora::typeck::core::check_program(&program);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test bidirectional_typeck core_pushes_expected_arrow_into_unannotated_closure_and_checks_match_effects_and_spawn`
Expected: FAIL (`Match`, `Perform`, `Handle`, `Spawn` unsupported; `Closure` ignores expected arrow params).

- [ ] **Step 3: Implement `control.rs` and `pattern.rs`**

1. In `src/typeck/core/control.rs` (<850 eff lines):
   - **Bidirectional `check_closure`**: when `expected` resolves to `Type::Arrow(p1, Type::Arrow(p2, ..., ret, eff), _)` (unrolled to `params.len()`), push each `pi` into unannotated closure parameter `i` (instead of minting unconstrained metas!) and run `check_stmt(body, ret)`. When `expected` is `None`, mint fresh metas and generalize. Handle default parameters and explicit `type_params`.
   - **`check_match`**: infer `scrutinee`, check pattern exhaustiveness/variant arity via `pattern.rs`, bind pattern variables from scrutinee type, check guard against `Type::Bool`; in `check` mode push `expected` into every arm body, in `infer` mode join arm types via `branch::decide_branch_join`.
   - **`check_try`**: unwrap `Result<T, E>`, `T | nil`, or nominal `Result`/`Option`; verify enclosing callable return type accepts propagation (`Result<_, E>` or `_ | nil`); in `check` mode constrain unwrapped `T <: expected`.
   - **`check_perform` & `check_handle`**: check `Perform` args against `EffectSignature.params` via `check_expr`; in `Handle`, bind `k_param` (`resume`) and handler params, check `body` against `expected` (when present) and return body type.
   - **`check_spawn`**: if `expected` is `TaskHandle<T>`, push `T` into `Call`/`MethodCall`/`Expr` target; for bare `Closure`/`Task`/`Builtin` expression target, mint fresh `TypeVar` (no `Type::Any` fallback); record method resolution on `spawn_id`.
   - **`infer_select`**: check `Recv` channel (`Channel<T>`), `Send` channel + value (`val <: T`), `Timeout` ms (`int | float`), `Default` body.
2. In `src/typeck/core/pattern.rs` (<560 eff lines):
   - Port all 10 `HirPattern` variants (`Wildcard`, `Variable`, `Literal`, `Tuple`, `List`, `ListVec`, `Dict`, `TypeAscription`, `Variant`, `Struct`), variant-existence/arity diagnostics, and match exhaustiveness checks.
3. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test bidirectional_typeck --test core_architecture_guard --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/core tests/bidirectional_typeck.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(typeck/core): add bidirectional closures, match patterns, effects, try, spawn, and select"
```


---

#### Slice P6-9: Implement `core` `Unpack`/Skolem escape checking (`unpack.rs`) and complete statement checker (`stmt.rs`, all 30 `HirStmtKind`s)

**Goal:** Reach 100% coverage of all 26 `HirExprKind` variants (adding `Unpack` with existential Skolem escape & witness provenance checking) and all 30 `HirStmtKind` variants (replacing `hir_hm/stmt.rs` & `hir_hm/expr/unpack.rs`).

**Files:**
- Create: `src/typeck/core/unpack.rs`
- Create: `src/typeck/core/stmt.rs`
- Modify: `src/typeck/core/{mod,check,infer}.rs`
- Test: `tests/bidirectional_typeck.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `core::{check, infer, call, method_dispatch, control, pattern, branch}`, `typeck::kernel` (`check_kernel_def`), `rules::{effects, tensor, numeric}`.
- Produces:
  - `Checker::check_unpack(&mut self, id: NodeIdRef, scrutinee: &HirExpr, type_vars: &[String], val_var: &str, body: &HirStmt, expected: Option<TypeId>, span: Span) -> TypeId`
  - `Checker::check_stmt(&mut self, stmt: &HirStmt, expected: Option<TypeId>) -> TypeId` (handles all 30 `HirStmtKind` variants cleanly, returning `Type::Unit` for declaration/imperative statements and checking/inferring expression-valued blocks/returns).

- [ ] **Step 1: Write failing tests for `Unpack` Skolem escape, `Let` mutability/`Assign`, `While`/`Loop`/`Break`, `KernelDef`, and `Defer`/`NoGrad`**

Add to `tests/bidirectional_typeck.rs`:
```rust
#[test]
fn core_rejects_unpack_skolem_escape_and_checks_statements() {
    let mut ids = NodeIdGen::new();
    let escape_src = r#"
let d = DynTensor::pack(Tensor::zeros([2, 3]))
let leaked = unpack d as <D, S, V>(t) { t }
"#;
    let escape_prog = mora::hir::parse_hir(escape_src, &mut ids).expect("parse");
    let escape_out = mora::typeck::core::check_program(&escape_prog);
    assert!(
        !escape_out.errors.is_empty(),
        "skolem type variable escaping unpack body must fail type checking"
    );

    let mut ids2 = NodeIdGen::new();
    let stmt_src = r#"
fn sum_to(n: int) -> int {
    let mut acc = 0
    let mut i = 0
    while i < n {
        acc = acc + i
        i = i + 1
    }
    return acc
}
let total: int = sum_to(5)
"#;
    let stmt_prog = mora::hir::parse_hir(stmt_src, &mut ids2).expect("parse");
    let stmt_out = mora::typeck::core::check_program(&stmt_prog);
    assert!(stmt_out.errors.is_empty(), "errors: {:?}", stmt_out.errors);
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test bidirectional_typeck core_rejects_unpack_skolem_escape_and_checks_statements`
Expected: FAIL (`Unpack`, `While`, `Assign`, `Return` unsupported in `core`).

- [ ] **Step 3: Implement `unpack.rs` and `stmt.rs`**

1. Create `src/typeck/core/unpack.rs` (<260 eff lines):
   - Mint rigid Skolem parameters for `unpack <scrutinee> as <D, S, V>(val) { body }` (binding dtype, shape, and device witnesses on `DynTensor`), push `expected` into `body` when present, resolve final body type, and reject any Skolem `TypeVarId` / `ShapeVar` / `DeviceVar` escaping the `unpack` scope.
2. Create `src/typeck/core/stmt.rs` (<1550 eff lines):
   - Cover every one of the 30 `HirStmtKind` variants exhaustively (no wildcard `_ =>`):
     - `Expr(e)` → `check_expr(e, expected)` or `infer_expr(e)`
     - `Let { name, mutable, type_hint, value, init_body, .. }` → if `type_hint` is present, resolve it to `expected_ty: TypeId` and call **`check_expr(value, expected_ty)`** (true bidirectional checking!); if absent, `infer_expr(value)` and apply value-restriction `generalize_id` when `is_generalizable_value(value)`. Record `bindings[stmt.id] = ty_id`, intern `name` into `self.symbols`, track mutability in `self.mutable_vars`, check `init_body` if present.
     - `Assign { target, value }` → check mutability (reject immutable variable / immutable field reassignment), check `value` against target `TypeId` (`check_expr(value, target_ty)`).
     - `Block(stmts)` → scoped environment, propagate `expected` into tail statement, record block `TypeId`.
     - `Return(opt_expr)` → check `opt_expr` against enclosing function's return `TypeId` (or `Type::Unit`), unify with `current_return_ty`.
     - `FnDef` → push fn scope, bind params (with default-value bidirectional checking against param `TypeId`), check body against declared return `TypeId` (or unify inferred body type with fresh return meta), pop scope, check declared vs inferred effect row (`rules::effects`).
     - `ImplDef` → check each method body with `self: target_ty`, trait contract parameter/return `TypeId`s (using `TypeVarId::Meta` generalized after body checking when unannotated — zero `Type::Any`), record `method_return_types` & `method_effect_rows`.
     - `TraitDef` → check default method bodies with `self: Type::TypeVar(self_tv)` and supertrait bounds.
     - `StructDef` → validate `@tag` attributes, default field expressions (`check_expr(default, field_ty)`), recursive cycle guard.
     - `EnumDef`, `TypeAlias`, `EffectDef`, `ModDecl`, `UseDecl`, `Import` → validate declared types/exports/module bindings (no silent `Type::Any` fallback).
     - `While`, `Loop`, `Break`, `Continue` → check `While` condition against `Type::Bool`, track loop label stack (`break 'label value` unifies with loop result `TypeId`), check `Break` value against enclosing loop `expected`.
     - `KernelDef` → delegate directly to `crate::typeck::kernel::check_kernel_def` (single owner; record `kernel_signatures`).
     - `MacroDef` → reject unexpanded macro invocation / validate declaration metadata (macros already expanded by `r#macro` before `elaborate`).
     - `NoGrad(body)` → check `body` with autograd-disabled context.
     - `Defer(body)` → check `body` in defer context (reject `return`/`break`/`continue` escaping `defer`).
     - `Parallel(stmts)` / `Worker(stmts)` → check branches/body, enforce concurrency effect rules.
     - `Transaction { body, .. }` → check transaction body and effect bounds.
     - `Eval(expr)` / `Aggregate { .. }` / `Select(arms)` → check structured query/select statements without `Type::Any` fallbacks.
     - `TaskDef` → rejected cleanly if encountered (grammar v2 already rejects `task` statements in CST/HIR).
   - Keep `stmt.rs` strictly `<= 1600` effective lines (split `stmt_decls.rs` if approaching 1600 to stay well below `FILE_BUDGET_LINES = 2000`).
3. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test bidirectional_typeck --test core_architecture_guard --test any_policy --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/core tests/bidirectional_typeck.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(typeck/core): implement unpack skolem checking and full 30-variant statement checker"
```

---

#### Slice P6-10: Implement `core` finalization (`finish.rs`), module-aware entry points, and full conformance parity gate

**Goal:** Complete `src/typeck/core/finish.rs` and the 4 production entry points (`check_program`, `check_program_with_modules`, `check_program_with_imported`, `check_module`) producing fully substituted, arena-interned `CoreCheckOutput` + `TypeckResults`, and verify end-to-end parity across all 10 `tests/conformance/*.mora` fixtures before switching production.

**Files:**
- Create: `src/typeck/core/finish.rs`
- Modify: `src/typeck/core/mod.rs`
- Test: `tests/bidirectional_typeck.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `core::{prescan, stmt, solver, rules::effects, rules::tensor}`, `typeck::modules::{hir, graph, VirtualModules, ImportedModuleSymbols}`.
- Produces:
  - `pub struct CoreCheckOutput` (exact fields from §2.2).
  - `pub fn check_program(program: &HirProgram) -> CoreCheckOutput`
  - `pub fn check_program_with_modules(program: &HirProgram, virtual_modules: Option<&VirtualModules>) -> CoreCheckOutput`
  - `pub fn check_program_with_imported(program: &HirProgram, imported: &ImportedModuleSymbols) -> CoreCheckOutput`
  - `pub fn check_module(program: &HirProgram, imported: &ImportedModuleSymbols) -> CoreCheckOutput`

- [ ] **Step 1: Write failing parity test running `core::check_program_with_modules` over all 10 conformance fixtures and checking `TypeckResults` completeness**

Add to `tests/bidirectional_typeck.rs`:
```rust
#[test]
fn core_checks_all_ten_conformance_fixtures_with_populated_interned_results() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance");
    let mut fixtures: Vec<_> = std::fs::read_dir(&dir)
        .expect("read tests/conformance")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "mora"))
        .collect();
    fixtures.sort();
    assert_eq!(fixtures.len(), 10, "expected 10 conformance fixtures");

    for path in fixtures {
        let src = std::fs::read_to_string(&path).expect("read fixture");
        let mut ids = NodeIdGen::new();
        let hir = mora::hir::parse_hir(&src, &mut ids)
            .unwrap_or_else(|e| panic!("parse {}: {:?}", path.display(), e));
        let expanded = mora::r#macro::expand_macros(hir, &mut ids)
            .unwrap_or_else(|e| panic!("macro {}: {:?}", path.display(), e));
        let out = mora::typeck::core::check_program_with_modules(&expanded, None);
        assert!(
            out.errors.is_empty(),
            "core errors on {}: {:?}",
            path.display(),
            out.errors
        );
        assert!(
            !out.results.arena().is_empty(),
            "arena must be populated for {}",
            path.display()
        );
        assert!(
            !out.results.symbols().is_empty(),
            "symbol table must be populated for {}",
            path.display()
        );
    }
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test bidirectional_typeck core_checks_all_ten_conformance_fixtures_with_populated_interned_results`
Expected: FAIL (`check_program_with_modules` / `finish.rs` not implemented yet).

- [ ] **Step 3: Implement `finish.rs` and the module-aware `core` entry points**

1. Create `src/typeck/core/finish.rs` (<500 eff lines):
   - `Checker::finish(&mut self, program: &HirProgram) -> CoreCheckOutput`:
     1. Run `flush_numerics()` (resolving pending numeric tower constraints with final substitution).
     2. Run `rules::effects::refresh_effect_rows` over `fn_effect_rows`, `method_effect_rows`, `method_dispatch_rows`, and validate declared vs inferred effect contracts (impl-vs-trait effect conformance, main/top-level pure/ambient rules).
     3. Apply final `Substitution` via `self.arena` (`apply_id` / `apply_effect_row_id` / `apply_shape_id` / `apply_device_id`) across every recorded table and write directly into `TypeckResults::with_arena(arena, symbols)`:
        - `expr_types`, `bindings`, `expr_effects`, `fn_return_types`, `method_return_types`, `method_effect_rows`, `method_resolutions`, `trait_resolutions`, `cast_conclusions`, `constant_conclusions`, `tensor_witnesses`, `tensor_lowering_plans`, `kernel_signatures`, `module_exports`, `macro_origins`, `diagnostics`.
     4. Build `top_bindings: Vec<(SymbolId, TypeId)>`, `diagnostics: Vec<Diagnostic>` (from `self.errors` via `TypeError::diagnostic` + non-blocking lints), `imported_infos`, and `known_named_types`.
2. In `src/typeck/core/mod.rs`, implement `check_program`, `check_program_with_modules`, `check_program_with_imported`, and `check_module` (matching `hir_hm/api.rs` module resolution semantics by calling `typeck::modules::hir::resolve_imports_for_program` when `virtual_modules` is supplied).
3. Ensure `tests/bidirectional_typeck.rs` passes all 10 conformance fixtures with 0 errors and all lowering tests on `core`'s `TypeckResults` succeed.
4. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test bidirectional_typeck --test core_architecture_guard --test any_policy --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/core tests/bidirectional_typeck.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(typeck/core): add finalization, module-aware entry points, and conformance parity"
```

---

#### Slice P6-11 (ATOMIC CUTOVER): Switch production (`elaborate.rs`, `modules/hir.rs`) to `typeck::core` and delete `src/typeck/hir_hm/`

**Goal:** Eliminate dual-track completely in a single atomic commit (ADR §13.1 #7): wire `src/typeck/elaborate.rs` and `src/typeck/modules/hir.rs` to `typeck::core`, migrate all 59 unit tests from `src/typeck/hir_hm/tests.rs` to `src/typeck/core/tests.rs`, update all 15 integration tests + `src/test_support.rs`, delete `src/typeck/hir_hm/` completely, and lock its permanent absence in `tests/core_architecture_guard.rs` and `docs/core-kernel-contract.md`.

**Files:**
- Modify: `src/typeck/elaborate.rs` (all 6 functions + `populate_result_tables` consume `core::CoreCheckOutput` directly)
- Modify: `src/typeck/modules/hir.rs:275` (`hir_hm::infer_module` → `core::check_module`)
- Modify: `src/common/results.rs:492-522` (`PRODUCER_CENSUS` paths → `src/typeck/core/finish.rs`)
- Modify: `src/typeck/mod.rs` (remove `pub mod hir_hm;`)
- Modify: `src/test_support.rs:336,816` (`hir_hm::infer_program*` → `core::check_program*`)
- Create: `src/typeck/core/tests.rs` (migrated 59 unit tests from `src/typeck/hir_hm/tests.rs`, preserving exact test function names and behaviors)
- Delete: `src/typeck/hir_hm/` (entire directory: `mod.rs`, `api.rs`, `env.rs`, `diagnostics.rs`, `prescan.rs`, `signature.rs`, `stmt.rs`, `pattern.rs`, `method_dispatch.rs`, `expr/{mod,builtin,call,control,unpack}.rs`, `tests.rs`)
- Modify (15 integration test files, replacing `mora::typeck::hir_hm` imports with `mora::typeck::core`):
  `tests/conformance_matrix.rs`, `tests/dict_index_nullable.rs`, `tests/effect_row_receiver_environments.rs`, `tests/effect_row_spec.rs`, `tests/hir_hm_coverage_report.rs`, `tests/hir_hm_effects.rs`, `tests/hir_hm_family3.rs`, `tests/hir_hm_family4.rs`, `tests/hir_hm_family6.rs`, `tests/lowering_new_path.rs`, `tests/lowering_typed_results.rs`, `tests/r2_vertical_slice.rs`, `tests/tensor_rules_v2.rs`, `tests/trait_effect_v2.rs`, `tests/typeck_results_contract.rs`
  *(Note: keeping the 5 `tests/hir_hm_*.rs` filenames avoids 69 noisy file-rename ledger entries while updating their bodies to test `typeck::core`.)*
- Modify: `src/typeck/lint/any_census.json`, `tests/any_policy.rs` (remove all remaining 21 `hir_hm` `rule_gap` entries and relocate any `explicit_contract` entries from `hir_hm/` to their exact lines in `core/`)
- Modify: `tests/core_architecture_guard.rs` (add `"src/typeck/hir_hm"` to `LEGACY_STACK_PATHS` and `"hir_hm"` to `LEGACY_SYMBOLS`, add `production_typeck_uses_bidirectional_core_only` test)
- Modify: `docs/core-kernel-contract.md` (add `src/typeck/hir_hm` to §8 deletion list and update §2 row 4 + §3 `elaborate` row so `core_architecture_guard` passes immediately)
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`, `tests/test_classification.json`

**Interfaces:**
- Consumes: `typeck::core::{check_program, check_program_with_modules, check_program_with_imported, check_module, CoreCheckOutput}`.
- Produces: Single production type checker (`src/typeck/core/**`); zero `src/typeck/hir_hm/**` files or production references.

- [ ] **Step 1: Add the failing cutover guard in `tests/core_architecture_guard.rs`**

Add `"src/typeck/hir_hm"` to `LEGACY_STACK_PATHS` (`tests/core_architecture_guard.rs:33`) and add test:
```rust
#[test]
fn production_typeck_uses_bidirectional_core_only() {
    assert!(
        !repo_path("src/typeck/hir_hm").exists(),
        "legacy hir_hm checker directory must be deleted"
    );
    let elaborate = read_text("src/typeck/elaborate.rs");
    assert!(
        elaborate.contains("crate::typeck::core::"),
        "src/typeck/elaborate.rs must call crate::typeck::core"
    );
    assert!(
        !elaborate.contains("hir_hm"),
        "src/typeck/elaborate.rs must not reference hir_hm"
    );
    let mod_hir = read_text("src/typeck/modules/hir.rs");
    assert!(
        mod_hir.contains("crate::typeck::core::check_module"),
        "src/typeck/modules/hir.rs must call crate::typeck::core::check_module"
    );
    for file in src_files() {
        assert_eq!(
            file.count_lines_with("hir_hm"),
            0,
            "production source {} must not reference hir_hm",
            file.rel
        );
    }
}
```

- [ ] **Step 2: Run guard to verify failure before cutover**

Run: `cargo test --test core_architecture_guard production_typeck_uses_bidirectional_core_only`
Expected: FAIL (`src/typeck/hir_hm` exists and `elaborate.rs` calls `hir_hm`).

- [ ] **Step 3: Perform atomic production cutover and delete `src/typeck/hir_hm/`**

1. Update `src/typeck/elaborate.rs`: replace all 6 `hir_hm::infer_program*` call sites (`:44,57,86,94,154,179,205`) with `crate::typeck::core::{check_program_with_modules, check_program_with_imported}`. Since `CoreCheckOutput.results` is already a populated `TypeckResults`, simplify `populate_result_tables` to only merge `module_exports`, `macro_origins`, and `validate_public_signatures`.
2. Update `src/typeck/modules/hir.rs:275`: replace `crate::typeck::hir_hm::infer_module` with `crate::typeck::core::check_module`.
3. Update `src/common/results.rs:492-522`: point `PRODUCER_CENSUS` `producer_file` entries to `src/typeck/core/finish.rs` (and `src/typeck/elaborate.rs` for module exports / macro origins).
4. Migrate all 59 `#[test]` functions from `src/typeck/hir_hm/tests.rs` into `src/typeck/core/tests.rs` (`#[cfg(test)] mod tests;` in `src/typeck/core/mod.rs`), preserving each function name and assertion semantics over `core::check_program*`.
5. Update `src/test_support.rs:336,816` and all 15 integration test files listed above to call `mora::typeck::core::{check_program, check_program_with_modules, check_program_with_imported, check_module}`.
6. Remove `pub mod hir_hm;` from `src/typeck/mod.rs` and delete the entire `src/typeck/hir_hm/` directory.
7. Update `src/typeck/lint/any_census.json` and `tests/any_policy.rs:180-197`: remove all deleted `src/typeck/hir_hm/**` entries (21 remaining `rule_gap`s — total `rule_gap` drops from 121 to **100**; update `occurrences.len()` and `file_counts.len()` to exact post-cutover totals).
8. Update `docs/core-kernel-contract.md` (§2 row 4, §3 `elaborate` row, §8 deletion table & `LEGACY_STACK_PATHS` list adding `src/typeck/hir_hm`).
9. Update A10 ledger & test classification:
   - In `tests/frontend_rewrite_test_migration.json`: register all 59 migrated unit tests as `category: "migrated_to_new_frontend"` (`test_name: "src/typeck/hir_hm/tests.rs::<fn>"`, `replacement: "src/typeck/core/tests.rs::<fn>"`, `related_item: "ADR-frontend-type-system-rewrite §6.1"`), plus the new `added` guard test `tests/core_architecture_guard.rs::production_typeck_uses_bidirectional_core_only`.
   - In `tests/frontend_rewrite_test_migration.rs`: increment `EXPECTED_NEW_PASSED` by `+1` (the 59 migrated tests are net-0 by A10 rule 3).
   - In `tests/test_classification.json`: move the `src/typeck/hir_hm/tests.rs` entry to `src/typeck/core/tests.rs`.

- [ ] **Step 4: Full-suite verification at cutover boundary**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets -j 1 --no-fail-fast
```
Expected: ALL tests PASS, 0 failures, 0 warnings. Every single existing contract, defect probe (70/70), conformance fixture (10/10), stdlib test, LSP test, and guard passes on `typeck::core` alone.

- [ ] **Step 5: Commit**

```powershell
git add -A src/typeck src/common/results.rs src/test_support.rs tests docs/core-kernel-contract.md
git commit -m "refactor(typeck): cut over production to bidirectional core and delete hir_hm"
```

---

### Stage C — `SymbolId` Unification Across Symbol Tables, Lowering, Bytecode, and VM (ADR §4.1)

#### Slice P6-12: Eliminate `mir::control::ir::SymId` & duplicate `SymbolTable` in favor of `common::ids::{SymbolId, SymbolTable}`

**Goal:** Make `crate::common::ids::{SymbolId, SymbolTable}` the single symbol identity and table across all MIR IR, lowering, optimization, liveness, and bytecode codec modules, deleting the duplicate `SymId` / `SymbolTable` definitions in `src/mir/control/ir/mod.rs:26-108`.

**Files:**
- Modify: `src/mir/control/ir/mod.rs` (delete `SymId` and `SymbolTable`; `pub use crate::common::ids::{SymbolId, SymbolTable};`)
- Modify: `src/mir/control/mod.rs` (re-export `SymbolId` instead of `SymId`)
- Modify: `src/mir/control/ir/{inst,program}.rs`
- Modify: `src/mir/control/{liveness,opt}.rs`
- Modify: `src/mir/control/codec/{encode,decode}.rs`
- Modify: `src/mir/control/lower/{mod,exports,expr,state,stmt}.rs`
- Modify: `src/runtime/vm/{engine,continuation,builtins,mod}.rs` (mechanical type rename `SymId` → `SymbolId`, keeping line counts unchanged)
- Modify: `src/test_support.rs`
- Modify: `tests/spec_ebnf_surface.rs`, `tests/ssa_copy_lowering.rs`, `tests/unit_stmt_regfile.rs`
- Modify: `tests/core_architecture_guard.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `crate::common::ids::{SymbolId, SymbolTable}`.
- Produces: Zero `SymId` definitions or references anywhere in `src/` or `tests/`; all `ControlInst`, `ControlFunction`, `UpvalueDesc`, `GlobalMeta::sym`, `ControlProgram::symbols`, and codec symbol serialization use `crate::common::ids::SymbolId`.

- [ ] **Step 1: Write failing guard asserting `SymId` does not exist and `SymbolTable` has unique home in `src/common/ids.rs`**

Add to `tests/core_architecture_guard.rs`:
```rust
#[test]
fn symbol_id_and_symbol_table_have_single_home_in_common_ids() {
    let files = src_files();
    for file in &files {
        assert_eq!(
            file.count_lines_with("SymId"),
            0,
            "duplicate SymId remains in {}",
            file.rel
        );
    }
    let defs = definition_lines_containing(&files, "pub struct SymbolTable");
    assert_eq!(defs.len(), 1, "expected 1 SymbolTable definition: {defs:?}");
    assert_eq!(defs[0].0, "src/common/ids.rs");
}
```

- [ ] **Step 2: Run guard to verify failure**

Run: `cargo test --test core_architecture_guard symbol_id_and_symbol_table_have_single_home_in_common_ids`
Expected: FAIL (`src/mir/control/ir/mod.rs` defines `SymId` and duplicate `SymbolTable`).

- [ ] **Step 3: Unify `SymId` → `common::ids::SymbolId` and `SymbolTable`**

1. In `src/mir/control/ir/mod.rs`, delete `pub struct SymId(pub u32)` (`:26-30`) and `pub struct SymbolTable` (`:54-108`); replace with `pub use crate::common::ids::{SymbolId, SymbolTable};`.
2. Replace `SymId` with `SymbolId` across `src/mir/control/**`, `src/runtime/vm/**`, `src/test_support.rs`, and the 3 test files (`tests/{spec_ebnf_surface,ssa_copy_lowering,unit_stmt_regfile}.rs`).
3. In `src/mir/control/codec/{encode,decode}.rs`, serialize `SymbolId` using `sym.get()` / `SymbolId::new(raw)` (wire format remains 100% byte-identical for v7 in this slice!).
4. Verify `RUNTIME_BASELINE` is unchanged (mechanical `SymId` → `SymbolId` adds 0 lines).
5. Register the new guard test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test core_architecture_guard --test bytecode_v7 --test ssa_copy_lowering --test unit_stmt_regfile --test spec_ebnf_surface --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/mir/control src/runtime/vm src/test_support.rs tests
git commit -m "refactor(mir): unify SymId and SymbolTable onto common::ids::SymbolId"
```

---

#### Slice P6-13: Thread coherent `SymbolId`s from `TypeckResults` through `ProgramLowerer` into `ControlProgram` and VM lookups

**Goal:** Preserve stable `SymbolId` identity end-to-end from `typeck::core` → `TypeckResults::symbols` → `ProgramLowerer` → `ControlProgram::symbols` → `runtime::vm` so symbol IDs resolved in type checking match the IDs emitted in bytecode and consumed by the VM.

**Files:**
- Modify: `src/mir/control/lower/state.rs` (seed `ProgramLowerer::symbols` from `results.symbols().clone()` in `ProgramLowerer::new`)
- Modify: `src/mir/control/lower/exports.rs` (consume `ModuleExportConclusion.names: Vec<SymbolId>` directly instead of re-interning strings)
- Modify: `src/mir/control/lower/expr.rs` (consume `MethodResolution.method: SymbolId` and `TraitResolution.{trait_name, method}: SymbolId` directly)
- Modify: `src/runtime/vm/mod.rs` (store `ModuleGlobals` indexed or resolved via `SymbolId` where appropriate; keep effective lines `<= 205`)
- Test: `tests/lowering_typed_results.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `TypeckResults::symbols()`, `MethodResolution.method: SymbolId`, `ModuleExportConclusion.names: Vec<SymbolId>`.
- Produces: Coherent `SymbolId` equality invariant `results.symbols().lookup(name) == prog.symbols.lookup(name)` for every type-checked declaration and call site.

- [ ] **Step 1: Write failing coherence test in `tests/lowering_typed_results.rs`**

Add to `tests/lowering_typed_results.rs`:
```rust
#[test]
fn lowering_preserves_typeck_symbol_ids_into_control_program() {
    let src = r#"
struct Counter { val: int }
impl Counter { fn inc(self) -> int { self.val + 1 } }
let c = Counter(val = 41)
let out = c.inc()
"#;
    let compiled = mora::pipeline::compile_source(src, None, mora::pipeline::OptLevel::None)
        .expect("compile");
    let typeck_syms = compiled.typed_hir.results().symbols();
    let control_syms = &compiled.control.symbols;
    for name in ["Counter", "val", "inc", "c", "out"] {
        let tid = typeck_syms
            .lookup(name)
            .unwrap_or_else(|| panic!("typeck missing symbol {name}"));
        let cid = control_syms
            .lookup(name)
            .unwrap_or_else(|| panic!("control program missing symbol {name}"));
        assert_eq!(tid, cid, "SymbolId drifted across lowering for {name}");
    }
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test lowering_typed_results lowering_preserves_typeck_symbol_ids_into_control_program`
Expected: FAIL (`ProgramLowerer::new` creates a fresh empty `SymbolTable`, so IDs differ from `typeck_syms`).

- [ ] **Step 3: Seed `ProgramLowerer::symbols` from `TypeckResults::symbols()`**

1. In `src/mir/control/lower/state.rs::ProgramLowerer::new`, initialize `symbols: results.symbols().clone()` instead of `SymbolTable::new()`.
2. In `src/mir/control/lower/expr.rs`, when emitting `ControlInst::MethodCall` / `ProjectField` from a `MethodResolution` or `TraitResolution`, pass `resolution.method` (already a `SymbolId` present in `self.symbols`) directly instead of re-interning string slices.
3. In `src/mir/control/lower/exports.rs`, use `export.names` (`Vec<SymbolId>`) directly when constructing `GlobalMeta`.
4. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test lowering_typed_results --test bytecode_v7 --test core_architecture_guard --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/mir/control/lower src/runtime/vm tests/lowering_typed_results.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(mir/lower): preserve typeck SymbolIds coherently into ControlProgram"
```

---

#### Slice P6-14 (GATED ON OD-2): Eliminate remaining raw `String` symbol identities in `GlobalMeta` and `CompiledPattern` (bytecode v8 under OD-2 Option A)

> **Human Decision Gate — OD-2**: Before executing this slice, confirm **OD-2** in §6.1:
> - **Option A (Recommended, planned below)**: Convert `GlobalMeta.name` and `CompiledPattern` symbol fields (`Dict` keys, `TypeAscription.ty_name`, `Variant.{enum_name, variant}`, `Struct.{name, fields}`) from raw `String` to `SymbolId`, bump `BYTECODE_VERSION` `7 -> 8` (rejecting both v6 and v7 fixtures before payload decode), and amend ADR §10 & §13.1 #6 (`v7` → `v8`). This satisfies ADR §4.1 literally ("运行时字节码只消费符号 ID").
> - **Option B (Wire-v7 compatible)**: Skip wire format changes in `GlobalMeta` / `CompiledPattern`, keep `BYTECODE_VERSION = 7`, and document `GlobalMeta.name` and `CompiledPattern` strings as explicit ADR §4.1 exception (requires ADR amendment). If Option B is chosen, this slice becomes a doc-only ADR amendment + guard update and skips codec/VM edits.

**Goal (under OD-2 Option A):** Eliminate every raw `String` symbol identity from `GlobalMeta` and `CompiledPattern` in `ControlProgram` so bytecode and VM consume **only** `SymbolId` (resolved through `ControlProgram::symbols`), bumping `MORABC02` wire version from 7 to 8 with strict rejection of v6 and v7 before payload decode.

**Files (under OD-2 Option A):**
- Modify: `src/mir/control/ir/mod.rs` (`GlobalMeta { pub sym: SymbolId, pub name_sym: SymbolId, pub is_export: bool, pub is_pub: bool }`; `CompiledPattern` symbol fields → `SymbolId`)
- Modify: `src/mir/control/lower/{exports,pattern}.rs` (intern pattern & export alias symbols into `self.symbols`)
- Modify: `src/mir/control/codec/{mod,encode,decode}.rs` (`BYTECODE_VERSION = 8`; encode/decode `GlobalMeta.name_sym` and `CompiledPattern` `SymbolId`s as `var_u32` instead of length-prefixed UTF-8 strings)
- Modify: `src/runtime/vm/{mod,engine,builtins}.rs` (replace `meta.name` reads with `prog.symbols.resolve(meta.name_sym)`, within `RUNTIME_BASELINE` headroom)
- Modify: `src/runtime/vm/value_ops/pattern.rs` (**CRITICAL: 0-line headroom — 256/256 in `RUNTIME_BASELINE`!** Thread `symbols: &SymbolTable` parameter into `match_pattern` and resolve `SymbolId` via `symbols.resolve(*id)` while tightening/inlining formatting so effective line count stays **`<= 256`**!)
- Create: `tests/fixtures/r5_ssa_equivalence_v7.morac` (captured checksum-valid v7 fixture before bumping codec to v8, used to verify v7 is rejected before payload decode)
- Modify: `tests/bytecode_v7.rs` (verify v8 round-trip AND rejection of both v6 and v7 fixtures before payload decode)
- Modify: `tests/core_architecture_guard.rs` (bump `BYTECODE_VERSION` constant 7 → 8 at lines `:19,2709,2815`; add `bytecode_ir_contains_no_raw_symbol_strings` guard)
- Modify: `docs/decisions/frontend-type-system-rewrite.md` (§10, §13.1 #6 amendment v7 → v8, authorized by OD-2 Option A decision)
- Modify: `docs/core-kernel-contract.md` (v7 → v8)
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `crate::common::ids::{SymbolId, SymbolTable}`.
- Produces:
  - `GlobalMeta { pub sym: SymbolId, pub name_sym: SymbolId, pub is_export: bool, pub is_pub: bool }` (zero `String` fields).
  - `CompiledPattern` variants carrying `SymbolId` for `Dict` keys, `TypeAscription.ty_sym`, `Variant.{enum_sym, variant_sym}`, `Struct.{name_sym, fields: Vec<(SymbolId, CompiledPattern)>}` (only `Literal(PatLit::Str(String))` holds literal string data, never symbol names).
  - `pub const BYTECODE_VERSION: u16 = 8;` rejecting v6 & v7 before payload decode.

- [ ] **Step 1: Capture checksum-valid v7 fixture and write failing guard + v7-rejection test**

1. Before editing `codec`, generate a checksum-valid v7 fixture `tests/fixtures/r5_ssa_equivalence_v7.morac` from the existing small test source used in `tests/bytecode_v7.rs`.
2. Add guard to `tests/core_architecture_guard.rs`:
```rust
#[test]
fn ir_global_meta_and_compiled_pattern_use_symbol_id_not_raw_strings() {
    let ir_mod = read_text("src/mir/control/ir/mod.rs");
    let global_meta = slice_between(&ir_mod, "pub struct GlobalMeta", "}");
    assert!(
        !global_meta.contains("String"),
        "GlobalMeta must not carry raw String symbol names:\n{global_meta}"
    );
    let compiled_pat = slice_between(&ir_mod, "pub enum CompiledPattern", "\n}");
    assert!(
        !compiled_pat.contains("String"),
        "CompiledPattern must carry SymbolId for symbol names, not String:\n{compiled_pat}"
    );
}
```
3. Add `v8_roundtrips_and_v6_v7_are_rejected_before_decode` in `tests/bytecode_v7.rs` (keeping `v7_roundtrips_and_v6_is_rejected_before_decode` renamed/replaced cleanly in A10 ledger with `semantic_change_replacement` if the guard line `:2825` is updated in the same commit).

- [ ] **Step 2: Run guard to verify failure**

Run: `cargo test --test core_architecture_guard ir_global_meta_and_compiled_pattern_use_symbol_id_not_raw_strings`
Expected: FAIL (`GlobalMeta` and `CompiledPattern` still contain `String`).

- [ ] **Step 3: Migrate `GlobalMeta`, `CompiledPattern`, codec (v8), and VM**

1. Update `GlobalMeta` and `CompiledPattern` in `src/mir/control/ir/mod.rs` to use `SymbolId`.
2. Update `src/mir/control/lower/{exports,pattern}.rs` to intern names into `self.symbols`.
3. Update `src/mir/control/codec/{mod,encode,decode}.rs`: bump `BYTECODE_VERSION` to `8`, encode/decode `SymbolId`s via `write_var_u32(sym.get())` / `SymbolId::new(read_var_u32()?)`.
4. Update `src/runtime/vm/{mod,engine,builtins}.rs` to resolve `meta.name_sym` via `prog.symbols.resolve(meta.name_sym)`.
5. Update `src/runtime/vm/value_ops/pattern.rs`: add `symbols: &SymbolTable` parameter to `match_pattern` / `match_pattern_inner` and use `symbols.resolve(*sym)`. **Verify effective line count of `src/runtime/vm/value_ops/pattern.rs` is `<= 256` before committing** (compact multi-line match arms or redundant comments if needed — NEVER raise `RUNTIME_BASELINE`).
6. Update `tests/core_architecture_guard.rs` (`BYTECODE_VERSION = 8`), `tests/bytecode_v7.rs`, `docs/decisions/frontend-type-system-rewrite.md` (§10, §13.1 #6), `docs/core-kernel-contract.md`, and A10 ledger.

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test core_architecture_guard --test bytecode_v7 --test frontend_rewrite_test_migration --test conformance_matrix
```
Expected: PASS (`core_architecture_guard` confirms `pattern.rs <= 256` effective lines and `GlobalMeta`/`CompiledPattern` have zero `String` symbol fields).

- [ ] **Step 5: Commit**

```powershell
git add src/mir/control src/runtime/vm tests docs/core-kernel-contract.md docs/decisions/frontend-type-system-rewrite.md
git commit -m "feat(mir/vm): convert GlobalMeta and CompiledPattern symbols to SymbolId (MORABC02 v8)"
```

---

### Stage D — Close Remaining 100 `Any` `rule_gap` Entries (Total 122 → 0) & Wire `L3002` (ADR §6.3, §13.1 #3)

> **Accounting verification across Stage D**:
> - Baseline at HEAD `088dc98`: **122 `rule_gap` entries (124 occurrences)**.
> - Closed by Stage B (P6-4 closed 1 in `effect_row.rs:718`; P6-11 deleted `hir_hm/` closing remaining 21): **22 entries / 22 occurrences closed** → **100 entries (102 occurrences) remaining**.
> - Closed by P6-15 (Groups G2 & G3): **24 entries / 24 occurrences** → **76 entries (78 occurrences) remaining**.
> - Closed by P6-16 (Group G4): **21 entries / 21 occurrences** → **55 entries (57 occurrences) remaining**.
> - Closed by P6-17 (Group G5): **55 entries / 57 occurrences** → **0 entries / 0 occurrences remaining!**
> - **Rule**: ZERO `rule_gap` entries are reclassified to `explicit_contract`. Every closure replaces a fallback with a real static rule, polymorphic scheme, fresh `TypeVar`/`DeviceType::Var`, fail-closed diagnostic, or deletion of unreachable dead code.

#### Slice P6-15: Close G2 & G3 `rule_gap` entries (24 entries / 24 occurrences → 0)

**Goal:** Eliminate all 24 `rule_gap` entries across `src/hir/type_syntax.rs` (4), `src/typeck/solver/mod.rs` (4), `src/common/numeric_cast.rs` (1), `src/lsp/providers/hir_tree.rs` (1), `src/typeck/modules/hir.rs` (7), `src/typeck/modules/mod.rs` (2), and `src/typeck/trait_methods/mod.rs` (5).

**Files:**
- Modify: `src/hir/type_syntax.rs` (lines `:531,551,575,588`)
- Modify: `src/typeck/solver/mod.rs` (lines `:435,451,452,487`)
- Modify: `src/common/numeric_cast.rs` (line `:144`)
- Modify: `src/lsp/providers/hir_tree.rs` (line `:328`)
- Modify: `src/typeck/modules/hir.rs` (lines `:76,120,141,150,180,295,307`)
- Modify: `src/typeck/modules/mod.rs` (lines `:365,374`)
- Modify: `src/typeck/trait_methods/mod.rs` (lines `:154,160,168,283,354`)
- Modify: `src/typeck/lint/any_census.json`, `tests/any_policy.rs`
- Test: `tests/hir_type_syntax.rs`, `tests/module_graph.rs`, `tests/trait_effect_v2.rs`, `tests/any_policy.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `crate::common::types::{Type, DeviceType, TypeVarId}`, `crate::common::diagnostic::Diagnostic`.
- Produces: Zero `Type::Any` / `DeviceType::Any` `rule_gap`s in HIR type syntax, solver, numeric cast, LSP HIR tree, module exports/imports, and trait method tables.

- [ ] **Step 1: Write failing tests proving unknown syntax / missing module export / unknown trait operator do not degrade to `Type::Any`**

Add to `tests/any_policy.rs`:
```rust
#[test]
fn groups_g2_and_g3_have_zero_rule_gaps() {
    let census = repository_census();
    let forbidden_paths = [
        "src/hir/type_syntax.rs",
        "src/typeck/solver/mod.rs",
        "src/common/numeric_cast.rs",
        "src/lsp/providers/hir_tree.rs",
        "src/typeck/modules/hir.rs",
        "src/typeck/modules/mod.rs",
        "src/typeck/trait_methods/mod.rs",
    ];
    let remaining: Vec<_> = census
        .occurrences
        .iter()
        .filter(|occ| {
            occ.classification == Some(AnyClassification::RuleGap)
                && forbidden_paths.contains(&occ.path.as_str())
        })
        .collect();
    assert!(
        remaining.is_empty(),
        "G2/G3 rule gaps must be 0, remaining: {remaining:?}"
    );
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test any_policy groups_g2_and_g3_have_zero_rule_gaps`
Expected: FAIL (lists all 24 `rule_gap` occurrences across the 7 files).

- [ ] **Step 3: Implement exact rule closures for all 24 entries**

1. **`src/hir/type_syntax.rs` (4 entries)**:
   - `:531` (malformed `Tensor[...]` args) → emit diagnostic + return `Type::Error`.
   - `:551` (unknown `Device` token in `Tensor[dt, shape, dev]`) → emit diagnostic + return `Type::Error` (instead of `DeviceType::Any`).
   - `:575` (unknown `Tensor` dtype arg) → emit diagnostic + return `Type::Error`.
   - `:588` (fallback on malformed generic arg) → return `Type::Error` (keeping explicit `any` keyword syntax as the sole `explicit_contract` producing `Type::Any`).
2. **`src/typeck/solver/mod.rs` (4 entries)**:
   - `:435,451,452` (defaulting unresolved `Type::Dict` / `Type::List` / `Type::Fn` hints in `type_from_hint_with_env`) → mint fresh `self.fresh_meta()` instead of `Type::Any`.
   - `:487` (`Tensor` hint without device) → mint `DeviceType::Var(self.fresh_device_var())` instead of `DeviceType::Any`.
3. **`src/common/numeric_cast.rs:144` (1 entry)**:
   - Remove the `Type::Any` branch or return `Err(NumericCastError::UnsupportedDynamicTarget)` unless explicitly `Type::Any` (handled by explicit `Type::Any` guard in caller; do not construct `Type::Any` in `numeric_cast.rs`).
4. **`src/lsp/providers/hir_tree.rs:328` (1 entry)**:
   - Replace `Type::Any` placeholder for unannotated LSP outline/hover type display with `Option<Type>` (`None` renders omitted/inferred from `AnalysisSnapshot`, never synthetic `any`).
5. **`src/typeck/modules/hir.rs` (7 entries) & `src/typeck/modules/mod.rs` (2 entries)**:
   - `hir.rs:76,120,141,150,180`: export signature extraction for unannotated pub `fn` params/ret, `let`, `struct` field, `enum` payload must read the resolved type from `CoreCheckOutput` (or emit `ModuleExportError::UnannotatedPublicExport` per ADR §6.3 — public signatures cannot silently degrade to `Type::Any`!).
   - `hir.rs:295,307` and `mod.rs:365,374`: remove `unwrap_or(Type::Any)` fallbacks when loading module exports/imports; return `Type::Error` + diagnostic on unresolved export symbol.
6. **`src/typeck/trait_methods/mod.rs` (5 entries: `:154,160,168,283,354`)**:
   - Replace `Type::Any` in trait method table signatures (`Eq::eq`, `Ord::cmp`, `Display`/`Debug`/`Hash`, `Clone::clone`, `Default::default`, `From`/`Into`, arithmetic operator traits) with rigid `Type::TypeVar(TypeVarId::Rigid("Self"))` / `Type::TypeVar(TypeVarId::Rigid("Rhs"))` / `Type::TypeVar(TypeVarId::Rigid("Out"))` instantiated per receiver by `core::method_dispatch`.
7. Update `src/typeck/lint/any_census.json` (remove those 24 `rule_gap` entries; remaining `rule_gap` = 76) and `tests/any_policy.rs` totals; register new test in A10 ledger.

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test any_policy --test hir_type_syntax --test module_graph --test library_module_rules --test trait_effect_v2 --test lsp_incremental --test frontend_rewrite_test_migration
```
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add src/hir/type_syntax.rs src/typeck/solver/mod.rs src/common/numeric_cast.rs src/lsp/providers/hir_tree.rs src/typeck/modules src/typeck/trait_methods/mod.rs src/typeck/lint/any_census.json tests
git commit -m "fix(typeck): close 24 G2/G3 Any rule_gap fallbacks in syntax, solver, modules, and traits"
```

---

#### Slice P6-16: Close G4 `rule_gap` entries — Tensor, Container & Concurrency Methods (21 entries / 21 occurrences → 0)

**Goal:** Eliminate all 21 `rule_gap` entries in `src/typeck/builtin_methods/{tensor,dict,list}.rs` (12), `src/typeck/ext_methods/concurrency.rs` (1), and `src/typeck/tensor_rules/{assoc,container,method}.rs` (8), using fresh `TypeVar`/`DeviceType::Var`, `DynTensor` widening, and polymorphic container schemes so dynamic weight-loading corpus (`std/nn/gguf.mora`, `std/nn/safetensors.mora`, `tests/p6_tensor_indexing_and_rope.rs`) remains fully typed and green.

**Files:**
- Modify: `src/typeck/builtin_methods/tensor.rs` (10 entries: `:17,22,42,45,67,69,144,187,199,205`)
- Modify: `src/typeck/builtin_methods/dict.rs` (1 entry: `:52`)
- Modify: `src/typeck/builtin_methods/list.rs` (1 entry: `:51`)
- Modify: `src/typeck/ext_methods/concurrency.rs` (1 entry: `:68`)
- Modify: `src/typeck/tensor_rules/assoc.rs` (3 entries: `:44,75,85`)
- Modify: `src/typeck/tensor_rules/container.rs` (2 entries: `:12,18`)
- Modify: `src/typeck/tensor_rules/method.rs` (3 entries: `:100,115,127`)
- Modify: `src/typeck/core/method_dispatch.rs`, `src/typeck/core/call.rs` (pass fresh var allocator / `&mut HMInference` where tensor/container rules need fresh `TypeVar`/`DeviceType::Var`)
- Modify: `src/typeck/lint/any_census.json`, `tests/any_policy.rs`
- Test: `tests/tensor_rules_v2.rs`, `tests/p6_tensor_indexing_and_rope.rs`, `tests/any_policy.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `HMInference::{fresh_meta, fresh_shape_var, fresh_device_var}`, `Type::DynTensor`, `Type::ForAll`.
- Produces: Zero `rule_gap` entries in `builtin_methods/**`, `ext_methods/**`, and `tensor_rules/**`.

- [ ] **Step 1: Write failing test asserting G4 files have 0 `rule_gap` entries and `to_device(dyn_dev)` preserves tensor dtype & shape**

Add to `tests/any_policy.rs`:
```rust
#[test]
fn group_g4_tensor_container_and_concurrency_have_zero_rule_gaps() {
    let census = repository_census();
    let forbidden_paths = [
        "src/typeck/builtin_methods/tensor.rs",
        "src/typeck/builtin_methods/dict.rs",
        "src/typeck/builtin_methods/list.rs",
        "src/typeck/ext_methods/concurrency.rs",
        "src/typeck/tensor_rules/assoc.rs",
        "src/typeck/tensor_rules/container.rs",
        "src/typeck/tensor_rules/method.rs",
    ];
    let remaining: Vec<_> = census
        .occurrences
        .iter()
        .filter(|occ| {
            occ.classification == Some(AnyClassification::RuleGap)
                && forbidden_paths.contains(&occ.path.as_str())
        })
        .collect();
    assert!(
        remaining.is_empty(),
        "G4 rule gaps must be 0, remaining: {remaining:?}"
    );
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test any_policy group_g4_tensor_container_and_concurrency_have_zero_rule_gaps`
Expected: FAIL (lists all 21 `rule_gap` entries).

- [ ] **Step 3: Close all 21 G4 entries with precise static/polymorphic rules**

1. **`src/typeck/builtin_methods/tensor.rs` (10 entries)**:
   - `:17,22` (`to_list` / `item` / untyped tensor fallback): derive nested `list<scalar>` from tensor rank & dtype (or `scalar` for `item()`), using `Type::Float` / `dtype.to_scalar_type()` — no `Type::Any`.
   - `:42,45,67,69` (`to_device(dev)`, `cpu()`, `cuda()`, `to_dtype(dt)` with non-literal runtime `dev`/`dt` argument): return `Type::Tensor { dtype: resolved_or_fresh_meta, shape: preserved_shape, device: DeviceType::Var(fresh_device_var) }` (preserving exact rank/shape instead of widening to `any_tensor` or `DeviceType::Any`!).
   - `:144,187,199,205` (`slice`/`gather`/`scatter`/`cat`/`stack`/`autograd` fallbacks): widen dynamic rank/shape outputs to `Type::DynTensor` (or `Type::Tensor { dtype, shape: ShapeType::Var(fresh), device }`) and reject ill-typed arguments fail-closed.
2. **`src/typeck/tensor_rules/{assoc,container,method}.rs` (8 entries)**:
   - `assoc.rs:44,75,85` (`Tensor::from_bytes`, `Tensor::from_list`, `Tensor::zeros`/`ones`/`randn` with runtime dtype/device): mint `Type::Tensor { dtype: fresh_meta_or_concrete, shape: resolved_or_fresh_shape, device: resolved_or_DeviceType::Var(fresh_dev) }` (tested against `std/nn/gguf.mora:501` and `std/nn/safetensors.mora:337,384`!).
   - `container.rs:12,18`: `list<Tensor[D, S, V]>` concatenation/stacking uses `ShapeType::Var(fresh)` / `DeviceType::Var(fresh)` or `DynTensor` when heterogeneous; never `Type::any_tensor()`.
   - `method.rs:100,115,127`: dynamic reshape/transpose/broadcast rules return `Type::Tensor { dtype, shape: ShapeType::Var(fresh), device }` (preserving dtype & device!) or `Type::DynTensor` when rank changes dynamically.
3. **`src/typeck/builtin_methods/dict.rs:52` & `list.rs:51` (2 entries)**:
   - `dict.rs:52` (`dict.merge` / `dict.get_or` / `dict.values`): parameterize on receiver's `(K, V)` (using `Type::Union([V, default_ty])` or `V` directly, never `Type::Any`; note `dict.rs:27` `json()` remains untouched as the single existing `explicit_contract`).
   - `list.rs:51` (`list.flatten` / `list.reduce` / `list.map`): infer element type from `list<list<T>> -> list<T>` or callback return type `B` via `ForAll`, rejecting non-nested list flatten fail-closed.
4. **`src/typeck/ext_methods/concurrency.rs:68` (1 entry)**:
   - `Channel<T>` / `TaskHandle<T>` / `Select` method fallback: bind element type `T` from receiver (`Type::Channel(t)` / `Type::TaskHandle(t)`) or fresh `TypeVar` for bare untyped channel constructor; never `Type::Any`.
5. Update `src/typeck/lint/any_census.json` (remaining `rule_gap` = 55 entries / 57 occurrences) and `tests/any_policy.rs`; register new test in A10 ledger.

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test any_policy --test tensor_rules_v2 --test p6_tensor_indexing_and_rope --test stdlib_tests --test conformance_matrix --test frontend_rewrite_test_migration
```
Expected: PASS (including `std/nn/gguf.mora` and `std/nn/safetensors.mora`!).

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/builtin_methods src/typeck/ext_methods/concurrency.rs src/typeck/tensor_rules src/typeck/core src/typeck/lint/any_census.json tests
git commit -m "fix(typeck): close 21 G4 Any rule_gap entries in tensor, container, and concurrency methods"
```

---

#### Slice P6-17: Close G5 `rule_gap` entries — Builtin Function Tables & Method Registry (55 entries / 57 occurrences → **0**)

**Goal:** Eliminate the final 55 `rule_gap` entries (57 occurrences) across `src/common/builtins/tables.rs` (25 entries / 27 occurrences), `src/typeck/methods/mod.rs` (2 entries), and `src/typeck/methods/registry/methods.rs` (28 entries), bringing `any_census.json` `rule_gap` count to **0 permanently** and flipping `tests/any_policy.rs:196` from `> 0` to `== 0`.

**Files:**
- Modify: `src/common/builtins/tables.rs` (25 entries / 27 occs: `:45,74,80,104,106,120,130,136,142,148,229,233,234,274,347,361,366,374,394,415,416,425(x2),432(x2),433,435`)
- Modify: `src/typeck/methods/mod.rs` (2 entries: `:176,184`)
- Modify: `src/typeck/methods/registry/methods.rs` (28 entries: `:62,67,98,100,103,115,127,134,136,154,158,162,175,266,281,284,291,297,303,310,331,334,337,438,443,459,465,474`)
- Modify: `src/typeck/core/{call,method_dispatch}.rs` (instantiate `ForAll` rigid type vars from builtin/method specs via `HMInference::instantiate`)
- Modify: `src/typeck/lint/any_census.json` (`rule_gap` entries = **0**)
- Modify: `tests/any_policy.rs` (**flip line `:196` permanently to `assert_eq!(counts.get(&AnyClassification::RuleGap).copied().unwrap_or(0), 0)`!**)
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `Type::ForAll`, `TypeVarId::Rigid`, `Type::Union`, `Type::DynTensor`, `builtin_methods::dict` (single JSON interop helper).
- Produces: **0 `rule_gap` entries across the entire `src/` tree**, permanently guarded by `tests/any_policy.rs`.

- [ ] **Step 1: Flip `tests/any_policy.rs:196` to permanently assert `rule_gap == 0` (failing test first)**

In `tests/any_policy.rs:195-197`, change:
```rust
    assert!(counts[&AnyClassification::ExplicitContract] > 0);
    assert_eq!(
        counts.get(&AnyClassification::RuleGap).copied().unwrap_or(0),
        0,
        "ADR §6.3 & §13.1 #3 require zero rule_gap Any occurrences in src/"
    );
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test any_policy every_occurrence_is_classified_and_unclassified_drift_fails`
Expected: FAIL (`57 != 0`).

- [ ] **Step 3: Close all 55 G5 entries (57 occurrences) with real polymorphic/union types & dead-entry cleanup**

1. **`src/common/builtins/tables.rs` (25 entries / 27 occurrences)**:
   - Polymorphic utility builtins (`len`, `str`, `type_of`, `assert_eq`, `assert_ne`, `clone`, `hash`, `dbg`, `println`, `print`, `eprintln`, `channel`, `sync_once`, `atomic_*`, `list_*`, `dict_*`, `option_*`, `result_*`, lines `:45,74,80,104,106,120,130,136,142,148,229,233,234,274,347,361,366,374,394`): express using `Type::ForAll` with `TypeVarId::Rigid("T")` / `TypeVarId::Rigid("K")` / `TypeVarId::Rigid("V")` / `TypeVarId::Rigid("E")` (instantiated to fresh metas by `core::call` on every call site).
   - `tls_listen` & `tls_connect` config dict (`:415,416`): exact runtime-verified config value type `dict<string, string | bool | list<string> | nil>` (verified against `src/runtime/vm/builtins.rs` TLS parser).
   - `ComputeDag` / `TraceProfiler` / `cost_report` / `run_profiled` / `memory_pool` / `kv_allocator` (`:425(x2),432(x2),433,435`): exact finite union types verified against `src/runtime/vm/builtins.rs`:
     - `autodiff_checkpointed`: `(int | list<int> | nil, int)`
     - `cost_report` / `profiler_report`: `dict<string, int | float | string | bool>`
     - `run_profiled`: `ForAll([T], fn(fn() -> T) -> (T, dict<string, int | float | string | bool>))`
     - `memory_pool` / `kv_allocator` stats: `dict<string, int | float | bool>`
2. **`src/typeck/methods/mod.rs` (2 entries: `:176,184`)**:
   - Replace `Type::Any` fallback in generic method param/return specialization with `Type::TypeVar(TypeVarId::Rigid("T"))` / `Type::Error` when arity or owner lookup fails.
3. **`src/typeck/methods/registry/methods.rs` (28 entries)**:
   - Polymorphic `list`/`dict`/`option`/`result`/`channel`/`task`/`dag`/`profiler`/`kv_cache`/`memory_pool`/`distributed` methods (`:62,67,98,100,103,115,127,134,136,154,158,162,175,281,284,291,297,303,310,331,334,337,438,443,459,465`): express with `ForAll` rigid params (`T`/`U`/`K`/`V`/`E`), `DynTensor`, or exact finite unions matching runtime `src/runtime/vm/builtins.rs`.
   - Dead duplicate callable entries for `math`/`stats`/`linalg` that are shadowed by module methods: delete dead entries rather than widening.
   - `dict.json` (`:266`) and `string.json` (`:474`): delete duplicate `Type::Any` registrations in `methods.rs` and route both to the single existing `explicit_contract` JSON interop boundary in `src/typeck/builtin_methods/dict.rs:27` (zero new `explicit_contract` entries added; zero reclassifications!).
4. Update `src/typeck/lint/any_census.json` removing all 55 entries so **0 `rule_gap` entries exist anywhere in `any_census.json`**, and update `tests/any_policy.rs:180-198` occurrence/file counts.

- [ ] **Step 4: Full-suite verification**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets -j 1 --no-fail-fast
```
Expected: ALL tests PASS; `tests/any_policy.rs` permanently proves **`rule_gap == 0`** across the entire `src/` tree!

- [ ] **Step 5: Commit**

```powershell
git add src/common/builtins/tables.rs src/typeck/methods src/typeck/core src/typeck/lint/any_census.json tests/any_policy.rs
git commit -m "fix(typeck): close final 55 G5 Any rule_gaps and lock rule_gap == 0 permanently"
```

---

#### Slice P6-18 (GATED ON OD-3): Wire `L3002` `AnyDensityConfig` into `elaborate`, `pipeline`, CLI (`--any-density-config`), and LSP

> **Human Decision Gate — OD-3**: Confirm **OD-3** in §6.1 before executing:
> - **Option A (Recommended, planned below)**: `AnyDensityConfig` lints explicit `any` density per compiled `.mora` module in `elaborate` → `pipeline` → CLI (`--any-density-config <path>`) and LSP, while `AnyCensus` remains the Rust `src/` guard (`rule_gap == 0`). This matches `tests/any_policy.rs:153-166` (`config.lint("std/example.mora", 33)`).
> - **Option B**: Add a standalone `mora lint-any --config <path>` subcommand that only scans Rust `src/` via `AnyCensus`. (Does not protect user `.mora` modules from excessive explicit `any`.)

**Goal (under OD-3 Option A):** Wire `AnyDensityConfig` (`L3002` warning) into `typeck::elaborate`, expose `AnyDensityConfig` + `CompileOptions` through the `pipeline` facade (obeying `DEPENDENCY_ALLOWLIST` so `app` never imports `typeck`), add `--any-density-config <path>` to `mora --check` / `mora run` / `mora <file.mora>` in `src/main.rs`, and emit `L3002` diagnostics in CLI stderr and LSP `AnalysisSnapshot`.

**Files:**
- Modify: `src/typeck/lint/any_density.rs` (add `pub fn count_hir_explicit_any(program: &HirProgram) -> usize` and `pub fn lint_hir_any_density(module_path: &str, program: &HirProgram, config: &AnyDensityConfig) -> Vec<Diagnostic>`, plus `AnyDensityConfig::from_file(path: &Path)`)
- Modify: `src/typeck/elaborate.rs` (add `elaborate_with_density_config` called by `elaborate` with `&AnyDensityConfig::default()` and by `elaborate_for_lsp`; record `L3002` diagnostics into `TypedHirProgram` / `AnalysisSnapshot`)
- Modify: `src/pipeline.rs` (re-export `pub use crate::typeck::lint::any_density::AnyDensityConfig;`; add `CompileOptions { pub opt: OptLevel, pub any_density: AnyDensityConfig, pub module_path: Option<String> }` + `check_source_with_options` + `compile_source_with_options`; keep locked 2-arg `check_source` and 3-arg `compile_source` signatures exact as thin delegates!)
- Modify: `src/main.rs` (parse `--any-density-config <path>` / `--any-density-config=<path>` before file path, load via `mora::pipeline::AnyDensityConfig::from_file`, pass via `CompileOptions` to `check_source_with_options` / `compile_source_with_options`, emit `L3002` warnings via `emit_non_blocking_diagnostics`, document flag in `--help`)
- Modify: `src/lsp/document.rs` (surface `L3002` warning diagnostics from `AnalysisSnapshot`)
- Test: `tests/any_policy.rs`, `tests/core_architecture_guard.rs`
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Consumes: `AnyDensityConfig` (`src/typeck/lint/any_density.rs:416`), `emit_non_blocking_diagnostics` (`src/main.rs`).
- Produces:
  - `src/pipeline.rs`: `pub use crate::typeck::lint::any_density::AnyDensityConfig;`, `pub struct CompileOptions`, `pub fn check_source_with_options(...)`, `pub fn compile_source_with_options(...)`.
  - CLI: `mora --any-density-config <json> --check <file.mora>` and `mora --any-density-config <json> <file.mora>` emit `L3002` warning when module explicit `any` count exceeds configured limit (exit 0 since `L3002` is `Severity::Warning`).

- [ ] **Step 1: Write failing pipeline + CLI integration test for `L3002`**

Add to `tests/any_policy.rs`:
```rust
#[test]
fn l3002_any_density_config_is_wired_through_pipeline_and_cli() {
    let dir = TempDir::new("p6_l3002_cli_");
    let cfg_path = dir.path().join("any_density.json");
    std::fs::write(
        &cfg_path,
        r#"{"schema_version":1,"default_max":1,"module_limits":{}}"#,
    )
    .expect("write config");
    let src_path = dir.path().join("dense.mora");
    std::fs::write(
        &src_path,
        "let a: any = 1\nlet b: any = 2\n",
    )
    .expect("write source");

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg("--any-density-config")
        .arg(&cfg_path)
        .arg("--check")
        .arg(&src_path)
        .output()
        .expect("run mora --check");
    assert!(output.status.success(), "L3002 warning must not fail exit code");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("L3002"),
        "expected L3002 diagnostic on stderr, got:\n{stderr}"
    );
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test any_policy l3002_any_density_config_is_wired_through_pipeline_and_cli`
Expected: FAIL (`--any-density-config` unrecognized / no `L3002` emitted).

- [ ] **Step 3: Implement `L3002` wiring across `any_density.rs`, `elaborate.rs`, `pipeline.rs`, `main.rs`, and LSP**

1. In `src/typeck/lint/any_density.rs`:
   - Add `pub fn from_file(path: &Path) -> Result<Self, AnyLintError>`.
   - Add `pub fn count_hir_explicit_any(program: &HirProgram) -> usize`: walk `HirProgram` statements, function/method/struct/enum/type-alias type annotations, and expression `TypeHint`s counting every explicit `any` type node.
   - Add `pub fn lint_hir_any_density(module_path: &str, program: &HirProgram, config: &AnyDensityConfig) -> Vec<Diagnostic>`: delegates to `config.lint(module_path, count_hir_explicit_any(program))`.
2. In `src/typeck/elaborate.rs`:
   - Add `elaborate_with_density_config(hir: HirProgram, modules: Option<&VirtualModules>, module_path: &str, density: &AnyDensityConfig) -> Result<TypedHirProgram, Vec<TypeError>>` (and equivalent for `elaborate_with_graph`); push returned `L3002` warnings into `results.diagnostics` (and `TypedHirProgram` non-blocking diagnostics). Keep locked `elaborate(hir, modules)` calling it with `&AnyDensityConfig::default()` and `"<root>"`.
   - Call `lint_hir_any_density` in `analyze_for_lsp` / `analyze_graph_module_for_lsp` so LSP surfaces `L3002` warnings without blocking analysis.
3. In `src/pipeline.rs`:
   - Re-export `pub use crate::typeck::lint::any_density::{AnyDensityConfig, AnyLintError};` (**so `src/main.rs` only imports `mora::pipeline::*` — zero `app -> typeck` dependency violation!**).
   - Add `CompileOptions`, `check_source_with_options`, `compile_source_with_options`. Keep locked `check_source` and `compile_source` signatures byte-for-byte identical.
   - Expose non-blocking `results.diagnostics()` alongside `program.diagnostics()` so `main.rs::emit_non_blocking_diagnostics` prints `L3002`.
4. In `src/main.rs`:
   - Strip optional `--any-density-config <path>` or `--any-density-config=<path>` alongside `--opt=N` in `dispatch()`, fail cleanly with exit 2 on invalid JSON/missing file, pass into `run_check` / `run_file` / `run_build`, and emit `L3002` warnings via `emit_non_blocking_diagnostics`.
5. Register the new test in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).

- [ ] **Step 4: Verify**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test any_policy --test core_architecture_guard --test lsp_incremental --test frontend_rewrite_test_migration
```
Expected: PASS (`dependency_allowlist_edges_are_clean` confirms 0 `app -> typeck` violations, and `L3002` fires end-to-end from CLI).

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/lint/any_density.rs src/typeck/elaborate.rs src/pipeline.rs src/main.rs src/lsp/document.rs tests/any_policy.rs tests/frontend_rewrite_test_migration.json tests/frontend_rewrite_test_migration.rs
git commit -m "feat(pipeline/cli): wire L3002 AnyDensityConfig through elaborate, pipeline, CLI, and LSP"
```

---

### Stage E — D6 Error Naming Alignment, Permanent Phase 6 Guards, Docs & Final Acceptance

#### Slice P6-19 (GATED ON OD-1): Align `ModuleParseError` (D6), add permanent Phase 6 guards, update living docs, and run full acceptance

> **Human Decision Gate — OD-1**: Confirm **OD-1** in §6.1 before executing:
> - **Option A (Recommended, planned below)**: Rename `ModuleSyntaxError` → `ModuleParseError` (`src/typeck/modules/graph.rs:53`), add structured `diagnostic: Option<Diagnostic>`, update `ModuleGraphError::Parse(ModuleParseError)`, and re-export `ModuleParseError` from `src/typeck/modules/mod.rs` so ADR §4.2 and the source tree match verbatim.
> - **Option B**: Keep `ModuleError` / `ModuleSyntaxError` / `ModuleGraphError` and amend ADR §4.2 to record the exact names in the tree.

**Goal:** Close D6 (`ModuleParseError`), install all remaining permanent Phase 6 structural guards in `tests/core_architecture_guard.rs` and `tests/any_policy.rs`, update living documentation (`docs/core-kernel-contract.md`, `docs/architecture-diagram.md`, `docs/frontend-type-system-rewrite-migration-plan.md`, `CHANGELOG.md`), and verify the full Phase 6 acceptance gate.

**Files:**
- Modify: `src/typeck/modules/{graph,error,mod}.rs` (`ModuleSyntaxError` → `ModuleParseError`; `ModuleGraphError::Parse(ModuleParseError)`; re-export `ModuleParseError`)
- Modify: `src/pipeline.rs`, `src/lsp/document.rs`, `src/test_support.rs` (update imports/matches to `ModuleParseError`)
- Modify: `tests/module_graph.rs`, `tests/library_module_rules.rs` (update `ModuleSyntaxError` → `ModuleParseError`)
- Modify: `tests/core_architecture_guard.rs` (add permanent Phase 6 guards from §4: `typeck_results_interns_ids_via_type_arena`, `l3002_wired_through_pipeline_and_cli`, `module_parse_error_matches_adr_4_2`)
- Modify: `docs/core-kernel-contract.md` (final Phase 6 contract state, keeping locked §3 signatures verbatim)
- Modify: `docs/architecture-diagram.md` (update `Last verified commit` to the parent commit of P6-19 or a follow-up stamp commit; remove D3/D3'/D4/D5/D6 from open gaps)
- Modify: `docs/frontend-type-system-rewrite-migration-plan.md` (flip A4 `PARTIAL` → `PASS`, close all 4 items in §8 open ADR gaps)
- Modify: `CHANGELOG.md` (record Phase 6 changes)
- Modify: `tests/frontend_rewrite_test_migration.json`, `tests/frontend_rewrite_test_migration.rs`

**Interfaces:**
- Produces:
  - `pub struct ModuleParseError { pub path: String, pub message: String, pub span: Option<SourceSpan>, pub diagnostic: Option<Diagnostic> }` (`src/typeck/modules/graph.rs`, re-exported at `src/typeck/modules/mod.rs`).
  - Complete set of permanent Phase 6 architecture & policy guards (§4).

- [ ] **Step 1: Write failing guards for D6 `ModuleParseError`, `TypeckResults` ID interning, and `L3002` wiring**

Add to `tests/core_architecture_guard.rs`:
```rust
#[test]
fn module_parse_error_matches_adr_4_2_and_no_module_syntax_error_remains() {
    let files = src_files();
    let defs = definition_lines_containing(&files, "pub struct ModuleParseError");
    assert_eq!(defs.len(), 1, "expected 1 ModuleParseError definition: {defs:?}");
    assert_eq!(defs[0].0, "src/typeck/modules/graph.rs");
    for file in &files {
        assert_eq!(
            file.count_lines_with("ModuleSyntaxError"),
            0,
            "renamed ModuleSyntaxError remains in {}",
            file.rel
        );
    }
}

#[test]
fn typeck_results_stores_interned_ids_and_l3002_is_wired() {
    let results = read_text("src/common/results.rs");
    for required in [
        "arena: TypeArena",
        "symbols: SymbolTable",
        "HashMap<K, TypeId>",
        "HashMap<K, EffectRowId>",
    ] {
        assert!(
            results.contains(required),
            "TypeckResults must store interned IDs ({required})"
        );
    }
    let pipeline = read_text("src/pipeline.rs");
    assert!(pipeline.contains("AnyDensityConfig"));
    let main_rs = read_text("src/main.rs");
    assert!(main_rs.contains("--any-density-config"));
}
```

- [ ] **Step 2: Run guards to verify failure**

Run: `cargo test --test core_architecture_guard module_parse_error_matches_adr_4_2_and_no_module_syntax_error_remains`
Expected: FAIL (`ModuleParseError` not defined; `ModuleSyntaxError` still present).

- [ ] **Step 3: Execute D6 rename and update living docs**

1. In `src/typeck/modules/graph.rs`, rename `ModuleSyntaxError` → `ModuleParseError`, add `pub diagnostic: Option<Diagnostic>`, update `ModuleGraphError::Syntax` (or existing parse variant) to `ModuleGraphError::Parse(ModuleParseError)` (updating `Display` & span helpers). Re-export `ModuleParseError` in `src/typeck/modules/mod.rs`.
2. Update all callers (`src/pipeline.rs`, `src/lsp/document.rs`, `src/test_support.rs`, `tests/module_graph.rs`, `tests/library_module_rules.rs`).
3. Update `docs/core-kernel-contract.md`, `docs/frontend-type-system-rewrite-migration-plan.md`, and `CHANGELOG.md`.
4. Register the 2 new guard tests in A10 ledger (`tests/frontend_rewrite_test_migration.{json,rs}`).
5. Commit the code + guard + contract changes, then in a tiny final stamp commit update `Last verified commit` in `docs/architecture-diagram.md` and `docs/frontend-type-system-rewrite-migration-plan.md` to the exact 40-hex SHA of the code commit (per `tests/agent_context_authority.rs` rule: never self-reference the current commit hash).

- [ ] **Step 4: Full Phase 6 acceptance verification**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo check --all-targets
cargo test --all-targets -j 1 --no-fail-fast
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure_example_memory.ps1
```
Expected: ALL commands exit 0; 0 failed tests; 4 flagship examples exit 0 with non-zero PeakWorkingSet64; release build and full test times within A11 thresholds.

- [ ] **Step 5: Commit**

```powershell
git add src/typeck/modules src/pipeline.rs src/lsp/document.rs src/test_support.rs tests docs/core-kernel-contract.md docs/frontend-type-system-rewrite-migration-plan.md CHANGELOG.md
git commit -m "feat(typeck/modules): align ModuleParseError with ADR §4.2 and lock Phase 6 guards"
# Then stamp verified commit SHA (ancestor of HEAD) into docs/architecture-diagram.md & docs/frontend-type-system-rewrite-migration-plan.md:
git add docs/architecture-diagram.md docs/frontend-type-system-rewrite-migration-plan.md
git commit -m "docs: update architecture verified commit stamp after Phase 6 completion"
```

---

## 4. Verification and Guards

Every Phase 6 invariant must be enforced by a **permanent structural guard** using comment/string-stripped source scanning (`production_code()`, matching existing `tests/core_architecture_guard.rs` methodology) or runtime contract tests — never temporary phase flags.

| Guard / Invariant | Test File & Test Name | Probe / Assertion | Expected Value | Introduced In |
|---|---|---|---|---|
| `core` is the sole production type checker | `tests/core_architecture_guard.rs::production_typeck_uses_bidirectional_core_only` | `elaborate.rs` calls `crate::typeck::core::`; `modules/hir.rs` calls `crate::typeck::core::check_module`; `src/typeck/hir_hm` path absent; masked `src/**` refs to `hir_hm` | `exists == false`; `refs == 0`; `elaborate` & `modules/hir` call `core` | P6-11 |
| `hir_hm` permanently in `LEGACY_STACK_PATHS` & `LEGACY_SYMBOLS` | `tests/core_architecture_guard.rs::frontend_v2_structural_invariants_hold_without_phase_state` | `LEGACY_STACK_PATHS` includes `"src/typeck/hir_hm"`; `LEGACY_SYMBOLS` includes `"hir_hm"` | `0` existing paths; `0` masked hits | P6-11 |
| `core` provides true bidirectional `check` & `infer` | `tests/bidirectional_typeck.rs::*` | `Checker::check(expr, expected: TypeId)` & `Checker::infer(expr) -> TypeId` propagate expected types into lambdas, literals, let bindings, match arms, calls, and fail closed on mismatch | 100% pass; all 10 conformance fixtures pass | P6-4..P6-10 |
| `TypeArena` / `TypeId` interning in solver & `TypeckResults` | `tests/core_architecture_guard.rs::typeck_results_stores_interned_ids_and_l3002_is_wired` + `tests/typeck_results_contract.rs::typeck_results_stores_interned_type_and_symbol_ids` | `src/common/results.rs` stores `TypeArena`, `SymbolTable`, `HashMap<K, TypeId>`, `HashMap<K, EffectRowId>`; live `elaborate` output has `!results.arena().is_empty()` and valid `expr_type_id` for every expr | All assertions pass; `0` uninterned conclusion maps | P6-2, P6-19 |
| `SymbolId` & `SymbolTable` single home in `src/common/ids.rs` | `tests/core_architecture_guard.rs::symbol_id_and_symbol_table_have_single_home_in_common_ids` | Masked `src/**` hits for `SymId`; `pub struct SymbolTable` definition count | `SymId` hits `== 0`; `SymbolTable` defs `== 1` (`src/common/ids.rs`) | P6-12 |
| `SymbolId` coherence `typeck -> lower -> ControlProgram` | `tests/lowering_typed_results.rs::lowering_preserves_typeck_symbol_ids_into_control_program` | `results.symbols().lookup(name) == control.symbols.lookup(name)` | Exact equality for all declared/called symbols | P6-13 |
| Bytecode & VM consume only `SymbolId` (no raw IR symbol strings) | `tests/core_architecture_guard.rs::ir_global_meta_and_compiled_pattern_use_symbol_id_not_raw_strings` + `tests/bytecode_v7.rs` | `GlobalMeta` and `CompiledPattern` contain `0` `String` fields; `BYTECODE_VERSION` matches codec and rejects v6 (& v7 under OD-2 Option A) before payload decode | `0` raw symbol `String` fields; old fixtures rejected | P6-14 |
| `any_census.json` `rule_gap == 0` permanently | `tests/any_policy.rs::every_occurrence_is_classified_and_unclassified_drift_fails` | `counts.get(&AnyClassification::RuleGap)` across entire `src/` tree; unclassified insertion & stale ledger fail closed | `RuleGap == 0`; `unclassified == 0`; `stale == 0` | P6-17 |
| `L3002` `AnyDensityConfig` reachable from pipeline & CLI | `tests/any_policy.rs::l3002_any_density_config_is_wired_through_pipeline_and_cli` + `tests/core_architecture_guard.rs::typeck_results_stores_interned_ids_and_l3002_is_wired` | `mora --any-density-config <cfg> --check <file>` emits `L3002` warning with exit 0; `pipeline.rs` exports `AnyDensityConfig`; `dependency_allowlist_edges_are_clean` stays 0 violations | `stderr.contains("L3002")`; `0` allowlist violations | P6-18, P6-19 |
| D6 `ModuleParseError` aligned with ADR §4.2 | `tests/core_architecture_guard.rs::module_parse_error_matches_adr_4_2_and_no_module_syntax_error_remains` | `pub struct ModuleParseError` defined at `src/typeck/modules/graph.rs`; `ModuleSyntaxError` masked hits across `src/` | `1` definition; `0` `ModuleSyntaxError` hits (under OD-1 Option A) | P6-19 |
| Existing structural guards unweakened | `tests/core_architecture_guard.rs`, `tests/pub_fn_zero_ref_census.rs`, `tests/agent_context_authority.rs`, `tests/doc_link_hygiene.rs` | `DEPENDENCY_ALLOWLIST` (0 violations), `FILE_BUDGET_LINES <= 2000`, `RUNTIME_BASELINE` (never raised; `pattern.rs <= 256`), zero-ref `pub fn` census = 0, doc links valid | All existing guards pass with zero relaxations | Every slice |

---

## 5. Acceptance Criteria

### 5.1 Normative Completion Conditions (Tied to ADR Clauses)

Phase 6 is complete if and only if every row below is verified with green command output on the final tree:

| ADR Clause | Normative Requirement | Phase 6 Verification Criterion |
|---|---|---|
| **ADR §4.1** | `TypeId` and `SymbolId` are stable IDs in neutral `common`, used across symbol tables, type conclusions, caches, lowering, and runtime bytecode (`运行时字节码只消费符号 ID`). | `TypeckResults` stores `TypeId`/`EffectRowId`/`ShapeId`/`DeviceId`/`SymbolId`; `solver` & `core` operate on `TypeId`; `SymId` deleted; `ControlProgram`, codec, and VM consume only `common::ids::SymbolId` (with `GlobalMeta`/`CompiledPattern` resolved per OD-2). |
| **ADR §4.2** | Neutral error model locks `ModuleParseError` and structured `Diagnostic` without cross-layer error leakage. | `ModuleParseError` (OD-1 Option A) or amended ADR §4.2 (OD-1 Option B) matches the source tree 1-to-1; `core::CoreError` maps cleanly to `Diagnostic` / `TypeError`; `DEPENDENCY_ALLOWLIST` has 0 violations. |
| **ADR §6.1** | Production type checking uses explicit bidirectional `check(expected)` / `infer()` + HM generalization; domain rules split by single owner (`solver`, `numeric`, `tensor`, `effects`, `traits`, `modules`, `builtins`). | `src/typeck/core` is the sole production checker called by `elaborate.rs` and `modules/hir.rs`; `hir_hm` deleted; every domain rule has exactly one owner under `src/typeck/rules/**`, `src/typeck/solver/**`, `src/typeck/modules/**`, `src/typeck/kernel.rs`. |
| **ADR §6.2** | Solver, conclusion side tables, and caches internally use `TypeArena`-interned `TypeId` (plus sub-component IDs per OD-4). | `TypeArena` interns `Type`, `ShapeType`, `DeviceType`, `EffectRow`, and `NominalId`; `HMInference` / `Substitution` cache `TypeId` substitutions; `TypeckResults` owns `TypeArena` and stores IDs; lowering consumes IDs. |
| **ADR §6.3** | Missing type rules must never silently degrade to `any`; `any` appears only as explicit user/FFI contract; `L3002` per-module density warning is active. | `any_census.json` has **0 `rule_gap` entries** (all 122 closed without reclassification); public signatures & LSP snapshots contain 0 `Unknown`/`Error`/`Meta`; `L3002` is wired in `elaborate`, `pipeline`, CLI `--any-density-config`, and LSP (per OD-3). |
| **ADR §13.1 #3** | `any` appears only explicitly (`any` 仅显式出现). | Permanently enforced by `tests/any_policy.rs` (`rule_gap == 0`, fail-closed on any unclassified `Type::Any` / `Type::any_tensor()` / `DeviceType::Any` insertion). |
| **ADR §13.1 #7** | Single production track, no dual-track checker, no compatibility shim/facade. | `src/typeck/hir_hm/` does not exist; `"src/typeck/hir_hm"` is in `LEGACY_STACK_PATHS`; zero production references to `hir_hm` or `SymId`. |

### 5.2 Full-Suite & A10 Test Migration Ledger Update Rule (No Frozen Test Counts)

Per **ADR §13** and `docs/core-kernel-contract.md` §10, **Phase 6 does NOT freeze a specific future test count or performance timing number as a language contract.** Instead, every slice that adds, migrates, or replaces `#[test]` functions MUST maintain the live A10 ledger invariant (`docs/frontend-type-system-rewrite-migration-plan.md` §4.3, enforced by `tests/frontend_rewrite_test_migration.rs`):

1. **Exact arithmetic identity** (verified live against Git baseline `31f481402081e9bfb46c610f456c04255259ebce`, Windows baseline = 2173, cross-platform non-ignored baseline = 2176):
   $$\text{EXPECTED\_NEW\_PASSED} = 2173 - (\text{eval\_removed} + \text{repl\_removed}) + \text{added}$$
   $$\text{live non-ignored } \texttt{\#[test]} = 2176 - (\text{eval\_removed} + \text{repl\_removed}) + \text{added}$$
2. **New tests** added in Phase 6 slices MUST be registered in `tests/frontend_rewrite_test_migration.json` with `category: "added"`, `added_kind` in `{"new_coverage", "migration_test", "regression_test"}`, canonical `<repo-relative-path>::[<mod>::...]<fn_name>`, non-empty `reason`, and `related_item` citing the ADR clause / slice ID (e.g. `"Phase 6 P6-7 / ADR §6.1"`), with `EXPECTED_NEW_PASSED` incremented by the exact count of newly added tests in the same commit.
3. **Migrated tests** (specifically the 59 unit tests moved 1-to-1 from `src/typeck/hir_hm/tests.rs::<fn>` to `src/typeck/core/tests.rs::<fn>` in Slice P6-11) MUST be registered with `category: "migrated_to_new_frontend"` and `replacement: "src/typeck/core/tests.rs::<fn>"`. Per A10 rule 3, migrated tests count as **net 0** (do NOT increment `removed` or `added` or `EXPECTED_NEW_PASSED`). Simultaneously move the file entry in `tests/test_classification.json`.
4. **Replaced tests** (e.g., if `v7_roundtrips_and_v6_is_rejected_before_decode` is updated for v8 under OD-2 Option A) MUST be registered as `semantic_change_replacement` with 1-to-1 `replacement` (net 0) and non-empty `reason`.
5. **Full-suite gate at Phase 6 completion**:
   - `cargo fmt --all -- --check` → exit 0
   - `cargo clippy --all-targets --all-features -- -D warnings` → exit 0
   - `cargo check --all-targets` → exit 0
   - `cargo test --all-targets -j 1 --no-fail-fast` → exit 0, `0 failed`, matching A10 ledger exactly
   - `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure_example_memory.ps1` → exit 0, all 4 flagship examples pass with non-zero `PeakWorkingSet64`, release build & full test wall times within A11 thresholds (`<= 60.506s` / `<= 517.108s`).

---

## 6. Open Decisions, Risks, and Explicit Non-Goals

### 6.1 Explicit Open Decisions (Require Human Sign-Off Before Gated Slices)

None of the choices below are silently decided. Slices P6-1 through P6-13 and P6-15 through P6-17 can proceed immediately (subject to OD-4 before P6-1); gated slices note their exact dependency.

| ID | Gap | Affected Slice(s) | Options | Trade-offs | Recommendation |
|---|---|---|---|---|---|
| **OD-1** | **D6 — `ModuleParseError` naming** (`docs/decisions/frontend-type-system-rewrite.md` §4.2 locks `ModuleParseError`, while tree has `ModuleError` at `src/typeck/modules/error.rs:6` and `ModuleGraphError`/`ModuleSyntaxError` at `src/typeck/modules/graph.rs:53`) | **P6-19** | **Option A**: Rename `ModuleSyntaxError` → `ModuleParseError` (adding `diagnostic: Option<Diagnostic>`), update `ModuleGraphError::Parse(ModuleParseError)`, re-export from `typeck::modules`.<br>**Option B**: Keep current Rust names and amend ADR §4.2 to `ModuleError` / `ModuleSyntaxError` / `ModuleGraphError`. | Option A makes tree match accepted ADR §4.2 verbatim with tiny mechanical diff (~6 files, zero runtime impact). Option B avoids touching `graph.rs`/`pipeline.rs`/`lsp/document.rs` but edits an Accepted ADR. | **Option A** (Recommended: rename to `ModuleParseError`, keeping ADR §4.2 intact). |
| **OD-2** | **D4 — `MORABC02` wire format for `GlobalMeta.name` & `CompiledPattern` symbol `String`s** (`src/mir/control/ir/mod.rs:390,441` carry raw `String` for module export aliases and pattern struct/variant/dict-key/type names) | **P6-14** | **Option A**: Convert `GlobalMeta.name` & `CompiledPattern` symbol strings to `SymbolId`, bump `BYTECODE_VERSION` `7 -> 8` (rejecting v6 & v7 before payload decode), amend ADR §10 & §13.1 #6 (`v7` → `v8`).<br>**Option B**: Unify `SymId` → `SymbolId` and `SymbolTable` (P6-12/P6-13) keeping v7 wire format, and amend ADR §4.1 to exempt `GlobalMeta.name` & `CompiledPattern` string literals. | Option A achieves literal ADR §4.1 compliance (bytecode/VM consume ONLY `SymbolId`, smaller `.morac` payloads, faster pattern matching) at the cost of a clean v7 → v8 version bump and tightening `pattern.rs` (`256/256` baseline). Option B preserves v7 wire bytes but leaves raw symbol strings in IR/bytecode/VM. | **Option A** (Recommended: full `SymbolId` in bytecode + clean `MORABC02` v8 bump). |
| **OD-3** | **D5 — `L3002` `AnyDensityConfig` target in CLI/pipeline** (ADR §6.3 requires per-module `any` density lint `L3002` wired into CLI/pipeline; `tests/any_policy.rs:154` uses `"std/example.mora"`) | **P6-18** | **Option A**: Count explicit `any` annotations per compiled `.mora` module in `elaborate`, expose `AnyDensityConfig` via `pipeline` facade, wire `--any-density-config <path>` into CLI (`--check` / `run` / `build`) and LSP, while keeping `AnyCensus` as the Rust `src/` guard (`rule_gap == 0`).<br>**Option B**: Wire a `mora lint-any` subcommand that only scans Rust `src/` via `AnyCensus`. | Option A gives Mora language users real `L3002` warnings on `.mora` modules (matching existing `tests/any_policy.rs:154` fixture `"std/example.mora"`) AND preserves strict `rule_gap == 0` on compiler Rust `src/`. Option B leaves user `.mora` code unlinted and couples the end-user CLI to compiler source layout. | **Option A** (Recommended: `.mora` module explicit-`any` density lint in `elaborate` / `pipeline` / CLI / LSP). |
| **OD-4** | **D3' — `TypeArena` interning granularity** (ADR §6.2 sentence 3 specifies `TypeArena` interns `Type`, `Shape`, `Device`, `EffectRow`, `Nominal`) | **P6-1, P6-2, P6-3** | **Option A**: Extend `TypeArena` with `ShapeId`, `DeviceId`, `EffectRowId`, `NominalId` alongside `TypeId` and store them in `TypeckResults` (`expr_effects: HashMap<K, EffectRowId>`, `TensorWitness { dtype: TypeId, shape: ShapeId, device: DeviceId }`).<br>**Option B**: Intern only `TypeId` in `TypeArena`, leaving `ShapeType`, `DeviceType`, and `EffectRow` uninterned by value in `TypeckResults`. | Option A matches ADR §6.2 verbatim, deduplicates repeated tensor shapes/devices/effect rows, and makes `TensorWitness` `Copy` (12 bytes). Option B is slightly smaller in P6-1/P6-2 but leaves ADR §6.2 partially unfulfilled. | **Option A** (Recommended: full 5-ID `TypeArena` matching ADR §6.2). |

### 6.2 Risks and Mitigations

| Risk | Concrete Failure Mode | Mitigation Built Into This Plan |
|---|---|---|
| **`src/runtime/vm/value_ops/pattern.rs` has 0 lines of `RUNTIME_BASELINE` headroom (`256 / 256`)** | Adding `&SymbolTable` resolution lines in P6-14 causes `core_architecture_guard` `runtime_baseline` failure. | P6-14 explicitly budgets `<= 256` effective lines (compact match arms / reuse helper `let sym = |id| symbols.resolve(id);`) and runs `core_architecture_guard` in Step 4; `RUNTIME_BASELINE` is NEVER relaxed. |
| **`FILE_BUDGET_LINES = 2000` exceeded in `src/typeck/core/**`** | Porting `hir_hm` (~9800 lines) monolithically into 1–2 files trips `core_architecture_guard`. | `src/typeck/core/` is split across 12 focused modules (§2.1), each budgeted `<= 1600` effective lines (400-line safety margin); `core_architecture_guard` runs in every slice. |
| **`DEPENDENCY_ALLOWLIST` violated by CLI `L3002` wiring (`app -> typeck`)** | Importing `mora::typeck::lint::any_density::AnyDensityConfig` directly in `src/main.rs` fails `dependency_allowlist_edges_are_clean`. | P6-18 re-exports `AnyDensityConfig` through `src/pipeline.rs` (`app -> pipeline -> typeck`), keeping allowlist violations at 0. |
| **`tests/pub_fn_zero_ref_census.rs` fails on new `pub fn` helpers** | Adding `pub fn` in `common::ids::SymbolTable`, `TypeArena`, or `typeck::core` without callers/tests fails the zero-ref census. | Every new `pub fn` introduced in P6-1..P6-18 has at least one direct production or contract-test caller in the very same slice, and `cargo test --test pub_fn_zero_ref_census` runs in Stage A/B verification. |
| **`tests/any_policy.rs` exact line-number ledger drift during edits** | Editing files that contain audited `explicit_contract` `Type::Any` occurrences shifts line numbers and fails `AnyCensus::audit`. | Every slice modifying any file tracked in `any_census.json` updates line numbers and occurrence totals in `src/typeck/lint/any_census.json` & `tests/any_policy.rs` in the same commit and runs `cargo test --test any_policy`. |
| **Cross-module `TypeId` provenance confusion** | Mixing `TypeId` from module A's `TypeArena` into module B's `TypeArena` silently mis-resolves types. | `ImportedModuleSymbols` exports value-level `Type` (and `EffectRow`) at module boundaries; `Checker::inject_imported` re-interns imported signatures into the current module's `TypeArena`. `TypeId` never crosses `TypeArena` boundaries unchecked. |
| **Bidirectional checking breaks unannotated legacy idioms in `std/` or `examples/`** | Stricter bidirectional checking rejects code that previously relied on `hir_hm` `Type::Any` fallbacks (e.g., `std/nn/gguf.mora`, `std/nn/safetensors.mora`). | P6-10 runs all 10 conformance fixtures against `core` BEFORE P6-11 cutover; P6-11 runs the entire `cargo test --all-targets -j 1 --no-fail-fast` suite; dynamic `to_device`/`from_bytes` in P6-16 use fresh `TypeVar`/`DeviceType::Var` so valid polymorphic weight loaders remain cleanly typed. |
| **A10 ledger mismatch on `hir_hm/tests.rs` deletion** | Deleting `src/typeck/hir_hm/tests.rs` (59 baseline tests) without 1-to-1 migration breaks `frontend_rewrite_test_migration`. | P6-11 migrates all 59 tests 1-to-1 to `src/typeck/core/tests.rs` with identical function names, registers all 59 as `migrated_to_new_frontend` in `tests/frontend_rewrite_test_migration.json`, and moves the entry in `tests/test_classification.json`. |

### 6.3 Explicit Non-Goals (Out of Scope for Phase 6)

- **Native machine-code AOT / LLVM / Cranelift backend** and any rewriting of Rust runtime primitives into `.mora` (frozen by `docs/decisions/freeze-pseudo-bootstrapping.md` and `AGENTS.md` §0.8).
- **Trait `out` parameters (P6-4 roadmap)** and **compile-time `einsum` (P6-5 roadmap)** — already registered as non-rewrite roadmap items in `docs/frontend-type-system-rewrite-migration-plan.md` §8.
- **Runtime value-layer shape algebra (`src/runtime/compute_dag.rs`)** — explicitly separate per `docs/decisions/runtime-value-shape.md`.
- **Rewriting the 224 audited `explicit_contract` `Type::Any` occurrences** (e.g., user-written `any` type syntax, JSON interop boundary, runtime/FFI dynamic boundary, type-checker handling of explicit user `any`) — ADR §6.3 explicitly permits explicit `any` contracts.
- **Rewriting Git history or squashing prior R5 commits** — prohibited by repository constraints and already recorded in ADR §13.1.
- **Changing locked public signatures in `docs/core-kernel-contract.md` §3** (`parse_hir`, `HirLowerError`, `elaborate`, `elaborate_for_lsp`, `lower_typed`, `CompiledProgram`, `compile_source`, `check_source`, `verify_program`, `encode_package`, `decode_package`, `Diagnostic`, `ModuleGraph`, `execute_program`, `run_main_task`) — all remain 100% preserved.

---

## Plan Self-Review

- **Spec coverage**:
  - D3 (bidirectional `core` production checker, zero dual-track, `hir_hm` deleted): Covered by §1.1, §1.2, §2.1, §2.2, §2.5, Slices P6-4..P6-11, §4, §5.1.
  - D3' (`TypeArena`/`TypeId` in solver, `TypeckResults`, caches, lowering): Covered by §1.3, §2.2, §2.3, Slices P6-1..P6-3, P6-10, P6-19, §4, §5.1, OD-4.
  - D4 (`SymbolId` in symbol tables, lowering, bytecode, VM): Covered by §1.4, §2.3, Slices P6-1, P6-2, P6-12..P6-14, §4, §5.1, OD-2.
  - D5 (all 122 `rule_gap` entries closed with real rules + `L3002` wired into CLI/pipeline): Covered by §1.5 (`22 + 24 + 21 + 55 = 122` entries / `22 + 24 + 21 + 57 = 124` occurrences verified), §1.6, Slices P6-4, P6-11, P6-15..P6-18, §4, §5.1, OD-3.
  - D6 (`ModuleParseError` naming alignment): Covered by §1.7, §2.4, Slice P6-19, §4, §5.1, OD-1.
- **Placeholder scan**: Zero `TBD`, `TODO`, "similar to above", or omitted test code across all 19 slices. Every slice has exact files, interfaces, runnable failing test code, failure command, implementation steps, verification commands, and commit message.
- **Type & name consistency**: `SymbolTable`, `TypeArena`, `TypeId`, `ShapeId`, `DeviceId`, `EffectRowId`, `NominalId`, `CoreCheckOutput`, `check_program`, `check_program_with_modules`, `check_program_with_imported`, `check_module`, `AnyDensityConfig`, `CompileOptions`, and `ModuleParseError` are consistent across §2, Slices P6-1..P6-19, §4, and §6.1.
- **Guard & constraint compliance**: Respects `DEPENDENCY_ALLOWLIST` (`app -> pipeline -> typeck`), `FILE_BUDGET_LINES <= 2000`, `RUNTIME_BASELINE` (including `pattern.rs` 0-line headroom), A10 ledger rules (including 1-to-1 migration of 59 `hir_hm/tests.rs` unit tests), no frozen test counts/perf numbers as contracts, no compatibility facades or dual-track retention.
