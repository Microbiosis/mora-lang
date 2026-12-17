//! Lowering conclusion validation boundary.
//!
//! Every conclusion consumed by lowering is validated here instead of being
//! reconstructed from syntax: a missing or contradictory conclusion fails closed.

use crate::common::Span;
use crate::common::results::{
    CastKind, ConstantValue, ImplMethodKey, MethodEffectKey, MethodMember, MethodOwner,
};
use crate::common::types::{Type, TypeId};
use crate::hir::{HirCallee, HirExpr, HirExprKind, HirSpawnTarget, HirStmt};
use crate::mir::control::error::{LoweringError, LoweringResult};

use super::state::ProgramLowerer;

impl<'a> ProgramLowerer<'a> {
    /// Validate every conclusion that lowering needs for one expression node.
    ///
    /// Validation is intentionally performed at the lowering boundary rather than
    /// reconstructed from syntax. A missing or contradictory conclusion is a
    /// compiler internal error and never authorizes a name-based fallback.
    pub(super) fn validate_expr(&self, expr: &HirExpr) -> LoweringResult<()> {
        let id = expr.id();
        let ty_id = self
            .results
            .expr_type_id(id)
            .ok_or_else(|| missing_conclusion(expr, "expr_types", "expression type"))?;
        let ty = self.results.resolve_type(ty_id);

        match &expr.kind {
            HirExprKind::MethodCall {
                receiver, method, ..
            } => self.validate_method_resolution(expr, Some(receiver), method, None)?,
            HirExprKind::Call {
                callee: HirCallee::Method(_, method),
                args,
                ..
            } => self.validate_method_resolution(expr, args.first(), method, None)?,
            HirExprKind::Field { object, field } => self.validate_method_resolution(
                expr,
                Some(object),
                field,
                Some(MethodMember::Field),
            )?,
            HirExprKind::DynTrait {
                expr: _inner,
                trait_name,
                generics,
            } => self.validate_dyn_trait_cast(expr, trait_name, generics)?,
            HirExprKind::NumericCast { target, .. } => {
                let cast = self
                    .results
                    .cast_conclusion(expr.id())
                    .ok_or_else(|| missing_conclusion(expr, "cast_conclusions", "numeric cast"))?;
                if cast.kind != CastKind::As {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("expected As cast, found {:?}", cast.kind),
                    ));
                }
                self.validate_cast_conclusion(expr, cast)?;
                if target.to_type().as_dtype() != cast.plan.and_then(|plan| plan.target()) {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        "numeric CastPlan target does not match the HIR target type",
                    ));
                }
            }
            _ => {}
        }

        if let Some(cast) = self.results.cast_conclusion(id) {
            self.validate_cast_attachment(expr, cast)?;
        }
        if let Type::Tensor { .. } = ty {
            super::tensor::validate_tensor_witness(self, expr, ty_id)?;
            super::tensor::validate_tensor_lowering_plan(self, expr, ty_id)?;
        }
        if let HirExprKind::Literal(literal) = &expr.kind {
            self.validate_constant_conclusion(expr, literal, ty_id)?;
        }

        if matches!(
            expr.kind,
            HirExprKind::MethodCall { .. }
                | HirExprKind::Perform { .. }
                | HirExprKind::Handle { .. }
                | HirExprKind::Spawn { .. }
        ) {
            self.results
                .expr_effect_id(id)
                .ok_or_else(|| missing_conclusion(expr, "expr_effects", "expression effect row"))?;
        }
        Ok(())
    }

    fn validate_method_resolution(
        &self,
        call: &HirExpr,
        receiver: Option<&HirExpr>,
        method: &str,
        expected_member: Option<MethodMember>,
    ) -> LoweringResult<()> {
        let receiver_ty_id = receiver
            .map(|receiver| {
                self.results.expr_type_id(receiver.id()).ok_or_else(|| {
                    missing_conclusion(receiver, "expr_types", "method receiver type")
                })
            })
            .transpose()?;
        let resolution = match self.results.method_resolution(call.id()) {
            Some(resolution) => resolution,
            None if expected_member.is_none()
                && receiver_ty_id.is_some_and(|ty_id| {
                    !method_resolution_required(self.results.resolve_type(ty_id))
                }) =>
            {
                return Ok(());
            }
            None => {
                return Err(missing_conclusion(
                    call,
                    "method_resolutions",
                    format!("method '{method}'"),
                ));
            }
        };
        let resolved_method = self.results.resolve_symbol(resolution.method);
        if resolved_method != method {
            return Err(inconsistent_conclusion(
                call,
                "method_resolutions",
                format!("HIR method '{method}' does not match resolved method '{resolved_method}'"),
            ));
        }
        if let Some(expected_member) = expected_member
            && resolution.member != expected_member
        {
            return Err(inconsistent_conclusion(
                call,
                "method_resolutions",
                format!(
                    "HIR member '{method}' expects {expected_member:?}, checker resolved {:?}",
                    resolution.member
                ),
            ));
        }
        if let Some(receiver_ty_id) = receiver_ty_id
            && resolution.receiver != receiver_ty_id
        {
            let resolved_receiver = self.results.resolve_type(resolution.receiver);
            let receiver_ty = self.results.resolve_type(receiver_ty_id);
            if !type_conclusion_consistent(resolved_receiver, receiver_ty) {
                return Err(inconsistent_conclusion(
                    call,
                    "method_resolutions",
                    format!(
                        "resolved receiver '{}' does not match checked receiver '{}'",
                        resolved_receiver.name(),
                        receiver_ty.name()
                    ),
                ));
            }
        }

        match &resolution.owner {
            MethodOwner::Trait(trait_name) => {
                let trait_resolution =
                    self.results.trait_resolution(call.id()).ok_or_else(|| {
                        missing_conclusion(
                            call,
                            "trait_resolutions",
                            format!("trait '{trait_name}' method '{method}'"),
                        )
                    })?;
                if !trait_resolution.matches_method_resolution(
                    self.results.arena(),
                    self.results.symbols(),
                    resolution,
                    trait_name,
                ) {
                    return Err(inconsistent_conclusion(
                        call,
                        "trait_resolutions",
                        format!("trait evidence does not match method resolution '{method}'"),
                    ));
                }
            }
            MethodOwner::Inherent | MethodOwner::External => {
                if self.results.trait_resolution(call.id()).is_some() {
                    return Err(inconsistent_conclusion(
                        call,
                        "trait_resolutions",
                        format!("non-trait method '{method}' has trait evidence"),
                    ));
                }
            }
        }
        let numeric_method = crate::common::numeric_cast::is_numeric_scalar_receiver(
            self.results.resolve_type(resolution.receiver),
        );
        if let Some(cast) = self.results.cast_conclusion(call.id()) {
            if resolution.member != MethodMember::Method {
                return Err(inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    "cast conclusion is attached to a field or non-method member",
                ));
            }
            if resolution.owner != MethodOwner::External {
                return Err(inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    format!(
                        "user-defined method resolution for '{method}' must not carry a cast conclusion"
                    ),
                ));
            }
            let kind = CastKind::from_method(method).ok_or_else(|| {
                inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    format!("method '{method}' is not a cast candidate"),
                )
            })?;
            if cast.kind != kind {
                return Err(inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    format!("expected {kind:?} cast, found {:?}", cast.kind),
                ));
            }
            if !resolution.has_builtin_signature {
                return Err(inconsistent_conclusion(
                    call,
                    "method_resolutions",
                    format!("cast method '{method}' has no builtin signature evidence"),
                ));
            }
            self.validate_cast_conclusion(call, cast)?;
        } else if numeric_method
            && resolution.owner == MethodOwner::External
            && CastKind::from_method(method).is_some()
        {
            return Err(missing_conclusion(
                call,
                "cast_conclusions",
                format!("numeric method '{method}'"),
            ));
        }
        Ok(())
    }

    pub(super) fn validate_spawn_target(
        &self,
        spawn: &HirExpr,
        target: &HirSpawnTarget,
    ) -> LoweringResult<()> {
        match target {
            HirSpawnTarget::MethodCall {
                receiver, method, ..
            } => {
                self.validate_method_resolution(spawn, Some(receiver), method, None)?;
                self.validate_spawn_method_effect_row(spawn, method)?;
            }
            HirSpawnTarget::Call {
                callee: HirCallee::Method(_, method),
                args,
                ..
            } => {
                self.validate_method_resolution(spawn, args.first(), method, None)?;
                self.validate_spawn_method_effect_row(spawn, method)?;
            }
            HirSpawnTarget::Call { .. } | HirSpawnTarget::Expr(_) => {}
        }
        Ok(())
    }

    fn validate_spawn_method_effect_row(
        &self,
        spawn: &HirExpr,
        method: &str,
    ) -> LoweringResult<()> {
        let Some(resolution) = self.results.method_resolution(spawn.id()) else {
            return Ok(());
        };
        if resolution.owner == MethodOwner::External {
            return Ok(());
        }
        let Some(key) = &resolution.method_effect_key else {
            return Err(missing_conclusion(
                spawn,
                "method_effect_rows",
                format!("resolved effect identity for spawned method '{method}'"),
            ));
        };
        if self.results.method_effect_row(key).is_none() {
            return Err(missing_conclusion(
                spawn,
                "method_effect_rows",
                format!("spawned method '{method}' with identity {key:?}"),
            ));
        }
        Ok(())
    }

    fn validate_dyn_trait_cast(
        &self,
        call: &HirExpr,
        trait_name: &str,
        generics: &[crate::common::types::TypeHint],
    ) -> LoweringResult<()> {
        let cast = self.results.cast_conclusion(call.id()).ok_or_else(|| {
            missing_conclusion(call, "cast_conclusions", format!("dyn {trait_name}"))
        })?;
        if cast.kind != CastKind::DynTrait {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!("expected DynTrait cast, found {:?}", cast.kind),
            ));
        }
        self.validate_cast_conclusion(call, cast)?;
        let Type::TraitObject {
            trait_name: checked_trait,
            generics: checked_generics,
        } = self.results.resolve_type(cast.target)
        else {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                "dyn cast target is not a trait object",
            ));
        };
        let expected_generics: Vec<Type> =
            generics.iter().map(|hint| hint.to_type().clone()).collect();
        if checked_trait != trait_name || checked_generics != &expected_generics {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!("dyn cast target does not match HIR trait '{trait_name}'"),
            ));
        }
        Ok(())
    }

    fn validate_cast_conclusion(
        &self,
        call: &HirExpr,
        cast: &crate::common::results::CastConclusion,
    ) -> LoweringResult<()> {
        let target_id = self
            .results
            .expr_type_id(call.id())
            .ok_or_else(|| missing_conclusion(call, "expr_types", "cast target type"))?;
        if cast.target != target_id {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!(
                    "checked target '{}' does not match expression type '{}'",
                    self.results.resolve_type(cast.target).name(),
                    self.results.resolve_type(target_id).name()
                ),
            ));
        }
        crate::common::numeric_cast::validate_plan(self.results.arena(), cast).map_err(
            |message| inconsistent_conclusion(call, "cast_conclusions", message.to_string()),
        )?;
        let source_expr = match &call.kind {
            HirExprKind::MethodCall { receiver, .. } => Some(receiver.as_ref()),
            HirExprKind::Call { args, .. } => args.first(),
            HirExprKind::DynTrait { expr, .. } | HirExprKind::NumericCast { expr, .. } => {
                Some(expr.as_ref())
            }
            _ => None,
        };
        let Some(source_expr) = source_expr else {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                "cast conclusion is attached to an unsupported expression form",
            ));
        };
        let source_id = self
            .results
            .expr_type_id(source_expr.id())
            .ok_or_else(|| missing_conclusion(source_expr, "expr_types", "cast source type"))?;
        if cast.source != source_id {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!(
                    "checked source '{}' does not match source expression type '{}'",
                    self.results.resolve_type(cast.source).name(),
                    self.results.resolve_type(source_id).name()
                ),
            ));
        }
        Ok(())
    }

    fn validate_cast_attachment(
        &self,
        expr: &HirExpr,
        cast: &crate::common::results::CastConclusion,
    ) -> LoweringResult<()> {
        match &expr.kind {
            HirExprKind::NumericCast { .. } | HirExprKind::DynTrait { .. } => {
                self.validate_cast_conclusion(expr, cast)
            }
            HirExprKind::MethodCall { .. }
            | HirExprKind::Call {
                callee: HirCallee::Method(_, _),
                ..
            } => self.validate_cast_conclusion(expr, cast),
            HirExprKind::Call {
                callee: HirCallee::Name(name),
                args,
                named_args,
            } => {
                let expected = match name.as_str() {
                    "int" => CastKind::ToInt,
                    "float" => CastKind::ToFloat,
                    _ => {
                        return Err(inconsistent_conclusion(
                            expr,
                            "cast_conclusions",
                            format!(
                                "ordinary function call '{name}' must not carry a cast conclusion"
                            ),
                        ));
                    }
                };
                if cast.kind != expected {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("expected {expected:?} cast, found {:?}", cast.kind),
                    ));
                }
                if self.global_by_name.contains_key(name)
                    || self.functions.iter().any(|function| {
                        function
                            .name
                            .is_some_and(|symbol| self.symbols.resolve(symbol) == name)
                    })
                {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("user-defined function '{name}' must not carry a cast conclusion"),
                    ));
                }
                if args.len() != 1 || !named_args.is_empty() {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("builtin cast '{name}' must have exactly one positional argument"),
                    ));
                }
                self.validate_cast_conclusion(expr, cast)
            }
            _ => Err(inconsistent_conclusion(
                expr,
                "cast_conclusions",
                "cast conclusion is attached to a non-cast expression",
            )),
        }
    }

    fn validate_constant_conclusion(
        &self,
        expr: &HirExpr,
        literal: &crate::common::Literal,
        ty_id: TypeId,
    ) -> LoweringResult<()> {
        let conclusion = self
            .results
            .constant_conclusion(expr.id())
            .ok_or_else(|| missing_conclusion(expr, "constant_conclusions", "literal value"))?;
        if conclusion.ty != ty_id || !constant_value_matches_literal(&conclusion.value, literal) {
            return Err(inconsistent_conclusion(
                expr,
                "constant_conclusions",
                "literal value or type does not match the checked conclusion",
            ));
        }
        Ok(())
    }

    pub(super) fn require_method_effect_row(
        &self,
        trait_name: Option<&str>,
        target: &str,
        method: &str,
        impl_key: &str,
        span: Span,
    ) -> LoweringResult<()> {
        let key = MethodEffectKey::Impl(match trait_name {
            Some(trait_name) => ImplMethodKey::trait_impl(trait_name, target, method, impl_key),
            None => ImplMethodKey::inherent(target, method, impl_key),
        });
        if self.results.method_effect_row(&key).is_none() {
            let declaration = match trait_name {
                Some(trait_name) => format!("impl<{trait_name} for {target}>::{method}"),
                None => format!("impl<{target}>::{method}"),
            };
            return Err(LoweringError::Other(format!(
                "internal error: lowering requires `method_effect_rows` conclusion for declaration `{declaration}` at line {} column {}",
                span.line + 1,
                span.column + 1
            )));
        }
        Ok(())
    }

    pub(super) fn require_trait_default_effect_row(
        &self,
        trait_name: &str,
        method: &str,
        span: Span,
    ) -> LoweringResult<()> {
        let key = MethodEffectKey::trait_default(trait_name, method);
        if self.results.method_effect_row(&key).is_none() {
            return Err(LoweringError::Other(format!(
                "internal error: lowering requires `method_effect_rows` conclusion for trait default `trait {trait_name}::{method}` at line {} column {}",
                span.line + 1,
                span.column + 1
            )));
        }
        Ok(())
    }
}

/// Fail-closed conclusion error for a statement node.
pub(super) fn missing_conclusion_stmt(
    stmt: &HirStmt,
    table: &str,
    detail: impl std::fmt::Display,
) -> LoweringError {
    LoweringError::Other(format!(
        "internal error: lowering requires `{table}` conclusion for node #{} at line {} column {}: {detail}",
        stmt.id().get(),
        stmt.span.span.line + 1,
        stmt.span.span.column + 1
    ))
}

fn constant_value_matches_literal(value: &ConstantValue, literal: &crate::common::Literal) -> bool {
    use crate::common::Literal;

    match (value, literal) {
        (ConstantValue::String(left), Literal::String(right, _)) => left == right,
        (ConstantValue::Bytes(left), Literal::Bytes(right, _)) => left == right,
        (ConstantValue::Char(left), Literal::Char(right, _)) => left == right,
        (ConstantValue::Int(left), Literal::Int(right, _)) => left == right,
        (ConstantValue::Float(left), Literal::Float(right, _)) => left == right,
        (ConstantValue::TypedInt(left, left_dtype), Literal::TypedInt(right, right_dtype, _)) => {
            *left == i128::from(*right) && left_dtype == right_dtype
        }
        (
            ConstantValue::TypedFloat(left, left_dtype),
            Literal::TypedFloat(right, right_dtype, _),
        ) => left == right && left_dtype == right_dtype,
        (ConstantValue::Bool(left), Literal::Bool(right, _)) => left == right,
        (ConstantValue::Nil, Literal::Nil(_)) => true,
        _ => false,
    }
}

fn type_conclusion_consistent(resolved: &Type, checked: &Type) -> bool {
    if resolved == checked {
        return true;
    }
    match (resolved, checked) {
        (
            Type::Any | Type::Unknown | Type::TypeVar(crate::common::types::TypeVarId::Meta(_)),
            _,
        ) => true,
        (Type::List(left), Type::List(right))
        | (Type::Channel(left), Type::Channel(right))
        | (Type::TaskHandle(left), Type::TaskHandle(right)) => {
            type_conclusion_consistent(left, right)
        }
        (Type::Cons(left_head, left_tail), Type::Cons(right_head, right_tail)) => {
            type_conclusion_consistent(left_head, right_head)
                && type_conclusion_consistent(left_tail, right_tail)
        }
        (Type::Dict(left_key, left_value), Type::Dict(right_key, right_value))
        | (Type::Result_(left_key, left_value), Type::Result_(right_key, right_value)) => {
            type_conclusion_consistent(left_key, right_key)
                && type_conclusion_consistent(left_value, right_value)
        }
        (Type::Tuple(left), Type::Tuple(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
        }
        (
            Type::Trait {
                name: left_name,
                generics: left_generics,
            },
            Type::Trait {
                name: right_name,
                generics: right_generics,
            },
        )
        | (
            Type::TraitObject {
                trait_name: left_name,
                generics: left_generics,
            },
            Type::TraitObject {
                trait_name: right_name,
                generics: right_generics,
            },
        ) => {
            left_name == right_name
                && left_generics.len() == right_generics.len()
                && left_generics
                    .iter()
                    .zip(right_generics)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
        }
        (
            Type::Concrete {
                name: left_name,
                generics: left_generics,
                traits: left_traits,
            },
            Type::Concrete {
                name: right_name,
                generics: right_generics,
                traits: right_traits,
            },
        ) => {
            left_name == right_name
                && left_generics.len() == right_generics.len()
                && left_generics
                    .iter()
                    .zip(right_generics)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
                && left_traits.len() == right_traits.len()
                && left_traits
                    .iter()
                    .zip(right_traits)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
        }
        (Type::Union(left), Type::Union(right)) => {
            left.iter().any(|left| {
                right
                    .iter()
                    .any(|right| type_conclusion_consistent(left, right))
            }) || right.iter().any(|right| {
                left.iter()
                    .any(|left| type_conclusion_consistent(left, right))
            })
        }
        (
            Type::Tensor {
                dtype: left_dtype,
                shape: left_shape,
                device: left_device,
            },
            Type::Tensor {
                dtype: right_dtype,
                shape: right_shape,
                device: right_device,
            },
        ) => {
            type_conclusion_consistent(left_dtype, right_dtype)
                && left_shape == right_shape
                && left_device == right_device
        }
        _ => false,
    }
}

fn method_resolution_required(ty: &Type) -> bool {
    match ty {
        Type::Any
        | Type::Unknown
        | Type::Error
        | Type::TypeVar(_)
        | Type::Int
        | Type::Float
        | Type::Bool
        | Type::Nil
        | Type::Char
        | Type::Scalar(_)
        | Type::TraitObject { .. }
        | Type::Dict(_, _)
        | Type::DynTensor => false,
        Type::Union(items) => items.iter().all(method_resolution_required),
        _ => true,
    }
}

pub(super) fn missing_conclusion(
    expr: &HirExpr,
    table: &str,
    detail: impl std::fmt::Display,
) -> LoweringError {
    LoweringError::Other(format!(
        "internal error: lowering requires `{table}` conclusion for node #{} at line {} column {}: {detail}",
        expr.id().get(),
        expr.span.span.line + 1,
        expr.span.span.column + 1
    ))
}

pub(super) fn inconsistent_conclusion(
    expr: &HirExpr,
    table: &str,
    detail: impl std::fmt::Display,
) -> LoweringError {
    LoweringError::Other(format!(
        "internal error: lowering found inconsistent `{table}` conclusion for node #{} at line {} column {}: {detail}",
        expr.id().get(),
        expr.span.span.line + 1,
        expr.span.span.column + 1
    ))
}
