import Std

/-!
# Semantic model: physical-layout MirType and static tensor metadata
-/

namespace MoraMidend

inductive CallingConv where
  | nativeStack
  | stateMachineFrame
  deriving DecidableEq, Repr

inductive EffectLabel where
  | pure | io | async | stm | random | net | fs | time | custom (name : String)
  deriving DecidableEq, Repr

inductive DType where
  | i8 | i16 | i32 | i64 | u8 | u16 | u32 | u64
  | f16 | bf16 | fp8 | f32 | f64 | bool
  deriving DecidableEq, Repr

def DType.byteWidth : DType → Nat
  | .i8 | .u8 | .fp8 | .bool => 1
  | .i16 | .u16 | .f16 | .bf16 => 2
  | .i32 | .u32 | .f32 => 4
  | .i64 | .u64 | .f64 => 8

theorem dtype_byteWidth_pos (d : DType) : 0 < d.byteWidth := by
  cases d <;> decide

inductive Device where
  | cpu
  | cuda (index : Nat)
  | vulkan (index : Nat)
  | metal (index : Nat)
  | emulated (name : String)
  deriving DecidableEq, Repr

abbrev Shape := List Nat

def Shape.Positive (shape : Shape) : Prop := ∀ dim ∈ shape, 0 < dim

inductive MirType where
  | unit
  | bool
  | int (bits : Nat)
  | float (bits : Nat)
  | tuple (elems : List MirType)
  | struct (fields : List (String × MirType))
  | fn (params : List MirType) (ret : MirType) (cc : CallingConv) (effects : List EffectLabel)
  | tensor (dtype : DType) (shape : Shape) (device : Device)
  deriving Repr

def MirType.baseSize : MirType → Nat
  | .unit => 1
  | .bool => 1
  | .int bits => bits
  | .float bits => bits
  | .tuple elems => elems.length + 1
  | .struct fields => fields.length + 1
  | .fn _ _ _ _ => 8
  | .tensor dtype shape _ => dtype.byteWidth * (shape.length + 1)

structure LayoutSpec where
  size : Nat
  align : Nat
  deriving DecidableEq, Repr

def LayoutSpec.WellFormed (l : LayoutSpec) : Prop :=
  0 < l.size ∧ 0 < l.align

def layoutOf (targetAlign : Nat) (t : MirType) : LayoutSpec :=
  { size := max 1 t.baseSize, align := max 1 targetAlign }

theorem layoutOf_wellFormed (targetAlign : Nat) (t : MirType) :
    (layoutOf targetAlign t).WellFormed := by
  unfold layoutOf LayoutSpec.WellFormed
  exact ⟨Nat.lt_of_lt_of_le (by decide : 0 < 1) (Nat.le_max_left 1 t.baseSize),
         Nat.lt_of_lt_of_le (by decide : 0 < 1) (Nat.le_max_left 1 targetAlign)⟩

theorem tensor_size_positive (dtype : DType) (shape : Shape) (device : Device) :
    0 < (MirType.tensor dtype shape device).baseSize := by
  unfold MirType.baseSize
  have hw : 0 < dtype.byteWidth := dtype_byteWidth_pos dtype
  have hlen : 0 < shape.length + 1 := Nat.succ_pos _
  exact Nat.mul_pos hw hlen

end MoraMidend
