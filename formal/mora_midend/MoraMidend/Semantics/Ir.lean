import Std

/-!
# Semantic model: v9 instruction set, verifier predicate and codec contract
-/

namespace MoraMidend

inductive Instr where
  | makeTuple (arity : Nat)
  | tupleProj (index : Nat)
  | numericCast (plan : Nat)
  | binarySpec (op : Nat)
  | callStatic (fn : Nat)
  | callBuiltinMethod (method : Nat)
  | callDynTrait (vtable : Nat)
  | fieldAssignSlot (slot : Nat)
  | projectFieldSlot (slot : Nat)
  | loadModuleExport (slot : Nat)
  | initModule (moduleId : Nat)
  | evalEinsum (plan : Nat)
  | execStaticDag (blueprint : Nat)
  | debugSpan (span : Nat)
  | deferLandingPad
  | registerTypeAlias | registerEnum | registerStruct | registerTrait | registerImpl
  | registerTask | registerKernel
  | loadDyn | defineDyn | assignDyn | exportDyn | dynGlobal | importPath
  | pipe | evalAssert | aggregate | stringNumericCast | stringGenericParser
  deriving DecidableEq, Repr

def Instr.isRegister : Instr → Bool
  | .registerTypeAlias | .registerEnum | .registerStruct | .registerTrait | .registerImpl
  | .registerTask | .registerKernel => true
  | _ => false

def Instr.isLegacy : Instr → Bool
  | .registerTypeAlias | .registerEnum | .registerStruct | .registerTrait | .registerImpl
  | .registerTask | .registerKernel => true
  | .loadDyn | .defineDyn | .assignDyn | .exportDyn | .dynGlobal | .importPath => true
  | .pipe | .evalAssert | .aggregate => true
  | .stringNumericCast | .stringGenericParser => true
  | _ => false

theorem register_implies_legacy (i : Instr) (h : i.isRegister = true) : i.isLegacy = true := by
  cases i <;> simp_all [Instr.isRegister, Instr.isLegacy]

structure ModuleIr where
  instructions : List Instr
  metadataReadOnly : Bool
  methodCallDynCount : Nat
  vtableIdsValid : Bool
  metadataIdsValid : Bool
  deriving Repr

def ModuleIr.Verified (m : ModuleIr) : Prop :=
  (∀ i ∈ m.instructions, i.isLegacy = false) ∧
  m.metadataReadOnly = true ∧
  m.methodCallDynCount = 0 ∧
  m.vtableIdsValid = true ∧
  m.metadataIdsValid = true

theorem verified_no_register (m : ModuleIr) (h : m.Verified) (i : Instr)
    (hi : i ∈ m.instructions) : i.isRegister = false := by
  have hleg := h.1 i hi
  cases hb : i.isRegister with
  | false => rfl
  | true =>
    have ht : i.isLegacy = true := register_implies_legacy i hb
    rw [hleg] at ht
    exact absurd ht (by decide)

theorem verified_no_legacy (m : ModuleIr) (h : m.Verified) (i : Instr)
    (hi : i ∈ m.instructions) : i.isLegacy = false := h.1 i hi

theorem verified_metadata_readonly (m : ModuleIr) (h : m.Verified) :
    m.metadataReadOnly = true := h.2.1

theorem verified_method_call_dyn_zero (m : ModuleIr) (h : m.Verified) :
    m.methodCallDynCount = 0 := h.2.2.1

theorem verified_vtable_ids (m : ModuleIr) (h : m.Verified) :
    m.vtableIdsValid = true := h.2.2.2.1

theorem verified_metadata_ids (m : ModuleIr) (h : m.Verified) :
    m.metadataIdsValid = true := h.2.2.2.2

structure CodecV9 where
  encode : ModuleIr → List UInt8
  decode : List UInt8 → Except String ModuleIr
  version : Nat
  roundtrip : ∀ m : ModuleIr, decode (encode m) = Except.ok m
  rejectOld : ∀ (bytes : List UInt8) (tag : Nat) (m : ModuleIr),
    (tag = 6 ∨ tag = 7 ∨ tag = 8) →
    bytes.head? = some (UInt8.ofNat tag) →
    decode bytes ≠ Except.ok m

def CodecV9.VersionValid (c : CodecV9) : Prop := c.version = 9

theorem codec_roundtrip (c : CodecV9) (m : ModuleIr) :
    c.decode (c.encode m) = Except.ok m := c.roundtrip m

theorem codec_rejects_old (c : CodecV9) (bytes : List UInt8) (tag : Nat)
    (hTag : tag = 6 ∨ tag = 7 ∨ tag = 8) (hHead : bytes.head? = some (UInt8.ofNat tag))
    (m : ModuleIr) : c.decode bytes ≠ Except.ok m :=
  c.rejectOld bytes tag m hTag hHead

end MoraMidend
