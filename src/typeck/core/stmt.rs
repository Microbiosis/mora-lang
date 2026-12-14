//! Callable bodies, impl/trait method bodies, returns, assignments, and loops.

use super::prelude::*;
use super::*;

impl Checker<'_> {
    pub(super) fn infer_callable_body(
        &mut self,
        kind: CallableKind,
        params: &[HirParam],
        param_types: &[Type],
        ret: Type,
        body: &HirStmt,
        dim_params: &[String],
    ) -> Type {
        self.push_scope();
        // 资源标记按词法作用域隔离：函数体内的张量标记不得污染外层同名变量。
        let saved_grad = self.grad_tracked_tensors.clone();
        let saved_views = self.view_aliased_tensors.clone();
        let saved_aliased = self.aliased_source_tensors.clone();
        for param in params {
            self.grad_tracked_tensors.remove(&param.name);
            self.view_aliased_tensors.remove(&param.name);
            self.aliased_source_tensors.remove(&param.name);
        }
        // 维度泛型参数在体里既是 int 值（张量形状实参），也是形状符号名
        // （`[B, S]` 的 B/S）：两处登记才能让 reshape/slice 的维度表达式可读。
        let saved_const_params = std::mem::replace(
            &mut self.active_const_params,
            dim_params.iter().cloned().collect(),
        );
        for name in dim_params {
            if self.lookup(name).is_none() {
                self.bind_current(
                    name.clone(),
                    Binding {
                        mutable: false,
                        ty: Type::Int,
                        callable: None,
                    },
                );
            }
        }
        for (param, param_ty) in params.iter().zip(param_types.iter()) {
            self.validate_type_annotation_kinds(param_ty, body.span.span);
            if let Some(default) = &param.default {
                // 默认值类型必须与形参相容（旧 HM 同口径）。
                let default_ty = self.infer_or_recover(default);
                if !is_unknown_like(&default_ty)
                    && is_covered_type(&default_ty)
                    && !is_unknown_like(param_ty)
                    && is_covered_type(param_ty)
                {
                    let _ = self.constrain_subtype_hm(
                        default_ty,
                        param_ty.clone(),
                        default.span.span,
                        Some(format!(
                            "default value for parameter '{}' must match its parameter type",
                            param.name
                        )),
                    );
                }
            }
            self.bind_current(
                param.name.clone(),
                Binding {
                    mutable: false,
                    ty: param_ty.clone(),
                    callable: None,
                },
            );
        }
        self.validate_type_annotation_kinds(&ret, body.span.span);
        self.return_targets.push(ret.clone());
        let body_ty = self.infer_stmt_or_recover(body);
        self.return_targets.pop();
        self.pop_scope();
        self.active_const_params = saved_const_params;
        self.grad_tracked_tensors = saved_grad;
        self.view_aliased_tensors = saved_views;
        self.aliased_source_tensors = saved_aliased;
        if !is_unknown_like(&body_ty)
            && is_covered_type(&body_ty)
            && !is_unknown_like(&ret)
            && is_covered_type(&ret)
        {
            let _ = self.constrain_subtype_hm(
                body_ty.clone(),
                ret,
                body.span.span,
                Some(kind.return_hint().to_string()),
            );
        }
        body_ty
    }

    /// 推断一个 impl 声明的方法体（构造族 4）。
    ///
    /// self 绑定到目标类型解析后的形态（与旧 HM infer_impl_def 同口径）；impl 头
    /// 的 const 泛型参数在方法体里是 int 值（旧 HM 的 active_consts），必须先绑定
    /// 才能让 `return [IN, OUT]` 这类体不误报未绑定。每个方法体推断结束后按
    /// 注解有无回填调用点返回类型。
    pub(super) fn infer_impl_def(&mut self, stmt: &HirStmt) -> Type {
        let HirStmtKind::ImplDef {
            type_params,
            const_params,
            param_kinds,
            trait_name,
            trait_generics,
            target_type,
            target_generics,
            methods,
            ..
        } = &stmt.kind
        else {
            return Type::Unknown;
        };
        let self_ty = self
            .inference
            .resolve_impl_target_type(target_type, target_generics);
        let target_key = receiver_target_key(&self_ty).unwrap_or_else(|| target_type.clone());
        let binders =
            crate::typeck::rules::traits::impl_binders(type_params, const_params, param_kinds);
        let impl_identity = crate::typeck::rules::traits::impl_key(
            trait_name.as_deref().unwrap_or_default(),
            target_type,
            trait_generics,
            target_generics,
            &binders,
        );
        // 方法体作用域里的 const 泛型参数（值语义是 int）。
        let active_consts = self.collect_active_consts(const_params, target_type, target_generics);
        let saved_outer_consts = std::mem::replace(
            &mut self.outer_const_params,
            active_consts.iter().cloned().collect(),
        );
        let saved_dtype_vars = self.active_dtype_vars.clone();
        for (pname, kind) in param_kinds {
            if *kind == crate::common::types::GenericParamKind::DType {
                self.active_dtype_vars.insert(pname.clone());
            }
        }
        self.push_scope();
        for constant in &active_consts {
            self.bind_current(
                constant.clone(),
                Binding {
                    mutable: false,
                    ty: Type::Int,
                    callable: None,
                },
            );
        }
        for method in methods {
            let Some(signature) = self.find_impl_method_signature(
                trait_name.as_deref(),
                &target_key,
                &impl_identity,
                &method.name,
            ) else {
                // 预扫描应覆盖全部 impl 方法；缺失时保持沉默（不制造第二套签名）。
                continue;
            };
            let mut signature_types: Vec<Type> = signature.work_params.clone();
            signature_types.push(signature.work_ret.clone());
            let dim_params = dim_param_names(&active_consts, &signature_types);
            let body_ty = self.infer_callable_body(
                CallableKind::ImplMethod,
                &method.params,
                &signature.work_params,
                signature.work_ret.clone(),
                &method.body,
                &dim_params,
            );
            // 与旧 HM 一致：有返回注解时回填注解（已应用当前替换），否则回填
            // 体推断出的类型；Unknown 不回填，保持调用点签名的既有形态。
            let inferred = if method.return_type.is_some() {
                self.inference.subst.apply(&signature.work_ret)
            } else {
                self.inference.subst.apply(&body_ty)
            };
            if !is_unknown_like(&inferred) {
                self.recorded_method_returns.push((
                    MethodReturnKey {
                        target: target_key.clone(),
                        method: method.name.clone(),
                        trait_name: trait_name.clone(),
                        impl_key: impl_identity.clone(),
                    },
                    inferred.clone(),
                ));
                self.refresh_impl_method_return(
                    trait_name.as_deref(),
                    &target_key,
                    &impl_identity,
                    &method.name,
                    inferred,
                );
            }
        }
        self.pop_scope();
        self.outer_const_params = saved_outer_consts;
        self.active_dtype_vars = saved_dtype_vars;
        self.flush_numerics();
        Type::Nil
    }

    /// 推断一个 trait 声明的默认方法体（构造族 4）。
    ///
    /// self 绑定到 `dyn Trait`（含 trait 的刚性泛型参数），形参与返回里的
    /// `Self` 已在预扫描代换。默认体的推断只做诊断，不回填方法表 —— 与旧 HM
    /// infer_trait_def 一致（trait 声明的返回类型仍按注解/Any 投影）。
    pub(super) fn infer_trait_def(&mut self, stmt: &HirStmt) -> Type {
        let HirStmtKind::TraitDef { name, methods, .. } = &stmt.kind else {
            return Type::Unknown;
        };
        for method in methods {
            let Some(signature) = self
                .trait_method_sigs
                .iter()
                .find(|signature| {
                    signature.name == method.name
                        && signature
                            .trait_name
                            .as_deref()
                            .is_some_and(|trait_name| trait_name.eq_ignore_ascii_case(name))
                })
                .cloned()
            else {
                continue;
            };
            let Some(body) = method.default_body.as_deref() else {
                continue;
            };
            let mut signature_types: Vec<Type> = signature.work_params.clone();
            signature_types.push(signature.work_ret.clone());
            let dim_params = dim_param_names(&signature.method_type_params, &signature_types);
            let _ = self.infer_callable_body(
                CallableKind::TraitDefaultMethod,
                &method.params,
                &signature.work_params,
                signature.work_ret.clone(),
                body,
                &dim_params,
            );
            let inferred = self.inference.subst.apply(&signature.work_ret);
            if !is_unknown_like(&inferred) {
                self.recorded_method_returns.push((
                    MethodReturnKey {
                        target: name.clone(),
                        method: method.name.clone(),
                        trait_name: Some(name.clone()),
                        impl_key: format!("trait:{name}"),
                    },
                    inferred,
                ));
            }
        }
        self.flush_numerics();
        Type::Nil
    }

    /// `return`：对 `return_targets` 栈顶施加子类型约束，返回表达式的值类型。
    ///
    /// 值类型 Unknown / 未覆盖时只遍历不约束：未覆盖构造（方法调用、match、
    /// 闭包等）的结论不能当作真实返回类型去卡注解。
    pub(super) fn infer_return(&mut self, value: Option<&HirExpr>, span: Span) -> Type {
        let Some(target) = self.return_targets.last().cloned() else {
            // 程序顶层的 `return`：旧检查器拒绝（运行期它会静默终止程序、吞掉后续语句）。
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "return inside a function body".to_string(),
                got: "return at program top level".to_string(),
                span: Some(span),
            });
            return match value {
                Some(expr) => self.infer_or_recover(expr),
                None => Type::Nil,
            };
        };
        let Some(expr) = value else {
            if !is_unknown_like(&target) && is_covered_type(&target) {
                let _ = self.constrain_subtype_hm(
                    Type::Nil,
                    target,
                    span,
                    Some("空 return 必须与返回类型相容".to_string()),
                );
            }
            return Type::Nil;
        };
        let value_ty = self.infer_or_recover(expr);
        if !is_unknown_like(&value_ty)
            && is_covered_type(&value_ty)
            && !is_unknown_like(&target)
            && is_covered_type(&target)
        {
            let _ = self.constrain_subtype_hm(
                value_ty.clone(),
                target,
                expr.span.span,
                Some("return 表达式的类型必须与返回类型相容".to_string()),
            );
        }
        value_ty
    }

    /// `target = value`：值类型对目标变量类型施加子类型约束。
    ///
    /// 目标名不在词法作用域里时保持沉默：HIR 的 Assign 目标只有名字，模块级
    /// 声明、宏/kernel 名等尚未全部进入本构造族的词法环境，报未绑定会误报。
    pub(super) fn infer_assign(
        &mut self,
        target: &HirPlace,
        value: &HirExpr,
        stmt: &HirStmt,
    ) -> Type {
        let value_ty = self.infer_or_recover(value);
        let root = target.root_name();
        if let Some(binding) = self.lookup(root) {
            if !binding.mutable {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "mutable binding (declare it with 'let mut')".to_string(),
                    got: format!("assignment to immutable binding '{root}'"),
                    span: Some(stmt.span.span),
                });
            }
            let root_ty =
                self.inference
                    .instantiate_named_binding(root, &binding.ty, stmt.span.span);
            let target_ty = self.infer_place_type(target, &root_ty);
            if !is_unknown_like(&value_ty)
                && is_covered_type(&value_ty)
                && !is_unknown_like(&target_ty)
                && is_covered_type(&target_ty)
            {
                let _ = self.constrain_subtype_hm(
                    value_ty.clone(),
                    target_ty,
                    value.span.span,
                    Some("赋值表达式的类型必须与目标位置相容".to_string()),
                );
            }
        } else {
            self.infer_place_indexes(target);
            // 旧 HM 口径：`assign` 目标必须是已绑定名字，否则报未绑定。
            self.push_hm_error(HmTypeError::UnboundVariable {
                name: root.to_string(),
                span: stmt.span.span,
            });
        }
        self.update_tensor_resource_flags(root, value);
        value_ty
    }

    fn infer_place_type(&mut self, place: &HirPlace, root_ty: &Type) -> Type {
        match place {
            HirPlace::Local(_) => root_ty.clone(),
            HirPlace::Field { object, field } => {
                let object_ty = self.infer_place_type(object, root_ty);
                let resolved = self.inference.subst.apply(&object_ty);
                match resolved {
                    Type::Dict(_, value) => value.as_ref().clone(),
                    Type::Concrete { name, .. } => self
                        .struct_layouts
                        .get(&name)
                        .and_then(|layout| layout.fields.get(field))
                        .cloned()
                        .unwrap_or(Type::Unknown),
                    _ => Type::Unknown,
                }
            }
            HirPlace::Index { object, index } => {
                let object_ty = self.infer_place_type(object, root_ty);
                let _ = self.infer_or_recover(index);
                let resolved = self.inference.subst.apply(&object_ty);
                match resolved {
                    Type::List(element) => element.as_ref().clone(),
                    Type::Dict(_, value) => value.as_ref().clone(),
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
                }
            }
        }
    }

    fn infer_place_indexes(&mut self, place: &HirPlace) {
        match place {
            HirPlace::Local(_) => {}
            HirPlace::Field { object, .. } => self.infer_place_indexes(object),
            HirPlace::Index { object, index } => {
                self.infer_place_indexes(object);
                let _ = self.infer_or_recover(index);
            }
        }
    }

    /// `while cond ... end`：条件约束为 bool，循环体在子作用域推断，整体为 nil。
    pub(super) fn infer_while(&mut self, cond: &HirExpr, body: &HirStmt) -> Type {
        let cond_ty = self.infer_or_recover(cond);
        if !is_unknown_like(&cond_ty) && is_covered_type(&cond_ty) {
            let _ = self.constrain_subtype_hm(
                cond_ty,
                Type::Bool,
                cond.span.span,
                Some("while 条件必须是 bool".to_string()),
            );
        }
        self.push_scope();
        let _ = self.infer_stmt_or_recover(body);
        self.pop_scope();
        Type::Nil
    }

    /// `for var in iterable ... end`：迭代变量按可迭代对象的元素类型绑定。
    pub(super) fn infer_loop(&mut self, var: &str, iterable: &HirExpr, body: &HirStmt) -> Type {
        let iterable_ty = self.infer_or_recover(iterable);
        let element_ty = self.loop_element_type(&iterable_ty);
        self.push_scope();
        self.bind_current(
            var.to_string(),
            Binding {
                mutable: false,
                ty: element_ty,
                callable: None,
            },
        );
        let _ = self.infer_stmt_or_recover(body);
        self.pop_scope();
        Type::Nil
    }

    /// 循环变量的类型：list 取元素、string 取 char，其余（待推断/unknown/dict）
    /// 用 fresh 元变量占位，让体里的用法自然约束它——与旧 HM 的循环口径一致。
    pub(super) fn loop_element_type(&mut self, iterable_ty: &Type) -> Type {
        let resolved = self.inference.subst.apply(iterable_ty);
        match &resolved {
            Type::List(element) => (**element).clone(),
            Type::String => Type::Char,
            Type::Bytes => Type::Int,
            _ => self.inference.fresh_type_var(),
        }
    }
}

impl Checker<'_> {
    /// Validate a `struct` declaration: duplicate field names, `@tag(...)` metadata,
    /// and field default values against their declared types.
    pub(super) fn check_struct_field_metadata(
        &mut self,
        _struct_id: NodeIdRef,
        name: &str,
        fields: &[crate::hir::HirStructField],
        span: Span,
    ) {
        let mut seen_fields: HashSet<&str> = HashSet::new();
        for field in fields {
            if !seen_fields.insert(field.name.as_str()) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("distinct field names in struct '{name}'"),
                    got: format!("duplicate field '{}'", field.name),
                    span: Some(span),
                });
            }
            let mut seen_tags: HashSet<&str> = HashSet::new();
            for (tag_key, tag_value) in &field.tags {
                if tag_key.is_empty() {
                    self.push_hm_error(HmTypeError::InvalidLiteral {
                        what: "struct field @tag key".to_string(),
                        value: tag_key.clone(),
                        span: Some(span),
                    });
                }
                if !seen_tags.insert(tag_key.as_str()) {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!("distinct @tag keys on field '{name}.{}'", field.name),
                        got: format!("duplicate @tag key '{tag_key}'"),
                        span: Some(span),
                    });
                }
                if tag_key == "json" && tag_value != "-" {
                    for option in tag_value.split(',').skip(1) {
                        if !option.is_empty() && option != "omitempty" {
                            self.push_hm_error(HmTypeError::InvalidLiteral {
                                what: format!("@tag(json=...) option on '{name}.{}'", field.name),
                                value: option.to_string(),
                                span: Some(span),
                            });
                        }
                    }
                }
                if matches!(tag_key.as_str(), "param" | "buffer" | "transient")
                    && !tag_value.eq_ignore_ascii_case("true")
                    && !tag_value.eq_ignore_ascii_case("false")
                {
                    self.push_hm_error(HmTypeError::InvalidLiteral {
                        what: format!(
                            "@tag({tag_key}=...) boolean flag on '{name}.{}'",
                            field.name
                        ),
                        value: tag_value.clone(),
                        span: Some(span),
                    });
                }
            }
            let field_decl_ty = self
                .inference
                .resolve_type_aliases(field.type_hint.to_type());
            self.validate_type_annotation_kinds(&field_decl_ty, span);
            if let Some(default) = &field.default {
                let default_ty = self.infer_or_recover(default);
                let expected = field_decl_ty;
                if !is_unknown_like(&default_ty)
                    && is_covered_type(&default_ty)
                    && is_covered_type(&expected)
                {
                    let _ = self.constrain_subtype_hm(
                        default_ty,
                        expected,
                        default.span.span,
                        Some(format!(
                            "default value for struct field '{name}.{}' must match its declared type",
                            field.name
                        )),
                    );
                }
            }
        }
    }
}
