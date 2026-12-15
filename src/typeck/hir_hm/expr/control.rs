//! 控制与效果类表达式：闭包、match/spawn/perform/handle/try、select、管道、切片、quasiquote。

use super::*;

impl Inferencer {
    /// `spawn <target>`：目标按 HIR 三态推断，结果为 `task_handle<T>`。
    ///
    /// 与旧 HM 同口径：Call/MethodCall 的结果类型是目标调用的返回值；Expr 目标
    /// 若是箭头值则取其输出位。T 不可判定（Unknown/Error）时整体保持 Unknown。
    pub(crate) fn infer_spawn(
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
        let resolved = self.hm.subst.apply(&spawned);
        if is_unknown_like(&resolved) {
            return Type::Unknown;
        }
        Type::TaskHandle(Box::new(resolved))
    }

    /// spawn 的表达式目标：闭包/函数值取箭头输出位，其余按未覆盖收口。
    pub(crate) fn infer_spawn_expression_target(&mut self, expr: &HirExpr) -> Type {
        let ty = self.infer_expr(expr);
        let resolved = self.hm.subst.apply(&ty);
        match &resolved {
            Type::Arrow(_, out, _) => (**out).clone(),
            Type::ForAll(..) => {
                let instantiated = self.hm.instantiate_type(&resolved);
                match &instantiated {
                    Type::Arrow(_, out, _) => (**out).clone(),
                    _ => Type::Unknown,
                }
            }
            // Task/Closure/Builtin 值没有静态签名：结果为待约束的新鲜元变量。
            Type::Closure | Type::Task | Type::Builtin => self.hm.fresh_type_var(),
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
    pub(crate) fn infer_perform(&mut self, effect: &str, args: &[HirExpr]) -> Type {
        let arg_types: Vec<Type> = args.iter().map(|arg| self.infer_expr(arg)).collect();
        let Some(signature) = self.effect_signatures.get(effect).cloned() else {
            return self.hm.fresh_type_var();
        };
        let signature = signature.instantiate(&mut self.hm);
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
            let _ = self.constrain_subtype(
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
            self.hm.fresh_type_var()
        } else {
            result
        }
    }

    /// body 里第一次 `perform effect(...)` 的推断结果类型（无 effect 签名时
    /// 用它给 resume 形参定型，旧 HM 对位点结果按需要推断同一口径）。
    pub(crate) fn find_perform_result_type(&self, root: &HirStmt, effect: &str) -> Option<Type> {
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
                        && let Some((_, ty)) = self
                            .recorded_exprs
                            .iter()
                            .rev()
                            .find(|(id, _)| *id == expr.id())
                    {
                        return Some(self.hm.subst.apply(ty));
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
    pub(crate) fn infer_handle(
        &mut self,
        effect: &str,
        body: &HirStmt,
        handler: &HirStmt,
        k_param: &str,
        span: Span,
    ) -> Type {
        let body_ty = self.infer_branch(body);
        let instantiated_signature = self
            .effect_signatures
            .get(effect)
            .cloned()
            .map(|signature| signature.instantiate(&mut self.hm));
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
        let handler_ty = self.infer_branch(handler);
        self.handler_arg_suppression = self.handler_arg_suppression.saturating_sub(1);
        self.pop_scope();
        let resolved_handler = self.hm.subst.apply(&handler_ty);
        let resolved_body = self.hm.subst.apply(&body_ty);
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
        body_ty
    }

    /// `expr?`：按旧 HM 的四种可判定形态解包。
    ///
    /// 1) `result<T, E>`：返回 T，并把 E 约束到外层函数返回的 error 位；
    /// 2) 名义 Result/Option 枚举（Ok+Err / Some+None 变体）：返回载荷类型；
    /// 3) `T | nil`：去掉 nil 成员；
    /// 4) 其余形态返回 Unknown 且不报错：操作数类型无法证明可解包（含
    ///    Unknown/Any/元变量或未建模形态）时，静默是「不可判定」而非「放过已知类型」。
    pub(crate) fn infer_try(&mut self, inner: &HirExpr, span: Span) -> Type {
        let raw = self.infer_expr(inner);
        let applied = self.hm.subst.apply(&raw);
        if is_unknown_like(&applied) {
            return Type::Unknown;
        }
        // 1) 内建 result<T, E>
        if let Type::Result_(ok, err) = &applied {
            if let Some(target) = self.return_targets.last().cloned() {
                let resolved_target = self.hm.subst.apply(&target);
                match &resolved_target {
                    Type::Result_(_, target_err) => {
                        if !is_unknown_like(err)
                            && is_covered_type(err)
                            && !is_unknown_like(target_err)
                            && is_covered_type(target_err)
                        {
                            let _ = self.constrain_subtype(
                                (**err).clone(),
                                (**target_err).clone(),
                                span,
                                Some("`?` 的错误类型必须与函数返回的 error 位相容".to_string()),
                            );
                        }
                    }
                    Type::TypeVar(_) => {
                        let ok_placeholder = self.hm.fresh_type_var();
                        let expected =
                            Type::Result_(Box::new(ok_placeholder), Box::new((**err).clone()));
                        let constraint = SpannedConstraint::new(
                            Constraint::Eq(Box::new(target), Box::new(expected)),
                            span,
                        )
                        .with_hint("`?` 要求外层函数返回 result<_, _>");
                        let _ = self.solve(constraint);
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
                let resolved_target = self.hm.subst.apply(&target);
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
                    let _ = self.constrain_subtype(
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
                let resolved_target = self.hm.subst.apply(&target);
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

    /// 类型是否是 Result/Option 形态（内建 result 或 Ok/Err、Some/None 枚举）。
    pub(crate) fn is_result_like_enum(&self, ty: &Type) -> bool {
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

    /// 被微分/被追踪函数的效果行（变量查函数行表，闭包走树行走，其余取箭头行）。
    pub(crate) fn callee_effect_row(&mut self, expr: &HirExpr) -> EffectRow {
        match &expr.kind {
            HirExprKind::Variable(name) => {
                if let Some(row) = self.effect_rows.get(name) {
                    return row.clone();
                }
                if let Some(row) = self.imported_effect_rows.get(name) {
                    return row.clone();
                }
                if let Some(binding) = self.lookup(name)
                    && let Type::Arrow(_, _, row) = self.hm.subst.apply(&binding.ty)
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
                let ty = self.infer_expr(expr);
                match self.hm.subst.apply(&ty) {
                    Type::Arrow(_, _, row) => row,
                    _ => EffectRow::Empty,
                }
            }
        }
    }

    /// `dyn Trait { expr }`：值侧照常推断，结果类型是 trait object。
    ///
    /// 实现关系校验见 [`Self::validate_dyn_trait_coercion`]：能静态确定实现关系时
    /// 拒绝不匹配；impl 关系未登记（跨模块、未知 trait）时无法判定，保持静默。
    pub(crate) fn infer_dyn_trait(
        &mut self,
        inner: &HirExpr,
        trait_name: &str,
        generics: &[TypeHint],
    ) -> Type {
        let inner_ty = self.infer_expr(inner);
        // 强制转换点：被包值必须实现已登记的 trait（未登记 trait 放行）。
        self.validate_dyn_trait_coercion(&inner_ty, trait_name, inner.span.span);
        Type::TraitObject {
            trait_name: trait_name.to_string(),
            generics: generics.iter().map(|hint| hint.to_type().clone()).collect(),
        }
    }

    /// `t[axes...]`：逐个推断切片轴表达式，再按接收者给出结论。
    ///
    /// tensor 的形状代数只有 `tensor_rules` 一份实现，且该模块当前没有切片规则；
    /// 本构造族不复制形状代数，tensor 目标一律返回 Unknown（子表达式仍有结论）。
    /// list/string 的单区间切片与旧 HM 一致：保持接收者类型。
    pub(crate) fn infer_tensor_slice(&mut self, target: &HirExpr, axes: &[HirSliceAxis]) -> Type {
        let target_ty = self.infer_expr(target);
        for axis in axes {
            match axis {
                HirSliceAxis::Index(index) => {
                    let _ = self.infer_expr(index);
                }
                HirSliceAxis::Range { start, stop, step } => {
                    for bound in [start.as_deref(), stop.as_deref(), step.as_deref()]
                        .into_iter()
                        .flatten()
                    {
                        let _ = self.infer_expr(bound);
                    }
                }
                HirSliceAxis::Ellipsis | HirSliceAxis::NewAxis => {}
            }
        }
        let resolved = self.hm.subst.apply(&target_ty);
        match &resolved {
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
        }
    }

    /// `left |> right`：管道语义与旧 HM 的 infer_infix_chain 同向。
    ///
    /// - 右侧是名字：按「该名字是单参数可调用值」处理（旧 HM ApplyPipeNamed）；
    /// - 右侧是其它表达式：先按值推断，再把左侧值作为它的第一个实参（旧 HM
    ///   ApplyPipeExpr）。
    ///
    /// 无法归约到箭头时返回 Unknown；左侧永远会被推断并登记结论。
    pub(crate) fn infer_pipe(&mut self, left: &HirExpr, right: &HirExpr, _span: Span) -> Type {
        let left_ty = self.infer_expr(left);
        let right_ty = match &right.kind {
            // 右侧名字同时是「被调值」：按变量推断并登记结论（旧 HM 也记录
            // 右侧类型）。这里不能走 infer_expr：那会把名字再按值求值一次。
            HirExprKind::Variable(name) => {
                let ty = self.infer_variable(name, right.span.span);
                self.recorded_exprs.push((right.id(), ty.clone()));
                ty
            }
            _ => self.infer_expr(right),
        };
        self.apply_arrow_first_argument(&right_ty, left_ty, left.span.span)
            .unwrap_or(Type::Unknown)
    }

    /// 把 `arg_ty` 作为 `callee_ty` 箭头形态的第一个实参调用，返回结果类型。
    ///
    /// 只处理箭头/ForAll 量化箭头；其它形态返回 None（调用方按未覆盖收口）。
    pub(crate) fn apply_arrow_first_argument(
        &mut self,
        callee_ty: &Type,
        arg_ty: Type,
        arg_span: Span,
    ) -> Option<Type> {
        let resolved = self.hm.subst.apply(callee_ty);
        let instantiated = match &resolved {
            Type::ForAll(..) => self.hm.instantiate_type(&resolved),
            _ => resolved,
        };
        let (params, ret) = arrow_signature(&instantiated, 1)?;
        if let Some(param_ty) = params.first()
            && !is_unknown_like(&arg_ty)
            && is_covered_type(&arg_ty)
            && !is_unknown_like(param_ty)
            && is_covered_type(param_ty)
        {
            let _ = self.constrain_subtype(
                arg_ty,
                param_ty.clone(),
                arg_span,
                Some("管道左值必须与被调值的首个形参相容".to_string()),
            );
        }
        let applied = self.hm.subst.apply(&ret);
        Some(if is_unknown_like(&applied) {
            Type::Unknown
        } else {
            applied
        })
    }

    /// `quasiquote`：逐段推断（unquote 段是活表达式），结果类型 string。
    pub(crate) fn infer_quasiquote(&mut self, segments: &[HirExpr]) -> Type {
        for segment in segments {
            let _ = self.infer_expr(segment);
        }
        Type::String
    }

    /// `select` 语句：逐臂推断通道/发送值/超时表达式与臂体，recv 绑定名按 fresh
    /// 元变量登记。语句本身无值（nil）；臂体结果类型不合并（旧 HM 合并的结论
    /// 在 HIR 侧没有消费方）。
    pub(crate) fn infer_select(&mut self, arms: &[HirSelectArm]) -> Type {
        let mut arm_types: Vec<Type> = Vec::with_capacity(arms.len());
        for arm in arms {
            self.push_scope();
            let body_ty = match arm {
                HirSelectArm::Recv {
                    binding,
                    channel,
                    body,
                } => {
                    let raw_channel_ty = self.infer_expr(channel);
                    let channel_ty = self.hm.subst.apply(&raw_channel_ty);
                    if let Some(name) = binding {
                        // 接收绑定取 channel 的元素类型（旧 HM 同口径）。
                        let ty = match &channel_ty {
                            Type::Channel(element) => (**element).clone(),
                            _ => self.hm.fresh_type_var(),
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
                    self.infer_branch(body)
                }
                HirSelectArm::Send {
                    channel,
                    value,
                    body,
                } => {
                    let raw_channel_ty = self.infer_expr(channel);
                    let channel_ty = self.hm.subst.apply(&raw_channel_ty);
                    let value_ty = self.infer_expr(value);
                    if let Type::Channel(element) = &channel_ty
                        && !is_unknown_like(&value_ty)
                        && is_covered_type(&value_ty)
                        && is_covered_type(element)
                    {
                        let _ = self.constrain_subtype(
                            value_ty,
                            (**element).clone(),
                            value.span.span,
                            Some("select send 值必须与 channel 元素类型相容".to_string()),
                        );
                    }
                    self.infer_branch(body)
                }
                HirSelectArm::Timeout { ms, body } => {
                    let _ = self.infer_expr(ms);
                    self.infer_branch(body)
                }
                HirSelectArm::Default { body } => self.infer_branch(body),
            };
            self.pop_scope();
            arm_types.push(body_ty);
        }
        merge_arm_types(arm_types)
    }
    /// 闭包表达式：fresh 形参/返回元变量走可调用体核心，产出柯里化箭头。
    ///
    /// 形参注解只在「可施加子类型约束」时采用（[is_covered_type]：不含
    /// Unknown/Error），其余位置用
    /// fresh 元变量占位，避免把 Tensor/名义类型里的刚性变量带进约束。闭包**不**
    /// 参与「按函数名重新泛化」：显式泛型参数与箭头里出现的刚性变量直接包进
    /// ForAll（与旧 HM infer_closure 同口径）。
    pub(crate) fn infer_closure(
        &mut self,
        type_params: &[String],
        params: &[HirParam],
        body: &HirStmt,
    ) -> Type {
        let mut param_types = Vec::with_capacity(params.len());
        for param in params {
            match &param.type_hint {
                Some(hint) if is_covered_type(&self.hm.resolve_type_aliases(hint.to_type())) => {
                    param_types.push(self.hm.resolve_type_aliases(hint.to_type()));
                }
                _ => param_types.push(self.hm.fresh_type_var()),
            }
        }
        let ret_target = self.hm.fresh_type_var();
        let mut signature_types: Vec<Type> = param_types.clone();
        signature_types.push(ret_target.clone());
        let dim_params = dim_param_names(type_params, &signature_types);
        let body_ty = self.infer_callable_body(
            CallableKind::Closure,
            params,
            &param_types,
            ret_target,
            body,
            &dim_params,
        );
        let implicit = closure_receiver_types(self.effect_locals(), params);
        let row = effect_row_only(body, &mut HashSet::new(), &self.row_tables(), &implicit);
        let arrow = self
            .hm
            .subst
            .apply(&Type::curried_arrow(&param_types, body_ty, &row));
        let mut rigids: Vec<TypeVarId> = type_params
            .iter()
            .map(|param| TypeVarId::Rigid(param.clone()))
            .collect();
        for var in hm_env::collect_type_vars(&arrow) {
            if let TypeVarId::Rigid(ref name) = var
                && !self
                    .active_unpack_skolems
                    .iter()
                    .any(|skolems| skolems.contains(name))
                && !rigids.contains(&var)
            {
                rigids.push(var);
            }
        }
        if rigids.is_empty() {
            arrow
        } else {
            Type::ForAll(rigids, Box::new(arrow))
        }
    }
}
