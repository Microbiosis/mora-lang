//! 方法分派：方法调用、GPU kernel 方法、trait 解析与方法签名应用、tensor 方法规则、效应行感知的接收者分析。

use super::*;

/// 显式转换方法名 → 转换种类。名字本身只是候选，是否成立由
/// `Inferencer::record_method_cast` 的解析证据门禁决定。
fn cast_kind_for_method(method: &str) -> Option<CastKind> {
    CastKind::from_method(method)
}

fn builtin_signature_evidence(receiver: &Type, method: &str) -> bool {
    crate::typeck::methods::method_call_spec(receiver, method).is_some()
}

fn union_method_label(signature: &MethodSignature) -> String {
    match &signature.trait_name {
        Some(trait_name) => format!("{trait_name}::{}", signature.target_key),
        None => format!("inherent::{}", signature.target_key),
    }
}

impl Inferencer {
    /// random 模块方法：未知方法或元数不符是编译期错误；返回签名声明的结果类型。
    pub(crate) fn infer_random_method_call(
        &mut self,
        method: &str,
        arg_types: &[Type],
        span: Span,
    ) -> Option<Type> {
        let Some(label) = crate::common::types::ambient::random_label_for_method(method) else {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!(
                    "known random method: random/{}",
                    crate::common::builtins::RANDOM_METHODS.join("/")
                ),
                got: format!("random.{method}"),
                span: Some(span),
            });
            return Some(Type::Unknown);
        };
        let Some(signature) = self.hm.effect_signatures.get(label).cloned() else {
            return Some(self.hm.fresh_type_var());
        };
        let signature = signature.instantiate(&mut self.hm);
        if signature.params.len() != arg_types.len() {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: signature.params.len(),
                actual: arg_types.len(),
                span,
            });
            return Some(Type::Unknown);
        }
        for (arg_ty, param) in arg_types.iter().zip(signature.params.iter()) {
            if is_unknown_like(arg_ty) || !is_covered_type(param) {
                continue;
            }
            let _ = self.constrain_subtype(arg_ty.clone(), param.clone(), span, None);
        }
        Some(self.hm.subst.apply(&signature.result))
    }

    /// 原位修改/微分纯度检查用的资源标记更新（与旧 HM update_tensor_resource_flags 同口径）。
    pub(crate) fn update_tensor_resource_flags(&mut self, name: &str, value: &HirExpr) {
        if self.expr_produces_grad_tensor(value) {
            self.grad_tracked_tensors.insert(name.to_string());
        } else {
            self.grad_tracked_tensors.remove(name);
        }
        if self.expr_produces_tensor_view(value) {
            self.view_aliased_tensors.insert(name.to_string());
            if let Some(source) = tensor_view_source_var(value)
                && source != name
            {
                self.aliased_source_tensors.insert(source);
            }
        } else {
            self.view_aliased_tensors.remove(name);
            self.aliased_source_tensors.remove(name);
        }
        if let HirExprKind::Variable(source) = &value.kind
            && source != name
            && self
                .lookup(source)
                .map(|binding| self.hm.subst.apply(&binding.ty))
                .is_some_and(|ty| matches!(ty, Type::Tensor { .. }))
        {
            self.aliased_source_tensors.insert(source.clone());
            self.aliased_source_tensors.insert(name.to_string());
        }
    }

    /// 表达式是否产生梯度跟踪张量。
    pub(crate) fn expr_produces_grad_tensor(&self, expr: &HirExpr) -> bool {
        if self.no_grad_depth > 0 {
            return false;
        }
        match &expr.kind {
            HirExprKind::Variable(name) => self.grad_tracked_tensors.contains(name),
            HirExprKind::TensorSlice { target, .. } => self.expr_produces_grad_tensor(target),
            HirExprKind::Call {
                callee: HirCallee::Name(name),
                args,
                named_args,
            }
            | HirExprKind::Call {
                callee: HirCallee::GenericName { name, .. },
                args,
                named_args,
            } => {
                if let Some((_, value)) = named_args.iter().find(|(key, _)| key == "requires_grad")
                {
                    return matches!(value.kind, HirExprKind::Literal(Literal::Bool(true, _)));
                }
                let short = name.strip_prefix("Tensor::").unwrap_or(name.as_str());
                if name == "DynTensor::pack" || name == "dyn_tensor::pack" {
                    return args
                        .first()
                        .or_else(|| named_args.first().map(|(_, v)| v))
                        .is_some_and(|v| self.expr_produces_grad_tensor(v));
                }
                if matches!(short, "embedding" | "rope") {
                    if let Some(first) = args.first() {
                        return self.expr_produces_grad_tensor(first);
                    }
                    let target_key = if short == "embedding" { "weight" } else { "x" };
                    if let Some((_, val)) = named_args.iter().find(|(k, _)| k == target_key) {
                        return self.expr_produces_grad_tensor(val);
                    }
                    return false;
                }
                let index = match short {
                    "tensor" | "from_list" | "zeros" | "ones" | "randn" | "rand" => 3,
                    "full" => 4,
                    "eye" | "arange" => 4,
                    _ => return false,
                };
                if matches!(short, "eye" | "arange") {
                    return args.iter().any(|arg| {
                        matches!(arg.kind, HirExprKind::Literal(Literal::Bool(true, _)))
                    });
                }
                matches!(
                    args.get(index).map(|arg| &arg.kind),
                    Some(HirExprKind::Literal(Literal::Bool(true, _)))
                )
            }
            HirExprKind::MethodCall {
                receiver,
                method,
                args,
                ..
            } => match method.as_str() {
                "with_grad" => match args.first().map(|arg| &arg.kind) {
                    None | Some(HirExprKind::Literal(Literal::Bool(true, _))) => true,
                    Some(HirExprKind::Literal(Literal::Bool(false, _))) => false,
                    _ => true,
                },
                "reshape" | "transpose" | "contiguous" | "to" | "to_dtype" | "to_device"
                | "abs" | "sqrt" | "exp" | "ln" | "log" | "relu" | "gelu" | "silu" | "tanh"
                | "sigmoid" | "softmax" | "log_softmax" | "rms_norm" | "layer_norm"
                | "index_select" | "rope" | "into_dyn" => self.expr_produces_grad_tensor(receiver),
                _ => false,
            },
            HirExprKind::Binary { left, right, .. } => {
                self.expr_produces_grad_tensor(left) || self.expr_produces_grad_tensor(right)
            }
            _ => false,
        }
    }

    /// 表达式是否是零拷贝视图（转置/reshape/切片）。
    pub(crate) fn expr_produces_tensor_view(&self, expr: &HirExpr) -> bool {
        match &expr.kind {
            HirExprKind::Variable(name) => self.view_aliased_tensors.contains(name),
            HirExprKind::TensorSlice { .. } | HirExprKind::Index { .. } => true,
            HirExprKind::MethodCall {
                receiver, method, ..
            } => match method.as_str() {
                "transpose" | "reshape" => true,
                "contiguous" | "to" | "to_dtype" | "to_device" => false,
                "with_grad" => self.expr_produces_tensor_view(receiver),
                _ => false,
            },
            _ => false,
        }
    }

    /// 表达式是否是已被别名引用的源张量。
    pub(crate) fn expr_is_aliased_source(&self, expr: &HirExpr) -> bool {
        match &expr.kind {
            HirExprKind::Variable(name) => self.aliased_source_tensors.contains(name),
            HirExprKind::MethodCall {
                receiver, method, ..
            } if method == "with_grad" => self.expr_is_aliased_source(receiver),
            _ => false,
        }
    }

    /// Tensor 方法规则入口；NotApplicable 时返回 None 让调用方继续原有查表链。
    pub(crate) fn infer_tensor_method_rule(
        &mut self,
        receiver: &Type,
        method: &str,
        args: &[MethodArg],
        span: Span,
    ) -> Option<Type> {
        let outcome = tensor_rules::tensor_method_rule(receiver, method, args, span, &mut self.hm);
        self.apply_method_outcome(outcome, span)
    }

    /// 应用 Tensor 方法规则结论；Invalid 已由规则给出诊断。
    pub(crate) fn apply_method_outcome(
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

    /// 规则结果模板里的 `Symbolic("_")` 维度占位替换成新的推断维度变量。
    pub(crate) fn materialize_fresh_dims(&mut self, ty: Type) -> Type {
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

    pub(crate) fn materialize_shape_dims(&mut self, shape: ShapeType) -> ShapeType {
        match shape {
            ShapeType::Ranked(dims) => ShapeType::Ranked(
                dims.into_iter()
                    .map(|dim| self.materialize_dim(dim))
                    .collect(),
            ),
            other => other,
        }
    }

    pub(crate) fn materialize_dim(&mut self, dim: DimExpr) -> DimExpr {
        match dim {
            DimExpr::Symbolic(name) if name == "_" => match self.hm.fresh_type_var_id() {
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

    /// HIR 实参 → Tensor 方法规则的实参摘要（类型 + 字面量 + 可读出的维度）。
    pub(crate) fn tensor_method_arg(
        &self,
        expr: &HirExpr,
        ty: Type,
        shape_symbols: &HashSet<String>,
    ) -> MethodArg {
        let mut arg = match rule_static_value(expr) {
            Some(value) => MethodArg::literal(ty, value),
            None => MethodArg::new(ty),
        };
        if let Some(dim) = self.dim_of_expr(expr, shape_symbols) {
            arg = arg.with_dim(dim);
        }
        if let HirExprKind::List(items) = &expr.kind {
            let mut dims = Vec::with_capacity(items.len());
            for item in items {
                let Some(dim) = self.dim_of_expr(item, shape_symbols) else {
                    return arg;
                };
                dims.push(dim);
            }
            arg = arg.with_dims(dims);
        }
        if let Some(dtype) = self.expr_static_dtype_provenance(expr) {
            arg = arg.with_dtype_override(dtype);
        }
        if let Some(device) = self.expr_static_device_provenance(expr) {
            arg = arg.with_device_override(device);
        }
        arg
    }

    /// 表达式可读出的维度表达式：整数字面量、形状符号 / const 泛型名、四则组合。
    pub(crate) fn dim_of_expr(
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
                    BinaryOp::Add => crate::common::types::DimOp::Add,
                    BinaryOp::Sub => crate::common::types::DimOp::Sub,
                    BinaryOp::Mul => crate::common::types::DimOp::Mul,
                    BinaryOp::Div => crate::common::types::DimOp::Div,
                    _ => return None,
                };
                let left = self.dim_of_expr(left, shape_symbols)?;
                let right = self.dim_of_expr(right, shape_symbols)?;
                Some(DimExpr::BinOp(dim_op, Box::new(left), Box::new(right)).simplify())
            }
            _ => None,
        }
    }

    fn resolved_method_effect_key(
        &self,
        receiver: &Type,
        method: &str,
        signature: &MethodSignature,
    ) -> Option<crate::typeck::rules::traits::MethodEffectKey> {
        let key = signature.method_effect_key.clone()?;
        let crate::typeck::rules::traits::MethodEffectKey::TraitDefault { trait_name, .. } = &key
        else {
            return Some(key);
        };
        if matches!(receiver, Type::Trait { .. } | Type::TraitObject { .. }) {
            return Some(key);
        }
        let records = crate::typeck::rules::traits::most_specific_matches(
            self.visible_impl_records
                .iter()
                .filter(|record| self.trait_chain_contains(&record.trait_name, trait_name)),
            receiver,
            |record| &record.receiver_ty,
            |record| record.key.as_str(),
        );
        match records.as_slice() {
            [record] => Some(crate::typeck::rules::traits::MethodEffectKey::Impl(
                crate::typeck::rules::traits::ImplMethodKey::trait_impl(
                    trait_name,
                    &record.target_type,
                    method,
                    &record.key,
                ),
            )),
            records
                if records
                    .iter()
                    .map(|record| record.trait_name.as_str())
                    .collect::<HashSet<_>>()
                    .len()
                    > 1 =>
            {
                // Distinct roots that reach the same declaration share one effect
                // key. Projecting through either diamond path would invent two
                // identities for one default method body.
                Some(key)
            }
            _ => None,
        }
    }

    fn record_dispatch_resolution(
        &mut self,
        call_id: NodeIdRef,
        receiver: &Type,
        method: &str,
        resolution: &MethodResolution,
    ) {
        let conclusion = match resolution {
            MethodResolution::Registered(signature) => {
                if let Some(trait_name) = &signature.trait_name {
                    self.recorded_trait_resolutions.push((
                        call_id,
                        PendingTraitResolution {
                            receiver: receiver.clone(),
                            trait_name: trait_name.clone(),
                            method: method.to_string(),
                            surface: crate::common::results::TraitDispatchSurface::for_receiver(
                                receiver,
                            ),
                        },
                    ));
                    PendingMethodResolution {
                        receiver: receiver.clone(),
                        method: method.to_string(),
                        owner: crate::common::results::MethodOwner::Trait(trait_name.clone()),
                        member: crate::common::results::MethodMember::Method,
                        method_effect_key: self
                            .resolved_method_effect_key(receiver, method, signature),
                        has_builtin_signature: false,
                    }
                } else {
                    PendingMethodResolution {
                        receiver: receiver.clone(),
                        method: method.to_string(),
                        owner: crate::common::results::MethodOwner::Inherent,
                        member: crate::common::results::MethodMember::Method,
                        method_effect_key: self
                            .resolved_method_effect_key(receiver, method, signature),
                        has_builtin_signature: false,
                    }
                }
            }
            MethodResolution::External(_) => PendingMethodResolution {
                receiver: receiver.clone(),
                method: method.to_string(),
                owner: crate::common::results::MethodOwner::External,
                member: crate::common::results::MethodMember::Method,
                method_effect_key: None,
                has_builtin_signature: builtin_signature_evidence(receiver, method),
            },
            MethodResolution::Ambiguous(_) => return,
        };
        self.recorded_method_resolutions.push((call_id, conclusion));
    }

    pub(crate) fn record_field_resolution(
        &mut self,
        field_id: NodeIdRef,
        receiver: &Type,
        field: &str,
    ) {
        self.recorded_method_resolutions.push((
            field_id,
            PendingMethodResolution {
                receiver: receiver.clone(),
                method: field.to_string(),
                owner: crate::common::results::MethodOwner::External,
                member: crate::common::results::MethodMember::Field,
                method_effect_key: None,
                has_builtin_signature: false,
            },
        ));
    }

    /// 方法调用：推断接收者与全部实参 → 查表 → 对实参施加约束 → 返回类型。
    ///
    /// 查表链只有一份实现（见 [`Self::resolve_method`]）：本模块登记的 impl/trait
    /// 方法优先，其次复用已落地的纯函数方法表。查表未命中时交给
    /// [`Self::receiver_has_closed_method_set`] 判定：静态已知接收者上的未知方法名
    /// 报静态错误；只有接收者含动态/未定成分（Any/Unknown/TypeVar/TraitObject/
    /// 模块对象/并集含开放成员）时才保持静默。
    pub(crate) fn infer_method_call(
        &mut self,
        call_id: NodeIdRef,
        receiver: &HirExpr,
        method: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let result =
            self.infer_method_call_inner(call_id, receiver, method, args, named_args, span);
        self.record_method_cast(call_id, receiver, method, args, named_args, &result);
        result
    }

    /// 记录有解析证据的方法型显式转换。
    ///
    /// 两道门禁缺一不可：调用点必须真的命中**内建**分派（`MethodOwner::External`，
    /// 用户声明的固有/trait 方法不算），并且方法签名表登记了该接收者上的这个内建
    /// 方法。只按方法名判定会把用户自己写的 `to_int` 误报成转换结论。
    fn record_method_cast(
        &mut self,
        call_id: NodeIdRef,
        _receiver: &HirExpr,
        method: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        result: &Type,
    ) {
        let Some(kind) = cast_kind_for_method(method) else {
            return;
        };
        let Some(resolution) = self
            .recorded_method_resolutions
            .iter()
            .rev()
            .find(|(id, _)| *id == call_id)
            .map(|(_, resolution)| resolution.clone())
        else {
            return;
        };
        if resolution.owner != MethodOwner::External {
            return;
        }
        if crate::typeck::methods::method_call_spec(&resolution.receiver, method).is_none() {
            return;
        }
        let plan = crate::typeck::rules::numeric::method_plan(
            kind,
            &resolution.receiver,
            result,
            args,
            named_args,
        )
        .ok()
        .flatten();
        self.recorded_casts.push((
            call_id,
            PendingCastConclusion {
                source: resolution.receiver,
                target: result.clone(),
                kind,
                plan,
            },
        ));
    }

    /// 记录有解析证据的自由函数型转换（`int(x)` / `float(x)`）。
    ///
    /// 名字被用户声明遮蔽时调用点解析到的是用户函数，不是内建转换，因此不记录；
    /// 内建签名表里没有这个名字时同样不记录。
    pub(crate) fn record_call_cast(
        &mut self,
        call_id: NodeIdRef,
        callee: &HirCallee,
        args: &[HirExpr],
        result: &Type,
    ) {
        let HirCallee::Name(name) = callee else {
            return;
        };
        let kind = match name.as_str() {
            "int" => CastKind::ToInt,
            "float" => CastKind::ToFloat,
            _ => return,
        };
        if !self.is_builtin_value_binding(name) {
            return;
        }
        if crate::common::builtins::lookup_builtin(name).is_none() {
            return;
        }
        let Some(argument) = args.first() else {
            return;
        };
        let Some(source) = self.lookup_recorded_expr_type(argument.id()) else {
            return;
        };
        let plan = crate::typeck::rules::numeric::method_plan(kind, &source, result, &[], &[])
            .ok()
            .flatten();
        self.recorded_casts.push((
            call_id,
            PendingCastConclusion {
                source,
                target: result.clone(),
                kind,
                plan,
            },
        ));
    }

    /// `dyn Trait` 强制转换：结论由本节点自身的构造决定，不依赖任何名字。
    pub(crate) fn record_dyn_trait_cast(
        &mut self,
        call_id: NodeIdRef,
        inner: &HirExpr,
        result: &Type,
    ) {
        let Some(source) = self.lookup_recorded_expr_type(inner.id()) else {
            return;
        };
        self.recorded_casts.push((
            call_id,
            PendingCastConclusion {
                source,
                target: result.clone(),
                kind: CastKind::DynTrait,
                plan: None,
            },
        ));
    }

    fn infer_method_call_inner(
        &mut self,
        call_id: NodeIdRef,
        receiver: &HirExpr,
        method: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let receiver_ty = self.infer_expr(receiver);
        let mut arg_types = Vec::with_capacity(args.len());
        let mut arg_spans = Vec::with_capacity(args.len());
        for arg in args {
            arg_types.push(self.infer_expr(arg));
            arg_spans.push(arg.span.span);
        }
        let mut named_arg_types = Vec::with_capacity(named_args.len());
        for (name, arg) in named_args {
            named_arg_types.push((name.clone(), self.infer_expr(arg), arg.span.span));
        }
        let resolved_receiver = self.hm.subst.apply(&receiver_ty);
        // GPU kernel 接收者：`.launch` / `.emit_*` / `.name` / `.params` 的元数、
        // 实参契约与静态几何复验都来自 `typeck::kernel`（规则单一事实源），
        // 这里只负责把返回的期望类型施加成 HM 约束。
        if let Type::GpuKernel(signature) = &resolved_receiver {
            let signature = signature.clone();
            self.recorded_method_resolutions.push((
                call_id,
                PendingMethodResolution {
                    receiver: resolved_receiver.clone(),
                    method: method.to_string(),
                    owner: crate::common::results::MethodOwner::External,
                    member: crate::common::results::MethodMember::Method,
                    method_effect_key: None,
                    has_builtin_signature: builtin_signature_evidence(&resolved_receiver, method),
                },
            ));
            return self.infer_gpu_kernel_method(
                receiver,
                signature.as_deref(),
                method,
                args,
                &arg_types,
                &arg_spans,
                named_args.len(),
                span,
            );
        }
        // memory_pool 静态配额检查（旧 HM 同口径，字面量可判时拒绝超配额分配）。
        if matches!(&resolved_receiver, Type::MemoryPool) {
            self.check_memory_pool_method_quota(receiver, method, args, span);
        }
        // Check 4（资源安全）：梯度跟踪张量与视图/别名源不得原地修改。
        if matches!(method, "fill_" | "add_" | "mul_") {
            if self.expr_produces_grad_tensor(receiver) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "non-differentiable tensor for in-place mutation".to_string(),
                    got: format!(
                        "cannot perform in-place '{method}' on a gradient-tracked tensor (requires_grad=true)"
                    ),
                    span: Some(span),
                });
                return Type::Unknown;
            }
            if self.expr_produces_tensor_view(receiver) || self.expr_is_aliased_source(receiver) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "unique contiguous owning tensor for in-place mutation".to_string(),
                    got: format!(
                        "cannot perform in-place '{method}' on an aliased or strided tensor view (call .contiguous() first)"
                    ),
                    span: Some(span),
                });
                return Type::Unknown;
            }
            if let HirExprKind::Variable(name) = &receiver.kind
                && let Some((names, mutated)) = self.active_fn_mut_stack.last_mut()
                && let Some(position) = names.iter().position(|param| param == name)
            {
                mutated.insert(position);
            }
        }
        // Tensor 方法规则优先：形状/dtype/device 代数只有 tensor_rules 一份实现，
        // 本处只负责把实参类型 / 字面量 / 维度表达式交给规则并应用其约束。
        if let Type::Tensor { shape, .. } = &resolved_receiver {
            let shape_symbols = collect_shape_symbols(shape);
            let method_args: Vec<MethodArg> = args
                .iter()
                .zip(arg_types.iter())
                .map(|(arg, ty)| self.tensor_method_arg(arg, ty.clone(), &shape_symbols))
                .collect();
            if let Some(result) =
                self.infer_tensor_method_rule(&resolved_receiver, method, &method_args, span)
            {
                self.recorded_method_resolutions.push((
                    call_id,
                    PendingMethodResolution {
                        receiver: resolved_receiver.clone(),
                        method: method.to_string(),
                        owner: crate::common::results::MethodOwner::External,
                        member: crate::common::results::MethodMember::Method,
                        method_effect_key: None,
                        has_builtin_signature: builtin_signature_evidence(
                            &resolved_receiver,
                            method,
                        ),
                    },
                ));
                return result;
            }
        }
        // 模块方法：math/linalg/stats 在 Tensor/硬件标量实参上的规则，以及
        // random 模块的 ambient 效果契约（未知方法 / 元数 / 返回类型）。
        match &resolved_receiver {
            Type::BuiltinModule(module) => {
                if let Some(outcome) = crate::typeck::methods::module_method_rule(
                    module,
                    method,
                    &arg_types,
                    span,
                    &mut self.hm,
                ) && let Some(result) = self.apply_method_outcome(outcome, span)
                {
                    self.recorded_method_resolutions.push((
                        call_id,
                        PendingMethodResolution {
                            receiver: resolved_receiver.clone(),
                            method: method.to_string(),
                            owner: crate::common::results::MethodOwner::External,
                            member: crate::common::results::MethodMember::Method,
                            method_effect_key: None,
                            has_builtin_signature: builtin_signature_evidence(
                                &resolved_receiver,
                                method,
                            ),
                        },
                    ));
                    return result;
                }
            }
            Type::RandomModule => {
                if let Some(result) = self.infer_random_method_call(method, &arg_types, span) {
                    self.recorded_method_resolutions.push((
                        call_id,
                        PendingMethodResolution {
                            receiver: resolved_receiver.clone(),
                            method: method.to_string(),
                            owner: crate::common::results::MethodOwner::External,
                            member: crate::common::results::MethodMember::Method,
                            method_effect_key: None,
                            has_builtin_signature: builtin_signature_evidence(
                                &resolved_receiver,
                                method,
                            ),
                        },
                    ));
                    return result;
                }
            }
            _ => {}
        }
        match self.resolve_method(&resolved_receiver, method) {
            Some(MethodResolution::Ambiguous(traits)) => {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "unambiguous method dispatch".to_string(),
                    got: format!(
                        "ambiguous method '{method}' on '{}': applicable traits {}",
                        resolved_receiver.name(),
                        traits.join(", ")
                    ),
                    span: Some(span),
                });
                Type::Unknown
            }
            Some(resolution) => {
                self.record_dispatch_resolution(call_id, &resolved_receiver, method, &resolution);
                match resolution {
                    MethodResolution::Registered(signature) => self.apply_method_signature(
                        signature.as_ref(),
                        &resolved_receiver,
                        &arg_types,
                        &arg_spans,
                        &named_arg_types,
                    ),
                    MethodResolution::External(ret) => {
                        // 内建方法（`split` / `reduce` / 模块方法……）的 arity 与形参契约
                        // 来自 dispatch 签名表（经 typeck::methods 的 facade 投影）。
                        let scalar_numeric =
                            crate::common::numeric_cast::is_numeric_scalar_receiver(
                                &resolved_receiver,
                            );
                        let scalar_dtype_method =
                            scalar_numeric && matches!(method, "to_dtype" | "to");
                        let scalar_conversion_method = scalar_numeric
                            && matches!(method, "to_dtype" | "to" | "to_int" | "to_float");
                        if scalar_conversion_method
                            && self.check_scalar_conversion_named_args(
                                &resolved_receiver,
                                method,
                                arg_types.len(),
                                &named_arg_types,
                            )
                        {
                            return Type::Unknown;
                        }
                        let mut dispatch_arg_types = arg_types.clone();
                        let mut dispatch_arg_spans = arg_spans.clone();
                        if scalar_dtype_method {
                            dispatch_arg_types
                                .extend(named_arg_types.iter().map(|(_, ty, _)| ty.clone()));
                            dispatch_arg_spans
                                .extend(named_arg_types.iter().map(|(_, _, span)| *span));
                        }
                        if self.check_dispatch_method_call(
                            &resolved_receiver,
                            method,
                            &dispatch_arg_types,
                            &dispatch_arg_spans,
                            span,
                        ) {
                            return Type::Unknown;
                        }
                        if scalar_dtype_method {
                            return crate::typeck::rules::numeric::dtype_method_result(
                                crate::typeck::rules::numeric::static_dtype_arg(args, named_args),
                            );
                        }
                        let applied = self.hm.subst.apply(&ret);
                        if is_unknown_like(&applied) {
                            // 方法表只登记了「未知返回」时，退回 dispatch 签名的结果类型
                            // （同一份数据，不另建表）。
                            if let Some(spec) =
                                crate::typeck::methods::method_call_spec(&resolved_receiver, method)
                            {
                                let instantiated = self.hm.instantiate_if_forall(&spec.return_type);
                                let spec_ret = self.hm.subst.apply(&instantiated);
                                if !is_unknown_like(&spec_ret) {
                                    return spec_ret;
                                }
                            }
                            Type::Unknown
                        } else {
                            applied
                        }
                    }
                    MethodResolution::Ambiguous(_) => Type::Unknown,
                }
            }
            None => {
                // 1) 封闭传输类型（TCP/TLS 监听器与流）保留原有专有诊断文案。
                if closed_transport_rejects_method(&resolved_receiver) {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!("valid method on '{}'", resolved_receiver.name()),
                        got: format!("unknown method '.{method}()'"),
                        span: Some(span),
                    });
                    return Type::Unknown;
                }
                // 2) 名义 struct 实例的运行期成员：字段（0 实参读值 / 带实参按可调用
                //    字段调用）与内建反射/参数状态。方法调用优先匹配已登记的 impl；
                //    纯字段访问由 HIR Field / ProjectField 表达，不经过方法分派。
                if let Some(field_ty) = self.struct_field_type(&resolved_receiver, method) {
                    self.recorded_method_resolutions.push((
                        call_id,
                        PendingMethodResolution {
                            receiver: resolved_receiver.clone(),
                            method: method.to_string(),
                            owner: crate::common::results::MethodOwner::External,
                            member: crate::common::results::MethodMember::Field,
                            method_effect_key: None,
                            has_builtin_signature: false,
                        },
                    ));
                    if args.is_empty() && named_args.is_empty() {
                        return field_ty;
                    }
                    if named_args.is_empty()
                        && let Some((params, ret)) = arrow_signature(&field_ty, args.len())
                    {
                        for (index, arg_ty) in arg_types.iter().enumerate() {
                            let Some(param) = params.get(index).cloned() else {
                                continue;
                            };
                            if is_unknown_like(arg_ty)
                                || !is_covered_type(arg_ty)
                                || is_unknown_like(&param)
                                || !is_covered_type(&param)
                            {
                                continue;
                            }
                            let Some(arg_span) = arg_spans.get(index).copied() else {
                                continue;
                            };
                            let _ = self.constrain_subtype(
                                arg_ty.clone(),
                                param,
                                arg_span,
                                Some(format!(
                                    "struct 字段 '{method}' 的实参 #{index} 与形参类型不一致"
                                )),
                            );
                        }
                        let applied = self.hm.subst.apply(&ret);
                        return if is_unknown_like(&applied) {
                            Type::Unknown
                        } else {
                            applied
                        };
                    }
                    // 字段存在但实参形态不可判定（非箭头字段 / 具名实参）：保持 Unknown，
                    // 不落到「未知方法名」——字段本身是运行期真实存在的成员。
                    return Type::Unknown;
                }
                if let Some(ty) = self.infer_struct_instance_builtin(
                    &resolved_receiver,
                    method,
                    args.len(),
                    named_args.len(),
                ) {
                    self.recorded_method_resolutions.push((
                        call_id,
                        PendingMethodResolution {
                            receiver: resolved_receiver.clone(),
                            method: method.to_string(),
                            owner: crate::common::results::MethodOwner::External,
                            member: crate::common::results::MethodMember::Method,
                            method_effect_key: None,
                            has_builtin_signature: builtin_signature_evidence(
                                &resolved_receiver,
                                method,
                            ),
                        },
                    ));
                    return ty;
                }
                // 3) 查表链未命中：仍按签名表核对 arity（方法表只登记返回类型的旧条目）。
                let _ = self.check_dispatch_method_call(
                    &resolved_receiver,
                    method,
                    &arg_types,
                    &arg_spans,
                    span,
                );
                // 4) 静态已知接收者的方法集合封闭：未知方法名是静态错误，不再留到
                //    运行期（unknown method）。保留运行期判定的接收者见
                //    [receiver_has_closed_method_set] 的文档与 ADR strong-typing-policy：
                //    - Any / Unknown / TypeVar / TraitObject：显式动态值 / dyn 运行期分派；
                //    - 模块对象：模块规则覆盖，未知方法由运行期报错（d337）；
                //    - Bool / Char / Nil：方法集为空且现有护栏钉住运行期错误形态。
                if receiver_has_closed_method_set(&resolved_receiver) {
                    if matches!(resolved_receiver, Type::DynTensor)
                        && crate::typeck::builtin_methods::is_tensor_only_method(method)
                    {
                        self.push_hm_error(HmTypeError::UnificationFailure {
                            expected: format!(
                                "statically unpacked Tensor<D, S, Dev> for '.{method}()' (use `unpack ... as x: Tensor<D, S, Dev> in ... end` first)"
                            ),
                            got: format!("DynTensor.{method}()"),
                            span: Some(span),
                        });
                        return Type::Unknown;
                    }
                    let available = self.available_method_names(&resolved_receiver);
                    let hint = if available.is_empty() {
                        String::new()
                    } else {
                        format!("; available methods: {}", available.join(", "))
                    };
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!("known method on '{}'", resolved_receiver.name()),
                        got: format!("unknown method '.{method}()'{hint}"),
                        span: Some(span),
                    });
                    return Type::Unknown;
                }
                Type::Unknown
            }
        }
    }

    /// 名义 struct 实例的字段类型（运行期字段读取先于 impl/内建判定）。
    ///
    /// 事实来源：runtime/vm/builtins.rs 的 Value::StructInstance 分支第 1 步 ——
    /// 0 实参调用读同名字段；带实参时把字段值当可调用值调用。类型代换与
    /// `infer_field` 同一口径（泛型实参代换后应用当前替换）。
    pub(crate) fn struct_field_type(&self, receiver_ty: &Type, field: &str) -> Option<Type> {
        let Type::Concrete { name, generics, .. } = receiver_ty else {
            return None;
        };
        let layout = self.struct_layouts.get(name)?;
        let field_ty = layout.fields.get(field)?;
        let mapping = self.ordered_generic_mapping(
            &layout.param_kinds,
            &layout.type_params,
            &layout.const_params,
            generics,
        );
        let substituted = substitute_type_params(field_ty, &mapping);
        Some(self.hm.subst.apply(&substituted))
    }

    /// 名义 struct 实例上的运行期内建成员（反射 / JSON 投影 / 参数状态）。
    ///
    /// 事实来源：runtime/vm/builtins.rs 的 Value::StructInstance 分支 ——
    /// to_dict / schema / tags / json / parameters / named_parameters / state_dict /
    /// load_state_dict / to_device。实参形态与运行期一致时才给结论；返回 None 表示
    /// 该方法名不属于这组内建（或元数不符），由调用方按未知方法名收口。
    pub(crate) fn infer_struct_instance_builtin(
        &self,
        receiver_ty: &Type,
        method: &str,
        arg_count: usize,
        named_arg_count: usize,
    ) -> Option<Type> {
        if !matches!(receiver_ty, Type::Concrete { .. }) {
            return None;
        }
        let arg_total = arg_count + named_arg_count;
        match method {
            "to_dict" | "schema" | "tags" | "json" | "parameters" if arg_total == 0 => {
                Some(match method {
                    "to_dict" | "schema" => Type::Dict(Box::new(Type::String), Box::new(Type::Any)),
                    "tags" => Type::Dict(
                        Box::new(Type::String),
                        Box::new(Type::Dict(Box::new(Type::String), Box::new(Type::String))),
                    ),
                    "json" => Type::String,
                    _ => Type::List(Box::new(Type::any_tensor())),
                })
            }
            "named_parameters" | "state_dict" if arg_total <= 1 => Some(Type::Dict(
                Box::new(Type::String),
                Box::new(Type::any_tensor()),
            )),
            "load_state_dict" if arg_total == 1 || arg_total == 2 => Some(receiver_ty.clone()),
            "to_device" if arg_total == 1 => Some(receiver_ty.clone()),
            _ => None,
        }
    }

    /// 未知方法诊断里的「可用方法」清单：内置方法名表 + 接收者匹配的 impl/trait 方法。
    ///
    /// 只用于诊断提示，不参与判断；顺序排序去重，保证输出稳定。
    pub(crate) fn available_method_names(&self, receiver: &Type) -> Vec<String> {
        let mut names: Vec<String> = crate::typeck::builtin_methods::builtin_method_names(receiver)
            .into_iter()
            .map(str::to_string)
            .collect();
        for signature in self
            .inherent_methods
            .iter()
            .chain(self.trait_impl_methods.iter())
        {
            if signature.has_self && receiver_matches_target_key(receiver, &signature.target_key) {
                names.push(signature.name.clone());
            }
        }
        names.sort();
        names.dedup();
        names
    }

    /// GPU kernel 方法调用：规则来自 [`crate::typeck::kernel`]，本处只施加约束。
    ///
    /// 顺序与旧 HM 一致：先校元数/方法名（规则直接给诊断），再约束维度槽位
    /// （`int | list<int>`），再按 kernel 形参种类约束实参（buffer 的 DType 精确
    /// 匹配 + 全部 buffer 共享同一设备元变量），最后按静态几何复验共享内存边界。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn infer_gpu_kernel_method(
        &mut self,
        receiver: &HirExpr,
        signature: Option<&[crate::common::kernel_ir::KernelParamType]>,
        method: &str,
        args: &[HirExpr],
        arg_types: &[Type],
        arg_spans: &[Span],
        named_arg_count: usize,
        span: Span,
    ) -> Type {
        let rule = match crate::typeck::kernel::gpu_kernel_method_rule(
            method,
            signature,
            args.len(),
            named_arg_count > 0,
            span,
        ) {
            Ok(rule) => rule,
            Err(error) => {
                self.push_hm_error(error);
                return Type::Unknown;
            }
        };
        // 维度槽位：单个整数或整数列表（1D/2D/3D 发射几何）。
        let dimension_ty = Type::Union(vec![Type::Int, Type::List(Box::new(Type::Int))]);
        for &index in &rule.dimension_args {
            let (Some(ty), Some(arg_span)) = (arg_types.get(index), arg_spans.get(index)) else {
                continue;
            };
            if is_unknown_like(ty) || !is_covered_type(ty) {
                continue;
            }
            let _ = self.constrain_subtype(
                ty.clone(),
                dimension_ty.clone(),
                *arg_span,
                Some(format!("kernel.{method} 的维度实参必须是 int 或 list<int>")),
            );
        }
        // kernel 实参：buffer 共享一个设备元变量，DType 必须精确等于形参种类。
        let mut shared_device: Option<TypeVarId> = None;
        for (index, expectation) in &rule.expected {
            let Some(arg_ty) = arg_types.get(*index) else {
                continue;
            };
            let arg_span = arg_spans.get(*index).copied().unwrap_or(span);
            let expected = match expectation {
                KernelArgExpectation::Buffer(dtype) => {
                    // 同一 launch 的全部 buffer 共用一个设备元变量：既校验
                    // 「全部 buffer 同设备」，又不把设备钉死成某一台。
                    let device = match &shared_device {
                        Some(id) => DeviceType::Var(id.clone()),
                        None => {
                            let id = self.hm.fresh_type_var_id();
                            shared_device = Some(id.clone());
                            DeviceType::Var(id)
                        }
                    };
                    Type::Tensor {
                        dtype: Box::new(dtype.clone()),
                        shape: ShapeType::Unranked(None),
                        device,
                    }
                }
                KernelArgExpectation::Scalar(types) => Type::Union(types.clone()),
            };
            if is_unknown_like(arg_ty) || !is_covered_type(arg_ty) || !is_covered_type(&expected) {
                continue;
            }
            let _ = self.constrain_subtype(
                arg_ty.clone(),
                expected,
                arg_span,
                Some(format!(
                    "kernel.{method} 实参 #{} 必须匹配形参类型（buffer 的 DType 必须精确一致，且全部 buffer 必须同设备）",
                    index + 1
                )),
            );
        }
        // 定义点已按「未知几何」验证过；静态几何已知时按该几何再验证一次
        // （同一 kernel 在 block=32 越界、block=16 合法是正常结论）。
        if let Some(geometry_index) = rule.geometry_arg
            && let HirExprKind::Variable(kernel_name) = &receiver.kind
            && let Some(program) = self.kernel_programs.get(kernel_name.as_str())
            && let Some(geometry) = args
                .get(geometry_index)
                .and_then(crate::typeck::kernel::static_block_dims)
        {
            let geometry_span = args.get(geometry_index).map_or(span, |arg| arg.span.span);
            for error in
                crate::typeck::kernel::check_static_geometry(program, geometry, geometry_span)
            {
                self.push_hm_error(error);
            }
        }
        rule.result
    }

    /// 按 dispatch 方法签名表核对 arity 与形参类型（typeck::methods facade）。
    ///
    /// 返回 `true` 表示已经报出诊断、调用方应把结果收敛为 Unknown；`false` 表示
    /// 没有可用的 dispatch 签名或检查通过（调用方继续原有返回类型逻辑）。
    pub(crate) fn check_dispatch_method_call(
        &mut self,
        receiver: &Type,
        method: &str,
        arg_types: &[Type],
        arg_spans: &[Span],
        span: Span,
    ) -> bool {
        let Some(spec) = crate::typeck::methods::method_call_spec(receiver, method) else {
            return false;
        };
        if let Err((expected, actual)) = spec.check_arity(arg_types.len(), arg_types) {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected,
                actual,
                span,
            });
            return true;
        }
        for (index, arg_ty) in arg_types.iter().enumerate() {
            let Some(param) = spec.params.get(index) else {
                continue;
            };
            let instantiated = self.hm.instantiate_if_forall(param);
            if matches!(param, Type::Any)
                || is_unknown_like(arg_ty)
                || !is_covered_type(&instantiated)
            {
                continue;
            }
            let arg_span = arg_spans.get(index).copied().unwrap_or(span);
            let _ = self.constrain_subtype(arg_ty.clone(), instantiated, arg_span, None);
        }
        false
    }

    /// Validate keyword arguments before scalar builtin conversions are flattened
    /// into the dispatch signature's positional slots.
    fn check_scalar_conversion_named_args(
        &mut self,
        receiver: &Type,
        method: &str,
        positional_count: usize,
        named_arg_types: &[(String, Type, Span)],
    ) -> bool {
        let Some(signature) = crate::typeck::methods::method_signature(receiver, method) else {
            return false;
        };
        let param_names: Vec<&str> = signature
            .params
            .iter()
            .skip(1)
            .map(|(name, _)| name.as_str())
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut invalid = false;
        for (name, _, named_span) in named_arg_types {
            let Some(index) = param_names
                .iter()
                .position(|candidate| *candidate == name.as_str())
            else {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("known keyword argument for {method}"),
                    got: format!("unknown keyword argument '{name}'"),
                    span: Some(*named_span),
                });
                invalid = true;
                continue;
            };
            if !seen.insert(name.as_str()) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("one value per parameter for {method}"),
                    got: format!("duplicate keyword argument '{name}'"),
                    span: Some(*named_span),
                });
                invalid = true;
                continue;
            }
            if index < positional_count {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("one value per parameter for {method}"),
                    got: format!("multiple values for parameter '{name}'"),
                    span: Some(*named_span),
                });
                invalid = true;
            }
        }
        invalid
    }

    /// 接收者 trait（或 impl 的 trait）是否就是目标 trait，或经 supertrait 链可达。
    pub(crate) fn trait_chain_contains(&self, start: &str, wanted: &str) -> bool {
        crate::typeck::solver::trait_chain_contains(&self.trait_parents, start, wanted)
    }

    /// 方法查表链（唯一实现）。
    ///
    /// 顺序与 HIR 检查器既有口径一致：固有 impl → trait impl → trait 声明方法表
    /// → 纯函数 trait 表 → builtin → 模块命名空间 → ext → net。每一步都是查询，
    /// 未命中继续往后；全链未命中返回 None（调用方按 Unknown 收口）。
    pub(crate) fn resolve_method(
        &mut self,
        receiver: &Type,
        method: &str,
    ) -> Option<MethodResolution> {
        // 显式 any 接收者上的方法：旧 HM 按动态值处理（结果 unknown/open），
        // 不报错。`dict<string, any>.get(...)` 这类 `any | nil` 并集落到同一条路径。
        if matches!(receiver, Type::Any) {
            return Some(MethodResolution::External(self.hm.fresh_type_var()));
        }
        if let Type::Union(members) = receiver {
            // `nil` has no method surface. A union containing it must be narrowed
            // explicitly before any member method can be dispatched.
            if members.iter().any(|member| matches!(member, Type::Nil)) {
                return None;
            }
            let mut returns: Vec<Type> = Vec::new();
            let mut registered: Option<MethodSignature> = None;
            let mut saw_member = false;
            for member in members {
                match member {
                    Type::Any | Type::Unknown | Type::Error => continue,
                    _ => {}
                }
                saw_member = true;
                // Every concrete union member must resolve to the same user method.
                // Identical signatures (notably `impl Trait for number`) preserve
                // full argument checking; differing owners are explicit ambiguity.
                let resolution = self.resolve_method(member, method)?;
                match resolution {
                    MethodResolution::External(ret) => {
                        if registered.is_some() {
                            return Some(MethodResolution::Ambiguous(vec!["union".to_string()]));
                        }
                        if !returns.contains(&ret) {
                            returns.push(ret);
                        }
                    }
                    MethodResolution::Registered(signature) => {
                        if !returns.is_empty() {
                            return Some(MethodResolution::Ambiguous(vec!["union".to_string()]));
                        }
                        if let Some(existing) = &registered
                            && existing != signature.as_ref()
                        {
                            let mut traits = vec![
                                union_method_label(existing),
                                union_method_label(signature.as_ref()),
                            ];
                            traits.sort();
                            traits.dedup();
                            return Some(MethodResolution::Ambiguous(traits));
                        }
                        registered.get_or_insert(*signature);
                    }
                    MethodResolution::Ambiguous(traits) => {
                        return Some(MethodResolution::Ambiguous(traits));
                    }
                }
            }
            if !saw_member {
                // 并集成员全是 any / unknown：按动态值处理，结果为待约束的新鲜元变量。
                return Some(MethodResolution::External(self.hm.fresh_type_var()));
            }
            if let Some(signature) = registered {
                return Some(MethodResolution::Registered(Box::new(signature)));
            }
            if returns.is_empty() {
                return None;
            }
            let merged = if returns.len() == 1 {
                returns.remove(0)
            } else {
                Type::Union(returns)
            };
            return Some(MethodResolution::External(merged));
        }
        let static_trait = match receiver {
            Type::Trait { name, .. }
            | Type::TraitObject {
                trait_name: name, ..
            } => Some(name.as_str()),
            _ => None,
        };
        let receiver_key = static_trait
            .is_none()
            .then(|| receiver_target_key(receiver))
            .flatten();
        if receiver_key.is_some() {
            let inherent = crate::typeck::rules::traits::most_specific_matches(
                self.inherent_methods.iter().filter(|signature| {
                    signature.has_self
                        && signature.name == method
                        && impl_receiver_matches(&signature.receiver_ty, receiver)
                }),
                receiver,
                |signature| &signature.receiver_ty,
                |signature| signature.impl_key.as_str(),
            );
            match inherent.as_slice() {
                [] => {}
                [signature] => {
                    return Some(MethodResolution::Registered(Box::new((*signature).clone())));
                }
                candidates => {
                    return Some(MethodResolution::Ambiguous(
                        candidates
                            .iter()
                            .map(|signature| signature.impl_key.clone())
                            .collect(),
                    ));
                }
            }
        }
        let parents = |trait_name: &str| {
            self.trait_parents
                .get(trait_name)
                .cloned()
                .unwrap_or_default()
        };
        let declares = |trait_name: &str| {
            self.trait_method_sigs.iter().any(|signature| {
                signature.has_self
                    && signature.name == method
                    && signature.trait_name.as_deref() == Some(trait_name)
            })
        };
        let explicit = |trait_name: &str| {
            if static_trait.is_some() || receiver_key.is_none() {
                return Vec::new();
            }
            crate::typeck::rules::traits::most_specific_matches(
                self.trait_impl_methods.iter().filter(|signature| {
                    signature.has_self
                        && signature.name == method
                        && signature.trait_name.as_deref() == Some(trait_name)
                        && impl_receiver_matches(&signature.receiver_ty, receiver)
                }),
                receiver,
                |signature| &signature.receiver_ty,
                |signature| signature.impl_key.as_str(),
            )
            .into_iter()
            .cloned()
            .collect()
        };
        let default = |trait_name: &str| {
            self.trait_method_sigs
                .iter()
                .find(|signature| {
                    signature.has_self
                        && signature.name == method
                        && signature.trait_name.as_deref() == Some(trait_name)
                })
                .cloned()
        };
        let dispatch = if static_trait.is_some() {
            crate::typeck::rules::traits::resolve_trait_method(
                static_trait,
                Some(receiver),
                &self.visible_impl_records,
                parents,
                declares,
                explicit,
                default,
            )
        } else if receiver_key.is_some() {
            let explicit_for_impl = |record: &crate::typeck::rules::traits::ImplRecord,
                                     trait_name: &str| {
                self.trait_impl_methods
                    .iter()
                    .filter(|signature| {
                        signature.has_self
                            && signature.name == method
                            && signature.trait_name.as_deref() == Some(trait_name)
                            && signature.impl_key == record.key
                            && impl_receiver_matches(&signature.receiver_ty, receiver)
                    })
                    .cloned()
                    .collect()
            };
            crate::typeck::rules::traits::resolve_concrete_trait_method(
                receiver,
                method,
                &self.visible_impl_records,
                parents,
                explicit_for_impl,
                default,
            )
        } else {
            crate::common::method_dispatch::TraitMethodDispatch::Missing
        };
        match dispatch {
            crate::common::method_dispatch::TraitMethodDispatch::Explicit {
                method: signature,
                ..
            }
            | crate::common::method_dispatch::TraitMethodDispatch::Default {
                method: signature,
                ..
            } => return Some(MethodResolution::Registered(Box::new(signature))),
            crate::common::method_dispatch::TraitMethodDispatch::Ambiguous { traits } => {
                return Some(MethodResolution::Ambiguous(traits));
            }
            crate::common::method_dispatch::TraitMethodDispatch::Missing => {}
        }
        if let Some(ret) = self.trait_table.resolve_for_receiver(receiver, method) {
            return Some(MethodResolution::External(ret));
        }
        if let Some(ret) =
            crate::typeck::builtin_methods::builtin_method_type(receiver, method, &mut self.hm)
        {
            return Some(MethodResolution::External(ret));
        }
        let module = match receiver {
            Type::BuiltinModule(module) => Some(module.as_str()),
            Type::RandomModule => Some("random"),
            _ => None,
        };
        if let Some(module) = module
            && let Some(ret) = crate::typeck::ext_methods::module_method_type(module, method)
        {
            return Some(MethodResolution::External(ret));
        }
        if let Some(ret) =
            crate::typeck::ext_methods::ext_method_type(receiver, method, &mut self.hm)
        {
            return Some(MethodResolution::External(ret));
        }
        crate::typeck::net_methods::net_method_type(receiver, method)
            .map(MethodResolution::External)
    }

    /// 对注册方法的实参施加约束，并求代换后的返回类型。
    ///
    /// 代换两段（与旧 HM apply_impl_method_call 同口径）：
    /// 1. 目标类型的类型参数 ← 接收者的泛型实参（不足时补 fresh 元变量，
    ///    例如 `Box(value = 1)` 的构造还没推出泛型实参）；
    /// 2. 方法自有的类型参数 ← fresh 元变量。
    ///
    /// 未登记的刚性参数（const 泛型参数等）由 [`substitute_type_params`] 代换成
    /// `Unknown`，让下游按「未覆盖」处理，绝不让刚性变量泄漏进统一求解器。
    pub(crate) fn apply_method_signature(
        &mut self,
        signature: &MethodSignature,
        receiver: &Type,
        arg_types: &[Type],
        arg_spans: &[Span],
        named_arg_types: &[(String, Type, Span)],
    ) -> Type {
        let mut mapping: HashMap<String, Type> = HashMap::new();
        let receiver_generics = receiver_type_generics(receiver);
        for (index, param) in signature.target_type_params.iter().enumerate() {
            let actual = receiver_generics
                .get(index)
                .cloned()
                .unwrap_or_else(|| self.hm.fresh_type_var());
            mapping.insert(param.clone(), actual);
        }
        for param in &signature.method_type_params {
            if mapping.contains_key(param) {
                continue;
            }
            let fresh = self.hm.fresh_type_var();
            mapping.insert(param.clone(), fresh);
        }
        // 位置实参：只约束槽位对齐的部分。元数不符不在此报错——注册方法来自
        // impl/trait 声明，元数契约由声明与调用点各自的既有检查负责，本处不重复。
        let aligned = arg_types.len().min(signature.params.len());
        for index in 0..aligned {
            self.constrain_method_argument(
                index,
                &arg_types[index],
                arg_spans[index],
                &signature.params[index],
                &mapping,
            );
        }
        // 命名实参按已解析的固有/trait 签名对齐；未知名字和重复槽位是静态错误。
        for (name, ty, span) in named_arg_types {
            let Some(index) = signature
                .param_names
                .iter()
                .position(|candidate| candidate == name)
            else {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("known keyword argument for {}", signature.name),
                    got: format!("unknown keyword argument '{name}'"),
                    span: Some(*span),
                });
                continue;
            };
            if index < arg_types.len() {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("one value per parameter for {}", signature.name),
                    got: format!("duplicate value for parameter '{name}'"),
                    span: Some(*span),
                });
                continue;
            }
            self.constrain_method_argument(index, ty, *span, &signature.params[index], &mapping);
        }
        let ret = substitute_type_params(&signature.ret, &mapping);
        let applied = self.hm.subst.apply(&ret);
        if is_unknown_like(&applied) {
            Type::Unknown
        } else {
            applied
        }
    }

    /// 一个方法实参对形参的子类型约束（只在两侧都可判定时施加）。
    pub(crate) fn constrain_method_argument(
        &mut self,
        index: usize,
        arg_ty: &Type,
        span: Span,
        param_ty: &Type,
        mapping: &HashMap<String, Type>,
    ) {
        let expected = substitute_type_params(param_ty, mapping);
        if is_unknown_like(arg_ty)
            || !is_covered_type(arg_ty)
            || is_unknown_like(&expected)
            || !is_covered_type(&expected)
        {
            return;
        }
        let _ = self.constrain_subtype(
            arg_ty.clone(),
            expected,
            span,
            Some(format!("方法实参 #{index} 与形参类型不一致")),
        );
    }
}
