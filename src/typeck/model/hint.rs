//! TypeHint 的构造、取出与显示。

use std::fmt;

use crate::common::types::TypeHint;

impl TypeHint {
    /// 从 [`crate::common::types::Type`] 构造 `TypeHint`。
    pub fn from_type(ty: crate::common::types::Type) -> Self {
        TypeHint(ty)
    }

    /// 借用内部 [`crate::common::types::Type`]，供 HM 约束求解器消费。
    pub fn to_type(&self) -> &crate::common::types::Type {
        &self.0
    }

    /// 消费并取出内部 [`crate::common::types::Type`]。
    pub fn into_type(self) -> crate::common::types::Type {
        self.0
    }
}

impl fmt::Display for TypeHint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.name())
    }
}

impl From<crate::common::types::Type> for TypeHint {
    fn from(ty: crate::common::types::Type) -> Self {
        TypeHint::from_type(ty)
    }
}

#[cfg(test)]
mod tests {
    use crate::common::types::{Type, TypeHint};

    #[test]
    fn from_type_roundtrip() {
        let ty = Type::Int;
        let hint = TypeHint::from_type(ty.clone());
        assert_eq!(hint.to_type(), &ty);
        assert_eq!(hint.into_type(), ty);
    }

    #[test]
    fn from_impl() {
        let hint: TypeHint = Type::String.into();
        assert_eq!(hint.to_type(), &Type::String);
    }

    #[test]
    fn display_uses_inner_name() {
        let hint = TypeHint::from_type(Type::List(Box::new(Type::Int)));
        assert_eq!(format!("{}", hint), "list<int>");
    }
}
