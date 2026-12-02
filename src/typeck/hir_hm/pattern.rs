//! 模式绑定（沿 scrutinee 类型自顶向下传播载荷/字段类型）与 match 匹配变体/元数检查。

use super::*;

impl Inferencer {
    /// 把一个模式的绑定名登记进当前作用域，并沿 `expected_ty` 传播载荷与字段类型。
    ///
    /// 当 `expected_ty` 缺失、为 `Unknown`/`Error`/`Any` 或未约束元变量时，回退为 fresh
    /// 元变量，保证动态或多态 scrutinee 不产生误报；当 scrutinee 是 `result<T, E>`、
    /// 名义枚举、名义结构体、元组或容器时，模式变量获得精确的静态类型。
    pub(crate) fn bind_pattern(&mut self, pattern: &HirPattern, expected_ty: Option<&Type>) {
        let resolved = expected_ty
            .map(|ty| self.hm.subst.apply(ty))
            .filter(|ty| !is_unknown_like(ty) && !matches!(ty, Type::Any | Type::TypeVar(_)));
        match pattern {
            HirPattern::Wildcard | HirPattern::Literal(_) => {}
            HirPattern::Variable(name) => {
                let ty = match resolved {
                    Some(ty) if is_covered_type(&ty) => ty,
                    _ => self.hm.fresh_type_var(),
                };
                self.bind_current(name.clone(), Binding { ty, callable: None });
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
    pub(crate) fn check_match_pattern_arity(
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
}
