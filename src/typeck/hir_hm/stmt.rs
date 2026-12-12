//! 语句层推断：语句、let、FnDef/impl/trait 体、return/assign、while/loop。

use super::*;

impl Inferencer {
    /// 推断一条语句；返回它在旧 HM 口径下的值类型。
    ///
    /// None 表示该语句尚未纳入构造族 1/2/3：不报错，也不进入子节点。
    pub(crate) fn infer_stmt(&mut self, stmt: &HirStmt) -> Option<Type> {
        match &stmt.kind {
            HirStmtKind::Block(stmts) => Some(self.infer_block(stmts)),
            HirStmtKind::Let {
                name,
                mutable,
                type_hint,
                value,
                init_body,
            } => Some(self.infer_let(
                stmt.id(),
                name,
                *mutable,
                type_hint.as_ref(),
                value.as_ref(),
                init_body.as_deref(),
            )),
            HirStmtKind::Expr(expr) => Some(self.infer_expr(expr)),
            // 构造族 3：函数体推断。
            HirStmtKind::FnDef {
                name, params, body, ..
            } => Some(self.infer_fn_def(stmt.id(), name, params, body)),
            // 构造族 4：impl 方法体与 trait 默认体推断。
            HirStmtKind::ImplDef { .. } => Some(self.infer_impl_def(stmt)),
            HirStmtKind::TraitDef { .. } => Some(self.infer_trait_def(stmt)),
            HirStmtKind::Return(value) => Some(self.infer_return(value.as_ref(), stmt.span.span)),
            HirStmtKind::Assign { target, value } => Some(self.infer_assign(target, value, stmt)),
            HirStmtKind::While { cond, body, .. } => Some(self.infer_while(cond, body)),
            HirStmtKind::Loop {
                var,
                iterable,
                body,
                ..
            } => Some(self.infer_loop(var, iterable, body)),
            // export 只影响跨模块可见性，类型与效果和不加 export 时相同：透明遍历
            // 被包裹声明。否则 `export let` 的绑定不会登记、其值也不会被遍历。
            HirStmtKind::Public { decl, .. } => self.infer_stmt(decl),
            // 构造族 6：其余语句/声明的子表达式遍历。声明本身没有值类型，
            // 统一返回 nil；子表达式逐个推断并登记结论。
            HirStmtKind::StructDef { name, fields, .. } => {
                // 编译期 `@tag(k=v)` 元数据校验 + 默认值结论（旧 HM infer_struct_def
                // 同口径：`param`/`buffer`/`transient` 是布尔开关；`json` 只认
                // `-` 或逗号后的 `omitempty`；tag 键不得重复）。
                let mut seen_fields: HashSet<&str> = HashSet::new();
                for field in fields {
                    if !seen_fields.insert(field.name.as_str()) {
                        self.push_hm_error(HmTypeError::UnificationFailure {
                            expected: format!("distinct field names in struct '{name}'"),
                            got: format!("duplicate field '{}'", field.name),
                            span: Some(stmt.span.span),
                        });
                    }
                    let mut seen_tags: HashSet<&str> = HashSet::new();
                    for (tag_key, tag_value) in &field.tags {
                        if tag_key.is_empty() {
                            self.push_hm_error(HmTypeError::InvalidLiteral {
                                what: "struct field @tag key".to_string(),
                                value: tag_key.clone(),
                                span: Some(stmt.span.span),
                            });
                        }
                        if !seen_tags.insert(tag_key.as_str()) {
                            self.push_hm_error(HmTypeError::UnificationFailure {
                                expected: format!(
                                    "distinct @tag keys on field '{name}.{}'",
                                    field.name
                                ),
                                got: format!("duplicate @tag key '{tag_key}'"),
                                span: Some(stmt.span.span),
                            });
                        }
                        if tag_key == "json" && tag_value != "-" {
                            for option in tag_value.split(',').skip(1) {
                                if !option.is_empty() && option != "omitempty" {
                                    self.push_hm_error(HmTypeError::InvalidLiteral {
                                        what: format!(
                                            "@tag(json=...) option on '{name}.{}'",
                                            field.name
                                        ),
                                        value: option.to_string(),
                                        span: Some(stmt.span.span),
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
                                span: Some(stmt.span.span),
                            });
                        }
                    }
                    // 字段默认值必须与声明类型相容（与参数默认值同一口径）。
                    let field_decl_ty = self.hm.resolve_type_aliases(field.type_hint.to_type());
                    self.validate_type_annotation_kinds(&field_decl_ty, stmt.span.span);
                    if let Some(default) = &field.default {
                        let default_ty = self.infer_expr(default);
                        let expected = field_decl_ty;
                        if !is_unknown_like(&default_ty)
                            && is_covered_type(&default_ty)
                            && is_covered_type(&expected)
                        {
                            let _ = self.constrain_subtype(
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
                Some(Type::Nil)
            }
            HirStmtKind::KernelDef {
                name,
                params,
                shared,
                body,
            } => {
                // kernel 体的静态语义由 `typeck::kernel` 负责（单一事实源）：
                // 体内标量类型、语句形式、内建名与共享内存边界都在降级时检查。
                // 这里不再用通用 HM 遍历 kernel 体 —— kernel 的标量域（i32/f32/f64/
                // bool 与 buffer 元素）与语言层数值塔不同，通用推断会产生误报
                // （例如 `let i: i32 = 0` 的 int 字面量、i32 与 int 字面量比较）。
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
                Some(Type::Nil)
            }
            HirStmtKind::MacroDef { params, body, .. } => {
                // 宏体是活表达式（旧 HM 按函数体检查）：形参按 fresh 元变量绑定，
                // 体在**正常模式**下推断 —— 未绑定变量与类型不匹配必须成为诊断
                // （D274：宏体曾整段静默，运行期才暴露）。宏体看得见外层作用域。
                self.push_scope();
                for param in params {
                    let ty = self.hm.fresh_type_var();
                    self.bind_current(
                        param.clone(),
                        Binding {
                            mutable: false,
                            ty,
                            callable: None,
                        },
                    );
                }
                // 宏体是独立函数体：体里的 return 合法。
                self.return_targets.push(self.hm.fresh_type_var());
                let _ = self.infer_branch(body);
                self.return_targets.pop();
                self.pop_scope();
                Some(Type::Nil)
            }
            HirStmtKind::NoGrad { body } => {
                self.no_grad_depth += 1;
                let ty = self.infer_branch(body);
                self.no_grad_depth = self.no_grad_depth.saturating_sub(1);
                Some(ty)
            }
            HirStmtKind::Defer { body } => {
                let _ = self.infer_branch(body);
                Some(Type::Nil)
            }
            HirStmtKind::Parallel { body } | HirStmtKind::Worker { body, .. } => {
                // worker/parallel 体是函数作用域：体里的 return 合法。
                self.push_scope();
                self.return_targets.push(self.hm.fresh_type_var());
                let _ = self.infer_branch(body);
                self.return_targets.pop();
                self.pop_scope();
                Some(Type::Nil)
            }
            HirStmtKind::Transaction { body, compensation } => {
                self.push_scope();
                self.return_targets.push(self.hm.fresh_type_var());
                let _ = self.infer_branch(body);
                let _ = self.infer_branch(compensation);
                self.return_targets.pop();
                self.pop_scope();
                Some(Type::Nil)
            }
            HirStmtKind::Eval { given, expects, .. } => {
                let _ = self.infer_expr(given);
                for expected in expects {
                    let _ = self.infer_expr(expected);
                }
                Some(Type::Nil)
            }
            HirStmtKind::Aggregate { value, .. } => {
                let _ = self.infer_expr(value);
                Some(Type::Nil)
            }
            HirStmtKind::Select { arms } => Some(self.infer_select(arms)),
            // 纯声明/空语句：没有子表达式（或子表达式已由预扫描消费）。
            HirStmtKind::TypeAlias { .. }
            | HirStmtKind::EnumDef { .. }
            | HirStmtKind::Module(_)
            | HirStmtKind::Use(_)
            | HirStmtKind::EffectSig { .. }
            | HirStmtKind::Commit
            | HirStmtKind::Rollback
            | HirStmtKind::Break { .. }
            | HirStmtKind::Continue { .. } => Some(Type::Nil),
        }
    }

    /// 块的值类型：最后一个语句的结论；空块为 nil。
    pub(crate) fn infer_block(&mut self, stmts: &[HirStmt]) -> Type {
        self.push_scope();
        let mut last = Type::Nil;
        for stmt in stmts {
            last = match self.infer_stmt(stmt) {
                Some(ty) => ty,
                None => Type::Unknown,
            };
        }
        self.pop_scope();
        last
    }

    /// if 分支体在 HIR 中恒为块语句；防御性地兼容其它形态。
    pub(crate) fn infer_branch(&mut self, stmt: &HirStmt) -> Type {
        match &stmt.kind {
            HirStmtKind::Block(stmts) => self.infer_block(stmts),
            _ => self.infer_stmt(stmt).unwrap_or(Type::Unknown),
        }
    }

    pub(crate) fn infer_let(
        &mut self,
        stmt_id: NodeIdRef,
        name: &str,
        mutable: bool,
        type_hint: Option<&TypeHint>,
        value: Option<&HirExpr>,
        init_body: Option<&HirStmt>,
    ) -> Type {
        // HIR lowering 的 `let` 注解取的是节点后代里的第一个 TypeRef：闭包值内部
        // 形参的注解会被误当成 let 注解。当前类型语法没有箭头类型，闭包值的 let
        // 注解不可表达，因此这里按「无注解」处理（注解侧的修正属 lowering 职责，
        // 必须先在上游修，不能靠类型检查器解释错误的注解）。
        let type_hint = match value {
            Some(expr) if matches!(expr.kind, HirExprKind::Closure { .. }) => None,
            _ => type_hint,
        };
        if let Some(init_body) = init_body {
            // let 的初始化块（do ... end）：绑定值语义尚未接入（旧 HM 以块值
            // 为绑定类型），但块的子表达式必须进入遍历面才能有结论。
            let _ = self.infer_branch(init_body);
            self.bind_current(
                name.to_string(),
                Binding {
                    mutable,
                    ty: Type::Unknown,
                    callable: None,
                },
            );
            self.recorded_bindings.push((stmt_id, Type::Unknown));
            self.flush_numerics();
            return Type::Unknown;
        }
        let value_ty = match value {
            Some(expr) => self.infer_expr(expr),
            None => Type::Nil,
        };
        // 具名/默认实参需要形参规范：闭包字面量登记自己的形参名，变量别名沿用
        // 被引用名字的规范（与旧 HM infer_let 的 fn_param_specs 投影同向）。
        match value {
            Some(HirExpr {
                kind: HirExprKind::Closure { params, .. },
                ..
            }) => {
                self.fn_param_specs.insert(
                    name.to_string(),
                    FnParamSpec {
                        names: params.iter().map(|param| param.name.clone()).collect(),
                        has_default: params.iter().map(|param| param.default.is_some()).collect(),
                        min_arity: params
                            .iter()
                            .filter(|param| param.default.is_none())
                            .count(),
                    },
                );
            }
            Some(HirExpr {
                kind: HirExprKind::Variable(rhs),
                ..
            }) => {
                if let Some(spec) = self.fn_param_specs.get(rhs).cloned() {
                    self.fn_param_specs.insert(name.to_string(), spec);
                }
            }
            _ => {}
        }
        let bound = match type_hint {
            Some(hint) => {
                let hint_ty = self.hm.resolve_type_aliases(hint.to_type());
                self.validate_type_annotation_kinds(
                    &hint_ty,
                    value.map(|expr| expr.span.span).unwrap_or_default(),
                );
                if is_covered_type(&hint_ty) {
                    if let Type::TraitObject { trait_name, .. } = &hint_ty {
                        self.validate_dyn_trait_coercion(
                            &value_ty,
                            trait_name,
                            value.map(|expr| expr.span.span).unwrap_or_default(),
                        );
                    }
                    // 初始值类型不可判定（Arrow / Tensor / 名义类型等）时不约束：
                    // 未覆盖构造的结论不能拿去卡注解（与其它构造族的守卫同口径）。
                    if !is_unknown_like(&value_ty) && is_covered_type(&value_ty) {
                        let span = value.map(|expr| expr.span.span).unwrap_or_default();
                        self.constrain_subtype(
                            value_ty,
                            hint_ty.clone(),
                            span,
                            Some("let 的类型注解与初始值类型不一致".to_string()),
                        );
                    }
                    let resolved = self.hm.subst.apply(&hint_ty);
                    self.flush_numerics();
                    self.generalize_in_env(&resolved)
                } else {
                    // 注解属于后续构造族（泛型/名义/Tensor 等）：不给结论，避免误报。
                    self.flush_numerics();
                    Type::Unknown
                }
            }
            None => {
                if is_unknown_like(&value_ty) {
                    self.flush_numerics();
                    Type::Unknown
                } else if value.is_some_and(is_generalizable_value) {
                    // 限定多态：被泛化元变量相关的数值约束挂到名字上，调用点实例化。
                    let resolved = self.hm.subst.apply(&value_ty);
                    let scheme = self.generalize_in_env(&resolved);
                    let quantified: HashSet<TypeVarId> = match &scheme {
                        Type::ForAll(vars, _) => vars.iter().cloned().collect(),
                        _ => HashSet::new(),
                    };
                    self.defer_scheme_numerics(name, &quantified);
                    scheme
                } else {
                    // ML 值限制：非语法值不泛化（与旧 HM 同口径）。
                    self.flush_numerics();
                    value_ty
                }
            }
        };
        if let Some(value) = value {
            self.update_tensor_resource_flags(name, value);
            // 静态资源配额：`let p = memory_pool(<literal>)` 的配额随名字跟踪。
            if let HirExprKind::Call {
                callee: HirCallee::Name(callee),
                args,
                ..
            } = &value.kind
                && callee == "memory_pool"
            {
                match args.first().and_then(static_int_literal) {
                    Some(quota) if quota > 0 => {
                        self.pool_byte_quotas
                            .insert(name.to_string(), quota as usize);
                    }
                    _ => {
                        self.pool_byte_quotas.remove(name);
                    }
                }
            } else {
                self.pool_byte_quotas.remove(name);
            }
        }
        self.bind_current(
            name.to_string(),
            Binding {
                mutable,
                ty: bound.clone(),
                callable: None,
            },
        );
        self.recorded_bindings.push((stmt_id, bound.clone()));
        bound
    }

    // ------------------------------------------------------------------
    // 构造族 3：FnDef 体推断
    // ------------------------------------------------------------------

    /// 推断一个 FnDef 体，并在结束后回填该函数的 scheme。
    ///
    /// 体推断本身走 [`Self::infer_callable_body`]（与 impl/trait 方法、闭包共用
    /// 同一条路径）；本函数只负责函数名特有的第二阶段：应用替换、重新泛化，
    /// 回填作用域绑定与调用契约。
    pub(crate) fn infer_fn_def(
        &mut self,
        stmt_id: NodeIdRef,
        name: &str,
        params: &[HirParam],
        body: &HirStmt,
    ) -> Type {
        let Some(signature) = self.fn_signatures.get(name).cloned() else {
            // 预扫描应覆盖全部 FnDef（含嵌套与 export 包裹）；缺失时保持沉默。
            return Type::Unknown;
        };
        let mut signature_types: Vec<Type> = signature.params.clone();
        signature_types.push(signature.ret.clone());
        let dim_params = dim_param_names(&signature.type_params, &signature_types);
        self.active_fn_mut_stack.push((
            params.iter().map(|param| param.name.clone()).collect(),
            HashSet::new(),
        ));
        let saved_dtype_vars = self.active_dtype_vars.clone();
        for (pname, kind) in &signature.param_kinds {
            if *kind == crate::common::types::GenericParamKind::DType {
                self.active_dtype_vars.insert(pname.clone());
            }
        }
        let _ = self.infer_callable_body(
            CallableKind::FnDef,
            params,
            &signature.params,
            signature.ret.clone(),
            body,
            &dim_params,
        );
        self.active_dtype_vars = saved_dtype_vars;
        if let Some((_names, mutated)) = self.active_fn_mut_stack.pop()
            && !mutated.is_empty()
        {
            self.fn_mutates_tensor_params
                .insert(name.to_string(), mutated);
        }
        let scheme = self.refresh_fn_scheme(name, &signature);
        self.recorded_fn_returns
            .push((name.to_string(), self.hm.subst.apply(&signature.ret)));
        self.recorded_bindings.push((stmt_id, scheme.clone()));
        scheme
    }

    // ------------------------------------------------------------------
    // 构造族 4：可调用体 / impl 方法 / trait 默认体 / 闭包
    // ------------------------------------------------------------------

    /// 推断一个可调用体的公共核心：绑形参 → 压返回目标 → 推断体 →
    /// 体值 <: 返回类型。
    ///
    /// 四类调用方（FnDef / impl 方法 / trait 默认体 / 闭包）只在「签名从哪来、
    /// 推断完回填什么」上不同，因此把体推断这一段收成一条路径。返回体的值类型，
    /// 供调用方决定回填（FnDef 的 scheme、impl 方法的返回类型）或作为闭包箭头
    /// 的输出位。
    pub(crate) fn infer_callable_body(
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
                let default_ty = self.infer_expr(default);
                if !is_unknown_like(&default_ty)
                    && is_covered_type(&default_ty)
                    && !is_unknown_like(param_ty)
                    && is_covered_type(param_ty)
                {
                    let _ = self.constrain_subtype(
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
        let body_ty = self.infer_branch(body);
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
            let _ = self.constrain_subtype(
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
    pub(crate) fn infer_impl_def(&mut self, stmt: &HirStmt) -> Type {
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
            .hm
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
                self.hm.subst.apply(&signature.work_ret)
            } else {
                self.hm.subst.apply(&body_ty)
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
    pub(crate) fn infer_trait_def(&mut self, stmt: &HirStmt) -> Type {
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
            let inferred = self.hm.subst.apply(&signature.work_ret);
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
    pub(crate) fn infer_return(&mut self, value: Option<&HirExpr>, span: Span) -> Type {
        let Some(target) = self.return_targets.last().cloned() else {
            // 程序顶层的 `return`：旧检查器拒绝（运行期它会静默终止程序、吞掉后续语句）。
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "return inside a function body".to_string(),
                got: "return at program top level".to_string(),
                span: Some(span),
            });
            return match value {
                Some(expr) => self.infer_expr(expr),
                None => Type::Nil,
            };
        };
        let Some(expr) = value else {
            if !is_unknown_like(&target) && is_covered_type(&target) {
                let _ = self.constrain_subtype(
                    Type::Nil,
                    target,
                    span,
                    Some("空 return 必须与返回类型相容".to_string()),
                );
            }
            return Type::Nil;
        };
        let value_ty = self.infer_expr(expr);
        if !is_unknown_like(&value_ty)
            && is_covered_type(&value_ty)
            && !is_unknown_like(&target)
            && is_covered_type(&target)
        {
            let _ = self.constrain_subtype(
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
    pub(crate) fn infer_assign(
        &mut self,
        target: &HirPlace,
        value: &HirExpr,
        stmt: &HirStmt,
    ) -> Type {
        let value_ty = self.infer_expr(value);
        let root = target.root_name();
        if let Some(binding) = self.lookup(root).cloned() {
            if !binding.mutable {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "mutable binding (declare it with 'let mut')".to_string(),
                    got: format!("assignment to immutable binding '{root}'"),
                    span: Some(stmt.span.span),
                });
            }
            let root_ty = self
                .hm
                .instantiate_named_binding(root, &binding.ty, stmt.span.span);
            let target_ty = self.infer_place_type(target, &root_ty);
            if !is_unknown_like(&value_ty)
                && is_covered_type(&value_ty)
                && !is_unknown_like(&target_ty)
                && is_covered_type(&target_ty)
            {
                let _ = self.constrain_subtype(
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
                let resolved = self.hm.subst.apply(&object_ty);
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
                let _ = self.infer_expr(index);
                let resolved = self.hm.subst.apply(&object_ty);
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
                let _ = self.infer_expr(index);
            }
        }
    }

    /// `while cond ... end`：条件约束为 bool，循环体在子作用域推断，整体为 nil。
    pub(crate) fn infer_while(&mut self, cond: &HirExpr, body: &HirStmt) -> Type {
        let cond_ty = self.infer_expr(cond);
        if !is_unknown_like(&cond_ty) && is_covered_type(&cond_ty) {
            let _ = self.constrain_subtype(
                cond_ty,
                Type::Bool,
                cond.span.span,
                Some("while 条件必须是 bool".to_string()),
            );
        }
        self.push_scope();
        let _ = self.infer_branch(body);
        self.pop_scope();
        Type::Nil
    }

    /// `for var in iterable ... end`：迭代变量按可迭代对象的元素类型绑定。
    pub(crate) fn infer_loop(&mut self, var: &str, iterable: &HirExpr, body: &HirStmt) -> Type {
        let iterable_ty = self.infer_expr(iterable);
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
        let _ = self.infer_branch(body);
        self.pop_scope();
        Type::Nil
    }

    /// 循环变量的类型：list 取元素、string 取 char，其余（待推断/unknown/dict）
    /// 用 fresh 元变量占位，让体里的用法自然约束它——与旧 HM 的循环口径一致。
    pub(crate) fn loop_element_type(&mut self, iterable_ty: &Type) -> Type {
        let resolved = self.hm.subst.apply(iterable_ty);
        match &resolved {
            Type::List(element) => (**element).clone(),
            Type::String => Type::Char,
            Type::Bytes => Type::Int,
            _ => self.hm.fresh_type_var(),
        }
    }

    // ------------------------------------------------------------------
    // 表达式
    // ------------------------------------------------------------------
}
