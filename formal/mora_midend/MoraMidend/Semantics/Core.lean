import Std

/-!
# Core typed semantics and soundness

A compact model of the typed middle-end expression subset: ints, bools, unit,
pairs, let, if, arithmetic and static function calls. Program well-typedness and
evaluation are both inductive; eval_sound proves that evaluation preserves the
declared type (type soundness).
-/

namespace MoraMidend

inductive Ty where
  | int | bool | unit | pair (a b : Ty)
  deriving DecidableEq, Repr

inductive Val where
  | int (n : Int) | bool (b : Bool) | unit | pair (a b : Val)
  deriving DecidableEq, Repr

inductive Val.HasType : Val → Ty → Prop where
  | int (n : Int) : (Val.int n).HasType Ty.int
  | bool (b : Bool) : (Val.bool b).HasType Ty.bool
  | unit : Val.unit.HasType Ty.unit
  | pair {a b : Val} {ta tb : Ty} : a.HasType ta → b.HasType tb →
      (Val.pair a b).HasType (Ty.pair ta tb)

inductive Expr where
  | litInt (n : Int)
  | litBool (b : Bool)
  | litUnit
  | var (x : String)
  | add (a b : Expr)
  | ifThenElse (c t e : Expr)
  | letE (x : String) (value body : Expr)
  | pair (a b : Expr)
  | fst (p : Expr)
  | snd (p : Expr)
  | call (fn : String) (arg : Expr)
  deriving Repr

structure FunDef where
  param : String
  paramTy : Ty
  retTy : Ty
  body : Expr

abbrev Program := List (String × FunDef)

def Program.lookupFn (prog : Program) (name : String) : Option FunDef :=
  (prog.find? (fun p => p.1 = name)).map (fun p => p.2)

abbrev Env := String → Option Val

def lookupCtx : String → List (String × Ty) → Option Ty
  | _, [] => none
  | y, (x, T) :: rest => if y = x then some T else lookupCtx y rest

def EnvTyped (env : Env) (ctx : List (String × Ty)) : Prop :=
  ∀ x T, lookupCtx x ctx = some T → ∃ v, env x = some v ∧ v.HasType T

def bindEnv (env : Env) (x : String) (v : Val) : Env :=
  fun y => if y = x then some v else env y

theorem envTyped_empty (env : Env) : EnvTyped env [] := by
  intro x T hlook
  unfold lookupCtx at hlook
  simp at hlook

theorem envTyped_bindEnv {env : Env} {ctx : List (String × Ty)} {x : String}
    {v : Val} {T : Ty} (henv : EnvTyped env ctx) (hv : v.HasType T) :
    EnvTyped (bindEnv env x v) ((x, T) :: ctx) := by
  intro y U hlook
  unfold lookupCtx at hlook
  by_cases hy : y = x
  · simp [hy] at hlook
    rw [← hlook]
    exact ⟨v, by simp [bindEnv, hy], hv⟩
  · simp [hy] at hlook
    rcases henv y U hlook with ⟨w, hw, hwt⟩
    exact ⟨w, by simp [bindEnv, hy, hw], hwt⟩

inductive HasType (prog : Program) : List (String × Ty) → Expr → Ty → Prop where
  | litInt {ctx} (n : Int) : HasType prog ctx (.litInt n) Ty.int
  | litBool {ctx} (b : Bool) : HasType prog ctx (.litBool b) Ty.bool
  | litUnit {ctx} : HasType prog ctx .litUnit Ty.unit
  | var {ctx x T} (h : lookupCtx x ctx = some T) : HasType prog ctx (.var x) T
  | add {ctx a b} (ha : HasType prog ctx a Ty.int) (hb : HasType prog ctx b Ty.int) :
      HasType prog ctx (.add a b) Ty.int
  | cond {ctx c t e T} (hc : HasType prog ctx c Ty.bool)
      (ht : HasType prog ctx t T) (he : HasType prog ctx e T) :
      HasType prog ctx (.ifThenElse c t e) T
  | letTyping {ctx value body T2} (x : String) (T1 : Ty)
      (hv : HasType prog ctx value T1)
      (hb : HasType prog ((x, T1) :: ctx) body T2) :
      HasType prog ctx (.letE x value body) T2
  | pair {ctx a b ta tb} (ha : HasType prog ctx a ta) (hb : HasType prog ctx b tb) :
      HasType prog ctx (.pair a b) (Ty.pair ta tb)
  | fst {ctx p ta tb} (hp : HasType prog ctx p (Ty.pair ta tb)) :
      HasType prog ctx (.fst p) ta
  | snd {ctx p ta tb} (hp : HasType prog ctx p (Ty.pair ta tb)) :
      HasType prog ctx (.snd p) tb
  | call {ctx fn arg} (defn : FunDef) (hlook : prog.lookupFn fn = some defn)
      (harg : HasType prog ctx arg defn.paramTy) :
      HasType prog ctx (.call fn arg) defn.retTy

inductive Eval (prog : Program) : Env → Expr → Val → Prop where
  | litInt {env} (n : Int) : Eval prog env (.litInt n) (Val.int n)
  | litBool {env} (b : Bool) : Eval prog env (.litBool b) (Val.bool b)
  | litUnit {env} : Eval prog env .litUnit Val.unit
  | var {env x v} (h : env x = some v) : Eval prog env (.var x) v
  | add {env a b n1 n2} (ha : Eval prog env a (Val.int n1))
      (hb : Eval prog env b (Val.int n2)) :
      Eval prog env (.add a b) (Val.int (n1 + n2))
  | iteTrue {env c t e v} (hc : Eval prog env c (Val.bool true))
      (ht : Eval prog env t v) : Eval prog env (.ifThenElse c t e) v
  | iteFalse {env c t e v} (hc : Eval prog env c (Val.bool false))
      (he : Eval prog env e v) : Eval prog env (.ifThenElse c t e) v
  | letE {env x value body v result} (hv : Eval prog env value v)
      (hb : Eval prog (bindEnv env x v) body result) :
      Eval prog env (.letE x value body) result
  | pair {env a b va vb} (ha : Eval prog env a va) (hb : Eval prog env b vb) :
      Eval prog env (.pair a b) (Val.pair va vb)
  | fst {env p a b} (hp : Eval prog env p (Val.pair a b)) :
      Eval prog env (.fst p) a
  | snd {env p a b} (hp : Eval prog env p (Val.pair a b)) :
      Eval prog env (.snd p) b
  | call {env fn arg defn v result} (hlook : prog.lookupFn fn = some defn)
      (harg : Eval prog env arg v)
      (hbody : Eval prog (bindEnv env defn.param v) defn.body result) :
      Eval prog env (.call fn arg) result

def Program.WellTyped (prog : Program) : Prop :=
  ∀ name defn, prog.lookupFn name = some defn →
    HasType prog [(defn.param, defn.paramTy)] defn.body defn.retTy

theorem hasType_let_inv {prog : Program} {ctx : List (String × Ty)} {x : String}
    {value body : Expr} {T : Ty}
    (h : HasType prog ctx (.letE x value body) T) :
    ∃ T1 : Ty, HasType prog ctx value T1 ∧ HasType prog ((x, T1) :: ctx) body T := by
  cases h with
  | letTyping _ lT hv hb => exact ⟨lT, hv, hb⟩

theorem hasType_call_inv {prog : Program} {ctx : List (String × Ty)} {fn : String}
    {arg : Expr} {T : Ty}
    (h : HasType prog ctx (.call fn arg) T) :
    ∃ defn : FunDef, prog.lookupFn fn = some defn ∧
      T = defn.retTy ∧ HasType prog ctx arg defn.paramTy := by
  cases h with
  | call defn hlook harg => exact ⟨defn, hlook, rfl, harg⟩

theorem eval_sound {prog : Program} {env : Env} {e : Expr} {v : Val}
    (hev : Eval prog env e v) :
    prog.WellTyped → ∀ (ctx : List (String × Ty)) (T : Ty),
      EnvTyped env ctx → HasType prog ctx e T → v.HasType T := by
  induction hev with
  | litInt n =>
      intro _ ctx T _ he
      cases he
      exact Val.HasType.int n
  | litBool b =>
      intro _ ctx T _ he
      cases he
      exact Val.HasType.bool b
  | litUnit =>
      intro _ ctx T _ he
      cases he
      exact Val.HasType.unit
  | var hget =>
      intro _ ctx T henv he
      cases he with
      | var hlook =>
        rcases henv _ _ hlook with ⟨w, hw, hwt⟩
        rw [hget] at hw
        injection hw with hEq
        subst hEq
        exact hwt
  | add ha hb iha ihb =>
      intro hprog ctx T henv he
      cases he
      exact Val.HasType.int _
  | iteTrue hc ht ihc iht =>
      intro hprog ctx T henv he
      cases he with
      | cond hbc hbt hbe =>
        exact iht hprog ctx _ henv hbt
  | iteFalse hc ht ihc ihe =>
      intro hprog ctx T henv he
      cases he with
      | cond hbc hbt hbe =>
        exact ihe hprog ctx _ henv hbe
  | letE hv hb ihv ihb =>
      intro hprog ctx T henv he
      rcases hasType_let_inv he with ⟨T1, hvTy, hbTy⟩
      have hvType := ihv hprog ctx T1 henv hvTy
      exact ihb hprog _ _ (envTyped_bindEnv henv hvType) hbTy
  | pair ha hb iha ihb =>
      intro hprog ctx T henv he
      cases he with
      | pair haTy hbTy =>
        have haV := iha hprog ctx _ henv haTy
        have hbV := ihb hprog ctx _ henv hbTy
        exact Val.HasType.pair haV hbV
  | fst hp ihp =>
      intro hprog ctx T henv he
      cases he with
      | fst hpTy =>
        have hpV := ihp hprog ctx _ henv hpTy
        cases hpV with
        | pair ha hb => exact ha
  | snd hp ihp =>
      intro hprog ctx T henv he
      cases he with
      | snd hpTy =>
        have hpV := ihp hprog ctx _ henv hpTy
        cases hpV with
        | pair ha hb => exact hb
  | call hlook harg hbody iharg ihbody =>
      intro hprog ctx T henv he
      rcases hasType_call_inv he with ⟨defn, hdefLookup, hret, hargTy⟩
      subst hret
      have hargV := iharg hprog ctx defn.paramTy henv hargTy
      rw [hdefLookup] at hlook
      injection hlook with hEq
      subst hEq
      exact ihbody hprog [(defn.param, defn.paramTy)] defn.retTy
        (envTyped_bindEnv (envTyped_empty _) hargV) (hprog _ defn hdefLookup)

end MoraMidend
