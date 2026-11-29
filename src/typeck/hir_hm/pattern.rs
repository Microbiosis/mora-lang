//! 模式绑定与 match 匹配元数检查。

use super::*;

impl Inferencer {
    /// 把一个模式的绑定名登记为 fresh 元变量（只保证可见性，载荷类型缺席）。
    pub(crate) fn bind_pattern(&mut self, pattern: &HirPattern) {
        match pattern {
            HirPattern::Wildcard | HirPattern::Literal(_) => {}
            HirPattern::Variable(name) => {
                let ty = self.hm.fresh_type_var();
                self.bind_current(name.clone(), Binding { ty, callable: None });
            }
            HirPattern::Tuple(items) => {
                for item in items {
                    self.bind_pattern(item);
                }
            }
            HirPattern::List { head, tail } => {
                self.bind_pattern(head);
                self.bind_pattern(tail);
            }
            HirPattern::ListVec { elements, rest } => {
                for element in elements {
                    self.bind_pattern(element);
                }
                if let Some(rest) = rest {
                    self.bind_pattern(rest);
                }
            }
            HirPattern::Dict { required, .. } => {
                for (_key, value) in required {
                    self.bind_pattern(value);
                }
            }
            HirPattern::TypeAscription { pattern, .. } => self.bind_pattern(pattern),
            HirPattern::Variant { fields, .. } => {
                for field in fields {
                    self.bind_pattern(field);
                }
            }
            HirPattern::Struct { fields, .. } => {
                for (_name, field) in fields {
                    self.bind_pattern(field);
                }
            }
        }
    }

    /// 枚举变体模式的载荷元数检查。
    ///
    /// 枚举名优先取模式里的显式前缀（`E::A(..)`）；裸变体名（`A(..)`）从
    /// scrutinee 已求解的名义枚举类型反推。scrutinee 不是已知名义枚举时跳过，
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
