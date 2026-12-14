//! Existential `unpack` elimination: Skolem parameters, witness bindings, and the
//! four-channel Skolem escape check.

use super::call_generic::{is_valid_const_int_arg, is_valid_device_arg, is_valid_dtype_arg};
use super::prelude::*;
use super::*;

/// 剥除内部 Skolem 唯一后缀（如 `"D#u3"` → `"D"`），用于人类可读诊断。
pub(super) fn display_skolem(raw: &str) -> &str {
    raw.split("#u").next().unwrap_or(raw)
}

/// 检查类型 `ty` 是否包含 `skolems` 集合中的任一局部 Skolem 刚性变量。
pub(super) fn find_escaped_skolem(ty: &Type, skolems: &HashSet<String>) -> Option<String> {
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

impl Checker<'_> {
    pub(super) fn infer_unpack(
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
            let scrutinee_ty = self.infer_or_recover(&binding.scrutinee);
            let resolved_scrutinee = self.inference.subst.apply(&scrutinee_ty);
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

            let raw_target = self
                .inference
                .resolve_type_aliases(binding.target_type.to_type());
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
        let outer_scope_count = self.env.scope_depth();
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

        let body_ty = self.infer_stmt_or_recover(body);
        self.flush_numerics();

        // 四通道 Skolem 逃逸检查（块结果 + return 目标 + 外层词法绑定；体内 return 已即时检查）
        let mut body_resolved = self.inference.subst.apply(&body_ty);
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
            let resolved_target = self.inference.subst.apply(&target);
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
        for (var_name, var_ty) in self.env.bindings_in_outer_scopes(outer_scope_count) {
            let resolved_var = self.inference.subst.apply(&var_ty);
            if let Some(leaked) = find_escaped_skolem(&resolved_var, &local_skolems) {
                outer_leaks.push((var_name, leaked, resolved_var.name()));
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
        let else_ty = self.infer_stmt_or_recover(else_stmt);
        let else_resolved = self.inference.subst.apply(&else_ty);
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
            self.constrain_subtype_hm(
                else_resolved,
                body_resolved.clone(),
                else_stmt.span.span,
                Some("unpack 的 in 分支与 else 分支类型必须一致".to_string()),
            );
            body_resolved
        }
    }
}
