//! Presburger 线性算术求解器（`omega`-lite）：可满足性判定与蕴含判定。
//!
//! 判定为 `Unknown` 时一律**保守收窄**（不加强假设），消费端据此放弃证明而不是放行。

use std::collections::BTreeMap;

use crate::common::types::DimExpr;

use super::affine::{AffineExpr, DimAtom, div_ceil_i128, div_nearest_i128, gcd_i128};

/// Internal variable key used inside [`OmegaContext`] (user atoms + auxiliary elimination vars).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum VarKey {
    Atom(DimAtom),
    Aux(u32),
}

/// Three-valued decision outcome for integer linear satisfiability / entailment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SolveResult {
    /// Constraint system is provably satisfiable (or predicate is provably entailed).
    True,
    /// Constraint system is provably unsatisfiable (or predicate is provably refuted).
    False,
    /// Bounded solver fuel exceeded or non-linear divisor cannot be decided statically.
    Unknown,
}

/// Internal linear form `constant + sum(coeff * var)` (used for both `== 0` and `<= 0`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinForm {
    constant: i128,
    terms: BTreeMap<VarKey, i128>,
}

impl LinForm {
    fn from_affine(aff: &AffineExpr) -> Self {
        let mut terms = BTreeMap::new();
        for (k, &v) in &aff.terms {
            if v != 0 {
                terms.insert(VarKey::Atom(k.clone()), v);
            }
        }
        Self {
            constant: aff.constant,
            terms,
        }
    }

    fn zero() -> Self {
        Self {
            constant: 0,
            terms: BTreeMap::new(),
        }
    }

    fn add_scaled(&mut self, other: &Self, scale: i128) -> Option<()> {
        if scale == 0 {
            return Some(());
        }
        self.constant = self
            .constant
            .checked_add(other.constant.checked_mul(scale)?)?;
        for (k, &v) in &other.terms {
            let delta = v.checked_mul(scale)?;
            let next = self.terms.get(k).copied().unwrap_or(0).checked_add(delta)?;
            if next == 0 {
                self.terms.remove(k);
            } else {
                self.terms.insert(k.clone(), next);
            }
        }
        Some(())
    }

    fn scale(&self, factor: i128) -> Option<Self> {
        if factor == 0 {
            return Some(Self::zero());
        }
        let constant = self.constant.checked_mul(factor)?;
        let mut terms = BTreeMap::new();
        for (k, &v) in &self.terms {
            let nv = v.checked_mul(factor)?;
            if nv != 0 {
                terms.insert(k.clone(), nv);
            }
        }
        Some(Self { constant, terms })
    }

    /// Substitute `var := rhs` (where `rhs` does NOT contain `var`).
    fn substitute(&mut self, var: &VarKey, rhs: &Self) -> Option<()> {
        if let Some(coeff) = self.terms.remove(var) {
            self.add_scaled(rhs, coeff)?;
        }
        Some(())
    }

    fn coeff_gcd(&self) -> i128 {
        let mut g = 0i128;
        for &c in self.terms.values() {
            g = gcd_i128(g, c);
        }
        g
    }

    /// Normalize an inequality `self <= 0` by dividing by the GCD of variable coefficients and
    /// tightening the constant term via ceiling division: `sum(c_i / g) * v_i + ceil(c_0 / g) <= 0`.
    /// Returns `Some(true)` if tautology (`c_0 <= 0` with no vars), `Some(false)` if contradiction
    /// (`c_0 > 0` with no vars), or `None` if active constraint remains.
    fn normalize_ineq(&mut self) -> Option<bool> {
        if self.terms.is_empty() {
            return Some(self.constant <= 0);
        }
        let g = self.coeff_gcd();
        if g > 1 {
            for v in self.terms.values_mut() {
                *v /= g;
            }
            self.constant = div_ceil_i128(self.constant, g);
        }
        None
    }
}

/// Decidable integer linear constraint context (`omega`-lite).
#[derive(Debug, Clone, Default)]
pub struct OmegaContext {
    equalities: Vec<LinForm>,
    /// Each `LinForm` represents `form <= 0`.
    inequalities: Vec<LinForm>,
    next_aux: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SatState {
    Sat,
    Unsat,
    Unknown,
}

impl OmegaContext {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    fn fresh_aux(&mut self) -> VarKey {
        let id = self.next_aux;
        self.next_aux = self.next_aux.saturating_add(1);
        VarKey::Aux(id)
    }

    /// Assume `atom >= 0` (index / `fin<N>` / GPU thread index domain invariant).
    pub(crate) fn assume_non_negative(&mut self, atom: DimAtom) {
        self.assume_le(&AffineExpr::constant(0), &AffineExpr::atom(atom));
    }

    /// Assume `atom >= 1` (tensor dimension domain invariant: `checked_numel` rejects
    /// `d == 0` with "Tensor shape dimensions must be positive (> 0)", and slicing to an
    /// empty dimension is rejected too — so a 0-extent tensor is not representable).
    pub(crate) fn assume_positive(&mut self, atom: DimAtom) {
        self.assume_le(&AffineExpr::constant(1), &AffineExpr::atom(atom));
    }

    /// Assume `lhs == rhs`.
    pub(crate) fn assume_eq(&mut self, lhs: &AffineExpr, rhs: &AffineExpr) {
        if let Some(diff) = lhs.sub(rhs) {
            self.equalities.push(LinForm::from_affine(&diff));
        }
    }

    /// Assume `lhs <= rhs`, i.e., `lhs - rhs <= 0`.
    pub(crate) fn assume_le(&mut self, lhs: &AffineExpr, rhs: &AffineExpr) {
        if let Some(diff) = lhs.sub(rhs) {
            self.inequalities.push(LinForm::from_affine(&diff));
        }
    }

    /// Assume `lhs < rhs`, i.e., `lhs - rhs + 1 <= 0` (exact over $\mathbb{Z}$).
    pub(crate) fn assume_lt(&mut self, lhs: &AffineExpr, rhs: &AffineExpr) {
        if let Some(mut diff) = lhs.sub(rhs)
            && let Some(c) = diff.constant.checked_add(1)
        {
            diff.constant = c;
            self.inequalities.push(LinForm::from_affine(&diff));
        }
    }

    /// Check satisfiability of the current constraint conjunction over $\mathbb{Z}$.
    pub(crate) fn check_sat(&self) -> SolveResult {
        let mut fuel: usize = 512;
        match solve_system(
            self.equalities.clone(),
            self.inequalities.clone(),
            self.next_aux,
            &mut fuel,
        ) {
            SatState::Sat => SolveResult::True,
            SatState::Unsat => SolveResult::False,
            SatState::Unknown => SolveResult::Unknown,
        }
    }

    /// Decide whether this context entails `lhs == rhs` (`ctx |= lhs == rhs`).
    #[cfg(test)]
    pub(crate) fn entails_eq(&self, lhs: &AffineExpr, rhs: &AffineExpr) -> SolveResult {
        let mut c1 = self.clone();
        c1.assume_lt(lhs, rhs);
        let r1 = c1.check_sat();
        if r1 == SolveResult::True {
            return SolveResult::False;
        }
        let mut c2 = self.clone();
        c2.assume_lt(rhs, lhs);
        let r2 = c2.check_sat();
        if r2 == SolveResult::True {
            return SolveResult::False;
        }
        if r1 == SolveResult::False && r2 == SolveResult::False {
            SolveResult::True
        } else {
            SolveResult::Unknown
        }
    }

    /// Decide whether this context entails `lhs <= rhs` (`ctx |= lhs <= rhs`).
    pub(crate) fn entails_le(&self, lhs: &AffineExpr, rhs: &AffineExpr) -> SolveResult {
        let mut neg = self.clone();
        neg.assume_lt(rhs, lhs); // negation of lhs <= rhs is rhs < lhs
        match neg.check_sat() {
            SolveResult::False => SolveResult::True,
            SolveResult::True => SolveResult::False,
            SolveResult::Unknown => SolveResult::Unknown,
        }
    }

    /// Decide whether this context entails `lhs < rhs` (`ctx |= lhs < rhs`).
    pub(crate) fn entails_lt(&self, lhs: &AffineExpr, rhs: &AffineExpr) -> SolveResult {
        let mut neg = self.clone();
        neg.assume_le(rhs, lhs); // negation of lhs < rhs is rhs <= lhs
        match neg.check_sat() {
            SolveResult::False => SolveResult::True,
            SolveResult::True => SolveResult::False,
            SolveResult::Unknown => SolveResult::Unknown,
        }
    }

    /// Decide whether this context proves `0 <= idx < len` (used by tensor slice bounds,
    /// and upcoming `fin<N>` / GPU `kernel` shared-memory static bounds proofs).
    pub(crate) fn entails_in_bounds(&self, idx: &AffineExpr, len: &AffineExpr) -> SolveResult {
        let low = self.entails_le(&AffineExpr::constant(0), idx);
        let high = self.entails_lt(idx, len);
        match (low, high) {
            (SolveResult::True, SolveResult::True) => SolveResult::True,
            (SolveResult::False, _) | (_, SolveResult::False) => SolveResult::False,
            _ => SolveResult::Unknown,
        }
    }

    /// Reduce `expr` modulo eliminated unit equalities in `self.equalities`.
    #[cfg(test)]
    fn reduce_expr_by_equalities(&self, expr: &AffineExpr) -> Option<AffineExpr> {
        let mut eqs = self.equalities.clone();
        let mut target = LinForm::from_affine(expr);
        let mut next_aux = self.next_aux;
        let mut ineqs = Vec::new();
        let mut subst_log: Vec<(VarKey, LinForm)> = Vec::new();
        if eliminate_equalities_with_log(&mut eqs, &mut ineqs, &mut next_aux, Some(&mut subst_log))
            != SatState::Sat
        {
            return None;
        }
        for (var, rhs) in &subst_log {
            target.substitute(var, rhs)?;
        }
        let mut out_terms = BTreeMap::new();
        for (k, v) in target.terms {
            match k {
                VarKey::Atom(a) => {
                    out_terms.insert(a, v);
                }
                VarKey::Aux(_) => return None,
            }
        }
        Some(AffineExpr {
            constant: target.constant,
            terms: out_terms,
        })
    }
}

/// If `lhs == k * rhs` for an exact integer `k`, return `Some(k)`.
#[cfg(test)]
fn exact_affine_ratio(lhs: &AffineExpr, rhs: &AffineExpr) -> Option<i128> {
    if rhs.is_zero() {
        return None;
    }
    if lhs.is_zero() {
        return Some(0);
    }
    // Find pivot coefficient in `rhs` to determine candidate `k`.
    let k = if let Some((atom, &rc)) = rhs.terms.iter().next() {
        let lc = lhs.terms.get(atom).copied().unwrap_or(0);
        if lc % rc != 0 {
            return None;
        }
        lc / rc
    } else {
        if lhs.constant % rhs.constant != 0 {
            return None;
        }
        lhs.constant / rhs.constant
    };
    let scaled = rhs.scale(k)?;
    if &scaled == lhs { Some(k) } else { None }
}

/// Eliminate all equalities via integer Gaussian + Pugh unimodular modulus substitution,
/// substituting into `inequalities` and optionally recording eliminations in `subst_log`.
fn eliminate_equalities_with_log(
    equalities: &mut Vec<LinForm>,
    inequalities: &mut [LinForm],
    next_aux: &mut u32,
    mut subst_log: Option<&mut Vec<(VarKey, LinForm)>>,
) -> SatState {
    let mut steps = 0usize;
    while !equalities.is_empty() {
        steps += 1;
        if steps > 256 {
            return SatState::Unknown;
        }
        let mut eq = equalities.swap_remove(0);
        if eq.terms.is_empty() {
            if eq.constant != 0 {
                return SatState::Unsat;
            }
            continue;
        }
        let g = eq.coeff_gcd();
        if eq.constant % g != 0 {
            return SatState::Unsat;
        }
        if g > 1 {
            for v in eq.terms.values_mut() {
                *v /= g;
            }
            eq.constant /= g;
        }

        // Prefer eliminating Aux vars with unit coefficient first, then any unit-coefficient var.
        let unit_var = eq
            .terms
            .iter()
            .filter(|&(_, &c)| c == 1 || c == -1)
            .min_by_key(|(k, _)| match k {
                VarKey::Aux(_) => 0u8,
                VarKey::Atom(_) => 1u8,
            })
            .map(|(k, &c)| (k.clone(), c));

        if let Some((var, coeff)) = unit_var {
            // coeff * var + rest == 0  ==>  var = -coeff * rest
            eq.terms.remove(&var);
            let Some(rhs) = eq.scale(-coeff) else {
                return SatState::Unknown;
            };
            for other in equalities.iter_mut() {
                if other.substitute(&var, &rhs).is_none() {
                    return SatState::Unknown;
                }
            }
            for ineq in inequalities.iter_mut() {
                if ineq.substitute(&var, &rhs).is_none() {
                    return SatState::Unknown;
                }
            }
            if let Some(log) = subst_log.as_deref_mut() {
                log.push((var, rhs));
            }
            continue;
        }

        // No unit coefficient: apply Pugh's unimodular modulus substitution on the smallest |c_k|.
        let Some((min_var, min_coeff)) = eq
            .terms
            .iter()
            .min_by_key(|(_, c)| c.unsigned_abs())
            .map(|(k, &c)| (k.clone(), c))
        else {
            continue;
        };

        // Ensure positive pivot a_k >= 2.
        if min_coeff < 0 {
            let Some(flipped) = eq.scale(-1) else {
                return SatState::Unknown;
            };
            eq = flipped;
        }
        let a_k = eq.terms[&min_var];
        debug_assert!(a_k >= 2);

        let sigma = VarKey::Aux(*next_aux);
        *next_aux = next_aux.saturating_add(1);

        // x_k = sigma - sum_{j != k} q_j * x_j - q_c
        let mut xk_rhs = LinForm::zero();
        xk_rhs.terms.insert(sigma.clone(), 1);
        let q_c = div_nearest_i128(eq.constant, a_k);
        let r_c = eq.constant - a_k.saturating_mul(q_c);
        xk_rhs.constant = -q_c;

        let mut new_eq = LinForm::zero();
        new_eq.constant = r_c;
        new_eq.terms.insert(sigma, a_k);

        for (k, &a_j) in &eq.terms {
            if k == &min_var {
                continue;
            }
            let q_j = div_nearest_i128(a_j, a_k);
            let r_j = a_j - a_k.saturating_mul(q_j);
            if q_j != 0 {
                xk_rhs.terms.insert(k.clone(), -q_j);
            }
            if r_j != 0 {
                new_eq.terms.insert(k.clone(), r_j);
            }
        }

        for other in equalities.iter_mut() {
            if other.substitute(&min_var, &xk_rhs).is_none() {
                return SatState::Unknown;
            }
        }
        for ineq in inequalities.iter_mut() {
            if ineq.substitute(&min_var, &xk_rhs).is_none() {
                return SatState::Unknown;
            }
        }
        if let Some(log) = subst_log.as_deref_mut() {
            log.push((min_var, xk_rhs));
        }
        equalities.push(new_eq);
    }
    SatState::Sat
}

/// Core recursive Pugh Omega Test decision procedure over $\mathbb{Z}$.
fn solve_system(
    mut equalities: Vec<LinForm>,
    mut inequalities: Vec<LinForm>,
    mut next_aux: u32,
    fuel: &mut usize,
) -> SatState {
    loop {
        if *fuel == 0 {
            return SatState::Unknown;
        }
        *fuel -= 1;

        // Step 1: Eliminate all equalities exactly.
        match eliminate_equalities_with_log(&mut equalities, &mut inequalities, &mut next_aux, None)
        {
            SatState::Unsat => return SatState::Unsat,
            SatState::Unknown => return SatState::Unknown,
            SatState::Sat => {}
        }

        // Step 2: Normalize inequalities (GCD ceiling tightening + deduplication + anti-parallel check).
        let mut by_vec: BTreeMap<BTreeMap<VarKey, i128>, i128> = BTreeMap::new();
        for mut ineq in inequalities.drain(..) {
            match ineq.normalize_ineq() {
                Some(true) => continue,
                Some(false) => return SatState::Unsat,
                None => {}
            }
            by_vec
                .entry(ineq.terms)
                .and_modify(|c| {
                    if ineq.constant > *c {
                        *c = ineq.constant;
                    }
                })
                .or_insert(ineq.constant);
        }

        // Check anti-parallel pairs `e + c1 <= 0` and `-e + c2 <= 0`.
        let mut tightened_eq = false;
        let keys: Vec<BTreeMap<VarKey, i128>> = by_vec.keys().cloned().collect();
        for k in &keys {
            let neg_k: BTreeMap<VarKey, i128> = k.iter().map(|(vk, &c)| (vk.clone(), -c)).collect();
            if k < &neg_k
                && let (Some(&c1), Some(&c2)) = (by_vec.get(k), by_vec.get(&neg_k))
            {
                let Some(sum) = c1.checked_add(c2) else {
                    return SatState::Unknown;
                };
                if sum > 0 {
                    return SatState::Unsat;
                }
                if sum == 0 {
                    // Tight pair: `e + c1 == 0`!
                    equalities.push(LinForm {
                        constant: c1,
                        terms: k.clone(),
                    });
                    by_vec.remove(k);
                    by_vec.remove(&neg_k);
                    tightened_eq = true;
                }
            }
        }

        inequalities = by_vec
            .into_iter()
            .map(|(terms, constant)| LinForm { constant, terms })
            .collect();

        if tightened_eq {
            continue;
        }
        if inequalities.is_empty() {
            return SatState::Sat;
        }

        // Step 3: Pick a variable to eliminate by Fourier-Motzkin.
        let mut var_stats: BTreeMap<VarKey, (usize, usize, i128, i128)> = BTreeMap::new();
        for ineq in &inequalities {
            for (v, &c) in &ineq.terms {
                let entry = var_stats.entry(v.clone()).or_insert((0, 0, 0, 0));
                if c < 0 {
                    // Lower bound on v: (-c) * v >= rest
                    entry.0 += 1;
                    entry.2 = entry.2.max(-c);
                } else if c > 0 {
                    // Upper bound on v: c * v <= -rest
                    entry.1 += 1;
                    entry.3 = entry.3.max(c);
                }
            }
        }

        // Unbounded-one-side elimination: exact projection drops those constraints immediately.
        if let Some((unbounded_var, _)) = var_stats
            .iter()
            .find(|&(_, &(l, u, _, _))| l == 0 || u == 0)
        {
            let target = unbounded_var.clone();
            inequalities.retain(|ineq| !ineq.terms.contains_key(&target));
            continue;
        }

        // Choose variable: prefer exact (max_a == 1 || max_b == 1) with smallest l * u, then smallest cost.
        let Some((elim_var, (_, _, max_a, max_b))) =
            var_stats.into_iter().min_by_key(|&(_, (l, u, ma, mb))| {
                let exact_rank = if ma == 1 || mb == 1 { 0u8 } else { 1u8 };
                (exact_rank, l.saturating_mul(u), ma.saturating_mul(mb))
            })
        else {
            return SatState::Sat;
        };

        let mut rest: Vec<LinForm> = Vec::new();
        // Lower: a * v >= alpha  (stored as `(a, alpha)` where original was `-a * v + alpha <= 0`)
        let mut lowers: Vec<(i128, LinForm)> = Vec::new();
        // Upper: b * v <= beta   (stored as `(b, beta)` where original was `b * v - beta <= 0`)
        let mut uppers: Vec<(i128, LinForm)> = Vec::new();

        for mut ineq in inequalities {
            match ineq.terms.remove(&elim_var) {
                None => rest.push(ineq),
                Some(c) if c < 0 => {
                    // -a * v + alpha <= 0  <=>  a * v >= alpha
                    lowers.push((-c, ineq));
                }
                Some(c) => {
                    // b * v + orig_rest <= 0  <=>  b * v <= -orig_rest = beta
                    let Some(beta) = ineq.scale(-1) else {
                        return SatState::Unknown;
                    };
                    uppers.push((c, beta));
                }
            }
        }

        // Guard against combinatorial blowup in huge systems.
        if lowers.len().saturating_mul(uppers.len()) > 256 {
            return SatState::Unknown;
        }

        // Build Real Shadow: for each (a, alpha) and (b, beta): b * alpha - a * beta <= 0.
        let mut real_shadow = rest.clone();
        for (a, alpha) in &lowers {
            for (b, beta) in &uppers {
                let Some(mut comb) = alpha.scale(*b) else {
                    return SatState::Unknown;
                };
                if comb.add_scaled(beta, -*a).is_none() {
                    return SatState::Unknown;
                }
                real_shadow.push(comb);
            }
        }

        // Case A: Exact variable (all lower coeffs == 1 OR all upper coeffs == 1).
        if max_a == 1 || max_b == 1 {
            inequalities = real_shadow;
            continue;
        }

        // Case B: Non-exact variable (Pugh Real / Dark / Gray Shadow).
        let real_res = solve_system(Vec::new(), real_shadow, next_aux, fuel);
        if real_res != SatState::Sat {
            return real_res;
        }

        // Dark Shadow: b * alpha - a * beta + (a - 1) * (b - 1) <= 0.
        let mut dark_shadow = rest.clone();
        let mut dark_ok = true;
        for (a, alpha) in &lowers {
            for (b, beta) in &uppers {
                let Some(gap) = (a - 1).checked_mul(b - 1) else {
                    dark_ok = false;
                    break;
                };
                let Some(mut comb) = alpha.scale(*b) else {
                    dark_ok = false;
                    break;
                };
                if comb.add_scaled(beta, -*a).is_none() {
                    dark_ok = false;
                    break;
                }
                let Some(nc) = comb.constant.checked_add(gap) else {
                    dark_ok = false;
                    break;
                };
                comb.constant = nc;
                dark_shadow.push(comb);
            }
            if !dark_ok {
                break;
            }
        }
        if dark_ok && solve_system(Vec::new(), dark_shadow, next_aux, fuel) == SatState::Sat {
            return SatState::Sat;
        }

        // Gray Shadow: exact finite integer offset search for pairs with a >= 2 && b >= 2.
        // Reconstruct original inequalities involving `elim_var` to pass into each equality branch.
        let mut orig_ineqs = rest;
        for (a, alpha) in &lowers {
            let mut f = alpha.clone();
            f.terms.insert(elim_var.clone(), -*a);
            orig_ineqs.push(f);
        }
        for (b, beta) in &uppers {
            let Some(mut f) = beta.scale(-1) else {
                return SatState::Unknown;
            };
            f.terms.insert(elim_var.clone(), *b);
            orig_ineqs.push(f);
        }

        let mut any_unknown = false;
        for (a, alpha) in &lowers {
            if *a < 2 {
                continue;
            }
            for (b, _) in &uppers {
                if *b < 2 {
                    continue;
                }
                // 0 <= a * v - alpha <= floor((a * b - a - b) / b)
                let Some(ab) = a.checked_mul(*b) else {
                    return SatState::Unknown;
                };
                let max_t = (ab - *a - *b).div_euclid(*b);
                if max_t > 32 {
                    return SatState::Unknown;
                }
                for t in 0..=max_t {
                    // Equality: a * v - alpha - t == 0  <=>  -a * v + alpha + t == 0
                    let mut eq = alpha.clone();
                    let Some(nc) = eq.constant.checked_add(t) else {
                        return SatState::Unknown;
                    };
                    eq.constant = nc;
                    eq.terms.insert(elim_var.clone(), -*a);
                    match solve_system(vec![eq], orig_ineqs.clone(), next_aux, fuel) {
                        SatState::Sat => return SatState::Sat,
                        SatState::Unknown => any_unknown = true,
                        SatState::Unsat => {}
                    }
                }
            }
        }
        return if any_unknown {
            SatState::Unknown
        } else {
            SatState::Unsat
        };
    }
}

/// Build an [`OmegaContext`] seeded with positivity (`>= 1`) for every symbolic/meta atom
/// referenced in `dims`.
///
/// # Domain Invariant Cross-Reference
/// The `dim >= 1` invariant for all Mora tensor dimensions is enforced at runtime by:
/// - [`crate::runtime::value::tensor::checked_numel`] (`"Tensor shape dimensions must be positive (> 0)"`)
/// - [`crate::runtime::value::tensor::Tensor::slice_nd`] (`"Tensor slice produces empty dimension (size 0)"`)
///
/// Static symbolic slice/index proofs built on this context are a compile-time precision
/// enhancement (rejecting provably empty slices and provably out-of-bounds indices); accepted
/// symbolic indices remain guarded by runtime bounds checks in `Tensor::slice_nd`.
pub fn positive_dim_context(dims: &[&DimExpr]) -> OmegaContext {
    let mut ctx = OmegaContext::new();
    let mut seen = std::collections::HashSet::new();
    for d in dims {
        if let Some(aff) = AffineExpr::from_dim(d) {
            for atom in aff.terms.keys() {
                if seen.insert(atom.clone()) {
                    ctx.assume_positive(atom.clone());
                }
            }
        }
    }
    ctx
}

// ── 差分回归：求解器判定必须与穷举真值一致 ────────────────────────────────
//
// 这些用例把「求解器不得错判」变成 CI 门禁：随机生成小线性系统，与**精确真值**
// （单变量可解析为区间/单点）逐条对照。单变量用真值而不是搜索盒，避免「解落在盒外」
// 造成的假警报。

/// 维度整除推理（`d | expr`）：**只在测试内可达**。
///
/// 语言层目前没有「维度整除契约」的表达方式 —— 库无法声明「这个维度必须是那个维度的整数倍」，
/// 类型层也就无从把整除约束喂进来，因此这套能力暂时没有生产消费者。它收拢在这里（而不是以
/// 「生产可用」的名义零散挂在主 impl 上），等语言层有了维度整除契约的表达方式再接进生产路径。
#[cfg(test)]
impl OmegaContext {
    /// Assume `expr % divisor == 0` (`divisor | expr`).
    pub(crate) fn assume_divides(&mut self, divisor: i128, expr: &AffineExpr) {
        let d = divisor.saturating_abs();
        if d == 0 {
            self.equalities.push(LinForm::from_affine(expr));
            return;
        }
        if d == 1 {
            return;
        }
        let q = self.fresh_aux();
        let mut eq = LinForm::from_affine(expr);
        eq.terms.insert(q, -d);
        self.equalities.push(eq);
    }

    /// Decide whether this context proves `expr % divisor == 0` (`divisor | expr`).
    pub(crate) fn entails_divides(&self, divisor: i128, expr: &AffineExpr) -> SolveResult {
        let d = divisor.saturating_abs();
        if d == 0 {
            return self.entails_eq(expr, &AffineExpr::constant(0));
        }
        if d == 1 {
            return SolveResult::True;
        }
        if expr.div_exact(d).is_some() {
            return SolveResult::True;
        }
        if let Some(reduced) = self.reduce_expr_by_equalities(expr) {
            if reduced.div_exact(d).is_some() {
                return SolveResult::True;
            }
            if let Some(c) = reduced.as_constant() {
                return if c.rem_euclid(d) == 0 {
                    SolveResult::True
                } else {
                    SolveResult::False
                };
            }
        }
        if d <= 64 {
            let mut any_unknown = false;
            for r in 1..d {
                let Some(shifted) = expr.sub(&AffineExpr::constant(r)) else {
                    return SolveResult::Unknown;
                };
                let mut probe = self.clone();
                probe.assume_divides(d, &shifted);
                match probe.check_sat() {
                    SolveResult::True => return SolveResult::False,
                    SolveResult::Unknown => any_unknown = true,
                    SolveResult::False => {}
                }
            }
            return if any_unknown {
                SolveResult::Unknown
            } else {
                SolveResult::True
            };
        }
        SolveResult::Unknown
    }

    /// Decide `lhs % rhs == 0` (e.g. GQA `H % KV == 0`) where `rhs` may be constant or symbolic.
    pub(crate) fn entails_divides_expr(&self, lhs: &AffineExpr, rhs: &AffineExpr) -> SolveResult {
        let l = self
            .reduce_expr_by_equalities(lhs)
            .unwrap_or_else(|| lhs.clone());
        let r = self
            .reduce_expr_by_equalities(rhs)
            .unwrap_or_else(|| rhs.clone());
        if let Some(d) = r.as_constant() {
            if d == 0 {
                return SolveResult::False;
            }
            return self.entails_divides(d, &l);
        }
        if exact_affine_ratio(&l, &r).is_some() {
            return SolveResult::True;
        }
        if self.entails_lt(&AffineExpr::constant(0), &l) == SolveResult::True
            && self.entails_lt(&l, &r) == SolveResult::True
        {
            return SolveResult::False;
        }
        SolveResult::Unknown
    }
}

#[cfg(test)]
mod differential {
    use super::*;

    /// 约束种类。
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Kind {
        Eq,
        Le,
        Lt,
    }

    /// 确定性 LCG（避免引入外部依赖）。
    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    /// 单变量仿射式 `a * X + c`。
    fn unary(a: i128, c: i128) -> AffineExpr {
        let mut e = AffineExpr::constant(c);
        if a != 0 {
            e = e
                .add(
                    &AffineExpr::atom(DimAtom::Symbolic("X".into()))
                        .scale(a)
                        .unwrap(),
                )
                .unwrap();
        }
        e
    }

    fn floor_div(num: i128, den: i128) -> i128 {
        let q = num / den;
        let r = num % den;
        if r != 0 && ((r < 0) != (den < 0)) {
            q - 1
        } else {
            q
        }
    }

    fn ceil_div(num: i128, den: i128) -> i128 {
        -floor_div(-num, den)
    }

    /// 单变量系统的**精确**解集：`Some((lo, hi))` 表示闭区间（可为单点），`None` 表示空集。
    fn exact_unary_solutions(
        constraints: &[(Kind, AffineExpr, AffineExpr)],
    ) -> Option<(i128, i128)> {
        let mut lo = i128::MIN / 4;
        let mut hi = i128::MAX / 4;
        let mut point: Option<i128> = None;
        for (kind, lhs, rhs) in constraints {
            let Some(diff) = lhs.sub(rhs) else { continue };
            let a = *diff.terms.get(&DimAtom::Symbolic("X".into())).unwrap_or(&0);
            let mut c = diff.constant;
            if *kind == Kind::Lt {
                c += 1; // lhs < rhs  <=>  lhs - rhs <= -1
            }
            match kind {
                Kind::Eq => {
                    if a == 0 {
                        if c != 0 {
                            return None;
                        }
                    } else {
                        if c % a != 0 {
                            return None;
                        }
                        let v = -c / a;
                        match point {
                            Some(p) if p != v => return None,
                            _ => point = Some(v),
                        }
                    }
                }
                Kind::Le | Kind::Lt => {
                    if a > 0 {
                        hi = hi.min(floor_div(-c, a));
                    } else if a < 0 {
                        lo = lo.max(ceil_div(-c, a));
                    } else if c > 0 {
                        return None;
                    }
                }
            }
        }
        if let Some(p) = point {
            if p < lo || p > hi {
                return None;
            }
            return Some((p, p));
        }
        if lo > hi {
            return None;
        }
        Some((lo, hi))
    }

    /// 区间上 `a * v + c <= 0` 是否恒成立。
    fn holds_over(lhs: &AffineExpr, rhs: &AffineExpr, lo: i128, hi: i128) -> bool {
        let Some(diff) = lhs.sub(rhs) else {
            return true;
        };
        let a = *diff.terms.get(&DimAtom::Symbolic("X".into())).unwrap_or(&0);
        let c = diff.constant;
        if a > 0 {
            a.saturating_mul(hi).saturating_add(c) <= 0
        } else if a < 0 {
            a.saturating_mul(lo).saturating_add(c) <= 0
        } else {
            c <= 0
        }
    }

    #[test]
    fn check_sat_matches_exact_unary_truth() {
        let mut rng = Rng(0x2545F4914F6CDD1D);
        let mut mismatches: Vec<String> = Vec::new();
        for _ in 0..20_000 {
            let mut ctx = OmegaContext::new();
            let mut constraints: Vec<(Kind, AffineExpr, AffineExpr)> = Vec::new();
            for _ in 0..rng.next(3) {
                let lhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                let rhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                ctx.assume_eq(&lhs, &rhs);
                constraints.push((Kind::Eq, lhs, rhs));
            }
            for _ in 0..rng.next(3) {
                let lhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                let rhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                if rng.next(2) == 0 {
                    ctx.assume_lt(&lhs, &rhs);
                    constraints.push((Kind::Lt, lhs, rhs));
                } else {
                    ctx.assume_le(&lhs, &rhs);
                    constraints.push((Kind::Le, lhs, rhs));
                }
            }
            let truth = exact_unary_solutions(&constraints).is_some();
            let verdict = ctx.check_sat();
            if verdict == SolveResult::Unknown {
                continue;
            }
            if (verdict == SolveResult::True) != truth {
                mismatches.push(format!("solver={verdict:?} truth={truth} {constraints:?}"));
            }
        }
        assert!(
            mismatches.is_empty(),
            "check_sat 与精确真值不符 {} 例：\n{}",
            mismatches.len(),
            mismatches.join("\n")
        );
    }

    #[test]
    fn entails_le_matches_exact_unary_truth() {
        let mut rng = Rng(0x9E3779B97F4A7C15);
        let mut mismatches: Vec<String> = Vec::new();
        for _ in 0..20_000 {
            let mut ctx = OmegaContext::new();
            let mut constraints: Vec<(Kind, AffineExpr, AffineExpr)> = Vec::new();
            for _ in 0..rng.next(3) {
                let lhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                let rhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                ctx.assume_eq(&lhs, &rhs);
                constraints.push((Kind::Eq, lhs, rhs));
            }
            for _ in 0..rng.next(3) {
                let lhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                let rhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
                if rng.next(2) == 0 {
                    ctx.assume_lt(&lhs, &rhs);
                    constraints.push((Kind::Lt, lhs, rhs));
                } else {
                    ctx.assume_le(&lhs, &rhs);
                    constraints.push((Kind::Le, lhs, rhs));
                }
            }
            let q_lhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
            let q_rhs = unary((rng.next(7) as i128) - 3, (rng.next(7) as i128) - 3);
            let verdict = ctx.entails_le(&q_lhs, &q_rhs);
            if verdict == SolveResult::Unknown {
                continue;
            }
            let truth = match exact_unary_solutions(&constraints) {
                // 空集：任何蕴含都成立（vacuously true）。
                None => true,
                Some((lo, hi)) => holds_over(&q_lhs, &q_rhs, lo, hi),
            };
            if (verdict == SolveResult::True) != truth {
                mismatches.push(format!(
                    "entails_le={verdict:?} truth={truth} {constraints:?} | {q_lhs:?} <= {q_rhs:?}"
                ));
            }
        }
        assert!(
            mismatches.is_empty(),
            "entails_le 与精确真值不符 {} 例：\n{}",
            mismatches.len(),
            mismatches.join("\n")
        );
    }

    #[test]
    fn documented_claims_hold() {
        // 文件头宣称的能力：GCD 不可满足性判定、精确整除下降、蕴含判定。
        let two_x_eq_three = {
            let mut e = AffineExpr::constant(0);
            e = e
                .add(
                    &AffineExpr::atom(DimAtom::Symbolic("X".into()))
                        .scale(2)
                        .unwrap(),
                )
                .unwrap();
            e
        };
        let mut ctx = OmegaContext::new();
        ctx.assume_eq(&two_x_eq_three, &AffineExpr::constant(3));
        assert_eq!(ctx.check_sat(), SolveResult::False, "2X == 3 在 Z 上无解");

        let mut ctx = OmegaContext::new();
        ctx.assume_eq(&two_x_eq_three, &AffineExpr::constant(4));
        assert_eq!(ctx.check_sat(), SolveResult::True, "2X == 4 有解");

        let mut ctx = OmegaContext::new();
        ctx.assume_positive(DimAtom::Symbolic("X".into()));
        assert_eq!(
            ctx.entails_le(
                &AffineExpr::constant(0),
                &AffineExpr::atom(DimAtom::Symbolic("X".into()))
            ),
            SolveResult::True,
            "X >= 1 蕴含 X >= 0"
        );
        let mut ctx = OmegaContext::new();
        ctx.assume_positive(DimAtom::Symbolic("X".into()));
        assert_eq!(
            ctx.entails_le(
                &AffineExpr::constant(5),
                &AffineExpr::atom(DimAtom::Symbolic("X".into()))
            ),
            SolveResult::False,
            "X >= 1 不蕴含 X >= 5"
        );
    }
}
