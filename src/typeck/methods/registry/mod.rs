//! Typeck-only builtin method signatures and return-type rules.
//!
//! Neutral builtin metadata and pure module signature tables live in
//! `crate::common::builtins`; this registry keeps only rules that depend on
//! typeck-specific receiver semantics.

mod methods;

pub use methods::{method_arity, method_return_type, method_signature};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::types::Type;

    #[test]
    fn list_map_arity_is_two() {
        // v0.75.16: map 接收闭包参数（receiver + f = 2 参）。
        assert_eq!(
            method_arity(&Type::List(Box::new(Type::Unknown)), "map"),
            Some(2)
        );
    }

    #[test]
    fn unknown_method_returns_none() {
        assert!(method_signature(&Type::String, "no_such_method").is_none());
    }
}
