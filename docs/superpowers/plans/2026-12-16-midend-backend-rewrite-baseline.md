# Mora Midend/Backend Rewrite Baseline（Phase M0-2）

> **Status**: Descriptive（基线实测记录，非契约）
>
> **Date**: 2026-12-16
>
> **Plan**: [midend-backend-rewrite-migration-plan.md](../../midend-backend-rewrite-migration-plan.md) §5 M0-2 / §6 B18
>
> **Product baseline anchor**: `3fe712064b3965f2d08cd5277130ca19cdd47aeb`（`v0.113.0`）

## 1. Baseline identity

- Product baseline commit: `3fe712064b3965f2d08cd5277130ca19cdd47aeb` (`v0.113.0`).
- Documentation HEAD during M0 implementation: `ebd874556417cf8a667acb918fb29954dc1ccb45`; `git diff --stat 3fe712064b3965f2d08cd5277130ca19cdd47aeb..HEAD -- src tests` is empty (only documentation commits sit above the product baseline).
- Capture time (UTC): `2026-12-16T11:56:44Z` (release build captured earlier in the same run).
- Worktree status at capture: `git status --porcelain=v1` is intentionally dirty because Phase M0 changes are present in the working tree (JSON `Int/Float`, LSP integer fields, tests/ledgers/probes/scripts/docs); pre-existing untracked `.commandcode/`, `.superpowers/...`, and `formal/mora/` were not modified or staged.
- No network access; no third-party Cargo crates were added.

## 2. Toolchain and hardware

Captured with `rustc +1.100.0 -Vv`, `cargo +1.100.0 -V`, and Windows CIM queries:

```text
rustc 1.100.0 (0ef1bc386 2026-11-09)
binary: rustc
commit-hash: 0ef1bc386059596dada8fb65b50425aab2ea637a
commit-date: 2026-11-09
host: x86_64-pc-windows-msvc
release: 1.100.0
LLVM version: 23.1.5

cargo 1.100.0 (3acc79c0c 2026-11-05)
```

- OS: Microsoft Windows 11 家庭版 中文版 10.0.26300 (build 26300)
- CPU: AMD Ryzen 9 8945HX with Radeon Graphics; 16 physical cores, 32 logical processors; max clock 2501 MHz
- Physical memory: 33,341,980 KiB visible (~31.8 GiB)
- GPU: NVIDIA GeForce RTX 5070 Laptop GPU; GameViewer Virtual Display Adapter

## 3. Release build

Command run (PowerShell, toolchain pinned via `RUSTUP_TOOLCHAIN=1.100.0`):

```powershell
$env:RUSTUP_TOOLCHAIN='1.100.0'
cargo build --release --bin mora
```

Recorded result:

```text
Finished `release` profile [optimized] target(s) in 54.53s
BUILD_EXIT=0
BUILD_SECONDS=54.71
BINARY_BYTES=13071360
BINARY_SHA256=70B1D5DE5C85F5B1363E2F8744A8F77A6AF7191EE32F3D89E1F5C46215211064
```

The later scripted incremental rebuild inside `scripts/measure_example_memory.ps1` took 0.2847357s (cached dependencies/artifacts) and produced the same binary SHA-256.

## 4. Full test suite baseline

Planned command:

```powershell
cargo +1.100.0 test --all-targets -j 1 --no-fail-fast
```

**Status: NOT RUN (recorded blocker; no pass/fail numbers claimed).**

- Disk evidence at capture: drive D: free ≈ 62.7 GB; existing `target/` directory already occupies ≈ 30.6 GB; the repository records a historical ~104 GB pdb footprint for a full `--all-targets` build.
- The M0 plan permits a single full-suite baseline run only after checking disk headroom and obtaining explicit Owner consent; that consent was not given in this turn and the observed free space is below the recorded risk threshold.
- Therefore this baseline makes **no claim** that the full suite passed, failed, or had a specific target/test count. Targeted M0 verification results are recorded separately in the M0 implementation report.

## 5. Fixed grep migration-surface measurements

Commands were executed from repository root with `git grep -l <pattern> -- tests/` and PowerShell `Measure-Object` file counting:

| Pattern | Files | v3.0 §2.2 reference | Match |
|---|---:|---:|---|
| `execute_program` | 132 | 132 | yes |
| `runtime::vm::execute_program` | 101 | 101 | yes |
| `run_main_task` | 22 | 22 | yes |
| `ControlProgram` | 38 | 38 | yes |
| `MORABC02` | 24 | 24 | yes |

Raw output:

```text
execute_program=132
runtime_vm_execute_program=101
run_main_task=22
ControlProgram=38
MORABC02=24
```

## 6. Six flagship example memory/elapsed baseline

Command run:

```powershell
$env:RUSTUP_TOOLCHAIN='1.100.0'
./scripts/measure_example_memory.ps1 -OutputDirectory target/midend-baseline
```

Script changes made in M0-2: `$Examples` now includes all six flagship examples (`hm_basic_demo.mora`, `lean_fbip_symbolic_ad_and_omega.mora` added); the measurement loop now samples immediately after process launch so short-lived examples record non-zero peak working set; summary wording counts all examples dynamically.

Recorded output (UTC `2026-12-16T11:56:14.9577101+00:00`, `GitHead=ebd8745...`, `GitDirty=true`, binary SHA-256 `70B1D5DE...11064`):

```text
SELF_CHECK_EXIT_CODE=0
SELF_CHECK_PEAK_WORKING_SET_BYTES=91512832
SELF_CHECK_PASS
MEASUREMENT examples/llm_train_and_serve_e2e.mora exit=0 wall=0.7835115s peak=24289280
MEASUREMENT examples/ai_compute_dag_and_autograd.mora exit=0 wall=0.4498409s peak=178053120
MEASUREMENT examples/cloud_http_https_mcp.mora exit=0 wall=0.2857263s peak=15327232
MEASUREMENT examples/ml_weights_safetensors_gguf.mora exit=0 wall=0.2214577s peak=13684736
MEASUREMENT examples/hm_basic_demo.mora exit=0 wall=0.0464230s peak=2703360
MEASUREMENT examples/lean_fbip_symbolic_ad_and_omega.mora exit=0 wall=0.0445785s peak=3313664
SUMMARY_PATH=D:\Github\mora-lang\target\midend-baseline\summary.md
MEASUREMENT_PASS
```

| Example | Exit | Wall (s) | PeakWorkingSet64 (bytes) |
|---|---:|---:|---:|
| `examples/llm_train_and_serve_e2e.mora` | 0 | 0.7835115 | 24289280 |
| `examples/ai_compute_dag_and_autograd.mora` | 0 | 0.4498409 | 178053120 |
| `examples/cloud_http_https_mcp.mora` | 0 | 0.2857263 | 15327232 |
| `examples/ml_weights_safetensors_gguf.mora` | 0 | 0.2214577 | 13684736 |
| `examples/hm_basic_demo.mora` | 0 | 0.0464230 | 2703360 |
| `examples/lean_fbip_symbolic_ad_and_omega.mora` | 0 | 0.0445785 | 3313664 |

Maximum observed example peak working set: `178,053,120` bytes. Raw artifacts (not tracked) are under `target/midend-baseline/` including `measurements.json`, `summary.md`, per-example stdout/stderr logs, and `build.*.log`.

### Single binary (`mora build -o`)

Command run:

```powershell
target/release/mora.exe build examples/hm_basic_demo.mora -o target/midend-baseline/hm_basic_demo_single.exe
```

Recorded result:

```text
SINGLE_BUILD_EXIT=0
Built AOT MORABC02 standalone executable -> target/midend-baseline/hm_basic_demo_single.exe
SINGLE_BINARY_BYTES=13074060
SINGLE_RUN_EXIT=0
SINGLE_RUN_WALL_MS=263.9
SINGLE_RUN_PEAK_BYTES=5996544
SINGLE_STDERR=[]
```

Single-binary warm execution peak working set is `5,996,544` bytes (measured with a `Start-Process -PassThru` refresh loop); stdout was captured to `target/midend-baseline/single.stdout.log`.

## 7. Microbenchmarks (`tests/fixtures/midend_bench/`)

Four fixtures were added (sources are versioned in the repository):

| Fixture | Workload |
|---|---|
| `tests/fixtures/midend_bench/tight_loop.mora` | 2,000,000-iteration tight integer loop accumulating `i % 7` |
| `tests/fixtures/midend_bench/tail_recursion.mora` | 100,000 tail-recursive calls |
| `tests/fixtures/midend_bench/method_dispatch.mora` | 200,000 trait-method dispatches (`Counter.add`) |
| `tests/fixtures/midend_bench/f32_dag.mora` | 128×128 f32 `trace_dag` + `compile`, 200 compiled runs |

Command pattern (each fixture executed 3 times with the release binary):

```powershell
$mora='D:\Github\mora-lang\target\release\mora.exe'
foreach ($f in 'tight_loop.mora','tail_recursion.mora','method_dispatch.mora','f32_dag.mora') {
  # run 3 times, measure wall-clock milliseconds with Stopwatch
}
```

Raw run results (milliseconds, elapsed wall time per process):

```text
tight_loop.mora: run1=813.5 run2=784.5 run3=786.0 median=786.0  last=[acc =\t5999995]
tail_recursion.mora: run1=72.5 run2=84.3 run3=65.7 median=72.5  last=[tail =\t100000]
method_dispatch.mora: run1=375.0 run2=378.4 run3=388.7 median=378.4  last=[sum =\t20000100000]
f32_dag.mora: run1=176.6 run2=181.2 run3=187.7 median=181.2  last=[dag sum =\t32024.12890625]
```

All runs exited with code 0 and produced the same final output line. Four-class geometric mean of the medians: `250.0158` ms.

## 8. B18 fixed single-value thresholds (frozen by M0-2)

These are single numeric acceptance thresholds, measured on the host/toolchain above with the release binary and the same fixtures/commands; no ranges or “to be measured” placeholders remain. Correctness precondition: each microbenchmark must exit 0 and print the exact baseline final output value; all six flagship examples must exit 0.

| Metric | M0 baseline | B18 threshold (single value) |
|---|---:|---:|
| `tight_loop.mora` median wall time | 786.0 ms | ≤ 628.8 ms (≥1.25× speedup) |
| `tail_recursion.mora` median wall time | 72.5 ms | ≤ 58.0 ms (≥1.25× speedup) |
| `method_dispatch.mora` median wall time | 378.4 ms | ≤ 302.7 ms (≥1.25× speedup) |
| `f32_dag.mora` median wall time | 181.2 ms | ≤ 144.9 ms (≥1.25× speedup) |
| Four-class geometric mean | 250.0 ms | ≤ 166.6 ms (≥1.50× speedup) |
| Release `mora` binary size | 13,071,360 bytes | ≤ 16,777,216 bytes (16 MiB) |
| `mora build -o` single binary size | 13,074,060 bytes | ≤ 16,777,216 bytes (16 MiB) |
| Peak process memory (six examples max) | 178,053,120 bytes | ≤ 268,435,456 bytes (256 MiB) |

Threshold semantics: every per-workload cap and the geometric-mean cap must all be met simultaneously together with the correctness precondition; any regression above a cap blocks release (B18). These values are frozen for M3/M6/M7 comparisons and may be revised only via an explicit Owner-approved plan update.

## 9. Verification scope and caveats

- Verified: release build identity/result, six-example measurement script PASS with non-zero peak working set, single-binary size/run measurement, fixed grep counts, and four microbenchmarks ×3 runs.
- Not verified / blocked: full `cargo test --all-targets -j 1 --no-fail-fast` baseline (Section 4); no full-suite count is claimed in this document. `lsp_smoke` is reported in the M0 implementation report.
- Measurement caveat: all values come from the Windows host with an intentionally dirty M0 working tree; product baseline code is anchored at `3fe7120` and the M0 delta contains no runtime performance-path changes beyond JSON/LSP integer representation.
- No GPU/Linux/macOS runner measurements were taken; Tier 2/3 remain `blocked-on-runner`.
