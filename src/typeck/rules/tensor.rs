//! Tensor/DType/Shape/Device domain owner and lowering-evidence boundary.
//!
//! Shape algebra remains in `typeck::tensor_rules` as required by the accepted
//! runtime/value-shape decision. This module is the only public domain entrypoint:
//! it re-exports those rules, emits typed lowering plans from checked witnesses,
//! and validates the evidence consumed by MIR lowering.

use crate::common::results::{
    TensorEvidenceError, TensorLoweringOperation, TensorLoweringPlan, TensorWitness,
    validate_tensor_lowering_plan,
};
use crate::common::types::{Type, TypeId};
use crate::hir::results::TypeckResults;
use crate::hir::{HirCallee, HirExpr, HirExprKind};

pub use crate::typeck::tensor_rules::{
    ArithmeticContext, CallArg, MethodArg, MethodOutcome, RuleConstraint, RuleOutcome,
    RuleViolation, SliceAxisRule, StaticValue, TensorRule, binary_numeric_type,
    bool_dtype_violation, device_equality, device_merge, dtype_equality, dtype_is_bool,
    is_known_tensor_assoc, matmul_type, promote_list_elem, promote_numeric, tensor_assoc_type,
    tensor_assoc_violation, tensor_binary_rule, tensor_cat_rule, tensor_embedding_rule,
    tensor_matmul_rule, tensor_method_rule, tensor_rope_rule, tensor_slice_rule, to_list_type,
};
pub(crate) use crate::typeck::tensor_rules::{
    list_binary_broadcast, list_matmul_operand, shape_violation,
};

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
    let Some(ty_id) = results.expr_type_id(expr.id()) else {
        return;
    };
    if !matches!(results.resolve_type(ty_id), Type::Tensor { .. }) {
        return;
    }
    let Some(&witness) = results.tensor_witness(expr.id()) else {
        return;
    };
    let operation = lowering_operation(expr);
    let operands = match &expr.kind {
        HirExprKind::Binary { left, right, .. } => {
            let (Some(left_id), Some(right_id)) = (
                results.expr_type_id(left.id()),
                results.expr_type_id(right.id()),
            ) else {
                return;
            };
            Some((left_id, right_id))
        }
        _ => None,
    };
    let plan = TensorLoweringPlan {
        operation,
        result: witness,
        operands,
    };
    if validate_lowering_plan(expr, ty_id, &witness, &plan, results).is_ok() {
        let _ = results.insert_tensor_lowering_plan(expr.id(), plan);
    }
}

/// Validate a lowering plan against its HIR operation, witness, and solved type.
pub(crate) fn validate_lowering_plan(
    expr: &HirExpr,
    ty_id: TypeId,
    witness: &TensorWitness,
    plan: &TensorLoweringPlan,
    results: &TypeckResults,
) -> Result<(), TensorEvidenceError> {
    let expected_operation = lowering_operation(expr);
    let expected_operands = if let HirExprKind::Binary { left, right, .. } = &expr.kind {
        Some((
            results
                .expr_type_id(left.id())
                .ok_or(TensorEvidenceError::MissingOperandType("left"))?,
            results
                .expr_type_id(right.id())
                .ok_or(TensorEvidenceError::MissingOperandType("right"))?,
        ))
    } else {
        None
    };
    validate_tensor_lowering_plan(
        results.arena(),
        ty_id,
        witness,
        plan,
        &expected_operation,
        expected_operands,
    )?;

    if let HirExprKind::Binary { op, .. } = &expr.kind {
        let (left_id, right_id) = expected_operands.expect("binary tensor operands were validated");
        let left_ty = results.resolve_type(left_id);
        let right_ty = results.resolve_type(right_id);
        let ty = results.resolve_type(ty_id);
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
