import MoraMidend.Plan.Layers
import MoraMidend.Plan.Phases
import MoraMidend.Semantics.Types
import MoraMidend.Semantics.Effects
import MoraMidend.Semantics.Ir
import MoraMidend.Semantics.Loader
import MoraMidend.Semantics.Wx
import MoraMidend.Semantics.Perceus
import MoraMidend.Semantics.Abi
import MoraMidend.Semantics.Core

/-!
# Acceptance evidence (B1-B18), invariants and final-state model

Empirical gates are represented as evidence records with explicit validity
predicates. This keeps the Lean model from claiming that test runs, builds or
measurements have been executed; those are external evidence obligations.
-/

namespace MoraMidend

structure B1Evidence where
  baselineClean : Bool
  probesMatched : Bool
  ledgerBalanced : Bool
  deriving Repr

def B1Evidence.Valid (e : B1Evidence) : Prop :=
  e.baselineClean = true ∧ e.probesMatched = true ∧ e.ledgerBalanced = true

structure B2Evidence where
  mirTypeLayout : Bool
  metadataComplete : Bool
  tamperRejected : Bool
  abiLayoutMatches : Bool
  deriving Repr

def B2Evidence.Valid (e : B2Evidence) : Prop :=
  e.mirTypeLayout = true ∧ e.metadataComplete = true ∧
  e.tamperRejected = true ∧ e.abiLayoutMatches = true

structure B3Evidence where
  allConclusionTablesConsumed : Bool
  missingConclusionFailsClosed : Bool
  compiledKernelsNoRelower : Bool
  einsumStructured : Bool
  deriving Repr

def B3Evidence.Valid (e : B3Evidence) : Prop :=
  e.allConclusionTablesConsumed = true ∧ e.missingConclusionFailsClosed = true ∧
  e.compiledKernelsNoRelower = true ∧ e.einsumStructured = true

structure B4Evidence where
  noLegacyInstr : Bool
  methodCallDynZero : Bool
  enumTraitUseIds : Bool
  metadataReadOnlyOnce : Bool
  deriving Repr

def B4Evidence.Valid (e : B4Evidence) : Prop :=
  e.noLegacyInstr = true ∧ e.methodCallDynZero = true ∧
  e.enumTraitUseIds = true ∧ e.metadataReadOnlyOnce = true

structure B5Evidence where
  tupleRuntimeReturn : Bool
  nestedPlaceAssign : Bool
  moduleOnceInit : Bool
  deriving Repr

def B5Evidence.Valid (e : B5Evidence) : Prop :=
  e.tupleRuntimeReturn = true ∧ e.nestedPlaceAssign = true ∧
  e.moduleOnceInit = true

structure B6Evidence where
  optLevelsParity : Bool
  defaultLevelsCorrect : Bool
  monomorphClosed : Bool
  vtableShim : Bool
  deriving Repr

def B6Evidence.Valid (e : B6Evidence) : Prop :=
  e.optLevelsParity = true ∧ e.defaultLevelsCorrect = true ∧
  e.monomorphClosed = true ∧ e.vtableShim = true

structure B7Evidence where
  nativeStackProvenSafe : Bool
  stateMachineCoversEffects : Bool
  fuelCancelPoints : Bool
  combinatorFrameZero : Bool
  deferLandingPad : Bool
  perceusGuard : Bool
  deriving Repr

def B7Evidence.Valid (e : B7Evidence) : Prop :=
  e.nativeStackProvenSafe = true ∧ e.stateMachineCoversEffects = true ∧
  e.fuelCancelPoints = true ∧ e.combinatorFrameZero = true ∧
  e.deferLandingPad = true ∧ e.perceusGuard = true

structure B8Evidence where
  v9Deterministic : Bool
  roundtrip : Bool
  rejectsOld : Bool
  cliBreakingDocumented : Bool
  deriving Repr

def B8Evidence.Valid (e : B8Evidence) : Prop :=
  e.v9Deterministic = true ∧ e.roundtrip = true ∧
  e.rejectsOld = true ∧ e.cliBreakingDocumented = true

structure B9Evidence where
  noBlockOn : Bool
  p13Regression : Bool
  epollStateMachine : Bool
  noGlobalOnceLock : Bool
  boundedPool : Bool
  jobsIsolation : Bool
  deriving Repr

def B9Evidence.Valid (e : B9Evidence) : Prop :=
  e.noBlockOn = true ∧ e.p13Regression = true ∧ e.epollStateMachine = true ∧
  e.noGlobalOnceLock = true ∧ e.boundedPool = true ∧ e.jobsIsolation = true

structure B10Evidence where
  workspaceZeroExternal : Bool
  layerDagAcyclic : Bool
  runtimeSublayerDagAcyclic : Bool
  lineBudget : Bool
  runtimeBaselineRetired : Bool
  runtimeNoMir : Bool
  deriving Repr

def B10Evidence.Valid (e : B10Evidence) : Prop :=
  e.workspaceZeroExternal = true ∧ e.layerDagAcyclic = true ∧
  e.runtimeSublayerDagAcyclic = true ∧ e.lineBudget = true ∧
  e.runtimeBaselineRetired = true ∧ e.runtimeNoMir = true

structure B11Evidence where
  staticTensorDag : Bool
  unifiedOpAd : Bool
  nativeLowPrecision : Bool
  realDagTiming : Bool
  dynamicJitPreserved : Bool
  deriving Repr

def B11Evidence.Valid (e : B11Evidence) : Prop :=
  e.staticTensorDag = true ∧ e.unifiedOpAd = true ∧
  e.nativeLowPrecision = true ∧ e.realDagTiming = true ∧
  e.dynamicJitPreserved = true

structure B12Evidence where
  strictDeviceDefaults : Bool
  gpuBoundsParity : Bool
  cudaDynamicSm : Bool
  launchScalarNoTrunc : Bool
  numericCastCentral : Bool
  longOpCancel : Bool
  deriving Repr

def B12Evidence.Valid (e : B12Evidence) : Prop :=
  e.strictDeviceDefaults = true ∧ e.gpuBoundsParity = true ∧
  e.cudaDynamicSm = true ∧ e.launchScalarNoTrunc = true ∧
  e.numericCastCentral = true ∧ e.longOpCancel = true

structure B13Evidence where
  lirUnboxed : Bool
  wxOnly : Bool
  abiGolden : Bool
  errorReturnRegs : Bool
  noFfiPanicUnwind : Bool
  deriving Repr

def B13Evidence.Valid (e : B13Evidence) : Prop :=
  e.lirUnboxed = true ∧ e.wxOnly = true ∧ e.abiGolden = true ∧
  e.errorReturnRegs = true ∧ e.noFfiPanicUnwind = true

structure B14Evidence where
  tier1NativeBinary : Bool
  noExternalCToolchain : Bool
  noCompilerVmSymbols : Bool
  higherTiersRecorded : Bool
  abiVersionChecked : Bool
  deriving Repr

def B14Evidence.Valid (e : B14Evidence) : Prop :=
  e.tier1NativeBinary = true ∧ e.noExternalCToolchain = true ∧
  e.noCompilerVmSymbols = true ∧ e.higherTiersRecorded = true ∧
  e.abiVersionChecked = true

structure B15Evidence where
  interpDeleted : Bool
  singleExecutorGuard : Bool
  legacyStackZero : Bool
  docsNormativeSynced : Bool
  deriving Repr

def B15Evidence.Valid (e : B15Evidence) : Prop :=
  e.interpDeleted = true ∧ e.singleExecutorGuard = true ∧
  e.legacyStackZero = true ∧ e.docsNormativeSynced = true

structure B16Evidence where
  nativeStackTraceExact : Bool
  d292Closed : Bool
  p13Closed : Bool
  verifyErrorNotParse : Bool
  deferErrorPath : Bool
  deriving Repr

def B16Evidence.Valid (e : B16Evidence) : Prop :=
  e.nativeStackTraceExact = true ∧ e.d292Closed = true ∧ e.p13Closed = true ∧
  e.verifyErrorNotParse = true ∧ e.deferErrorPath = true

structure B17Evidence where
  allGatesPass : Bool
  zeroExternalCrates : Bool
  coreZeroProtocol : Bool
  docsAndLedgersSynced : Bool
  pseudoBootstrapFrozen : Bool
  deriving Repr

def B17Evidence.Valid (e : B17Evidence) : Prop :=
  e.allGatesPass = true ∧ e.zeroExternalCrates = true ∧
  e.coreZeroProtocol = true ∧ e.docsAndLedgersSynced = true ∧
  e.pseudoBootstrapFrozen = true

structure B18Evidence where
  examplesPass : Bool
  perfThresholdsMet : Bool
  sizeMemoryLimitsMet : Bool
  deriving Repr

def B18Evidence.Valid (e : B18Evidence) : Prop :=
  e.examplesPass = true ∧ e.perfThresholdsMet = true ∧
  e.sizeMemoryLimitsMet = true

inductive InvariantId where
  | singleExecutionPipeline
  | staticSoundnessFailClosed
  | typedIdentityChain
  | noRuntimeRegistration
  | singleSourceOfTruth
  | purityAndOptEquivalence
  | independentVerifier
  | morabcV9
  | effectStateMachineAbi
  | runtimeSixLayerDag
  | productionZeroTolerance
  | nativeBackendWx
  | aiNativeSingleExecution
  | errorDiagnostics
  | testDocsGuards
  | zeroDepsFreeze
  deriving DecidableEq, Repr

def allInvariants : List InvariantId :=
  [ .singleExecutionPipeline, .staticSoundnessFailClosed, .typedIdentityChain,
    .noRuntimeRegistration, .singleSourceOfTruth, .purityAndOptEquivalence,
    .independentVerifier, .morabcV9, .effectStateMachineAbi,
    .runtimeSixLayerDag, .productionZeroTolerance, .nativeBackendWx,
    .aiNativeSingleExecution, .errorDiagnostics, .testDocsGuards, .zeroDepsFreeze ]

theorem allInvariants_length : allInvariants.length = 16 := rfl

structure InvariantsEvidence where
  singleExecutionPipeline : Bool
  staticSoundnessFailClosed : Bool
  typedIdentityChain : Bool
  noRuntimeRegistration : Bool
  singleSourceOfTruth : Bool
  purityAndOptEquivalence : Bool
  independentVerifier : Bool
  morabcV9 : Bool
  effectStateMachineAbi : Bool
  runtimeSixLayerDag : Bool
  productionZeroTolerance : Bool
  nativeBackendWx : Bool
  aiNativeSingleExecution : Bool
  errorDiagnostics : Bool
  testDocsGuards : Bool
  zeroDepsFreeze : Bool
  deriving Repr

def InvariantsEvidence.Valid (e : InvariantsEvidence) : Prop :=
  e.singleExecutionPipeline = true ∧ e.staticSoundnessFailClosed = true ∧
  e.typedIdentityChain = true ∧ e.noRuntimeRegistration = true ∧
  e.singleSourceOfTruth = true ∧ e.purityAndOptEquivalence = true ∧
  e.independentVerifier = true ∧ e.morabcV9 = true ∧
  e.effectStateMachineAbi = true ∧ e.runtimeSixLayerDag = true ∧
  e.productionZeroTolerance = true ∧ e.nativeBackendWx = true ∧
  e.aiNativeSingleExecution = true ∧ e.errorDiagnostics = true ∧
  e.testDocsGuards = true ∧ e.zeroDepsFreeze = true

structure AcceptanceEvidence where
  b1 : B1Evidence
  b2 : B2Evidence
  b3 : B3Evidence
  b4 : B4Evidence
  b5 : B5Evidence
  b6 : B6Evidence
  b7 : B7Evidence
  b8 : B8Evidence
  b9 : B9Evidence
  b10 : B10Evidence
  b11 : B11Evidence
  b12 : B12Evidence
  b13 : B13Evidence
  b14 : B14Evidence
  b15 : B15Evidence
  b16 : B16Evidence
  b17 : B17Evidence
  b18 : B18Evidence
  invariants : InvariantsEvidence
  deriving Repr

def AcceptanceEvidence.AllBValid (e : AcceptanceEvidence) : Prop :=
  e.b1.Valid ∧ e.b2.Valid ∧ e.b3.Valid ∧ e.b4.Valid ∧ e.b5.Valid ∧ e.b6.Valid ∧
  e.b7.Valid ∧ e.b8.Valid ∧ e.b9.Valid ∧ e.b10.Valid ∧ e.b11.Valid ∧ e.b12.Valid ∧
  e.b13.Valid ∧ e.b14.Valid ∧ e.b15.Valid ∧ e.b16.Valid ∧ e.b17.Valid ∧ e.b18.Valid

def AcceptanceEvidence.Valid (e : AcceptanceEvidence) : Prop :=
  e.AllBValid ∧ e.invariants.Valid

theorem acceptance_implies_invariants (e : AcceptanceEvidence) (h : e.Valid) :
    e.invariants.Valid :=
  h.2

/-! ## Final-state single executor model -/

inductive Executor where
  | nativeBackend | interpreterVm
  deriving DecidableEq, Repr

structure ExecutionConfig where
  productionExecutor : Executor
  secondExecutorAvailable : Bool
  deriving DecidableEq, Repr

def ExecutionConfig.FinalSingle (c : ExecutionConfig) : Prop :=
  c.productionExecutor = Executor.nativeBackend ∧ c.secondExecutorAvailable = false

def finalExecutionConfig : ExecutionConfig :=
  { productionExecutor := Executor.nativeBackend, secondExecutorAvailable := false }

theorem finalExecutionConfig_single : finalExecutionConfig.FinalSingle := by
  unfold finalExecutionConfig ExecutionConfig.FinalSingle
  decide

/-! ## Semantic corollaries (machine-checked summary)

These are the structural/semantic theorems the plan relies on: layered DAGs,
conservative effect classification, one-time read-only module-image loading,
W^X page lifecycle, Perceus reuse guard, dual-register error ABI, and core
type soundness.
-/

theorem semantic_corollaries :
    (∀ a : Layer, ¬ LayerReach a a) ∧
    (∀ a : RtSublayer, ¬ RtReach a a) ∧
    (∀ s : FnSummary, classify s = CallingConv.nativeStack → ¬ s.requiresStateMachine) ∧
    (∀ (st : RuntimeState) (img : RawImage) (out : RuntimeState),
      load st img = .ok out → st.metadata = none ∧ out.metadata.isSome = true) ∧
    (∀ s : WxStage, (stagePerm s).NoWX) ∧
    (∀ (old : CellState) (barriers : Nat) (staticOk : Bool),
      old.Reusable barriers staticOk → staticOk = false → barriers = 0) ∧
    (∀ (payload : Nat), (encodeErrc (CallOutcome.success payload)).1 = 0) ∧
    (∀ (prog : Program) (env : Env) (e : Expr) (v : Val)
       (ctx : List (String × Ty)) (T : Ty),
      Eval prog env e v → prog.WellTyped → EnvTyped env ctx →
      HasType prog ctx e T → v.HasType T) := by
  refine ⟨layerDag_acyclic, runtimeSublayerDag_acyclic, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro s h; exact nativeStack_no_risky s h
  · intro st img out h; exact load_once st img out h
  · intro s; exact wx_stage_never_wx s
  · intro old barriers staticOk h hs; exact reuse_requires_barrier_guard old barriers staticOk h hs
  · intro payload; exact success_tag_zero payload
  · intro prog env e v ctx T hev hprog henv hty
    exact eval_sound hev hprog ctx T henv hty

end MoraMidend
