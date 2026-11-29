//! 内建函数 / 方法 / 模块方法的签名数据（唯一事实源）。
//!
//! 拆分（原 typeck::dispatch 数据迁入，v0.113.0 C2b）：
//! - 本文件：`Signature` 公共类型 + 子模块再导出；
//! - `tables`：内建函数注册表、模块方法组表、按模块名索引的查表；
//! - `methods`：按接收者类型索引的方法签名表与返回类型规则。

use crate::common::types::Type;

mod methods;
mod tables;

pub use methods::{method_arity, method_return_type, method_signature};
pub use tables::{
    RANDOM_METHODS, builtin_signatures, lookup_builtin, module_method_names,
    module_method_signature,
};

///  Function signature used by the builtin registry.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    /// v0.x parameter list as `(name, type)` pairs.
    pub params: Vec<(String, Type)>,
    /// v0.10 raw hint strings (e.g. "T" → number).
    pub raw_params: Vec<Option<String>>,
    pub return_type: Type,
    /// v0.10 raw return hint.
    pub raw_return_type: Option<String>,
    /// 可变参数标志（至少提供 `min_arity` 个参数，余下复用末位参数类型）。
    pub variadic: bool,
    /// 可选最小元数（用于 `range(end)` / `range(start, end, step)` 等可选参数函数）。
    pub min_arity: Option<usize>,
}

impl Signature {
    /// Build a signature with no raw-hint metadata (used by HM).
    pub fn new(params: Vec<(String, Type)>, return_type: Type) -> Self {
        let raw_params = params.iter().map(|_| None).collect();
        Self {
            params,
            raw_params,
            return_type,
            raw_return_type: None,
            variadic: false,
            min_arity: None,
        }
    }

    /// Fixed maximum arity with optional trailing parameters (`min_arity..=params.len()`).
    pub fn with_min_arity(
        params: Vec<(String, Type)>,
        min_arity: usize,
        return_type: Type,
    ) -> Self {
        let mut sig = Self::new(params, return_type);
        sig.min_arity = Some(min_arity);
        sig
    }

    /// v0.103: 变参签名 —— 末位参数类型可重复（`print(...)`）。
    pub fn variadic(params: Vec<(String, Type)>, return_type: Type) -> Self {
        let mut sig = Self::new(params, return_type);
        sig.variadic = true;
        sig
    }
}

///  Return the canonical builtin registry. This is a flat snapshot;
///  the underlying collection is intentionally immutable from the
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_signature_is_known() {
        let sig = lookup_builtin("print").expect("print should be registered");
        assert_eq!(sig.params.len(), 1);
        assert!(matches!(sig.return_type, Type::Nil));
    }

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
