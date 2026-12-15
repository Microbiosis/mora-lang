//! P6-3C: dimension guards carried by `where` clauses.

use crate::common::types::DimExpr;

/// Comparison operator in a dimension `where` predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhereCompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// One dimension predicate from a `where` clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WherePredicate {
    Compare {
        left: DimExpr,
        op: WhereCompareOp,
        right: DimExpr,
    },
    /// `dividend % divisor == 0`.
    Divides { dividend: DimExpr, divisor: DimExpr },
}

impl WherePredicate {
    pub fn display_text(&self) -> String {
        match self {
            Self::Compare { left, op, right } => {
                let op = match op {
                    WhereCompareOp::Eq => "==",
                    WhereCompareOp::Ne => "!=",
                    WhereCompareOp::Lt => "<",
                    WhereCompareOp::Le => "<=",
                    WhereCompareOp::Gt => ">",
                    WhereCompareOp::Ge => ">=",
                };
                format!("{left} {op} {right}")
            }
            Self::Divides { dividend, divisor } => format!("{dividend} % {divisor} == 0"),
        }
    }
}
