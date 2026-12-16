import Std

/-!
# Plan structure: logical layer whitelist and runtime sublayer DAG

The tables below mirror the normative whitelist in the ADR sections 3.2 and 5.
All theorems here are structural: they are proved from the tables themselves.
-/

namespace MoraMidend

inductive Layer where
  | app | common | error | syntax | hir | macro | typeck | mir | mirLower
  | lsp | pipeline | backend | runtime
  | rtCommon | moraAsm | interp
  deriving DecidableEq, Repr

def layerDeps : Layer → List Layer
  | .app => [.app, .common, .error, .lsp, .pipeline, .backend, .runtime, .interp]
  | .common => [.common, .rtCommon]
  | .error => [.error, .rtCommon]
  | .syntax => [.syntax, .common]
  | .hir => [.hir, .syntax, .common]
  | .macro => [.macro, .hir, .common]
  | .typeck => [.typeck, .hir, .common]
  | .mir => [.mir, .common]
  | .mirLower => [.mirLower, .hir, .common, .mir]
  | .lsp => [.lsp, .syntax, .hir, .typeck, .macro, .common]
  | .pipeline => [.pipeline, .common, .syntax, .hir, .macro, .typeck, .mir, .mirLower]
  | .backend => [.backend, .common, .mir, .moraAsm]
  | .runtime => [.runtime, .rtCommon, .moraAsm]
  | .rtCommon => [.rtCommon]
  | .moraAsm => [.moraAsm, .rtCommon]
  | .interp => [.interp, .common, .error, .mir, .rtCommon, .runtime]

def layerRank : Layer → Nat
  | .app => 6
  | .common => 1
  | .error => 1
  | .syntax => 2
  | .hir => 3
  | .macro => 4
  | .typeck => 4
  | .mir => 2
  | .mirLower => 4
  | .lsp => 5
  | .pipeline => 5
  | .backend => 3
  | .runtime => 2
  | .rtCommon => 0
  | .moraAsm => 1
  | .interp => 3

theorem layerDeps_rank :
    ∀ a b : Layer, b ∈ layerDeps a → a ≠ b → layerRank b < layerRank a := by
  intro a b h hne
  cases a <;> cases b <;> simp_all [layerDeps, layerRank] <;> omega

inductive LayerReach : Layer → Layer → Prop where
  | step {a b : Layer} : b ∈ layerDeps a → a ≠ b → LayerReach a b
  | trans {a b c : Layer} : LayerReach a b → LayerReach b c → LayerReach a c

theorem layerReach_rank {a b : Layer} (h : LayerReach a b) :
    layerRank b < layerRank a := by
  induction h with
  | step hmem hne => exact layerDeps_rank _ _ hmem hne
  | trans _ _ ih1 ih2 => exact Nat.lt_trans ih2 ih1

theorem layerDag_acyclic (a : Layer) : ¬ LayerReach a a := by
  intro h
  exact Nat.lt_irrefl (layerRank a) (layerReach_rank h)

def permanentLayers : List Layer :=
  [.app, .common, .error, .syntax, .hir, .macro, .typeck, .mir, .mirLower,
   .lsp, .pipeline, .backend, .runtime]

def sharedCrates : List Layer := [.rtCommon, .moraAsm]

def transitionLayers : List Layer := [.interp]

theorem permanentLayers_length : permanentLayers.length = 13 := rfl
theorem sharedCrates_length : sharedCrates.length = 2 := rfl
theorem transitionLayers_length : transitionLayers.length = 1 := rfl

theorem app_no_direct_mir : Layer.mir ∉ layerDeps .app := by decide
theorem pipeline_no_direct_backend : Layer.backend ∉ layerDeps .pipeline := by decide
theorem backend_no_direct_runtime : Layer.runtime ∉ layerDeps .backend := by decide
theorem backend_no_direct_pipeline : Layer.pipeline ∉ layerDeps .backend := by decide
theorem runtime_no_direct_mir : Layer.mir ∉ layerDeps .runtime := by decide
theorem runtime_no_direct_common : Layer.common ∉ layerDeps .runtime := by decide
theorem runtime_no_direct_backend : Layer.backend ∉ layerDeps .runtime := by decide
theorem runtime_deps_spec : layerDeps .runtime = [.runtime, .rtCommon, .moraAsm] := rfl
theorem error_deps_spec : layerDeps .error = [.error, .rtCommon] := rfl
theorem common_deps_spec : layerDeps .common = [.common, .rtCommon] := rfl
theorem interp_deps_spec :
    layerDeps .interp = [.interp, .common, .error, .mir, .rtCommon, .runtime] := rfl

/-! ## Runtime 6-sublayer DAG (rt_data -> ... -> rt_exec, plus rt_abi) -/

inductive RtSublayer where
  | data | sys | compute | device | builtins | exec | abi
  deriving DecidableEq, Repr

def rtDeps : RtSublayer → List RtSublayer
  | .data => [.data]
  | .sys => [.sys, .data]
  | .compute => [.compute, .sys]
  | .device => [.device, .compute]
  | .builtins => [.builtins, .device]
  | .exec => [.exec, .builtins]
  | .abi => [.abi, .exec]

def rtRank : RtSublayer → Nat
  | .data => 0
  | .sys => 1
  | .compute => 2
  | .device => 3
  | .builtins => 4
  | .exec => 5
  | .abi => 6

theorem rtDeps_rank :
    ∀ a b : RtSublayer, b ∈ rtDeps a → a ≠ b → rtRank b < rtRank a := by
  intro a b h hne
  cases a <;> cases b <;> simp_all [rtDeps, rtRank] <;> omega

inductive RtReach : RtSublayer → RtSublayer → Prop where
  | step {a b : RtSublayer} : b ∈ rtDeps a → a ≠ b → RtReach a b
  | trans {a b c : RtSublayer} : RtReach a b → RtReach b c → RtReach a c

theorem rtReach_rank {a b : RtSublayer} (h : RtReach a b) : rtRank b < rtRank a := by
  induction h with
  | step hmem hne => exact rtDeps_rank _ _ hmem hne
  | trans _ _ ih1 ih2 => exact Nat.lt_trans ih2 ih1

theorem runtimeSublayerDag_acyclic (a : RtSublayer) : ¬ RtReach a a := by
  intro h
  exact Nat.lt_irrefl (rtRank a) (rtReach_rank h)

def sixRtLayers : List RtSublayer :=
  [.data, .sys, .compute, .device, .builtins, .exec]

theorem sixRtLayers_length : sixRtLayers.length = 6 := rfl

theorem rt_layers_length :
    ([RtSublayer.data, .sys, .compute, .device, .builtins, .exec, .abi] : List RtSublayer).length = 7 := rfl

end MoraMidend
