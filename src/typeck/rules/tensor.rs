//! Tensor/DType/Shape/Device domain owner and lowering-evidence boundary.
//!
//! Shape algebra remains in `typeck::tensor_rules` as required by the accepted
//! runtime/value-shape decision. This module is the only public domain entrypoint:
//! it re-exports those rules, emits typed lowering plans from checked witnesses,
//! and validates the evidence consumed by MIR lowering.

use crate::common::results::{TensorLoweringOperation, TensorLoweringPlan, TensorWitness};
use crate::common::types::Type;
use crate::hir::{HirCallee, HirExpr, HirExprKind, TypeckResults};

pub use crate::typeck::tensor_rules::{
    ArithmeticContext, CallArg, MethodArg, MethodOutcome, RuleConstraint, RuleOutcome,
    RuleViolation, SliceAxisRule, StaticValue, TensorRule, binary_numeric_type,
    bool_dtype_violation, device_equality, device_merge, dtype_equality, dtype_is_bool,
    is_known_tensor_assoc, matmul_type, promote_list_elem, promote_numeric, tensor_assoc_type,
    tensor_assoc_violation, tensor_binary_rule, tensor_cat_rule, tensor_embedding_rule,
    tensor_matmul_rule, tensor_method_rule, tensor_rope_rule, tensor_slice_rule,
};
pub(crate) use crate::typeck::tensor_rules::{
    list_binary_broadcast, list_matmul_operand, shape_violation,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TensorEvidenceError {
    WitnessOnNonTensor,
    WitnessMismatch,
    PlanResultMismatch,
    PlanOperationMismatch,
    MissingOperandType(&'static str),
    RuleMismatch(String),
    RuleResultMismatch { checked: String, ruled: String },
    NoApplicableBinaryRule,
}

impl std::fmt::Display for TensorEvidenceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WitnessOnNonTensor => {
                formatter.write_str("tensor witness is attached to a non-tensor expression type")
            }
            Self::WitnessMismatch => formatter
                .write_str("tensor witness metadata does not match the checked tensor type"),
            Self::PlanResultMismatch => {
                formatter.write_str("tensor lowering plan result does not match its tensor witness")
            }
            Self::PlanOperationMismatch => formatter
                .write_str("tensor lowering plan operation does not match the HIR expression"),
            Self::MissingOperandType(side) => {
                write!(formatter, "tensor binary {side} operand type is missing")
            }
            Self::RuleMismatch(message) => formatter.write_str(message),
            Self::RuleResultMismatch { checked, ruled } => write!(
                formatter,
                "tensor lowering plan result '{checked}' does not match rule result '{ruled}'"
            ),
            Self::NoApplicableBinaryRule => {
                formatter.write_str("tensor lowering plan has no applicable binary rule")
            }
        }
    }
}

fn lowering_operation(expr: &HirExpr) -> TensorLoweringOperation {
    match &expr.kind {
        HirExprKind::Binary { op, .. } => TensorLoweringOperation::Binary { op: *op },
        HirExprKind::MethodCall { method, .. } => TensorLoweringOperation::Method {
            method: method.clone(),
        },
        HirExprKind::Call {
            callee: HirCallee::Method(_, method),
            ..
        } => TensorLoweringOperation::Method {
            method: method.clone(),
        },
        HirExprKind::TensorSlice { .. } => TensorLoweringOperation::Slice,
        _ => TensorLoweringOperation::Value,
    }
}

/// Emit the typed lowering plan for one tensor-valued expression.
///
/// The plan is derived only from the checked expression type, its tensor witness,
/// and the HIR operation already accepted by inference. It never reconstructs
/// dtype, shape, or device from source syntax.
pub(crate) fn emit_lowering_plan(expr: &HirExpr, results: &mut TypeckResults) {
    let Some(ty) = results.expr_type(expr.id()) else {
        return;
    };
    if !matches!(ty, Type::Tensor { .. }) {
        return;
    }
    let Some(witness) = results.tensor_witness(expr.id()) else {
        return;
    };
    let operation = lowering_operation(expr);
    let _ = results.insert_tensor_lowering_plan(
        expr.id(),
        TensorLoweringPlan {
            operation,
            result: witness.clone(),
        },
    );
}

/// Validate tensor metadata against the checked expression type.
pub(crate) fn validate_tensor_witness(
    ty: &Type,
    witness: &TensorWitness,
) -> Result<(), TensorEvidenceError> {
    let Type::Tensor {
        dtype,
        shape,
        device,
    } = ty
    else {
        return Err(TensorEvidenceError::WitnessOnNonTensor);
    };
    if &witness.dtype != dtype.as_ref() || &witness.shape != shape || &witness.device != device {
        return Err(TensorEvidenceError::WitnessMismatch);
    }
    Ok(())
}

/// Validate a lowering plan against its HIR operation, witness, and solved type.
pub(crate) fn validate_lowering_plan(
    expr: &HirExpr,
    ty: &Type,
    witness: &TensorWitness,
    plan: &TensorLoweringPlan,
    results: &TypeckResults,
) -> Result<(), TensorEvidenceError> {
    validate_tensor_witness(ty, witness)?;
    if &plan.result != witness {
        return Err(TensorEvidenceError::PlanResultMismatch);
    }
    if plan.operation != lowering_operation(expr) {
        return Err(TensorEvidenceError::PlanOperationMismatch);
    }

    if let HirExprKind::Binary { left, op, right } = &expr.kind {
        let left_ty = results
            .expr_type(left.id())
            .ok_or(TensorEvidenceError::MissingOperandType("left"))?;
        let right_ty = results
            .expr_type(right.id())
            .ok_or(TensorEvidenceError::MissingOperandType("right"))?;
        let outcome = if *op == crate::common::BinaryOp::MatMul {
            tensor_matmul_rule(left_ty, right_ty)
        } else {
            tensor_binary_rule(left_ty, right_ty)
        };
        match outcome {
            RuleOutcome::Mismatch(violation) => {
                return Err(TensorEvidenceError::RuleMismatch(
                    violation.into_type_error(expr.span.span).to_string(),
                ));
            }
            RuleOutcome::StaticallyKnown(actual) if &actual != ty => {
                return Err(TensorEvidenceError::RuleResultMismatch {
                    checked: ty.name(),
                    ruled: actual.name(),
                });
            }
            RuleOutcome::NotApplicable => {
                return Err(TensorEvidenceError::NoApplicableBinaryRule);
            }
            RuleOutcome::StaticallyKnown(_) | RuleOutcome::Constrained(_) => {}
        }
    }
    Ok(())
}
