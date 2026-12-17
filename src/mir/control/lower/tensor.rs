//! Neutral tensor lowering-evidence validation.

use crate::common::results::{
    TensorEvidenceError, TensorLoweringOperation,
    validate_tensor_lowering_plan as validate_plan_evidence,
    validate_tensor_witness as validate_witness_evidence,
};
use crate::common::types::TypeId;
use crate::hir::{HirCallee, HirExpr, HirExprKind};
use crate::mir::control::error::LoweringResult;

use super::state::ProgramLowerer;
use super::validate::{inconsistent_conclusion, missing_conclusion};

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

pub(super) fn validate_tensor_witness(
    prog: &ProgramLowerer<'_>,
    expr: &HirExpr,
    ty_id: TypeId,
) -> LoweringResult<()> {
    let witness = prog
        .results
        .tensor_witness(expr.id())
        .ok_or_else(|| missing_conclusion(expr, "tensor_witnesses", "tensor metadata"))?;
    validate_witness_evidence(prog.results.arena(), ty_id, witness)
        .map_err(|message| inconsistent_conclusion(expr, "tensor_witnesses", message))?;
    Ok(())
}

pub(super) fn validate_tensor_lowering_plan(
    prog: &ProgramLowerer<'_>,
    expr: &HirExpr,
    ty_id: TypeId,
) -> LoweringResult<()> {
    let witness = prog
        .results
        .tensor_witness(expr.id())
        .ok_or_else(|| missing_conclusion(expr, "tensor_witnesses", "tensor metadata"))?;
    let plan = prog
        .results
        .tensor_lowering_plan(expr.id())
        .ok_or_else(|| {
            missing_conclusion(expr, "tensor_lowering_plans", "typed tensor lowering plan")
        })?;
    let expected_operation = lowering_operation(expr);
    let expected_operands = match &expr.kind {
        HirExprKind::Binary { left, right, .. } => Some((
            prog.results.expr_type_id(left.id()).ok_or_else(|| {
                inconsistent_conclusion(
                    expr,
                    "tensor_lowering_plans",
                    TensorEvidenceError::MissingOperandType("left").to_string(),
                )
            })?,
            prog.results.expr_type_id(right.id()).ok_or_else(|| {
                inconsistent_conclusion(
                    expr,
                    "tensor_lowering_plans",
                    TensorEvidenceError::MissingOperandType("right").to_string(),
                )
            })?,
        )),
        _ => None,
    };
    validate_plan_evidence(
        prog.results.arena(),
        ty_id,
        witness,
        plan,
        &expected_operation,
        expected_operands,
    )
    .map_err(|message| inconsistent_conclusion(expr, "tensor_lowering_plans", message))?;
    Ok(())
}
