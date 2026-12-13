# Task R5-4 Report — Frontend v2 Final Acceptance

## Status

**DONE_WITH_CONCERNS.** All required acceptance gates are green. The concerns are non-blocking and explicit: Step 0 interactive rebase was skipped because it was not authorized, and the existing structural dependency guard does not prove complete ADR dependency-whitelist convergence.

## Scope, base, and history

- Worktree: `D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite`
- Branch: `frontend-type-system-rewrite`
- Requested base HEAD: `5df1b2e73a8e6a9837f37e110d82a5308f97c460`
- Initial worktree: clean.
- R5-1 implementation commit: `90d7068b57c2e8d11c0a5dc748bc3864b8738ecd` — `feat: upgrade bytecode to v7`
- R5-2 cutover commit: `d90e2132f92e143f8e38e16029e0855ccb93ba5f` — `refactor: cut over to frontend v2 pipeline`
- R5-3 retirement commit: `61ed970cbbe85d985d00ef2a2878323eae9bab7c` — `refactor: retire cutover phase scaffolding`
- Later R5-2/R5-3 acceptance bookkeeping commits remain in history.
- **Step 0 skipped:** no `git rebase -i`, amend, reset, force-push, or other history rewrite was performed. R5-1/R5-2/R5-3 remain separate commits as required by the dispatch prompt.

## Environment

- Rust: `rustc 1.100.0 (0ef1bc386 2026-11-09)`, LLVM 23.1.5
- Cargo: `cargo 1.100.0 (3acc79c0c 2026-11-05)`
- Target: `x86_64-pc-windows-msvc`
- OS: Windows 11 build 26300
- CPU: AMD Ryzen 9 8945HX, 16 cores / 32 logical processors
- RAM: 34,142,187,520 bytes
- GPU: NVIDIA GeForce RTX 5070 Laptop GPU

The environment matches the pinned baseline recorded in `docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite-baseline.md`.

## A1–A12 final acceptance evidence

The R5-4 controller evidence template renumbers the original design matrix. The migration plan preserves the original matrix in §4.1 and records the final template matrix in §4.2 with an explicit mapping; no numbering conflict is silently resolved.

| ID | Required evidence | Status | Evidence |
|---|---|---|---|
| A1 | Final tree structure and frontend v2 dependency edges | PASS | `target/r5-4-a1-a8-a10-a12-focused.log`: `core_architecture_guard` 9/9; forbidden-edge hits 0; legacy path ledger 0/12; production ModuleGraph-before-root-CST/HIR guard passes. `target/r5-4-final-architecture-doc-guards.log` repeats 9/9. Complete ADR whitelist convergence remains explicitly out of the guard's proof scope. |
| A2 | Static/runtime defect probes preserve exit-code contract | PASS | `target/r5-4-a1-a8-a10-a12-focused.log`: `defect_probe_gates` 17 passed / 1 ignored helper; 70/70 matched: 46 contract/regression executed, 23 characterization (15 executed / 8 static), 1 known-defect static; 0 platform-skipped. |
| A3 | Typed conclusions are consumed; tampering fails closed | PASS | Same focused log: `lowering_typed_results` 25/25 and `tensor_rules_v2` 10/10. Missing/tampered method, trait, effect, tensor witness, and tensor lowering-plan conclusions fail closed. |
| A4 | Any/Unknown/Error census and boundary policy | PASS | Same focused log: `any_policy` 15/15 and `hir_type_syntax` 5/5. Baseline census 301 occurrences / 46 files (267 / 41 excluding test files), implicit Any rejection, public-signature and LSP Unknown/Error boundaries pass. |
| A5 | CST lossless/fmt idempotence; HIR identity; incremental reuse | PASS | Same focused log: `cst_lossless` 7/7, `cst_format` 8/8, `cst_incremental` 6/6, `hir_identity` 6/6, `hir_clone` 6/6, `lsp_incremental` 5/5, `lsp_no_reparse` 10/10. |
| A6 | Macro hygiene and precompiled-only runtime | PASS | Same focused log: `macro_hygiene` 34/34 and `runtime_precompiled_only` 8/8. Runtime macro/dynamic-code entry points remain absent. |
| A7 | ModuleGraph closure/visibility/library rules; zero runtime source reads | PASS | Same focused log: `module_graph` 25/25, `library_module_rules` 11/11, `runtime_precompiled_only` 8/8. Missing precompiled modules fail closed. |
| A8 | Bytecode v7 round-trip and v6 rejection | PASS | Same focused log: `bytecode_v7` 2/2. v7 checksum/round-trip/zero-source execution pass; checksum-valid v6 is rejected before payload decoding. |
| A9 | Performance baseline comparison | PASS | `target/r5-4-performance-summary.md`; clean release and post-release full-suite measurements are below the preserved plan thresholds. |
| A10 | Test migration manifest arithmetic and classification | PASS | Same focused log: `frontend_rewrite_test_migration` 7/7 and `test_classification` 4/4. Arithmetic: `2173 - 34 + 546 = 2685`; ledger entries: 585. |
| A11 | Build/runtime performance measurements | PASS | `target/r5-4-performance-summary.md` and four `target/r5-4-example-*.measure.log` files; release build, post-release suite, and all examples exit 0. |
| A12 | Documentation and architecture guards | PASS | `target/r5-4-final-architecture-doc-guards.log`: `core_architecture_guard` 9/9, `doc_link_hygiene` 1/1, `agent_context_authority` 4/4. Final full-suite rerun is retained at `target/r5-4-final-full-serialized.log`. |

Focused evidence total: 22 result blocks / 225 passed / 0 failed / 1 ignored helper. Log SHA-256: `DFB22949A133DE9EC838917037EC15529E482D2D00B71C5670A25A119550DAEA`.

No new acceptance assertion was required: every A1–A12 item already had executable coverage, so no `target/r5-4-red.log` was generated. A10 and classification were unchanged because no tests were added, removed, or reclassified.

## Full serialized suite and static gates

### Full serialized suite

Command:

```text
cargo test --all-targets -j 1 --no-fail-fast
```

Results:

| Run | Result blocks | Passed | Failed | Ignored | Measured | Filtered | Wall | Exit | Log |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| Cold target | 303 | 2685 | 0 | 2 | 0 | 0 | 894.002 s | 0 | `target/r5-4-full-serialized.log` |
| Post-release | 303 | 2685 | 0 | 2 | 0 | 0 | 333.566 s | 0 | `target/r5-4-full-serialized-post-release.log` |
| Final documentation-tree rerun | 303 | 2685 | 0 | 2 | 0 | 0 | 319.164 s | 0 | `target/r5-4-final-full-serialized.log` |

The cold run is retained as additional evidence and includes compilation from an initially absent `target/` directory. The post-release run is the plan-shaped performance comparison. The final rerun validates the updated documentation tree. Final log SHA-256: `97B11F2D661D49C678C7F223C19181041290338F8A282F6FEFD310F5E55A627D`.

The two ignored tests are intentional non-platform gates:

- `tests/defect_probe_gates.rs::descendant_pipe_helper` — subprocess helper for the descendant-pipe timeout regression.
- `tests/switch_threaded.rs::switch_threading_is_faster_on_tight_loop` — release-only performance guard, explicitly ignored in normal test runs.

### Formatting, Clippy, and architecture/document guards

| Command | Result | Log |
|---|---|---|
| `cargo fmt --all -- --check` | exit 0 | `target/r5-4-final-fmt.log` |
| `cargo clippy --all-targets --all-features -- -D warnings` | exit 0 | `target/r5-4-final-clippy.log` |
| `cargo test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority` | 14 passed / 0 failed / 0 ignored; exit 0 | `target/r5-4-final-architecture-doc-guards.log` |

Final guard log SHA-256: `0F76F0D0F43FF419F57BEE3B61D1B72D2A7D0BE76B628FF75EEEBD561298469C`.

## Release build and performance baseline

The descriptive baseline in the migration plan is preserved unchanged:

| Metric | Baseline | Threshold | R5-4 result |
|---|---:|---:|---|
| Clean release build wall | 30.253 s | <= 60.506 s | 47.957 s first clean run; 49.121 s direct-Process corroboration |
| Clean release build peak working set | 1,760,985,088 bytes | <= 3,521,970,176 bytes | 1,562,578,944 bytes first clean run; 1,836,085,248 bytes direct-Process corroboration |
| Full test wall | 258.554 s | <= 517.108 s | 333.566 s post-release |

Evidence:

- First clean release build: `target/r5-4-release-build.measure.log` — 47.957 s, 1,562,578,944 bytes, command tool exit 0. The wrapper did not populate its `EXIT_CODE` field, but the invoking tool returned exit 0 and the build output completed successfully.
- Corroborating clean release build using `System.Diagnostics.Process`: `target/r5-4-release-build-clean.measure.log` — 49.121 s, 1,836,085,248 bytes, exit 0.
- Post-release full suite: `target/r5-4-full-serialized-post-release.log` — 333.566 s, exit 0.
- Consolidated summary: `target/r5-4-performance-summary.md`.

No baseline value was rewritten to hide a regression. The 894.002 s cold run is not used as the comparable measurement because it includes all test-target compilation; the 333.566 s post-release run is below the 517.108 s threshold.

## Four flagship examples

All commands used the required form `cargo run --bin mora -- <example>` and exited 0.

| Example | Wall | Semantic result | Log |
|---|---:|---|---|
| `examples/llm_train_and_serve_e2e.mora` | 6.384 s | BPE round-trip, training loss decrease, Safetensors/GGUF checkpoint round-trip, live HTTP/SSE/RadixAttention/MCP trace; `E2E LLM Train-Serialize-Serve PASS` | `target/r5-4-example-llm-train-serve.measure.log` |
| `examples/ai_compute_dag_and_autograd.mora` | 3.037 s | devices `[cpu, cuda:0, vulkan:0]`; grad/JVP/HVP, fused RMSNorm+Linear and FlashAttention DAG, KV-cache CoW paging completed | `target/r5-4-example-ai-compute-dag.measure.log` |
| `examples/cloud_http_https_mcp.mora` | 3.116 s | spawn/channel/select, loopback HTTP health 200, MCP tools/call and resources/read completed; three requests served cleanly | `target/r5-4-example-cloud-http-https-mcp.measure.log` |
| `examples/ml_weights_safetensors_gguf.mora` | 2.923 s | Safetensors f32/f16/bf16 bit-exact round-trip; GGUF v3 metadata/tensor round-trip and Q8_0 quantization checks passed | `target/r5-4-example-ml-weights.measure.log` |

Peak working-set sampling for these short invocations was not reliable, so no peak-memory claim is made for the examples. Exit codes, wall times, and semantic output are recorded.

## Platform-gated probes

- Defect manifest: 70 probes total; 69 `platform=any`, 1 `platform=windows`.
- Current Windows run: 0 platform-skipped probes. The Windows-specific descendant/job probes executed and passed.
- Guard modes: 61 run, 8 static, 1 static-only. Static-only probes are explicitly recorded rather than executed.
- Normal-suite ignored tests are the two intentional non-platform gates listed above; they are not reported as platform skips.
- GPU-capable examples and tests ran on the current host and reported `cuda:0` / `vulkan:0` device discovery; no GPU platform-gated probe was silently skipped.

## Documentation updates

- `docs/frontend-type-system-rewrite-migration-plan.md`
  - Preserved the descriptive baseline and original design matrix.
  - Added the controller-template A1–A12 final evidence matrix with explicit numbering mapping.
  - Recorded full-suite, fmt, Clippy, guard, release, performance, and example evidence.
  - Marked R5 and R5-4 complete and recorded the Step 0 skip and dependency-convergence boundary.
- `docs/architecture-diagram.md`
  - Set `Last verified commit` to `5df1b2e73a8e6a9837f37e110d82a5308f97c460`.
  - Updated the verified-by statement to R5-4 evidence.
  - Recorded phase/ALLOW retirement and the permanent structural guard.
  - Kept the complete ADR dependency-whitelist limitation explicit.
- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R5-4-report.md`
  - This full acceptance report.

## Concerns

1. **Step 0 skipped pending authorization.** The plan's interactive rebase was not authorized. R5-1/R5-2/R5-3 remain separate commits; no history rewrite occurred.
2. **Complete ADR dependency convergence remains unproven by the existing guard matrix.** The guarded `use crate::` forbidden-edge matrix passes, but production still contains documented coupling such as `common ↔ error`, `error ↔ typeck`, `mir → typeck`, `mir/control/lower → value`, and `lsp → runtime/value`. This is a pre-existing R5-3 boundary, not a new R5-4 regression, and is not misreported as complete.
3. **Cold full-suite timing is not comparable to the warmed baseline.** The 894.002 s cold run includes compilation from an absent target directory; the required post-release comparison is 333.566 s and passes the preserved threshold.
4. **Example peak memory was not measured reliably.** No peak-memory claim is made for the four short examples.

No unresolved Critical or Important finding remains.

## Worktree and commit

- Initial worktree: clean at `5df1b2e73a8e6a9837f37e110d82a5308f97c460`.
- Intended pre-commit changes: the two documentation files and this report only; all evidence logs and measurement scripts are under ignored `target/r5-4-*`.
- Commit message: `docs: record frontend v2 acceptance`
- The commit hash and post-commit clean-worktree verification are returned by the implementer after the commit is created.
