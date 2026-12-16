import MoraMidend.Semantics.Types

/-!
# Semantic model: conservative effect classification

FnSummary is the call-graph and effect-row summary consumed by effect_lower.
risky lists every condition that forbids NativeStack; requiresStateMachine is
the propositional form used by the theorems and classify is the decision.
-/

namespace MoraMidend

structure FnSummary where
  hasPerform : Bool := false
  hasMultiShot : Bool := false
  hasAwaitFuture : Bool := false
  hasFiberSuspend : Bool := false
  hasHandleableAmbient : Bool := false
  hasClosure : Bool := false
  hasDyn : Bool := false
  hasFnValue : Bool := false
  hasAny : Bool := false
  hasHigherOrderBuiltin : Bool := false
  deriving DecidableEq, Repr

def FnSummary.risky (s : FnSummary) : Bool :=
  s.hasPerform || s.hasMultiShot || s.hasAwaitFuture || s.hasFiberSuspend ||
  s.hasHandleableAmbient || s.hasClosure || s.hasDyn || s.hasFnValue || s.hasAny ||
  s.hasHigherOrderBuiltin

def FnSummary.requiresStateMachine (s : FnSummary) : Prop := s.risky = true

theorem risky_iff (s : FnSummary) :
    s.risky = true ↔
      (s.hasPerform = true ∨ s.hasMultiShot = true ∨ s.hasAwaitFuture = true ∨
       s.hasFiberSuspend = true ∨ s.hasHandleableAmbient = true ∨ s.hasClosure = true ∨
       s.hasDyn = true ∨ s.hasFnValue = true ∨ s.hasAny = true ∨
       s.hasHigherOrderBuiltin = true) := by
  simp [FnSummary.risky, Bool.or_eq_true, or_assoc]

def FnSummary.merge (a b : FnSummary) : FnSummary where
  hasPerform := a.hasPerform || b.hasPerform
  hasMultiShot := a.hasMultiShot || b.hasMultiShot
  hasAwaitFuture := a.hasAwaitFuture || b.hasAwaitFuture
  hasFiberSuspend := a.hasFiberSuspend || b.hasFiberSuspend
  hasHandleableAmbient := a.hasHandleableAmbient || b.hasHandleableAmbient
  hasClosure := a.hasClosure || b.hasClosure
  hasDyn := a.hasDyn || b.hasDyn
  hasFnValue := a.hasFnValue || b.hasFnValue
  hasAny := a.hasAny || b.hasAny
  hasHigherOrderBuiltin := a.hasHigherOrderBuiltin || b.hasHigherOrderBuiltin

theorem merge_requires_left (a b : FnSummary) (h : a.requiresStateMachine) :
    (a.merge b).requiresStateMachine := by
  have h' := (risky_iff a).mp h
  rcases h' with h | h | h | h | h | h | h | h | h | h <;>
    simp [FnSummary.requiresStateMachine, FnSummary.risky, FnSummary.merge, h]

theorem merge_requires_right (a b : FnSummary) (h : b.requiresStateMachine) :
    (a.merge b).requiresStateMachine := by
  have h' := (risky_iff b).mp h
  rcases h' with h | h | h | h | h | h | h | h | h | h <;>
    simp [FnSummary.requiresStateMachine, FnSummary.risky, FnSummary.merge, h]

def classify (s : FnSummary) : CallingConv :=
  if s.risky then CallingConv.stateMachineFrame else CallingConv.nativeStack

theorem classify_of_risky (s : FnSummary) (h : s.risky = true) :
    classify s = CallingConv.stateMachineFrame := by
  unfold classify
  simp [h]

theorem classify_of_requires (s : FnSummary) (h : s.requiresStateMachine) :
    classify s = CallingConv.stateMachineFrame :=
  classify_of_risky s h

theorem classify_native_iff (s : FnSummary) :
    classify s = CallingConv.nativeStack ↔ ¬ s.requiresStateMachine := by
  unfold classify
  by_cases h : s.risky = true
  · simp [h, FnSummary.requiresStateMachine]
  · have hf : s.risky = false := by
      cases hr : s.risky <;> simp_all
    simp [hf, FnSummary.requiresStateMachine]

theorem nativeStack_no_risky (s : FnSummary)
    (h : classify s = CallingConv.nativeStack) : ¬ s.requiresStateMachine :=
  (classify_native_iff s).mp h

theorem nativeStack_no_perform (s : FnSummary)
    (h : classify s = CallingConv.nativeStack) : s.hasPerform ≠ true := by
  have hn := nativeStack_no_risky s h
  intro hc
  apply hn
  exact (risky_iff s).mpr (Or.inl hc)

theorem nativeStack_no_multishot (s : FnSummary)
    (h : classify s = CallingConv.nativeStack) : s.hasMultiShot ≠ true := by
  have hn := nativeStack_no_risky s h
  intro hc
  apply hn
  exact (risky_iff s).mpr (Or.inr (Or.inl hc))

theorem callee_forces_state_machine (caller callee : FnSummary)
    (h : callee.requiresStateMachine) :
    classify (caller.merge callee) = CallingConv.stateMachineFrame :=
  classify_of_requires _ (merge_requires_right caller callee h)

theorem caller_risk_forces_state_machine (caller callee : FnSummary)
    (h : caller.requiresStateMachine) :
    classify (caller.merge callee) = CallingConv.stateMachineFrame :=
  classify_of_requires _ (merge_requires_left caller callee h)

end MoraMidend
