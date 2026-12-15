//! Call forms that carry explicit generic arguments, dynamic-tensor packing,
//! and `Tensor` associated constructors.
//!
//! Generic-argument kind validation (type / dtype / device / const), the
//! implicit-generic function call, DynTensor::pack, and the tensor associated
//! constructors all need the same kind predicates, so they share one module.

use super::prelude::*;
use super::*;
pub(crate) fn is_valid_dtype_arg(ty: &Type) -> bool {
    ty.as_dtype().is_some()
        || matches!(
            ty,
            Type::TypeVar(_) | Type::Any | Type::Error | Type::Unknown
        )
}

pub(crate) fn is_valid_device_arg(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Device(_) | Type::TypeVar(_) | Type::Any | Type::Error | Type::Unknown
    )
}

pub(crate) fn is_valid_const_int_arg(ty: &Type) -> bool {
    matches!(ty, Type::ConstInt(n) if *n >= 0)
        || matches!(
            ty,
            Type::TypeVar(_) | Type::Any | Type::Error | Type::Unknown
        )
}

impl Checker<'_> {
    /// 校验显式泛型实参的数量与种属（`dtype` / `device` / `const` / `type`）。
    pub(crate) fn validate_generic_arg_kinds(
        &mut self,
        owner: &str,
        param_kinds: &[(String, GenericParamKind)],
        explicit: &[Type],
        span: Span,
    ) -> bool {
        if explicit.is_empty() || param_kinds.is_empty() {
            return true;
        }
        let mut ok = true;
        if explicit.len() != param_kinds.len() {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("{} generic argument(s) for '{owner}'", param_kinds.len()),
                got: format!("{} generic argument(s)", explicit.len()),
                span: Some(span),
            });
            ok = false;
        }
        for ((pname, kind), arg) in param_kinds.iter().zip(explicit.iter()) {
            let resolved = self.inference.subst.apply(arg);
            let valid = match kind {
                GenericParamKind::Type => true,
                GenericParamKind::DType => is_valid_dtype_arg(&resolved),
                GenericParamKind::Device => is_valid_device_arg(&resolved),
                GenericParamKind::ConstInt => is_valid_const_int_arg(&resolved),
            };
            if !valid {
                let expected = match kind {
                    GenericParamKind::DType => format!(
                        "tensor dtype (e.g. f32, bf16, f64, i32) for dtype generic parameter '{pname}' of '{owner}'"
                    ),
                    GenericParamKind::Device => format!(
                        "tensor device (e.g. cpu, cuda:0, metal:0, vulkan:0) for device generic parameter '{pname}' of '{owner}'"
                    ),
                    GenericParamKind::ConstInt => format!(
                        "non-negative compile-time integer for const generic parameter '{pname}' of '{owner}'"
                    ),
                    GenericParamKind::Type => format!("type argument for '{pname}'"),
                };
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected,
                    got: resolved.name(),
                    span: Some(span),
                });
                ok = false;
            }
        }
        ok
    }

    /// 显式泛型实参的命名函数调用：`f<bf16, cuda:0>(x)`。
    pub(crate) fn infer_generic_fn_call(
        &mut self,
        name: &str,
        type_args: &[TypeHint],
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        if name == "fin" {
            return self.infer_fin_constructor(type_args, args, named_args, span);
        }
        if name == "fin_range" {
            return self.infer_fin_range(type_args, args, named_args, span);
        }
        let explicit: Vec<Type> = type_args
            .iter()
            .map(|hint| self.inference.resolve_type_aliases(hint.to_type()))
            .collect();
        for arg_ty in &explicit {
            self.validate_type_annotation_kinds(arg_ty, span);
        }
        let Some(binding) = self.lookup(name) else {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::UnboundVariable {
                name: name.to_string(),
                span,
            });
            return Type::Unknown;
        };

        let mut mapping: HashMap<String, Type> = HashMap::new();
        if let Some(sig) = self.fn_signatures.get(name).cloned() {
            self.validate_generic_arg_kinds(name, &sig.param_kinds, &explicit, span);
            for ((pname, _), arg) in sig.param_kinds.iter().zip(explicit.iter()) {
                mapping.insert(pname.clone(), arg.clone());
            }
        } else if let Type::ForAll(vars, _) = &binding.ty {
            let rigid_names: Vec<String> = vars
                .iter()
                .filter_map(|v| match v {
                    TypeVarId::Rigid(s) => Some(s.clone()),
                    TypeVarId::Meta(_) => None,
                })
                .collect();
            for (pname, arg) in rigid_names.iter().zip(explicit.iter()) {
                mapping.insert(pname.clone(), arg.clone());
            }
        }
        self.check_where_guards(&format!("fn:{name}"), &mapping, span);

        // 先用显式实参替换已给出的刚性参数，剩余未绑定的泛型参数仍走常规 ForAll 实例化。
        let specialized = match &binding.ty {
            Type::ForAll(vars, inner) => {
                let substituted_inner = substitute_type_params_preserving(inner, &mapping);
                let remaining: Vec<TypeVarId> = vars
                    .iter()
                    .filter(|v| match v {
                        TypeVarId::Rigid(s) => !mapping.contains_key(s),
                        TypeVarId::Meta(_) => true,
                    })
                    .cloned()
                    .collect();
                if remaining.is_empty() {
                    substituted_inner
                } else {
                    Type::ForAll(remaining, Box::new(substituted_inner))
                }
            }
            other => substitute_type_params_preserving(other, &mapping),
        };

        if let Some(spec) = self.fn_param_specs.get(name).cloned()
            && let Some(ret) =
                self.infer_call_with_spec(name, &spec, &specialized, args, named_args, span)
        {
            return ret;
        }
        if let Some(ret) = self.call_arrow_value(&specialized, args, named_args, span) {
            return ret;
        }
        self.infer_call_arguments(args, named_args);
        Type::Unknown
    }

    fn fin_bound_from_type_args(
        &mut self,
        type_args: &[TypeHint],
        owner: &str,
        span: Span,
    ) -> Option<DimExpr> {
        let Some(hint) = type_args.first() else {
            self.push_hm_error(HmTypeError::UnsatisfiedDimConstraint {
                constraint: format!("{owner}<N> requires a dimension argument"),
                context: format!("{owner} was called without a dimension bound"),
                span: Some(span),
            });
            return None;
        };
        let resolved = self.inference.resolve_type_aliases(hint.to_type());
        match resolved {
            Type::ConstInt(value) if value >= 0 => Some(DimExpr::Known(value as usize)),
            Type::ConstInt(value) => {
                self.push_hm_error(HmTypeError::UnsatisfiedDimConstraint {
                    constraint: format!("0 <= {value}"),
                    context: format!("{owner}<N> bound must be non-negative"),
                    span: Some(span),
                });
                None
            }
            Type::TypeVar(TypeVarId::Rigid(name)) => Some(DimExpr::Symbolic(name)),
            Type::TypeVar(TypeVarId::Meta(_)) | Type::Any => {
                Some(DimExpr::Symbolic("_".to_string()))
            }
            other => {
                self.push_hm_error(HmTypeError::UnsatisfiedDimConstraint {
                    constraint: format!("integer dimension bound for {owner}<N>"),
                    context: format!("{owner}<N> bound must be a dimension, got {}", other.name()),
                    span: Some(span),
                });
                None
            }
        }
    }

    fn infer_fin_constructor(
        &mut self,
        type_args: &[TypeHint],
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let total = args.len() + named_args.len();
        if total != 1 {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: 1,
                actual: total,
                span,
            });
            return Type::Unknown;
        }
        let Some(bound) = self.fin_bound_from_type_args(type_args, "fin", span) else {
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        };
        let arg = args
            .first()
            .or_else(|| named_args.first().map(|(_, expr)| expr))
            .expect("total == 1");
        let arg_ty = self.infer_or_recover(arg);
        if !is_unknown_like(&arg_ty)
            && is_covered_type(&arg_ty)
            && !arg_ty.compatible_with(&Type::Int)
        {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "int for fin<N>(i)".to_string(),
                got: arg_ty.name(),
                span: Some(arg.span.span),
            });
            return Type::Unknown;
        }
        if let Some(value) = static_int_literal(arg) {
            if value < 0 {
                self.push_hm_error(HmTypeError::UnsatisfiedDimConstraint {
                    constraint: format!("0 <= {value} < {bound}"),
                    context: format!("fin<{bound}>({value}) index must be non-negative"),
                    span: Some(arg.span.span),
                });
                return Type::Unknown;
            }
            if let DimExpr::Known(bound_value) = &bound
                && value >= *bound_value as i64
            {
                self.push_hm_error(HmTypeError::UnsatisfiedDimConstraint {
                    constraint: format!("0 <= {value} < {bound}"),
                    context: format!(
                        "fin<{bound}> literal {value} is out of bounds (must be < {bound})"
                    ),
                    span: Some(arg.span.span),
                });
                return Type::Unknown;
            }
        }
        Type::Fin(bound)
    }

    fn infer_fin_range(
        &mut self,
        type_args: &[TypeHint],
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let total = args.len() + named_args.len();
        if total != 0 {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: 0,
                actual: total,
                span,
            });
            return Type::Unknown;
        }
        let Some(bound) = self.fin_bound_from_type_args(type_args, "fin_range", span) else {
            return Type::Unknown;
        };
        Type::List(Box::new(Type::Fin(bound)))
    }

    /// `DynTensor::pack(t)`：显式存在类型打包（将任意 `Tensor<D, S, Dev>` 或 `DynTensor` 打包为 `DynTensor`）。
    pub(crate) fn infer_dyn_tensor_pack(
        &mut self,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let total = args.len() + named_args.len();
        if total != 1 {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: 1,
                actual: total,
                span,
            });
            return Type::Unknown;
        }
        let target_expr = args
            .first()
            .or_else(|| named_args.first().map(|(_, expr)| expr))
            .expect("total == 1");
        let raw_ty = self.infer_or_recover(target_expr);
        let resolved = self.inference.subst.apply(&raw_ty);
        let ok = matches!(
            resolved,
            Type::Tensor { .. }
                | Type::DynTensor
                | Type::Any
                | Type::Unknown
                | Type::Error
                | Type::TypeVar(_)
        );
        if !ok {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "Tensor or DynTensor for DynTensor::pack()".to_string(),
                got: resolved.name(),
                span: Some(target_expr.span.span),
            });
            return Type::Unknown;
        }
        Type::DynTensor
    }

    pub(crate) fn validate_type_annotation_kinds(&mut self, ty: &Type, span: Span) {
        match ty {
            Type::Concrete { name, generics, .. } | Type::Trait { name, generics } => {
                if !generics.is_empty() {
                    if let Some(kinds) = self
                        .struct_layouts
                        .get(name)
                        .map(|layout| layout.param_kinds.clone())
                        .filter(|k| !k.is_empty())
                    {
                        self.validate_generic_arg_kinds(name, &kinds, generics, span);
                    } else if let Some(kinds) = self
                        .enum_layouts
                        .get(name)
                        .map(|layout| layout.param_kinds.clone())
                        .filter(|k| !k.is_empty())
                    {
                        self.validate_generic_arg_kinds(name, &kinds, generics, span);
                    }
                }
                for g in generics {
                    self.validate_type_annotation_kinds(g, span);
                }
            }
            Type::List(e) | Type::Channel(e) | Type::TaskHandle(e) => {
                self.validate_type_annotation_kinds(e, span);
            }
            Type::Dict(k, v) | Type::Result_(k, v) | Type::Cons(k, v) => {
                self.validate_type_annotation_kinds(k, span);
                self.validate_type_annotation_kinds(v, span);
            }
            Type::Tuple(items) => {
                for item in items {
                    self.validate_type_annotation_kinds(item, span);
                }
            }
            Type::Union(members) => {
                for member in members {
                    self.validate_type_annotation_kinds(member, span);
                }
            }
            Type::Arrow(inp, out, _) => {
                self.validate_type_annotation_kinds(inp, span);
                self.validate_type_annotation_kinds(out, span);
            }
            Type::ForAll(_, inner) => self.validate_type_annotation_kinds(inner, span),
            Type::Tensor { dtype, .. } => self.validate_type_annotation_kinds(dtype, span),
            _ => {}
        }
    }

    /// 读取表达式携带的静态 `DType` 见证：`unpack` 绑定的 `D` 或 `x.dtype()`。
    pub(crate) fn expr_static_dtype_provenance(&self, expr: &HirExpr) -> Option<Type> {
        match &expr.kind {
            HirExprKind::Variable(name) => self.active_dtype_witnesses.get(name).cloned(),
            HirExprKind::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } if method == "dtype" && args.is_empty() && named_args.is_empty() => {
                let recv_ty = self.lookup_recorded_expr_type(receiver.id())?;
                let resolved = self.inference.subst.apply(&recv_ty);
                if let Type::Tensor { dtype, .. } = resolved
                    && !matches!(dtype.as_ref(), Type::Any | Type::Unknown | Type::Error)
                {
                    return Some((*dtype).clone());
                }
                None
            }
            _ => None,
        }
    }

    /// 读取表达式携带的静态 `DeviceType` 见证：`unpack` 绑定的 `Dev` 或 `x.device()`（`x: Tensor<_, _, Dev>`）。
    pub(crate) fn expr_static_device_provenance(&self, expr: &HirExpr) -> Option<DeviceType> {
        match &expr.kind {
            HirExprKind::Variable(name) => self.active_device_witnesses.get(name).cloned(),
            HirExprKind::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } if method == "device" && args.is_empty() && named_args.is_empty() => {
                let recv_ty = self.lookup_recorded_expr_type(receiver.id())?;
                let resolved = self.inference.subst.apply(&recv_ty);
                if let Type::Tensor { device, .. } = resolved
                    && !matches!(device, DeviceType::Any)
                {
                    return Some(device);
                }
                None
            }
            _ => None,
        }
    }

    /// 已知 Tensor 关联函数调用：实参类型 + 可静态读出的字面量交给 tensor_rules。
    pub(crate) fn infer_tensor_assoc_call(
        &mut self,
        name: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        _span: Span,
    ) -> Option<Type> {
        if !tensor_rules::is_known_tensor_assoc(name) {
            return None;
        }
        let mut positional = Vec::with_capacity(args.len());
        // `Tensor::cat([t0, t1, ...], axis?)`：列表元素的形状允许不同（正是 cat
        // 的语义），所以不能走 list 字面量的同质化，逐个推断元素再交给 cat 规则。
        if name == "cat"
            && let Some(first) = args.first()
            && let HirExprKind::List(items) = &first.kind
        {
            let mut elements = Vec::with_capacity(items.len());
            for item in items {
                elements.push(self.infer_or_recover(item));
            }
            // 列表节点自身也要有类型结论（覆盖率门禁要求每个表达式节点有结论）。
            let node_ty = Type::List(Box::new(self.fresh_unresolved_tensor()));
            self.record_expr_ty(first.id(), node_ty);
            let axis = args.get(1).map(|arg| {
                let ty = self.infer_or_recover(arg);
                self.tensor_method_arg(arg, ty, &HashSet::new())
            });
            let outcome = tensor_rules::tensor_cat_rule(&elements, axis.as_ref(), _span);
            if let Some(result) = self.apply_method_outcome(outcome, _span) {
                return Some(result);
            }
        }
        if name == "embedding" {
            let mut slot_exprs: [Option<&HirExpr>; 2] = [None, None];
            let mut valid_slots = args.len() <= 2;
            for (idx, arg) in args.iter().enumerate() {
                if idx < 2 {
                    slot_exprs[idx] = Some(arg);
                }
            }
            for (key, arg) in named_args {
                let slot_idx = match key.as_str() {
                    "weight" => Some(0),
                    "indices" => Some(1),
                    _ => None,
                };
                match slot_idx {
                    Some(i) if slot_exprs[i].is_none() => slot_exprs[i] = Some(arg),
                    _ => valid_slots = false,
                }
            }
            let mut method_args = Vec::new();
            if valid_slots {
                for expr in slot_exprs.into_iter().flatten() {
                    let ty = self.infer_or_recover(expr);
                    let resolved = self.inference.subst.apply(&ty);
                    method_args.push(self.tensor_method_arg(expr, resolved, &HashSet::new()));
                }
            } else {
                for arg in args {
                    let _ = self.infer_or_recover(arg);
                }
                for (_, arg) in named_args {
                    let _ = self.infer_or_recover(arg);
                }
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "Tensor::embedding(weight, indices)".to_string(),
                    got: "invalid positional or named arguments".to_string(),
                    span: Some(_span),
                });
                return Some(Type::Unknown);
            }
            let outcome = tensor_rules::tensor_embedding_rule(&method_args, _span);
            if let Some(result) = self.apply_method_outcome(outcome, _span) {
                return Some(result);
            }
            return Some(self.fresh_unresolved_tensor());
        }
        if name == "rope" {
            let mut slot_exprs: [Option<&HirExpr>; 3] = [None, None, None];
            let mut valid_slots = args.len() <= 3;
            for (idx, arg) in args.iter().enumerate() {
                if idx < 3 {
                    slot_exprs[idx] = Some(arg);
                }
            }
            for (key, arg) in named_args {
                let slot_idx = match key.as_str() {
                    "x" => Some(0),
                    "pos_offset" => Some(1),
                    "theta" => Some(2),
                    _ => None,
                };
                match slot_idx {
                    Some(i) if slot_exprs[i].is_none() => slot_exprs[i] = Some(arg),
                    _ => valid_slots = false,
                }
            }
            let mut method_args: Vec<Option<tensor_rules::MethodArg>> = Vec::with_capacity(3);
            if valid_slots {
                for slot_expr in slot_exprs {
                    if let Some(expr) = slot_expr {
                        let ty = self.infer_or_recover(expr);
                        let resolved = self.inference.subst.apply(&ty);
                        method_args.push(Some(self.tensor_method_arg(
                            expr,
                            resolved,
                            &HashSet::new(),
                        )));
                    } else {
                        method_args.push(None);
                    }
                }
            } else {
                for arg in args {
                    let _ = self.infer_or_recover(arg);
                }
                for (_, arg) in named_args {
                    let _ = self.infer_or_recover(arg);
                }
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "Tensor::rope(x, pos_offset?, theta?)".to_string(),
                    got: "invalid positional or named arguments".to_string(),
                    span: Some(_span),
                });
                return Some(Type::Unknown);
            }
            let outcome = tensor_rules::tensor_rope_rule(&method_args, _span);
            if let Some(result) = self.apply_method_outcome(outcome, _span) {
                return Some(result);
            }
            return Some(self.fresh_unresolved_tensor());
        }
        for arg in args {
            let ty = self.infer_or_recover(arg);
            let resolved = self.inference.subst.apply(&ty);
            let mut call_arg = rule_call_arg(arg, resolved);
            if let Some(dt) = self.expr_static_dtype_provenance(arg) {
                call_arg = call_arg.with_dtype_override(dt);
            }
            if let Some(dev) = self.expr_static_device_provenance(arg) {
                call_arg = call_arg.with_device_override(dev);
            }
            if let HirExprKind::List(items) = &arg.kind {
                let mut dims = Vec::with_capacity(items.len());
                let mut all_dims = !items.is_empty();
                for item in items {
                    if let Some(d) = self.dim_of_expr(item, &HashSet::new()) {
                        dims.push(d);
                    } else {
                        all_dims = false;
                        break;
                    }
                }
                if all_dims {
                    call_arg = call_arg.with_dims(dims);
                }
            }
            positional.push(call_arg);
        }
        let mut named = Vec::with_capacity(named_args.len());
        for (key, arg) in named_args {
            let ty = self.infer_or_recover(arg);
            let resolved = self.inference.subst.apply(&ty);
            let mut call_arg = rule_call_arg(arg, resolved);
            if let Some(dt) = self.expr_static_dtype_provenance(arg) {
                call_arg = call_arg.with_dtype_override(dt);
            }
            if let Some(dev) = self.expr_static_device_provenance(arg) {
                call_arg = call_arg.with_device_override(dev);
            }
            if let HirExprKind::List(items) = &arg.kind {
                let mut dims = Vec::with_capacity(items.len());
                let mut all_dims = !items.is_empty();
                for item in items {
                    if let Some(d) = self.dim_of_expr(item, &HashSet::new()) {
                        dims.push(d);
                    } else {
                        all_dims = false;
                        break;
                    }
                }
                if all_dims {
                    call_arg = call_arg.with_dims(dims);
                }
            }
            named.push((key.clone(), call_arg));
        }
        // `Tensor::zeros_like(t)` / `ones_like(t)` / `full_like(t, value)` 要求首参是 Tensor / DynTensor。
        if matches!(name, "zeros_like" | "ones_like" | "full_like")
            && let Some(first) = args.first()
            && let Some(first_arg) = positional.first()
        {
            let resolved = self.inference.subst.apply(&first_arg.ty);
            if !is_open_operand(&resolved)
                && !matches!(resolved, Type::Tensor { .. } | Type::DynTensor)
            {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("Tensor or DynTensor for Tensor::{name}"),
                    got: resolved.name(),
                    span: Some(first.span.span),
                });
                return Some(Type::Unknown);
            }
        }
        // `Tensor::from_bytes(bytes, shape, dtype)` 要求首参是一等 `bytes`。
        if name == "from_bytes"
            && let Some(first) = args.first()
            && let Some(first_arg) = positional.first()
        {
            let resolved = self.inference.subst.apply(&first_arg.ty);
            if is_meta(&resolved) {
                let _ = self.constrain_subtype_hm(
                    first_arg.ty.clone(),
                    Type::Bytes,
                    first.span.span,
                    None,
                );
            } else if !is_open_operand(&resolved) && !matches!(resolved, Type::Bytes) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "bytes buffer for Tensor::from_bytes".to_string(),
                    got: resolved.name(),
                    span: Some(first.span.span),
                });
                return Some(Type::Unknown);
            }
        }
        // 关联函数实参的静态拒绝（规则与诊断文案的单一事实源在 tensor_rules）：
        // 能静态证明非法时立即报错，不再用保守结果静默放行。
        if let Some(violation) = tensor_rules::tensor_assoc_violation(name, &positional, &named) {
            self.push_hm_error(violation.into_type_error(_span));
            return Some(Type::Unknown);
        }
        let Some(ty) =
            tensor_rules::tensor_assoc_type(name, &positional, &named, &mut self.inference)
        else {
            // 规则不接单（动态尺寸的 eye/arange、cat 的列表主路径等）：实参里的
            // 尺寸/形状不是静态值，规则层无法判定；给保守结果且不在类型层报错。
            return Some(match name {
                "devices" => Type::List(Box::new(Type::String)),
                "device_info" => Type::Dict(Box::new(Type::String), Box::new(Type::String)),
                _ => self.fresh_unresolved_tensor(),
            });
        };
        let resolved = self.inference.subst.apply(&ty);
        Some(if is_rule_result_usable(&resolved) {
            resolved
        } else {
            Type::Unknown
        })
    }
}

/// 类似 `substitute_type_params`，但未在 `mapping` 中出现的刚性参数保持原样（不改成 `Unknown`），
/// 供显式部分泛型函数实例化保留其余刚性变量以便后续 `ForAll` 实例化。
fn substitute_type_params_preserving(ty: &Type, mapping: &HashMap<String, Type>) -> Type {
    if mapping.is_empty() {
        return ty.clone();
    }
    match ty {
        Type::TypeVar(TypeVarId::Rigid(name)) => mapping
            .get(name.as_str())
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        Type::List(e) => Type::List(Box::new(substitute_type_params_preserving(e, mapping))),
        Type::Channel(e) => Type::Channel(Box::new(substitute_type_params_preserving(e, mapping))),
        Type::TaskHandle(e) => {
            Type::TaskHandle(Box::new(substitute_type_params_preserving(e, mapping)))
        }
        Type::Dict(k, v) => Type::Dict(
            Box::new(substitute_type_params_preserving(k, mapping)),
            Box::new(substitute_type_params_preserving(v, mapping)),
        ),
        Type::Result_(ok, err) => Type::Result_(
            Box::new(substitute_type_params_preserving(ok, mapping)),
            Box::new(substitute_type_params_preserving(err, mapping)),
        ),
        Type::Tuple(items) => Type::Tuple(
            items
                .iter()
                .map(|i| Box::new(substitute_type_params_preserving(i, mapping)))
                .collect(),
        ),
        Type::Cons(h, t) => Type::Cons(
            Box::new(substitute_type_params_preserving(h, mapping)),
            Box::new(substitute_type_params_preserving(t, mapping)),
        ),
        Type::Union(ms) => Type::Union(
            ms.iter()
                .map(|m| substitute_type_params_preserving(m, mapping))
                .collect(),
        ),
        Type::Trait { name, generics } => Type::Trait {
            name: name.clone(),
            generics: generics
                .iter()
                .map(|g| substitute_type_params_preserving(g, mapping))
                .collect(),
        },
        Type::Concrete {
            name,
            generics,
            traits,
        } => Type::Concrete {
            name: name.clone(),
            generics: generics
                .iter()
                .map(|g| substitute_type_params_preserving(g, mapping))
                .collect(),
            traits: traits
                .iter()
                .map(|t| substitute_type_params_preserving(t, mapping))
                .collect(),
        },
        Type::TraitObject {
            trait_name,
            generics,
        } => Type::TraitObject {
            trait_name: trait_name.clone(),
            generics: generics
                .iter()
                .map(|g| substitute_type_params_preserving(g, mapping))
                .collect(),
        },
        Type::Arrow(i, o, r) => Type::Arrow(
            Box::new(substitute_type_params_preserving(i, mapping)),
            Box::new(substitute_type_params_preserving(o, mapping)),
            r.clone(),
        ),
        Type::ForAll(vars, inner) => {
            let filtered: HashMap<String, Type> = mapping
                .iter()
                .filter(|(k, _)| !vars.contains(&TypeVarId::Rigid((*k).clone())))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            Type::ForAll(
                vars.clone(),
                Box::new(substitute_type_params_preserving(inner, &filtered)),
            )
        }
        Type::Tensor {
            dtype,
            shape,
            device,
        } => Type::Tensor {
            dtype: Box::new(substitute_type_params_preserving(dtype, mapping)),
            shape: substitute_shape_params(shape, mapping),
            device: match device {
                DeviceType::Var(TypeVarId::Rigid(name)) => match mapping.get(name.as_str()) {
                    Some(Type::Device(dev)) => DeviceType::Concrete(dev.clone()),
                    Some(Type::TypeVar(var)) => DeviceType::Var(var.clone()),
                    Some(Type::Any) => DeviceType::Any,
                    _ => device.clone(),
                },
                other => other.clone(),
            },
        },
        _ => ty.clone(),
    }
}
