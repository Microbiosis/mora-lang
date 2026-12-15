//! 签名注册与方案：函数/trait/impl 方法签名、泛化与 HM 约束求解、trait 层级与实现完整性检查。

use super::*;

impl Inferencer {
    /// 预扫描登记一个 FnDef 的两阶段签名。
    ///
    /// 第一阶段只做两件事：把量化 scheme 放进词法基作用域（调用点实例化用），
    /// 把未量化工作箭头另存到 `fn_signatures`（体推断用）。体推断结束后的
    /// 第二阶段由 [`Self::refresh_fn_scheme`] 回填。
    pub(crate) fn register_fn_signature(
        &mut self,
        name: &str,
        type_params: &[String],
        param_kinds: &[(String, GenericParamKind)],
        params: &[HirParam],
        return_type: Option<&TypeHint>,
    ) {
        let mut param_types = Vec::with_capacity(params.len());
        let mut checked_params = Vec::with_capacity(params.len());
        for param in params {
            match &param.type_hint {
                Some(hint) if is_covered_type(&self.hm.resolve_type_aliases(hint.to_type())) => {
                    param_types.push(self.hm.resolve_type_aliases(hint.to_type()));
                    checked_params.push(true);
                }
                _ => {
                    param_types.push(self.hm.fresh_type_var());
                    checked_params.push(false);
                }
            }
        }
        let (ret_ty, checked_return) = match return_type {
            Some(hint) if is_covered_type(&self.hm.resolve_type_aliases(hint.to_type())) => {
                (self.hm.resolve_type_aliases(hint.to_type()), true)
            }
            _ => (self.hm.fresh_type_var(), false),
        };
        let required = params
            .iter()
            .filter(|param| param.default.is_none())
            .count();
        // 效果行取不动点推断结果（有注解时即注解声明行）；无条目时为空行。
        let effect_row = self
            .effect_rows
            .get(name)
            .cloned()
            .unwrap_or(EffectRow::Empty);
        let arrow = Type::curried_arrow(&param_types, ret_ty.clone(), &effect_row);
        let mut quantified: Vec<TypeVarId> = type_params
            .iter()
            .map(|param| TypeVarId::Rigid(param.clone()))
            .collect();
        quantified.extend(hm_env::collect_type_vars(&arrow));
        quantified.sort();
        quantified.dedup();
        let scheme = if quantified.is_empty() {
            arrow
        } else {
            Type::ForAll(quantified, Box::new(arrow))
        };
        let callable = Callable {
            arity: params.len(),
            required,
            checked_params,
            checked_return,
        };
        self.fn_signatures.insert(
            name.to_string(),
            FnSignature {
                params: param_types,
                ret: ret_ty,
                type_params: type_params.to_vec(),
                param_kinds: param_kinds.to_vec(),
                effect_row,
                callable: callable.clone(),
            },
        );
        self.bind_base(
            name.to_string(),
            Binding {
                mutable: false,
                ty: scheme,
                callable: Some(callable),
            },
        );
    }

    // ------------------------------------------------------------------
    // 构造族 4：impl/trait 方法签名预扫描
    // ------------------------------------------------------------------

    /// 登记一个 trait 声明的方法签名与纯函数方法表。
    pub(crate) fn register_trait_signatures(&mut self, stmt: &HirStmt) {
        let HirStmtKind::TraitDef {
            name,
            type_params,
            parents,
            methods,
        } = &stmt.kind
        else {
            return;
        };
        // trait 默认体里的 self 是 dyn Trait（与旧 HM infer_trait_def 同口径）。
        let self_ty = Type::TraitObject {
            trait_name: name.clone(),
            generics: type_params
                .iter()
                .map(|param| Type::TypeVar(TypeVarId::Rigid(param.clone())))
                .collect(),
        };
        let mut table_entries: Vec<(String, Option<Type>)> = Vec::with_capacity(methods.len());
        for method in methods {
            let skip = usize::from(method.has_self);
            let mut params = Vec::with_capacity(method.params.len().saturating_sub(skip));
            let mut param_names = Vec::with_capacity(params.capacity());
            let mut work_params = Vec::with_capacity(method.params.len());
            for (index, param) in method.params.iter().enumerate() {
                if index == 0 && method.has_self {
                    work_params.push(self_ty.clone());
                    continue;
                }
                let declared = param
                    .type_hint
                    .as_ref()
                    .map(|hint| HMInference::substitute_self_type(hint.to_type(), &self_ty));
                let dispatch_ty = declared.clone().unwrap_or(Type::Unknown);
                let work_ty = declared.unwrap_or_else(|| self.hm.fresh_type_var());
                params.push(dispatch_ty);
                param_names.push(param.name.clone());
                work_params.push(work_ty);
            }
            let dispatch_ret = method
                .return_type
                .as_ref()
                .map(|hint| HMInference::substitute_self_type(hint.to_type(), &self_ty))
                .unwrap_or(Type::Unknown);
            let work_ret = method
                .return_type
                .as_ref()
                .map(|hint| HMInference::substitute_self_type(hint.to_type(), &self_ty))
                .unwrap_or_else(|| self.hm.fresh_type_var());
            let table_ret = method.return_type.is_some().then(|| dispatch_ret.clone());
            table_entries.push((method.name.clone(), table_ret));
            if method.return_type.is_some() {
                self.recorded_method_returns.push((
                    MethodReturnKey {
                        target: name.clone(),
                        method: method.name.clone(),
                        trait_name: Some(name.clone()),
                        impl_key: format!("trait:{name}"),
                    },
                    dispatch_ret.clone(),
                ));
            }
            self.trait_method_sigs.push(MethodSignature {
                name: method.name.clone(),
                trait_name: Some(name.clone()),
                target_key: name.clone(),
                impl_key: format!("trait:{name}"),
                method_effect_key: Some(
                    crate::typeck::rules::traits::MethodEffectKey::trait_default(
                        name,
                        &method.name,
                    ),
                ),
                receiver_ty: self_ty.clone(),
                target_type_params: type_params.clone(),
                method_type_params: method.type_params.clone(),
                params,
                param_names,
                ret: dispatch_ret,
                has_self: method.has_self,
                work_params,
                work_ret,
            });
        }
        let trait_methods: Vec<crate::typeck::solver::TraitMethodTypeSig> = methods
            .iter()
            .map(|method| {
                let skip = usize::from(method.has_self);
                let params: Vec<(String, Type, bool)> = method
                    .params
                    .iter()
                    .skip(skip)
                    .map(|param| {
                        (
                            param.name.clone(),
                            param
                                .type_hint
                                .as_ref()
                                .map(|hint| {
                                    HMInference::substitute_self_type(hint.to_type(), &self_ty)
                                })
                                .unwrap_or(Type::Unknown),
                            param.default.is_some(),
                        )
                    })
                    .collect();
                let return_type = method
                    .return_type
                    .as_ref()
                    .map(|hint| HMInference::substitute_self_type(hint.to_type(), &self_ty))
                    .unwrap_or(Type::Unknown);
                crate::typeck::solver::TraitMethodTypeSig {
                    name: method.name.clone(),
                    type_params: method.type_params.clone(),
                    params,
                    return_type,
                    has_self: method.has_self,
                    has_default: method.default_body.is_some(),
                    effect_row: method.effect_annotation.clone(),
                }
            })
            .collect();
        self.trait_parents.insert(name.clone(), parents.clone());
        self.hm.trait_defs.insert(
            name.clone(),
            crate::typeck::solver::TraitTypeDef {
                name: name.clone(),
                type_params: type_params.clone(),
                parents: parents.clone(),
                methods: trait_methods,
            },
        );
        self.trait_table.register_trait(name, table_entries);
    }

    pub(super) fn usable_contract_type(ty: &Type) -> bool {
        crate::hir::typed::is_user_presentable(ty)
    }

    /// 把 trait 签名里的 `Self`（预扫描后表现为 TraitObject）替换成具体实现类型。
    fn substitute_trait_self(ty: &Type, trait_name: &str, self_ty: &Type) -> Type {
        match ty {
            Type::TraitObject {
                trait_name: candidate,
                ..
            } if candidate == trait_name => self_ty.clone(),
            Type::List(element) => Type::List(Box::new(Self::substitute_trait_self(
                element, trait_name, self_ty,
            ))),
            Type::Channel(element) => Type::Channel(Box::new(Self::substitute_trait_self(
                element, trait_name, self_ty,
            ))),
            Type::TaskHandle(element) => Type::TaskHandle(Box::new(Self::substitute_trait_self(
                element, trait_name, self_ty,
            ))),
            Type::Dict(key, value) => Type::Dict(
                Box::new(Self::substitute_trait_self(key, trait_name, self_ty)),
                Box::new(Self::substitute_trait_self(value, trait_name, self_ty)),
            ),
            Type::Result_(ok, err) => Type::Result_(
                Box::new(Self::substitute_trait_self(ok, trait_name, self_ty)),
                Box::new(Self::substitute_trait_self(err, trait_name, self_ty)),
            ),
            Type::Tuple(elements) => Type::Tuple(
                elements
                    .iter()
                    .map(|element| {
                        Box::new(Self::substitute_trait_self(element, trait_name, self_ty))
                    })
                    .collect(),
            ),
            Type::Union(members) => Type::Union(
                members
                    .iter()
                    .map(|member| Self::substitute_trait_self(member, trait_name, self_ty))
                    .collect(),
            ),
            Type::Trait { name, generics } => Type::Trait {
                name: name.clone(),
                generics: generics
                    .iter()
                    .map(|generic| Self::substitute_trait_self(generic, trait_name, self_ty))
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
                    .map(|generic| Self::substitute_trait_self(generic, trait_name, self_ty))
                    .collect(),
                traits: traits
                    .iter()
                    .map(|trait_ty| Self::substitute_trait_self(trait_ty, trait_name, self_ty))
                    .collect(),
            },
            Type::TraitObject {
                trait_name: other,
                generics,
            } => Type::TraitObject {
                trait_name: other.clone(),
                generics: generics
                    .iter()
                    .map(|generic| Self::substitute_trait_self(generic, trait_name, self_ty))
                    .collect(),
            },
            Type::Arrow(input, output, row) => Type::Arrow(
                Box::new(Self::substitute_trait_self(input, trait_name, self_ty)),
                Box::new(Self::substitute_trait_self(output, trait_name, self_ty)),
                row.clone(),
            ),
            Type::ForAll(vars, inner) => Type::ForAll(
                vars.clone(),
                Box::new(Self::substitute_trait_self(inner, trait_name, self_ty)),
            ),
            Type::Tensor {
                dtype,
                shape,
                device,
            } => Type::Tensor {
                dtype: Box::new(Self::substitute_trait_self(dtype, trait_name, self_ty)),
                shape: shape.clone(),
                device: device.clone(),
            },
            other => other.clone(),
        }
    }

    pub(super) fn instantiate_trait_contract_type(
        ty: &Type,
        trait_name: &str,
        trait_sig: &MethodSignature,
        self_ty: &Type,
    ) -> Type {
        let replaced = Self::substitute_trait_self(ty, trait_name, self_ty);
        let mapping: HashMap<String, Type> = match self_ty {
            Type::Concrete { generics, .. } => trait_sig
                .target_type_params
                .iter()
                .cloned()
                .zip(generics.iter().cloned())
                .collect(),
            _ => HashMap::new(),
        };
        substitute_type_params(&replaced, &mapping)
    }

    /// 登记一个 impl 声明的方法签名。
    pub(crate) fn register_impl_signatures(&mut self, stmt: &HirStmt) {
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
            return;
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
        // 目标类型的参数名：struct 布局优先，其次 impl 头的类型参数（与 HM 的
        // target_tp 取自 struct_defs / enum_defs，再退回 impl type_params 同向）。
        let target_type_params = self
            .struct_layouts
            .get(target_type)
            .map(|layout| {
                if !layout.param_kinds.is_empty() {
                    layout.param_kinds.iter().map(|(n, _)| n.clone()).collect()
                } else {
                    let mut params = layout.type_params.clone();
                    for param in &layout.const_params {
                        if !params.contains(param) {
                            params.push(param.clone());
                        }
                    }
                    params
                }
            })
            .or_else(|| {
                // 枚举目标的 impl 与 struct 同口径：按声明头顺序参与接收者泛型代换。
                self.enum_layouts.get(target_type).map(|layout| {
                    if !layout.param_kinds.is_empty() {
                        layout.param_kinds.iter().map(|(n, _)| n.clone()).collect()
                    } else {
                        let mut params = layout.type_params.clone();
                        for param in &layout.const_params {
                            if !params.contains(param) {
                                params.push(param.clone());
                            }
                        }
                        params
                    }
                })
            })
            .unwrap_or_else(|| type_params.clone());
        if let Some(trait_name) = trait_name {
            self.impl_trait_pairs
                .push((trait_name.clone(), target_type.clone()));
        }
        for method in methods {
            let duplicate = match trait_name {
                Some(_) => self.trait_impl_methods.iter().any(|existing| {
                    existing.impl_key == impl_identity && existing.name == method.name
                }),
                None => self.inherent_methods.iter().any(|existing| {
                    existing.impl_key == impl_identity && existing.name == method.name
                }),
            };
            if duplicate {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("unique method `{}` on `{target_type}`", method.name),
                    got: "duplicate method declaration".to_string(),
                    span: Some(method.body.span.span),
                });
                continue;
            }
            let trait_sig = trait_name.as_ref().and_then(|trait_name| {
                self.trait_method_sigs
                    .iter()
                    .find(|signature| {
                        signature.trait_name.as_deref() == Some(trait_name.as_str())
                            && signature.name == method.name
                    })
                    .cloned()
            });
            let same_self_shape = trait_sig
                .as_ref()
                .is_none_or(|signature| signature.has_self == method.has_self);
            let skip = usize::from(method.has_self);
            let mut params = Vec::with_capacity(method.params.len().saturating_sub(skip));
            let mut param_names = Vec::with_capacity(params.capacity());
            let mut work_params = Vec::with_capacity(method.params.len());
            for (index, param) in method.params.iter().enumerate() {
                if index == 0 && method.has_self {
                    work_params.push(self_ty.clone());
                    continue;
                }
                let declared = param
                    .type_hint
                    .as_ref()
                    .map(|hint| HMInference::substitute_self_type(hint.to_type(), &self_ty));
                let inherited = if declared.is_none() && same_self_shape {
                    trait_sig.as_ref().and_then(|signature| {
                        let dispatch_index = index.checked_sub(usize::from(method.has_self))?;
                        let dispatch_ty = signature.params.get(dispatch_index)?;
                        if !Self::usable_contract_type(dispatch_ty) {
                            return None;
                        }
                        signature.work_params.get(index).map(|work_ty| {
                            Self::instantiate_trait_contract_type(
                                work_ty,
                                trait_name
                                    .as_deref()
                                    .expect("trait signature implies a trait name"),
                                signature,
                                &self_ty,
                            )
                        })
                    })
                } else {
                    None
                };
                let declared = declared.or(inherited);
                let dispatch_ty = declared.clone().unwrap_or(Type::Unknown);
                let work_ty = declared.unwrap_or_else(|| self.hm.fresh_type_var());
                params.push(dispatch_ty);
                param_names.push(param.name.clone());
                work_params.push(work_ty);
            }
            let explicit_ret = method
                .return_type
                .as_ref()
                .map(|hint| HMInference::substitute_self_type(hint.to_type(), &self_ty));
            let inherited_ret = if explicit_ret.is_none() {
                trait_sig.as_ref().and_then(|signature| {
                    if !Self::usable_contract_type(&signature.ret) {
                        return None;
                    }
                    Some(Self::instantiate_trait_contract_type(
                        &signature.work_ret,
                        trait_name
                            .as_deref()
                            .expect("trait signature implies a trait name"),
                        signature,
                        &self_ty,
                    ))
                })
            } else {
                None
            };
            let declared_ret = explicit_ret.or(inherited_ret);
            if let Some(ret) = &declared_ret {
                self.recorded_method_returns.push((
                    MethodReturnKey {
                        target: target_key.clone(),
                        method: method.name.clone(),
                        trait_name: trait_name.clone(),
                        impl_key: impl_identity.clone(),
                    },
                    ret.clone(),
                ));
            }
            let dispatch_ret = declared_ret.clone().unwrap_or(Type::Unknown);
            let work_ret = declared_ret.unwrap_or_else(|| self.hm.fresh_type_var());
            let mut all_type_params = type_params.clone();
            for param in &method.type_params {
                if !all_type_params.contains(param) {
                    all_type_params.push(param.clone());
                }
            }
            let signature = MethodSignature {
                name: method.name.clone(),
                trait_name: trait_name.clone(),
                target_key: target_key.clone(),
                impl_key: impl_identity.clone(),
                method_effect_key: Some(crate::typeck::rules::traits::MethodEffectKey::Impl(
                    match trait_name {
                        Some(trait_name) => {
                            crate::typeck::rules::traits::ImplMethodKey::trait_impl(
                                trait_name,
                                target_type,
                                &method.name,
                                &impl_identity,
                            )
                        }
                        None => crate::typeck::rules::traits::ImplMethodKey::inherent(
                            target_type,
                            &method.name,
                            &impl_identity,
                        ),
                    },
                )),
                receiver_ty: self_ty.clone(),
                target_type_params: target_type_params.clone(),
                method_type_params: all_type_params,
                params,
                param_names,
                ret: dispatch_ret,
                has_self: method.has_self,
                work_params,
                work_ret,
            };
            if trait_name.is_some() {
                self.trait_impl_methods.push(signature);
            } else {
                self.inherent_methods.push(signature);
            }
        }
    }

    /// 按 (trait, 目标类型键, 方法名) 找已登记的 impl 方法签名。
    pub(crate) fn find_impl_method_signature(
        &self,
        trait_name: Option<&str>,
        target_key: &str,
        impl_key: &str,
        method: &str,
    ) -> Option<MethodSignature> {
        let candidates = if trait_name.is_some() {
            &self.trait_impl_methods
        } else {
            &self.inherent_methods
        };
        candidates
            .iter()
            .find(|signature| {
                signature.name == method
                    && signature.target_key.eq_ignore_ascii_case(target_key)
                    && signature.impl_key == impl_key
                    && signature
                        .trait_name
                        .as_deref()
                        .map(|existing| {
                            trait_name.is_some_and(|wanted| existing.eq_ignore_ascii_case(wanted))
                        })
                        .unwrap_or(trait_name.is_none())
            })
            .cloned()
    }

    /// 回填 impl 方法推断出的返回类型（与旧 HM infer_impl_def 回填口径一致）。
    pub(crate) fn refresh_impl_method_return(
        &mut self,
        trait_name: Option<&str>,
        target_key: &str,
        impl_key: &str,
        method: &str,
        inferred: Type,
    ) {
        let candidates = if trait_name.is_some() {
            &mut self.trait_impl_methods
        } else {
            &mut self.inherent_methods
        };
        for signature in candidates.iter_mut() {
            if signature.name == method
                && signature.target_key.eq_ignore_ascii_case(target_key)
                && signature.impl_key == impl_key
                && signature
                    .trait_name
                    .as_deref()
                    .map(|existing| {
                        trait_name.is_some_and(|wanted| existing.eq_ignore_ascii_case(wanted))
                    })
                    .unwrap_or(trait_name.is_none())
            {
                signature.ret = inferred.clone();
            }
        }
    }

    // ------------------------------------------------------------------
    // 语句
    // ------------------------------------------------------------------

    /// impl 头与目标类型实参里可作值使用的 const 泛型参数名。
    ///
    /// 与旧 HM infer_impl_def 的 active_consts 收集规则同向：先取 impl 头声明的
    /// const 参数，再把目标类型实参中「与 struct 声明 const 参数同名」的刚性变量
    /// 补进来。
    pub(crate) fn collect_active_consts(
        &self,
        const_params: &[String],
        target_type: &str,
        target_generics: &[TypeHint],
    ) -> Vec<String> {
        let mut active: Vec<String> = const_params.to_vec();
        if let Some(layout) = self.struct_layouts.get(target_type) {
            for (index, generic) in target_generics.iter().enumerate() {
                let param_name = if !layout.param_kinds.is_empty() {
                    layout.param_kinds.get(index).map(|(n, _)| n)
                } else {
                    layout.type_params.get(index)
                };
                if let Some(param) = param_name
                    && layout.const_params.contains(param)
                    && let Type::TypeVar(TypeVarId::Rigid(name)) = generic.to_type()
                    && !active.contains(name)
                {
                    active.push(name.clone());
                }
            }
        }
        active
    }

    /// 第二阶段：应用替换 + 重新泛化，回填函数 scheme 与调用契约。
    ///
    /// 重新泛化排除函数自身名字：体的元变量经形参与函数名绑定在看同一环境里，
    /// 若不排除，形参元变量会被当成「环境自由变量」而不量化，多态函数退化成
    /// 单态（例如 `task id(x) return x end` 的两个不同类型调用点会互相约束）。
    pub(crate) fn refresh_fn_scheme(&mut self, name: &str, signature: &FnSignature) -> Type {
        let params: Vec<Type> = signature
            .params
            .iter()
            .map(|param| self.hm.subst.apply(param))
            .collect();
        let ret = self.hm.subst.apply(&signature.ret);
        let arrow = Type::curried_arrow(&params, ret.clone(), &signature.effect_row);
        let free = self.env_free_vars_excluding(Some(name));
        let scheme = quantify_fn_scheme(&arrow, &signature.type_params, &free);
        let quantified: HashSet<TypeVarId> = match &scheme {
            Type::ForAll(vars, _) => vars.iter().cloned().collect(),
            _ => HashSet::new(),
        };
        self.defer_scheme_numerics(name, &quantified);
        let mut callable = signature.callable.clone();
        // 体推断把形参/返回落到了具体类型上之后，调用点就可以按同一口径检查。
        // 仍是自由元变量的位置也打开检查：对它的约束只会绑定一个新的实例变量，
        // 与旧 HM 「每个调用点都对形参施加子类型约束」的行为一致。
        for (index, param) in params.iter().enumerate() {
            if callable.checked_params.get(index).copied().unwrap_or(false) {
                continue;
            }
            if !is_unknown_like(param)
                && is_covered_type(param)
                && let Some(slot) = callable.checked_params.get_mut(index)
            {
                *slot = true;
            }
        }
        if !callable.checked_return && !is_unknown_like(&ret) && is_covered_type(&ret) {
            callable.checked_return = true;
        }
        self.bind_base(
            name.to_string(),
            Binding {
                mutable: false,
                ty: scheme.clone(),
                callable: Some(callable),
            },
        );
        scheme
    }

    /// 对 let 绑定类型做泛化：量化不在当前环境自由变量里的元变量。
    pub(crate) fn generalize_in_env(&self, ty: &Type) -> Type {
        let free = self.env_free_vars();
        generalize(ty, &free)
    }

    pub(crate) fn env_free_vars(&self) -> Vec<TypeVarId> {
        self.env_free_vars_excluding(None)
    }

    /// 当前词法环境里的自由变量；`excluded` 用于函数体结束后的重新泛化，
    /// 把函数自身名字的绑定从环境约束里排除。
    pub(crate) fn env_free_vars_excluding(&self, excluded: Option<&str>) -> Vec<TypeVarId> {
        let mut vars: Vec<TypeVarId> = Vec::new();
        for scope in &self.scopes {
            for (name, binding) in scope {
                if excluded.is_some_and(|excluded| excluded == name.as_str()) {
                    continue;
                }
                let resolved = self.hm.subst.apply(&binding.ty);
                vars.extend(hm_env::collect_type_vars(&resolved));
            }
        }
        vars.sort();
        vars.dedup();
        vars
    }

    /// 延迟一条数值约束（在推断边界统一求解，见 [`Self::flush_numerics`]）。
    pub(crate) fn defer_numeric(&mut self, constraint: SpannedConstraint) {
        self.pending_numerics.push(constraint);
    }

    /// 边界统一求解：先解全部结构性约束，再解已定型的数值约束，最后解带未定
    /// 元变量的数值约束（与旧 HM `solve_constraints` 的三遍口径一致）。
    pub(crate) fn flush_numerics(&mut self) {
        let mut all: Vec<SpannedConstraint> = std::mem::take(&mut self.pending_numerics);
        all.extend(std::mem::take(&mut self.hm.constraints));
        self.solve_constraint_list(all);
    }

    pub(crate) fn solve_constraint_list(&mut self, constraints: Vec<SpannedConstraint>) {
        let mut numerics: Vec<SpannedConstraint> = Vec::new();
        for sc in constraints {
            match &sc.kind {
                Constraint::Numeric(_) => numerics.push(sc),
                _ => match solve_spanned(&sc, &self.hm.subst) {
                    Ok(next) => self.hm.subst = next,
                    Err(error) => self.push_hm_error(error),
                },
            }
        }
        let mut deferred: Vec<SpannedConstraint> = Vec::new();
        for sc in numerics {
            let unbound = match &sc.kind {
                Constraint::Numeric(binary) => {
                    crate::typeck::solver::unify::numeric_has_unbound_meta(binary, &self.hm.subst)
                }
                _ => false,
            };
            if unbound {
                deferred.push(sc);
                continue;
            }
            match solve_spanned(&sc, &self.hm.subst) {
                Ok(next) => self.hm.subst = next,
                Err(error) => self.push_hm_error(error),
            }
        }
        for sc in deferred {
            match solve_spanned(&sc, &self.hm.subst) {
                Ok(next) => self.hm.subst = next,
                Err(error) => self.push_hm_error(error),
            }
        }
    }

    /// 把提到量化变量的数值约束挂到名字上（限定多态），其余立即求解。
    ///
    /// 与旧 HM `generalize_pure_binding` 同一口径：只有被泛化的元变量相关的
    /// 数值约束才延迟到调用点实例化，避免把数值塔多态退化成单态。
    pub(crate) fn defer_scheme_numerics(&mut self, name: &str, quantified: &HashSet<TypeVarId>) {
        // 只有推断元变量可以携带到调用点；刚性泛型参数参与数值运算应就地报错。
        let quantified: HashSet<TypeVarId> = quantified
            .iter()
            .filter(|var| matches!(var, TypeVarId::Meta(_)))
            .cloned()
            .collect();
        let mut pending: Vec<SpannedConstraint> = std::mem::take(&mut self.pending_numerics);
        pending.extend(std::mem::take(&mut self.hm.constraints));
        let mut scheme_constraints: Vec<SpannedConstraint> = Vec::new();
        let mut solve_now: Vec<SpannedConstraint> = Vec::new();
        for mut sc in pending {
            if let Constraint::Numeric(ref mut binary) = sc.kind {
                *binary.left = self.hm.subst.apply(&binary.left);
                *binary.right = self.hm.subst.apply(&binary.right);
                binary.result = binary
                    .result
                    .as_ref()
                    .map(|result| Box::new(self.hm.subst.apply(result)));
            }
            if matches!(sc.kind, Constraint::Numeric(_))
                && crate::typeck::solver::unify::constraint_mentions_any(&sc.kind, &quantified)
            {
                scheme_constraints.push(sc);
            } else {
                solve_now.push(sc);
            }
        }
        if scheme_constraints.is_empty() {
            self.hm.let_schemes.remove(name);
        } else {
            self.hm
                .let_schemes
                .insert(name.to_string(), scheme_constraints);
        }
        self.solve_constraint_list(solve_now);
    }

    /// 求解一条约束；失败时记录诊断并返回 false（调用方据此返回 Unknown，避免级联误报）。
    pub(crate) fn solve(&mut self, constraint: SpannedConstraint) -> bool {
        match solve_spanned(&constraint, &self.hm.subst) {
            Ok(next) => {
                self.hm.subst = next;
                true
            }
            Err(error) => {
                self.push_hm_error(error);
                false
            }
        }
    }

    pub(crate) fn constrain_subtype(
        &mut self,
        sub: Type,
        sup: Type,
        span: Span,
        hint: Option<String>,
    ) -> bool {
        let mut constraint = SpannedConstraint::new(
            Constraint::Subtype {
                sub: Box::new(sub),
                sup: Box::new(sup),
            },
            span,
        );
        if let Some(hint) = hint {
            constraint = constraint.with_hint(hint);
        }
        self.solve(constraint)
    }
}
