//! Numeric scalar matrix, constant folding, and conversion reachability lint.

use std::collections::HashMap;

use crate::common::diagnostic::{Diagnostic, Severity};
use crate::common::results::{CastKind, ConstantValue, TypeckResults};
use crate::common::types::Type;
use crate::common::{CastError, CastPlan, DType, NumericValue, apply_cast_plan};
use crate::hir::{
    HirBuiltinOp, HirCallee, HirExpr, HirExprKind, HirPattern, HirProgram, HirStmt, HirStmtKind,
    NodeIdRef,
};

pub use crate::common::{CastError as NumericCastError, CastPlan as NumericCastPlan};

pub(crate) use crate::common::numeric_cast::{
    CastPlanError, as_plan, dtype_method_result, result_type,
};

fn numeric_dtype(ty: &Type) -> Option<DType> {
    ty.as_dtype()
        .filter(|dtype| dtype.is_int() || dtype.is_float())
}

pub(crate) fn method_plan(
    kind: CastKind,
    source: &Type,
    target: &Type,
    args: &[HirExpr],
    named_args: &[(String, HirExpr)],
) -> Result<Option<CastPlan>, CastPlanError> {
    let Some(source) = numeric_dtype(source) else {
        return Ok(None);
    };
    let plan = match kind {
        CastKind::ToInt => CastPlan::ToInt { source },
        CastKind::ToFloat => CastPlan::ToFloat { source },
        CastKind::ToDType => CastPlan::ToDType {
            source,
            target: static_dtype_arg(args, named_args),
        },
        CastKind::As => return as_plan(&Type::from_dtype(source), target).map(Some),
        CastKind::DynTrait | CastKind::ToDevice => return Ok(None),
    };
    Ok(Some(plan))
}

pub(crate) fn static_dtype_arg(
    args: &[HirExpr],
    named_args: &[(String, HirExpr)],
) -> Option<DType> {
    if args.len() + named_args.len() != 1 {
        return None;
    }
    let expr = args
        .first()
        .or_else(|| named_args.first().map(|(_, expr)| expr))?;
    let HirExprKind::Literal(crate::common::Literal::String(name, _)) = &expr.kind else {
        return None;
    };
    DType::from_name(name).filter(|dtype| dtype.is_int() || dtype.is_float())
}

/// Evaluate the numeric constant subset used by `as` folding.
pub(crate) fn constant_value(expr: &HirExpr) -> Option<ConstantValue> {
    match &expr.kind {
        HirExprKind::Literal(literal) => literal_constant(literal),
        HirExprKind::Call {
            callee: HirCallee::Builtin(HirBuiltinOp::Neg),
            args,
            named_args,
        } if args.len() == 1 && named_args.is_empty() => {
            let constant = constant_value(&args[0])?;
            let value = constant_numeric(&constant)?;
            let negated = match value {
                NumericValue::Int(value) => NumericValue::Int(value.checked_neg()?),
                NumericValue::UInt(_) => return None,
                NumericValue::Float(value) => NumericValue::Float(-value),
            };
            Some(constant_from_numeric(negated, constant_dtype(&constant)?))
        }
        HirExprKind::Binary { left, op, right } => {
            let left = constant_value(left)?;
            let right = constant_value(right)?;
            let left_dtype = constant_dtype(&left)?;
            let right_dtype = constant_dtype(&right)?;
            let left = constant_numeric(&left)?;
            let right = constant_numeric(&right)?;
            if left_dtype == DType::I64 && right_dtype == DType::I64 {
                let (NumericValue::Int(left), NumericValue::Int(right)) = (left, right) else {
                    return None;
                };
                let value = crate::flow::numeric::int::arith(op, left, right).ok()?;
                return Some(ConstantValue::Int(value));
            }
            if left_dtype.is_float() || right_dtype.is_float() {
                if !numeric_fits_f64_exactly(left) || !numeric_fits_f64_exactly(right) {
                    return None;
                }
                let left = numeric_as_f64(left)?;
                let right = numeric_as_f64(right)?;
                let value = crate::flow::numeric::float::arith(op, left, right).ok()?;
                return Some(ConstantValue::Float(value));
            }
            None
        }
        _ => None,
    }
}

fn literal_constant(literal: &crate::common::Literal) -> Option<ConstantValue> {
    Some(match literal {
        crate::common::Literal::Int(value, _) => ConstantValue::Int(*value),
        crate::common::Literal::Float(value, _) => ConstantValue::Float(*value),
        crate::common::Literal::TypedInt(value, dtype, _) => {
            ConstantValue::TypedInt(i128::from(*value), *dtype)
        }
        crate::common::Literal::TypedFloat(value, dtype, _) => {
            ConstantValue::TypedFloat(*value, *dtype)
        }
        _ => return None,
    })
}

fn constant_dtype(value: &ConstantValue) -> Option<DType> {
    match value {
        ConstantValue::Int(_) => Some(DType::I64),
        ConstantValue::Float(_) => Some(DType::F64),
        ConstantValue::TypedInt(_, dtype) | ConstantValue::TypedFloat(_, dtype) => Some(*dtype),
        _ => None,
    }
}

fn constant_numeric(value: &ConstantValue) -> Option<NumericValue> {
    match value {
        ConstantValue::Int(value) => Some(NumericValue::Int(*value)),
        ConstantValue::TypedInt(value, DType::U64) => {
            u64::try_from(*value).ok().map(NumericValue::UInt)
        }
        ConstantValue::TypedInt(value, _) => i64::try_from(*value).ok().map(NumericValue::Int),
        ConstantValue::Float(value) | ConstantValue::TypedFloat(value, _) => {
            Some(NumericValue::Float(*value))
        }
        _ => None,
    }
}

fn numeric_fits_f64_exactly(value: NumericValue) -> bool {
    match value {
        NumericValue::Int(value) => crate::flow::numeric::int::fits_f64_exactly(value),
        NumericValue::UInt(value) => {
            let converted = value as f64;
            converted < 18_446_744_073_709_551_616.0 && converted as u64 == value
        }
        NumericValue::Float(_) => true,
    }
}

fn numeric_as_f64(value: NumericValue) -> Option<f64> {
    match value {
        NumericValue::Int(value) => Some(value as f64),
        NumericValue::UInt(value) => Some(value as f64),
        NumericValue::Float(value) => Some(value),
    }
}

fn constant_from_numeric(value: NumericValue, target: DType) -> ConstantValue {
    match (value, target) {
        (NumericValue::Int(value), DType::I64) => ConstantValue::Int(value),
        (NumericValue::UInt(value), DType::U64) => {
            ConstantValue::TypedInt(i128::from(value), DType::U64)
        }
        (NumericValue::Int(value), dtype) => ConstantValue::TypedInt(i128::from(value), dtype),
        (NumericValue::Float(value), DType::F64) => ConstantValue::Float(value),
        (NumericValue::Float(value), dtype) => ConstantValue::TypedFloat(value, dtype),
        (NumericValue::UInt(value), dtype) => ConstantValue::TypedInt(i128::from(value), dtype),
    }
}

pub(crate) fn fold_constant(
    plan: CastPlan,
    value: &ConstantValue,
) -> Result<ConstantValue, CastError> {
    let input = constant_numeric(value).ok_or(CastError::NotRepresentable)?;
    let output = apply_cast_plan(input, plan)?;
    let target = plan.target().ok_or(CastError::NotRepresentable)?;
    Ok(constant_from_numeric(output, target))
}

/// Emit non-blocking L3001 warnings when pure conversions consume values whose
/// origin is not compile-time trusted.
pub(crate) fn lint_untrusted_conversions(
    program: &HirProgram,
    results: &TypeckResults<NodeIdRef>,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut trusted = HashMap::new();
    for stmt in &program.stmts {
        walk_stmt(stmt, results, &mut trusted, &mut diagnostics);
    }
    diagnostics
}

fn walk_place(
    place: &crate::hir::HirPlace,
    results: &TypeckResults<NodeIdRef>,
    trusted: &mut HashMap<String, bool>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match place {
        crate::hir::HirPlace::Local(_) => {}
        crate::hir::HirPlace::Field { object, .. } => {
            walk_place(object, results, trusted, diagnostics)
        }
        crate::hir::HirPlace::Index { object, index } => {
            walk_place(object, results, trusted, diagnostics);
            walk_expr(index, results, trusted, diagnostics);
        }
    }
}

fn walk_stmt(
    stmt: &HirStmt,
    results: &TypeckResults<NodeIdRef>,
    trusted: &mut HashMap<String, bool>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match &stmt.kind {
        HirStmtKind::Block(stmts) => {
            for inner in stmts {
                walk_stmt(inner, results, trusted, diagnostics);
            }
        }
        HirStmtKind::Let {
            mutable: _,
            name,
            value,
            init_body,
            ..
        } => {
            let value_trusted = value
                .as_ref()
                .is_some_and(|value| walk_expr(value, results, trusted, diagnostics));
            trusted.insert(name.clone(), value_trusted);
            if let Some(body) = init_body {
                walk_stmt(body, results, trusted, diagnostics);
            }
        }
        HirStmtKind::Assign { target, value } => {
            walk_place(target, results, trusted, diagnostics);
            let value_trusted = walk_expr(value, results, trusted, diagnostics);
            trusted.insert(target.root_name().to_string(), value_trusted);
        }
        HirStmtKind::Expr(expr) | HirStmtKind::Return(Some(expr)) => {
            walk_expr(expr, results, trusted, diagnostics);
        }
        HirStmtKind::Return(None) | HirStmtKind::Break { .. } | HirStmtKind::Continue { .. } => {}
        HirStmtKind::FnDef { params, body, .. } => {
            let mut local = trusted.clone();
            for param in params {
                local.insert(param.name.clone(), false);
            }
            walk_stmt(body, results, &mut local, diagnostics);
        }
        HirStmtKind::ImplDef { methods, .. } => {
            for method in methods {
                let mut local = trusted.clone();
                for param in &method.params {
                    local.insert(param.name.clone(), false);
                }
                walk_stmt(&method.body, results, &mut local, diagnostics);
            }
        }
        HirStmtKind::TraitDef { methods, .. } => {
            for method in methods {
                if let Some(body) = &method.default_body {
                    let mut local = trusted.clone();
                    for param in &method.params {
                        local.insert(param.name.clone(), false);
                    }
                    walk_stmt(body, results, &mut local, diagnostics);
                }
            }
        }
        HirStmtKind::StructDef { fields, .. } => {
            for field in fields {
                if let Some(default) = &field.default {
                    walk_expr(default, results, trusted, diagnostics);
                }
            }
        }
        HirStmtKind::Loop {
            var,
            iterable,
            body,
            ..
        } => {
            walk_expr(iterable, results, trusted, diagnostics);
            let mut local = trusted.clone();
            local.insert(var.clone(), false);
            walk_stmt(body, results, &mut local, diagnostics);
        }
        HirStmtKind::While { cond, body, .. } => {
            walk_expr(cond, results, trusted, diagnostics);
            let mut local = trusted.clone();
            walk_stmt(body, results, &mut local, diagnostics);
        }
        HirStmtKind::NoGrad { body }
        | HirStmtKind::Defer { body }
        | HirStmtKind::MacroDef { body, .. }
        | HirStmtKind::Parallel { body }
        | HirStmtKind::Worker { body, .. } => {
            let mut local = trusted.clone();
            walk_stmt(body, results, &mut local, diagnostics);
        }
        HirStmtKind::Public { decl, .. } => walk_stmt(decl, results, trusted, diagnostics),
        HirStmtKind::Transaction { body, compensation } => {
            let mut local = trusted.clone();
            walk_stmt(body, results, &mut local, diagnostics);
            walk_stmt(compensation, results, trusted, diagnostics);
        }
        HirStmtKind::Select { arms } => {
            for arm in arms {
                match arm {
                    crate::hir::HirSelectArm::Recv { channel, body, .. } => {
                        walk_expr(channel, results, trusted, diagnostics);
                        let mut local = trusted.clone();
                        walk_stmt(body, results, &mut local, diagnostics);
                    }
                    crate::hir::HirSelectArm::Send {
                        channel,
                        value,
                        body,
                    } => {
                        walk_expr(channel, results, trusted, diagnostics);
                        walk_expr(value, results, trusted, diagnostics);
                        let mut local = trusted.clone();
                        walk_stmt(body, results, &mut local, diagnostics);
                    }
                    crate::hir::HirSelectArm::Timeout { ms, body } => {
                        walk_expr(ms, results, trusted, diagnostics);
                        let mut local = trusted.clone();
                        walk_stmt(body, results, &mut local, diagnostics);
                    }
                    crate::hir::HirSelectArm::Default { body } => {
                        let mut local = trusted.clone();
                        walk_stmt(body, results, &mut local, diagnostics);
                    }
                }
            }
        }
        HirStmtKind::Eval { given, expects, .. } => {
            walk_expr(given, results, trusted, diagnostics);
            for expect in expects {
                walk_expr(expect, results, trusted, diagnostics);
            }
        }
        HirStmtKind::Aggregate { value, .. } => {
            walk_expr(value, results, trusted, diagnostics);
        }
        HirStmtKind::KernelDef { .. }
        | HirStmtKind::TypeAlias { .. }
        | HirStmtKind::EnumDef { .. }
        | HirStmtKind::Module(_)
        | HirStmtKind::Use(_)
        | HirStmtKind::EffectSig { .. }
        | HirStmtKind::Commit
        | HirStmtKind::Rollback => {}
    }
}

fn walk_expr(
    expr: &HirExpr,
    results: &TypeckResults<NodeIdRef>,
    trusted: &mut HashMap<String, bool>,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    match &expr.kind {
        HirExprKind::Literal(_) => return expr_trusted(expr, trusted),
        HirExprKind::Variable(_) => return expr_trusted(expr, trusted),
        HirExprKind::Binary { left, right, .. }
        | HirExprKind::Or { left, right }
        | HirExprKind::And { left, right } => {
            let left = walk_expr(left, results, trusted, diagnostics);
            let right = walk_expr(right, results, trusted, diagnostics);
            return left && right;
        }
        HirExprKind::NumericCast { expr: inner, .. } => {
            return walk_expr(inner, results, trusted, diagnostics);
        }
        HirExprKind::MethodCall {
            receiver,
            args,
            named_args,
            ..
        } => {
            let receiver_trusted = walk_expr(receiver, results, trusted, diagnostics);
            for arg in args {
                walk_expr(arg, results, trusted, diagnostics);
            }
            for (_, arg) in named_args {
                walk_expr(arg, results, trusted, diagnostics);
            }
            if let Some(cast) = results.cast_conclusion(expr.id())
                && matches!(cast.kind, CastKind::ToInt | CastKind::ToFloat)
                && !receiver_trusted
            {
                diagnostics.push(Diagnostic::new(
                    "L3001",
                    Severity::Warning,
                    format!(
                        "{} on untrusted input can fail; use checked `as` and handle its Result",
                        match cast.kind {
                            CastKind::ToInt => "to_int",
                            CastKind::ToFloat => "to_float",
                            _ => unreachable!("matched above"),
                        }
                    ),
                    expr.span.source_span,
                ));
            }
            let trusted_conversion = results.cast_conclusion(expr.id()).is_some_and(|cast| {
                matches!(
                    cast.kind,
                    CastKind::ToInt | CastKind::ToFloat | CastKind::ToDType
                )
            });
            return trusted_conversion && receiver_trusted;
        }
        HirExprKind::Call {
            callee,
            args,
            named_args,
            ..
        } => {
            if let HirCallee::Evaluated(callee) = callee {
                walk_expr(callee, results, trusted, diagnostics);
            }
            for arg in args {
                walk_expr(arg, results, trusted, diagnostics);
            }
            for (_, arg) in named_args {
                walk_expr(arg, results, trusted, diagnostics);
            }
            return expr_trusted(expr, trusted);
        }
        HirExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            walk_expr(cond, results, trusted, diagnostics);
            let mut then_trusted = trusted.clone();
            walk_stmt(then_branch, results, &mut then_trusted, diagnostics);
            if let Some(else_branch) = else_branch {
                let mut else_trusted = trusted.clone();
                walk_stmt(else_branch, results, &mut else_trusted, diagnostics);
            }
            return false;
        }
        HirExprKind::Match { scrutinee, arms } => {
            walk_expr(scrutinee, results, trusted, diagnostics);
            for arm in arms {
                let mut local = trusted.clone();
                install_pattern_bindings(&arm.pattern, &mut local);
                if let Some(guard) = &arm.guard {
                    walk_expr(guard, results, &mut local, diagnostics);
                }
                walk_stmt(&arm.body, results, &mut local, diagnostics);
            }
            return false;
        }
        HirExprKind::Closure { params, body, .. } => {
            let mut local = trusted.clone();
            for param in params {
                local.insert(param.name.clone(), false);
            }
            walk_stmt(body, results, &mut local, diagnostics);
            return false;
        }
        HirExprKind::Block(body) => {
            walk_stmt(body, results, trusted, diagnostics);
            return false;
        }
        HirExprKind::Unpack {
            bindings,
            body,
            else_branch,
        } => {
            for binding in bindings {
                walk_expr(&binding.scrutinee, results, trusted, diagnostics);
            }
            let mut local = trusted.clone();
            for binding in bindings {
                local.insert(binding.var.clone(), false);
            }
            walk_stmt(body, results, &mut local, diagnostics);
            if let Some(else_branch) = else_branch {
                walk_stmt(else_branch, results, trusted, diagnostics);
            }
            return false;
        }
        HirExprKind::List(items) | HirExprKind::Tuple(items) => {
            for item in items {
                walk_expr(item, results, trusted, diagnostics);
            }
        }
        HirExprKind::Dict(entries) => {
            for (key, value) in entries {
                walk_expr(key, results, trusted, diagnostics);
                walk_expr(value, results, trusted, diagnostics);
            }
        }
        HirExprKind::Index { object, index } => {
            walk_expr(object, results, trusted, diagnostics);
            walk_expr(index, results, trusted, diagnostics);
        }
        HirExprKind::Field { object, .. } => {
            walk_expr(object, results, trusted, diagnostics);
        }
        HirExprKind::DynTrait { expr: inner, .. } | HirExprKind::Try { expr: inner } => {
            walk_expr(inner, results, trusted, diagnostics);
        }
        HirExprKind::TensorSlice { target, axes } => {
            walk_expr(target, results, trusted, diagnostics);
            for axis in axes {
                match axis {
                    crate::hir::HirSliceAxis::Index(expr) => {
                        walk_expr(expr, results, trusted, diagnostics);
                    }
                    crate::hir::HirSliceAxis::Range { start, stop, step } => {
                        for bound in [start, stop, step].into_iter().flatten() {
                            walk_expr(bound, results, trusted, diagnostics);
                        }
                    }
                    crate::hir::HirSliceAxis::Ellipsis | crate::hir::HirSliceAxis::NewAxis => {}
                }
            }
        }
        HirExprKind::Pipe { left, right } => {
            walk_expr(left, results, trusted, diagnostics);
            walk_expr(right, results, trusted, diagnostics);
        }
        HirExprKind::Perform { args, .. } => {
            for arg in args {
                walk_expr(arg, results, trusted, diagnostics);
            }
        }
        HirExprKind::Handle { body, handler, .. } => {
            let mut local = trusted.clone();
            walk_stmt(body, results, &mut local, diagnostics);
            walk_stmt(handler, results, trusted, diagnostics);
        }
        HirExprKind::Quasiquote { segments } => {
            for segment in segments {
                walk_expr(segment, results, trusted, diagnostics);
            }
        }
        HirExprKind::Spawn { target } => match target {
            crate::hir::HirSpawnTarget::Call {
                callee,
                args,
                named_args,
                ..
            } => {
                if let HirCallee::Evaluated(callee) = callee {
                    walk_expr(callee, results, trusted, diagnostics);
                }
                for arg in args {
                    walk_expr(arg, results, trusted, diagnostics);
                }
                for (_, arg) in named_args {
                    walk_expr(arg, results, trusted, diagnostics);
                }
            }
            crate::hir::HirSpawnTarget::MethodCall {
                receiver,
                args,
                named_args,
                ..
            } => {
                walk_expr(receiver, results, trusted, diagnostics);
                for arg in args {
                    walk_expr(arg, results, trusted, diagnostics);
                }
                for (_, arg) in named_args {
                    walk_expr(arg, results, trusted, diagnostics);
                }
            }
            crate::hir::HirSpawnTarget::Expr(expr) => {
                walk_expr(expr, results, trusted, diagnostics);
            }
        },
    }
    expr_trusted(expr, trusted)
}

fn install_pattern_bindings(pattern: &HirPattern, trusted: &mut HashMap<String, bool>) {
    match pattern {
        HirPattern::Variable(name) => {
            trusted.insert(name.clone(), false);
        }
        HirPattern::Tuple(patterns) => {
            for pattern in patterns {
                install_pattern_bindings(pattern, trusted);
            }
        }
        HirPattern::List { head, tail } => {
            install_pattern_bindings(head, trusted);
            install_pattern_bindings(tail, trusted);
        }
        HirPattern::ListVec { elements, rest } => {
            for element in elements {
                install_pattern_bindings(element, trusted);
            }
            if let Some(rest) = rest {
                install_pattern_bindings(rest, trusted);
            }
        }
        HirPattern::Dict { required, .. } => {
            for (_, pattern) in required {
                install_pattern_bindings(pattern, trusted);
            }
        }
        HirPattern::TypeAscription { pattern, .. } => install_pattern_bindings(pattern, trusted),
        HirPattern::Variant { fields, .. } => {
            for field in fields {
                install_pattern_bindings(field, trusted);
            }
        }
        HirPattern::Struct { fields, .. } => {
            for (_, field) in fields {
                install_pattern_bindings(field, trusted);
            }
        }
        HirPattern::Wildcard | HirPattern::Literal(_) => {}
    }
}

fn expr_trusted(expr: &HirExpr, trusted: &HashMap<String, bool>) -> bool {
    match &expr.kind {
        HirExprKind::Literal(literal) => literal_constant(literal).is_some(),
        HirExprKind::Variable(name) => trusted.get(name).copied().unwrap_or(false),
        HirExprKind::Binary { left, right, .. } => {
            expr_trusted(left, trusted) && expr_trusted(right, trusted)
        }
        HirExprKind::NumericCast { expr, .. } => expr_trusted(expr, trusted),
        HirExprKind::Call {
            callee: HirCallee::Builtin(HirBuiltinOp::Neg | HirBuiltinOp::Not),
            args,
            ..
        } => args.first().is_some_and(|arg| expr_trusted(arg, trusted)),
        HirExprKind::Call { .. } => false,
        HirExprKind::MethodCall { .. } => false,
        HirExprKind::Try { expr } => expr_trusted(expr, trusted),
        _ => false,
    }
}
