//! 交换单项式积：`MonomialProduct` = `coeff * prod(factor ^ exp)`，以及 `reshape` 体积守恒检查。

use std::collections::BTreeMap;
use std::fmt;

use crate::common::types::{DimExpr, DimOp};

use super::affine::{AffineExpr, DimAtom, gcd_i128};

/// Primitive multiplicative factor in a [`MonomialProduct`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum MonoFactor {
    Affine(AffineExpr),
    Opaque(String),
}

/// Canonical commutative monomial product: `coeff * prod(factor ^ exp)`.
/// Used for multiplicative dimension equivalence (`H * DH == DH * H`) and static `reshape`
/// volume conservation (`[B, S, H * DH] == [B, S, H, DH]`, `[B, 2 * S, D] == [B, S, 2 * D]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonomialProduct {
    pub(crate) coeff: i128,
    pub(crate) factors: BTreeMap<MonoFactor, u32>,
    pub(crate) has_wildcard: bool,
    pub(crate) has_opaque: bool,
}

impl MonomialProduct {
    fn one() -> Self {
        Self {
            coeff: 1,
            factors: BTreeMap::new(),
            has_wildcard: false,
            has_opaque: false,
        }
    }

    fn zero() -> Self {
        Self {
            coeff: 0,
            factors: BTreeMap::new(),
            has_wildcard: false,
            has_opaque: false,
        }
    }

    fn multiply_dim(&mut self, dim: &DimExpr) {
        if self.coeff == 0 {
            return;
        }
        match dim {
            DimExpr::Known(0) => {
                *self = Self::zero();
            }
            DimExpr::Known(n) => {
                if let Some(c) = self.coeff.checked_mul(*n as i128) {
                    self.coeff = c;
                } else {
                    self.has_opaque = true;
                }
            }
            DimExpr::Symbolic(s) if s == "_" => {
                self.has_wildcard = true;
            }
            DimExpr::BinOp(DimOp::Mul, lhs, rhs) => {
                self.multiply_dim(lhs);
                self.multiply_dim(rhs);
            }
            other => {
                if let Some(aff) = AffineExpr::from_dim(other) {
                    if let Some(c) = aff.as_constant() {
                        if c == 0 {
                            *self = Self::zero();
                        } else if let Some(nc) = self.coeff.checked_mul(c) {
                            self.coeff = nc;
                        } else {
                            self.has_opaque = true;
                        }
                    } else {
                        let (g, prim) = aff.factor_content();
                        if let Some(nc) = self.coeff.checked_mul(g) {
                            self.coeff = nc;
                            *self.factors.entry(MonoFactor::Affine(prim)).or_insert(0) += 1;
                        } else {
                            self.has_opaque = true;
                        }
                    }
                } else {
                    self.has_opaque = true;
                    *self
                        .factors
                        .entry(MonoFactor::Opaque(other.to_string()))
                        .or_insert(0) += 1;
                }
            }
        }
    }

    pub(crate) fn from_dim(dim: &DimExpr) -> Self {
        let mut p = Self::one();
        p.multiply_dim(dim);
        p
    }

    pub fn from_shape(dims: &[DimExpr]) -> Self {
        let mut p = Self::one();
        for d in dims {
            p.multiply_dim(d);
        }
        p
    }

    pub(crate) fn contains_meta_var(&self) -> bool {
        self.factors.keys().any(|f| match f {
            MonoFactor::Affine(a) => a.terms.keys().any(|k| matches!(k, DimAtom::Meta(_))),
            MonoFactor::Opaque(_) => false,
        })
    }

    pub(crate) fn to_dim_expr(&self) -> Option<DimExpr> {
        if self.has_wildcard || self.has_opaque || self.coeff < 0 {
            return None;
        }
        if self.coeff == 0 {
            return Some(DimExpr::Known(0));
        }
        let mut parts: Vec<DimExpr> = Vec::new();
        for (factor, &exp) in &self.factors {
            let MonoFactor::Affine(aff) = factor else {
                return None;
            };
            let d = aff.to_dim_expr()?;
            for _ in 0..exp {
                parts.push(d.clone());
            }
        }
        if self.coeff > 1 || parts.is_empty() {
            let c = usize::try_from(self.coeff).ok()?;
            parts.push(DimExpr::Known(c));
        }
        let mut acc = parts.remove(0);
        for p in parts {
            acc = DimExpr::BinOp(DimOp::Mul, Box::new(acc), Box::new(p));
        }
        Some(acc)
    }

    /// Cancel common positive factors between `self` and `other`, returning `(lhs_rem, rhs_rem)`.
    pub(crate) fn cancel_common(&self, other: &Self) -> (Self, Self) {
        let g = gcd_i128(self.coeff, other.coeff).max(1);
        let mut l = Self {
            coeff: self.coeff / g,
            factors: self.factors.clone(),
            has_wildcard: self.has_wildcard,
            has_opaque: self.has_opaque,
        };
        let mut r = Self {
            coeff: other.coeff / g,
            factors: other.factors.clone(),
            has_wildcard: other.has_wildcard,
            has_opaque: other.has_opaque,
        };
        let keys: Vec<MonoFactor> = l.factors.keys().cloned().collect();
        for k in keys {
            if let (Some(&el), Some(&er)) = (l.factors.get(&k), r.factors.get(&k)) {
                let common = el.min(er);
                if el == common {
                    l.factors.remove(&k);
                } else {
                    l.factors.insert(k.clone(), el - common);
                }
                if er == common {
                    r.factors.remove(&k);
                } else {
                    r.factors.insert(k, er - common);
                }
            }
        }
        (l, r)
    }
}

impl fmt::Display for MonomialProduct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = Vec::new();
        if self.coeff != 1 || self.factors.is_empty() {
            parts.push(self.coeff.to_string());
        }
        for (factor, &exp) in &self.factors {
            let s = match factor {
                MonoFactor::Affine(a) => {
                    if a.terms.len() > 1 || (a.terms.len() == 1 && a.constant != 0) {
                        format!("({a})")
                    } else {
                        a.to_string()
                    }
                }
                MonoFactor::Opaque(s) => s.clone(),
            };
            for _ in 0..exp {
                parts.push(s.clone());
            }
        }
        write!(f, "{}", parts.join(" * "))
    }
}

/// Result of checking static `reshape` volume conservation $\prod d_i = \prod d'_j$.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeCheck {
    /// Volumes are algebraically proven equal.
    Equal,
    /// Volumes are provably unequal (after cancelling common positive factors, e.g. `4 != 3` or `12 != 15`).
    ProvablyUnequal {
        lhs_residual: String,
        rhs_residual: String,
    },
    /// Free unrelated symbols or wildcards prevent proving equality or inequality.
    Unknown,
}

/// Check whether two ranked tensor shapes have equal total element count $\prod d_i = \prod d'_j$.
pub fn check_reshape_volume(cur_dims: &[DimExpr], target_dims: &[DimExpr]) -> VolumeCheck {
    let lhs = MonomialProduct::from_shape(cur_dims);
    let rhs = MonomialProduct::from_shape(target_dims);
    if lhs.has_wildcard || rhs.has_wildcard {
        return VolumeCheck::Unknown;
    }
    if lhs.coeff == rhs.coeff && lhs.factors == rhs.factors {
        return VolumeCheck::Equal;
    }
    if lhs.has_opaque || rhs.has_opaque || lhs.contains_meta_var() || rhs.contains_meta_var() {
        return VolumeCheck::Unknown;
    }
    let (l_rem, r_rem) = lhs.cancel_common(&rhs);
    if l_rem.coeff == r_rem.coeff && l_rem.factors == r_rem.factors {
        return VolumeCheck::Equal;
    }
    // After cancelling all common positive symbolic factors:
    // - If neither side has remaining symbolic factors, `l_rem.coeff != r_rem.coeff` proves inequality
    //   (e.g. `[B, S, 4 * D]` vs `[B, S, 3 * D]` -> `4 != 3`, or `[2, 6]` vs `[3, 5]` -> `12 != 15`).
    // - If one side is `1` and the other has a constant >= 2 times positive factors (e.g. `[B, S]` vs
    //   `[B, S * 2]`), since all tensor dimensions >= 1, `1 < 2 * ...` is provably unequal!
    let l_pure_const = l_rem.factors.is_empty();
    let r_pure_const = r_rem.factors.is_empty();
    if l_pure_const && r_pure_const {
        return VolumeCheck::ProvablyUnequal {
            lhs_residual: l_rem.to_string(),
            rhs_residual: r_rem.to_string(),
        };
    }
    if l_pure_const && l_rem.coeff == 1 && r_rem.coeff >= 2 && all_factors_positive(&r_rem) {
        return VolumeCheck::ProvablyUnequal {
            lhs_residual: l_rem.to_string(),
            rhs_residual: r_rem.to_string(),
        };
    }
    if r_pure_const && r_rem.coeff == 1 && l_rem.coeff >= 2 && all_factors_positive(&l_rem) {
        return VolumeCheck::ProvablyUnequal {
            lhs_residual: l_rem.to_string(),
            rhs_residual: r_rem.to_string(),
        };
    }
    VolumeCheck::Unknown
}

/// True if every factor in `p` is guaranteed >= 1 when all symbolic dimensions are >= 1.
fn all_factors_positive(p: &MonomialProduct) -> bool {
    p.factors.keys().all(|f| match f {
        MonoFactor::Affine(a) => a.constant >= 0 && a.terms.values().all(|&c| c > 0),
        MonoFactor::Opaque(_) => false,
    })
}
