#!/usr/bin/env python3
"""Check consistency between the v3.0 plan/ADR and the Lean formalization."""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent
REPO = ROOT.parent.parent
PLAN = REPO / "docs" / "midend-backend-rewrite-migration-plan.md"
ADR = REPO / "docs" / "decisions" / "midend-backend-rewrite.md"
TASKMAP = ROOT / "MoraMidend" / "Plan" / "TaskMapping.lean"
ACCEPT = ROOT / "MoraMidend" / "Plan" / "Acceptance.lean"

errors = []

def fail(msg):
    errors.append(msg)

plan_text = PLAN.read_text(encoding="utf-8")
adr_text = ADR.read_text(encoding="utf-8")
taskmap_text = TASKMAP.read_text(encoding="utf-8")
accept_text = ACCEPT.read_text(encoding="utf-8")

# 1. Task IDs
plan_pairs = re.findall(r"\bM([0-7])-([0-9]+)\b", plan_text)
plan_ids = {f"M{a}_{b}" for a, b in plan_pairs}
lean_ids = set(re.findall(r"^\s*\|\s*(M[0-7]_[0-9]+)\s*$", taskmap_text, re.M))
if len(plan_ids) != 41:
    fail(f"plan task id count is {len(plan_ids)}, expected 41")
if plan_ids != lean_ids:
    fail(f"task id mismatch: only-plan={sorted(plan_ids - lean_ids)} only-lean={sorted(lean_ids - plan_ids)}")
if "allTasks_length : allTasks.length = 41" not in taskmap_text:
    fail("missing allTasks_length = 41 theorem")

# 2. B1-B18
plan_b = {int(x) for x in re.findall(r"\bB(\d{1,2})\b", plan_text)}
if plan_b != set(range(1, 19)):
    fail(f"plan B ids are {sorted(plan_b)}, expected 1..18")
for i in range(1, 19):
    if f"structure B{i}Evidence" not in accept_text:
        fail(f"missing B{i}Evidence in Acceptance.lean")

# 3. Invariants
if "allInvariants_length : allInvariants.length = 16" not in accept_text:
    fail("missing allInvariants_length = 16 theorem")
if accept_text.count("structure InvariantsEvidence") != 1:
    fail("missing InvariantsEvidence structure")

# 3b. Every slice label used in the plan must be defined in the mapping line
slice_labels = set(re.findall(r"\bM[0-7][a-c]\b", plan_text))
mapping_line = next((l for l in plan_text.splitlines() if "阶段子标签映射" in l), "")
for label in sorted(slice_labels):
    if not re.search(rf"{label}\s*=", mapping_line):
        fail(f"slice label used but not defined in mapping line: {label}")

# 4. No revision-marker residue in plan/ADR
banned_regex = re.compile(r"(?<![A-Za-z0-9_])(F(?:[1-9]|1[01])|N[1-9]|v2\.[234])(?![A-Za-z0-9_])")
for label, text in (("plan", plan_text), ("adr", adr_text)):
    for m in banned_regex.finditer(text):
        fail(f"{label} contains revision marker residue: {m.group(0)}")
    for phrase in ("修订落点", "按评审", "评审"):
        if phrase in text:
            fail(f"{label} contains revision phrase: {phrase}")

# 5. No sorry / admit in Lean sources
for f in ROOT.rglob("*.lean"):
    if ".lake" in f.parts:
        continue
    text = f.read_text(encoding="utf-8")
    if re.search(r"\b(sorry|admit)\b", text):
        fail(f"{f.relative_to(REPO)} contains sorry/admit")

# 6. Key theorem declarations exist
all_lean = "\n".join(
    f.read_text(encoding="utf-8")
    for f in ROOT.rglob("*.lean")
    if ".lake" not in f.parts
)
for thm in (
    "layerDag_acyclic",
    "runtimeSublayerDag_acyclic",
    "usesSatisfied",
    "planComplete_implies_acceptance",
    "planComplete_implies_invariants",
    "planComplete_implies_semantic_corollaries",
    "semantic_corollaries",
    "layoutOf_wellFormed",
    "classify_native_iff",
    "callee_forces_state_machine",
    "verified_no_register",
    "codec_roundtrip",
    "load_once",
    "load_readOnly",
    "wx_stage_never_wx",
    "reuse_requires_barrier_guard",
    "success_tag_zero",
    "eval_sound",
    "frozen_compiled_program_api_unsatisfiable",
    "frozen_opcode_table_conflicts_with_static_link",
    "v9_header_never_matches_legacy_head",
):
    if thm not in all_lean:
        fail(f"missing theorem: {thm}")

if errors:
    print("COVERAGE CHECK FAILED:")
    for e in errors:
        print(" -", e)
    sys.exit(1)

print(f"task ids: {len(plan_ids)} == Lean TaskId count 41")
print("B1-B18: all present in plan and Acceptance.lean")
print("invariants: 16")
print("revision-marker residue: none")
print("sorry/admit in Lean sources: none")
print("key theorems: all present")
print("COVERAGE CHECK PASSED")
