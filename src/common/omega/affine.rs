//! 仿射规范形：`AffineExpr` = `constant + sum(coeff * atom)`，以及它依赖的整数辅助。
//!
//! 原 `src/common/omega.rs` 按职责拆出；本文件只关心「线性组合」这一层，
//! 单项式积见 `monomial.rs`，维度等价见 `dims.rs`，Presburger 求解器见 `solver.rs`。

use std::collections::BTreeMap;
use std::fmt;

use crate::common::types::{DimExpr, DimOp};

/// Atomic dimension variable inside an affine or monomial expression.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum DimAtom {
    /// Named symbolic dimension / const-generic parameter (e.g. `B`, `S1`, `H`, `DH`).
    Symbolic(String),
    /// HM unification dimension meta-variable (`DimExpr::Var(id)`).
    Meta(u32),
}

impl fmt::Display for DimAtom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Symbolic(s) => write!(f, "{s}"),
            Self::Meta(id) => write!(f, "_d{id}"),
        }
    }
}

/// Exact integer GCD (always non-negative).
pub(crate) fn gcd_i128(mut a: i128, mut b: i128) -> i128 {
    a = a.saturating_abs();
    b = b.saturating_abs();
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Exact integer ceiling division `ceil(num / den)` for `den > 0`.
pub(crate) fn div_ceil_i128(num: i128, den: i128) -> i128 {
    debug_assert!(den > 0);
    let q = num / den;
    let r = num % den;
    if r > 0 { q + 1 } else { q }
}

/// Balanced (nearest-integer) quotient `q` such that `|num - den * q| <= den / 2` for `den > 0`.
pub(crate) fn div_nearest_i128(num: i128, den: i128) -> i128 {
    debug_assert!(den > 0);
    let q = num.div_euclid(den);
    let r = num.rem_euclid(den);
    if r.saturating_mul(2) > den { q + 1 } else { q }
}

/// Canonical affine integer expression: `constant + sum(coeff * atom)`.
/// Zero-coefficient terms are never stored in `terms`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct AffineExpr {
    pub(crate) constant: i128,
    pub(crate) terms: BTreeMap<DimAtom, i128>,
}

impl AffineExpr {
    pub(crate) fn constant(c: i128) -> Self {
        Self {
            constant: c,
            terms: BTreeMap::new(),
        }
    }

    pub(crate) fn atom(atom: DimAtom) -> Self {
        let mut terms = BTreeMap::new();
        terms.insert(atom, 1);
        Self { constant: 0, terms }
    }

    #[cfg(test)]
    pub(crate) fn symbolic(name: impl Into<String>) -> Self {
        Self::atom(DimAtom::Symbolic(name.into()))
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.constant == 0 && self.terms.is_empty()
    }

    pub(crate) fn as_constant(&self) -> Option<i128> {
        if self.terms.is_empty() {
            Some(self.constant)
        } else {
            None
        }
    }

    pub(crate) fn add(&self, other: &Self) -> Option<Self> {
        let constant = self.constant.checked_add(other.constant)?;
        let mut terms = self.terms.clone();
        for (k, &v) in &other.terms {
            let next = terms.get(k).copied().unwrap_or(0).checked_add(v)?;
            if next == 0 {
                terms.remove(k);
            } else {
                terms.insert(k.clone(), next);
            }
        }
        Some(Self { constant, terms })
    }

    pub(crate) fn sub(&self, other: &Self) -> Option<Self> {
        let neg = other.scale(-1)?;
        self.add(&neg)
    }

    pub(crate) fn scale(&self, factor: i128) -> Option<Self> {
        if factor == 0 {
            return Some(Self::constant(0));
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

    /// Exact division of every coefficient and constant by `divisor != 0`.
    pub(crate) fn div_exact(&self, divisor: i128) -> Option<Self> {
        if divisor == 0 || self.constant % divisor != 0 {
            return None;
        }
        let mut terms = BTreeMap::new();
        for (k, &v) in &self.terms {
            if v % divisor != 0 {
                return None;
            }
            let nv = v / divisor;
            if nv != 0 {
                terms.insert(k.clone(), nv);
            }
        }
        Some(Self {
            constant: self.constant / divisor,
            terms,
        })
    }

    /// Factor out the positive GCD of all coefficients and the constant, returning `(gcd, primitive)`.
    /// Also canonicalizes the leading non-zero term sign to positive if possible.
    pub(crate) fn factor_content(&self) -> (i128, Self) {
        let mut g = self.constant.saturating_abs();
        for &v in self.terms.values() {
            g = gcd_i128(g, v);
        }
        if g <= 1 {
            return (1, self.clone());
        }
        let prim = self
            .div_exact(g)
            .expect("div_exact by content GCD cannot fail");
        (g, prim)
    }

    /// Convert a [`DimExpr`] into a canonical [`AffineExpr`] when it is linear.
    /// Returns `None` for `"_"` wildcards, variable-times-variable products, or non-exact divisions.
    pub(crate) fn from_dim(dim: &DimExpr) -> Option<Self> {
        match dim {
            DimExpr::Known(n) => Some(Self::constant(*n as i128)),
            DimExpr::Symbolic(s) if s == "_" => None,
            DimExpr::Symbolic(s) => Some(Self::atom(DimAtom::Symbolic(s.clone()))),
            DimExpr::Var(id) => Some(Self::atom(DimAtom::Meta(*id))),
            DimExpr::BinOp(op, lhs, rhs) => {
                let l = Self::from_dim(lhs)?;
                let r = Self::from_dim(rhs)?;
                match op {
                    DimOp::Add => l.add(&r),
                    DimOp::Sub => l.sub(&r),
                    DimOp::Mul => {
                        if let Some(c) = l.as_constant() {
                            r.scale(c)
                        } else if let Some(c) = r.as_constant() {
                            l.scale(c)
                        } else {
                            None
                        }
                    }
                    DimOp::Div => {
                        let d = r.as_constant()?;
                        if d <= 0 {
                            return None;
                        }
                        l.div_exact(d)
                    }
                }
            }
        }
    }

    /// Convert this canonical [`AffineExpr`] back into a deterministic [`DimExpr`].
    /// Returns `None` only if the expression is a negative constant (cannot be represented as `usize`).
    pub(crate) fn to_dim_expr(&self) -> Option<DimExpr> {
        let mut pos_parts: Vec<DimExpr> = Vec::new();
        let mut neg_parts: Vec<DimExpr> = Vec::new();

        for (atom, &coeff) in &self.terms {
            let base = match atom {
                DimAtom::Symbolic(s) => DimExpr::Symbolic(s.clone()),
                DimAtom::Meta(id) => DimExpr::Var(*id),
            };
            let mag = coeff.unsigned_abs();
            let mag_usize = usize::try_from(mag).ok()?;
            let term = if mag_usize == 1 {
                base
            } else {
                DimExpr::BinOp(
                    DimOp::Mul,
                    Box::new(base),
                    Box::new(DimExpr::Known(mag_usize)),
                )
            };
            if coeff > 0 {
                pos_parts.push(term);
            } else {
                neg_parts.push(term);
            }
        }

        if self.constant > 0 {
            let c = usize::try_from(self.constant).ok()?;
            pos_parts.push(DimExpr::Known(c));
        } else if self.constant < 0 {
            let c = usize::try_from(self.constant.unsigned_abs()).ok()?;
            neg_parts.push(DimExpr::Known(c));
        }

        if pos_parts.is_empty() {
            if neg_parts.is_empty() {
                return Some(DimExpr::Known(0));
            }
            return None;
        }

        let mut acc = pos_parts.remove(0);
        for p in pos_parts {
            acc = DimExpr::BinOp(DimOp::Add, Box::new(acc), Box::new(p));
        }
        for n in neg_parts {
            acc = DimExpr::BinOp(DimOp::Sub, Box::new(acc), Box::new(n));
        }
        Some(acc)
    }
}

impl fmt::Display for AffineExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (atom, &coeff) in &self.terms {
            if !first {
                if coeff >= 0 {
                    write!(f, " + ")?;
                } else {
                    write!(f, " - ")?;
                }
            } else if coeff < 0 {
                write!(f, "-")?;
            }
            let abs = coeff.unsigned_abs();
            if abs == 1 {
                write!(f, "{atom}")?;
            } else {
                write!(f, "{abs} * {atom}")?;
            }
            first = false;
        }
        if self.constant != 0 || first {
            if !first {
                if self.constant > 0 {
                    write!(f, " + {}", self.constant)?;
                } else {
                    write!(f, " - {}", self.constant.unsigned_abs())?;
                }
            } else {
                write!(f, "{}", self.constant)?;
            }
        }
        Ok(())
    }
}
