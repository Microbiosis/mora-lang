import MoraMidend.Plan.Acceptance

/-!
# Plan task to Lean condition mapping

Each plan task id (M0-1 ... M7-4) maps either to an evidence record or to a
conjunction of evidence and machine-checked semantic theorems. The theorem
allTasks_length fixes the task count at 41; check_coverage.py verifies that
these ids are exactly the ones printed in the plan document.
-/

namespace MoraMidend

inductive TaskId where
  | M0_1
  | M0_2
  | M0_3
  | M0_4
  | M0_5
  | M0_6
  | M1_1
  | M1_2
  | M1_3
  | M1_4
  | M2_1
  | M2_2
  | M2_3
  | M2_4
  | M2_5
  | M2_6
  | M2_7
  | M2_8
  | M3_1
  | M3_2
  | M3_3
  | M3_4
  | M4_1
  | M4_2
  | M4_3
  | M4_4
  | M4_5
  | M4_6
  | M5_1
  | M5_2
  | M5_3
  | M5_4
  | M5_5
  | M6_1
  | M6_2
  | M6_3
  | M6_4
  | M7_1
  | M7_2
  | M7_3
  | M7_4
  deriving DecidableEq, Repr

def allTasks : List TaskId := [

  .M0_1,  .M0_2,  .M0_3,  .M0_4,  .M0_5,
  .M0_6,  .M1_1,  .M1_2,  .M1_3,  .M1_4,
  .M2_1,  .M2_2,  .M2_3,  .M2_4,  .M2_5,
  .M2_6,  .M2_7,  .M2_8,  .M3_1,  .M3_2,
  .M3_3,  .M3_4,  .M4_1,  .M4_2,  .M4_3,
  .M4_4,  .M4_5,  .M4_6,  .M5_1,  .M5_2,
  .M5_3,  .M5_4,  .M5_5,  .M6_1,  .M6_2,
  .M6_3,  .M6_4,  .M7_1,  .M7_2,  .M7_3,
  .M7_4,
]

structure GovernanceEvidence where
  ownerApprovalRecorded : Bool
  adrAccepted : Bool
  deriving Repr

def GovernanceEvidence.Valid (e : GovernanceEvidence) : Prop :=
  e.ownerApprovalRecorded = true ∧
  e.adrAccepted = true

structure BaselineEvidence where
  pinnedCommit : Bool
  toolchainRecorded : Bool
  fullTestsRecorded : Bool
  fixedGrepCount : Bool
  thresholdsFixed : Bool
  deriving Repr

def BaselineEvidence.Valid (e : BaselineEvidence) : Prop :=
  e.pinnedCommit = true ∧
  e.toolchainRecorded = true ∧
  e.fullTestsRecorded = true ∧
  e.fixedGrepCount = true ∧
  e.thresholdsFixed = true

structure ContractEvidence where
  cliFinal : Bool
  v9Frozen : Bool
  dataOwnershipFixed : Bool
  moraErrorPlanFixed : Bool
  linkerContractFrozen : Bool
  deriving Repr

def ContractEvidence.Valid (e : ContractEvidence) : Prop :=
  e.cliFinal = true ∧
  e.v9Frozen = true ∧
  e.dataOwnershipFixed = true ∧
  e.moraErrorPlanFixed = true ∧
  e.linkerContractFrozen = true

structure LayerTableEvidence where
  tableFrozen : Bool
  guardPreview : Bool
  twelveLayerGuardGreen : Bool
  deriving Repr

def LayerTableEvidence.Valid (e : LayerTableEvidence) : Prop :=
  e.tableFrozen = true ∧
  e.guardPreview = true ∧
  e.twelveLayerGuardGreen = true

structure ProbeLedgerEvidence where
  probesRegistered : Bool
  migrationLedgerRegistered : Bool
  d292Closed : Bool
  d371Closed : Bool
  deriving Repr

def ProbeLedgerEvidence.Valid (e : ProbeLedgerEvidence) : Prop :=
  e.probesRegistered = true ∧
  e.migrationLedgerRegistered = true ∧
  e.d292Closed = true ∧
  e.d371Closed = true

structure FormalEvidence where
  modelSynced : Bool
  lakeBuildGreen : Bool
  zeroSorry : Bool
  coverageCheckGreen : Bool
  deriving Repr

def FormalEvidence.Valid (e : FormalEvidence) : Prop :=
  e.modelSynced = true ∧
  e.lakeBuildGreen = true ∧
  e.zeroSorry = true ∧
  e.coverageCheckGreen = true

structure TupleEvidence where
  valueTuple : Bool
  makeTupleProj : Bool
  patternTuple : Bool
  hirTuple : Bool
  deriving Repr

def TupleEvidence.Valid (e : TupleEvidence) : Prop :=
  e.valueTuple = true ∧
  e.makeTupleProj = true ∧
  e.patternTuple = true ∧
  e.hirTuple = true

structure LoweringCleanupEvidence where
  nestedPlaceUpdate : Bool
  compiledKernelsConsumed : Bool
  validateSplit : Bool
  stateWithinBudget : Bool
  moduleInstanceTable : Bool
  deriving Repr

def LoweringCleanupEvidence.Valid (e : LoweringCleanupEvidence) : Prop :=
  e.nestedPlaceUpdate = true ∧
  e.compiledKernelsConsumed = true ∧
  e.validateSplit = true ∧
  e.stateWithinBudget = true ∧
  e.moduleInstanceTable = true

structure MirCleanupEvidence where
  defineDynRemoved : Bool
  pipeDesugared : Bool
  loadDynFailClosed : Bool
  checkedIndexNoF64 : Bool
  verifyFmtFixed : Bool
  lockFreeGlobal : Bool
  makeClosureLean : Bool
  evalAssertRetired : Bool
  legacyValuesRetired : Bool
  deriving Repr

def MirCleanupEvidence.Valid (e : MirCleanupEvidence) : Prop :=
  e.defineDynRemoved = true ∧
  e.pipeDesugared = true ∧
  e.loadDynFailClosed = true ∧
  e.checkedIndexNoF64 = true ∧
  e.verifyFmtFixed = true ∧
  e.lockFreeGlobal = true ∧
  e.makeClosureLean = true ∧
  e.evalAssertRetired = true ∧
  e.legacyValuesRetired = true

structure ConcurrencyEvidence where
  noNonTopLevelBlockOn : Bool
  sleepNotPreempted : Bool
  boundedPool : Bool
  p13RegressionClosed : Bool
  epollStateMachine : Bool
  noProcessOnceLock : Bool
  jobsIsolation : Bool
  deriving Repr

def ConcurrencyEvidence.Valid (e : ConcurrencyEvidence) : Prop :=
  e.noNonTopLevelBlockOn = true ∧
  e.sleepNotPreempted = true ∧
  e.boundedPool = true ∧
  e.p13RegressionClosed = true ∧
  e.epollStateMachine = true ∧
  e.noProcessOnceLock = true ∧
  e.jobsIsolation = true

structure SkeletonEvidence where
  workspaceMember : Bool
  rtCommonCreated : Bool
  rtCrateMinimalCreated : Bool
  programLoadDefined : Bool
  loaderUnitTested : Bool
  zeroExternalCrates : Bool
  deriving Repr

def SkeletonEvidence.Valid (e : SkeletonEvidence) : Prop :=
  e.workspaceMember = true ∧
  e.rtCommonCreated = true ∧
  e.rtCrateMinimalCreated = true ∧
  e.programLoadDefined = true ∧
  e.loaderUnitTested = true ∧
  e.zeroExternalCrates = true

structure MirTypesEvidence where
  mirTypeDefined : Bool
  layoutSpecWellFormed : Bool
  moduleMetadataDefined : Bool
  moduleImageDefined : Bool
  callingConvExplicit : Bool
  targetAbiKey : Bool
  debugSpanTable : Bool
  deriving Repr

def MirTypesEvidence.Valid (e : MirTypesEvidence) : Prop :=
  e.mirTypeDefined = true ∧
  e.layoutSpecWellFormed = true ∧
  e.moduleMetadataDefined = true ∧
  e.moduleImageDefined = true ∧
  e.callingConvExplicit = true ∧
  e.targetAbiKey = true ∧
  e.debugSpanTable = true

structure CodecEvidence where
  v9Implemented : Bool
  rejectsV6 : Bool
  rejectsV7 : Bool
  rejectsV8 : Bool
  roundtripDeterministic : Bool
  bytecodeV9Renamed : Bool
  deriving Repr

def CodecEvidence.Valid (e : CodecEvidence) : Prop :=
  e.v9Implemented = true ∧
  e.rejectsV6 = true ∧
  e.rejectsV7 = true ∧
  e.rejectsV8 = true ∧
  e.roundtripDeterministic = true ∧
  e.bytecodeV9Renamed = true

structure VerifierBaseEvidence where
  verifierLayout : Bool
  verifierMetadata : Bool
  verifierDebugSpan : Bool
  negativeRejected : Bool
  interpBaseAdapted : Bool
  interpTestsGreen : Bool
  deriving Repr

def VerifierBaseEvidence.Valid (e : VerifierBaseEvidence) : Prop :=
  e.verifierLayout = true ∧
  e.verifierMetadata = true ∧
  e.verifierDebugSpan = true ∧
  e.negativeRejected = true ∧
  e.interpBaseAdapted = true ∧
  e.interpTestsGreen = true

structure SpecializationEvidence where
  numericCastPlan : Bool
  binarySpec : Bool
  callStatic : Bool
  callBuiltinMethod : Bool
  callDynTrait : Bool
  fieldSlots : Bool
  evalEinsum : Bool
  truthinessElim : Bool
  dynOnlyAnyDict : Bool
  dynTraitShims : Bool
  listDesugar : Bool
  structDefaultDesugar : Bool
  notDesugar : Bool
  nogradGuards : Bool
  deferLandingPad : Bool
  deriving Repr

def SpecializationEvidence.Valid (e : SpecializationEvidence) : Prop :=
  e.numericCastPlan = true ∧
  e.binarySpec = true ∧
  e.callStatic = true ∧
  e.callBuiltinMethod = true ∧
  e.callDynTrait = true ∧
  e.fieldSlots = true ∧
  e.evalEinsum = true ∧
  e.truthinessElim = true ∧
  e.dynOnlyAnyDict = true ∧
  e.dynTraitShims = true ∧
  e.listDesugar = true ∧
  e.structDefaultDesugar = true ∧
  e.notDesugar = true ∧
  e.nogradGuards = true ∧
  e.deferLandingPad = true

structure CleanupEvidence where
  registerRemoved : Bool
  stringParserRemoved : Bool
  shadowTablesRemoved : Bool
  loadDynRemoved : Bool
  exportDynRemoved : Bool
  dynGlobalRemoved : Bool
  pipeRemoved : Bool
  enumVariantIds : Bool
  traitObjectVTableId : Bool
  continuationEffectId : Bool
  interpSpecializedAdapted : Bool
  interpParityGreen : Bool
  deriving Repr

def CleanupEvidence.Valid (e : CleanupEvidence) : Prop :=
  e.registerRemoved = true ∧
  e.stringParserRemoved = true ∧
  e.shadowTablesRemoved = true ∧
  e.loadDynRemoved = true ∧
  e.exportDynRemoved = true ∧
  e.dynGlobalRemoved = true ∧
  e.pipeRemoved = true ∧
  e.enumVariantIds = true ∧
  e.traitObjectVTableId = true ∧
  e.continuationEffectId = true ∧
  e.interpSpecializedAdapted = true ∧
  e.interpParityGreen = true

structure LinkEvidence where
  moduleIrLinkedPackage : Bool
  moduleOnceInit : Bool
  exportSlotIndex : Bool
  importPathRemoved : Bool
  moduleEntryStatic : Bool
  deriving Repr

def LinkEvidence.Valid (e : LinkEvidence) : Prop :=
  e.moduleIrLinkedPackage = true ∧
  e.moduleOnceInit = true ∧
  e.exportSlotIndex = true ∧
  e.importPathRemoved = true ∧
  e.moduleEntryStatic = true

structure LinkInterpEvidence where
  interpLinkAdapted : Bool
  linkNegativePass : Bool
  guardUpdated : Bool
  migrationLedgerUpdated : Bool
  deriving Repr

def LinkInterpEvidence.Valid (e : LinkInterpEvidence) : Prop :=
  e.interpLinkAdapted = true ∧
  e.linkNegativePass = true ∧
  e.guardUpdated = true ∧
  e.migrationLedgerUpdated = true

structure OptCoreEvidence where
  optModulesSplit : Bool
  purityPrecise : Bool
  constProp : Bool
  mem2Reg : Bool
  gvnLicmNoTrap : Bool
  cfgDce : Bool
  deriving Repr

def OptCoreEvidence.Valid (e : OptCoreEvidence) : Prop :=
  e.optModulesSplit = true ∧
  e.purityPrecise = true ∧
  e.constProp = true ∧
  e.mem2Reg = true ∧
  e.gvnLicmNoTrap = true ∧
  e.cfgDce = true

structure MonomorphEvidence where
  unionKey : Bool
  recursionLimitFailClosed : Bool
  constGenericEliminated : Bool
  thinLtoInline : Bool
  perceusBorrowSummary : Bool
  noMethodSuffixHeuristic : Bool
  deriving Repr

def MonomorphEvidence.Valid (e : MonomorphEvidence) : Prop :=
  e.unionKey = true ∧
  e.recursionLimitFailClosed = true ∧
  e.constGenericEliminated = true ∧
  e.thinLtoInline = true ∧
  e.perceusBorrowSummary = true ∧
  e.noMethodSuffixHeuristic = true

structure EffectLowerEvidence where
  nativeStackOnlyProven : Bool
  stateMachineCoversRisky : Bool
  thunkAdapter : Bool
  fuelCancelPoints : Bool
  noNativeStackCopy : Bool
  verifierCallingConv : Bool
  deriving Repr

def EffectLowerEvidence.Valid (e : EffectLowerEvidence) : Prop :=
  e.nativeStackOnlyProven = true ∧
  e.stateMachineCoversRisky = true ∧
  e.thunkAdapter = true ∧
  e.fuelCancelPoints = true ∧
  e.noNativeStackCopy = true ∧
  e.verifierCallingConv = true

structure OptRuntimeEvidence where
  defaultBasicRunTest : Bool
  defaultAggressiveBuild : Bool
  optFlagOverride : Bool
  interpCallingConvAdapted : Bool
  optDifferentialParity : Bool
  deriving Repr

def OptRuntimeEvidence.Valid (e : OptRuntimeEvidence) : Prop :=
  e.defaultBasicRunTest = true ∧
  e.defaultAggressiveBuild = true ∧
  e.optFlagOverride = true ∧
  e.interpCallingConvAdapted = true ∧
  e.optDifferentialParity = true

structure WorkspaceSplitEvidence where
  moraAsmCreated : Bool
  runtimeSixLayersSplit : Bool
  runtimeFilesMoved : Bool
  interpMoved : Bool
  cargoLockZeroExternal : Bool
  deriving Repr

def WorkspaceSplitEvidence.Valid (e : WorkspaceSplitEvidence) : Prop :=
  e.moraAsmCreated = true ∧
  e.runtimeSixLayersSplit = true ∧
  e.runtimeFilesMoved = true ∧
  e.interpMoved = true ∧
  e.cargoLockZeroExternal = true

structure ErrorSplitEvidence where
  moraErrorBoundarySplit : Bool
  compilerErrorRoot : Bool
  errorNoCompilerDeps : Bool
  errorWhitelistSwitched : Bool
  callSitesMigrated : Bool
  deriving Repr

def ErrorSplitEvidence.Valid (e : ErrorSplitEvidence) : Prop :=
  e.moraErrorBoundarySplit = true ∧
  e.compilerErrorRoot = true ∧
  e.errorNoCompilerDeps = true ∧
  e.errorWhitelistSwitched = true ∧
  e.callSitesMigrated = true

structure ExecSeparationEvidence where
  regSlotAtRtData : Bool
  upvalueCellAtRtExec : Bool
  coreRuntimeAtRtExec : Bool
  moduleInstanceTableAtRtExec : Bool
  rtAbiSymbols : Bool
  rtAbiZeroMir : Bool
  deriving Repr

def ExecSeparationEvidence.Valid (e : ExecSeparationEvidence) : Prop :=
  e.regSlotAtRtData = true ∧
  e.upvalueCellAtRtExec = true ∧
  e.coreRuntimeAtRtExec = true ∧
  e.moduleInstanceTableAtRtExec = true ∧
  e.rtAbiSymbols = true ∧
  e.rtAbiZeroMir = true

structure RuntimeDagEvidence where
  valueResourceClosed : Bool
  tensorThreeCuts : Bool
  bigFilesSplit : Bool
  fileBudget : Bool
  runtimeBaselineRetired : Bool
  runtimeDagAcyclic : Bool
  deriving Repr

def RuntimeDagEvidence.Valid (e : RuntimeDagEvidence) : Prop :=
  e.valueResourceClosed = true ∧
  e.tensorThreeCuts = true ∧
  e.bigFilesSplit = true ∧
  e.fileBudget = true ∧
  e.runtimeBaselineRetired = true ∧
  e.runtimeDagAcyclic = true

structure PackageEvidence where
  staticlibBuilt : Bool
  stubPerTarget : Bool
  abiVersionChecked : Bool
  symbolsClean : Bool
  deriving Repr

def PackageEvidence.Valid (e : PackageEvidence) : Prop :=
  e.staticlibBuilt = true ∧
  e.stubPerTarget = true ∧
  e.abiVersionChecked = true ∧
  e.symbolsClean = true

structure TestFacadeEvidence where
  runProgramFacade : Bool
  testsMigratedBatch : Bool
  guardThirteenLayer : Bool
  guardRuntimeSix : Bool
  moduleImageLoader : Bool
  appBackendFacade : Bool
  appNoMirReference : Bool
  deriving Repr

def TestFacadeEvidence.Valid (e : TestFacadeEvidence) : Prop :=
  e.runProgramFacade = true ∧
  e.testsMigratedBatch = true ∧
  e.guardThirteenLayer = true ∧
  e.guardRuntimeSix = true ∧
  e.moduleImageLoader = true ∧
  e.appBackendFacade = true ∧
  e.appNoMirReference = true

structure StaticDagEvidence where
  blueprintGenerated : Bool
  fusionAutomatic : Bool
  symbolicAd : Bool
  execStaticDag : Bool
  traceDagKept : Bool
  deriving Repr

def StaticDagEvidence.Valid (e : StaticDagEvidence) : Prop :=
  e.blueprintGenerated = true ∧
  e.fusionAutomatic = true ∧
  e.symbolicAd = true ∧
  e.execStaticDag = true ∧
  e.traceDagKept = true

structure UnifiedOpEvidence where
  singleOpRegistry : Bool
  singleAdRuleTable : Bool
  linalgCanonical : Bool
  statsCanonical : Bool
  deriving Repr

def UnifiedOpEvidence.Valid (e : UnifiedOpEvidence) : Prop :=
  e.singleOpRegistry = true ∧
  e.singleAdRuleTable = true ∧
  e.linalgCanonical = true ∧
  e.statsCanonical = true

structure DeviceBackendEvidence where
  typedHostSlice : Bool
  f32AccumRne : Bool
  noF64Relay : Bool
  lowPrecisionSupported : Bool
  deriving Repr

def DeviceBackendEvidence.Valid (e : DeviceBackendEvidence) : Prop :=
  e.typedHostSlice = true ∧
  e.f32AccumRne = true ∧
  e.noF64Relay = true ∧
  e.lowPrecisionSupported = true

structure GpuCommonEvidence where
  vramArenaShared : Bool
  shaderCacheShared : Bool
  kernelCacheShared : Bool
  gpuFilesSplit : Bool
  tensorJitRetained : Bool
  computeDagIrMoved : Bool
  deriving Repr

def GpuCommonEvidence.Valid (e : GpuCommonEvidence) : Prop :=
  e.vramArenaShared = true ∧
  e.shaderCacheShared = true ∧
  e.kernelCacheShared = true ∧
  e.gpuFilesSplit = true ∧
  e.tensorJitRetained = true ∧
  e.computeDagIrMoved = true

structure ZeroToleranceEvidence where
  strictDeviceDefault : Bool
  kernelBoundsGlobalBuf : Bool
  fourEndParity : Bool
  cudaDynamicSm : Bool
  launchNoTrunc : Bool
  jitStructuralKey : Bool
  dagRealTiming : Bool
  finWhereGuard : Bool
  numericCastCentral : Bool
  cancelCheckpoints : Bool
  nnLayersStatic : Bool
  interpStaticDagAdapted : Bool
  deriving Repr

def ZeroToleranceEvidence.Valid (e : ZeroToleranceEvidence) : Prop :=
  e.strictDeviceDefault = true ∧
  e.kernelBoundsGlobalBuf = true ∧
  e.fourEndParity = true ∧
  e.cudaDynamicSm = true ∧
  e.launchNoTrunc = true ∧
  e.jitStructuralKey = true ∧
  e.dagRealTiming = true ∧
  e.finWhereGuard = true ∧
  e.numericCastCentral = true ∧
  e.cancelCheckpoints = true ∧
  e.nnLayersStatic = true ∧
  e.interpStaticDagAdapted = true

structure LirEvidence where
  unboxedRegisters : Bool
  lirVerifier : Bool
  abiGoldenTests : Bool
  dualRegErrorReturn : Bool
  stackMapDebugInfo : Bool
  deriving Repr

def LirEvidence.Valid (e : LirEvidence) : Prop :=
  e.unboxedRegisters = true ∧
  e.lirVerifier = true ∧
  e.abiGoldenTests = true ∧
  e.dualRegErrorReturn = true ∧
  e.stackMapDebugInfo = true

structure WxBackendEvidence where
  encodersX8664Aarch64 : Bool
  wxOnlyPages : Bool
  wxRunnerExecutable : Bool
  differentialMode : Bool
  tier1WindowsPass : Bool
  tier2LinuxRecorded : Bool
  tier3ArmRecorded : Bool
  deriving Repr

def WxBackendEvidence.Valid (e : WxBackendEvidence) : Prop :=
  e.encodersX8664Aarch64 = true ∧
  e.wxOnlyPages = true ∧
  e.wxRunnerExecutable = true ∧
  e.differentialMode = true ∧
  e.tier1WindowsPass = true ∧
  e.tier2LinuxRecorded = true ∧
  e.tier3ArmRecorded = true

structure LinkerEvidence where
  peCoffBinder : Bool
  elf64Binder : Bool
  machoBinder : Bool
  stubMatched : Bool
  tier1WindowsNativeBinary : Bool
  tier2BlockedOrPassed : Bool
  tier3BlockedOrPassed : Bool
  noExternalCToolchain : Bool
  deriving Repr

def LinkerEvidence.Valid (e : LinkerEvidence) : Prop :=
  e.peCoffBinder = true ∧
  e.elf64Binder = true ∧
  e.machoBinder = true ∧
  e.stubMatched = true ∧
  e.tier1WindowsNativeBinary = true ∧
  e.tier2BlockedOrPassed = true ∧
  e.tier3BlockedOrPassed = true ∧
  e.noExternalCToolchain = true

structure ParityEvidence where
  threeWayStdout : Bool
  threeWayExit : Bool
  threeWayErrorClass : Bool
  threeWayStackTrace : Bool
  perfThresholdsMet : Bool
  sizeMemoryLimitsMet : Bool
  dynamicJitParity : Bool
  deriving Repr

def ParityEvidence.Valid (e : ParityEvidence) : Prop :=
  e.threeWayStdout = true ∧
  e.threeWayExit = true ∧
  e.threeWayErrorClass = true ∧
  e.threeWayStackTrace = true ∧
  e.perfThresholdsMet = true ∧
  e.sizeMemoryLimitsMet = true ∧
  e.dynamicJitParity = true

structure RetireEvidence where
  vmDeleted : Bool
  oldBundleDeleted : Bool
  singleExecutorGuard : Bool
  legacySymbolsZero : Bool
  cratesUnchanged : Bool
  deriving Repr

def RetireEvidence.Valid (e : RetireEvidence) : Prop :=
  e.vmDeleted = true ∧
  e.oldBundleDeleted = true ∧
  e.singleExecutorGuard = true ∧
  e.legacySymbolsZero = true ∧
  e.cratesUnchanged = true

structure StdlibEvidence where
  syncAnyTightened : Bool
  ioAnyTightened : Bool
  osAnyTightened : Bool
  nnLayersStatic : Bool
  servingMoved : Bool
  manifestUpdated : Bool
  deriving Repr

def StdlibEvidence.Valid (e : StdlibEvidence) : Prop :=
  e.syncAnyTightened = true ∧
  e.ioAnyTightened = true ∧
  e.osAnyTightened = true ∧
  e.nnLayersStatic = true ∧
  e.servingMoved = true ∧
  e.manifestUpdated = true

structure FinalDocsEvidence where
  adrAccepted : Bool
  agentsSynced : Bool
  readmeSynced : Bool
  contractSynced : Bool
  architectureSynced : Bool
  specSynced : Bool
  changelogSynced : Bool
  guardsSynced : Bool
  classificationSynced : Bool
  legacyGuards : Bool
  deriving Repr

def FinalDocsEvidence.Valid (e : FinalDocsEvidence) : Prop :=
  e.adrAccepted = true ∧
  e.agentsSynced = true ∧
  e.readmeSynced = true ∧
  e.contractSynced = true ∧
  e.architectureSynced = true ∧
  e.specSynced = true ∧
  e.changelogSynced = true ∧
  e.guardsSynced = true ∧
  e.classificationSynced = true ∧
  e.legacyGuards = true

def taskCondition : TaskId → Prop
  | .M0_1 => ∃ e : GovernanceEvidence, e.Valid
  | .M0_2 => ∃ e : BaselineEvidence, e.Valid
  | .M0_3 => ∃ e : ContractEvidence, e.Valid
  | .M0_4 => ∃ e : LayerTableEvidence, e.Valid
  | .M0_5 => ∃ e : ProbeLedgerEvidence, e.Valid
  | .M0_6 => ∃ e : FormalEvidence, e.Valid
  | .M1_1 => ∃ e : TupleEvidence, e.Valid
  | .M1_2 => ∃ e : LoweringCleanupEvidence, e.Valid
  | .M1_3 => ∃ e : MirCleanupEvidence, e.Valid
  | .M1_4 => ∃ e : ConcurrencyEvidence, e.Valid
  | .M2_1 => (∃ e : SkeletonEvidence, e.Valid) ∧
      producedAt Artifact.workspaceSkeleton = Phase.M2a ∧
      producedAt Artifact.rtAbiProgramLoad = Phase.M2a ∧ usesOk = true
  | .M2_2 => ∃ e : MirTypesEvidence, e.Valid
  | .M2_3 => ∃ e : CodecEvidence, e.Valid
  | .M2_4 => ∃ e : VerifierBaseEvidence, e.Valid
  | .M2_5 => ∃ e : SpecializationEvidence, e.Valid
  | .M2_6 => ∃ e : CleanupEvidence, e.Valid
  | .M2_7 => ∃ e : LinkEvidence, e.Valid
  | .M2_8 => ∃ e : LinkInterpEvidence, e.Valid
  | .M3_1 => ∃ e : OptCoreEvidence, e.Valid
  | .M3_2 => ∃ e : MonomorphEvidence, e.Valid
  | .M3_3 => (∃ e : EffectLowerEvidence, e.Valid) ∧
      (∀ s : FnSummary, classify s = CallingConv.nativeStack → ¬ s.requiresStateMachine)
  | .M3_4 => ∃ e : OptRuntimeEvidence, e.Valid
  | .M4_1 => ∃ e : WorkspaceSplitEvidence, e.Valid
  | .M4_2 => ∃ e : ErrorSplitEvidence, e.Valid
  | .M4_3 => ∃ e : ExecSeparationEvidence, e.Valid
  | .M4_4 => (∃ e : RuntimeDagEvidence, e.Valid) ∧
      (∀ a : RtSublayer, ¬ RtReach a a)
  | .M4_5 => ∃ e : PackageEvidence, e.Valid
  | .M4_6 => ∃ e : TestFacadeEvidence, e.Valid
  | .M5_1 => ∃ e : StaticDagEvidence, e.Valid
  | .M5_2 => ∃ e : UnifiedOpEvidence, e.Valid
  | .M5_3 => ∃ e : DeviceBackendEvidence, e.Valid
  | .M5_4 => ∃ e : GpuCommonEvidence, e.Valid
  | .M5_5 => ∃ e : ZeroToleranceEvidence, e.Valid
  | .M6_1 => ∃ e : LirEvidence, e.Valid
  | .M6_2 => (∃ e : WxBackendEvidence, e.Valid) ∧
      (∀ s : WxStage, (stagePerm s).NoWX)
  | .M6_3 => ∃ e : LinkerEvidence, e.Valid
  | .M6_4 => ∃ e : ParityEvidence, e.Valid
  | .M7_1 => ∃ e : RetireEvidence, e.Valid
  | .M7_2 => ∃ e : StdlibEvidence, e.Valid
  | .M7_3 => ∃ e : FinalDocsEvidence, e.Valid
  | .M7_4 => ∃ e : AcceptanceEvidence, e.Valid

def PlanComplete : Prop :=
  ∀ task ∈ allTasks, taskCondition task

theorem allTasks_length : allTasks.length = 41 := rfl

theorem allTasks_nodup : allTasks.Nodup := by decide

theorem planComplete_implies_acceptance (h : PlanComplete) :
    ∃ e : AcceptanceEvidence, e.Valid :=
  h TaskId.M7_4 (by decide)

theorem planComplete_implies_invariants (h : PlanComplete) :
    ∃ e : AcceptanceEvidence, e.Valid ∧ e.invariants.Valid := by
  rcases planComplete_implies_acceptance h with ⟨e, he⟩
  exact ⟨e, he, acceptance_implies_invariants e he⟩

theorem planComplete_implies_semantic_corollaries (_h : PlanComplete) :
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
      HasType prog ctx e T → v.HasType T) :=
  semantic_corollaries

theorem planComplete_implies_m2a_availability (h : PlanComplete) :
    producedAt Artifact.workspaceSkeleton = Phase.M2a ∧
    producedAt Artifact.rtAbiProgramLoad = Phase.M2a ∧ usesOk = true := by
  have hM21 : taskCondition TaskId.M2_1 := h TaskId.M2_1 (by decide)
  exact ⟨hM21.2.1, hM21.2.2.1, hM21.2.2.2⟩

end MoraMidend
