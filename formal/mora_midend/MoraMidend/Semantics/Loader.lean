import Std

/-!
# Semantic model: ModuleImage validation and one-time loading

rt_exec is the unique loader. An image is accepted only when magic, ABI
version, checksum, length, alignment and section bounds all validate. Loading
is one-time: a second load is rejected with alreadyLoaded.
-/

namespace MoraMidend

structure RawImage where
  magic : Nat
  abiVersion : Nat
  declaredChecksum : Nat
  actualChecksum : Nat
  declaredLen : Nat
  actualLen : Nat
  aligned : Bool
  boundsOk : Bool
  payload : List Nat
  deriving DecidableEq, Repr

def expectedMagic : Nat := 0x4D52
def expectedAbiVersion : Nat := 9

def RawImage.Valid (img : RawImage) : Prop :=
  img.magic = expectedMagic ∧
  img.abiVersion = expectedAbiVersion ∧
  img.declaredChecksum = img.actualChecksum ∧
  img.declaredLen = img.actualLen ∧
  img.aligned = true ∧
  img.boundsOk = true

structure LoadedMetadata where
  payload : List Nat
  abiVersion : Nat
  readOnly : Bool
  deriving DecidableEq, Repr

structure RuntimeState where
  metadata : Option LoadedMetadata
  loadCount : Nat
  deriving DecidableEq, Repr

def RuntimeState.initial : RuntimeState := { metadata := none, loadCount := 0 }

def mountedMetadata (img : RawImage) : LoadedMetadata :=
  { payload := img.payload, abiVersion := img.abiVersion, readOnly := true }

def mountedState (st : RuntimeState) (img : RawImage) : RuntimeState :=
  { metadata := some (mountedMetadata img), loadCount := st.loadCount + 1 }

inductive LoadError where
  | alreadyLoaded
  | badMagic
  | badAbi
  | badChecksum
  | badLength
  | misaligned
  | bounds
  deriving DecidableEq, Repr

def checkImage (img : RawImage) : Except LoadError Unit :=
  if img.magic = expectedMagic then
    if img.abiVersion = expectedAbiVersion then
      if img.declaredChecksum = img.actualChecksum then
        if img.declaredLen = img.actualLen then
          if img.aligned = true then
            if img.boundsOk = true then .ok ()
            else .error .bounds
          else .error .misaligned
        else .error .badLength
      else .error .badChecksum
    else .error .badAbi
  else .error .badMagic

def load (st : RuntimeState) (img : RawImage) : Except LoadError RuntimeState :=
  match st.metadata with
  | some _ => .error .alreadyLoaded
  | none =>
    match checkImage img with
    | .error e => .error e
    | .ok () => .ok (mountedState st img)

theorem checkImage_valid (img : RawImage) (h : img.Valid) : checkImage img = .ok () := by
  rcases h with ⟨h1, h2, h3, h4, h5, h6⟩
  simp [checkImage, h1, h2, h3, h4, h5, h6]

theorem checkImage_badMagic (img : RawImage) (h : img.magic ≠ expectedMagic) :
    checkImage img = .error .badMagic := by
  simp [checkImage, h]

theorem checkImage_badAbi (img : RawImage) (hm : img.magic = expectedMagic)
    (h : img.abiVersion ≠ expectedAbiVersion) :
    checkImage img = .error .badAbi := by
  simp [checkImage, hm, h]

theorem load_valid (st : RuntimeState) (img : RawImage)
    (hnone : st.metadata = none) (hv : img.Valid) :
    load st img = .ok (mountedState st img) := by
  unfold load
  rw [hnone]
  simp [checkImage_valid img hv]

theorem load_rejected_after_loaded (st : RuntimeState) (img : RawImage)
    (m : LoadedMetadata) (h : st.metadata = some m) :
    load st img = .error .alreadyLoaded := by
  unfold load
  rw [h]

theorem load_once (st : RuntimeState) (img : RawImage) (out : RuntimeState)
    (h : load st img = .ok out) :
    st.metadata = none ∧ out.metadata.isSome = true := by
  unfold load at h
  cases hm : st.metadata with
  | some m =>
    simp [hm] at h
  | none =>
    simp only [hm] at h
    cases hc : checkImage img with
    | error e =>
      simp [hc] at h
    | ok u =>
      simp [hc] at h
      subst h
      exact ⟨rfl, rfl⟩

theorem load_readOnly (st : RuntimeState) (img : RawImage) (out : RuntimeState)
    (h : load st img = .ok out) :
    ∀ m : LoadedMetadata, out.metadata = some m → m.readOnly = true := by
  unfold load at h
  cases hm : st.metadata with
  | some m0 =>
    simp [hm] at h
  | none =>
    simp only [hm] at h
    cases hc : checkImage img with
    | error e =>
      simp [hc] at h
    | ok u =>
      simp [hc] at h
      subst h
      intro m hm2
      injection hm2 with hEq
      rw [← hEq]
      rfl

end MoraMidend
