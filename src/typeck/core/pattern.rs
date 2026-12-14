//! 模式绑定（沿 scrutinee 类型自顶向下传播载荷/字段类型）与 match 匹配变体/元数检查。

use super::prelude::*;
use super::*;

impl Checker<'_> {
    /// 把一个模式的绑定名登记进当前作用域，并沿 `expected_ty` 传播载荷与字段类型。
    ///
    /// 当 `expected_ty` 缺失、为 `Unknown`/`Error`/`Any` 或未约束元变量时，回退为 fresh
    /// 元变量，保证动态或多态 scrutinee 不产生误报；当 scrutinee 是 `result<T, E>`、
    /// 名义枚举、名义结构体、元组或容器时，模式变量获得精确的静态类型。
    pub(super) fn bind_pattern(&mut self, pattern: &HirPattern, expected_ty: Option<&Type>) {
        let resolved = expected_ty
            .map(|ty| self.inference.subst.apply(ty))
            .filter(|ty| !is_unknown_like(ty) && !matches!(ty, Type::Any | Type::TypeVar(_)));
        match pattern {
            HirPattern::Wildcard | HirPattern::Literal(_) => {}
            HirPattern::Variable(name) => {
                let ty = match resolved {
                    Some(ty) if is_covered_type(&ty) => ty,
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
            HirPattern::Tuple(items) => {
                let elem_tys = match &resolved {
                    Some(Type::Tuple(tys)) => Some(tys.as_slice()),
                    _ => None,
                };
                for (index, item) in items.iter().enumerate() {
                    self.bind_pattern(item, elem_tys.and_then(|tys| tys.get(index)).map(|v| &**v));
                }
            }
            HirPattern::List { head, tail } => {
                let elem_ty = match &resolved {
                    Some(Type::List(inner)) => Some(inner.as_ref()),
                    _ => None,
                };
                self.bind_pattern(head, elem_ty);
                self.bind_pattern(tail, resolved.as_ref());
            }
            HirPattern::ListVec { elements, rest } => {
                let elem_ty = match &resolved {
                    Some(Type::List(inner)) => Some(inner.as_ref()),
                    _ => None,
                };
                for element in elements {
                    self.bind_pattern(element, elem_ty);
                }
                if let Some(rest) = rest {
                    self.bind_pattern(rest, resolved.as_ref());
                }
            }
            HirPattern::Dict { required, .. } => {
                let val_ty = match &resolved {
                    Some(Type::Dict(_, val)) => Some(val.as_ref()),
                    _ => None,
                };
                for (_key, value) in required {
                    self.bind_pattern(value, val_ty);
                }
            }
            HirPattern::TypeAscription { name, pattern } => {
                let ascribed = Type::from_hint(name);
                let inner_ty = if !is_unknown_like(&ascribed) && !matches!(ascribed, Type::Any) {
                    Some(ascribed)
                } else {
                    resolved
                };
                self.bind_pattern(pattern, inner_ty.as_ref());
            }
            HirPattern::Variant {
                enum_name,
                variant,
                fields,
            } => {
                let payload_tys = self.variant_pattern_payload_types(
                    enum_name.as_deref(),
                    variant,
                    resolved.as_ref(),
                );
                for (index, field) in fields.iter().enumerate() {
                    let field_ty = payload_tys.as_ref().and_then(|tys| tys.get(index));
                    self.bind_pattern(field, field_ty);
                }
            }
            HirPattern::Struct { name, fields, .. } => {
                let field_tys = self.struct_pattern_field_types(name, resolved.as_ref());
                for (field_name, field_pat) in fields {
                    let field_ty = field_tys.as_ref().and_then(|map| map.get(field_name));
                    self.bind_pattern(field_pat, field_ty);
                }
            }
        }
    }

    fn variant_pattern_payload_types(
        &self,
        enum_name: Option<&str>,
        variant: &str,
        scrutinee: Option<&Type>,
    ) -> Option<Vec<Type>> {
        if let Some(Type::Result_(ok_ty, err_ty)) = scrutinee {
            if enum_name.is_none() || enum_name == Some("result") {
                return match variant {
                    "Ok" => Some(vec![(**ok_ty).clone()]),
                    "Err" => Some(vec![(**err_ty).clone()]),
                    _ => None,
                };
            }
            return None;
        }
        let (target_name, generics) = match scrutinee {
            Some(Type::Concrete { name, generics, .. }) => {
                if let Some(explicit) = enum_name
                    && explicit != name
                {
                    return None;
                }
                (name.as_str(), generics.as_slice())
            }
            _ => (enum_name?, &[][..]),
        };
        let layout = self.enum_layouts.get(target_name)?;
        let (_, raw_payloads) = layout
            .variants
            .iter()
            .find(|(candidate, _)| candidate == variant)?;
        if layout.type_params.is_empty() || generics.is_empty() {
            return Some(raw_payloads.clone());
        }
        let mapping: HashMap<String, Type> = layout
            .type_params
            .iter()
            .zip(generics.iter())
            .map(|(param, arg)| (param.clone(), arg.clone()))
            .collect();
        Some(
            raw_payloads
                .iter()
                .map(|ty| substitute_type_params(ty, &mapping))
                .collect(),
        )
    }

    fn struct_pattern_field_types(
        &self,
        struct_name: &str,
        scrutinee: Option<&Type>,
    ) -> Option<HashMap<String, Type>> {
        let layout = self.struct_layouts.get(struct_name)?;
        let generics = match scrutinee {
            Some(Type::Concrete { name, generics, .. }) if name == struct_name => {
                generics.as_slice()
            }
            _ => &[][..],
        };
        if layout.type_params.is_empty() || generics.is_empty() {
            return Some(layout.fields.clone());
        }
        let mapping: HashMap<String, Type> = layout
            .type_params
            .iter()
            .zip(generics.iter())
            .map(|(param, arg)| (param.clone(), arg.clone()))
            .collect();
        Some(
            layout
                .fields
                .iter()
                .map(|(k, v)| (k.clone(), substitute_type_params(v, &mapping)))
                .collect(),
        )
    }

    /// 枚举变体模式的变体名与载荷元数检查（覆盖内建 `result<T, E>` 与用户定义名义枚举）。
    ///
    /// 枚举名优先取模式里的显式前缀（`E::A(..)`）；裸变体名（`A(..)`）从
    /// scrutinee 已求解的 `result<T, E>` 或名义枚举类型反推。scrutinee 开放/未知时跳过，
    /// 保证不误报。
    pub(super) fn check_match_pattern_arity(
        &mut self,
        pattern: &HirPattern,
        scrutinee_ty: &Type,
        span: Span,
    ) {
        let HirPattern::Variant {
            enum_name,
            variant,
            fields,
        } = pattern
        else {
            return;
        };
        if matches!(scrutinee_ty, Type::Result_(_, _)) || enum_name.as_deref() == Some("result") {
            if let Some(explicit) = enum_name
                && explicit != "result"
            {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "result variant pattern ('Ok' or 'Err')".to_string(),
                    got: format!("{explicit}::{variant}"),
                    span: Some(span),
                });
                return;
            }
            if variant != "Ok" && variant != "Err" {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: "result variant 'Ok' or 'Err'".to_string(),
                    got: format!("variant '{variant}'"),
                    span: Some(span),
                });
                return;
            }
            if fields.len() != 1 {
                self.push_hm_error(HmTypeError::ArityMismatch {
                    expected: 1,
                    actual: fields.len(),
                    span,
                });
            }
            return;
        }
        let resolved_name = enum_name.clone().or_else(|| match scrutinee_ty {
            Type::Concrete { name, .. } => Some(name.clone()),
            _ => None,
        });
        let Some(enum_name) = resolved_name else {
            return;
        };
        let Some(layout) = self.enum_layouts.get(&enum_name) else {
            return;
        };
        let Some((_, payload_types)) = layout
            .variants
            .iter()
            .find(|(candidate, _)| candidate == variant)
        else {
            return;
        };
        let expected = payload_types.len();
        if fields.len() == expected {
            return;
        }
        self.push_hm_error(HmTypeError::ArityMismatch {
            expected,
            actual: fields.len(),
            span,
        });
    }

    /// 判断一组臂是否覆盖 scrutinee 的所有可能值。守卫臂不计入覆盖：
    /// 守卫可能为 false，因此不能用它证明穷尽。
    pub(super) fn match_is_exhaustive(&self, scrutinee_ty: &Type, arms: &[HirMatchArm]) -> bool {
        let patterns: Vec<&HirPattern> = arms
            .iter()
            .filter(|arm| arm.guard.is_none())
            .map(|arm| &arm.pattern)
            .collect();
        if patterns
            .iter()
            .any(|pattern| matches!(pattern, HirPattern::Wildcard | HirPattern::Variable(_)))
        {
            return true;
        }
        match scrutinee_ty {
            Type::Bool => {
                let mut saw_true = false;
                let mut saw_false = false;
                for pattern in patterns {
                    match Self::bool_literal(pattern) {
                        Some(true) => saw_true = true,
                        Some(false) => saw_false = true,
                        None => {}
                    }
                }
                saw_true && saw_false
            }
            Type::Nil => patterns.iter().any(|pattern| Self::nil_literal(pattern)),
            Type::Result_(ok, err) => self.result_match_is_exhaustive(&patterns, ok, err),
            Type::Concrete { name, .. } => {
                if let Some(layout) = self.enum_layouts.get(name) {
                    self.enum_match_is_exhaustive(&patterns, name, layout)
                } else {
                    patterns
                        .iter()
                        .any(|pattern| self.pattern_is_exhaustive(pattern, scrutinee_ty))
                }
            }
            Type::Union(members) => members.iter().all(|member| {
                patterns
                    .iter()
                    .any(|pattern| self.pattern_is_exhaustive(pattern, member))
            }),
            _ => patterns
                .iter()
                .any(|pattern| self.pattern_is_exhaustive(pattern, scrutinee_ty)),
        }
    }

    /// scrutinee 类型是否足以静态判定穷尽性。动态类型仍允许非穷尽 match，
    /// 但结果类型必须显式包含 Nil。
    pub(super) fn match_scrutinee_is_static(ty: &Type) -> bool {
        matches!(
            ty,
            Type::Bool
                | Type::Nil
                | Type::Int
                | Type::Float
                | Type::String
                | Type::Bytes
                | Type::Char
                | Type::Scalar(_)
                | Type::Tuple(_)
                | Type::List(_)
                | Type::Dict(_, _)
                | Type::Result_(_, _)
                | Type::Concrete { .. }
                | Type::Union(_)
        )
    }

    fn bool_literal(pattern: &HirPattern) -> Option<bool> {
        match pattern {
            HirPattern::Literal(Literal::Bool(value, _)) => Some(*value),
            HirPattern::TypeAscription { pattern, .. } => Self::bool_literal(pattern),
            _ => None,
        }
    }

    fn nil_literal(pattern: &HirPattern) -> bool {
        match pattern {
            HirPattern::Literal(Literal::Nil(_)) => true,
            HirPattern::TypeAscription { pattern, .. } => Self::nil_literal(pattern),
            _ => false,
        }
    }

    fn variant_parts(pattern: &HirPattern) -> Option<(Option<&str>, &str, &[HirPattern])> {
        match pattern {
            HirPattern::Variant {
                enum_name,
                variant,
                fields,
            } => Some((enum_name.as_deref(), variant.as_str(), fields.as_slice())),
            HirPattern::TypeAscription { pattern, .. } => Self::variant_parts(pattern),
            _ => None,
        }
    }

    fn result_match_is_exhaustive(
        &self,
        patterns: &[&HirPattern],
        ok_ty: &Type,
        err_ty: &Type,
    ) -> bool {
        let mut saw_ok = false;
        let mut saw_err = false;
        for pattern in patterns {
            let Some((enum_name, variant, fields)) = Self::variant_parts(pattern) else {
                continue;
            };
            if enum_name.is_some_and(|name| name != "result") {
                continue;
            }
            match variant {
                "Ok" if fields.len() == 1 && self.pattern_is_exhaustive(&fields[0], ok_ty) => {
                    saw_ok = true;
                }
                "Err" if fields.len() == 1 && self.pattern_is_exhaustive(&fields[0], err_ty) => {
                    saw_err = true;
                }
                _ => {}
            }
        }
        saw_ok && saw_err
    }

    fn enum_match_is_exhaustive(
        &self,
        patterns: &[&HirPattern],
        enum_name: &str,
        layout: &EnumLayout,
    ) -> bool {
        let mut covered = HashSet::new();
        for pattern in patterns {
            let Some((explicit_name, variant, fields)) = Self::variant_parts(pattern) else {
                continue;
            };
            if explicit_name.is_some_and(|name| name != enum_name) {
                continue;
            }
            let Some((_, payloads)) = layout
                .variants
                .iter()
                .find(|(candidate, _)| candidate == variant)
            else {
                continue;
            };
            if fields.len() == payloads.len()
                && fields
                    .iter()
                    .zip(payloads)
                    .all(|(field, payload)| self.pattern_is_exhaustive(field, payload))
            {
                covered.insert(variant.to_string());
            }
        }
        layout
            .variants
            .iter()
            .all(|(variant, _)| covered.contains(variant))
    }

    /// 单个模式是否覆盖 `ty` 的全部值。字面量除 Nil 外都视为不穷尽；
    /// bool 的 true/false 组合由 `match_is_exhaustive` 专门处理。
    pub(super) fn pattern_is_exhaustive(&self, pattern: &HirPattern, ty: &Type) -> bool {
        match (pattern, ty) {
            (HirPattern::Wildcard | HirPattern::Variable(_), _) => true,
            (HirPattern::TypeAscription { pattern, .. }, _) => {
                self.pattern_is_exhaustive(pattern, ty)
            }
            (HirPattern::Literal(Literal::Nil(_)), Type::Nil) => true,
            (HirPattern::Tuple(patterns), Type::Tuple(types)) => {
                patterns.len() == types.len()
                    && patterns
                        .iter()
                        .zip(types)
                        .all(|(pattern, ty)| self.pattern_is_exhaustive(pattern, ty))
            }
            (HirPattern::List { head, tail }, Type::List(elem)) => {
                self.pattern_is_exhaustive(head, elem)
                    && self.pattern_is_exhaustive(tail, &Type::List(elem.clone()))
            }
            (HirPattern::ListVec { elements, rest }, Type::List(elem)) => {
                let elements_cover = elements
                    .iter()
                    .all(|pattern| self.pattern_is_exhaustive(pattern, elem));
                let tail_covers = rest.as_ref().is_some_and(|pattern| {
                    self.pattern_is_exhaustive(pattern, &Type::List(elem.clone()))
                });
                elements_cover && tail_covers
            }
            (HirPattern::Dict { required, rest }, Type::Dict(_, value)) => {
                *rest
                    && required
                        .iter()
                        .all(|(_, pattern)| self.pattern_is_exhaustive(pattern, value))
            }
            (HirPattern::Variant { .. }, _) => match ty {
                Type::Result_(ok, err) => {
                    let Some((enum_name, variant, fields)) = Self::variant_parts(pattern) else {
                        return false;
                    };
                    if enum_name.is_some_and(|name| name != "result") {
                        return false;
                    }
                    match variant {
                        "Ok" => fields.len() == 1 && self.pattern_is_exhaustive(&fields[0], ok),
                        "Err" => fields.len() == 1 && self.pattern_is_exhaustive(&fields[0], err),
                        _ => false,
                    }
                }
                Type::Concrete { name, generics, .. } => {
                    let Some((explicit_name, variant, fields)) = Self::variant_parts(pattern)
                    else {
                        return false;
                    };
                    if explicit_name.is_some_and(|candidate| candidate != name) {
                        return false;
                    }
                    let Some(layout) = self.enum_layouts.get(name) else {
                        return false;
                    };
                    let Some((_, payloads)) = layout
                        .variants
                        .iter()
                        .find(|(candidate, _)| candidate == variant)
                    else {
                        return false;
                    };
                    let mapping: HashMap<String, Type> = layout
                        .type_params
                        .iter()
                        .cloned()
                        .zip(generics.iter().cloned())
                        .collect();
                    fields.len() == payloads.len()
                        && fields.iter().zip(payloads).all(|(field, payload)| {
                            self.pattern_is_exhaustive(
                                field,
                                &substitute_type_params(payload, &mapping),
                            )
                        })
                }
                _ => false,
            },
            (
                HirPattern::Struct { name, fields, rest },
                Type::Concrete {
                    name: ty_name,
                    generics,
                    ..
                },
            ) => {
                if name != ty_name {
                    return false;
                }
                let Some(layout) = self.struct_layouts.get(name) else {
                    return false;
                };
                let mapping: HashMap<String, Type> = layout
                    .type_params
                    .iter()
                    .cloned()
                    .zip(generics.iter().cloned())
                    .collect();
                let declared_fields_cover = *rest
                    || fields.len() == layout.fields.len()
                        && fields
                            .iter()
                            .all(|(field, _)| layout.fields.contains_key(field));
                declared_fields_cover
                    && fields.iter().all(|(field, pattern)| {
                        layout.fields.get(field).is_none_or(|field_ty| {
                            self.pattern_is_exhaustive(
                                pattern,
                                &substitute_type_params(field_ty, &mapping),
                            )
                        })
                    })
            }
            _ => false,
        }
    }
}
