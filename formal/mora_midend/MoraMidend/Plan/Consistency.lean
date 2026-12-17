import MoraMidend.Plan.Layers
import MoraMidend.Semantics.Ir

/-!
# Architecture consistency audit

This module records machine-checked conflicts between frozen clauses of the
midend/backend rewrite ADR and the Lean structural model. It does not weaken
or replace any existing theorem.

The findings are:

1. `CompiledProgram` is defined in `src/pipeline.rs` (pipeline layer) while
   `backend::compile_program` takes `&CompiledProgram`; the layer whitelist
   forbids `backend -> pipeline`. Both frozen clauses cannot hold together.
2. The frozen v9 opcode table assigns exactly 56 opcodes to 56 instructions;
   `LoadModuleExport` and `InitModule` are required static-link instructions
   (ADR 4.1 and plan M2-7; also non-legacy constructors of `Instr`), but the
   frozen table assigns them no opcode and rejects unknown/reserved opcodes.
3. `CodecV9.rejectOld` models the old-version tag as the first byte
   (`bytes.head?`), while the frozen v9 container starts with the eight-byte
   magic `MORABC02` and stores the version at bytes 8..10; therefore
   `codec_rejects_old` does not cover the frozen header layout.
-/

namespace MoraMidend
namespace Consistency

/-! ## 1. Frozen CompiledProgram API vs. the 13-layer whitelist -/

/-- A production reference from one layer to an item owned by another layer
    requires the target layer to be listed in the source layer's whitelist. -/
def RequiresDependency (fromLayer toLayer : Layer) : Prop :=
  toLayer ∈ layerDeps fromLayer

/-- ADR 8 freezes `CompiledProgram` in `src/pipeline.rs` (pipeline layer) and
    freezes `backend::compile_program(program: &CompiledProgram, ...)`, so the
    backend API parameter is owned by the pipeline layer. -/
def FrozenCompiledProgramApi : Prop :=
  RequiresDependency .backend .pipeline

/-- ADR 3.2 whitelist: backend may depend only on backend, common, mir,
    mora-asm. This is the same fact as `backend_no_direct_pipeline`. -/
theorem backend_whitelist_excludes_pipeline :
    ¬ RequiresDependency .backend .pipeline :=
  backend_no_direct_pipeline

/-- The two frozen clauses are mutually incompatible. -/
theorem frozen_compiled_program_api_unsatisfiable
    (hApi : FrozenCompiledProgramApi)
    (hWhitelist : ¬ RequiresDependency .backend .pipeline) : False :=
  hWhitelist hApi

/-- A record that explicitly asserts both frozen clauses has no inhabitant. -/
structure FrozenCompiledProgramContract where
  backendTakesCompiledProgram : FrozenCompiledProgramApi
  backendHasNoPipelineEdge : ¬ RequiresDependency .backend .pipeline

theorem no_frozen_compiled_program_contract :
    FrozenCompiledProgramContract → False := by
  intro h
  exact h.backendHasNoPipelineEdge h.backendTakesCompiledProgram

/-! ## 2. Frozen v9 opcode table vs. required static-link instructions -/

/-- The 56 opcodes frozen by ADR 4.5 (all other u16 values are reserved or
    rejected; opcodes 0x0000, 0x001F, 0x0027, 0x0034..=0x00FF and
    0x0107..=0xFFFF are reserved). -/
def frozenV9Opcodes : List (String × Nat) :=
  [ ("Const", 0x0001), ("Copy", 0x0002), ("Unary", 0x0003),
    ("BinarySpec", 0x0004), ("ListLit", 0x0005), ("DictLit", 0x0006),
    ("MakeTuple", 0x0007), ("TupleProj", 0x0008), ("MakeClosure", 0x0009),
    ("MakeDynTrait", 0x000A), ("LoadLocal", 0x000B), ("BorrowLocal", 0x000C),
    ("MoveLocal", 0x000D), ("StoreLocal", 0x000E), ("DropLocal", 0x000F),
    ("DropReg", 0x0010), ("FreshLocalCell", 0x0011), ("IsMissingArg", 0x0012),
    ("LoadUpvalue", 0x0013), ("StoreUpvalue", 0x0014), ("LoadGlobal", 0x0015),
    ("MoveGlobal", 0x0016), ("StoreGlobal", 0x0017), ("ExportGlobal", 0x0018),
    ("KeepAlive", 0x0019), ("NumericCast", 0x001A), ("Index", 0x001B),
    ("IndexAssign", 0x001C), ("FieldAssignSlot", 0x001D),
    ("ProjectFieldSlot", 0x001E), ("TensorSlice", 0x0020),
    ("CallStatic", 0x0021), ("CallBuiltinMethod", 0x0022),
    ("CallDynTrait", 0x0023), ("CallGeneric", 0x0024),
    ("GetConstGeneric", 0x0025), ("CallBuiltinModule", 0x0026),
    ("MatchPattern", 0x0028), ("Handle", 0x0029), ("Spawn", 0x002A),
    ("Select", 0x002B), ("NoGrad", 0x002C), ("TryProbe", 0x002D),
    ("TryUnwrap", 0x002E), ("Assert", 0x002F), ("EvalEinsum", 0x0030),
    ("ExecStaticDag", 0x0031), ("DebugSpan", 0x0032),
    ("DeferLandingPad", 0x0033), ("Jump", 0x0100), ("Branch", 0x0101),
    ("Return", 0x0102), ("Perform", 0x0103), ("TailCall", 0x0104),
    ("Halt", 0x0105), ("Unreachable", 0x0106) ]

def frozenV9InstrNames : List String :=
  frozenV9Opcodes.map Prod.fst

def frozenV9OpcodeValues : List Nat :=
  frozenV9Opcodes.map Prod.snd

theorem frozenV9Opcodes_length : frozenV9Opcodes.length = 56 := by decide

theorem frozenV9OpcodeValues_nodup : frozenV9OpcodeValues.Nodup := by decide

theorem loadModuleExport_not_in_frozen_table :
    "LoadModuleExport" ∉ frozenV9InstrNames := by decide

theorem initModule_not_in_frozen_table :
    "InitModule" ∉ frozenV9InstrNames := by decide

/-- A v9 encoder/verifier that accepts exactly the frozen opcode table
    (`(name, op) ∈ frozenV9Opcodes ↔ opcode name = some op`) cannot assign any
    opcode to the two required static-link instructions. -/
theorem static_link_instrs_have_no_frozen_opcode
    (opcode : String → Option Nat)
    (hTable : ∀ name op, opcode name = some op ↔ (name, op) ∈ frozenV9Opcodes) :
    opcode "LoadModuleExport" = none ∧ opcode "InitModule" = none := by
  constructor
  · cases h : opcode "LoadModuleExport" with
    | none => rfl
    | some op =>
      have hmem : ("LoadModuleExport", op) ∈ frozenV9Opcodes :=
        (hTable "LoadModuleExport" op).mp h
      have hname : "LoadModuleExport" ∈ frozenV9InstrNames :=
        List.mem_map.mpr ⟨("LoadModuleExport", op), hmem, rfl⟩
      exact False.elim (absurd hname loadModuleExport_not_in_frozen_table)
  · cases h : opcode "InitModule" with
    | none => rfl
    | some op =>
      have hmem : ("InitModule", op) ∈ frozenV9Opcodes :=
        (hTable "InitModule" op).mp h
      have hname : "InitModule" ∈ frozenV9InstrNames :=
        List.mem_map.mpr ⟨("InitModule", op), hmem, rfl⟩
      exact False.elim (absurd hname initModule_not_in_frozen_table)

/-- ADR 4.1 and plan M2-7 require static-link instructions in v9 modules;
    `Instr.loadModuleExport` and `Instr.initModule` are non-legacy in Ir.lean. -/
def StaticLinkInstructionsRequired (opcode : String → Option Nat) : Prop :=
  opcode "LoadModuleExport" ≠ none ∧ opcode "InitModule" ≠ none

theorem frozen_opcode_table_conflicts_with_static_link
    (opcode : String → Option Nat)
    (hTable : ∀ name op, opcode name = some op ↔ (name, op) ∈ frozenV9Opcodes)
    (hRequired : StaticLinkInstructionsRequired opcode) : False := by
  have hNone := static_link_instrs_have_no_frozen_opcode opcode hTable
  exact hRequired.1 hNone.1

/-! ## 3. CodecV9 model boundary vs. frozen v9 header -/

/-- First eight bytes of the frozen v9 container: magic "MORABC02". -/
def v9MagicBytes : List UInt8 :=
  [0x4D, 0x4F, 0x52, 0x41, 0x42, 0x43, 0x30, 0x32]

theorem v9_header_head_is_magic (rest : List UInt8) :
    (v9MagicBytes ++ rest).head? = some (0x4D : UInt8) := rfl

theorem legacy_tag_not_magic (tag : Nat)
    (hTag : tag = 6 ∨ tag = 7 ∨ tag = 8) :
    UInt8.ofNat tag ≠ (0x4D : UInt8) := by
  rcases hTag with h | h | h <;> subst h <;> decide

/-- A well-formed v9 header can never satisfy the old-version premise used by
    `CodecV9.rejectOld` (first byte equal to 6, 7 or 8). -/
theorem v9_header_never_matches_legacy_head
    (rest : List UInt8) (tag : Nat)
    (hTag : tag = 6 ∨ tag = 7 ∨ tag = 8) :
    (v9MagicBytes ++ rest).head? ≠ some (UInt8.ofNat tag) := by
  intro h
  rw [v9_header_head_is_magic rest] at h
  have heq : (0x4D : UInt8) = UInt8.ofNat tag := Option.some.inj h
  exact legacy_tag_not_magic tag hTag heq.symm

end Consistency
end MoraMidend
