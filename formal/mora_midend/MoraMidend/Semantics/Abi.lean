import Std

/-!
# Semantic model: dual-register error return ABI
-/

namespace MoraMidend

inductive ErrTag where
  | ok | error
  deriving DecidableEq, Repr

structure CallOutcome where
  tag : ErrTag
  payload : Nat
  deriving DecidableEq, Repr

def CallOutcome.success (payload : Nat) : CallOutcome :=
  { tag := .ok, payload := payload }

def CallOutcome.failure (code : Nat) : CallOutcome :=
  { tag := .error, payload := code }

def encodeErrc : CallOutcome → Nat × Nat
  | ⟨.ok, payload⟩ => (0, payload)
  | ⟨.error, payload⟩ => (1, payload)

def CallOutcome.okPayload (o : CallOutcome) : Option Nat :=
  match o.tag with
  | .ok => some o.payload
  | .error => none

theorem success_tag_zero (payload : Nat) :
    (encodeErrc (CallOutcome.success payload)).1 = 0 := rfl

theorem failure_tag_nonzero (code : Nat) :
    (encodeErrc (CallOutcome.failure code)).1 = 1 := rfl

theorem success_has_payload (payload : Nat) :
    (CallOutcome.success payload).okPayload = some payload := rfl

theorem failure_has_no_payload (code : Nat) :
    (CallOutcome.failure code).okPayload = none := rfl

theorem encode_ok_iff (o : CallOutcome) :
    (encodeErrc o).1 = 0 ↔ o.tag = .ok := by
  cases o with
  | mk tag payload =>
    cases tag <;> simp [encodeErrc]

end MoraMidend
