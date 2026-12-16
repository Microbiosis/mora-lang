import Std

/-!
# Semantic model: write xor execute page lifecycle
-/

namespace MoraMidend

structure PagePerm where
  writable : Bool
  executable : Bool
  deriving DecidableEq, Repr

def PagePerm.NoWX (p : PagePerm) : Prop :=
  ¬ (p.writable = true ∧ p.executable = true)

def writableInitial : PagePerm := { writable := true, executable := false }
def executableFinal : PagePerm := { writable := false, executable := true }

theorem initial_noWX : writableInitial.NoWX := by
  unfold PagePerm.NoWX writableInitial; decide

theorem final_noWX : executableFinal.NoWX := by
  unfold PagePerm.NoWX executableFinal; decide

def finalize (_p : PagePerm) : PagePerm := executableFinal

theorem finalize_noWX (p : PagePerm) (_h : p.NoWX) : (finalize p).NoWX :=
  final_noWX

inductive WxStage where
  | writable | finalized
  deriving DecidableEq, Repr

def stagePerm : WxStage → PagePerm
  | .writable => writableInitial
  | .finalized => executableFinal

theorem wx_stage_never_wx (s : WxStage) : (stagePerm s).NoWX := by
  cases s
  · exact initial_noWX
  · exact final_noWX

def nextStage : WxStage → Option WxStage
  | .writable => some .finalized
  | .finalized => none

theorem wx_transition_never_wx (s : WxStage) (out : WxStage)
    (_h : nextStage s = some out) : (stagePerm out).NoWX :=
  wx_stage_never_wx out

end MoraMidend
