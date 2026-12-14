//! Synthesis rules for real owned HIR expressions and statements.

use std::collections::HashSet;
use std::sync::Arc;

use crate::common::results::CastKind;
use crate::common::types::{
    DimExpr, DimOp, EffectRow, GenericParamKind, ShapeType, Type, TypeHint, TypeId, TypeVarId,
};
use crate::common::{BinaryOp, Literal, Span};
use crate::hir::{
    HirExpr, HirExprKind, HirParam, HirProgram, HirSliceAxis, HirStmt, HirStmtKind, NodeIdRef,
};
use crate::typeck::rules::tensor::{
    self as tensor_rules, MethodOutcome, RuleConstraint, RuleOutcome, SliceAxisRule, TensorRule,
};
use crate::typeck::solver::error::TypeError as SolverTypeError;
use crate::typeck::solver::unify::{
    BinaryConstraint, Constraint, SpannedConstraint, solve_spanned,
};

use super::branch::{
    BranchJoin, EqualityRule, decide_branch_join, decide_equality, join_branch_with_nil,
};
use super::generalize::generalize_scheme;
use super::type_util::{
    ElementMismatch, arrow_signature, collect_shape_symbols, constant_int, dict_key_text,
    impl_receiver_matches, is_arithmetic_op, is_covered_type, is_generalizable_value, is_meta,
    is_numeric, is_open_operand, is_rule_result_usable, is_unknown_like, list_element_join,
    literal_type, promote_numeric_rule, receiver_type_generics, substitute_type_params,
};
use super::{
    Binding, BranchSide, Callable, Checker, CoreError, FnSignature, MethodSignature,
    PendingCastConclusion,
};

impl Checker<'_> {
    /// Infer an expression and return its structural arena identity.
    pub fn infer(&mut self, expr: &HirExpr) -> Result<TypeId, CoreError> {
        let ty = self.infer_expr(expr)?;
        self.intern_success(ty, expr.span.span)
    }

    pub(super) fn infer_expr(&mut self, expr: &HirExpr) -> Result<Type, CoreError> {
        if self.expr_depth >= crate::hir::MAX_EXPR_NESTING {
            if self.recovery_mode {
                if !self.depth_error_reported {
                    self.depth_error_reported = true;
                    self.push_hm_error(SolverTypeError::UnificationFailure {
                        expected: format!(
                            "expression nesting <= {} (MAX_NESTING_DEPTH)",
                            crate::hir::MAX_EXPR_NESTING
                        ),
                        got: "nesting too deep".to_string(),
                        span: Some(expr.span.span),
                    });
                }
                return Ok(self.record_expr_ty(expr.id(), Type::Unknown));
            }
            return Err(CoreError::malformed(
                expr.span.span,
                "expression nesting exceeds the HIR limit",
            ));
        }
        self.expr_depth += 1;
        let result = self.infer_expr_inner(expr);
        self.expr_depth -= 1;
        if let Ok(ref ty) = result {
            let id = self.arena.intern(ty.clone());
            self.record_expr(expr.id(), id);
        }
        result
    }

    pub(super) fn infer_expr_inner(&mut self, expr: &HirExpr) -> Result<Type, CoreError> {
        match &expr.kind {
            HirExprKind::Literal(literal) => Ok(literal_type(literal)),
            HirExprKind::Variable(name) => self.infer_variable(name, expr.span.span),
            HirExprKind::List(items) => self.infer_list(items),
            HirExprKind::Dict(entries) => self.infer_dict(entries),
            HirExprKind::Tuple(items) => self.infer_tuple(items),
            HirExprKind::Index { object, index } => self.infer_index(object, index),
            HirExprKind::Field { object, field } => self.infer_field(expr.id(), object, field),
            HirExprKind::NumericCast {
                expr: inner,
                target,
            } => self.infer_numeric_cast(expr.id(), inner, target, expr.span.span),
            HirExprKind::DynTrait {
                expr: inner,
                trait_name,
                generics,
            } => {
                let ty = self.infer_dyn_trait(inner, trait_name, generics)?;
                self.record_dyn_trait_cast(expr.id(), inner, &ty);
                Ok(ty)
            }
            HirExprKind::TensorSlice { target, axes } => self.infer_tensor_slice(target, axes),
            HirExprKind::Pipe { left, right } => self.infer_pipe(left, right, expr.span.span),
            HirExprKind::Quasiquote { segments } => self.infer_quasiquote(segments),
            HirExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.infer_if(cond, then_branch, else_branch.as_deref()),
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => {
                let ty = self.infer_direct_call(callee, args, named_args, expr.span.span);
                self.record_call_cast(expr.id(), callee, args, &ty);
                Ok(ty)
            }
            HirExprKind::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } => Ok(self.infer_method_call(
                expr.id(),
                receiver,
                method,
                args,
                named_args,
                expr.span.span,
            )),
            HirExprKind::Closure {
                type_params,
                params,
                body,
            } => self.infer_closure(type_params, params, body, expr.span.span),
            HirExprKind::Block(body) => self.infer_stmt(body),
            HirExprKind::Match { scrutinee, arms } => {
                self.check_match(scrutinee, arms, None, expr.span.span)
            }
            HirExprKind::Spawn { target } => {
                Ok(self.infer_spawn(expr.id(), target, expr.span.span))
            }
            HirExprKind::Perform { effect, args } => Ok(self.infer_perform(effect, args)),
            HirExprKind::Handle {
                effect,
                body,
                handler,
                k_param,
            } => Ok(self.infer_handle(effect, body, handler, k_param, expr.span.span)),
            HirExprKind::Try { expr: inner } => Ok(self.infer_try(inner, expr.span.span)),
            HirExprKind::Unpack {
                bindings,
                body,
                else_branch,
            } => Ok(self.infer_unpack(bindings, body, else_branch.as_deref(), expr.span.span)),
            HirExprKind::And { left, right } | HirExprKind::Or { left, right } => {
                self.infer_logic(left, right)
            }
            HirExprKind::Binary { left, op, right } => {
                self.infer_binary(left, *op, right, expr.span.span)
            }
        }
    }

    pub(super) fn infer_variable(&mut self, name: &str, span: Span) -> Result<Type, CoreError> {
        let Some(ty) = self.env.lookup(name).cloned() else {
            if let Some((enum_name, variant)) = name.rsplit_once("::")
                && let Some(layout) = self.enum_layouts.get(enum_name).cloned()
                && let Some((_, payload)) = layout
                    .variants
                    .iter()
                    .find(|(variant_name, _)| variant_name == variant)
                && payload.is_empty()
            {
                let generics: Vec<Type> = (0..(layout.type_params.len()
                    + layout.const_params.len()))
                    .map(|_| self.fresh_meta())
                    .collect();
                return Ok(Type::Concrete {
                    name: enum_name.to_string(),
                    generics,
                    traits: Vec::new(),
                });
            }
            return self.fail_or_recover(
                SolverTypeError::UnboundVariable {
                    name: name.to_string(),
                    span,
                },
                span,
                Type::Unknown,
            );
        };
        let instantiated = self.inference.instantiate_named_binding(name, &ty, span);
        Ok(self.apply(&instantiated))
    }

    fn infer_list(&mut self, items: &[HirExpr]) -> Result<Type, CoreError> {
        if !self.recovery_mode {
            let element = self.fresh_meta();
            for item in items {
                self.check_expr(item, &element)?;
            }
            return Ok(Type::List(Box::new(self.apply(&element))));
        }
        let (element, mismatch) = self.infer_homogeneous_elements(items.iter())?;
        if let Some(mismatch) = mismatch {
            self.report_homogeneity_mismatch(mismatch, None);
            return Ok(Type::Unknown);
        }
        if is_unknown_like(&element) {
            return Ok(Type::Unknown);
        }
        Ok(Type::List(Box::new(element)))
    }

    fn infer_dict(&mut self, entries: &[(HirExpr, HirExpr)]) -> Result<Type, CoreError> {
        for (key, _value) in entries {
            self.record_dict_key(key);
        }
        if !self.recovery_mode {
            let value = self.fresh_meta();
            for (_, entry_value) in entries {
                self.check_expr(entry_value, &value)?;
            }
            return Ok(Type::Dict(
                Box::new(Type::String),
                Box::new(self.apply(&value)),
            ));
        }
        let (value_ty, mismatch) =
            self.infer_homogeneous_elements(entries.iter().map(|(_, value)| value))?;
        if let Some(mismatch) = mismatch {
            let index = mismatch.index;
            let key = entries
                .get(index)
                .map(|(key, _)| dict_key_text(key))
                .unwrap_or_else(|| "<key>".to_string());
            self.report_homogeneity_mismatch(mismatch, Some(key));
            return Ok(Type::Unknown);
        }
        if is_unknown_like(&value_ty) {
            return Ok(Type::Unknown);
        }
        Ok(Type::Dict(Box::new(Type::String), Box::new(value_ty)))
    }

    pub(super) fn record_dict_key(&mut self, key: &HirExpr) {
        let str_id = self.arena.intern(Type::String);
        self.record_expr(key.id(), str_id);
    }

    pub(super) fn infer_homogeneous_elements<'a>(
        &mut self,
        elements: impl Iterator<Item = &'a HirExpr>,
    ) -> Result<(Type, Option<ElementMismatch>), CoreError> {
        let mut joined: Option<Type> = None;
        let mut mismatch: Option<ElementMismatch> = None;
        let mut recorded: Vec<(Type, Span)> = Vec::new();
        for (position, element) in elements.enumerate() {
            let raw = self.infer_expr(element)?;
            let ty = self.apply(&raw);
            if is_unknown_like(&ty) {
                continue;
            }
            if mismatch.is_some() {
                continue;
            }
            let mut skip_constraint = false;
            match &joined {
                None => joined = Some(ty.clone()),
                Some(current) => match list_element_join(current, &ty) {
                    Some(next) => joined = Some(next),
                    None => {
                        if matches!(current, Type::Tensor { .. })
                            && matches!(ty, Type::Tensor { .. })
                        {
                            let promoted = tensor_rules::promote_list_elem(current, &ty);
                            joined = Some(promoted);
                            skip_constraint = true;
                        } else {
                            mismatch = Some(ElementMismatch {
                                index: position,
                                expected: current.clone(),
                                got: ty.clone(),
                                span: element.span.span,
                            });
                        }
                    }
                },
            }
            if mismatch.is_none() && !skip_constraint {
                recorded.push((ty, element.span.span));
            }
        }
        if mismatch.is_some() {
            return Ok((Type::Unknown, mismatch));
        }
        let Some(joined) = joined else {
            return Ok((self.fresh_meta(), None));
        };
        for (ty, span) in recorded {
            if matches!(&ty, Type::Union(members) if members.iter().any(|member| matches!(member, Type::Nil)))
            {
                continue;
            }
            self.constrain_subtype_or_recover(ty, joined.clone(), span, None)?;
        }
        Ok((joined, None))
    }

    pub(super) fn report_homogeneity_mismatch(
        &mut self,
        mismatch: ElementMismatch,
        dict_key: Option<String>,
    ) {
        let error = match dict_key {
            Some(key) => SolverTypeError::DictValueTypeMismatch {
                key,
                expected: mismatch.expected.name(),
                got: mismatch.got.name(),
                span: Some(mismatch.span),
            },
            None => SolverTypeError::ListElementTypeMismatch {
                index: mismatch.index,
                expected: mismatch.expected.name(),
                got: mismatch.got.name(),
                span: Some(mismatch.span),
            },
        };
        self.push_hm_error(error);
    }

    fn infer_tuple(&mut self, items: &[HirExpr]) -> Result<Type, CoreError> {
        let mut elements = Vec::with_capacity(items.len());
        for item in items {
            elements.push(Box::new(self.infer_expr(item)?));
        }
        Ok(Type::Tuple(elements))
    }

    /// `Index` under the container's subscript type.
    ///
    /// `list<T>[int] -> T`, `dict<K, V>[K] -> V | nil`, `string[int] -> char`,
    /// `bytes[int] -> int`, `tuple[const_i] -> Ti`. The subscript operand is
    /// checked against the container's index type instead of being inferred and
    /// discarded, so a `float`/`string` subscript on a list is a static error and a
    /// dict subscript must match the declared key type unless the key is the
    /// explicit dynamic `any` boundary.
    fn infer_index(&mut self, object: &HirExpr, index: &HirExpr) -> Result<Type, CoreError> {
        let object_ty = self.infer_expr(object)?;
        let index_ty = self.infer_expr(index)?;
        let resolved = self.apply(&object_ty);
        match &resolved {
            Type::List(_) | Type::String | Type::Bytes => {
                self.constrain_subtype_or_recover(
                    index_ty,
                    Type::Int,
                    index.span.span,
                    Some("下标必须是 int".to_string()),
                )?;
            }
            Type::Tuple(_) => {
                self.constrain_subtype_or_recover(
                    index_ty,
                    Type::Int,
                    index.span.span,
                    Some("元组下标必须是 int".to_string()),
                )?;
            }
            Type::Dict(key, _)
                if !crate::typeck::rules::builtins::dict_key_dispatch_is_dynamic(key) =>
            {
                self.constrain_subtype_or_recover(
                    index_ty,
                    (**key).clone(),
                    index.span.span,
                    Some("字典下标必须是键类型".to_string()),
                )?;
            }
            _ => {}
        }
        Ok(match &resolved {
            Type::List(element) => (**element).clone(),
            Type::Dict(_, value) => crate::typeck::rules::builtins::dict_index_type(value),
            // `string[i]` yields `char`; `bytes[i]` yields unboxed byte `int` (0..=255),
            // matching runtime `index_bytes_value` (`Value::Int`).
            Type::String => Type::Char,
            Type::Bytes => Type::Int,
            Type::Tuple(elements) => match constant_int(index) {
                Some(position) if position >= 0 => elements
                    .get(position as usize)
                    .map(|element| (**element).clone())
                    .unwrap_or(Type::Unknown),
                _ => Type::Unknown,
            },
            _ => Type::Unknown,
        })
    }

    fn field_receiver_is_dynamic(ty: &Type) -> bool {
        matches!(
            ty,
            Type::Any
                | Type::Unknown
                | Type::Error
                | Type::TypeVar(_)
                | Type::ForAll(_, _)
                | Type::TraitObject { .. }
                | Type::Trait { .. }
                | Type::GpuKernel(_)
        )
    }

    fn infer_field(
        &mut self,
        field_id: NodeIdRef,
        object: &HirExpr,
        field: &str,
    ) -> Result<Type, CoreError> {
        let object_ty = self.infer_expr(object)?;
        let resolved = self.apply(&object_ty);
        self.record_field_resolution(field_id, &resolved, field);
        if matches!(resolved, Type::Any) {
            return Ok(Type::Any);
        }
        if let Some(names) = crate::typeck::methods::module_method_names_for(&resolved) {
            if names.contains(&field) {
                let module = match &resolved {
                    Type::BuiltinModule(module) => Some(module.as_str()),
                    Type::RandomModule => Some("random"),
                    _ => None,
                };
                if let Some(module) = module
                    && let Some(signature) =
                        crate::common::builtins::module_method_signature(module, field)
                    && signature.params.len() <= 1
                {
                    return Ok(self.apply(&signature.return_type));
                }
                return Ok(Type::Unknown);
            }
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: "known field or method on module".to_string(),
                    got: format!("unknown field '.{field}'; available: {}", names.join(", ")),
                    span: Some(object.span.span),
                },
                object.span.span,
                Type::Unknown,
            );
        }
        if let Type::Dict(_key, value) = &resolved {
            if crate::typeck::builtin_methods::builtin_method_names(&resolved).contains(&field) {
                return Ok(Type::Unknown);
            }
            return Ok((**value).clone());
        }
        let Type::Concrete { name, generics, .. } = &resolved else {
            if !Self::field_receiver_is_dynamic(&resolved) {
                return self.fail_or_recover(
                    SolverTypeError::UnificationFailure {
                        expected: "struct or dynamic receiver".to_string(),
                        got: format!("field '.{field}' on {}", resolved.name()),
                        span: Some(object.span.span),
                    },
                    object.span.span,
                    Type::Unknown,
                );
            }
            return Ok(Type::Unknown);
        };
        let Some(layout) = self.struct_layouts.get(name).cloned() else {
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: format!("struct type with field '.{field}'"),
                    got: format!("non-struct type '{name}'"),
                    span: Some(object.span.span),
                },
                object.span.span,
                Type::Unknown,
            );
        };
        let Some(field_ty) = layout.fields.get(field) else {
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: format!("known field on struct '{name}'"),
                    got: format!("unknown field '.{field}'"),
                    span: Some(object.span.span),
                },
                object.span.span,
                Type::Unknown,
            );
        };
        let mapping = self.ordered_generic_mapping(
            &layout.param_kinds,
            &layout.type_params,
            &layout.const_params,
            generics,
        );
        let substituted = substitute_type_params(field_ty, &mapping);
        let applied = self.apply(&substituted);
        Ok(if is_unknown_like(&applied) {
            Type::Unknown
        } else {
            applied
        })
    }

    fn infer_numeric_cast(
        &mut self,
        cast_id: NodeIdRef,
        inner: &HirExpr,
        target: &TypeHint,
        span: Span,
    ) -> Result<Type, CoreError> {
        let source = self.infer_expr(inner)?;
        let target_ty = self.inference.resolve_type_aliases(target.to_type());
        match crate::typeck::rules::numeric::as_plan(&source, &target_ty) {
            Ok(plan) => {
                let ty = crate::typeck::rules::numeric::result_type(plan);
                self.recorded_casts.push((
                    cast_id,
                    PendingCastConclusion {
                        source,
                        target: ty.clone(),
                        kind: CastKind::As,
                        plan: Some(plan),
                    },
                ));
                Ok(ty)
            }
            Err(message) => self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: "checked numeric conversion permitted by the scalar matrix"
                        .to_string(),
                    got: message.to_string(),
                    span: Some(span),
                },
                span,
                Type::Error,
            ),
        }
    }

    fn infer_dyn_trait(
        &mut self,
        inner: &HirExpr,
        trait_name: &str,
        generics: &[TypeHint],
    ) -> Result<Type, CoreError> {
        let inner_ty = self.infer_expr(inner)?;
        self.validate_dyn_trait_coercion(&inner_ty, trait_name, inner.span.span);
        Ok(Type::TraitObject {
            trait_name: trait_name.to_string(),
            generics: generics
                .iter()
                .map(|hint| self.inference.resolve_type_aliases(hint.to_type()))
                .collect(),
        })
    }

    fn infer_tensor_slice(
        &mut self,
        target: &HirExpr,
        axes: &[HirSliceAxis],
    ) -> Result<Type, CoreError> {
        let target_ty = self.infer_expr(target)?;
        for axis in axes {
            match axis {
                HirSliceAxis::Index(index) => {
                    let _ = self.infer_expr(index)?;
                }
                HirSliceAxis::Range { start, stop, step } => {
                    for bound in [start.as_deref(), stop.as_deref(), step.as_deref()]
                        .into_iter()
                        .flatten()
                    {
                        let _ = self.infer_expr(bound)?;
                    }
                }
                HirSliceAxis::Ellipsis | HirSliceAxis::NewAxis => {}
            }
        }
        let resolved = self.apply(&target_ty);
        Ok(match &resolved {
            Type::List(_) | Type::String | Type::Bytes => {
                if axes.len() == 1 && matches!(axes.first(), Some(HirSliceAxis::Range { .. })) {
                    resolved
                } else {
                    Type::Unknown
                }
            }
            Type::Tensor { shape, .. } => {
                let shape_symbols = collect_shape_symbols(shape);
                let rule_axes: Vec<SliceAxisRule> = axes
                    .iter()
                    .map(|axis| match axis {
                        HirSliceAxis::Index(index) => SliceAxisRule::Index {
                            dim: self.dim_of_expr(index, &shape_symbols),
                        },
                        HirSliceAxis::Range { start, stop, step } => SliceAxisRule::Range {
                            start: start
                                .as_deref()
                                .and_then(|bound| self.dim_of_expr(bound, &shape_symbols)),
                            stop: stop
                                .as_deref()
                                .and_then(|bound| self.dim_of_expr(bound, &shape_symbols)),
                            step: step.as_deref().and_then(constant_int),
                        },
                        HirSliceAxis::Ellipsis => SliceAxisRule::Ellipsis,
                        HirSliceAxis::NewAxis => SliceAxisRule::NewAxis,
                    })
                    .collect();
                let outcome =
                    tensor_rules::tensor_slice_rule(&resolved, &rule_axes, target.span.span);
                self.apply_method_outcome(outcome, target.span.span)
                    .unwrap_or(Type::Unknown)
            }
            _ => Type::Unknown,
        })
    }

    fn infer_pipe(
        &mut self,
        left: &HirExpr,
        right: &HirExpr,
        _span: Span,
    ) -> Result<Type, CoreError> {
        let left_ty = self.infer_expr(left)?;
        let right_ty = match &right.kind {
            HirExprKind::Variable(name) => {
                let ty = self.infer_variable(name, right.span.span)?;
                self.record_expr_ty(right.id(), ty)
            }
            _ => self.infer_expr(right)?,
        };
        Ok(self
            .apply_arrow_first_argument(&right_ty, left_ty, left.span.span)?
            .unwrap_or(Type::Unknown))
    }

    pub(super) fn apply_arrow_first_argument(
        &mut self,
        callee_ty: &Type,
        arg_ty: Type,
        arg_span: Span,
    ) -> Result<Option<Type>, CoreError> {
        let resolved = self.apply(callee_ty);
        let instantiated = match &resolved {
            Type::ForAll(..) => self.inference.instantiate_type(&resolved),
            _ => resolved,
        };
        let Some((params, ret)) = arrow_signature(&instantiated, 1) else {
            return Ok(None);
        };
        if let Some(param_ty) = params.first() {
            self.constrain_subtype_or_recover(
                arg_ty,
                param_ty.clone(),
                arg_span,
                Some("管道左值必须与被调值的首个形参相容".to_string()),
            )?;
        }
        let applied = self.apply(&ret);
        Ok(Some(if is_unknown_like(&applied) {
            Type::Unknown
        } else {
            applied
        }))
    }

    fn infer_quasiquote(&mut self, segments: &[HirExpr]) -> Result<Type, CoreError> {
        for segment in segments {
            let _ = self.infer_expr(segment)?;
        }
        Ok(Type::String)
    }

    fn infer_if(
        &mut self,
        cond: &HirExpr,
        then_branch: &HirStmt,
        else_branch: Option<&HirStmt>,
    ) -> Result<Type, CoreError> {
        let cond_ty = self.infer_expr(cond)?;
        self.constrain_subtype_or_recover(
            cond_ty,
            Type::Bool,
            cond.span.span,
            Some("if 条件必须是 bool".to_string()),
        )?;
        let then_ty = self.infer_branch(cond, then_branch, BranchSide::Then)?;
        let Some(branch) = else_branch else {
            let resolved_then = self.apply(&then_ty);
            return Ok(if self.recovery_mode && is_unknown_like(&resolved_then) {
                Type::Unknown
            } else {
                join_branch_with_nil(resolved_then)
            });
        };
        let else_ty = self.infer_branch(cond, branch, BranchSide::Else)?;
        let then_ty = self.apply(&then_ty);
        let else_ty = self.apply(&else_ty);
        if self.recovery_mode
            && (is_unknown_like(&then_ty)
                || is_unknown_like(&else_ty)
                || !is_covered_type(&then_ty)
                || !is_covered_type(&else_ty))
        {
            return Ok(Type::Unknown);
        }
        match decide_branch_join(&then_ty, &else_ty) {
            BranchJoin::Promote(ty) | BranchJoin::Widen(ty) => Ok(ty),
            BranchJoin::ConstrainElseToThen => {
                self.constrain_subtype_or_recover(
                    else_ty,
                    then_ty.clone(),
                    branch.span.span,
                    Some("if 两个分支的类型必须一致".to_string()),
                )?;
                Ok(self.apply(&then_ty))
            }
        }
    }

    /// Infer one `if` branch under the condition's `nil` narrowing.
    pub(super) fn infer_branch(
        &mut self,
        cond: &HirExpr,
        branch: &HirStmt,
        side: BranchSide,
    ) -> Result<Type, CoreError> {
        let narrowed = self.narrowed_bindings(cond, branch, side);
        if narrowed.is_empty() {
            return self.infer_stmt(branch);
        }
        self.env.push_scope();
        for (name, ty) in narrowed {
            self.env.define(name, ty);
        }
        let result = self.infer_stmt(branch);
        self.env.pop_scope();
        result
    }

    fn infer_logic(&mut self, left: &HirExpr, right: &HirExpr) -> Result<Type, CoreError> {
        for operand in [left, right] {
            let ty = self.infer_expr(operand)?;
            self.constrain_subtype_or_recover(
                ty,
                Type::Bool,
                operand.span.span,
                Some("逻辑运算的操作数必须是 bool".to_string()),
            )?;
        }
        Ok(Type::Bool)
    }

    fn infer_binary(
        &mut self,
        left: &HirExpr,
        op: BinaryOp,
        right: &HirExpr,
        span: Span,
    ) -> Result<Type, CoreError> {
        let left_ty = self.infer_expr(left)?;
        let right_ty = self.infer_expr(right)?;
        if !self.recovery_mode {
            let left_ty = self.apply(&left_ty);
            let right_ty = self.apply(&right_ty);
            self.validate_success_type(&left_ty, left.span.span)?;
            self.validate_success_type(&right_ty, right.span.span)?;
        }
        if op == BinaryOp::Add
            && (matches!(left_ty, Type::String | Type::Bytes)
                || matches!(right_ty, Type::String | Type::Bytes))
            && (matches!(left_ty, Type::Unknown) || matches!(right_ty, Type::Unknown))
        {
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: "known operand types".to_string(),
                    got: format!("{} and {}", left_ty.name(), right_ty.name()),
                    span: Some(span),
                },
                span,
                Type::Unknown,
            );
        }
        if op == BinaryOp::Add {
            let left_str = matches!(left_ty, Type::String);
            let right_str = matches!(right_ty, Type::String);
            if left_str != right_str {
                let other = if left_str { &right_ty } else { &left_ty };
                let concrete_mismatch = !is_numeric(other) && !is_open_operand(other);
                if concrete_mismatch {
                    return self.fail_or_recover(
                        SolverTypeError::UnificationFailure {
                            expected: "numeric or string type".to_string(),
                            got: format!("{} and {}", left_ty.name(), right_ty.name()),
                            span: Some(span),
                        },
                        span,
                        Type::Unknown,
                    );
                }
            }
            let left_bytes = matches!(left_ty, Type::Bytes);
            let right_bytes = matches!(right_ty, Type::Bytes);
            if left_bytes != right_bytes {
                let other = if left_bytes { &right_ty } else { &left_ty };
                if !is_open_operand(other) {
                    return self.fail_or_recover(
                        SolverTypeError::UnificationFailure {
                            expected: "bytes".to_string(),
                            got: format!("{} and {}", left_ty.name(), right_ty.name()),
                            span: Some(span),
                        },
                        span,
                        Type::Unknown,
                    );
                }
            }
        }
        let left_ty = self.apply(&left_ty);
        let right_ty = self.apply(&right_ty);
        if let Some(result) = self.infer_operator_overload(op, &left_ty, &right_ty, span) {
            return Ok(result);
        }
        if (is_arithmetic_op(op) || op == BinaryOp::MatMul)
            && (matches!(left_ty, Type::DynTensor) || matches!(right_ty, Type::DynTensor))
        {
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: "statically unpacked Tensor<D, S, Dev> for arithmetic/'@' (use `unpack ... as x: Tensor<D, S, Dev> in ... end` first)".to_string(),
                    got: format!("{} and {}", left_ty.name(), right_ty.name()),
                    span: Some(span),
                },
                span,
                Type::Unknown,
            );
        }
        if is_arithmetic_op(op) {
            if let Some(result) = self.infer_tensor_arithmetic(&left_ty, &right_ty, span) {
                return Ok(result);
            }
            if let Some(result) = self.infer_scalar_arithmetic(&left_ty, op, &right_ty, span)? {
                return Ok(result);
            }
        }
        if op == BinaryOp::MatMul {
            return self.infer_matmul(&left_ty, &right_ty, span);
        }
        if self.recovery_mode
            && (is_unknown_like(&left_ty)
                || is_unknown_like(&right_ty)
                || !is_covered_type(&left_ty)
                || !is_covered_type(&right_ty))
        {
            return Ok(Type::Unknown);
        }
        match op {
            BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Mod
            | BinaryOp::Pow => self.infer_arithmetic(left_ty, op, right_ty, span),
            BinaryOp::Equal | BinaryOp::NotEqual => self.infer_equality(left_ty, right_ty, span),
            BinaryOp::Greater | BinaryOp::Less | BinaryOp::GreaterEqual | BinaryOp::LessEqual => {
                self.infer_ordering(left_ty, right_ty, span)
            }
            BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => {
                if !self.recovery_mode {
                    self.constrain_subtype(left_ty, Type::Int, span)?;
                    self.constrain_subtype(right_ty, Type::Int, span)?;
                    Ok(Type::Int)
                } else {
                    match (&left_ty, &right_ty) {
                        (Type::Scalar(l), Type::Scalar(r)) if l == r && !l.is_float() => {
                            Ok(Type::Scalar(*l))
                        }
                        _ => Ok(Type::Unknown),
                    }
                }
            }
            BinaryOp::MatMul => unreachable!("handled above"),
        }
    }

    fn infer_arithmetic(
        &mut self,
        left: Type,
        op: BinaryOp,
        right: Type,
        span: Span,
    ) -> Result<Type, CoreError> {
        if let Some(broadcast) =
            crate::typeck::rules::tensor::list_binary_broadcast(op, &left, &right)
        {
            if broadcast.constrain_left
                && !self.constrain_subtype_or_recover(
                    left.clone(),
                    broadcast.result.clone(),
                    span,
                    Some("列表一侧的元素类型必须与结果元素类型相容".to_string()),
                )?
            {
                return Ok(Type::Unknown);
            }
            if broadcast.constrain_right
                && !self.constrain_subtype_or_recover(
                    right.clone(),
                    broadcast.result.clone(),
                    span,
                    Some("列表一侧的元素类型必须与结果元素类型相容".to_string()),
                )?
            {
                return Ok(Type::Unknown);
            }
            let resolved = self.apply(&broadcast.result);
            return Ok(if is_covered_type(&resolved) {
                resolved
            } else {
                Type::Unknown
            });
        }
        if is_numeric(&left) && is_numeric(&right) {
            return Ok(self.apply(&promote_numeric_rule(&left, &right)));
        }
        if op == BinaryOp::Add && matches!(left, Type::String) && matches!(right, Type::String) {
            return Ok(Type::String);
        }
        if op == BinaryOp::Add && matches!(left, Type::Bytes) && matches!(right, Type::Bytes) {
            return Ok(Type::Bytes);
        }
        let result = self.fresh_meta();
        let constraint = SpannedConstraint::new(
            Constraint::Numeric(BinaryConstraint {
                left: Box::new(left),
                right: Box::new(right),
                result: Some(Box::new(result.clone())),
                allow_string: matches!(op, BinaryOp::Add),
            }),
            span,
        );
        if !self.recovery_mode {
            self.inference.subst = solve_spanned(&constraint, &self.inference.subst)
                .map_err(|error| CoreError::type_error(error, span))?;
            return Ok(self.apply(&result));
        }
        self.defer_numeric(constraint);
        let resolved = self.apply(&result);
        Ok(if is_covered_type(&resolved) {
            resolved
        } else {
            Type::Unknown
        })
    }

    pub(super) fn apply_rule_outcome(&mut self, outcome: RuleOutcome, span: Span) -> Option<Type> {
        match outcome {
            RuleOutcome::StaticallyKnown(ty) => Some(ty),
            RuleOutcome::Constrained(rule) => {
                if !self.apply_tensor_constraints(&rule, span) {
                    return None;
                }
                let resolved = self.apply(&rule.result);
                Some(if is_rule_result_usable(&resolved) {
                    resolved
                } else {
                    Type::Unknown
                })
            }
            RuleOutcome::Mismatch(violation) => {
                self.push_hm_error(violation.into_type_error(span));
                None
            }
            RuleOutcome::NotApplicable => None,
        }
    }

    pub(super) fn apply_tensor_constraints(&mut self, rule: &TensorRule, span: Span) -> bool {
        for constraint in &rule.constraints {
            match constraint.clone() {
                RuleConstraint::TypeEq {
                    left,
                    right,
                    violation,
                } => {
                    let eq = SpannedConstraint::new(
                        Constraint::Eq(Box::new(left), Box::new(right)),
                        span,
                    );
                    match solve_spanned(&eq, &self.inference.subst) {
                        Ok(next) => self.inference.subst = next,
                        Err(_) => {
                            self.push_hm_error(violation.into_type_error(span));
                            return false;
                        }
                    }
                }
                RuleConstraint::RejectBoolArithmetic { dtype, context } => {
                    let resolved = self.apply(&dtype);
                    if tensor_rules::dtype_is_bool(&resolved) {
                        self.push_hm_error(
                            tensor_rules::bool_dtype_violation(&resolved, context)
                                .into_type_error(span),
                        );
                        return false;
                    }
                }
            }
        }
        true
    }

    pub(super) fn apply_method_outcome(
        &mut self,
        outcome: MethodOutcome,
        span: Span,
    ) -> Option<Type> {
        match outcome {
            MethodOutcome::Known(ty) => Some(self.materialize_fresh_dims(ty)),
            MethodOutcome::Constrained {
                result,
                constraints,
            } => {
                let rule = TensorRule {
                    result,
                    constraints,
                };
                self.apply_rule_outcome(RuleOutcome::Constrained(rule), span)
                    .map(|ty| self.materialize_fresh_dims(ty))
            }
            MethodOutcome::Invalid(error) => {
                self.push_hm_error(error);
                Some(Type::Unknown)
            }
            MethodOutcome::NotApplicable => None,
        }
    }

    pub(super) fn materialize_fresh_dims(&mut self, ty: Type) -> Type {
        match ty {
            Type::Tensor {
                dtype,
                shape,
                device,
            } => Type::Tensor {
                dtype,
                shape: self.materialize_shape_dims(shape),
                device,
            },
            Type::List(element) => Type::List(Box::new(self.materialize_fresh_dims(*element))),
            Type::Dict(key, value) => Type::Dict(
                Box::new(self.materialize_fresh_dims(*key)),
                Box::new(self.materialize_fresh_dims(*value)),
            ),
            Type::Tuple(items) => Type::Tuple(
                items
                    .into_iter()
                    .map(|item| Box::new(self.materialize_fresh_dims(*item)))
                    .collect(),
            ),
            other => other,
        }
    }

    fn materialize_shape_dims(&mut self, shape: ShapeType) -> ShapeType {
        match shape {
            ShapeType::Ranked(dims) => ShapeType::Ranked(
                dims.into_iter()
                    .map(|dim| self.materialize_dim(dim))
                    .collect(),
            ),
            other => other,
        }
    }

    fn materialize_dim(&mut self, dim: DimExpr) -> DimExpr {
        match dim {
            DimExpr::Symbolic(name) if name == "_" => match self.inference.fresh_type_var_id() {
                TypeVarId::Meta(id) => DimExpr::Var(id),
                TypeVarId::Rigid(name) => DimExpr::Symbolic(name),
            },
            DimExpr::BinOp(op, left, right) => DimExpr::BinOp(
                op,
                Box::new(self.materialize_dim(*left)),
                Box::new(self.materialize_dim(*right)),
            ),
            other => other,
        }
    }

    pub(super) fn dim_of_expr(
        &self,
        expr: &HirExpr,
        shape_symbols: &HashSet<String>,
    ) -> Option<DimExpr> {
        match &expr.kind {
            HirExprKind::Literal(Literal::Int(value, _)) if *value >= 0 => {
                Some(DimExpr::Known(*value as usize))
            }
            HirExprKind::Literal(Literal::TypedInt(value, _, _)) if *value >= 0 => {
                Some(DimExpr::Known(*value as usize))
            }
            HirExprKind::Variable(name)
                if self.active_const_params.contains(name) || shape_symbols.contains(name) =>
            {
                let canonical = self
                    .active_dim_aliases
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| name.clone());
                Some(DimExpr::Symbolic(canonical))
            }
            HirExprKind::Binary { left, op, right } => {
                let dim_op = match op {
                    BinaryOp::Add => DimOp::Add,
                    BinaryOp::Sub => DimOp::Sub,
                    BinaryOp::Mul => DimOp::Mul,
                    BinaryOp::Div => DimOp::Div,
                    _ => return None,
                };
                let left = self.dim_of_expr(left, shape_symbols)?;
                let right = self.dim_of_expr(right, shape_symbols)?;
                Some(DimExpr::BinOp(dim_op, Box::new(left), Box::new(right)).simplify())
            }
            _ => None,
        }
    }

    fn apply_operator_method_sig(
        &mut self,
        signature: &MethodSignature,
        receiver: &Type,
        args: &[Type],
        spans: &[Span],
    ) -> Type {
        let mut mapping: std::collections::HashMap<String, Type> = signature
            .target_type_params
            .iter()
            .cloned()
            .zip(receiver_type_generics(receiver))
            .collect();
        for param in &signature.method_type_params {
            mapping
                .entry(param.clone())
                .or_insert_with(|| self.fresh_meta());
        }
        let substituted_params: Vec<Type> = signature
            .params
            .iter()
            .map(|p| substitute_type_params(p, &mapping))
            .collect();
        let ret = substitute_type_params(&signature.ret, &mapping);
        for ((arg, param), span) in args.iter().zip(&substituted_params).zip(spans) {
            if !is_unknown_like(arg)
                && is_covered_type(arg)
                && !is_unknown_like(param)
                && is_covered_type(param)
            {
                let _ = self.constrain_subtype_hm(arg.clone(), param.clone(), *span, None);
            }
        }
        let resolved = self.apply(&ret);
        if is_unknown_like(&resolved) {
            Type::Unknown
        } else {
            resolved
        }
    }

    fn infer_operator_overload(
        &mut self,
        op: BinaryOp,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Option<Type> {
        let (trait_name, method) = match op {
            BinaryOp::Add => ("Add", "add"),
            BinaryOp::Sub => ("Sub", "sub"),
            BinaryOp::Mul => ("Mul", "mul"),
            BinaryOp::Div => ("Div", "div"),
            BinaryOp::Mod => ("Mod", "rem"),
            BinaryOp::Pow => ("Pow", "pow"),
            BinaryOp::MatMul => ("MatMul", "matmul"),
            BinaryOp::Equal | BinaryOp::NotEqual => ("Eq", "eq"),
            _ => return None,
        };
        let Type::Concrete { .. } = left else {
            return None;
        };
        let signature = self
            .trait_impl_methods
            .iter()
            .filter(|signature| {
                signature.has_self
                    && signature.name == method
                    && signature.trait_name.as_deref().is_some_and(|implemented| {
                        self.trait_chain_contains(implemented, trait_name)
                    })
                    && impl_receiver_matches(&signature.receiver_ty, left)
            })
            .min_by(|lhs, rhs| {
                let left_rank =
                    crate::typeck::rules::traits::impl_type_match_rank(&lhs.receiver_ty, left)
                        .unwrap_or(u8::MAX);
                let right_rank =
                    crate::typeck::rules::traits::impl_type_match_rank(&rhs.receiver_ty, left)
                        .unwrap_or(u8::MAX);
                left_rank
                    .cmp(&right_rank)
                    .then_with(|| lhs.impl_key.cmp(&rhs.impl_key))
            })
            .cloned()?;
        Some(self.apply_operator_method_sig(&signature, left, std::slice::from_ref(right), &[span]))
    }

    pub(super) fn infer_unary_operator_overload(
        &mut self,
        operand: &Type,
        trait_name: &str,
        method: &str,
    ) -> Option<Type> {
        match operand {
            Type::TraitObject {
                trait_name: object_trait,
                ..
            } => {
                if !self.trait_chain_contains(object_trait, trait_name) {
                    return None;
                }
                if let Some(sig) =
                    self.trait_method_sigs
                        .iter()
                        .find(|sig| {
                            sig.has_self
                                && sig.name == method
                                && sig.trait_name.as_deref().is_some_and(|owner| {
                                    self.trait_chain_contains(object_trait, owner)
                                })
                        })
                        .cloned()
                {
                    let ret = Self::instantiate_trait_contract_type(
                        &sig.ret,
                        sig.trait_name.as_deref().unwrap_or(object_trait),
                        &sig,
                        operand,
                    );
                    return Some(self.apply(&ret));
                }
                if let Some(ty) = self.trait_table.trait_method(object_trait, method) {
                    return Some(self.apply(ty));
                }
                return Some(self.fresh_meta());
            }
            Type::Concrete { .. } | Type::Trait { .. } => {}
            _ => return None,
        }
        let signature = self
            .trait_impl_methods
            .iter()
            .filter(|signature| {
                signature.has_self
                    && signature.name == method
                    && signature.trait_name.as_deref().is_some_and(|implemented| {
                        self.trait_chain_contains(implemented, trait_name)
                    })
                    && impl_receiver_matches(&signature.receiver_ty, operand)
            })
            .min_by(|lhs, rhs| {
                let left_rank =
                    crate::typeck::rules::traits::impl_type_match_rank(&lhs.receiver_ty, operand)
                        .unwrap_or(u8::MAX);
                let right_rank =
                    crate::typeck::rules::traits::impl_type_match_rank(&rhs.receiver_ty, operand)
                        .unwrap_or(u8::MAX);
                left_rank
                    .cmp(&right_rank)
                    .then_with(|| lhs.impl_key.cmp(&rhs.impl_key))
            })
            .cloned()?;
        Some(self.apply_operator_method_sig(&signature, operand, &[], &[]))
    }

    fn infer_tensor_arithmetic(&mut self, left: &Type, right: &Type, span: Span) -> Option<Type> {
        if !matches!(left, Type::Tensor { .. }) && !matches!(right, Type::Tensor { .. }) {
            return None;
        }
        if is_unknown_like(left) || is_unknown_like(right) {
            return Some(Type::Unknown);
        }
        Some(
            self.apply_rule_outcome(tensor_rules::tensor_binary_rule(left, right), span)
                .unwrap_or(Type::Unknown),
        )
    }

    fn infer_scalar_arithmetic(
        &mut self,
        left: &Type,
        op: BinaryOp,
        right: &Type,
        span: Span,
    ) -> Result<Option<Type>, CoreError> {
        if !matches!(left, Type::Scalar(_)) && !matches!(right, Type::Scalar(_)) {
            return Ok(None);
        }
        if is_unknown_like(left) || is_unknown_like(right) {
            return Ok(Some(Type::Unknown));
        }
        if let Some(ty) = tensor_rules::binary_numeric_type(op, left, right) {
            return Ok(Some(ty));
        }
        if is_meta(left) || is_meta(right) {
            let eq = SpannedConstraint::new(
                Constraint::Eq(Box::new(left.clone()), Box::new(right.clone())),
                span,
            );
            if !self.recovery_mode {
                self.inference.subst = solve_spanned(&eq, &self.inference.subst)
                    .map_err(|error| CoreError::type_error(error, span))?;
                return Ok(Some(self.apply(left)));
            }
            if self.solve_hm(eq) {
                return Ok(Some(self.apply(left)));
            }
            return Ok(Some(Type::Unknown));
        }
        self.fail_or_recover(
            SolverTypeError::UnificationFailure {
                expected: "matching scalar DType (no implicit cross-precision coercion)"
                    .to_string(),
                got: format!("{} and {}", left.name(), right.name()),
                span: Some(span),
            },
            span,
            Type::Unknown,
        )
        .map(Some)
    }

    fn infer_matmul(&mut self, left: &Type, right: &Type, span: Span) -> Result<Type, CoreError> {
        if is_unknown_like(left) || is_unknown_like(right) {
            return Ok(Type::Unknown);
        }
        if matches!(left, Type::Tensor { .. }) || matches!(right, Type::Tensor { .. }) {
            return match tensor_rules::tensor_matmul_rule(left, right) {
                RuleOutcome::NotApplicable => {
                    if is_open_operand(left) || is_open_operand(right) {
                        Ok(self.fresh_meta())
                    } else {
                        self.fail_or_recover(
                            SolverTypeError::UnificationFailure {
                                expected: "two Tensor operands for '@' matrix contraction"
                                    .to_string(),
                                got: format!("{} @ {}", left.name(), right.name()),
                                span: Some(span),
                            },
                            span,
                            Type::Unknown,
                        )
                    }
                }
                outcome => Ok(self
                    .apply_rule_outcome(outcome, span)
                    .unwrap_or(Type::Unknown)),
            };
        }
        if is_open_operand(left) || is_open_operand(right) {
            if let Some((_rank, elem)) = tensor_rules::list_matmul_operand(left)
                .or_else(|| tensor_rules::list_matmul_operand(right))
                && !is_numeric(&elem)
                && !is_open_operand(&elem)
            {
                return self.fail_or_recover(
                    SolverTypeError::UnificationFailure {
                        expected: "numeric vector or matrix".to_string(),
                        got: format!("matrix element {}", elem.name()),
                        span: Some(span),
                    },
                    span,
                    Type::Unknown,
                );
            }
            return Ok(self.fresh_meta());
        }
        let (Some((left_rank, left_elem)), Some((right_rank, right_elem))) = (
            tensor_rules::list_matmul_operand(left),
            tensor_rules::list_matmul_operand(right),
        ) else {
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: "Tensor or list<number> or list<list<number>>".to_string(),
                    got: format!("{} @ {}", left.name(), right.name()),
                    span: Some(span),
                },
                span,
                Type::Unknown,
            );
        };
        if (!is_numeric(&left_elem) && !is_open_operand(&left_elem))
            || (!is_numeric(&right_elem) && !is_open_operand(&right_elem))
        {
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: "numeric elements for '@' matrix multiply".to_string(),
                    got: format!("{} and {}", left_elem.name(), right_elem.name()),
                    span: Some(span),
                },
                span,
                Type::Unknown,
            );
        }
        let scalar = if is_meta(&left_elem) || is_meta(&right_elem) {
            let result = self.fresh_meta();
            let constraint = SpannedConstraint::new(
                Constraint::Numeric(BinaryConstraint {
                    left: Box::new(left_elem),
                    right: Box::new(right_elem),
                    result: Some(Box::new(result.clone())),
                    allow_string: false,
                }),
                span,
            );
            if !self.recovery_mode {
                self.inference.subst = solve_spanned(&constraint, &self.inference.subst)
                    .map_err(|error| CoreError::type_error(error, span))?;
            } else {
                self.defer_numeric(constraint);
            }
            self.apply(&result)
        } else if is_numeric(&left_elem) && is_numeric(&right_elem) {
            self.apply(&promote_numeric_rule(&left_elem, &right_elem))
        } else {
            Type::Unknown
        };
        Ok(match (left_rank, right_rank) {
            (1, 1) => scalar,
            (2, 2) => Type::List(Box::new(Type::List(Box::new(scalar)))),
            (2, 1) | (1, 2) => Type::List(Box::new(scalar)),
            _ => Type::Unknown,
        })
    }

    fn infer_equality(&mut self, left: Type, right: Type, span: Span) -> Result<Type, CoreError> {
        match decide_equality(&left, &right) {
            EqualityRule::Numeric => {
                if !self.recovery_mode {
                    self.constrain_numeric(left, right, false, span)?;
                } else {
                    self.defer_numeric(SpannedConstraint::new(
                        Constraint::Numeric(BinaryConstraint {
                            left: Box::new(left),
                            right: Box::new(right),
                            result: None,
                            allow_string: false,
                        }),
                        span,
                    ));
                }
                Ok(Type::Bool)
            }
            EqualityRule::Dynamic => Ok(Type::Bool),
            EqualityRule::Unify => {
                if !self.recovery_mode {
                    self.constrain_eq(left, right, span)?;
                    return Ok(Type::Bool);
                }
                if self.solve_hm(SpannedConstraint::new(
                    Constraint::Eq(Box::new(left), Box::new(right)),
                    span,
                )) {
                    Ok(Type::Bool)
                } else {
                    Ok(Type::Unknown)
                }
            }
            EqualityRule::Incompatible => self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: left.name(),
                    got: right.name(),
                    span: Some(span),
                },
                span,
                Type::Unknown,
            ),
        }
    }

    fn infer_ordering(&mut self, left: Type, right: Type, span: Span) -> Result<Type, CoreError> {
        let scalar = matches!(&left, Type::Scalar(_)) || matches!(&right, Type::Scalar(_));
        if scalar {
            if !self.recovery_mode {
                self.constrain_numeric(left, right, true, span)?;
            } else {
                self.defer_numeric(SpannedConstraint::new(
                    Constraint::Numeric(BinaryConstraint {
                        left: Box::new(left),
                        right: Box::new(right),
                        result: None,
                        allow_string: true,
                    }),
                    span,
                ));
            }
            return Ok(Type::Bool);
        }
        if !left.compatible_with(&right) {
            return self.fail_or_recover(
                SolverTypeError::UnificationFailure {
                    expected: left.name(),
                    got: right.name(),
                    span: Some(span),
                },
                span,
                Type::Unknown,
            );
        }
        if is_numeric(&left) && is_numeric(&right) {
            return Ok(Type::Bool);
        }
        if is_meta(&left) || is_meta(&right) {
            if !self.recovery_mode {
                self.constrain_numeric(left, right, true, span)?;
            } else {
                self.defer_numeric(SpannedConstraint::new(
                    Constraint::Numeric(BinaryConstraint {
                        left: Box::new(left),
                        right: Box::new(right),
                        result: None,
                        allow_string: true,
                    }),
                    span,
                ));
            }
            return Ok(Type::Bool);
        }
        if !self.recovery_mode {
            self.constrain_eq(left, right, span)?;
            return Ok(Type::Bool);
        }
        if self.solve_hm(SpannedConstraint::new(
            Constraint::Eq(Box::new(left), Box::new(right)),
            span,
        )) {
            Ok(Type::Bool)
        } else {
            Ok(Type::Unknown)
        }
    }
}

impl Checker<'_> {
    pub(super) fn infer_closure(
        &mut self,
        _type_params: &[String],
        params: &[HirParam],
        body: &HirStmt,
        span: Span,
    ) -> Result<Type, CoreError> {
        if params.iter().any(|param| param.default.is_some()) {
            return Err(CoreError::unsupported_stmt(
                span,
                "closure default parameters are not supported by the bidirectional core",
            ));
        }
        let mut param_types = Vec::with_capacity(params.len());
        for param in params {
            let ty = match &param.type_hint {
                Some(hint) => self.annotation_type(hint, span)?,
                None => self.fresh_meta(),
            };
            param_types.push(ty);
        }
        let ret = self.fresh_meta();
        self.env.push_scope();
        for (param, ty) in params.iter().zip(&param_types) {
            self.env.define(param.name.clone(), ty.clone());
        }
        self.return_targets.push(ret.clone());
        let body_result = self.check_stmt(body, &ret);
        self.return_targets.pop();
        self.env.pop_scope();
        body_result?;

        let arrow = Type::curried_arrow(&param_types, ret, &EffectRow::Empty);
        let arrow = self.apply(&arrow);
        let free = self.env_free_vars_excluding(None);
        Ok(generalize_scheme(&arrow, &free))
    }

    pub(super) fn infer_stmt(&mut self, stmt: &HirStmt) -> Result<Type, CoreError> {
        match &stmt.kind {
            HirStmtKind::Block(stmts) => self.infer_block(stmts),
            HirStmtKind::Let { .. } => self.infer_let(stmt, None),
            HirStmtKind::Expr(expr) => self.infer_expr(expr),
            HirStmtKind::FnDef { .. } => self.infer_fn_def(stmt),
            HirStmtKind::Public { decl, .. } => self.infer_stmt(decl),
            HirStmtKind::Return(value) => Ok(self.infer_return(value.as_ref(), stmt.span.span)),
            HirStmtKind::Assign { target, value } => Ok(self.infer_assign(target, value, stmt)),
            HirStmtKind::ImplDef { .. } => Ok(self.infer_impl_def(stmt)),
            HirStmtKind::TraitDef { .. } => Ok(self.infer_trait_def(stmt)),
            HirStmtKind::While { cond, body, .. } => Ok(self.infer_while(cond, body)),
            HirStmtKind::Loop {
                var,
                iterable,
                body,
                ..
            } => Ok(self.infer_loop(var, iterable, body)),
            HirStmtKind::StructDef { name, fields, .. } => {
                self.check_struct_field_metadata(stmt.id(), name, fields, stmt.span.span);
                Ok(Type::Nil)
            }
            HirStmtKind::KernelDef {
                name,
                params,
                shared,
                body,
            } => {
                // Kernel bodies are owned by `typeck::kernel`: the scalar domain of a
                // GPU kernel is not the language numeric tower, so the generic walk is
                // deliberately not applied to the body.
                let outcome = crate::typeck::kernel::check_kernel_def(
                    name,
                    params,
                    shared,
                    body,
                    stmt.span.span,
                );
                if let Some(program) = outcome.program {
                    let program = Arc::new(program);
                    self.recorded_kernels
                        .push((stmt.id(), Arc::clone(&program)));
                    self.kernel_programs.insert(name.clone(), program);
                }
                for error in outcome.errors {
                    self.push_hm_error(error);
                }
                Ok(Type::Nil)
            }
            HirStmtKind::MacroDef { params, body, .. } => {
                // A macro body is a live expression: parameters are bound as fresh
                // metavariables and the body is checked in normal mode so unbound
                // names and type mismatches become diagnostics.
                self.push_scope();
                for param in params {
                    let ty = self.fresh_meta();
                    self.bind_current(
                        param.clone(),
                        Binding {
                            mutable: false,
                            ty,
                            callable: None,
                        },
                    );
                }
                let macro_ret = self.fresh_meta();
                self.return_targets.push(macro_ret);
                let _ = self.infer_stmt_or_recover(body);
                self.return_targets.pop();
                self.pop_scope();
                Ok(Type::Nil)
            }
            HirStmtKind::NoGrad { body } => {
                self.no_grad_depth += 1;
                let ty = self.infer_stmt(body);
                self.no_grad_depth = self.no_grad_depth.saturating_sub(1);
                ty
            }
            HirStmtKind::Defer { body } => {
                let _ = self.infer_stmt_or_recover(body);
                Ok(Type::Nil)
            }
            HirStmtKind::Parallel { body } | HirStmtKind::Worker { body, .. } => {
                self.push_scope();
                let worker_ret = self.fresh_meta();
                self.return_targets.push(worker_ret);
                let _ = self.infer_stmt_or_recover(body);
                self.return_targets.pop();
                self.pop_scope();
                Ok(Type::Nil)
            }
            HirStmtKind::Transaction { body, compensation } => {
                self.push_scope();
                let tx_ret = self.fresh_meta();
                self.return_targets.push(tx_ret);
                let _ = self.infer_stmt_or_recover(body);
                let _ = self.infer_stmt_or_recover(compensation);
                self.return_targets.pop();
                self.pop_scope();
                Ok(Type::Nil)
            }
            HirStmtKind::Eval { given, expects, .. } => {
                let _ = self.infer_or_recover(given);
                for expected in expects {
                    let _ = self.infer_or_recover(expected);
                }
                Ok(Type::Nil)
            }
            HirStmtKind::Aggregate { value, .. } => {
                let _ = self.infer_or_recover(value);
                Ok(Type::Nil)
            }
            HirStmtKind::Select { arms } => Ok(self.infer_select(arms)),
            HirStmtKind::TypeAlias { .. }
            | HirStmtKind::EnumDef { .. }
            | HirStmtKind::Module(_)
            | HirStmtKind::Use(_)
            | HirStmtKind::EffectSig { .. }
            | HirStmtKind::Commit
            | HirStmtKind::Rollback
            | HirStmtKind::Break { .. }
            | HirStmtKind::Continue { .. } => Ok(Type::Nil),
        }
    }

    fn infer_block(&mut self, stmts: &[HirStmt]) -> Result<Type, CoreError> {
        self.env.push_scope();
        let result = (|| {
            let mut last = Type::Nil;
            for stmt in stmts {
                last = self.infer_stmt(stmt)?;
            }
            Ok(last)
        })();
        self.env.pop_scope();
        result
    }

    pub(super) fn infer_let(
        &mut self,
        stmt: &HirStmt,
        expected: Option<&Type>,
    ) -> Result<Type, CoreError> {
        let HirStmtKind::Let {
            name,
            mutable,
            type_hint,
            value,
            init_body,
        } = &stmt.kind
        else {
            return Err(CoreError::malformed(
                stmt.span.span,
                "let inference requires a let statement",
            ));
        };
        if init_body.is_some() {
            return Err(CoreError::unsupported_stmt(
                stmt.span.span,
                "let initialization blocks are not supported by the bidirectional core",
            ));
        }
        let annotation = match type_hint {
            Some(hint) => Some(self.annotation_type(hint, stmt.span.span)?),
            None => None,
        };
        let value_ty = match (value, annotation.as_ref(), expected) {
            (Some(expr), Some(ty), _) => {
                self.check_expr(expr, ty)?;
                ty.clone()
            }
            (Some(expr), None, Some(ty)) => {
                self.check_expr(expr, ty)?;
                ty.clone()
            }
            (Some(expr), None, None) => self.infer_expr(expr)?,
            (None, _, _) => Type::Nil,
        };
        let binding_ty = match annotation.as_ref() {
            Some(ty) => ty.clone(),
            None => value_ty.clone(),
        };
        let value_ty = self.apply(&value_ty);
        let resolved_binding = self.apply(&binding_ty);
        let scheme = if value.as_ref().is_some_and(is_generalizable_value) {
            let free = self.env_free_vars_excluding(None);
            generalize_scheme(&resolved_binding, &free)
        } else {
            resolved_binding
        };
        let binding_id = self.arena.intern(scheme.clone());
        self.record_binding(stmt.id(), binding_id);
        self.bind_current(
            name.clone(),
            Binding {
                mutable: *mutable,
                ty: scheme,
                callable: None,
            },
        );
        if let Some(expected) = expected {
            self.constrain_subtype_or_recover(
                value_ty.clone(),
                expected.clone(),
                stmt.span.span,
                None,
            )?;
        }
        Ok(value_ty)
    }

    pub(super) fn predeclare_program(&mut self, program: &HirProgram) -> Result<(), CoreError> {
        if program.has_diagnostics() {
            let span = program
                .stmts
                .first()
                .map_or_else(Span::default, |stmt| stmt.span.span);
            return Err(CoreError::malformed(
                span,
                "HirProgram contains production diagnostics",
            ));
        }
        for stmt in &program.stmts {
            match &stmt.kind {
                HirStmtKind::FnDef { .. } => self.prepare_fn_def(stmt)?,
                HirStmtKind::Public { decl, .. }
                    if matches!(decl.kind, HirStmtKind::FnDef { .. }) =>
                {
                    self.prepare_fn_def(decl)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn prepare_fn_def(&mut self, stmt: &HirStmt) -> Result<(), CoreError> {
        let HirStmtKind::FnDef {
            name,
            type_params: _,
            param_kinds,
            params,
            return_type,
            effect_annotation,
            ..
        } = &stmt.kind
        else {
            return Err(CoreError::malformed(
                stmt.span.span,
                "function preparation requires a function definition",
            ));
        };
        if self.fn_signatures.contains_key(name) {
            return Err(CoreError::malformed(
                stmt.span.span,
                format!("duplicate function definition `{name}`"),
            ));
        }
        if param_kinds
            .iter()
            .any(|(_, kind)| *kind != GenericParamKind::Type)
        {
            return Err(CoreError::unsupported_stmt(
                stmt.span.span,
                "non-type function generic parameters are not supported by the bidirectional core",
            ));
        }
        if params.iter().any(|param| param.default.is_some()) {
            return Err(CoreError::unsupported_stmt(
                stmt.span.span,
                "function default parameters are not supported by the bidirectional core",
            ));
        }
        let mut param_types = Vec::with_capacity(params.len());
        let mut checked_params = Vec::with_capacity(params.len());
        for param in params {
            let (ty, checked) = match &param.type_hint {
                Some(hint) => (self.annotation_type(hint, stmt.span.span)?, true),
                None => (self.fresh_meta(), false),
            };
            param_types.push(ty);
            checked_params.push(checked);
        }
        let (ret, checked_return) = match return_type {
            Some(hint) => (self.annotation_type(hint, stmt.span.span)?, true),
            None => (self.fresh_meta(), false),
        };
        let effect_row = crate::typeck::rules::effects::normalize(
            &effect_annotation.clone().unwrap_or(EffectRow::Empty),
        );
        let provisional = Type::curried_arrow(&param_types, ret.clone(), &effect_row);
        let callable = Callable {
            arity: params.len(),
            required: params.len(),
            checked_params,
            checked_return,
        };
        self.fn_signatures.insert(
            name.clone(),
            FnSignature {
                params: param_types,
                ret,
                type_params: Vec::new(),
                param_kinds: param_kinds.clone(),
                effect_row,
            },
        );
        self.bind_base(
            name.clone(),
            Binding {
                mutable: false,
                ty: provisional,
                callable: Some(callable),
            },
        );
        Ok(())
    }

    pub(super) fn infer_fn_def(&mut self, stmt: &HirStmt) -> Result<Type, CoreError> {
        let HirStmtKind::FnDef {
            name, params, body, ..
        } = &stmt.kind
        else {
            return Err(CoreError::malformed(
                stmt.span.span,
                "function inference requires a function definition",
            ));
        };
        if !self.fn_signatures.contains_key(name) {
            self.prepare_fn_def(stmt)?;
        }
        let signature = self
            .fn_signatures
            .get(name)
            .cloned()
            .expect("prepared function signature must exist");
        self.env.push_scope();
        for (param, ty) in params.iter().zip(&signature.params) {
            // A default value is a real expression in the function's scope; it must
            // be visited (against the parameter type) so it gets a checked conclusion.
            if let Some(default) = &param.default {
                let _ = self.check_or_recover(default, ty);
            }
            self.env.define(param.name.clone(), ty.clone());
        }
        self.return_targets.push(signature.ret.clone());
        let body_result = self.check_stmt(body, &signature.ret);
        self.return_targets.pop();
        self.env.pop_scope();
        body_result?;

        let arrow = Type::curried_arrow(&signature.params, signature.ret, &signature.effect_row);
        let arrow = self.apply(&arrow);
        let free = self.env_free_vars_excluding(Some(name));
        let scheme = generalize_scheme(&arrow, &free);
        self.env.define(name.clone(), scheme.clone());
        let binding_id = self.arena.intern(scheme.clone());
        self.record_binding(stmt.id(), binding_id);
        Ok(scheme)
    }
}
