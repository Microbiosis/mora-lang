//! 维度等价与线性/单项式维度合一（`dims_equiv` / `unify_dim_linear`）。

use crate::common::types::{DimExpr, DimOp};

use super::affine::{AffineExpr, DimAtom, gcd_i128};
use super::monomial::{MonoFactor, MonomialProduct};

/// Canonicalize a [`DimExpr`] using exact affine normal form (for linear expressions) or
/// commutative monomial normal form (for multiplicative expressions), preserving structural
/// fallback for non-linear divisions / wildcards.
pub(crate) fn canonicalize_dim(dim: &DimExpr) -> DimExpr {
    if let Some(aff) = AffineExpr::from_dim(dim)
        && let Some(canon) = aff.to_dim_expr()
    {
        return canon;
    }
    let mono = MonomialProduct::from_dim(dim);
    if let Some(canon) = mono.to_dim_expr() {
        return canon;
    }
    match dim {
        DimExpr::Known(_) | DimExpr::Symbolic(_) | DimExpr::Var(_) => dim.clone(),
        DimExpr::BinOp(op, lhs, rhs) => {
            let l = canonicalize_dim(lhs);
            let r = canonicalize_dim(rhs);
            match (*op, l, r) {
                (DimOp::Add, DimExpr::Known(a), DimExpr::Known(b)) => {
                    DimExpr::Known(a.saturating_add(b))
                }
                (DimOp::Sub, DimExpr::Known(a), DimExpr::Known(b)) if a >= b => {
                    DimExpr::Known(a - b)
                }
                (DimOp::Mul, DimExpr::Known(a), DimExpr::Known(b)) => {
                    DimExpr::Known(a.saturating_mul(b))
                }
                (DimOp::Div, DimExpr::Known(a), DimExpr::Known(b)) if b > 0 && a % b == 0 => {
                    DimExpr::Known(a / b)
                }
                (DimOp::Add, x, DimExpr::Known(0)) | (DimOp::Add, DimExpr::Known(0), x) => x,
                (DimOp::Sub, x, DimExpr::Known(0)) => x,
                (DimOp::Mul, x, DimExpr::Known(1)) | (DimOp::Mul, DimExpr::Known(1), x) => x,
                (DimOp::Mul, _, DimExpr::Known(0)) | (DimOp::Mul, DimExpr::Known(0), _) => {
                    DimExpr::Known(0)
                }
                (DimOp::Div, x, DimExpr::Known(1)) => x,
                (DimOp::Div, DimExpr::BinOp(DimOp::Mul, inner, c1), DimExpr::Known(b))
                    if b > 0 && matches!(*c1, DimExpr::Known(a) if a == b) =>
                {
                    *inner
                }
                (op, l, r) => DimExpr::BinOp(op, Box::new(l), Box::new(r)),
            }
        }
    }
}

/// True iff `a` and `b` are algebraically equivalent (under affine linear arithmetic or
/// commutative/associative monomial products). Does NOT treat `"_"` or `Var` as wildcards.
pub(crate) fn dims_equiv(a: &DimExpr, b: &DimExpr) -> bool {
    if a == b {
        return true;
    }
    if let (Some(la), Some(lb)) = (AffineExpr::from_dim(a), AffineExpr::from_dim(b)) {
        return la == lb;
    }
    let ma = MonomialProduct::from_dim(a);
    let mb = MonomialProduct::from_dim(b);
    if !ma.has_wildcard && !mb.has_wildcard && !ma.has_opaque && !mb.has_opaque {
        return ma.coeff == mb.coeff && ma.factors == mb.factors;
    }
    canonicalize_dim(a) == canonicalize_dim(b)
}

/// Outcome of linear/monomial HM dimension unification `a == b`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DimUnifyOutcome {
    /// Already algebraically equivalent; no new substitution needed.
    Equal,
    /// Solved a unique meta-variable binding `Var(id) := dim`.
    Bind(u32, DimExpr),
    /// Algebraically proven unsatisfiable over $\mathbb{Z}_{\ge 0}$.
    Contradiction(String),
    /// Non-linear or multi-meta-variable; caller should fall back to structural unification.
    Defer,
}

/// Attempt exact linear / monomial dimension unification for `d1 == d2`.
pub(crate) fn unify_dim_linear(d1: &DimExpr, d2: &DimExpr) -> DimUnifyOutcome {
    if dims_equiv(d1, d2) {
        return DimUnifyOutcome::Equal;
    }

    // 1. Exact affine linear solver over Z: `a - b == 0`.
    if let (Some(a), Some(b)) = (AffineExpr::from_dim(d1), AffineExpr::from_dim(d2))
        && let Some(diff) = a.sub(&b)
    {
        if diff.is_zero() {
            return DimUnifyOutcome::Equal;
        }
        let metas: Vec<(u32, i128)> = diff
            .terms
            .iter()
            .filter_map(|(k, &v)| match k {
                DimAtom::Meta(id) => Some((*id, v)),
                DimAtom::Symbolic(_) => None,
            })
            .collect();

        if metas.is_empty() {
            return DimUnifyOutcome::Contradiction(format!(
                "cannot satisfy dimension equality `{d1} == {d2}` (residual `{diff} == 0`)"
            ));
        }

        if metas.len() == 1 {
            let (id, coeff) = metas[0];
            // diff = coeff * Meta(id) + rest == 0  ==>  Meta(id) = -rest / coeff
            let mut rest = diff.clone();
            rest.terms.remove(&DimAtom::Meta(id));
            let Some(neg_rest) = rest.scale(-1) else {
                return DimUnifyOutcome::Defer;
            };
            // 整除性分两种情况，不能一概判「无解」：
            //  - 常数部分不被 `coeff` 整除 → 与符号量取值无关，**真的**没有整数解；
            //  - 符号 / meta 项的系数不被整除 → 取决于那些符号的**未知取值**（例如
            //    `2 * _d0 == H` 只在 H 为偶数时有解）→ 只能 Defer，不能判无解。
            if neg_rest.constant % coeff != 0 {
                return DimUnifyOutcome::Contradiction(format!(
                    "dimension equality `{d1} == {d2}` has no integer solution (`{coeff}` does not divide `{neg_rest}`)"
                ));
            }
            if neg_rest.terms.values().any(|&c| c % coeff != 0) {
                return DimUnifyOutcome::Defer;
            }
            let Some(sol) = neg_rest.div_exact(coeff) else {
                return DimUnifyOutcome::Defer;
            };
            // 维度域不变式：所有维度必须 >= 1（运行期由 `checked_numel` 强制）。
            // 常数解若 < 1，说明该等式**没有合法维度解**，不能作为绑定交出去。
            if let Some(c) = sol.as_constant()
                && c < 1
            {
                return DimUnifyOutcome::Contradiction(format!(
                    "dimension equality `{d1} == {d2}` requires dimension `{c}`, but Mora dimensions must be >= 1"
                ));
            }
            if let Some(dim_sol) = sol.to_dim_expr() {
                return DimUnifyOutcome::Bind(id, dim_sol);
            }
            return DimUnifyOutcome::Contradiction(format!(
                "dimension equality `{d1} == {d2}` solves to invalid dimension `{sol}`"
            ));
        }

        // Multiple meta-vars: if GCD of all coefficients (including symbolic) doesn't divide constant,
        // it is provably unsatisfiable over Z (e.g. `2 * _d0 + 2 * _d1 == 3`).
        let mut g = 0i128;
        for &c in diff.terms.values() {
            g = gcd_i128(g, c);
        }
        if g > 1 && diff.constant % g != 0 {
            return DimUnifyOutcome::Contradiction(format!(
                "dimension equality `{d1} == {d2}` has no integer solution (gcd {g} does not divide {})",
                diff.constant
            ));
        }

        // If any meta-var has unit coefficient +-1, solve it in terms of the remaining atoms.
        if let Some(&(id, coeff)) = metas.iter().find(|&&(_, c)| c == 1 || c == -1) {
            let mut rest = diff.clone();
            rest.terms.remove(&DimAtom::Meta(id));
            if let Some(sol) = rest.scale(-coeff)
                && let Some(dim_sol) = sol.to_dim_expr()
            {
                return DimUnifyOutcome::Bind(id, dim_sol);
            }
        }
        return DimUnifyOutcome::Defer;
    }

    // 2. Commutative monomial product cancellation (e.g. `H * DH == DH * H`, `_d0 * H == 4 * H`).
    let ma = MonomialProduct::from_dim(d1);
    let mb = MonomialProduct::from_dim(d2);
    if !ma.has_wildcard && !mb.has_wildcard && !ma.has_opaque && !mb.has_opaque {
        let (la, rb) = ma.cancel_common(&mb);
        if la.coeff == rb.coeff && la.factors == rb.factors {
            return DimUnifyOutcome::Equal;
        }
        // Check if one side reduced to a single `Meta(id)` with coeff 1 and exponent 1.
        let as_single_meta = |m: &MonomialProduct| -> Option<u32> {
            if m.coeff == 1 && m.factors.len() == 1 {
                let (fac, &exp) = m.factors.iter().next()?;
                if exp == 1
                    && let MonoFactor::Affine(aff) = fac
                    && aff.constant == 0
                    && aff.terms.len() == 1
                    && let Some((DimAtom::Meta(id), &1)) = aff.terms.iter().next()
                {
                    return Some(*id);
                }
            }
            None
        };
        if let Some(id) = as_single_meta(&la)
            && !rb.contains_meta_var()
            && let Some(dim_sol) = rb.to_dim_expr()
        {
            if let DimExpr::Known(c) = dim_sol
                && c < 1
            {
                return DimUnifyOutcome::Contradiction(format!(
                    "dimension equality `{d1} == {d2}` requires dimension `{c}`, but Mora dimensions must be >= 1"
                ));
            }
            return DimUnifyOutcome::Bind(id, dim_sol);
        }
        if let Some(id) = as_single_meta(&rb)
            && !la.contains_meta_var()
            && let Some(dim_sol) = la.to_dim_expr()
        {
            if let DimExpr::Known(c) = dim_sol
                && c < 1
            {
                return DimUnifyOutcome::Contradiction(format!(
                    "dimension equality `{d1} == {d2}` requires dimension `{c}`, but Mora dimensions must be >= 1"
                ));
            }
            return DimUnifyOutcome::Bind(id, dim_sol);
        }
        if !la.contains_meta_var()
            && !rb.contains_meta_var()
            && la.factors.is_empty()
            && rb.factors.is_empty()
        {
            return DimUnifyOutcome::Contradiction(format!(
                "cannot satisfy dimension equality `{d1} == {d2}` (residual `{la} != {rb}`)"
            ));
        }
    }

    DimUnifyOutcome::Defer
}

// =============================================================================
// Full Decidable Presburger Integer Linear Constraint Solver (`OmegaContext`)
// =============================================================================

// ── 差分回归：维度等价 / reshape 体积判定必须与真值一致 ─────────────────────
//
// `dims_equiv` 的结论直接进类型检查（形状相等判错 = 放行错误形状），
// `check_reshape_volume` 的结论直接决定 reshape 是否放行（判错 = 静默改变元素数）。
// 两者都不得「判真而假」。

#[cfg(test)]
mod differential {
    use std::collections::BTreeMap;

    use super::*;
    use crate::common::omega::monomial::{VolumeCheck, check_reshape_volume};

    struct Rng(u64);
    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed)
        }
        fn next(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    const SYMS: [&str; 3] = ["A", "B", "C"];

    fn gen_dim(rng: &mut Rng, depth: u32) -> DimExpr {
        let pick = if depth == 0 { rng.next(2) } else { rng.next(5) };
        match pick {
            0 => DimExpr::Known(rng.next(5) as usize + 1),
            1 => DimExpr::Symbolic(SYMS[rng.next(SYMS.len() as u64) as usize].to_string()),
            2 => DimExpr::BinOp(
                DimOp::Add,
                Box::new(gen_dim(rng, depth - 1)),
                Box::new(gen_dim(rng, depth - 1)),
            ),
            3 => DimExpr::BinOp(
                DimOp::Mul,
                Box::new(DimExpr::Known(rng.next(3) as usize + 1)),
                Box::new(gen_dim(rng, depth - 1)),
            ),
            _ => DimExpr::BinOp(
                DimOp::Sub,
                Box::new(gen_dim(rng, depth - 1)),
                Box::new(gen_dim(rng, depth - 1)),
            ),
        }
    }

    /// 把维度求值到具体整数（只处理 Known / Symbolic / Mul / Add / Sub）。
    fn eval(d: &DimExpr, a: &BTreeMap<String, i128>) -> Option<i128> {
        match d {
            DimExpr::Known(n) => Some(*n as i128),
            DimExpr::Symbolic(s) => a.get(s).copied(),
            DimExpr::Var(_) => None,
            DimExpr::BinOp(op, l, r) => {
                let lv = eval(l, a)?;
                let rv = eval(r, a)?;
                Some(match op {
                    DimOp::Add => lv + rv,
                    DimOp::Sub => lv - rv,
                    DimOp::Mul => lv * rv,
                    DimOp::Div => {
                        if rv == 0 || lv % rv != 0 {
                            return None;
                        }
                        lv / rv
                    }
                })
            }
        }
    }

    /// 只生成 Known / Symbolic / Mul 的维度（体积真值只覆盖这一类）。
    fn gen_mul_dim(rng: &mut Rng, depth: u32) -> DimExpr {
        let pick = if depth == 0 { rng.next(2) } else { rng.next(3) };
        match pick {
            0 => DimExpr::Known(rng.next(5) as usize + 1),
            1 => DimExpr::Symbolic(SYMS[rng.next(SYMS.len() as u64) as usize].to_string()),
            _ => DimExpr::BinOp(
                DimOp::Mul,
                Box::new(DimExpr::Known(rng.next(3) as usize + 1)),
                Box::new(gen_mul_dim(rng, depth - 1)),
            ),
        }
    }

    /// 精确真值：把维度拆成（数值系数, 符号指数多重集）。
    fn truth_volume(dims: &[DimExpr]) -> (i128, Vec<(String, u32)>) {
        fn add_dim(d: &DimExpr, coeff: &mut i128, factors: &mut Vec<(String, u32)>) {
            match d {
                DimExpr::Known(n) => *coeff *= *n as i128,
                DimExpr::Symbolic(s) => {
                    if let Some(e) = factors.iter_mut().find(|(k, _)| k == s) {
                        e.1 += 1;
                    } else {
                        factors.push((s.clone(), 1));
                    }
                }
                DimExpr::BinOp(DimOp::Mul, l, r) => {
                    add_dim(l, coeff, factors);
                    add_dim(r, coeff, factors);
                }
                _ => panic!("真值只覆盖 Known / Symbolic / Mul"),
            }
        }
        let mut coeff: i128 = 1;
        let mut factors: Vec<(String, u32)> = Vec::new();
        for d in dims {
            add_dim(d, &mut coeff, &mut factors);
        }
        factors.sort();
        (coeff, factors)
    }

    #[test]
    fn dims_equiv_never_claims_equivalence_with_a_counterexample() {
        let mut rng = Rng::new(0xDEAD_BEEF);
        let mut wrong: Vec<String> = Vec::new();
        for _ in 0..20_000 {
            let a = gen_dim(&mut rng, 3);
            let b = gen_dim(&mut rng, 3);
            if !dims_equiv(&a, &b) {
                continue;
            }
            // 采样赋值：若存在使两者不等 → dims_equiv 判错了。
            let mut counterexample = false;
            for _ in 0..60 {
                let mut m = BTreeMap::new();
                for s in SYMS {
                    m.insert(s.to_string(), (rng.next(7) as i128) - 3);
                }
                if let (Some(x), Some(y)) = (eval(&a, &m), eval(&b, &m))
                    && x != y
                {
                    counterexample = true;
                    break;
                }
            }
            if counterexample {
                wrong.push(format!("a={a:?} b={b:?}"));
            }
        }
        assert!(
            wrong.is_empty(),
            "dims_equiv 判等价但存在反例赋值 {} 例（会放行错误形状）：\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn reshape_volume_never_contradicts_exact_truth() {
        let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
        let mut wrong: Vec<String> = Vec::new();
        for _ in 0..20_000 {
            let nl = 1 + rng.next(3) as usize;
            let nr = 1 + rng.next(3) as usize;
            let l: Vec<DimExpr> = (0..nl).map(|_| gen_mul_dim(&mut rng, 2)).collect();
            let r: Vec<DimExpr> = (0..nr).map(|_| gen_mul_dim(&mut rng, 2)).collect();
            let (lc, lf) = truth_volume(&l);
            let (rc, rf) = truth_volume(&r);
            let truth_equal = lc == rc && lf == rf;
            match check_reshape_volume(&l, &r) {
                VolumeCheck::Equal if !truth_equal => {
                    wrong.push(format!("判 Equal 但真值不等 lhs={l:?} rhs={r:?}"));
                }
                VolumeCheck::ProvablyUnequal { .. } if truth_equal => {
                    wrong.push(format!("判 ProvablyUnequal 但真值相等 lhs={l:?} rhs={r:?}"));
                }
                _ => {}
            }
        }
        assert!(
            wrong.is_empty(),
            "reshape 体积判定与精确真值不符 {} 例（会放行改变元素数的 reshape）：\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }
}

// ── 差分回归：维度合一的判定与绑定必须符合维度域不变式 ────────────────────
//
// 维度活在 ℤ≥1（运行期由 `checked_numel` 强制）。因此：
//  - `Bind` 必须给出一个**合法维度**（常数解 >= 1），且该绑定满足原等式；
//  - `Contradiction` 必须真的**没有合法维度解**（不能把「符号量取值未知」当成无解）。

#[cfg(test)]
mod unification {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed)
        }
        fn next(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    /// 单 meta 数值等式 `(a * X + c1) == (b * X + c2)` 在 ℤ 上的**精确**解集。
    /// 返回 `None` 表示无解，`Some(None)` 表示任意整数都解，`Some(Some(x))` 表示唯一解。
    fn exact_unary_solutions(a: i128, c1: i128, b: i128, c2: i128) -> Option<Option<i128>> {
        // (a - b) * X == (c2 - c1)
        let (ka, kc) = (a - b, c2 - c1);
        if ka == 0 {
            if kc == 0 { Some(None) } else { None }
        } else if kc % ka == 0 {
            Some(Some(kc / ka))
        } else {
            None
        }
    }

    /// 把 `id` 替换成 `solved`（递归穿过 BinOp）。
    fn subst(d: &DimExpr, id: u32, solved: &DimExpr) -> DimExpr {
        match d {
            DimExpr::Var(v) if *v == id => solved.clone(),
            DimExpr::Var(v) => DimExpr::Var(*v),
            DimExpr::Known(n) => DimExpr::Known(*n),
            DimExpr::Symbolic(s) => DimExpr::Symbolic(s.clone()),
            DimExpr::BinOp(op, l, r) => DimExpr::BinOp(
                *op,
                Box::new(subst(l, id, solved)),
                Box::new(subst(r, id, solved)),
            ),
        }
    }

    fn dim(a: i128, c: i128, meta: u32) -> DimExpr {
        let base = DimExpr::BinOp(
            DimOp::Mul,
            Box::new(DimExpr::Known(a.unsigned_abs() as usize)),
            Box::new(DimExpr::Var(meta)),
        );
        if a < 0 {
            DimExpr::BinOp(
                DimOp::Sub,
                Box::new(DimExpr::Known(c.unsigned_abs() as usize)),
                Box::new(base),
            )
        } else {
            DimExpr::BinOp(
                DimOp::Add,
                Box::new(base),
                Box::new(DimExpr::Known(c.unsigned_abs() as usize)),
            )
        }
    }

    #[test]
    fn bind_must_be_a_legal_dimension_and_satisfy_the_equation() {
        let mut rng = Rng::new(0xB12D_0000_0001);
        let mut wrong: Vec<String> = Vec::new();
        let mut binds = 0usize;
        let mut contradictions = 0usize;
        for _ in 0..20_000 {
            let a = (rng.next(7) as i128) - 3;
            let b = (rng.next(7) as i128) - 3;
            let c1 = (rng.next(9) as i128) - 4;
            let c2 = (rng.next(9) as i128) - 4;
            let d1 = dim(a, c1, 0);
            let d2 = dim(b, c2, 0);
            // `dim()` 构造的是 `|a|*X + |c|` 形式，真值必须用同一口径。
            let solutions =
                exact_unary_solutions(a, c1.unsigned_abs() as i128, b, c2.unsigned_abs() as i128);
            match unify_dim_linear(&d1, &d2) {
                DimUnifyOutcome::Bind(id, solved) => {
                    binds += 1;
                    // 绑定值必须满足等式：代回去比较。
                    let left = subst(&d1, id, &solved);
                    let right = subst(&d2, id, &solved);
                    if !dims_equiv(&left, &right) {
                        wrong.push(format!(
                            "Bind({id}, {solved:?}) 不满足等式：{d1:?} == {d2:?}"
                        ));
                    }
                    // 常数解必须是合法维度（>= 1），且必须落在精确解集里。
                    let solved_num = match solved {
                        DimExpr::Known(c) => Some(c as i128),
                        _ => None,
                    };
                    if let Some(v) = solved_num
                        && v < 1
                    {
                        wrong.push(format!(
                            "Bind({id}, {solved:?}) 绑到了非法维度（dim 必须 >= 1）：{d1:?} == {d2:?}"
                        ));
                    }
                    if let Some(v) = solved_num {
                        match solutions {
                            Some(Some(x)) if v != x => {
                                wrong.push(format!(
                                    "Bind({id}, {solved:?}) 不是精确解 {x}：{d1:?} == {d2:?}"
                                ));
                            }
                            None => wrong.push(format!(
                                "Bind({id}, {solved:?}) 但该等式无解：{d1:?} == {d2:?}"
                            )),
                            _ => {}
                        }
                    }
                }
                DimUnifyOutcome::Contradiction(_) => {
                    contradictions += 1;
                    // 判无解的前提：ℤ 上无解，或唯一解 < 1（无合法维度解）。
                    let legal = match solutions {
                        None => false,
                        Some(None) => true, // 任意整数都解 —— 存在合法维度解
                        Some(Some(x)) => x >= 1,
                    };
                    if legal {
                        wrong.push(format!(
                            "误判 Contradiction（实际有合法维度解）：{d1:?} == {d2:?}"
                        ));
                    }
                }
                DimUnifyOutcome::Equal | DimUnifyOutcome::Defer => {}
            }
        }
        assert!(
            wrong.is_empty(),
            "维度合一判定与真值不符 {} 例（bind={binds} contradiction={contradictions}）：\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn symbolic_divisibility_is_undetermined_not_contradiction() {
        // `2 * _d0 == H`（H 符号量）：只有在 H 为偶数时才有解 → 不能判「无解」。
        let res = unify_dim_linear(
            &DimExpr::BinOp(
                DimOp::Mul,
                Box::new(DimExpr::Known(2)),
                Box::new(DimExpr::Var(0)),
            ),
            &DimExpr::Symbolic("H".into()),
        );
        assert!(
            matches!(res, DimUnifyOutcome::Defer),
            "符号量的整除性取决于未知取值，应为 Defer，实际 {res:?}"
        );
    }

    #[test]
    fn zero_dimension_has_no_legal_solution() {
        // `_d0 == 0`：维度必须 >= 1 → 该等式没有合法维度解 → 不是绑定。
        let res = unify_dim_linear(&DimExpr::Var(0), &DimExpr::Known(0));
        assert!(
            matches!(res, DimUnifyOutcome::Contradiction(_)),
            "绑到 0 不是正解，实际 {res:?}"
        );
        // `3 * _d1 == _d1 + _d1` → 强制 _d1 = 0 → 同样无合法维度解。
        let res = unify_dim_linear(
            &DimExpr::BinOp(
                DimOp::Mul,
                Box::new(DimExpr::Known(3)),
                Box::new(DimExpr::Var(1)),
            ),
            &DimExpr::BinOp(
                DimOp::Add,
                Box::new(DimExpr::Var(1)),
                Box::new(DimExpr::Var(1)),
            ),
        );
        assert!(
            matches!(res, DimUnifyOutcome::Contradiction(_)),
            "绑到 0 不是正解，实际 {res:?}"
        );
        // 合法维度照常绑定。
        let res = unify_dim_linear(&DimExpr::Var(0), &DimExpr::Known(1));
        assert_eq!(res, DimUnifyOutcome::Bind(0, DimExpr::Known(1)));
    }
}
