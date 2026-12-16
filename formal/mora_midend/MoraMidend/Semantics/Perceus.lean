import Std

/-!
# Semantic model: Perceus in-place reuse guard
-/

namespace MoraMidend

structure CellState where
  refCount : Nat
  alive : Bool
  oldDead : Bool
  deriving DecidableEq, Repr

def CellState.Unique (c : CellState) : Prop := c.refCount = 1

def CellState.Reusable (c : CellState) (activeHandlerBarriers : Nat)
    (staticallyNoHandler : Bool) : Prop :=
  c.refCount = 1 ∧ c.oldDead = true ∧
  (activeHandlerBarriers = 0 ∨ staticallyNoHandler = true)

def reuseCell (_old : CellState) : CellState :=
  { refCount := 1, alive := true, oldDead := false }

def release (c : CellState) : Option CellState :=
  if c.alive = true ∧ 0 < c.refCount then
    some { c with refCount := c.refCount - 1,
                  alive := decide (0 < c.refCount - 1) }
  else none

theorem reuse_requires_unique (old : CellState) (barriers : Nat) (staticOk : Bool)
    (h : old.Reusable barriers staticOk) : old.Unique :=
  h.1

theorem reuse_requires_dead (old : CellState) (barriers : Nat) (staticOk : Bool)
    (h : old.Reusable barriers staticOk) : old.oldDead = true :=
  h.2.1

theorem reuse_requires_barrier_guard (old : CellState) (barriers : Nat)
    (staticOk : Bool) (h : old.Reusable barriers staticOk) (hs : staticOk = false) :
    barriers = 0 := by
  rcases h with ⟨_, _, hb | hb⟩
  · exact hb
  · rw [hs] at hb
    exact Bool.noConfusion hb

theorem reuseCell_live_unique (old : CellState) :
    (reuseCell old).alive = true ∧ (reuseCell old).refCount = 1 := by
  unfold reuseCell
  exact ⟨rfl, rfl⟩

theorem release_requires_live_positive (c : CellState) (out : CellState)
    (h : release c = some out) : c.alive = true ∧ 0 < c.refCount := by
  unfold release at h
  split at h
  · rename_i hc; exact hc
  · simp at h

theorem release_decrements (c : CellState) (out : CellState)
    (h : release c = some out) : out.refCount = c.refCount - 1 := by
  unfold release at h
  split at h
  · rename_i hc
    simp at h
    subst h
    rfl
  · simp at h

end MoraMidend
