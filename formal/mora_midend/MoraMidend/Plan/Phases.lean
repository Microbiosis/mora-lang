import Std

/-!
# Plan structure: phases, artifacts and availability ordering

Every artifact has a producing phase. Every consumption site is listed in
artifactUses. The theorem usesSatisfied proves that no phase consumes an
artifact before the phase that produces it. In particular the M2a workspace
skeleton and loader are produced in M2a, and MoraError boundary split artifacts
are produced only in M4.
-/

namespace MoraMidend

inductive Phase where
  | M0 | M1 | M2a | M2b | M2c | M3 | M4 | M5 | M6a | M6b | M6c | M7
  deriving DecidableEq, Repr

def Phase.rank : Phase → Nat
  | .M0 => 0
  | .M1 => 1
  | .M2a => 2
  | .M2b => 3
  | .M2c => 4
  | .M3 => 5
  | .M4 => 6
  | .M5 => 7
  | .M6a => 8
  | .M6b => 9
  | .M6c => 10
  | .M7 => 11

inductive Artifact where
  | workspaceSkeleton
  | rtCommonCrate
  | rtCrateMinimal
  | rtAbiProgramLoad
  | mirTypes
  | moduleImage
  | codecV9
  | interpV9Base
  | linkedPackage
  | interpV9Link
  | optEngine
  | effectLower
  | moraAsm
  | runtimeSixLayer
  | interpMoved
  | moraErrorBoundary
  | compilerError
  | testFacade
  | staticDag
  | deviceBackendV2
  | gpuCommon
  | lirBackend
  | archEncoder
  | nativeRunner
  | aotBinder
  | nativeAot
  | finalAcceptance
  deriving DecidableEq, Repr

def producedAt : Artifact → Phase
  | .workspaceSkeleton => .M2a
  | .rtCommonCrate => .M2a
  | .rtCrateMinimal => .M2a
  | .rtAbiProgramLoad => .M2a
  | .mirTypes => .M2a
  | .moduleImage => .M2a
  | .codecV9 => .M2a
  | .interpV9Base => .M2a
  | .linkedPackage => .M2c
  | .interpV9Link => .M2c
  | .optEngine => .M3
  | .effectLower => .M3
  | .moraAsm => .M4
  | .runtimeSixLayer => .M4
  | .interpMoved => .M4
  | .moraErrorBoundary => .M4
  | .compilerError => .M4
  | .testFacade => .M4
  | .staticDag => .M5
  | .deviceBackendV2 => .M5
  | .gpuCommon => .M5
  | .lirBackend => .M6a
  | .archEncoder => .M6b
  | .nativeRunner => .M6b
  | .aotBinder => .M6c
  | .nativeAot => .M6c
  | .finalAcceptance => .M7

def artifactUses : List (Phase × Artifact) :=
  [ (.M2a, .workspaceSkeleton), (.M2a, .rtCommonCrate), (.M2a, .rtCrateMinimal),
    (.M2a, .rtAbiProgramLoad), (.M2a, .mirTypes), (.M2a, .moduleImage),
    (.M2a, .codecV9), (.M2a, .interpV9Base),
    (.M2b, .mirTypes), (.M2b, .codecV9), (.M2b, .interpV9Base),
    (.M2c, .mirTypes), (.M2c, .codecV9), (.M2c, .linkedPackage), (.M2c, .interpV9Link),
    (.M3, .mirTypes), (.M3, .codecV9), (.M3, .interpV9Base), (.M3, .optEngine), (.M3, .effectLower),
    (.M4, .workspaceSkeleton), (.M4, .rtCommonCrate), (.M4, .rtCrateMinimal),
    (.M4, .rtAbiProgramLoad), (.M4, .mirTypes), (.M4, .moduleImage), (.M4, .effectLower),
    (.M4, .moraAsm), (.M4, .runtimeSixLayer), (.M4, .interpMoved),
    (.M4, .moraErrorBoundary), (.M4, .compilerError), (.M4, .testFacade),
    (.M5, .moraAsm), (.M5, .runtimeSixLayer), (.M5, .effectLower),
    (.M5, .staticDag), (.M5, .deviceBackendV2), (.M5, .gpuCommon),
    (.M6a, .moraAsm), (.M6a, .mirTypes), (.M6a, .effectLower), (.M6a, .runtimeSixLayer),
    (.M6a, .lirBackend),
    (.M6b, .lirBackend), (.M6b, .moraAsm), (.M6b, .archEncoder), (.M6b, .nativeRunner),
    (.M6c, .nativeRunner), (.M6c, .archEncoder), (.M6c, .runtimeSixLayer), (.M6c, .moraAsm),
    (.M6c, .aotBinder), (.M6c, .nativeAot),
    (.M7, .interpMoved), (.M7, .moraErrorBoundary), (.M7, .compilerError),
    (.M7, .testFacade), (.M7, .nativeRunner), (.M7, .nativeAot), (.M7, .finalAcceptance) ]

def usesOk : Bool :=
  artifactUses.all fun (p, a) => decide (Phase.rank (producedAt a) ≤ Phase.rank p)

theorem usesOk_true : usesOk = true := by decide

theorem usesSatisfied :
    ∀ p a, (p, a) ∈ artifactUses → Phase.rank (producedAt a) ≤ Phase.rank p := by
  have h := usesOk_true
  unfold usesOk at h
  rw [List.all_eq_true] at h
  intro p a hmem
  have hpa := h (p, a) hmem
  exact of_decide_eq_true hpa

theorem m2a_does_not_use_moraErrorBoundary :
    (Phase.M2a, Artifact.moraErrorBoundary) ∉ artifactUses := by
  decide

theorem m2a_does_not_use_compilerError :
    (Phase.M2a, Artifact.compilerError) ∉ artifactUses := by
  decide

theorem m2a_produces_workspace_skeleton :
    producedAt Artifact.workspaceSkeleton = Phase.M2a := rfl

theorem m2a_produces_program_load :
    producedAt Artifact.rtAbiProgramLoad = Phase.M2a := rfl

end MoraMidend
