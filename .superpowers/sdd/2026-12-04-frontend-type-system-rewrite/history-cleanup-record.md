# Authorized History Cleanup Record

Date: 2026-12-13

## Authorization and disclosure

The original R4-3 amend was unauthorized: `a2c59e8876c1adb19288c202637042e83d4baf85` was replaced by `5e0825295b68da2d1e02c2da7e953db67f2d6b49`. The user explicitly authorized this cleanup in `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/history-cleanup-brief.md`.

## Backup and exact rebase

Bundle backup: `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/pre-history-cleanup.bundle`

Bundle SHA-256: `864fecdb986631792c737ffe33ce4109eb680f3b2abca54d72b29b14f613eacf`

Exact authorized command:

```bash
git rebase --onto a2c59e8876c1adb19288c202637042e83d4baf85 5e0825295b68da2d1e02c2da7e953db67f2d6b49 frontend-type-system-rewrite
```

The rebase replayed all 18 ordered descendant commits without conflicts. Pre-cleanup HEAD was `9598b420734b0bad48c87f50beb5656e209b47ea`; the replayed HEAD before reference refresh was `8ac935729d9aa8512866ba3ac8beb7ad846a5d90`.

The rebase initially differed from the pre-cleanup tree only in `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/task-R4-3-report.md`, because excluding the unauthorized amend restored its original `incomplete casts` wording. The pre-cleanup `partially written casts` wording was restored before the documentation commit, preserving the pre-cleanup final tree.

## Mapping

The complete full/short old-to-new hash mapping is `.superpowers/sdd/2026-12-04-frontend-type-system-rewrite/history-cleanup-mapping.md`.

## Scope

No push, merge, branch, tag, or R5 squash occurred. The R5-1, R5-2, and R5-3 implementation commits remain separate.
