//! 调用类表达式：直接/内建/方法外的可调用值调用、名义构造（enum/struct）与同质元素检查。

use super::prelude::*;
use super::*;

impl Checker<'_> {
    /// 算术运算：约束种类与旧 HM 的口径一致（+ 允许字符串拼接），
    /// 数值提升与拒绝规则全部交给现有 Numeric 约束求解器。
    /// 内建自由函数调用：按 [`crate::typeck::methods::builtin_call_spec`] 检查元数，
    /// 并把实参类型约束到签名形参上；返回签名声明的结果类型。
    ///
    /// 具名实参不在这里对齐（内建函数的具名调用不在本构造族内）：返回 None 让调用方
    /// 走「只遍历实参」的宽松路径。
    pub(super) fn infer_builtin_call(
        &mut self,
        name: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Option<Type> {
        if matches!(name, "memory_pool" | "kv_allocator") {
            return Some(self.infer_static_resource_builtin(name, args, named_args, span));
        }
        if matches!(
            name,
            "grad"
                | "value_and_grad"
                | "jvp"
                | "trace_dag"
                | "trace_value_and_grad_dag"
                | "try_call"
        ) {
            return Some(self.infer_derivative_builtin(name, args, named_args, span));
        }
        if !named_args.is_empty() {
            return None;
        }
        let spec = {
            let hm = &mut self.inference;
            crate::typeck::methods::builtin_call_spec(name, &mut || hm.fresh_type_var())
        }?;
        if !spec.accepts_arity(args.len()) {
            let expected = if args.len() < spec.min_arity {
                spec.min_arity
            } else {
                spec.params.len()
            };
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected,
                actual: args.len(),
                span,
            });
            return Some(Type::Unknown);
        }
        for (index, arg) in args.iter().enumerate() {
            let arg_ty = self.infer_or_recover(arg);
            let Some(param) = crate::typeck::methods::param_type_at(&spec, index) else {
                continue;
            };
            if matches!(param, Type::Any) || is_unknown_like(&arg_ty) {
                continue;
            }
            // 只对「已覆盖 + 不含未知种类」的形参施加约束，避免把签名表里尚未
            // 建模的类型（Atom / Compose / Partial 等运行时形状）当成可检查契约。
            if !is_covered_type(param) {
                continue;
            }
            let param = self.inference.instantiate_if_forall(param);
            if !is_covered_type(&param) {
                continue;
            }
            // `float(x)` / `int(x)` 允许任意 `dtype`-kinded 刚性标量参数（来自 `dtype D` 或 `unpack`），
            // 因为每个具体 `DType` 硬件标量在运行期都可无损转为 float/int。
            if matches!(name, "float" | "int") {
                let resolved_arg = self.inference.subst.apply(&arg_ty);
                if let Type::TypeVar(TypeVarId::Rigid(r)) = &resolved_arg
                    && self.active_dtype_vars.contains(r)
                {
                    continue;
                }
            }
            let _ = self.constrain_subtype_hm(arg_ty, param.clone(), arg.span.span, None);
        }
        let instantiated_ret = self.inference.instantiate_if_forall(&spec.return_type);
        let ret = self.inference.subst.apply(&instantiated_ret);
        Some(ret)
    }
    /// 名义 Result/Option 枚举解包：返回 Ok/Some 载荷类型（按接收者泛型代换）。
    ///
    /// 只处理声明里同时存在 Ok+Err 或 Some+None 的枚举；其它枚举返回 None。
    pub(super) fn try_nominal_enum_payload(&mut self, ty: &Type, span: Span) -> Option<Type> {
        let Type::Concrete { name, generics, .. } = ty else {
            return None;
        };
        let layout = self.enum_layouts.get(name)?.clone();
        let mapping = self.ordered_generic_mapping(&layout.param_kinds, generics);
        let variant_payload = |variant: &str| -> Option<Option<Type>> {
            layout
                .variants
                .iter()
                .find(|(candidate, _)| candidate == variant)
                .map(|(_, payloads)| payloads.first().cloned())
        };
        if let (Some(Some(ok_payload)), Some(Some(err_payload))) =
            (variant_payload("Ok"), variant_payload("Err"))
        {
            let ok_ty = substitute_type_params(&ok_payload, &mapping);
            let err_ty = substitute_type_params(&err_payload, &mapping);
            if let Some(target) = self.return_targets.last().cloned() {
                let resolved_target = self.inference.subst.apply(&target);
                if let Type::Concrete {
                    name: target_name,
                    generics: target_generics,
                    ..
                } = &resolved_target
                    && let Some(target_layout) = self.enum_layouts.get(target_name).cloned()
                    && let Some((_, target_err_payloads)) = target_layout
                        .variants
                        .iter()
                        .find(|(candidate, _)| candidate == "Err")
                    && let Some(target_err_payload) = target_err_payloads.first()
                {
                    let target_mapping =
                        self.ordered_generic_mapping(&target_layout.param_kinds, target_generics);
                    let target_err = substitute_type_params(target_err_payload, &target_mapping);
                    if !is_unknown_like(&err_ty)
                        && is_covered_type(&err_ty)
                        && !is_unknown_like(&target_err)
                        && is_covered_type(&target_err)
                    {
                        let _ = self.constrain_subtype_hm(
                            err_ty,
                            target_err,
                            span,
                            Some("`?` 的错误载荷必须与函数返回的 Err 载荷相容".to_string()),
                        );
                    }
                }
            }
            return Some(ok_ty);
        }
        let has_none = layout
            .variants
            .iter()
            .any(|(candidate, _)| candidate == "None");
        if has_none && let Some(Some(some_payload)) = variant_payload("Some") {
            return Some(substitute_type_params(&some_payload, &mapping));
        }
        None
    }

    /// 按形参规范对齐实参：返回按形参顺序的槽位（`None` 表示取默认值）。
    pub(super) fn align_call_slots<'a>(
        &mut self,
        name: &str,
        spec: &FnParamSpec,
        args: &'a [HirExpr],
        named_args: &'a [(String, HirExpr)],
        span: Span,
    ) -> Option<Vec<Option<&'a HirExpr>>> {
        if args.len() > spec.names.len() {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: spec.names.len(),
                actual: args.len(),
                span,
            });
            return None;
        }
        let mut slots: Vec<Option<&'a HirExpr>> = vec![None; spec.names.len()];
        for (index, arg) in args.iter().enumerate() {
            slots[index] = Some(arg);
        }
        for (key, arg) in named_args {
            let Some(index) = spec.names.iter().position(|candidate| candidate == key) else {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("known keyword argument for {name}"),
                    got: format!("unknown keyword argument '{key}'"),
                    span: Some(arg.span.span),
                });
                return None;
            };
            if slots[index].is_some() {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("one value per parameter for {name}"),
                    got: format!("duplicate value for parameter '{key}'"),
                    span: Some(arg.span.span),
                });
                return None;
            }
            slots[index] = Some(arg);
        }
        let provided = slots.iter().filter(|slot| slot.is_some()).count();
        if provided < spec.min_arity {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: spec.min_arity,
                actual: provided,
                span,
            });
            return None;
        }
        Some(slots)
    }

    /// 按形参规范调用一个箭头值/函数 scheme；规范外的形态返回 None 让调用方回落。
    pub(super) fn infer_call_with_spec(
        &mut self,
        name: &str,
        spec: &FnParamSpec,
        callee_ty: &Type,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Option<Type> {
        let slots = self.align_call_slots(name, spec, args, named_args, span)?;
        // instantiate_named_binding 同时把限定多态挂着的数值约束实例化进队列。
        let instantiated = self
            .inference
            .instantiate_named_binding(name, callee_ty, span);
        let (param_types, ret) = arrow_signature(&instantiated, spec.names.len())?;
        for (index, slot) in slots.iter().enumerate() {
            let Some(expr) = slot else {
                continue;
            };
            let arg_ty = self.infer_or_recover(expr);
            let Some(param_ty) = param_types.get(index).cloned() else {
                continue;
            };
            if is_unknown_like(&arg_ty)
                || !is_covered_type(&arg_ty)
                || is_unknown_like(&param_ty)
                || !is_covered_type(&param_ty)
            {
                continue;
            }
            let _ = self.constrain_subtype_hm(
                arg_ty,
                param_ty,
                expr.span.span,
                Some(format!("调用实参 #{index} 与形参类型不一致")),
            );
        }
        let applied = self.inference.subst.apply(&ret);
        Some(if is_unknown_like(&applied) {
            Type::Unknown
        } else {
            applied
        })
    }

    /// 直接调用：处理 HirCallee::Name 在预扫描签名表里的函数调用，以及程序内
    /// struct 的构造（构造结果需要标成名义类型，字段访问才有来源）。
    ///
    /// 实参**总是**遍历登记结论（旧检查器同样会推断每个实参），只有形参可判定
    /// 的位置才施加子类型约束。callee 无法归约到本程序签名时（内建、import、
    /// 枚举构造器、宏、闭包值等）返回 Unknown 但不报错：本推断器的词法环境是
    /// 旧检查器环境的子集，报「未绑定 callee」会误报。
    pub(super) fn infer_direct_call(
        &mut self,
        callee: &HirCallee,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        if let HirCallee::Builtin(HirBuiltinOp::Neg) = callee {
            // 一元 `-`：数值/标量/张量保持自身类型；无符号整型与 bool 拒绝。
            if let Some((arg, [])) = args.split_first().filter(|(_, rest)| rest.is_empty()) {
                let raw_arg_ty = self.infer_or_recover(arg);
                let arg_ty = self.inference.subst.apply(&raw_arg_ty);
                return match &arg_ty {
                    Type::Error => Type::Error,
                    Type::Int | Type::Float | Type::Any | Type::TypeVar(_) => arg_ty,
                    Type::Scalar(dtype) => {
                        if dtype.is_unsigned_int() || dtype.is_bool() {
                            self.push_hm_error(HmTypeError::UnificationFailure {
                                expected: "signed numeric type for unary '-'".to_string(),
                                got: arg_ty.name(),
                                span: Some(arg.span.span),
                            });
                            Type::Unknown
                        } else {
                            arg_ty
                        }
                    }
                    Type::Tensor { dtype, .. } => {
                        if dtype
                            .as_dtype()
                            .is_some_and(|dtype| dtype.is_unsigned_int() || dtype.is_bool())
                        {
                            self.push_hm_error(HmTypeError::UnificationFailure {
                                expected: "signed numeric Tensor DType for unary '-'".to_string(),
                                got: arg_ty.name(),
                                span: Some(arg.span.span),
                            });
                            Type::Unknown
                        } else {
                            arg_ty
                        }
                    }
                    Type::DynTensor => {
                        self.push_hm_error(HmTypeError::UnificationFailure {
                            expected: "statically unpacked Tensor<D, S, Dev> for unary '-' (use `unpack ... as x: Tensor<D, S, Dev> in ... end` first)".to_string(),
                            got: "DynTensor".to_string(),
                            span: Some(arg.span.span),
                        });
                        Type::Unknown
                    }
                    _ => {
                        // P4-1A：名义类型的一元取负由 `impl Neg for T` 重载提供，
                        // 与二元运算走同一条 trait impl 查表口径。
                        if let Some(result) =
                            self.infer_unary_operator_overload(&arg_ty, "Neg", "neg")
                        {
                            return result;
                        }
                        if is_covered_type(&arg_ty) {
                            self.push_hm_error(HmTypeError::UnificationFailure {
                                expected: "numeric type or Tensor for unary '-'".to_string(),
                                got: arg_ty.name(),
                                span: Some(arg.span.span),
                            });
                        }
                        Type::Unknown
                    }
                };
            }
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        }
        if let HirCallee::Builtin(HirBuiltinOp::Not) = callee {
            // 一元 `!`：操作数约束为 bool、结果 bool（与旧 HM 的 ApplyUnaryNot 同向）。
            if let Some((arg, [])) = args.split_first().filter(|(_, rest)| rest.is_empty()) {
                let arg_ty = self.infer_or_recover(arg);
                if !is_unknown_like(&arg_ty) && is_covered_type(&arg_ty) {
                    let _ = self.constrain_subtype_hm(
                        arg_ty,
                        Type::Bool,
                        arg.span.span,
                        Some("`!` 的操作数必须是 bool".to_string()),
                    );
                }
                return Type::Bool;
            }
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        }
        if let HirCallee::GenericName { name, type_args } = callee {
            // 显式泛型实参的名义调用（`Linear<bf16, cuda:0, 4, 3>(...)` / `Maybe<int>::Just(x)`）。
            if self.struct_layouts.contains_key(name) {
                return self
                    .infer_struct_construction_generic(name, type_args, args, named_args, span);
            }
            if let Some((type_name, member)) = name.rsplit_once("::")
                && let Some(result) = self.infer_nominal_associated_call(
                    type_name, member, type_args, args, named_args, span,
                )
            {
                return result;
            }
            // Foundation #4: 显式泛型实参的函数调用（`f<bf16, cuda:0>(x)`）。
            return self.infer_generic_fn_call(name, type_args, args, named_args, span);
        }
        // 局部可调用值（闭包绑定 / 函数值变量）：按绑定里的箭头或量化 scheme 调用。
        if let HirCallee::Var(name) = callee {
            if let Some(binding) = self.lookup(name) {
                if let Some(ret) = self.call_arrow_value(&binding.ty, args, named_args, span) {
                    return ret;
                }
                if let Some(spec) = self.fn_param_specs.get(name).cloned()
                    && let Some(ret) =
                        self.infer_call_with_spec(name, &spec, &binding.ty, args, named_args, span)
                {
                    return ret;
                }
            }
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        }
        // 旧式 `(类型, 方法)` 调用目标没有接收者表达式，无法解析成员：按畸形 HIR 拒绝。
        if let HirCallee::Method(owner, member) = callee {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "call callee with a receiver expression".to_string(),
                got: format!(
                    "legacy '{}::{}' callee target carries no receiver expression; use a method call",
                    owner, member
                ),
                span: Some(span),
            });
            return Type::Unknown;
        }
        let HirCallee::Name(name) = callee else {
            // 被求值的 callee（`f()()`、`(fn(x) x end)(1)` 等）：推断 callee，
            // 箭头形态按值调用；非箭头形态不可判定调用契约，保持 Unknown。
            if let HirCallee::Evaluated(expr) = callee {
                let callee_ty = self.infer_or_recover(expr);
                if let Some(ret) = self.call_arrow_value(&callee_ty, args, named_args, span) {
                    return ret;
                }
            }
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        };
        // `merge_with(strategy=...)` 的非法策略名在编译期拒绝（旧 HM 同口径）。
        if name == "merge_with"
            && let Some(HirExpr {
                kind: HirExprKind::Literal(Literal::String(strategy, _)),
                ..
            }) = args.get(1)
            && crate::common::builtins::MergeStrategy::from_name(strategy).is_none()
        {
            self.push_hm_error(HmTypeError::InvalidLiteral {
                what: "merge_with strategy".to_string(),
                value: strategy.clone(),
                span: Some(span),
            });
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        }
        if name == "einsum" {
            return self.infer_einsum_call(args, named_args, span);
        }
        // Tensor 关联函数（`Tensor::ones` / `Tensor::cat` / 自由函数 `tensor`）：
        // 规则在 tensor_rules，本处只收集实参与可静态读出的字面量后消费规则结论。
        if name == "DynTensor::pack" || name == "dyn_tensor::pack" {
            return self.infer_dyn_tensor_pack(args, named_args, span);
        }
        if let Some(assoc) = name
            .strip_prefix("Tensor::")
            .or_else(|| name.strip_prefix("tensor::"))
        {
            if let Some(result) = self.infer_tensor_assoc_call(assoc, args, named_args, span) {
                return result;
            }
            // 前缀已确定是 Tensor 命名空间：未登记的关联函数名是未定义函数，
            // 与旧 HM 同口径报 UnboundVariable，而不是静默 Unknown。
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::UnboundVariable {
                name: name.clone(),
                span,
            });
            return Type::Unknown;
        }
        if name == "tensor"
            && let Some(result) = self.infer_tensor_assoc_call(name, args, named_args, span)
        {
            return result;
        }
        // 名义类型的关联调用（`Struct::new` / `Config::fields` / `Res::Ok(1)`）。
        if let Some((type_name, member)) = name.rsplit_once("::")
            && let Some(result) =
                self.infer_nominal_associated_call(type_name, member, &[], args, named_args, span)
        {
            return result;
        }
        let Some(binding) = self.lookup(name) else {
            // 名字不是词法绑定：若它是本程序声明的 struct，则这是名义构造。
            if self.struct_layouts.contains_key(name) {
                return self.infer_struct_construction(name, args, named_args, span);
            }
            // 内建函数名：签名来自 `typeck::methods` 的 facade（数据源 dispatch）。
            if let Some(ret) = self.infer_builtin_call(name, args, named_args, span) {
                return ret;
            }
            self.infer_call_arguments(args, named_args);
            // 既不是绑定、不是内建、也不是本程序名义类型/枚举变体：未定义函数。
            if crate::common::builtins::lookup_builtin(name).is_none() {
                self.push_hm_error(HmTypeError::UnboundVariable {
                    name: name.clone(),
                    span,
                });
            }
            return Type::Unknown;
        };
        let Some(callable) = binding.callable else {
            // 模块对象当函数调用（`math(1)`）：给指路诊断，而不是静默下落。
            if let Type::BuiltinModule(module) = &binding.ty {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "callable value".to_string(),
                    got: format!("'{module}' is a module, not a function"),
                    span: Some(span),
                });
                self.infer_call_arguments(args, named_args);
                return Type::Unknown;
            }
            if matches!(&binding.ty, Type::RandomModule) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "callable value".to_string(),
                    got: "'random' is a module, not a function".to_string(),
                    span: Some(span),
                });
                self.infer_call_arguments(args, named_args);
                return Type::Unknown;
            }
            // 非 FnDef 名字：可能是闭包/函数名绑定/导入的可调用量（箭头类型）。
            // 有形参规范时（包括默认参数 / 具名实参）先按规范对齐槽位。
            if let Some(spec) = self.fn_param_specs.get(name).cloned()
                && let Some(ret) =
                    self.infer_call_with_spec(name, &spec, &binding.ty, args, named_args, span)
            {
                return ret;
            }
            // 按值调用尝试一次；不是箭头形态时保持沉默（内建自由函数、模块对象等）。
            if let Some(ret) = self.call_arrow_value(&binding.ty, args, named_args, span) {
                return ret;
            }
            // 内建自由函数（`print` / `len` / `str` / `assert_eq` 等）：按 facade 签名
            // 检查元数与实参类型，返回签名声明的结果类型。
            if let Some(ret) = self.infer_builtin_call(name, args, named_args, span) {
                return ret;
            }
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        };
        if !named_args.is_empty() {
            // 具名实参：按形参规范对齐到形参槽位（默认参数槽位可缺失）。
            if let Some(spec) = self.fn_param_specs.get(name).cloned()
                && let Some(ret) =
                    self.infer_call_with_spec(name, &spec, &binding.ty, args, named_args, span)
            {
                return ret;
            }
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        }
        if args.len() < callable.required || args.len() > callable.arity {
            let expected = if args.len() < callable.required {
                callable.required
            } else {
                callable.arity
            };
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected,
                actual: args.len(),
                span,
            });
            return Type::Unknown;
        }
        // 跨过程资源检查：把已跟踪/视图张量传入会被原地修改的形参是静态错误。
        if let Some(mutated) = self.fn_mutates_tensor_params.get(name).cloned() {
            for index in mutated {
                let Some(arg) = args.get(index) else {
                    continue;
                };
                if self.expr_produces_grad_tensor(arg) {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!(
                            "non-differentiable tensor for parameter #{} of '{name}' (mutated in-place)",
                            index + 1
                        ),
                        got: "gradient-tracked tensor (requires_grad=true)".to_string(),
                        span: Some(arg.span.span),
                    });
                    return Type::Unknown;
                }
                if self.expr_produces_tensor_view(arg) || self.expr_is_aliased_source(arg) {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!(
                            "unique owning tensor for parameter #{} of '{name}' (mutated in-place; call .contiguous() first)",
                            index + 1
                        ),
                        got: "aliased or strided tensor view".to_string(),
                        span: Some(arg.span.span),
                    });
                    return Type::Unknown;
                }
            }
        }
        let instantiated = self
            .inference
            .instantiate_named_binding(name, &binding.ty, span);
        let Some((param_types, ret_ty)) = arrow_signature(&instantiated, callable.arity) else {
            self.infer_call_arguments(args, named_args);
            return Type::Unknown;
        };
        for (index, arg) in args.iter().enumerate() {
            // An argument whose parameter type is statically annotated is checked
            // against that parameter, which pushes expected arrow types into
            // closures. Unannotated parameters still visit the argument (their
            // type is inferred and constrained through the shared parameter meta).
            let Some(param_ty) = param_types.get(index).cloned() else {
                let _ = self.infer_or_recover(arg);
                continue;
            };
            // Explicit dynamic `any` (the non-metavariable open operand) does not
            // push an expected type: infer the argument so its own conclusions
            // (casts, method dispatch) stay concrete instead of being overwritten
            // by the expected dynamic type.
            let is_dynamic_any =
                is_open_operand(&param_ty) && !is_meta(&param_ty) && !is_unknown_like(&param_ty);
            let checked =
                callable.checked_params.get(index).copied().unwrap_or(false) && !is_dynamic_any;
            if checked && !is_unknown_like(&param_ty) && is_covered_type(&param_ty) {
                let _ = self.check_or_recover(arg, &param_ty);
                continue;
            }
            let arg_ty = self.infer_or_recover(arg);
            if !checked || is_unknown_like(&arg_ty) || !is_covered_type(&arg_ty) {
                continue;
            }
            self.constrain_subtype_hm(
                arg_ty,
                param_ty,
                arg.span.span,
                Some(format!("调用实参 #{index} 与形参类型不一致")),
            );
        }
        if !callable.checked_return {
            return Type::Unknown;
        }
        let resolved = self.inference.subst.apply(&ret_ty);
        if is_covered_type(&resolved) {
            resolved
        } else {
            Type::Unknown
        }
    }

    /// P6-5: compile-time `einsum("spec", tensor...)` inference.
    fn infer_einsum_call(
        &mut self,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        if !named_args.is_empty() {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::InvalidEinsumSpec {
                spec: String::new(),
                reason: "einsum does not accept named arguments".to_string(),
                span: Some(span),
            });
            return Type::Unknown;
        }
        let Some(first) = args.first() else {
            self.push_hm_error(HmTypeError::InvalidEinsumSpec {
                spec: String::new(),
                reason: "einsum(spec, tensor...) requires a specification string".to_string(),
                span: Some(span),
            });
            return Type::Unknown;
        };
        let spec = match &first.kind {
            HirExprKind::Literal(Literal::String(spec, _)) => spec.clone(),
            _ => {
                for arg in args {
                    let _ = self.infer_or_recover(arg);
                }
                self.push_hm_error(HmTypeError::InvalidEinsumSpec {
                    spec: String::new(),
                    reason: "first einsum argument must be a string literal".to_string(),
                    span: Some(first.span.span),
                });
                return Type::Unknown;
            }
        };
        // Record a conclusion for the specification literal node as well: the
        // coverage gate requires every expression in the HIR to be visited.
        let _ = self.infer_or_recover(first);
        let operand_types: Vec<Type> = args[1..]
            .iter()
            .map(|arg| self.infer_or_recover(arg))
            .collect();
        match crate::typeck::tensor_rules::infer_einsum(&spec, &operand_types, span) {
            Ok(result) => result,
            Err(error) => {
                self.push_hm_error(error);
                Type::Unknown
            }
        }
    }

    /// 遍历调用实参并登记结论（不做签名约束）。
    pub(super) fn infer_call_arguments(
        &mut self,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
    ) {
        for arg in args {
            let _ = self.infer_or_recover(arg);
        }
        for (_name, arg) in named_args {
            let _ = self.infer_or_recover(arg);
        }
    }

    // ------------------------------------------------------------------
    // 构造族 2：容器 / 下标 / 字段 / 名义构造
    // ------------------------------------------------------------------

    /// 调用一个「值」（闭包 / 函数名绑定 / 导入的可调用量）。
    ///
    /// 只有箭头形态（含 ForAll 量化）可调用：实例化后按实参个数取形参与返回，
    /// 对可判定的实参施加子类型约束。非箭头形态返回 None（调用方按未知收口）。
    pub(super) fn call_arrow_value(
        &mut self,
        callee_ty: &Type,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        _span: Span,
    ) -> Option<Type> {
        let resolved = self.inference.subst.apply(callee_ty);
        let instantiated = match &resolved {
            Type::ForAll(..) => self.inference.instantiate_type(&resolved),
            _ => resolved,
        };
        // 运行期不支持部分应用（D161）：实参数必须与箭头链层数一致。
        let (arrows, open_tail) = arrow_chain_info(&instantiated);
        if named_args.is_empty()
            && arrows > 0
            && ((!open_tail && args.len() != arrows) || (open_tail && args.is_empty()))
        {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: arrows,
                actual: args.len(),
                span: _span,
            });
            for arg in args {
                let _ = self.infer_or_recover(arg);
            }
            for (_name, arg) in named_args {
                let _ = self.infer_or_recover(arg);
            }
            return Some(Type::Unknown);
        }
        let (params, ret) = arrow_signature(&instantiated, args.len())?;
        for (index, arg) in args.iter().enumerate() {
            let arg_ty = self.infer_or_recover(arg);
            let Some(param_ty) = params.get(index) else {
                continue;
            };
            if is_unknown_like(&arg_ty)
                || !is_covered_type(&arg_ty)
                || is_unknown_like(param_ty)
                || !is_covered_type(param_ty)
            {
                continue;
            }
            let _ = self.constrain_subtype_hm(
                arg_ty,
                param_ty.clone(),
                arg.span.span,
                Some(format!("调用实参 #{index} 与形参类型不一致")),
            );
        }
        for (_name, arg) in named_args {
            let _ = self.infer_or_recover(arg);
        }
        let applied = self.inference.subst.apply(&ret);
        if is_unknown_like(&applied) {
            Some(Type::Unknown)
        } else {
            Some(applied)
        }
    }

    /// 名义类型上的关联调用：`Struct::new` / `Struct::from_dict` / 反射查询 /
    /// 枚举变体构造 / `Enum::variants`。返回 None 表示前缀不是本程序名义类型。
    pub(super) fn infer_nominal_associated_call(
        &mut self,
        type_name: &str,
        member: &str,
        type_args: &[TypeHint],
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Option<Type> {
        if self.struct_layouts.contains_key(type_name) {
            let result = match member {
                "new" => self.infer_struct_construction_generic(
                    type_name, type_args, args, named_args, span,
                ),
                "from_dict" => {
                    self.infer_call_arguments(args, named_args);
                    let layout = self.struct_layouts.get(type_name)?;
                    let mut generics =
                        Vec::with_capacity(layout.type_params.len() + layout.const_params.len());
                    for _ in 0..(layout.type_params.len() + layout.const_params.len()) {
                        generics.push(self.inference.fresh_type_var());
                    }
                    Type::Concrete {
                        name: type_name.to_string(),
                        generics,
                        traits: Vec::new(),
                    }
                }
                "schema" | "to_dict" => {
                    self.infer_call_arguments(args, named_args);
                    Type::Dict(Box::new(Type::String), Box::new(Type::Any))
                }
                "tags" => {
                    self.infer_call_arguments(args, named_args);
                    Type::Dict(
                        Box::new(Type::String),
                        Box::new(Type::Dict(Box::new(Type::String), Box::new(Type::String))),
                    )
                }
                "fields" => {
                    self.infer_call_arguments(args, named_args);
                    Type::List(Box::new(Type::String))
                }
                _ => {
                    // 用户声明的关联方法（`impl T task new_square(...)`，无 self）。
                    if let Some(signature) = self
                        .inherent_methods
                        .iter()
                        .find(|signature| {
                            !signature.has_self
                                && signature.name == member
                                && signature.target_key.eq_ignore_ascii_case(type_name)
                        })
                        .cloned()
                    {
                        let mut arg_types = Vec::with_capacity(args.len());
                        let mut arg_spans = Vec::with_capacity(args.len());
                        for arg in args {
                            arg_types.push(self.infer_or_recover(arg));
                            arg_spans.push(arg.span.span);
                        }
                        let named_arg_types: Vec<(String, Type, Span)> = named_args
                            .iter()
                            .map(|(name, arg)| {
                                (name.clone(), self.infer_or_recover(arg), arg.span.span)
                            })
                            .collect();
                        return Some(self.apply_method_signature(
                            &signature,
                            &Type::Concrete {
                                name: type_name.to_string(),
                                generics: Vec::new(),
                                traits: Vec::new(),
                            },
                            &arg_types,
                            &arg_spans,
                            &named_arg_types,
                        ));
                    }
                    self.infer_call_arguments(args, named_args);
                    self.push_hm_error(HmTypeError::UnboundVariable {
                        name: format!("{type_name}::{member}"),
                        span,
                    });
                    Type::Unknown
                }
            };
            return Some(result);
        }
        if self.enum_layouts.contains_key(type_name) {
            if member == "variants" {
                self.infer_call_arguments(args, named_args);
                return Some(Type::List(Box::new(Type::String)));
            }
            return Some(self.infer_enum_variant_construction(
                type_name, member, type_args, args, named_args, span,
            ));
        }
        None
    }

    /// 名义枚举变体构造：按变体载荷类型约束实参，返回带（新铸）类型实参的枚举类型。
    ///
    /// 泛型实参口径与 struct 构造一致（同一套 `ordered_generic_mapping`）：
    /// 显式实参按声明顺序 `param_kinds` 代换；未给实参时全部参数都新铸元变量，
    /// const 参数由载荷张量形状的维度合一解出。
    pub(super) fn infer_enum_variant_construction(
        &mut self,
        enum_name: &str,
        variant: &str,
        type_args: &[TypeHint],
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let Some(layout) = self.enum_layouts.get(enum_name).cloned() else {
            self.infer_call_arguments(args, named_args);
            return Type::Concrete {
                name: enum_name.to_string(),
                generics: Vec::new(),
                traits: Vec::new(),
            };
        };
        let Some((_, payload_types)) = layout.variants.iter().find(|(name, _)| name == variant)
        else {
            self.infer_call_arguments(args, named_args);
            self.push_hm_error(HmTypeError::UnboundVariable {
                name: format!("{enum_name}::{variant}"),
                span,
            });
            return Type::Unknown;
        };
        let explicit: Vec<Type> = type_args
            .iter()
            .map(|hint| self.inference.resolve_type_aliases(hint.to_type()))
            .collect();
        if !explicit.is_empty() {
            self.validate_generic_arg_kinds(enum_name, &layout.param_kinds, &explicit, span);
        }
        let param_count = layout.param_kinds.len();
        let generics: Vec<Type> = if explicit.is_empty() {
            (0..param_count)
                .map(|_| self.inference.fresh_type_var())
                .collect()
        } else {
            explicit.clone()
        };
        let mapping: HashMap<String, Type> = if explicit.is_empty() {
            let mut mapping = HashMap::new();
            for (index, (param, _)) in layout.param_kinds.iter().enumerate() {
                if let Some(fresh) = generics.get(index) {
                    mapping.insert(param.clone(), fresh.clone());
                }
            }
            mapping
        } else {
            self.ordered_generic_mapping(&layout.param_kinds, &explicit)
        };
        self.check_where_guards(&format!("enum:{enum_name}"), &mapping, span);
        // 实参先全部推断（覆盖率门禁要求每个表达式节点都有结论），再按载荷逐个约束。
        let mut argument_types: Vec<(Type, Span)> = Vec::with_capacity(args.len());
        for arg in args {
            argument_types.push((self.infer_or_recover(arg), arg.span.span));
        }
        // 变体载荷个数是声明的固定元数：多给或少给都是静态错误，不能退化成
        // 覆盖率门禁的「内部错误」。
        if args.len() != payload_types.len() {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: payload_types.len(),
                actual: args.len(),
                span,
            });
        }
        for (index, payload) in payload_types.iter().enumerate() {
            let Some((arg_ty, arg_span)) = argument_types.get(index).cloned() else {
                continue;
            };
            let expected = substitute_type_params(payload, &mapping);
            if is_unknown_like(&arg_ty) || !is_covered_type(&arg_ty) {
                continue;
            }
            if is_unknown_like(&expected) || !is_covered_type(&expected) {
                continue;
            }
            let _ = self.constrain_subtype_hm(
                arg_ty,
                expected,
                arg_span,
                Some(format!(
                    "枚举变体 '{enum_name}::{variant}' 的载荷类型必须相容"
                )),
            );
        }
        for (_name, arg) in named_args {
            let _ = self.infer_or_recover(arg);
        }
        Type::Concrete {
            name: enum_name.to_string(),
            generics,
            traits: Vec::new(),
        }
    }

    /// 程序内 struct 构造：`Point(x = 1, y = 2)`。
    ///
    /// 本构造族只需要构造结果的名义类型（字段访问的来源），因此实参只做遍历与
    /// 结论登记；字段名/个数的校验属于名义调用推断的后续构造族。
    pub(super) fn infer_struct_construction(
        &mut self,
        name: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        self.infer_struct_construction_generic(name, &[], args, named_args, span)
    }

    /// 名义 struct 构造：显式泛型/const 实参代换字段类型并核对字段值。
    pub(super) fn infer_struct_construction_generic(
        &mut self,
        name: &str,
        type_args: &[TypeHint],
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let Some(layout) = self.struct_layouts.get(name).cloned() else {
            self.infer_call_arguments(args, named_args);
            return Type::Concrete {
                name: name.to_string(),
                generics: Vec::new(),
                traits: Vec::new(),
            };
        };
        let explicit: Vec<Type> = type_args
            .iter()
            .map(|hint| self.inference.resolve_type_aliases(hint.to_type()))
            .collect();
        if !explicit.is_empty() {
            self.validate_generic_arg_kinds(name, &layout.param_kinds, &explicit, span);
        }
        let param_count = layout.param_kinds.len();
        let generics = if explicit.is_empty() {
            (0..param_count)
                .map(|_| self.inference.fresh_type_var())
                .collect()
        } else {
            explicit.clone()
        };
        let mapping = if explicit.is_empty() {
            let mut mapping = HashMap::new();
            for (index, (param, _)) in layout.param_kinds.iter().enumerate() {
                if let Some(fresh) = generics.get(index) {
                    mapping.insert(param.clone(), fresh.clone());
                }
            }
            mapping
        } else {
            self.ordered_generic_mapping(&layout.param_kinds, &explicit)
        };
        self.check_where_guards(&format!("struct:{name}"), &mapping, span);
        let construction_ty = Type::Concrete {
            name: name.to_string(),
            generics: generics.clone(),
            traits: Vec::new(),
        };
        // 位置实参按声明顺序映射字段。
        for (index, arg) in args.iter().enumerate() {
            let arg_ty = self.infer_or_recover(arg);
            let Some(field_name) = layout.field_order.get(index) else {
                continue;
            };
            let Some(field_ty) = layout.fields.get(field_name) else {
                continue;
            };
            let expected = substitute_type_params(field_ty, &mapping);
            self.constrain_structured_field(
                &construction_ty,
                field_name,
                &expected,
                arg_ty,
                arg.span.span,
            );
        }
        for (field_name, arg) in named_args {
            let arg_ty = self.infer_or_recover(arg);
            let Some(field_ty) = layout.fields.get(field_name) else {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("known field name for struct '{name}'"),
                    got: format!("unknown field '{field_name}'"),
                    span: Some(arg.span.span),
                });
                continue;
            };
            let expected = substitute_type_params(field_ty, &mapping);
            self.constrain_structured_field(
                &construction_ty,
                field_name,
                &expected,
                arg_ty,
                arg.span.span,
            );
        }
        // 构造完整性：既没有位置实参、也没有命名实参，又没有默认值的字段必须报错。
        // 只有本地声明能判定默认值（导入布局只有字段表），未知时不检查。
        if layout.defaults_known {
            let positional_fields = args.len().min(layout.field_order.len());
            for field_name in layout.field_order.iter().skip(positional_fields) {
                if layout.defaulted_fields.contains(field_name) {
                    continue;
                }
                if named_args
                    .iter()
                    .any(|(named, _)| named.eq_ignore_ascii_case(field_name))
                {
                    continue;
                }
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("all required fields of struct '{name}'"),
                    got: format!("missing required field '{field_name}'"),
                    span: Some(span),
                });
            }
        }
        construction_ty
    }

    pub(super) fn constrain_structured_field(
        &mut self,
        construction: &Type,
        field: &str,
        expected: &Type,
        arg_ty: Type,
        span: Span,
    ) {
        let _ = construction;
        if is_unknown_like(&arg_ty) || !is_covered_type(&arg_ty) {
            return;
        }
        if is_unknown_like(expected) || !is_covered_type(expected) {
            return;
        }
        let _ = self.constrain_subtype_hm(
            arg_ty,
            expected.clone(),
            span,
            Some(format!("struct 字段 '{field}' 的初始值必须与声明类型相容")),
        );
    }

    // ------------------------------------------------------------------
    // 泛化与求解
    // ------------------------------------------------------------------
}

impl Checker<'_> {
    /// Check one call expression against an expected type.
    ///
    /// Argument discipline lives in `infer_direct_call`: every argument is
    /// visited, and arguments whose parameter type is statically known are
    /// checked against that parameter. The expected type then constrains the
    /// resolved result, which is what makes a call usable in a checking
    /// position (`let n: int = add(a = 3, b = 5)`).
    pub(super) fn check_call(
        &mut self,
        callee: &HirCallee,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        let result = self.infer_direct_call(callee, args, named_args, span);
        let Some(expected) = expected else {
            return Ok(result);
        };
        self.constrain_subtype_or_recover(result, expected.clone(), span, None)?;
        Ok(self.apply(expected))
    }
}

impl Checker<'_> {
    /// Effect row of a callee value that a derivative/trace builtin wraps.
    ///
    /// A named function reads its fixed-point row, a closure is walked with the
    /// same tree rule the rest of the effect analysis uses, and any other
    /// expression contributes the row carried by its arrow type.
    pub(super) fn callee_effect_row(&mut self, expr: &HirExpr) -> EffectRow {
        match &expr.kind {
            HirExprKind::Variable(name) => {
                if let Some(row) = self.effect_rows.get(name) {
                    return row.clone();
                }
                if let Some(row) = self.imported_effect_rows.get(name) {
                    return row.clone();
                }
                if let Some(binding) = self.lookup(name)
                    && let Type::Arrow(_, _, row) = self.inference.subst.apply(&binding.ty)
                {
                    return row;
                }
                EffectRow::Empty
            }
            HirExprKind::Closure { params, body, .. } => {
                let implicit = closure_receiver_types(self.effect_locals(), params);
                effect_row_only(body, &mut HashSet::new(), &self.row_tables(), &implicit)
            }
            _ => {
                let ty = self.infer_or_recover(expr);
                match self.inference.subst.apply(&ty) {
                    Type::Arrow(_, _, row) => row,
                    _ => EffectRow::Empty,
                }
            }
        }
    }

    /// A tensor whose dtype, rank, and device are not statically known.
    ///
    /// Fresh metavariables keep the conclusion a real tensor (so later tensor
    /// rules still apply) instead of fabricating the dynamic `Tensor<any, _,
    /// any>` shape, which would disable dtype/device checking for every later
    /// use of the result.
    pub(super) fn fresh_unresolved_tensor(&mut self) -> Type {
        let dtype = self.fresh_meta();
        let id = self.inference.fresh_type_var_id();
        Type::Tensor {
            dtype: Box::new(dtype),
            shape: ShapeType::Unranked(Some(id.clone())),
            device: DeviceType::Var(id),
        }
    }

    /// Whether a checked type is Result-like: the builtin `result`, a nominal
    /// enum carrying `Ok`/`Err` or `Some`/`None`, or a union of such members.
    pub(super) fn is_result_like_enum(&self, ty: &Type) -> bool {
        match ty {
            Type::Result_(_, _) => true,
            Type::Concrete { name, .. } => self.enum_layouts.get(name).is_some_and(|layout| {
                let has_ok = layout
                    .variants
                    .iter()
                    .any(|(variant, _)| variant == "Ok" || variant == "Some");
                let has_err = layout
                    .variants
                    .iter()
                    .any(|(variant, _)| variant == "Err" || variant == "None");
                has_ok && has_err
            }),
            Type::Union(members) => members
                .iter()
                .any(|member| self.is_result_like_enum(member)),
            _ => false,
        }
    }
}
