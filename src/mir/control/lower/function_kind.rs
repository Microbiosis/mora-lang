//! Maps the shared HIR control-function boundary definition to MIR function kinds.

use crate::hir::boundaries::{ControlFunctionBoundary, expr_boundary, stmt_boundary};
use crate::hir::{HirExpr, HirStmt};
use crate::mir::control::error::{LoweringError, LoweringResult};
use crate::mir::control::ir::FunctionKind;

pub(super) fn stmt_function_kind(stmt: &HirStmt) -> LoweringResult<FunctionKind> {
    boundary_function_kind(stmt_boundary(&stmt.kind), "statement")
}

pub(super) fn expr_function_kind(expr: &HirExpr) -> LoweringResult<FunctionKind> {
    boundary_function_kind(expr_boundary(&expr.kind), "expression")
}

fn boundary_function_kind(
    boundary: Option<ControlFunctionBoundary>,
    context: &str,
) -> LoweringResult<FunctionKind> {
    boundary
        .and_then(|boundary| match boundary {
            ControlFunctionBoundary::Function => Some(FunctionKind::Task),
            ControlFunctionBoundary::Closure => Some(FunctionKind::Closure),
            ControlFunctionBoundary::NoGrad => Some(FunctionKind::NoGradBody),
            ControlFunctionBoundary::Defer => Some(FunctionKind::Closure),
            ControlFunctionBoundary::Handle => Some(FunctionKind::HandleBody),
            ControlFunctionBoundary::Select => Some(FunctionKind::SelectArm),
            ControlFunctionBoundary::Worker => Some(FunctionKind::Worker),
            ControlFunctionBoundary::Transaction => Some(FunctionKind::TransactionBody),
            ControlFunctionBoundary::ParallelSequence => Some(FunctionKind::ParallelSeq),
            ControlFunctionBoundary::Kernel => None,
        })
        .ok_or_else(|| {
            LoweringError::Parse(format!(
                "Compile error: MIR control-function lowering has no boundary for {context}"
            ))
        })
}
