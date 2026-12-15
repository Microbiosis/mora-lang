//! 表达式层推断：字面量/变量/if/二元运算/容器/字段/索引/模式匹配。

mod builtin;
mod call;
mod control;
mod unpack;

use super::*;

impl Inferencer {
    pub(crate) fn infer_expr(&mut self, expr: &HirExpr) -> Type {
        // 与 HIR 翻译同一深度上限：programmatic HIR 输入也应得到诊断而不是爆栈。
        if self.expr_depth >= crate::hir::MAX_EXPR_NESTING {
            if !self.depth_error_reported {
                self.depth_error_reported = true;
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "expression nesting <= {} (MAX_NESTING_DEPTH)",
                        crate::hir::MAX_EXPR_NESTING
                    ),
                    got: "nesting too deep".to_string(),
                    span: Some(expr.span.span),
                });
            }
            self.recorded_exprs.push((expr.id(), Type::Unknown));
            return Type::Unknown;
        }
        self.expr_depth += 1;
        let ty = self.infer_expr_inner(expr);
        self.expr_depth -= 1;
        ty
    }

    pub(crate) fn infer_expr_inner(&mut self, expr: &HirExpr) -> Type {
        let ty = match &expr.kind {
            HirExprKind::Literal(literal) => literal_type(literal),
            HirExprKind::Variable(name) => self.infer_variable(name, expr.span.span),
            HirExprKind::Binary { left, op, right } => {
                self.infer_binary(left, *op, right, expr.span.span)
            }
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => {
                let ty = self.infer_direct_call(callee, args, named_args, expr.span.span);
                self.record_call_cast(expr.id(), callee, args, &ty);
                ty
            }
            HirExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.infer_if(cond, then_branch, else_branch.as_deref()),
            HirExprKind::List(items) => self.infer_list(items),
            HirExprKind::Dict(entries) => self.infer_dict(entries),
            HirExprKind::Tuple(items) => self.infer_tuple(items),
            HirExprKind::Index { object, index } => self.infer_index(object, index),
            HirExprKind::Field { object, field } => self.infer_field(expr.id(), object, field),
            // 构造族 4：方法调用分派与闭包体推断。
            HirExprKind::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } => self.infer_method_call(
                expr.id(),
                receiver,
                method,
                args,
                named_args,
                expr.span.span,
            ),
            HirExprKind::Closure {
                type_params,
                params,
                body,
            } => self.infer_closure(type_params, params, body),
            // 构造族 3 的配套：条件与循环体大量使用 `and` / `or` / 一元 `!`，
            // 三者对操作数的约束与旧检查器同口径（bool）。
            HirExprKind::Or { left, right } | HirExprKind::And { left, right } => {
                self.infer_logic(left, right)
            }
            // 构造族 6：剩余表达式构造。每一支都必须进入子节点，让子表达式仍有
            // 结论；语义不可判定的构造返回 Unknown。静默的条件是操作数/规则本身
            // 含开放成分（Any/Unknown/元变量或未建模形态），静态已知类型之间的
            // 检查一律执行。
            HirExprKind::Match { scrutinee, arms } => self.infer_match(scrutinee, arms),
            HirExprKind::Unpack {
                bindings,
                body,
                else_branch,
            } => self.infer_unpack(bindings, body, else_branch.as_deref(), expr.span.span),
            HirExprKind::Spawn { target } => self.infer_spawn(expr.id(), target, expr.span.span),
            HirExprKind::Perform { effect, args } => self.infer_perform(effect, args),
            HirExprKind::Handle {
                effect,
                body,
                handler,
                k_param,
            } => self.infer_handle(effect, body, handler, k_param, expr.span.span),
            HirExprKind::Try { expr: inner } => self.infer_try(inner, expr.span.span),
            HirExprKind::NumericCast {
                expr: inner,
                target,
            } => {
                let source = self.infer_expr(inner);
                let target_ty = self.hm.resolve_type_aliases(target.to_type());
                match crate::typeck::rules::numeric::as_plan(&source, &target_ty) {
                    Ok(plan) => {
                        let ty = crate::typeck::rules::numeric::result_type(plan);
                        self.recorded_casts.push((
                            expr.id(),
                            PendingCastConclusion {
                                source,
                                target: ty.clone(),
                                kind: CastKind::As,
                                plan: Some(plan),
                            },
                        ));
                        ty
                    }
                    Err(message) => {
                        self.push_hm_error(HmTypeError::UnificationFailure {
                            expected: "checked numeric conversion permitted by the scalar matrix"
                                .to_string(),
                            got: message.to_string(),
                            span: Some(expr.span.span),
                        });
                        Type::Error
                    }
                }
            }
            HirExprKind::DynTrait {
                expr: inner,
                trait_name,
                generics,
            } => {
                let ty = self.infer_dyn_trait(inner, trait_name, generics);
                self.record_dyn_trait_cast(expr.id(), inner, &ty);
                ty
            }
            HirExprKind::TensorSlice { target, axes } => self.infer_tensor_slice(target, axes),
            HirExprKind::Pipe { left, right } => self.infer_pipe(left, right, expr.span.span),
            HirExprKind::Quasiquote { segments } => self.infer_quasiquote(segments),
            HirExprKind::Block(body) => self.infer_branch(body),
        };
        self.recorded_exprs.push((expr.id(), ty.clone()));
        ty
    }

    pub(crate) fn infer_variable(&mut self, name: &str, span: Span) -> Type {
        let Some(ty) = self.lookup(name).map(|binding| binding.ty.clone()) else {
            // `Enum::Variant` 作为值：无载荷变体是常量构造（`Opt::None`）。
            if let Some((enum_name, variant)) = name.rsplit_once("::")
                && let Some(layout) = self.enum_layouts.get(enum_name).cloned()
                && let Some((_, payload)) = layout
                    .variants
                    .iter()
                    .find(|(variant_name, _)| variant_name == variant)
                && payload.is_empty()
            {
                // 类型参数与 const 参数都新铸元变量：无载荷变体的 const 参数
                // 无法从载荷形状解出，保持元变量（后续与期望形状合一）。
                let generics: Vec<Type> = (0..(layout.type_params.len()
                    + layout.const_params.len()))
                    .map(|_| self.hm.fresh_type_var())
                    .collect();
                return Type::Concrete {
                    name: enum_name.to_string(),
                    generics,
                    traits: Vec::new(),
                };
            }
            self.push_hm_error(HmTypeError::UnboundVariable {
                name: name.to_string(),
                span,
            });
            return Type::Unknown;
        };
        self.hm.instantiate_named_binding(name, &ty, span)
    }

    pub(crate) fn infer_if(
        &mut self,
        cond: &HirExpr,
        then_branch: &HirStmt,
        else_branch: Option<&HirStmt>,
    ) -> Type {
        let cond_ty = self.infer_expr(cond);
        if !is_unknown_like(&cond_ty) && is_covered_type(&cond_ty) {
            self.constrain_subtype(
                cond_ty,
                Type::Bool,
                cond.span.span,
                Some("if 条件必须是 bool".to_string()),
            );
        }
        let mut then_narrowed: Vec<(String, Type)> = Vec::new();
        let mut non_nil_candidates: Vec<String> = Vec::new();
        collect_non_nil_vars(cond, &mut non_nil_candidates);
        for var in non_nil_candidates {
            if !stmt_assigns_var(then_branch, &var)
                && let Some(binding) = self.lookup(&var)
            {
                let resolved = self.hm.subst.apply(&binding.ty);
                if let Some(narrowed) = strip_nil_from_union(&resolved) {
                    then_narrowed.push((var, narrowed));
                }
            }
        }
        let then_ty = if then_narrowed.is_empty() {
            self.infer_branch(then_branch)
        } else {
            self.push_scope();
            for (var, ty) in then_narrowed {
                self.bind_current(
                    var,
                    Binding {
                        mutable: false,
                        ty,
                        callable: None,
                    },
                );
            }
            let ty = self.infer_branch(then_branch);
            self.pop_scope();
            ty
        };
        let Some(else_stmt) = else_branch else {
            return if is_unknown_like(&then_ty) {
                Type::Unknown
            } else {
                join_branch_with_nil(then_ty)
            };
        };
        let mut else_narrowed: Vec<(String, Type)> = Vec::new();
        let mut eq_nil_candidates: Vec<String> = Vec::new();
        collect_eq_nil_vars(cond, &mut eq_nil_candidates);
        for var in eq_nil_candidates {
            if !stmt_assigns_var(else_stmt, &var)
                && let Some(binding) = self.lookup(&var)
            {
                let resolved = self.hm.subst.apply(&binding.ty);
                if let Some(narrowed) = strip_nil_from_union(&resolved) {
                    else_narrowed.push((var, narrowed));
                }
            }
        }
        let else_ty = if else_narrowed.is_empty() {
            self.infer_branch(else_stmt)
        } else {
            self.push_scope();
            for (var, ty) in else_narrowed {
                self.bind_current(
                    var,
                    Binding {
                        mutable: false,
                        ty,
                        callable: None,
                    },
                );
            }
            let ty = self.infer_branch(else_stmt);
            self.pop_scope();
            ty
        };
        if is_unknown_like(&then_ty)
            || is_unknown_like(&else_ty)
            || !is_covered_type(&then_ty)
            || !is_covered_type(&else_ty)
        {
            return Type::Unknown;
        }
        // 合并判定与 nil 收窄都在 branch 模块（单一事实源），双向核心复用同一份。
        match decide_branch_join(&then_ty, &else_ty) {
            BranchJoin::Promote(ty) | BranchJoin::Widen(ty) => ty,
            BranchJoin::ConstrainElseToThen => {
                self.constrain_subtype(
                    else_ty,
                    then_ty.clone(),
                    else_stmt.span.span,
                    Some("if 两个分支的类型必须一致".to_string()),
                );
                then_ty
            }
        }
    }

    pub(crate) fn infer_binary(
        &mut self,
        left: &HirExpr,
        op: BinaryOp,
        right: &HirExpr,
        span: Span,
    ) -> Type {
        let left_ty = self.infer_expr(left);
        let right_ty = self.infer_expr(right);
        if op == BinaryOp::Add
            && (matches!(left_ty, Type::String | Type::Bytes)
                || matches!(right_ty, Type::String | Type::Bytes))
            && (matches!(left_ty, Type::Unknown) || matches!(right_ty, Type::Unknown))
        {
            // 旧 HM 口径：算术/拼接的操作数类型未知是**错误**（`known operand
            // types`）。迁移期这里整体静默，导致负例 fixture（lisp.mora 的
            // `"…" + cons 值`）在类型层漏报、以 exit 0 通过。这里只恢复
            // 「字符串/字节串拼接 + 一侧 Unknown」这一条：其余未知组合仍保持静默，
            // 避免对新管线尚未接入返回类型的内建产生误报。
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "known operand types".to_string(),
                got: format!("{} and {}", left_ty.name(), right_ty.name()),
                span: Some(span),
            });
            return Type::Unknown;
        }
        // 旧 HM 口径（根程序）：`string + 具体非字符串类型`（如 `+` 到 cons 值）
        // 是类型错误。这里在「是否 covered」的宽松判断之前先拒绝具体类型；
        // Any / 元变量 / 未知仍保持迁移期静默（旧 HM 允许它们进入数值约束）。
        if op == BinaryOp::Add {
            let left_str = matches!(left_ty, Type::String);
            let right_str = matches!(right_ty, Type::String);
            if left_str != right_str {
                let other = if left_str { &right_ty } else { &left_ty };
                let concrete_mismatch = !is_numeric(other)
                    && !is_meta(other)
                    && !matches!(other, Type::Any)
                    && !is_unknown_like(other);
                if concrete_mismatch {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: "numeric or string type".to_string(),
                        got: format!("{} and {}", left_ty.name(), right_ty.name()),
                        span: Some(span),
                    });
                    return Type::Unknown;
                }
            }
            let left_bytes = matches!(left_ty, Type::Bytes);
            let right_bytes = matches!(right_ty, Type::Bytes);
            if left_bytes != right_bytes {
                let other = if left_bytes { &right_ty } else { &left_ty };
                let concrete_mismatch =
                    !is_meta(other) && !matches!(other, Type::Any) && !is_unknown_like(other);
                if concrete_mismatch {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: "bytes".to_string(),
                        got: format!("{} and {}", left_ty.name(), right_ty.name()),
                        span: Some(span),
                    });
                    return Type::Unknown;
                }
            }
        }
        // 规则入口先于「可约束类型」守卫：Tensor 也有子类型规则（is_covered_type
        // 返回 true），但形状/dtype/device 代数必须先经 tensor_rules 才能得到规则
        // 结论，不能退化成通用数值约束。
        // 顺序与旧 HM 的 apply_binop_types 一致（Tensor → 低位宽标量 → 普通数值）。
        let left_ty = self.hm.subst.apply(&left_ty);
        let right_ty = self.hm.subst.apply(&right_ty);
        if let Some(result) = self.infer_operator_overload(op, &left_ty, &right_ty, span) {
            return result;
        }
        if (is_arithmetic_op(op) || op == BinaryOp::MatMul)
            && (matches!(left_ty, Type::DynTensor) || matches!(right_ty, Type::DynTensor))
        {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "statically unpacked Tensor<D, S, Dev> for arithmetic/'@' (use `unpack ... as x: Tensor<D, S, Dev> in ... end` first)".to_string(),
                got: format!("{} and {}", left_ty.name(), right_ty.name()),
                span: Some(span),
            });
            return Type::Unknown;
        }
        if is_arithmetic_op(op) {
            if let Some(result) = self.infer_tensor_arithmetic(&left_ty, &right_ty, span) {
                return result;
            }
            if let Some(result) = self.infer_scalar_arithmetic(&left_ty, op, &right_ty, span) {
                return result;
            }
        }
        if op == BinaryOp::MatMul {
            return self.infer_matmul(&left_ty, &right_ty, span);
        }
        if is_unknown_like(&left_ty)
            || is_unknown_like(&right_ty)
            || !is_covered_type(&left_ty)
            || !is_covered_type(&right_ty)
        {
            return Type::Unknown;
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
            // 位运算不在本推断器范围内。
            _ => Type::Unknown,
        }
    }

    pub(crate) fn infer_arithmetic(
        &mut self,
        left: Type,
        op: BinaryOp,
        right: Type,
        span: Span,
    ) -> Type {
        // 容器（list）广播规则复用 `typeck::tensor_rules::container`，本处只施加
        // 子类型约束（与旧 HM 在 apply_binop_types 里的约束同一口径）。
        if let Some(broadcast) =
            crate::typeck::rules::tensor::list_binary_broadcast(op, &left, &right)
        {
            if broadcast.constrain_left
                && !self.constrain_subtype(
                    left.clone(),
                    broadcast.result.clone(),
                    span,
                    Some("列表一侧的元素类型必须与结果元素类型相容".to_string()),
                )
            {
                return Type::Unknown;
            }
            if broadcast.constrain_right
                && !self.constrain_subtype(
                    right.clone(),
                    broadcast.result.clone(),
                    span,
                    Some("列表一侧的元素类型必须与结果元素类型相容".to_string()),
                )
            {
                return Type::Unknown;
            }
            let resolved = self.hm.subst.apply(&broadcast.result);
            return if is_covered_type(&resolved) {
                resolved
            } else {
                Type::Unknown
            };
        }
        // 两侧都已定型：按规则直接给出提升结果（与 infer_matmul 的标量路径同口径）。
        // 旧 HM 在这条快路径上同样不产生延迟约束；若这里仍延迟，函数体里的
        // 'x + y'（x / y 均为 int）会把返回元变量留给调用点，函数的 scheme 就带上了
        // 本应早已确定的类型参数（LSP hover 会显示 forall<'t>. ... -> 't）。
        if is_numeric(&left) && is_numeric(&right) {
            return self.hm.subst.apply(&promote_numeric_rule(&left, &right));
        }
        // 'string + string'：拼接结果是 string（旧 HM 的 add 特例），不需要元变量。
        if op == BinaryOp::Add && matches!(left, Type::String) && matches!(right, Type::String) {
            return Type::String;
        }
        if op == BinaryOp::Add && matches!(left, Type::Bytes) && matches!(right, Type::Bytes) {
            return Type::Bytes;
        }
        let result = self.hm.fresh_type_var();
        let constraint = BinaryConstraint {
            left: Box::new(left),
            right: Box::new(right),
            result: Some(Box::new(result.clone())),
            allow_string: matches!(op, BinaryOp::Add),
        };
        self.defer_numeric(SpannedConstraint::new(
            Constraint::Numeric(constraint),
            span,
        ));
        let resolved = self.hm.subst.apply(&result);
        if is_covered_type(&resolved) {
            resolved
        } else {
            Type::Unknown
        }
    }

    /// 应用 tensor_rules 给出的规则结论。
    ///
    /// 规则拥有形状/dtype/device 的判定与诊断文案；本函数只把约束落到替换表并
    /// 用替换表求值结果模板 —— 这是求解器职责，不含任何形状代数。
    pub(crate) fn apply_rule_outcome(&mut self, outcome: RuleOutcome, span: Span) -> Option<Type> {
        match outcome {
            RuleOutcome::StaticallyKnown(ty) => Some(ty),
            RuleOutcome::Constrained(rule) => {
                if !self.apply_tensor_constraints(&rule, span) {
                    return None;
                }
                let resolved = self.hm.subst.apply(&rule.result);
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

    /// 按规则给出的顺序应用约束；失败时用规则自带的诊断文案报告。
    pub(crate) fn apply_tensor_constraints(&mut self, rule: &TensorRule, span: Span) -> bool {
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
                    match solve_spanned(&eq, &self.hm.subst) {
                        Ok(next) => self.hm.subst = next,
                        Err(_) => {
                            self.push_hm_error(violation.into_type_error(span));
                            return false;
                        }
                    }
                }
                RuleConstraint::RejectBoolArithmetic { dtype, context } => {
                    let resolved = self.hm.subst.apply(&dtype);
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

    /// 运算符 trait 重载（P4-1A）：名义类型上的 `impl Add for T` 等。
    ///
    /// 运算 trait 名与方法名与旧 HM 一致；接收者是左操作数、右操作数是唯一实参，
    /// 命中已登记的 trait impl 方法签名时返回其返回类型。未命中返回 None。
    pub(crate) fn infer_operator_overload(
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
        Some(self.apply_method_signature(
            &signature,
            left,
            std::slice::from_ref(right),
            &[span],
            &[],
        ))
    }

    /// 一元运算符 trait 重载（P4-1A）：名义类型上的 `impl Neg for T`。
    ///
    /// 与二元重载同一条查表口径：`trait_impl_methods` 按「trait 链可达、方法名、
    /// 接收者目标键」三项命中；命中后按接收者泛型实参代换返回类型。接收者是
    /// `dyn Trait` 且其 trait 链含该运算 trait 时按动态值处理（返回 any）。
    pub(crate) fn infer_unary_operator_overload(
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
                if self.trait_chain_contains(object_trait, trait_name) {
                    return Some(self.hm.fresh_type_var());
                }
                return None;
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
        Some(self.apply_method_signature(&signature, operand, &[], &[], &[]))
    }

    /// Tensor 逐元素算术（至少一侧是 Tensor）：规则判定 + 约束应用。
    pub(crate) fn infer_tensor_arithmetic(
        &mut self,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Option<Type> {
        if !matches!(left, Type::Tensor { .. }) && !matches!(right, Type::Tensor { .. }) {
            return None;
        }
        // 另一侧结论未知（未覆盖构造）：静默退化，不把迁移期缺口当类型错误。
        if is_unknown_like(left) || is_unknown_like(right) {
            return Some(Type::Unknown);
        }
        Some(
            self.apply_rule_outcome(tensor_rules::tensor_binary_rule(left, right), span)
                .unwrap_or(Type::Unknown),
        )
    }

    /// 低位宽标量算术：只允许 dtype 精确一致（与旧 HM infer_scalar_binary_op 同口径）。
    pub(crate) fn infer_scalar_arithmetic(
        &mut self,
        left: &Type,
        op: BinaryOp,
        right: &Type,
        span: Span,
    ) -> Option<Type> {
        if !matches!(left, Type::Scalar(_)) && !matches!(right, Type::Scalar(_)) {
            return None;
        }
        if is_unknown_like(left) || is_unknown_like(right) {
            return Some(Type::Unknown);
        }
        if let Some(ty) = tensor_rules::binary_numeric_type(op, left, right) {
            return Some(ty);
        }
        // 元变量与标量：按旧 HM 约束为同一 dtype，结果仍是该标量类型。
        if is_meta(left) || is_meta(right) {
            let eq = SpannedConstraint::new(
                Constraint::Eq(Box::new(left.clone()), Box::new(right.clone())),
                span,
            );
            if self.solve(eq) {
                let resolved = self.hm.subst.apply(left);
                return Some(resolved);
            }
            return Some(Type::Unknown);
        }
        self.push_hm_error(HmTypeError::UnificationFailure {
            expected: "matching scalar DType (no implicit cross-precision coercion)".to_string(),
            got: format!("{} and {}", left.name(), right.name()),
            span: Some(span),
        });
        Some(Type::Unknown)
    }

    /// 矩阵缩并 `@`：Tensor 规则 + 旧式 list 矩阵/向量规则。
    pub(crate) fn infer_matmul(&mut self, left: &Type, right: &Type, span: Span) -> Type {
        if is_unknown_like(left) || is_unknown_like(right) {
            // 操作数结论未知（未覆盖构造）：静默退化（旧 HM 的诊断在迁移期会误报）。
            return Type::Unknown;
        }
        if matches!(left, Type::Tensor { .. }) || matches!(right, Type::Tensor { .. }) {
            return match tensor_rules::tensor_matmul_rule(left, right) {
                RuleOutcome::NotApplicable => {
                    if is_open_operand(left) || is_open_operand(right) {
                        self.hm.fresh_type_var()
                    } else {
                        self.push_hm_error(HmTypeError::UnificationFailure {
                            expected: "two Tensor operands for '@' matrix contraction".to_string(),
                            got: format!("{} @ {}", left.name(), right.name()),
                            span: Some(span),
                        });
                        Type::Unknown
                    }
                }
                outcome => self
                    .apply_rule_outcome(outcome, span)
                    .unwrap_or(Type::Unknown),
            };
        }
        if is_open_operand(left) || is_open_operand(right) {
            if let Some((_rank, elem)) = tensor_rules::list_matmul_operand(left)
                .or_else(|| tensor_rules::list_matmul_operand(right))
                && !is_numeric(&elem)
                && !is_open_operand(&elem)
            {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "numeric vector or matrix".to_string(),
                    got: format!("matrix element {}", elem.name()),
                    span: Some(span),
                });
                return Type::Unknown;
            }
            return self.hm.fresh_type_var();
        }
        let (Some((left_rank, left_elem)), Some((right_rank, right_elem))) = (
            tensor_rules::list_matmul_operand(left),
            tensor_rules::list_matmul_operand(right),
        ) else {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "Tensor or list<number> or list<list<number>>".to_string(),
                got: format!("{} @ {}", left.name(), right.name()),
                span: Some(span),
            });
            return Type::Unknown;
        };
        if !is_numeric(&left_elem) && !is_open_operand(&left_elem) {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "numeric elements for '@' matrix multiply".to_string(),
                got: format!("{} and {}", left_elem.name(), right_elem.name()),
                span: Some(span),
            });
            return Type::Unknown;
        }
        if !is_numeric(&right_elem) && !is_open_operand(&right_elem) {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "numeric elements for '@' matrix multiply".to_string(),
                got: format!("{} and {}", left_elem.name(), right_elem.name()),
                span: Some(span),
            });
            return Type::Unknown;
        }
        let scalar = if is_meta(&left_elem) || is_meta(&right_elem) {
            let result = self.hm.fresh_type_var();
            let constraint = BinaryConstraint {
                left: Box::new(left_elem),
                right: Box::new(right_elem),
                result: Some(Box::new(result.clone())),
                allow_string: false,
            };
            self.defer_numeric(SpannedConstraint::new(
                Constraint::Numeric(constraint),
                span,
            ));
            self.hm.subst.apply(&result)
        } else if is_numeric(&left_elem) && is_numeric(&right_elem) {
            self.hm
                .subst
                .apply(&promote_numeric_rule(&left_elem, &right_elem))
        } else {
            Type::Unknown
        };
        match (left_rank, right_rank) {
            (1, 1) => scalar,
            (2, 2) => Type::List(Box::new(Type::List(Box::new(scalar)))),
            (2, 1) | (1, 2) => Type::List(Box::new(scalar)),
            _ => Type::Unknown,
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
                elements.push(self.infer_expr(item));
            }
            // 列表节点自身也要有类型结论（覆盖率门禁要求每个表达式节点有结论）。
            let list_elem = elements
                .split_first()
                .map(|(first_elem, rest)| {
                    rest.iter().fold(first_elem.clone(), |acc, next| {
                        tensor_rules::promote_list_elem(&acc, next)
                    })
                })
                .unwrap_or(Type::Unknown);
            self.recorded_exprs
                .push((first.id(), Type::List(Box::new(list_elem))));
            let axis = args.get(1).map(|arg| {
                let ty = self.infer_expr(arg);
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
                    let ty = self.infer_expr(expr);
                    let resolved = self.hm.subst.apply(&ty);
                    method_args.push(self.tensor_method_arg(expr, resolved, &HashSet::new()));
                }
            } else {
                for arg in args {
                    let _ = self.infer_expr(arg);
                }
                for (_, arg) in named_args {
                    let _ = self.infer_expr(arg);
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
            return Some(Type::Unknown);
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
                        let ty = self.infer_expr(expr);
                        let resolved = self.hm.subst.apply(&ty);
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
                    let _ = self.infer_expr(arg);
                }
                for (_, arg) in named_args {
                    let _ = self.infer_expr(arg);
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
            return Some(Type::Unknown);
        }
        for arg in args {
            let ty = self.infer_expr(arg);
            let resolved = self.hm.subst.apply(&ty);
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
            let ty = self.infer_expr(arg);
            let resolved = self.hm.subst.apply(&ty);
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
            let resolved = self.hm.subst.apply(&first_arg.ty);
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
            let resolved = self.hm.subst.apply(&first_arg.ty);
            if is_meta(&resolved) {
                let _ = self.constrain_subtype(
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
        let Some(ty) = tensor_rules::tensor_assoc_type(name, &positional, &named, &mut self.hm)
        else {
            // 规则不接单（动态尺寸的 eye/arange、cat 的列表主路径等）：实参里的
            // 尺寸/形状不是静态值，规则层无法判定；给保守结果且不在类型层报错。
            return Some(match name {
                "devices" => Type::List(Box::new(Type::String)),
                "device_info" => Type::Dict(Box::new(Type::String), Box::new(Type::String)),
                _ => {
                    let dtype = self.hm.fresh_type_var();
                    let device = DeviceType::Var(self.hm.fresh_type_var_id());
                    Type::Tensor {
                        dtype: Box::new(dtype),
                        shape: ShapeType::Unranked(None),
                        device,
                    }
                }
            });
        };
        let resolved = self.hm.subst.apply(&ty);
        Some(if is_rule_result_usable(&resolved) {
            resolved
        } else {
            Type::Unknown
        })
    }

    /// == / !=：返回 bool，并对两侧产生旧 HM 同口径的约束。
    pub(crate) fn infer_equality(&mut self, left: Type, right: Type, span: Span) -> Type {
        // 判定规则在 branch 模块（单一事实源），双向核心复用同一份。
        match decide_equality(&left, &right) {
            EqualityRule::Numeric => {
                let constraint = BinaryConstraint {
                    left: Box::new(left),
                    right: Box::new(right),
                    result: None,
                    allow_string: false,
                };
                self.defer_numeric(SpannedConstraint::new(
                    Constraint::Numeric(constraint),
                    span,
                ));
                Type::Bool
            }
            EqualityRule::Dynamic => Type::Bool,
            EqualityRule::Unify => {
                if self.solve(SpannedConstraint::new(
                    Constraint::Eq(Box::new(left), Box::new(right)),
                    span,
                )) {
                    Type::Bool
                } else {
                    Type::Unknown
                }
            }
            EqualityRule::Incompatible => {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: left.name(),
                    got: right.name(),
                    span: Some(span),
                });
                Type::Unknown
            }
        }
    }

    /// < / <= / > / >=：返回 bool，规则与旧 HM 一致。
    pub(crate) fn infer_ordering(&mut self, left: Type, right: Type, span: Span) -> Type {
        let scalar = matches!(&left, Type::Scalar(_)) || matches!(&right, Type::Scalar(_));
        if scalar {
            let constraint = BinaryConstraint {
                left: Box::new(left),
                right: Box::new(right),
                result: None,
                allow_string: true,
            };
            self.defer_numeric(SpannedConstraint::new(
                Constraint::Numeric(constraint),
                span,
            ));
            return Type::Bool;
        }
        if !left.compatible_with(&right) {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: left.name(),
                got: right.name(),
                span: Some(span),
            });
            return Type::Unknown;
        }
        if is_numeric(&left) && is_numeric(&right) {
            return Type::Bool;
        }
        if is_meta(&left) || is_meta(&right) {
            let constraint = BinaryConstraint {
                left: Box::new(left),
                right: Box::new(right),
                result: None,
                allow_string: true,
            };
            self.defer_numeric(SpannedConstraint::new(
                Constraint::Numeric(constraint),
                span,
            ));
            return Type::Bool;
        }
        if self.solve(SpannedConstraint::new(
            Constraint::Eq(Box::new(left), Box::new(right)),
            span,
        )) {
            Type::Bool
        } else {
            Type::Unknown
        }
    }

    /// `and` / `or`：两侧都约束为 bool，结果 bool（与旧 HM 的 ApplyLogic 同向）。
    pub(crate) fn infer_logic(&mut self, left: &HirExpr, right: &HirExpr) -> Type {
        for operand in [left, right] {
            let ty = self.infer_expr(operand);
            if is_unknown_like(&ty) || !is_covered_type(&ty) {
                continue;
            }
            let _ = self.constrain_subtype(
                ty,
                Type::Bool,
                operand.span.span,
                Some("逻辑运算的操作数必须是 bool".to_string()),
            );
        }
        Type::Bool
    }

    // ------------------------------------------------------------------
    // 构造族 6：剩余表达式构造
    // ------------------------------------------------------------------

    /// `match` 表达式：推断 scrutinee，逐臂绑定模式变量、检查守卫、推断臂体，
    /// 最后合并臂结果类型。
    ///
    /// 模式绑定统一用 fresh 元变量：模式载荷类型需要名义/枚举推断面，本构造族
    /// 只保证绑定名可见（否则臂体会被误报未绑定）。任一臂未覆盖（Tensor/名义/
    /// 箭头等）时整体返回 Unknown，不做猜测。
    pub(crate) fn infer_match(&mut self, scrutinee: &HirExpr, arms: &[HirMatchArm]) -> Type {
        let scrutinee_ty = self.infer_expr(scrutinee);
        let scrutinee_ty = self.hm.subst.apply(&scrutinee_ty);
        let mut arm_types: Vec<(Type, Span)> = Vec::with_capacity(arms.len());
        for arm in arms {
            // 枚举变体模式的载荷元数必须与枚举声明一致（与构造侧共用同一份变体布局）。
            self.check_match_pattern_arity(&arm.pattern, &scrutinee_ty, scrutinee.span.span);
            self.push_scope();
            self.bind_pattern(&arm.pattern, Some(&scrutinee_ty));
            if let Some(guard) = &arm.guard {
                let guard_ty = self.infer_expr(guard);
                if !is_unknown_like(&guard_ty) && is_covered_type(&guard_ty) {
                    let _ = self.constrain_subtype(
                        guard_ty,
                        Type::Bool,
                        guard.span.span,
                        Some("match 守卫必须是 bool".to_string()),
                    );
                }
            }
            let arm_ty = self.infer_branch(&arm.body);
            self.pop_scope();
            arm_types.push((arm_ty, arm.body.span.span));
        }
        let mut merged: Option<Type> = None;
        let mut has_unknown_arm = false;
        for (arm_ty, span) in arm_types {
            if is_unknown_like(&arm_ty) || !is_covered_type(&arm_ty) {
                has_unknown_arm = true;
                continue;
            }
            merged = Some(match merged {
                None => arm_ty,
                Some(previous) => self.merge_match_arm(previous, arm_ty, span),
            });
        }
        let exhaustive = self.match_is_exhaustive(&scrutinee_ty, arms);
        if !exhaustive && Self::match_scrutinee_is_static(&scrutinee_ty) {
            self.push_hm_error(HmTypeError::NonExhaustiveMatch {
                span: Some(scrutinee.span.span),
            });
            return Type::Unknown;
        }
        if has_unknown_arm {
            return Type::Unknown;
        }
        match merged {
            Some(ty) if exhaustive => ty,
            Some(ty) => {
                if matches!(&ty, Type::Union(members) if members.contains(&Type::Nil)) {
                    ty
                } else {
                    Type::Union(vec![ty, Type::Nil])
                }
            }
            None => Type::Nil,
        }
    }

    /// 合并一个 match 臂的结果类型（与旧 HM 的 merge_arm_result_type 同向）。
    ///
    /// 调用方保证两个类型都可判定；数值提升与单向子类型规则直接复刻旧实现，
    /// 其余情形用 Subtype 约束统一。
    pub(crate) fn merge_match_arm(&mut self, previous: Type, arm_ty: Type, span: Span) -> Type {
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
        let _ = self.constrain_subtype(
            arm_ty,
            previous.clone(),
            span,
            Some("match 各分支的类型必须一致".to_string()),
        );
        previous
    }

    /// list 字面量：元素类型收敛为一个 HM 类型后包成 `list<T>`。
    pub(crate) fn infer_list(&mut self, items: &[HirExpr]) -> Type {
        let (element, mismatch) = self.infer_homogeneous_elements(items.iter());
        if let Some(mismatch) = mismatch {
            // 与旧检查器同口径：`list<T>` 要求单一元素类型，不同质是静态错误。
            self.report_homogeneity_mismatch(mismatch, None);
            return Type::Unknown;
        }
        if is_unknown_like(&element) {
            return Type::Unknown;
        }
        Type::List(Box::new(element))
    }

    /// dict 字面量：键按旧管线口径恒为 string，值类型收敛成一个 HM 类型。
    ///
    /// HIR 把 `{ key: 1 }` 的键翻译成表达式节点（`Variable("key")` 或字符串
    /// 字面量），而旧管线的 witness 直接把键解析成 String。键不按变量求值——
    /// 否则合法程序里的裸标识符键会被误报未绑定——只按同一口径登记 String 结论。
    pub(crate) fn infer_dict(&mut self, entries: &[(HirExpr, HirExpr)]) -> Type {
        for (key, _value) in entries {
            self.record_dict_key(key);
        }
        let (value_ty, mismatch) =
            self.infer_homogeneous_elements(entries.iter().map(|(_, value)| value));
        if let Some(mismatch) = mismatch {
            let index = mismatch.index;
            let key = entries
                .get(index)
                .map(|(key, _)| dict_key_text(key))
                .unwrap_or_else(|| "<key>".to_string());
            self.report_homogeneity_mismatch(mismatch, Some(key));
            return Type::Unknown;
        }
        if is_unknown_like(&value_ty) {
            return Type::Unknown;
        }
        Type::Dict(Box::new(Type::String), Box::new(value_ty))
    }

    /// dict 键节点按字符串键登记结论（键是语法位置，不是求值位置）。
    pub(crate) fn record_dict_key(&mut self, key: &HirExpr) {
        self.recorded_exprs.push((key.id(), Type::String));
    }

    /// tuple 字面量：逐位保留元素类型，不做合并。
    pub(crate) fn infer_tuple(&mut self, items: &[HirExpr]) -> Type {
        Type::Tuple(
            items
                .iter()
                .map(|item| Box::new(self.infer_expr(item)))
                .collect(),
        )
    }

    /// 下标访问 `object[index]`。
    ///
    /// 结论与旧 HM 的 `[]` 调用同向：list 取元素、dict 取可空值、string 取 char、
    /// tuple 常量下标取对应位。Tensor 下标（形状规则）与未知接收者不在本构造族，
    /// 返回 Unknown 且不报错。下标表达式本身要遍历（旧 HM 也会推断 index），
    /// 但不对下标类型加约束（旧 HM 也不加，避免把合法程序的下标误报）。
    pub(crate) fn infer_index(&mut self, object: &HirExpr, index: &HirExpr) -> Type {
        let object_ty = self.infer_expr(object);
        let _ = self.infer_expr(index);
        let resolved = self.hm.subst.apply(&object_ty);
        match &resolved {
            Type::List(element) => (**element).clone(),
            Type::Dict(_, value) => crate::typeck::rules::builtins::dict_index_type(value),
            // 旧 HM 对 string 下标的结论是 char；bytes 下标返回无装箱字节 int (0..=255)。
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

    /// 字段访问 `object.field`。
    ///
    /// 静态已知的 struct 查字段表；静态已知的非 struct 与未知字段直接报错。
    /// `any` / `Unknown` / 类型变量 / trait object 等动态接收者保持运行期解析。
    pub(crate) fn infer_field(
        &mut self,
        field_id: crate::hir::id::NodeIdRef,
        object: &HirExpr,
        field: &str,
    ) -> Type {
        let object_ty = self.infer_expr(object);
        let resolved = self.hm.subst.apply(&object_ty);
        self.record_field_resolution(field_id, &resolved, field);
        // `any` 接收者是动态值：字段访问结论同样是动态值（与 `resolve_method`
        // 对 any 接收者返回 any 同口径）。退化成 Unknown 会让 `req.method + "…"`
        // 这类「动态值参与字符串拼接」的合法写法触发「操作数类型未知」误报
        // （std/trace 的 HTTP 中间件即此形态）。
        if matches!(resolved, Type::Any) {
            return Type::Any;
        }
        // 模块对象上的字段访问：未知名字在编译期报「未知字段 + 可用方法名」。
        // 旧 HM 的报错文案与 `methods_of(module)` 必须是同一份清单（d175）。
        if let Some(names) = crate::typeck::methods::module_method_names_for(&resolved) {
            if names.contains(&field) {
                // 模块常量（无参方法组，如 math.PI）给出声明的返回类型；
                // 方法名当值取用时方法束形态未建模，无法给出结论，保持 Unknown。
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
                    return self.hm.subst.apply(&signature.return_type);
                }
                return Type::Unknown;
            }
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "known field or method on module".to_string(),
                got: format!("unknown field '.{field}'; available: {}", names.join(", ")),
                span: Some(object.span.span),
            });
            return Type::Unknown;
        }
        // `d.count`：非方法名的字段式访问取 dict 值类型（旧 HM dict_field_type）。
        if let Type::Dict(_key, value) = &resolved {
            if crate::typeck::builtin_methods::builtin_method_names(&resolved).contains(&field) {
                return Type::Unknown;
            }
            return (**value).clone();
        }
        let Type::Concrete { name, .. } = &resolved else {
            if !Self::field_receiver_is_dynamic(&resolved) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "struct or dynamic receiver".to_string(),
                    got: format!("field '.{field}' on {}", resolved.name()),
                    span: Some(object.span.span),
                });
            }
            return Type::Unknown;
        };
        let Some(layout) = self.struct_layouts.get(name).cloned() else {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("struct type with field '.{field}'"),
                got: format!("non-struct type '{name}'"),
                span: Some(object.span.span),
            });
            return Type::Unknown;
        };
        let Some(field_ty) = layout.fields.get(field) else {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("known field on struct '{name}'"),
                got: format!("unknown field '.{field}'"),
                span: Some(object.span.span),
            });
            return Type::Unknown;
        };
        let Type::Concrete { generics, .. } = &resolved else {
            return Type::Unknown;
        };
        let mapping = self.ordered_generic_mapping(
            &layout.param_kinds,
            &layout.type_params,
            &layout.const_params,
            generics,
        );
        let substituted = substitute_type_params(field_ty, &mapping);
        let applied = self.hm.subst.apply(&substituted);
        if is_unknown_like(&applied) {
            Type::Unknown
        } else {
            applied
        }
    }

    // ------------------------------------------------------------------
    // 构造族 4：方法调用分派 / 闭包
    // ------------------------------------------------------------------
}
