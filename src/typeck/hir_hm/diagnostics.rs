//! 诊断投影：HM 内部错误对外化、trait 层级/实现完整性/效果契约检查、dyn trait 强制转换校验。

use super::*;

impl Inferencer {
    /// `dyn Trait` 强转校验：值类型必须实现 trait（直接 impl；未登记的 trait 放行）。
    pub(crate) fn validate_dyn_trait_coercion(
        &mut self,
        value_ty: &Type,
        trait_name: &str,
        span: Span,
    ) {
        if !self.hm.trait_defs.contains_key(trait_name) {
            return;
        }
        let resolved = self.hm.subst.apply(value_ty);
        if matches!(
            resolved,
            Type::Error | Type::Any | Type::Unknown | Type::TypeVar(_) | Type::TraitObject { .. }
        ) {
            return;
        }
        let Some(actual_name) = concrete_type_name(&resolved) else {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("type implementing trait '{trait_name}'"),
                got: format!(
                    "'{}' does not implement trait '{trait_name}'",
                    resolved.name()
                ),
                span: Some(span),
            });
            return;
        };
        let implements = self.impl_trait_pairs.iter().any(|(implemented, target)| {
            target.eq_ignore_ascii_case(&actual_name)
                && implemented.eq_ignore_ascii_case(trait_name)
        });
        if !implements {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("type implementing trait '{trait_name}'"),
                got: format!("type '{actual_name}' does not implement trait '{trait_name}'"),
                span: Some(span),
            });
        }
    }

    /// trait 继承图检查：父 trait 链不得成环。
    ///
    /// 环会让 `trait_chain_contains` 的递归永远到不了不动点，必须在推断前拒绝。
    /// 只在已登记 trait 之间检测（父 trait 未登记时跳过，避免对导入投影缺失误报）。
    pub(crate) fn check_trait_hierarchy(&mut self, program: &HirProgram) {
        let mut decl_spans: HashMap<String, Span> = HashMap::new();
        walk_stmts(program, &mut |stmt| {
            if let HirStmtKind::TraitDef { name, .. } = &stmt.kind {
                decl_spans.entry(name.clone()).or_insert(stmt.span.span);
            }
        });
        let mut names: Vec<String> = self.hm.trait_defs.keys().cloned().collect();
        names.sort();
        // 同一个环只报一次：环签名按成员名排序后的拼接去重。
        let mut reported: HashSet<String> = HashSet::new();
        for start in &names {
            let mut stack: Vec<(String, Vec<String>)> = vec![(start.clone(), vec![start.clone()])];
            let mut cycle: Option<Vec<String>> = None;
            while let Some((current, path)) = stack.pop() {
                let Some(def) = self.hm.trait_defs.get(&current) else {
                    continue;
                };
                for parent in &def.parents {
                    if parent.eq_ignore_ascii_case(start) {
                        cycle = Some(path.clone());
                        break;
                    }
                    if path.iter().any(|seen| seen.eq_ignore_ascii_case(parent)) {
                        continue;
                    }
                    let mut next_path = path.clone();
                    next_path.push(parent.clone());
                    stack.push((parent.clone(), next_path));
                }
                if cycle.is_some() {
                    break;
                }
            }
            let Some(mut members) = cycle else {
                continue;
            };
            members.push(start.clone());
            members.sort();
            let key = members.join(" -> ");
            if !reported.insert(key.clone()) {
                continue;
            }
            let span = decl_spans.get(start).copied().unwrap_or_default();
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "acyclic trait supertrait hierarchy".to_string(),
                got: format!("cyclic supertrait chain: {key}"),
                span: Some(span),
            });
        }
    }

    /// impl 完整性检查：`impl Trait for Target` 必须给出 trait 声明的全部
    /// 无默认体方法。
    ///
    /// 只查直接 trait（supertrait 由各自的 impl 负责，与 Rust 的口径一致）；
    /// trait 未登记（导入投影未包含定义）时跳过，避免误报。
    pub(crate) fn check_impl_trait_completeness(&mut self, program: &HirProgram) {
        let mut impl_stmts: Vec<&HirStmt> = Vec::new();
        let mut impl_spans: HashMap<(String, String, String), Span> = HashMap::new();
        walk_stmts(program, &mut |stmt| {
            if matches!(
                &stmt.kind,
                HirStmtKind::ImplDef {
                    trait_name: Some(_),
                    ..
                }
            ) {
                impl_stmts.push(stmt);
                if let HirStmtKind::ImplDef {
                    type_params,
                    const_params,
                    param_kinds,
                    trait_name: Some(trait_name),
                    trait_generics,
                    target_type,
                    target_generics,
                    methods,
                    ..
                } = &stmt.kind
                {
                    let binders = crate::typeck::rules::traits::impl_binders(
                        type_params,
                        const_params,
                        param_kinds,
                    );
                    let impl_key = crate::typeck::rules::traits::impl_key(
                        trait_name,
                        target_type,
                        trait_generics,
                        target_generics,
                        &binders,
                    );
                    for method in methods {
                        impl_spans.insert(
                            (trait_name.clone(), impl_key.clone(), method.name.clone()),
                            stmt.span.span,
                        );
                    }
                }
            }
        });
        for stmt in impl_stmts {
            let HirStmtKind::ImplDef {
                trait_name,
                target_type,
                methods,
                ..
            } = &stmt.kind
            else {
                continue;
            };
            let Some(trait_name) = trait_name else {
                continue;
            };
            let Some(def) = self.hm.trait_defs.get(trait_name) else {
                continue;
            };
            let required: Vec<String> = def
                .methods
                .iter()
                .filter(|method| !method.has_default)
                .map(|method| method.name.clone())
                .collect();
            for method_name in required {
                if methods.iter().any(|method| method.name == method_name) {
                    continue;
                }
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "all required methods of trait '{trait_name}' on '{target_type}'"
                    ),
                    got: format!("missing method '{method_name}'"),
                    span: Some(stmt.span.span),
                });
            }
        }

        let impl_signatures = self.trait_impl_methods.clone();
        for impl_sig in impl_signatures {
            let Some(trait_name) = impl_sig.trait_name.as_deref() else {
                continue;
            };
            let Some(trait_sig) = self
                .trait_method_sigs
                .iter()
                .find(|signature| {
                    signature.trait_name.as_deref() == Some(trait_name)
                        && signature.name == impl_sig.name
                })
                .cloned()
            else {
                continue;
            };
            let span = impl_spans
                .get(&(
                    trait_name.to_string(),
                    impl_sig.impl_key.clone(),
                    impl_sig.name.clone(),
                ))
                .copied();
            if impl_sig.has_self != trait_sig.has_self {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("trait method '{trait_name}::{}' self shape", impl_sig.name),
                    got: "impl method self shape does not match the trait".to_string(),
                    span,
                });
                continue;
            }
            if impl_sig.params.len() != trait_sig.params.len() {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "trait method '{trait_name}::{}' parameter count {}",
                        impl_sig.name,
                        trait_sig.params.len()
                    ),
                    got: format!("impl parameter count {}", impl_sig.params.len()),
                    span,
                });
                continue;
            }
            for (index, (trait_param, impl_param)) in
                trait_sig.params.iter().zip(&impl_sig.params).enumerate()
            {
                let trait_param = Self::instantiate_trait_contract_type(
                    trait_param,
                    trait_name,
                    &trait_sig,
                    &impl_sig.receiver_ty,
                );
                if Self::usable_contract_type(&trait_param) && !trait_param.subtype_of(impl_param) {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!(
                            "trait method '{trait_name}::{}' parameter {} to accept {}",
                            impl_sig.name,
                            index + 1,
                            trait_param.name()
                        ),
                        got: format!("impl parameter is {}", impl_param.name()),
                        span,
                    });
                }
            }
            let trait_ret = Self::instantiate_trait_contract_type(
                &trait_sig.ret,
                trait_name,
                &trait_sig,
                &impl_sig.receiver_ty,
            );
            if Self::usable_contract_type(&trait_ret) && !impl_sig.ret.subtype_of(&trait_ret) {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "trait method '{trait_name}::{}' return type {}",
                        impl_sig.name,
                        trait_ret.name()
                    ),
                    got: format!("impl return type is {}", impl_sig.ret.name()),
                    span,
                });
            }
        }
    }

    /// impl 方法体行必须被 trait 声明的方法效果行接受（旧 HM 对 trait 契约的检查）。
    pub(crate) fn check_impl_trait_effect_contracts(&mut self) {
        let keys: Vec<crate::typeck::rules::traits::MethodEffectKey> = self
            .method_effect_rows
            .keys()
            .filter(|key| {
                matches!(key, crate::typeck::rules::traits::MethodEffectKey::Impl(key) if !key.trait_name.is_empty())
            })
            .cloned()
            .collect();
        let mut errors: Vec<TypeError> = Vec::new();
        for key in keys {
            let crate::typeck::rules::traits::MethodEffectKey::Impl(impl_key) = key else {
                continue;
            };
            let trait_name = &impl_key.trait_name;
            let method = &impl_key.method;
            let Some(def) = self.hm.trait_defs.get(trait_name) else {
                continue;
            };
            let Some(declared) = def
                .methods
                .iter()
                .find(|method_def| method_def.name == *method)
                .and_then(|method_def| method_def.effect_row.clone())
            else {
                continue;
            };
            if declared.is_open() {
                continue;
            }
            let Some(row) =
                self.method_effect_rows
                    .get(&crate::typeck::rules::traits::MethodEffectKey::Impl(
                        impl_key.clone(),
                    ))
            else {
                continue;
            };
            let allowed = declared.labels();
            let forbidden: Vec<&str> = row
                .labels()
                .into_iter()
                .filter(|label| !allowed.contains(label))
                .collect();
            if forbidden.is_empty() {
                continue;
            }
            errors.push(to_external(externalize_hm_error(
                HmTypeError::EffectRowMismatch {
                    expected: format!(
                        "trait '{trait_name}' contract declared effect row `! {declared}`"
                    ),
                    got: format!(
                        "impl method '{method}' body performs forbidden effect(s): {}",
                        forbidden.join(", ")
                    ),
                    span: None,
                },
            )));
        }
        self.errors.extend(errors);
    }

    pub(crate) fn push_hm_error(&mut self, error: HmTypeError) {
        if self.handler_arg_suppression > 0 {
            // handler 体的宽松口径：effect 签名缺失时 `__argN` 未绑定、以及
            // perform 结果未知导致的「已知操作数」诊断按迁移期口径静默。
            if let HmTypeError::UnboundVariable { name, .. } = &error
                && name.starts_with("__arg")
            {
                return;
            }
            if let HmTypeError::UnificationFailure { expected, .. } = &error
                && expected == "known operand types"
            {
                return;
            }
        }
        self.errors.push(to_external(externalize_hm_error(error)));
    }
}

/// HIR 的 [`Span`] 是 0 基行列（与源码字节偏移一致）；对外诊断沿用旧检查器的 1 基口径。
pub(crate) fn external_span(span: Span) -> Span {
    Span::new(span.line + 1, span.column + 1)
}

/// 把一条 HM 诊断里的全部 HIR 位置换算成对外 1 基行列（只改位置，不改语义）。
pub(crate) fn externalize_hm_error(error: HmTypeError) -> HmTypeError {
    use HmTypeError::*;
    match error {
        UnboundVariable { name, span } => UnboundVariable {
            name,
            span: external_span(span),
        },
        DuplicateNominalType {
            kind,
            name,
            first,
            duplicate,
        } => DuplicateNominalType {
            kind,
            name,
            first: first.map(external_span),
            duplicate: duplicate.map(external_span),
        },
        ArityMismatch {
            expected,
            actual,
            span,
        } => ArityMismatch {
            expected,
            actual,
            span: external_span(span),
        },
        NotAClosure { found, span } => NotAClosure {
            found,
            span: external_span(span),
        },
        UnificationFailure {
            expected,
            got,
            span,
        } => UnificationFailure {
            expected,
            got,
            span: span.map(external_span),
        },
        OccursCheck { var, with_ty, span } => OccursCheck {
            var,
            with_ty,
            span: span.map(external_span),
        },
        GeneralizationFailed { reason, span } => GeneralizationFailed {
            reason,
            span: span.map(external_span),
        },
        InvalidLiteral { what, value, span } => InvalidLiteral {
            what,
            value,
            span: span.map(external_span),
        },
        EffectRowMismatch {
            expected,
            got,
            span,
        } => EffectRowMismatch {
            expected,
            got,
            span: span.map(external_span),
        },
        NonExhaustiveMatch { span } => NonExhaustiveMatch {
            span: span.map(external_span),
        },
        DictValueTypeMismatch {
            key,
            expected,
            got,
            span,
        } => DictValueTypeMismatch {
            key,
            expected,
            got,
            span: span.map(external_span),
        },
        ListElementTypeMismatch {
            index,
            expected,
            got,
            span,
        } => ListElementTypeMismatch {
            index,
            expected,
            got,
            span: span.map(external_span),
        },
        UnsatisfiedDimConstraint {
            constraint,
            context,
            span,
        } => UnsatisfiedDimConstraint {
            constraint,
            context,
            span: span.map(external_span),
        },
        WithHint { inner, hint } => WithHint {
            inner: Box::new(externalize_hm_error(*inner)),
            hint,
        },
    }
}
