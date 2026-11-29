//! DimExpr 的维度表达式算法：规范化 / 叶变换 / 变量收集 / 兼容判定 / 显示。

use crate::common::types::{DimExpr, TypeVarId};

impl DimExpr {
    /// Algebraically normalize and constant-fold linear/monomial dimension expressions via `omega`.
    pub(crate) fn simplify(&self) -> DimExpr {
        crate::common::omega::canonicalize_dim(self)
    }

    /// Recursively transform every leaf (`Known` / `Symbolic` / `Var`) and simplify.
    pub(crate) fn map_leaves(&self, f: &mut impl FnMut(&DimExpr) -> DimExpr) -> DimExpr {
        match self {
            DimExpr::Known(_) | DimExpr::Symbolic(_) | DimExpr::Var(_) => f(self),
            DimExpr::BinOp(op, lhs, rhs) => DimExpr::BinOp(
                *op,
                Box::new(lhs.map_leaves(f)),
                Box::new(rhs.map_leaves(f)),
            )
            .simplify(),
        }
    }

    /// Collect all meta/symbolic dimension variables referenced inside this expression.
    pub(crate) fn collect_vars(&self, out: &mut Vec<TypeVarId>) {
        match self {
            DimExpr::Known(_) => {}
            DimExpr::Var(id) => out.push(TypeVarId::Meta(*id)),
            DimExpr::Symbolic(sym) if sym != "_" => out.push(TypeVarId::Rigid(sym.clone())),
            DimExpr::Symbolic(_) => {}
            DimExpr::BinOp(_, lhs, rhs) => {
                lhs.collect_vars(out);
                rhs.collect_vars(out);
            }
        }
    }

    /// Return true if meta variable `id` occurs anywhere inside this expression.
    pub(crate) fn contains_var(&self, id: u32) -> bool {
        match self {
            DimExpr::Var(v) => *v == id,
            DimExpr::Known(_) | DimExpr::Symbolic(_) => false,
            DimExpr::BinOp(_, l, r) => l.contains_var(id) || r.contains_var(id),
        }
    }

    pub fn compatible_with(&self, other: &DimExpr) -> bool {
        let a = self.simplify();
        let b = other.simplify();
        if crate::common::omega::dims_equiv(&a, &b) {
            return true;
        }
        match (&a, &b) {
            (DimExpr::Known(x), DimExpr::Known(y)) => x == y,
            (DimExpr::Var(_), _) | (_, DimExpr::Var(_)) => true,
            (DimExpr::Symbolic(s), _) | (_, DimExpr::Symbolic(s)) if s == "_" => true,
            (DimExpr::Symbolic(x), DimExpr::Symbolic(y)) => x == y,
            (DimExpr::BinOp(op1, l1, r1), DimExpr::BinOp(op2, l2, r2)) => {
                op1 == op2 && l1.compatible_with(l2) && r1.compatible_with(r2)
            }
            _ => false,
        }
    }
}

impl std::fmt::Display for DimExpr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DimExpr::Known(n) => write!(f, "{n}"),
            DimExpr::Symbolic(s) => write!(f, "{s}"),
            DimExpr::Var(id) => write!(f, "_d{id}"),
            DimExpr::BinOp(op, l, r) => write!(f, "({l} {op} {r})"),
        }
    }
}
