# Plan → Lean Coverage Matrix

Source plan: `docs/midend-backend-rewrite-migration-plan.md` (v3.0)
Source ADR: `docs/decisions/midend-backend-rewrite.md` (Accepted 2026-12-16)
Lean entry: `MoraMidend.lean`

## 1. Condition classes

1. **Structural theorems**: proved in Lean from definitions/tables (layer DAG, phase ordering, task count, layout well-formedness, effect classification, verifier/codec contract, loader, W^X, Perceus guard, ABI, core type soundness).
2. **Evidence predicates**: B1–B18 and task evidence records; Lean does not execute cargo tests, builds, measurements or platform runners.
3. **Abstracted boundary**: surface-language solver semantics, tensor/AD numeric formulas, GPU drivers, OS scheduler, timing/memory measurement.

## 2. Task mapping (41 tasks)

| Task | Lean condition | Scope |
|---|---|---|
| M0-1 | `GovernanceEvidence.Valid` | 治理留痕与 ADR 定稿 |
| M0-2 | `BaselineEvidence.Valid` | 基线与阈值 |
| M0-3 | `ContractEvidence.Valid` | 契约定稿（CLI/API、v9 schema、数据归属、MoraError 拆分、Linker Contract） |
| M0-4 | `LayerTableEvidence.Valid` | 完整 13 层白名单与守卫预演 |
| M0-5 | `ProbeLedgerEvidence.Valid` | 探针/迁移台账/D292·d371 |
| M0-6 | `FormalEvidence.Valid` | 形式化同步门禁 |
| M1-1 | `TupleEvidence.Valid` | Tuple |
| M1-2 | `LoweringCleanupEvidence.Valid` | 嵌套左值与 lowering 清理 |
| M1-3 | `MirCleanupEvidence.Valid` | 中端语义止血与遗产清退 |
| M1-4 | `ConcurrencyEvidence.Valid` | 协作式非阻塞 I/O 与调度 |
| M2-1 | `SkeletonEvidence.Valid ∧ producedAt(.workspaceSkeleton)=M2a ∧ producedAt(.rtAbiProgramLoad)=M2a ∧ usesOk=true` | 最小 workspace 骨架 |
| M2-2 | `MirTypesEvidence.Valid` | Typed MIR 类型与元数据 |
| M2-3 | `CodecEvidence.Valid` | v9 codec 与 bytecode_v9 |
| M2-4 | `VerifierBaseEvidence.Valid` | verifier 基础与 interp 基础适配 |
| M2-5 | `SpecializationEvidence.Valid` | 结论驱动特化、去糖与 landing-pad |
| M2-6 | `CleanupEvidence.Valid` | 删旧指令/状态与 interp 特化适配 |
| M2-7 | `LinkEvidence.Valid` | 跨模块链接、Import{path} 删除与静态模块入口 |
| M2-8 | `LinkInterpEvidence.Valid` | interp 链接适配与守卫/台账 |
| M3-1 | `OptCoreEvidence.Valid` | 优化核心 |
| M3-2 | `MonomorphEvidence.Valid` | 单态化/ThinLTO 与 Perceus |
| M3-3 | `EffectLowerEvidence.Valid ∧ nativeStack_no_risky` | effect_lower |
| M3-4 | `OptRuntimeEvidence.Valid` | 默认优化级接线与 interp 跟随 |
| M4-1 | `WorkspaceSplitEvidence.Valid` | 完整 workspace 物理拆分 |
| M4-2 | `ErrorSplitEvidence.Valid` | 错误层与 common 拆分 |
| M4-3 | `ExecSeparationEvidence.Valid` | 永久执行底座与临时 interp 分离 |
| M4-4 | `RuntimeDagEvidence.Valid ∧ runtimeSublayerDag_acyclic` | Runtime 6 子层 DAG 与规模预算 |
| M4-5 | `PackageEvidence.Valid` | libmora_rt 打包 |
| M4-6 | `TestFacadeEvidence.Valid` | 测试门面、完整装载、app→backend 与守卫切换 |
| M5-1 | `StaticDagEvidence.Valid` | 静态张量区域 |
| M5-2 | `UnifiedOpEvidence.Valid` | 统一 op registry 与 AD |
| M5-3 | `DeviceBackendEvidence.Valid` | DeviceBackend v2 |
| M5-4 | `GpuCommonEvidence.Valid` | GPU 公共设施与动态 JIT 拆分 |
| M5-5 | `ZeroToleranceEvidence.Valid` | 生产零容忍、内核边界与适配 |
| M6-1 | `LirEvidence.Valid` | 机器无关 LIR |
| M6-2 | `WxBackendEvidence.Valid ∧ wx_stage_never_wx` | 架构编码器与 W^X 直跑 |
| M6-3 | `LinkerEvidence.Valid` | 自研原生对象/可执行绑定与 stub |
| M6-4 | `ParityEvidence.Valid` | 三方差分对拍与切面门槛 |
| M7-1 | `RetireEvidence.Valid` | 退役 VM 硬切 |
| M7-2 | `StdlibEvidence.Valid` | Stdlib 静态化与协议迁出 |
| M7-3 | `FinalDocsEvidence.Valid` | 文档与守卫终态同步 |
| M7-4 | `AcceptanceEvidence.Valid（B1–B18 ∧ 16 不变量）` | 全量验收 |

`allTasks.length = 41` proved by `allTasks_length`; `allTasks.Nodup` proved by `allTasks_nodup`.

## 3. Acceptance matrix B1–B18

| ID | Lean evidence |
|---|---|
| B1 | `B1Evidence.Valid` |
| B2 | `B2Evidence.Valid` |
| B3 | `B3Evidence.Valid` |
| B4 | `B4Evidence.Valid` |
| B5 | `B5Evidence.Valid` |
| B6 | `B6Evidence.Valid` |
| B7 | `B7Evidence.Valid` |
| B8 | `B8Evidence.Valid` |
| B9 | `B9Evidence.Valid` |
| B10 | `B10Evidence.Valid` |
| B11 | `B11Evidence.Valid` |
| B12 | `B12Evidence.Valid` |
| B13 | `B13Evidence.Valid` |
| B14 | `B14Evidence.Valid` |
| B15 | `B15Evidence.Valid` |
| B16 | `B16Evidence.Valid` |
| B17 | `B17Evidence.Valid` |
| B18 | `B18Evidence.Valid` |

`AcceptanceEvidence.Valid e` = `e.AllBValid ∧ e.invariants.Valid`;
`planComplete_implies_acceptance` extracts it from task M7-4;
`planComplete_implies_invariants` extracts `e.invariants.Valid`.

## 4. ADR §7 invariants (16)

| # | Invariant | Lean support |
|---|---|---|
| 1 | 单一执行管线终态 | `InvariantsEvidence.singleExecutionPipeline`; `finalExecutionConfig_single` |
| 2 | 静态健全性优先与 fail closed | `InvariantsEvidence.staticSoundnessFailClosed`; `verified_*` |
| 3 | 类型/符号/效果贯穿 | `InvariantsEvidence.typedIdentityChain`; `MirType`/`LayoutSpec` |
| 4 | 无运行期类型注册与动态回退 | `InvariantsEvidence.noRuntimeRegistration`; `verified_no_register`; `load_once` |
| 5 | 单一事实源 | `InvariantsEvidence.singleSourceOfTruth`; pure data types in `mora-rt-common`; `layoutOf_wellFormed` |
| 6 | 精确纯度与优化等价 | `InvariantsEvidence.purityAndOptEquivalence` |
| 7 | 独立 Verifier | `InvariantsEvidence.independentVerifier`; `ModuleIr.Verified` |
| 8 | `MORABC02` v9 | `InvariantsEvidence.morabcV9`; `codec_roundtrip`; `codec_rejects_old` |
| 9 | 效应状态机与 ABI | `InvariantsEvidence.effectStateMachineAbi`; `classify_native_iff`; `callee_forces_state_machine` |
| 10 | Runtime 6 子层 DAG 与规模预算 | `InvariantsEvidence.runtimeSixLayerDag`; `runtimeSublayerDag_acyclic`; `layerDag_acyclic` |
| 11 | 生产零容忍 | `InvariantsEvidence.productionZeroTolerance`; `Abi` outcome model |
| 12 | 统一原生后端 | `InvariantsEvidence.nativeBackendWx`; `wx_stage_never_wx`; `wx_transition_never_wx` |
| 13 | AI-Native 单一执行 | `InvariantsEvidence.aiNativeSingleExecution` |
| 14 | 错误/诊断 | `InvariantsEvidence.errorDiagnostics`; `success_tag_zero`; `encode_ok_iff` |
| 15 | 测试/文档/守卫同步 | `InvariantsEvidence.testDocsGuards`; `check_coverage.py` |
| 16 | 零依赖与冻结 | `InvariantsEvidence.zeroDepsFreeze`; `Phases.usesSatisfied` (M2a skeleton, zero external crates) |

`allInvariants_length : allInvariants.length = 16` proves the list size.

## 5. Machine-checked theorems

- Plan structure: `layerDag_acyclic`, `runtimeSublayerDag_acyclic`, `sixRtLayers_length`, `usesSatisfied`, `usesOk_true`, `m2a_does_not_use_moraErrorBoundary`, `m2a_does_not_use_compilerError`, `planComplete_implies_acceptance`, `planComplete_implies_invariants`, `planComplete_implies_m2a_availability`, `planComplete_implies_semantic_corollaries`.
- Types/layout: `layoutOf_wellFormed`, `tensor_size_positive`, `dtype_byteWidth_pos`.
- Effects: `classify_native_iff`, `nativeStack_no_risky`, `nativeStack_no_perform`, `nativeStack_no_multishot`, `merge_requires_left`, `merge_requires_right`, `callee_forces_state_machine`, `caller_risk_forces_state_machine`.
- IR/codec: `verified_no_register`, `verified_no_legacy`, `verified_metadata_readonly`, `verified_method_call_dyn_zero`, `codec_roundtrip`, `codec_rejects_old`.
- Loader: `load_valid`, `load_once`, `load_readOnly`, `load_rejected_after_loaded`, `checkImage_valid`, `checkImage_badMagic`, `checkImage_badAbi`.
- W^X: `wx_stage_never_wx`, `wx_transition_never_wx`, `finalize_noWX`.
- Perceus: `reuse_requires_unique`, `reuse_requires_dead`, `reuse_requires_barrier_guard`, `reuseCell_live_unique`, `release_decrements`.
- ABI: `success_tag_zero`, `failure_tag_nonzero`, `encode_ok_iff`, `success_has_payload`, `failure_has_no_payload`.
- Core type system: `eval_sound`, `envTyped_bindEnv`, `hasType_let_inv`, `hasType_call_inv`.
- Summary: `semantic_corollaries`, `finalExecutionConfig_single`.

## 6. Automated checks

`check_coverage.py` verifies: task ID set (41) equals Lean enum constructors; all B1–B18 present in plan and `Acceptance.lean`; 16 invariants declared; no forbidden revision-marker tokens in plan/ADR; no `sorry`/`admit` in Lean sources.
