//! Foundation #4: `dtype`/`device` 泛型种属检查、显式泛型函数调用、`DynTensor::pack`、
//! 存在类型 `unpack` 消除（含四通道 Skolem 逃逸检查）及 `D`/`Dev`/`x.dtype()`/`x.device()` 见证溯源。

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

/// 剥除内部 Skolem 唯一后缀（如 `"D#u3"` → `"D"`），用于人类可读诊断。
pub(crate) fn display_skolem(raw: &str) -> &str {
    raw.split("#u").next().unwrap_or(raw)
}

/// 检查类型 `ty` 是否包含 `skolems` 集合中的任一局部 Skolem 刚性变量。
pub(crate) fn find_escaped_skolem(ty: &Type, skolems: &HashSet<String>) -> Option<String> {
    if skolems.is_empty() {
        return None;
    }
    match ty {
        Type::TypeVar(TypeVarId::Rigid(name)) if skolems.contains(name) => Some(name.clone()),
        Type::List(elem) | Type::Channel(elem) | Type::TaskHandle(elem) => {
            find_escaped_skolem(elem, skolems)
        }
        Type::Dict(k, v) | Type::Result_(k, v) | Type::Cons(k, v) => {
            find_escaped_skolem(k, skolems).or_else(|| find_escaped_skolem(v, skolems))
        }
        Type::Tuple(items) => items
            .iter()
            .find_map(|item| find_escaped_skolem(item, skolems)),
        Type::Union(members) => members.iter().find_map(|m| find_escaped_skolem(m, skolems)),
        Type::Trait { generics, .. }
        | Type::Concrete { generics, .. }
        | Type::TraitObject { generics, .. } => generics
            .iter()
            .find_map(|g| find_escaped_skolem(g, skolems)),
        Type::Arrow(inp, out, _) => {
            find_escaped_skolem(inp, skolems).or_else(|| find_escaped_skolem(out, skolems))
        }
        Type::ForAll(bound, inner) => {
            let mut filtered = skolems.clone();
            for b in bound {
                if let TypeVarId::Rigid(name) = b {
                    filtered.remove(name);
                }
            }
            find_escaped_skolem(inner, &filtered)
        }
        Type::Tensor {
            dtype,
            shape,
            device,
        } => {
            if let Some(hit) = find_escaped_skolem(dtype, skolems) {
                return Some(hit);
            }
            match shape {
                ShapeType::Unranked(Some(TypeVarId::Rigid(name))) if skolems.contains(name) => {
                    return Some(name.clone());
                }
                ShapeType::Ranked(dims) => {
                    for dim in dims {
                        if let Some(hit) = find_escaped_skolem_in_dim(dim, skolems) {
                            return Some(hit);
                        }
                    }
                }
                _ => {}
            }
            if let DeviceType::Var(TypeVarId::Rigid(name)) = device
                && skolems.contains(name)
            {
                return Some(name.clone());
            }
            None
        }
        _ => None,
    }
}

fn find_escaped_skolem_in_dim(dim: &DimExpr, skolems: &HashSet<String>) -> Option<String> {
    match dim {
        DimExpr::Symbolic(name) if skolems.contains(name) => Some(name.clone()),
        DimExpr::BinOp(_, lhs, rhs) => find_escaped_skolem_in_dim(lhs, skolems)
            .or_else(|| find_escaped_skolem_in_dim(rhs, skolems)),
        _ => None,
    }
}

impl Inferencer {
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
            let resolved = self.hm.subst.apply(arg);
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

    /// 递归检查类型注解中具名泛型实例（如 `Linear<string, cpu, 4, 3>`）的实参种属。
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

    /// 按声明顺序将显式泛型实参映射到参数名表（有 `param_kinds` 时严格按位映射，
    /// 彻底避免混用 `dtype`/`device`/`const` 时靠 `ConstInt` 猜测错位）。
    pub(crate) fn ordered_generic_mapping(
        &self,
        param_kinds: &[(String, GenericParamKind)],
        type_params: &[String],
        const_params: &[String],
        explicit: &[Type],
    ) -> HashMap<String, Type> {
        if !param_kinds.is_empty() && !explicit.is_empty() {
            let mut mapping = HashMap::with_capacity(param_kinds.len());
            for ((pname, _), arg) in param_kinds.iter().zip(explicit.iter()) {
                mapping.insert(pname.clone(), arg.clone());
            }
            return mapping;
        }
        self.generic_argument_mapping(type_params, const_params, explicit)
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
        let explicit: Vec<Type> = type_args
            .iter()
            .map(|hint| self.hm.resolve_type_aliases(hint.to_type()))
            .collect();
        for arg_ty in &explicit {
            self.validate_type_annotation_kinds(arg_ty, span);
        }
        let Some(binding) = self.lookup(name).cloned() else {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::UnboundVariable {
                name: name.to_string(),
                span,
            });
            return Type::Unknown;
        };

        let mut mapping: HashMap<String, Type> = HashMap::new();
        if let Some(sig) = self.fn_signatures.get(name).cloned() {
            if !sig.param_kinds.is_empty() {
                self.validate_generic_arg_kinds(name, &sig.param_kinds, &explicit, span);
                for ((pname, _), arg) in sig.param_kinds.iter().zip(explicit.iter()) {
                    mapping.insert(pname.clone(), arg.clone());
                }
            } else {
                for (pname, arg) in sig.type_params.iter().zip(explicit.iter()) {
                    mapping.insert(pname.clone(), arg.clone());
                }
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
        let raw_ty = self.infer_expr(target_expr);
        let resolved = self.hm.subst.apply(&raw_ty);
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

    /// `unpack e1 as x1: Tensor<D, [S, H], Dev>, ... in body [else fallback] end`
    ///
    /// 存在类型消除核心：
    /// 1. 校验每个 scrutinee 是 `DynTensor` / `Tensor`（拒绝非张量具体类型）；
    /// 2. 为本块新引入的 `D` / `Dev` / 维度符号 / 形状变量铸造带唯一 `#u{uid}` 后缀的刚性 Skolem；
    ///    同一 `unpack` 头部重复出现的名字共享同一 Skolem（并在运行期校验相等）；
    ///    外层 `const N: int` 保持为外层维度常量（允许经运行期检查后合法逃逸）；
    /// 3. 在体作用域内绑定张量变量及见证局部变量（`D: string` / `Dev: string` / `S: list<int>` / `H: int`）；
    /// 4. 退出前做完整四通道 Skolem 逃逸检查（块结果、`return` 目标、外层词法绑定、以及体中 `return` 立即检查）。
    pub(crate) fn infer_unpack(
        &mut self,
        bindings: &[HirUnpackBinding],
        body: &HirStmt,
        else_branch: Option<&HirStmt>,
        span: Span,
    ) -> Type {
        self.unpack_counter += 1;
        let uid = self.unpack_counter;

        let mut local_skolems: HashSet<String> = HashSet::new();
        let mut bound_dtypes: HashMap<String, Type> = HashMap::new();
        let mut bound_devices: HashMap<String, DeviceType> = HashMap::new();
        let mut bound_dims: HashMap<String, String> = HashMap::new();
        let mut bound_shapes: HashMap<String, TypeVarId> = HashMap::new();

        // 记录需绑定进体作用域的局部变量与见证
        let mut tensor_locals: Vec<(String, Type, bool)> = Vec::with_capacity(bindings.len());
        let mut dtype_locals: Vec<(String, Type)> = Vec::new();
        let mut device_locals: Vec<(String, DeviceType)> = Vec::new();
        let mut shape_locals: Vec<String> = Vec::new();
        let mut dim_locals: Vec<(String, String)> = Vec::new();

        for (bidx, binding) in bindings.iter().enumerate() {
            let scrutinee_ty = self.infer_expr(&binding.scrutinee);
            let resolved_scrutinee = self.hm.subst.apply(&scrutinee_ty);
            let is_grad = self.expr_produces_grad_tensor(&binding.scrutinee);
            let scrutinee_ok = matches!(
                resolved_scrutinee,
                Type::DynTensor
                    | Type::Tensor { .. }
                    | Type::Any
                    | Type::Unknown
                    | Type::Error
                    | Type::TypeVar(_)
            );
            if !scrutinee_ok {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "DynTensor or Tensor for unpack scrutinee".to_string(),
                    got: resolved_scrutinee.name(),
                    span: Some(binding.scrutinee.span.span),
                });
            }

            let raw_target = self.hm.resolve_type_aliases(binding.target_type.to_type());
            let Type::Tensor {
                dtype: raw_dtype,
                shape: raw_shape,
                device: raw_device,
            } = raw_target
            else {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "Tensor<DType, Shape, Device> target type in unpack binding"
                        .to_string(),
                    got: raw_target.name(),
                    span: Some(span),
                });
                tensor_locals.push((binding.var.clone(), Type::Error, is_grad));
                continue;
            };

            // 1) DType 解析：具体 DType / 通配 `_` / 同头复用 / 新局部 Skolem
            let resolved_dtype = match raw_dtype.as_ref() {
                dt if dt.as_dtype().is_some() => dt.clone(),
                Type::Any => {
                    let sk = format!("_D#u{uid}_{bidx}");
                    local_skolems.insert(sk.clone());
                    Type::TypeVar(TypeVarId::Rigid(sk))
                }
                Type::Concrete { name, generics, .. } if generics.is_empty() && name == "_" => {
                    let sk = format!("_D#u{uid}_{bidx}");
                    local_skolems.insert(sk.clone());
                    Type::TypeVar(TypeVarId::Rigid(sk))
                }
                Type::TypeVar(TypeVarId::Rigid(name)) if name == "_" => {
                    let sk = format!("_D#u{uid}_{bidx}");
                    local_skolems.insert(sk.clone());
                    Type::TypeVar(TypeVarId::Rigid(sk))
                }
                Type::TypeVar(TypeVarId::Rigid(name)) => {
                    if let Some(existing) = bound_dtypes.get(name) {
                        existing.clone()
                    } else {
                        let sk = format!("{name}#u{uid}");
                        let sk_ty = Type::TypeVar(TypeVarId::Rigid(sk.clone()));
                        local_skolems.insert(sk);
                        bound_dtypes.insert(name.clone(), sk_ty.clone());
                        dtype_locals.push((name.clone(), sk_ty.clone()));
                        sk_ty
                    }
                }
                Type::Concrete { name, generics, .. }
                    if generics.is_empty()
                        && !Type::is_builtin_type_name(name)
                        && !self.struct_layouts.contains_key(name)
                        && !self.enum_layouts.contains_key(name) =>
                {
                    if let Some(existing) = bound_dtypes.get(name) {
                        existing.clone()
                    } else {
                        let sk = format!("{name}#u{uid}");
                        let sk_ty = Type::TypeVar(TypeVarId::Rigid(sk.clone()));
                        local_skolems.insert(sk);
                        bound_dtypes.insert(name.clone(), sk_ty.clone());
                        dtype_locals.push((name.clone(), sk_ty.clone()));
                        sk_ty
                    }
                }
                other => {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: "valid tensor DType or existential dtype variable in unpack"
                            .to_string(),
                        got: other.name(),
                        span: Some(span),
                    });
                    Type::Error
                }
            };

            // 2) Device 解析：具体设备 / 通配 `_` / 同头复用 / 新局部 Skolem
            let resolved_device = match &raw_device {
                DeviceType::Concrete(dev) => DeviceType::Concrete(dev.clone()),
                DeviceType::Any => {
                    let sk = format!("_Dev#u{uid}_{bidx}");
                    local_skolems.insert(sk.clone());
                    DeviceType::Var(TypeVarId::Rigid(sk))
                }
                DeviceType::Var(TypeVarId::Rigid(name)) if name == "_" => {
                    let sk = format!("_Dev#u{uid}_{bidx}");
                    local_skolems.insert(sk.clone());
                    DeviceType::Var(TypeVarId::Rigid(sk))
                }
                DeviceType::Var(TypeVarId::Rigid(name)) => {
                    if let Some(existing) = bound_devices.get(name) {
                        existing.clone()
                    } else {
                        let sk = format!("{name}#u{uid}");
                        let sk_dev = DeviceType::Var(TypeVarId::Rigid(sk.clone()));
                        local_skolems.insert(sk);
                        bound_devices.insert(name.clone(), sk_dev.clone());
                        device_locals.push((name.clone(), sk_dev.clone()));
                        sk_dev
                    }
                }
                other => other.clone(),
            };

            // 3) Shape 解析：Unranked / Ranked（常量维、同头复用、外层 const 维、新局部维度 Skolem、复合算术维）
            let resolved_shape = match &raw_shape {
                ShapeType::Unranked(None) => {
                    let sk = format!("_S#u{uid}_{bidx}");
                    local_skolems.insert(sk.clone());
                    ShapeType::Unranked(Some(TypeVarId::Rigid(sk)))
                }
                ShapeType::Unranked(Some(TypeVarId::Rigid(name))) => {
                    if let Some(existing) = bound_shapes.get(name) {
                        ShapeType::Unranked(Some(existing.clone()))
                    } else {
                        let sk = format!("{name}#u{uid}");
                        let vid = TypeVarId::Rigid(sk.clone());
                        local_skolems.insert(sk);
                        bound_shapes.insert(name.clone(), vid.clone());
                        shape_locals.push(name.clone());
                        ShapeType::Unranked(Some(vid))
                    }
                }
                ShapeType::Ranked(dims) => {
                    let mut out_dims = Vec::with_capacity(dims.len());
                    for (axis, dim) in dims.iter().enumerate() {
                        let resolved_dim = match dim {
                            DimExpr::Known(n) => DimExpr::Known(*n),
                            DimExpr::Symbolic(sym) if sym == "_" => {
                                let sk = format!("_Dim#u{uid}_{bidx}_{axis}");
                                local_skolems.insert(sk.clone());
                                DimExpr::Symbolic(sk)
                            }
                            DimExpr::Symbolic(sym) => {
                                if let Some(existing_sk) = bound_dims.get(sym) {
                                    DimExpr::Symbolic(existing_sk.clone())
                                } else if self.outer_const_params.contains(sym) {
                                    // 外层 `const N: int`：直接检查运行期相等，不引入局部 Skolem。
                                    DimExpr::Symbolic(sym.clone())
                                } else {
                                    let sk = format!("{sym}#u{uid}");
                                    local_skolems.insert(sk.clone());
                                    bound_dims.insert(sym.clone(), sk.clone());
                                    dim_locals.push((sym.clone(), sk.clone()));
                                    DimExpr::Symbolic(sk)
                                }
                            }
                            DimExpr::BinOp(..) => {
                                // 复合算术维（如 `[S, H * HD]`）：要求其中所有符号已在前面轴或外层 const 绑定。
                                let mut missing: Vec<String> = Vec::new();
                                let rewritten = dim.map_leaves(&mut |leaf| match leaf {
                                    DimExpr::Symbolic(sym) => {
                                        if let Some(sk) = bound_dims.get(sym) {
                                            DimExpr::Symbolic(sk.clone())
                                        } else if self.outer_const_params.contains(sym) {
                                            DimExpr::Symbolic(sym.clone())
                                        } else {
                                            missing.push(sym.clone());
                                            DimExpr::Symbolic(sym.clone())
                                        }
                                    }
                                    other => other.clone(),
                                });
                                for m in missing {
                                    self.push_hm_error(HmTypeError::UnificationFailure {
                                        expected: format!(
                                            "dimension variable '{m}' bound by an earlier unpack axis or outer const generic"
                                        ),
                                        got: format!(
                                            "unbound dimension '{m}' inside arithmetic dimension expression '{dim}'"
                                        ),
                                        span: Some(span),
                                    });
                                }
                                rewritten.simplify()
                            }
                            other => other.clone(),
                        };
                        out_dims.push(resolved_dim);
                    }
                    ShapeType::Ranked(out_dims)
                }
                other => other.clone(),
            };

            let tensor_ty = Type::Tensor {
                dtype: Box::new(resolved_dtype),
                shape: resolved_shape,
                device: resolved_device,
            };
            tensor_locals.push((binding.var.clone(), tensor_ty, is_grad));
        }

        // 进入存在类型作用域
        let outer_scope_count = self.scopes.len();
        self.push_scope();
        let saved_dtype_witnesses = self.active_dtype_witnesses.clone();
        let saved_device_witnesses = self.active_device_witnesses.clone();
        let saved_dim_aliases = self.active_dim_aliases.clone();
        let saved_const_params = self.active_const_params.clone();
        let saved_grad = self.grad_tracked_tensors.clone();
        let saved_dtype_vars = self.active_dtype_vars.clone();

        for (name, ty) in &dtype_locals {
            self.active_dtype_witnesses.insert(name.clone(), ty.clone());
            if let Type::TypeVar(TypeVarId::Rigid(sk)) = ty {
                self.active_dtype_vars.insert(sk.clone());
            }
            self.bind_current(
                name.clone(),
                Binding {
                    mutable: false,
                    ty: Type::String,
                    callable: None,
                },
            );
        }
        for (_, ty, _) in &tensor_locals {
            if let Type::Tensor { dtype, .. } = ty
                && let Type::TypeVar(TypeVarId::Rigid(sk)) = dtype.as_ref()
            {
                self.active_dtype_vars.insert(sk.clone());
            }
        }
        for (name, dev) in &device_locals {
            self.active_device_witnesses
                .insert(name.clone(), dev.clone());
            self.bind_current(
                name.clone(),
                Binding {
                    mutable: false,
                    ty: Type::String,
                    callable: None,
                },
            );
        }
        for name in &shape_locals {
            self.bind_current(
                name.clone(),
                Binding {
                    mutable: false,
                    ty: Type::List(Box::new(Type::Int)),
                    callable: None,
                },
            );
        }
        for (name, sk) in &dim_locals {
            self.active_dim_aliases.insert(name.clone(), sk.clone());
            self.active_const_params.insert(name.clone());
            self.bind_current(
                name.clone(),
                Binding {
                    mutable: false,
                    ty: Type::Int,
                    callable: None,
                },
            );
        }
        for (var, ty, is_grad) in &tensor_locals {
            self.bind_current(
                var.clone(),
                Binding {
                    mutable: false,
                    ty: ty.clone(),
                    callable: None,
                },
            );
            if *is_grad {
                self.grad_tracked_tensors.insert(var.clone());
            } else {
                self.grad_tracked_tensors.remove(var);
            }
        }
        self.active_unpack_skolems.push(local_skolems.clone());

        let body_ty = self.infer_branch(body);
        self.flush_numerics();

        // 四通道 Skolem 逃逸检查（块结果 + return 目标 + 外层词法绑定；体内 return 已即时检查）
        let mut body_resolved = self.hm.subst.apply(&body_ty);
        if let Some(leaked) = find_escaped_skolem(&body_resolved, &local_skolems) {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "type free of local unpack existential variables (pack tensors with .into_dyn() or DynTensor::pack())".to_string(),
                got: format!(
                    "existential variable '{}' escapes unpack scope in result type '{}'",
                    display_skolem(&leaked),
                    body_resolved.name()
                ),
                span: Some(body.span.span),
            });
            body_resolved = Type::Error;
        }
        for target in self.return_targets.clone() {
            let resolved_target = self.hm.subst.apply(&target);
            if let Some(leaked) = find_escaped_skolem(&resolved_target, &local_skolems) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "return type free of local unpack existential variables (pack tensors with .into_dyn())".to_string(),
                    got: format!(
                        "existential variable '{}' escapes unpack scope via return type '{}'",
                        display_skolem(&leaked),
                        resolved_target.name()
                    ),
                    span: Some(body.span.span),
                });
            }
        }
        // 外层作用域变量不可因 meta-var 合一或 assign 泄露局部 Skolem
        let mut outer_leaks: Vec<(String, String, String)> = Vec::new();
        for scope in &self.scopes[..outer_scope_count] {
            for (var_name, binding) in scope {
                let resolved_var = self.hm.subst.apply(&binding.ty);
                if let Some(leaked) = find_escaped_skolem(&resolved_var, &local_skolems) {
                    outer_leaks.push((var_name.clone(), leaked, resolved_var.name()));
                }
            }
        }
        for (var_name, leaked, ty_name) in outer_leaks {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!(
                    "outer variable '{var_name}' type free of local unpack existential variables"
                ),
                got: format!(
                    "existential variable '{}' escapes unpack scope into outer binding '{var_name}: {ty_name}'",
                    display_skolem(&leaked)
                ),
                span: Some(body.span.span),
            });
        }

        // 退出存在类型作用域
        self.active_unpack_skolems.pop();
        self.pop_scope();
        self.active_dtype_witnesses = saved_dtype_witnesses;
        self.active_device_witnesses = saved_device_witnesses;
        self.active_dim_aliases = saved_dim_aliases;
        self.active_const_params = saved_const_params;
        self.grad_tracked_tensors = saved_grad;
        self.active_dtype_vars = saved_dtype_vars;

        let Some(else_stmt) = else_branch else {
            return body_resolved;
        };
        let else_ty = self.infer_branch(else_stmt);
        let else_resolved = self.hm.subst.apply(&else_ty);
        if is_unknown_like(&body_resolved)
            || is_unknown_like(&else_resolved)
            || !is_covered_type(&body_resolved)
            || !is_covered_type(&else_resolved)
        {
            return Type::Unknown;
        }
        if matches!(
            (&body_resolved, &else_resolved),
            (Type::Int, Type::Float) | (Type::Float, Type::Int)
        ) {
            Type::Float
        } else if !matches!(&body_resolved, Type::TypeVar(_))
            && !matches!(&else_resolved, Type::TypeVar(_))
            && !else_resolved.subtype_of(&body_resolved)
            && body_resolved.subtype_of(&else_resolved)
        {
            else_resolved
        } else {
            self.constrain_subtype(
                else_resolved,
                body_resolved.clone(),
                else_stmt.span.span,
                Some("unpack 的 in 分支与 else 分支类型必须一致".to_string()),
            );
            body_resolved
        }
    }

    /// 读取表达式携带的静态 `DType` 见证：`unpack` 绑定的 `D` 或 `x.dtype()`（`x: Tensor<D, _, _>`）。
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
                let resolved = self.hm.subst.apply(&recv_ty);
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
                let resolved = self.hm.subst.apply(&recv_ty);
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

    pub(crate) fn lookup_recorded_expr_type(&self, id: NodeIdRef) -> Option<Type> {
        self.recorded_exprs
            .iter()
            .rev()
            .find(|(nid, _)| *nid == id)
            .map(|(_, ty)| ty.clone())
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
