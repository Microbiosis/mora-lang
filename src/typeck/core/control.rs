//! Control-flow and algebraic-effect expressions: spawn, perform, handle, try,
//! select, match, and bidirectional closures.

use super::prelude::*;
use super::*;

impl Checker<'_> {
    /// `spawn <target>`：目标按 HIR 三态推断，结果为 `task_handle<T>`。
    ///
    /// 与旧 HM 同口径：Call/MethodCall 的结果类型是目标调用的返回值；Expr 目标
    /// 若是箭头值则取其输出位。T 不可判定（Unknown/Error）时整体保持 Unknown。
    pub(super) fn infer_spawn(
        &mut self,
        spawn_id: NodeIdRef,
        target: &HirSpawnTarget,
        span: Span,
    ) -> Type {
        let spawned = match target {
            HirSpawnTarget::Call {
                callee,
                args,
                named_args,
            } => self.infer_direct_call(callee, args, named_args, span),
            HirSpawnTarget::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } => self.infer_method_call(spawn_id, receiver, method, args, named_args, span),
            HirSpawnTarget::Expr(expr) => self.infer_spawn_expression_target(expr),
        };
        let resolved = self.inference.subst.apply(&spawned);
        if is_unknown_like(&resolved) {
            return Type::Unknown;
        }
        Type::TaskHandle(Box::new(resolved))
    }

    /// spawn 的表达式目标：闭包/函数值取箭头输出位，其余按未覆盖收口。
    pub(super) fn infer_spawn_expression_target(&mut self, expr: &HirExpr) -> Type {
        let ty = self.infer_or_recover(expr);
        let resolved = self.inference.subst.apply(&ty);
        match &resolved {
            Type::Arrow(_, out, _) => (**out).clone(),
            Type::ForAll(..) => {
                let instantiated = self.inference.instantiate_type(&resolved);
                match &instantiated {
                    Type::Arrow(_, out, _) => (**out).clone(),
                    _ => Type::Unknown,
                }
            }
            // 旧 HM 对 Task/Closure/Builtin 值没有更精确结论，按 Any 处理。
            // A bare closure/task/builtin target carries no static result type:
            // leave one open metavariable instead of reporting `task_handle<any>`.
            Type::Closure | Type::Task | Type::Builtin => self.fresh_meta(),
            other if is_covered_type(other) => {
                // spawn 目标必须可调用：具体非函数类型是静态错误（旧 HM 同口径）。
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "callable closure or function for spawn".to_string(),
                    got: other.name(),
                    span: Some(expr.span.span),
                });
                Type::Unknown
            }
            _ => Type::Unknown,
        }
    }

    /// `perform Effect(args)`：推断全部实参；结果类型取 effect 签名声明。
    ///
    /// 有签名时按签名检查实参数目（旧 HM 同口径）；无签名（内建/未投影的跨模块
    /// effect）时结果用 fresh 元变量占位，交给 handler 侧约束。
    pub(super) fn infer_perform(&mut self, effect: &str, args: &[HirExpr]) -> Type {
        let arg_types: Vec<Type> = args.iter().map(|arg| self.infer_or_recover(arg)).collect();
        let Some(signature) = self.effect_signatures.get(effect).cloned() else {
            return self.inference.fresh_type_var();
        };
        let signature = signature.instantiate(&mut self.inference);
        if signature.params.len() != args.len() {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: signature.params.len(),
                actual: args.len(),
                span: args.first().map(|arg| arg.span.span).unwrap_or_default(),
            });
            return Type::Unknown;
        }
        for (index, (arg_ty, param_ty)) in arg_types.iter().zip(signature.params.iter()).enumerate()
        {
            if is_unknown_like(arg_ty)
                || !is_covered_type(arg_ty)
                || is_unknown_like(param_ty)
                || !is_covered_type(param_ty)
            {
                continue;
            }
            // 消息里直接带 perform 位点（诊断矩阵按 message 文本断言）。
            let span = args.get(index).map(|arg| arg.span.span).unwrap_or_default();
            if !arg_ty.compatible_with(param_ty) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("perform `{effect}` arg {index} : {}", param_ty.name()),
                    got: arg_ty.name(),
                    span: Some(span),
                });
                return Type::Unknown;
            }
            let _ = self.constrain_subtype_hm(
                arg_ty.clone(),
                param_ty.clone(),
                span,
                Some(format!(
                    "perform `{effect}` arg {index}: {}",
                    param_ty.name()
                )),
            );
        }
        let result = signature.result.clone();
        if is_unknown_like(&result) {
            self.inference.fresh_type_var()
        } else {
            result
        }
    }

    /// Check mode counterpart of [`Self::infer_perform`]: pushes a known parameter
    /// type into arguments that are closure arrows, then constrains the effect
    /// result against the expected type.
    pub(super) fn check_perform(
        &mut self,
        effect: &str,
        args: &[HirExpr],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        let Some(signature) = self.effect_signatures.get(effect).cloned() else {
            let result = self.infer_perform(effect, args);
            return self.constrain_perform_result(result, expected, span);
        };
        let signature = signature.instantiate(&mut self.inference);
        if signature.params.len() != args.len() {
            let result = self.infer_perform(effect, args);
            return self.constrain_perform_result(result, expected, span);
        }
        let mut arg_types = Vec::with_capacity(args.len());
        for (arg, param_ty) in args.iter().zip(signature.params.iter()) {
            let arg_ty = if matches!(param_ty, Type::Arrow(..)) {
                self.check_or_recover(arg, param_ty)
            } else {
                self.infer_or_recover(arg)
            };
            arg_types.push(arg_ty);
        }
        for (index, (arg_ty, param_ty)) in arg_types.iter().zip(signature.params.iter()).enumerate()
        {
            if is_unknown_like(arg_ty)
                || !is_covered_type(arg_ty)
                || is_unknown_like(param_ty)
                || !is_covered_type(param_ty)
            {
                continue;
            }
            if matches!(param_ty, Type::Arrow(..)) {
                continue;
            }
            let arg_span = args.get(index).map(|arg| arg.span.span).unwrap_or_default();
            if !arg_ty.compatible_with(param_ty) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("perform `{effect}` arg {index} : {}", param_ty.name()),
                    got: arg_ty.name(),
                    span: Some(arg_span),
                });
                return Ok(Type::Unknown);
            }
            let _ = self.constrain_subtype_hm(
                arg_ty.clone(),
                param_ty.clone(),
                arg_span,
                Some(format!(
                    "perform `{effect}` arg {index}: {}",
                    param_ty.name()
                )),
            );
        }
        let result = if is_unknown_like(&signature.result) {
            self.inference.fresh_type_var()
        } else {
            signature.result.clone()
        };
        self.constrain_perform_result(result, expected, span)
    }

    fn constrain_perform_result(
        &mut self,
        result: Type,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        if let Some(expected) = expected {
            self.constrain_subtype_or_recover(result, expected.clone(), span, None)?;
            return Ok(self.apply(expected));
        }
        Ok(result)
    }

    /// body 里第一次 `perform effect(...)` 的推断结果类型（无 effect 签名时
    /// 用它给 resume 形参定型，旧 HM 对位点结果按需要推断同一口径）。
    pub(super) fn find_perform_result_type(&self, root: &HirStmt, effect: &str) -> Option<Type> {
        let mut stack: Vec<HirChildRef<'_>> = vec![HirChildRef::Stmt(root)];
        let mut expr_children = Vec::new();
        let mut stmt_children = Vec::new();
        while let Some(node) = stack.pop() {
            match node {
                HirChildRef::Expr(expr) => {
                    if let HirExprKind::Perform {
                        effect: performed_effect,
                        ..
                    } = &expr.kind
                        && performed_effect == effect
                        && let Some((_, ty_id)) = self
                            .recorded_exprs
                            .iter()
                            .rev()
                            .find(|(id, _)| *id == expr.id())
                    {
                        let ty = self.arena.resolve(*ty_id).clone();
                        return Some(self.inference.subst.apply(&ty));
                    }
                    expr_children.clear();
                    children_of_expr(expr, &mut expr_children);
                    stack.extend(expr_children.drain(..).rev());
                }
                HirChildRef::Stmt(stmt) => {
                    stmt_children.clear();
                    children_of_stmt(stmt, &mut stmt_children);
                    stack.extend(stmt_children.drain(..).rev());
                }
            }
        }
        None
    }

    /// `handle Effect { body } { handler }`：结果取 body 的值类型。
    ///
    /// handler 体在宽松模式下推断：`__arg0..__argN` 与 `resume` 的类型由位点
    /// 收集与 effect 签名共同决定，本推断器未接入位点收集。有签名时把 `resume`
    /// 绑定成「effect 结果 -> body 值」的箭头，让 handler 内的 `resume(x)` 仍有
    /// 结论；签名参数按 `__argN` 名字登记。
    pub(super) fn check_handle(
        &mut self,
        effect: &str,
        body: &HirStmt,
        handler: &HirStmt,
        k_param: &str,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        let body_ty = match expected {
            Some(expected) => self.check_stmt(body, expected)?,
            None => self.infer_stmt_or_recover(body),
        };
        let instantiated_signature = self
            .effect_signatures
            .get(effect)
            .cloned()
            .map(|signature| signature.instantiate(&mut self.inference));
        let mut effect_result = instantiated_signature
            .as_ref()
            .map(|signature| signature.result.clone())
            .unwrap_or(Type::Unknown);
        if is_unknown_like(&effect_result)
            && let Some(performed) = self.find_perform_result_type(body, effect)
        {
            effect_result = performed;
        }
        self.push_scope();
        if !k_param.is_empty() {
            // resume/continue 形参：effect 结果 -> body 值类型。
            let k_ty = Type::Arrow(
                Box::new(effect_result.clone()),
                Box::new(body_ty.clone()),
                EffectRow::Empty,
            );
            self.bind_current(
                k_param.to_string(),
                Binding {
                    mutable: false,
                    ty: k_ty,
                    callable: None,
                },
            );
        }
        if let Some(signature) = instantiated_signature {
            for (index, param_ty) in signature.params.iter().enumerate() {
                self.bind_current(
                    format!("__arg{index}"),
                    Binding {
                        mutable: false,
                        ty: param_ty.clone(),
                        callable: None,
                    },
                );
            }
        }
        // handler 体正常推断：resume 实参类型等真实错误必须报出；只有 effect 签名
        // 缺失时未绑定的 `__argN` 名字按迁移期口径静默。
        self.handler_arg_suppression += 1;
        let handler_ty = self.infer_stmt_or_recover(handler);
        self.handler_arg_suppression = self.handler_arg_suppression.saturating_sub(1);
        self.pop_scope();
        let resolved_handler = self.inference.subst.apply(&handler_ty);
        let resolved_body = self.inference.subst.apply(&body_ty);
        if !is_unknown_like(&resolved_handler)
            && !is_unknown_like(&resolved_body)
            && is_covered_type(&resolved_handler)
            && is_covered_type(&resolved_body)
            && !resolved_handler.compatible_with(&resolved_body)
        {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!(
                    "handler returning the handled body type ({})",
                    resolved_body.name()
                ),
                got: resolved_handler.name(),
                span: Some(span),
            });
        }
        Ok(body_ty)
    }

    /// `expr?`：按旧 HM 的四种可判定形态解包。
    ///
    /// 1) `result<T, E>`：返回 T，并把 E 约束到外层函数返回的 error 位；
    /// 2) 名义 Result/Option 枚举（Ok+Err / Some+None 变体）：返回载荷类型；
    /// 3) `T | nil`：去掉 nil 成员；
    /// 4) 其余形态返回 Unknown 且不报错：操作数类型无法证明可解包（含
    ///    Unknown/Any/元变量或未建模形态）时，静默是「不可判定」而非「放过已知类型」。
    pub(super) fn infer_try(&mut self, inner: &HirExpr, span: Span) -> Type {
        let raw = self.infer_or_recover(inner);
        let applied = self.inference.subst.apply(&raw);
        if is_unknown_like(&applied) {
            return Type::Unknown;
        }
        // 1) 内建 result<T, E>
        if let Type::Result_(ok, err) = &applied {
            if let Some(target) = self.return_targets.last().cloned() {
                let resolved_target = self.inference.subst.apply(&target);
                match &resolved_target {
                    Type::Result_(_, target_err) => {
                        if !is_unknown_like(err)
                            && is_covered_type(err)
                            && !is_unknown_like(target_err)
                            && is_covered_type(target_err)
                        {
                            let _ = self.constrain_subtype_hm(
                                (**err).clone(),
                                (**target_err).clone(),
                                span,
                                Some("`?` 的错误类型必须与函数返回的 error 位相容".to_string()),
                            );
                        }
                    }
                    Type::TypeVar(_) => {
                        let ok_placeholder = self.inference.fresh_type_var();
                        let expected =
                            Type::Result_(Box::new(ok_placeholder), Box::new((**err).clone()));
                        let constraint = SpannedConstraint::new(
                            Constraint::Eq(Box::new(target), Box::new(expected)),
                            span,
                        )
                        .with_hint("`?` 要求外层函数返回 result<_, _>");
                        let _ = self.solve_hm(constraint);
                    }
                    other
                        if is_covered_type(other)
                            && !is_unknown_like(other)
                            && !matches!(other, Type::Any) =>
                    {
                        self.push_hm_error(HmTypeError::UnificationFailure {
                            expected: "`?` requires the enclosing function to return result<_, _>"
                                .to_string(),
                            got: other.name(),
                            span: Some(span),
                        });
                    }
                    _ => {}
                }
            }
            return (**ok).clone();
        }
        // 2) 名义 Result / Option 枚举
        if let Some(unwrapped) = self.try_nominal_enum_payload(&applied, span) {
            // 外层函数必须也能传播 result/Option，且载荷类型必须相容。
            if let Some(target) = self.return_targets.last().cloned() {
                let resolved_target = self.inference.subst.apply(&target);
                if is_covered_type(&resolved_target)
                    && !is_unknown_like(&resolved_target)
                    && !self.is_result_like_enum(&resolved_target)
                {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: "`?` requires the enclosing function to return result/Option"
                            .to_string(),
                        got: resolved_target.name(),
                        span: Some(span),
                    });
                } else if !is_unknown_like(&resolved_target) {
                    let _ = self.constrain_subtype_hm(
                        applied.clone(),
                        resolved_target,
                        span,
                        Some("`?` 传播的值类型必须与函数返回的 result/Option 载荷相容".to_string()),
                    );
                }
            }
            return unwrapped;
        }
        // 3) T | nil：去掉 nil 成员；外层函数必须也能返回 nil 形态。
        if let Type::Union(members) = &applied
            && members.iter().any(|member| matches!(member, Type::Nil))
            && let Some(target) = self.return_targets.last().cloned()
        {
            {
                let resolved_target = self.inference.subst.apply(&target);
                let accepts_nil = matches!(&resolved_target, Type::Union(target_members) if target_members.iter().any(|m| matches!(m, Type::Nil)))
                    || matches!(
                        &resolved_target,
                        Type::Nil | Type::Any | Type::Unknown | Type::TypeVar(_)
                    );
                if !accepts_nil && is_covered_type(&resolved_target) {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: "`?` on a value of type `T | nil` requires the enclosing function to return `T | nil`"
                            .to_string(),
                        got: resolved_target.name(),
                        span: Some(span),
                    });
                }
            }
        }
        if let Type::Union(members) = &applied {
            let mut stripped: Vec<Type> = members
                .iter()
                .filter(|member| !matches!(member, Type::Nil))
                .cloned()
                .collect();
            match stripped.len() {
                0 => return Type::Nil,
                1 => {
                    if let Some(only) = stripped.pop() {
                        return only;
                    }
                }
                _ => return Type::Union(stripped),
            }
        }
        // 其余形态（plain int / string / …）：`?` 只接受 result/Option，静态报错。
        // any / 推断元变量是开放类型，不能断定非法。
        if is_covered_type(&applied)
            && !matches!(&applied, Type::Any | Type::Unknown | Type::TypeVar(_))
        {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "result<T, E> or Option for `?`".to_string(),
                got: applied.name(),
                span: Some(span),
            });
        }
        Type::Unknown
    }

    /// `select` 语句：逐臂推断通道/发送值/超时表达式与臂体，recv 绑定名按 fresh
    /// 元变量登记。语句本身无值（nil）；臂体结果类型不合并（旧 HM 合并的结论
    /// 在 HIR 侧没有消费方）。
    pub(super) fn infer_select(&mut self, arms: &[HirSelectArm]) -> Type {
        let mut arm_types: Vec<Type> = Vec::with_capacity(arms.len());
        for arm in arms {
            self.push_scope();
            let body_ty = match arm {
                HirSelectArm::Recv {
                    binding,
                    channel,
                    body,
                } => {
                    let raw_channel_ty = self.infer_or_recover(channel);
                    let channel_ty = self.inference.subst.apply(&raw_channel_ty);
                    if let Some(name) = binding {
                        // 接收绑定取 channel 的元素类型（旧 HM 同口径）。
                        let ty = match &channel_ty {
                            Type::Channel(element) => (**element).clone(),
                            _ => self.inference.fresh_type_var(),
                        };
                        self.bind_current(
                            name.clone(),
                            Binding {
                                mutable: false,
                                ty,
                                callable: None,
                            },
                        );
                    }
                    self.infer_stmt_or_recover(body)
                }
                HirSelectArm::Send {
                    channel,
                    value,
                    body,
                } => {
                    let raw_channel_ty = self.infer_or_recover(channel);
                    let channel_ty = self.inference.subst.apply(&raw_channel_ty);
                    let value_ty = self.infer_or_recover(value);
                    if let Type::Channel(element) = &channel_ty
                        && !is_unknown_like(&value_ty)
                        && is_covered_type(&value_ty)
                        && is_covered_type(element)
                    {
                        let _ = self.constrain_subtype_hm(
                            value_ty,
                            (**element).clone(),
                            value.span.span,
                            Some("select send 值必须与 channel 元素类型相容".to_string()),
                        );
                    }
                    self.infer_stmt_or_recover(body)
                }
                HirSelectArm::Timeout { ms, body } => {
                    let _ = self.infer_or_recover(ms);
                    self.infer_stmt_or_recover(body)
                }
                HirSelectArm::Default { body } => self.infer_stmt_or_recover(body),
            };
            self.pop_scope();
            arm_types.push(body_ty);
        }
        merge_arm_types(arm_types)
    }

    /// 合并一个 match 臂的结果类型（与旧 HM 的 merge_arm_result_type 同向）。
    ///
    /// 调用方保证两个类型都可判定；数值提升与单向子类型规则直接复刻旧实现，
    /// 其余情形用 Subtype 约束统一。
    pub(super) fn merge_match_arm(&mut self, previous: Type, arm_ty: Type, span: Span) -> Type {
        if matches!(
            (&previous, &arm_ty),
            (Type::Int, Type::Float) | (Type::Float, Type::Int)
        ) {
            return Type::Float;
        }
        if !matches!(&previous, Type::TypeVar(_))
            && !matches!(&arm_ty, Type::TypeVar(_))
            && !arm_ty.subtype_of(&previous)
            && previous.subtype_of(&arm_ty)
        {
            return arm_ty;
        }
        let _ = self.constrain_subtype_hm(
            arm_ty,
            previous.clone(),
            span,
            Some("match 各分支的类型必须一致".to_string()),
        );
        previous
    }
}

impl Checker<'_> {
    /// Check a `match` expression, pushing the expected type into every arm body.
    ///
    /// The scrutinee is inferred once; each arm binds its pattern from the resolved
    /// scrutinee type, checks its guard against `bool`, and checks (or infers) its
    /// body under a fresh arm scope. Exhaustiveness is validated against the
    /// scrutinee type. When an expected type is supplied the arms are checked
    /// against it and the whole match takes that type; otherwise arm results are
    /// joined with [`Self::merge_match_arm`].
    pub(super) fn check_match(
        &mut self,
        scrutinee: &HirExpr,
        arms: &[HirMatchArm],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        let _ = span;
        let scrutinee_ty = self.infer_expr(scrutinee)?;
        let scrutinee_ty = self.apply(&scrutinee_ty);
        let mut arm_types: Vec<(Type, Span)> = Vec::with_capacity(arms.len());
        for arm in arms {
            self.check_match_pattern_arity(&arm.pattern, &scrutinee_ty, scrutinee.span.span);
            self.env.push_scope();
            self.bind_pattern(&arm.pattern, Some(&scrutinee_ty));
            if let Some(guard) = &arm.guard {
                let guard_ty = self.infer_or_recover(guard);
                if !is_unknown_like(&guard_ty) && is_covered_type(&guard_ty) {
                    let _ = self.constrain_subtype_hm(
                        guard_ty,
                        Type::Bool,
                        guard.span.span,
                        Some("match 守卫必须是 bool".to_string()),
                    );
                }
            }
            let arm_result = match expected {
                Some(expected) => self.check_stmt(&arm.body, expected),
                None => self.infer_stmt(&arm.body),
            };
            self.env.pop_scope();
            arm_types.push((arm_result?, arm.body.span.span));
        }
        let exhaustive = self.match_is_exhaustive(&scrutinee_ty, arms);
        if !exhaustive && Self::match_scrutinee_is_static(&scrutinee_ty) {
            self.push_hm_error(HmTypeError::NonExhaustiveMatch {
                span: Some(scrutinee.span.span),
            });
            return Ok(Type::Unknown);
        }
        if let Some(expected) = expected {
            return Ok(self.apply(expected));
        }
        let mut merged: Option<Type> = None;
        let mut has_unknown_arm = false;
        for (arm_ty, arm_span) in arm_types {
            if is_unknown_like(&arm_ty) || !is_covered_type(&arm_ty) {
                has_unknown_arm = true;
                continue;
            }
            merged = Some(match merged {
                None => arm_ty,
                Some(previous) => self.merge_match_arm(previous, arm_ty, arm_span),
            });
        }
        if has_unknown_arm {
            return Ok(Type::Unknown);
        }
        Ok(match merged {
            Some(ty) if exhaustive => ty,
            Some(ty) => {
                if matches!(&ty, Type::Union(members) if members.contains(&Type::Nil)) {
                    ty
                } else {
                    Type::Union(vec![ty, Type::Nil])
                }
            }
            None => Type::Nil,
        })
    }

    /// Check a closure expression, pushing the expected arrow into its parameters.
    ///
    /// When the expected type resolves to a curried arrow with one parameter per
    /// closure parameter, each unannotated parameter adopts the expected parameter
    /// type and the body is checked against the expected return type. An annotated
    /// parameter must be compatible with the expected one. Without an expected
    /// arrow the closure is inferred with fresh metavariables.
    pub(super) fn check_closure(
        &mut self,
        type_params: &[String],
        params: &[HirParam],
        body: &HirStmt,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        let Some(expected) = expected else {
            return self.infer_closure(type_params, params, body, span);
        };
        let resolved_expected = self.apply(expected);
        let expected_parts = arrow_signature(&resolved_expected, params.len());
        let Some((expected_params, expected_ret)) = expected_parts else {
            let actual = self.infer_closure(type_params, params, body, span)?;
            self.constrain_subtype_or_recover(actual, resolved_expected.clone(), span, None)?;
            return Ok(self.apply(expected));
        };
        let mut param_types = Vec::with_capacity(params.len());
        for (index, param) in params.iter().enumerate() {
            let expected_param = expected_params.get(index).cloned();
            let ty = match &param.type_hint {
                Some(hint) => {
                    let annotated = self.annotation_type(hint, span)?;
                    if let Some(expected_param) = expected_param {
                        self.constrain_subtype_or_recover(
                            annotated.clone(),
                            expected_param,
                            span,
                            Some("闭包形参类型必须与期望的函数类型相容".to_string()),
                        )?;
                    }
                    annotated
                }
                None => expected_param.unwrap_or_else(|| self.fresh_meta()),
            };
            if let Some(default) = &param.default {
                let default_ty = self.infer_or_recover(default);
                if !is_unknown_like(&default_ty)
                    && is_covered_type(&default_ty)
                    && !is_unknown_like(&ty)
                    && is_covered_type(&ty)
                {
                    let _ = self.constrain_subtype_hm(
                        default_ty,
                        ty.clone(),
                        default.span.span,
                        Some(format!(
                            "default value for parameter '{}' must match its parameter type",
                            param.name
                        )),
                    );
                }
            }
            param_types.push(ty);
        }
        let ret = expected_ret;
        self.env.push_scope();
        for (param, ty) in params.iter().zip(&param_types) {
            self.env.define(param.name.clone(), ty.clone());
        }
        self.return_targets.push(ret.clone());
        let body_result = self.check_stmt(body, &ret);
        self.return_targets.pop();
        self.env.pop_scope();
        body_result?;
        let implicit = closure_receiver_types(self.effect_locals(), params);
        let row = effect_row_only(body, &mut HashSet::new(), &self.row_tables(), &implicit);
        let arrow = self.apply(&Type::curried_arrow(&param_types, ret, &row));
        if type_params.is_empty() {
            return Ok(arrow);
        }
        let rigids: Vec<TypeVarId> = type_params
            .iter()
            .map(|param| TypeVarId::Rigid(param.clone()))
            .collect();
        Ok(Type::ForAll(rigids, Box::new(arrow)))
    }

    /// Check a `spawn` expression, pushing the expected `task_handle<T>` payload.
    ///
    /// A `spawn` value is a `task_handle<T>`; the expected payload `T` is pushed
    /// into the spawned call or expression so the target is checked against the
    /// handle's element type instead of being inferred and compared afterwards.
    pub(super) fn check_spawn(
        &mut self,
        spawn_id: NodeIdRef,
        target: &HirSpawnTarget,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        let Some(expected) = expected else {
            return Ok(self.infer_spawn(spawn_id, target, span));
        };
        let resolved = self.apply(expected);
        let Type::TaskHandle(inner) = &resolved else {
            let result = self.infer_spawn(spawn_id, target, span);
            self.constrain_subtype_or_recover(result, resolved.clone(), span, None)?;
            return Ok(self.apply(expected));
        };
        let inner = (**inner).clone();
        let spawned = match target {
            HirSpawnTarget::Call {
                callee,
                args,
                named_args,
            } => self.check_call(callee, args, named_args, Some(&inner), span)?,
            HirSpawnTarget::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } => {
                let ty = self.infer_method_call(spawn_id, receiver, method, args, named_args, span);
                self.constrain_subtype_or_recover(ty, inner.clone(), span, None)?;
                self.apply(&inner)
            }
            HirSpawnTarget::Expr(expr) if matches!(expr.kind, HirExprKind::Closure { .. }) => {
                let ty = self.infer_spawn_expression_target(expr);
                self.constrain_subtype_or_recover(ty, inner.clone(), span, None)?;
                self.apply(&inner)
            }
            HirSpawnTarget::Expr(expr) => self.check_expr(expr, &inner)?,
        };
        Ok(Type::TaskHandle(Box::new(spawned)))
    }
}
