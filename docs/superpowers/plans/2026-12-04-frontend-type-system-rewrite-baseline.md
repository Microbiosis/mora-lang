# Mora Frontend and Type System Rewrite Baseline

## Baseline identity

- Baseline commit: `31f481402081e9bfb46c610f456c04255259ebce`
- Isolated baseline worktree: `D:/Github/mora-lang/.worktrees/frontend-type-system-rewrite-r0-1-baseline`
- Clean-tree evidence: `git status --porcelain=v1` produced no output in the baseline worktree.
- Evidence captured at: `2026-12-04T12:34:51.2635003Z`
- Baseline HEAD and clean status were reconfirmed while assembling this record.

## Toolchain

Captured with `rustc -Vv` and `cargo -V`:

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

## Hardware

- OS: Microsoft Windows 11 家庭版 中文版 10.0.26300 (build 26300)
- CPU: AMD Ryzen 9 8945HX with Radeon Graphics
- Physical cores: 16
- Logical processors: 32
- CPU max clock: 2501 MHz
- Physical memory: 34,142,187,520 bytes (31.8 GiB)
- GPU: GameViewer Virtual Display Adapter; NVIDIA GeForce RTX 5070 Laptop GPU

## Release build

Command run in the baseline worktree:

```bash
cargo build --release --bin mora
```

Recorded result:

```text
Finished `release` profile [optimized] target(s) in 34.91s
```

## Full test suite

Command run in the baseline worktree:

```bash
cargo test --all-targets -j 2 --no-fail-fast
```

Recorded result:

```text
271 targets / 2173 passed / 0 failed / 1 ignored
```

The test-profile build reported `Finished test profile [unoptimized + debuginfo] target(s) in 2m 34s`. Peak memory was not measured, so no peak-memory claim is made.

## Raw evidence

Paths are relative to the active worktree root:

- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/r0-1-evidence/toolchain-hardware.txt`
- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/r0-1-evidence/release-build.log`
- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/r0-1-evidence/test.log`
- `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/r0-1-evidence/test.utf8.log`

## Verification scope

This record was assembled from the existing evidence. `cargo build` and `cargo test` were not rerun. The document was checked against the evidence logs, and `git diff --check` was run before committing this file.
