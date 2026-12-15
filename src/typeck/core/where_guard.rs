//! P6-3C: evaluation of declaration `where` dimension guards at instantiation sites.

use crate::common::omega::{AffineExpr, SolveResult, positive_dim_context};
use crate::hir::where_clause::{WhereCompareOp, WherePredicate};

use super::Checker;
use super::MethodSignature;
use super::infer::match_type_pattern;
use super::prelude::*;
use super::type_util::substitute_dim_params;

enum GuardOutcome {
    True,
    False,
    Unknown,
}

impl Checker<'_> {
    /// Check the `impl ... where` guard for a selected impl method against the
    /// concrete receiver/argument shapes at a call or operator site.
    pub(super) fn check_impl_where_guards(
        &mut self,
        signature: &MethodSignature,
        receiver: &Type,
        args: &[Type],
        span: Span,
    ) {
        let Type::Concrete { name, .. } = &signature.receiver_ty else {
            return;
        };
        let trait_name = signature.trait_name.as_deref().unwrap_or("_");
        let key = format!("impl:{trait_name}:{name}");
        if !self.where_predicates.contains_key(&key) {
            return;
        }
        let mut mapping = HashMap::new();
        let _ = match_type_pattern(&signature.receiver_ty, receiver, &mut mapping);
        for (param, arg) in signature.params.iter().zip(args) {
            let _ = match_type_pattern(param, arg, &mut mapping);
        }
        self.check_where_guards(&key, &mapping, span);
    }

    /// Check every `where` dimension guard registered for `key` under the generic
    /// argument mapping of a call/construction. Guards that cannot be decided from
    /// the mapping are left to the caller's own constraints (fail-open at this layer).
    pub(super) fn check_where_guards(
        &mut self,
        key: &str,
        mapping: &HashMap<String, Type>,
        span: Span,
    ) {
        let Some(predicates) = self.where_predicates.get(key).cloned() else {
            return;
        };
        for predicate in predicates {
            if matches!(
                eval_where_predicate(&predicate, mapping),
                GuardOutcome::False
            ) {
                self.push_hm_error(HmTypeError::UnsatisfiedDimConstraint {
                    constraint: predicate.display_text(),
                    context: format!("declaration `{key}` where guard is not satisfied"),
                    span: Some(span),
                });
            }
        }
    }
}

fn eval_where_predicate(
    predicate: &WherePredicate,
    mapping: &HashMap<String, Type>,
) -> GuardOutcome {
    match predicate {
        WherePredicate::Compare { left, op, right } => {
            let left = substitute_dim_params(left, mapping);
            let right = substitute_dim_params(right, mapping);
            let (Some(la), Some(ra)) = (AffineExpr::from_dim(&left), AffineExpr::from_dim(&right))
            else {
                return GuardOutcome::Unknown;
            };
            let ctx = positive_dim_context(&[&left, &right]);
            let (left_lt_right, left_le_right, right_le_left, right_lt_left, equal) = (
                ctx.entails_lt(&la, &ra),
                ctx.entails_le(&la, &ra),
                ctx.entails_le(&ra, &la),
                ctx.entails_lt(&ra, &la),
                ctx.entails_eq(&la, &ra),
            );
            match op {
                WhereCompareOp::Eq => {
                    if equal == SolveResult::True {
                        GuardOutcome::True
                    } else if left_lt_right == SolveResult::True
                        || right_lt_left == SolveResult::True
                    {
                        GuardOutcome::False
                    } else {
                        GuardOutcome::Unknown
                    }
                }
                WhereCompareOp::Ne => {
                    if equal == SolveResult::True {
                        GuardOutcome::False
                    } else if left_lt_right == SolveResult::True
                        || right_lt_left == SolveResult::True
                    {
                        GuardOutcome::True
                    } else {
                        GuardOutcome::Unknown
                    }
                }
                WhereCompareOp::Lt => compare_outcome(left_lt_right, right_le_left),
                WhereCompareOp::Le => compare_outcome(left_le_right, right_lt_left),
                WhereCompareOp::Gt => compare_outcome(right_lt_left, left_le_right),
                WhereCompareOp::Ge => compare_outcome(right_le_left, left_lt_right),
            }
        }
        WherePredicate::Divides { dividend, divisor } => {
            let dividend = substitute_dim_params(dividend, mapping);
            let divisor = substitute_dim_params(divisor, mapping);
            let (Some(lhs), Some(rhs)) = (
                AffineExpr::from_dim(&dividend),
                AffineExpr::from_dim(&divisor),
            ) else {
                return GuardOutcome::Unknown;
            };
            let ctx = positive_dim_context(&[&dividend, &divisor]);
            match ctx.entails_divides_expr(&lhs, &rhs) {
                SolveResult::True => GuardOutcome::True,
                SolveResult::False => GuardOutcome::False,
                SolveResult::Unknown => GuardOutcome::Unknown,
            }
        }
    }
}

fn compare_outcome(entailed: SolveResult, negated: SolveResult) -> GuardOutcome {
    if entailed == SolveResult::True {
        GuardOutcome::True
    } else if negated == SolveResult::True {
        GuardOutcome::False
    } else {
        GuardOutcome::Unknown
    }
}
