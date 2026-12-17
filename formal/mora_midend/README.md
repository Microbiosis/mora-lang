# Mora Midend/Backend Plan — Lean 4 Formalization

This project formalizes the structural contracts and core semantics of
`docs/decisions/midend-backend-rewrite.md` and
`docs/midend-backend-rewrite-migration-plan.md`.

## Build and checks

```bash
cd formal/mora_midend
lake build                      # zero errors, zero warnings, zero sorry
lake env lean AxiomCheck.lean   # only standard axioms (propext / Classical.choice)
python check_coverage.py        # plan-task / B1-B18 / invariant / Lean alignment
```

## Modules

| Module | Responsibility |
|---|---|
| `MoraMidend/Plan/Layers.lean` | 13-layer whitelist + shared crates + transition interp; rank-based acyclicity; Runtime 6-sublayer DAG; forbidden direct edges |
| `MoraMidend/Plan/Phases.lean` | Phase order, artifact producing phase, consumption ordering (usesSatisfied), M2a workspace/loader availability, MoraError boundary split only at M4 |
| `MoraMidend/Semantics/Types.lean` | CallingConv, DType, Device, MirType, LayoutSpec, layout well-formedness |
| `MoraMidend/Semantics/Effects.lean` | FnSummary, requiresStateMachine, merge, conservative classify, callee propagation |
| `MoraMidend/Semantics/Ir.lean` | v9 instructions, legacy/register predicates, verifier predicate, CodecV9 roundtrip/reject contract |
| `MoraMidend/Semantics/Loader.lean` | RawImage validation and one-time read-only ModuleImage loading |
| `MoraMidend/Semantics/Wx.lean` | W^X page permission lifecycle |
| `MoraMidend/Semantics/Perceus.lean` | Reference-counted cell state and reuse/barrier guard |
| `MoraMidend/Semantics/Abi.lean` | Dual-register error-return ABI encoding |
| `MoraMidend/Semantics/Core.lean` | Typed core expression language + big-step evaluation + `eval_sound` (type preservation) |
| `MoraMidend/Plan/Acceptance.lean` | B1-B18 evidence predicates, 16 invariants evidence, final single-executor model, `semantic_corollaries` |
| `MoraMidend/Plan/TaskMapping.lean` | 41 plan tasks (M0-1..M7-4) mapped to evidence or semantic theorems; `PlanComplete` closure theorems |
| `MoraMidend/Plan/Consistency.lean` | Machine-checked architecture conflict audit: frozen `CompiledProgram` API vs. backend whitelist; frozen v9 opcode table vs. required static-link instructions; `CodecV9` old-version model boundary vs. frozen header |
| `PLAN_COVERAGE.md` | Task/B/invariant/theorem coverage matrix |
| `check_coverage.py` | Automated consistency check between docs and Lean declarations |
| `AxiomCheck.lean` | `#print axioms` for key theorems |

## What is proved

- Layer/reachability DAG acyclicity, exact dependency specs, forbidden direct edges.
- Architecture conflict audit (`Consistency.lean`): no model satisfies both the frozen `CompiledProgram` backend API and the backend whitelist; the frozen v9 opcode table cannot encode the required `LoadModuleExport`/`InitModule` instructions; the `CodecV9.rejectOld` first-byte premise is incompatible with the frozen `MORABC02` header magic.
- Phase/artifact ordering: no phase consumes an artifact before its producing phase; M2a workspace skeleton and loader are produced in M2a; MoraError boundary split artifacts are produced only in M4.
- Task count 41, no duplicates; `PlanComplete` implies acceptance evidence, invariants evidence, M2a availability, and `semantic_corollaries`.
- `MirType` layout well-formedness and positive sizes.
- Conservative effect classification: NativeStack iff no risky summary flag; merge propagates risky flags from callee/caller.
- v9 verifier excludes Register*/legacy instructions and dynamic method calls; CodecV9 roundtrip and old-version rejection contract.
- `ModuleImage` loading: valid image succeeds, invalid magic/ABI rejected, loading once only, loaded metadata read-only, second load rejected.
- W^X page lifecycle invariant; Perceus reuse requires uniqueness/deadness/barrier guard; dual-register error tag encoding; core type soundness `eval_sound`.

## What is not claimed

- Empirical gates (cargo test, builds, performance measurements, GPU/Linux/macOS/Tier 2/3 runners) are evidence predicates, not Lean execution.
- Full surface language semantics (HM solver, row unify, trait resolution details), tensor/AD numeric formulas, GPU drivers, OS scheduler and real timing/memory are abstracted by contracts/evidence predicates.
- Lean cannot inspect the Rust implementation; the model states contracts that implementation and guards must satisfy.
