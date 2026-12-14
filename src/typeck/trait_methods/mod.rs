//! trait 方法表：登记 trait 方法签名，并按接收者类型解析动态/静态分派。
//!
//! 纯数据结构：不读环境、不改全局状态。`typeck::core` 在处理 `trait` 声明时填充，
//! 在方法调用处按接收者类型查询。
//!
//! 语义对齐 `src/typeck/hm/stage3c.rs` 与 `src/typeck/hm/mod.rs` 的 trait 方法处理：
//! - 表里只登记**可选返回类型**（`Option<Type>`）；参数表、arity 与 effect row
//!   属于调用方（`impl_methods` 签名）职责，不在本表重复存储。
//! - 源码未写返回类型时登记为 `None`，不再静默降级为动态类型；显式标注的返回类型
//!   （含显式 `-> any` 契约）原样登记为 `Some(ty)`。
//! - `self` 不计入方法参数：HM 通过 `skip(usize::from(has_self))` 去掉接收者，
//!   本表根本没有参数列表，因此也不存在把 `self` 当成形参的路径。
//! - 父 trait 继承链不在本表建模：`register_trait` 只收到单个 trait 自己的方法，
//!   调用方若需要 `dyn Child` 能调到父 trait 方法，应先把父 trait 方法展平后
//!   一并登记（HM 侧用 `collect_trait_chain` 做 BFS）。

use std::collections::HashMap;

use crate::common::types::Type;

/// 单个 trait 的方法登记项。
///
/// 用「返回类型表 + 首次登记顺序」两个字段而不是单个 `HashMap`，是为了让
/// `method_names` 的输出稳定（HashMap 迭代顺序不确定，不适合诊断）。
#[derive(Debug, Default)]
struct TraitMethods {
    /// 方法名 → 可选返回类型（`None` 表示源码省略了返回注解）。
    returns: HashMap<String, Option<Type>>,
    /// 方法名首次登记顺序。
    order: Vec<String>,
}

impl TraitMethods {
    /// 插入或覆盖一个方法：同名方法保留首次登记位置，返回类型后到覆盖。
    fn insert(&mut self, name: String, ret: Option<Type>) {
        if !self.returns.contains_key(&name) {
            self.order.push(name.clone());
        }
        self.returns.insert(name, ret);
    }

    fn get(&self, method: &str) -> Option<&Type> {
        self.returns.get(method)?.as_ref()
    }

    fn names(&self) -> Vec<&str> {
        self.order.iter().map(String::as_str).collect()
    }
}

/// trait 方法登记表。
#[derive(Debug, Default)]
pub struct TraitMethodTable {
    /// trait 名 → 方法登记项。
    traits: HashMap<String, TraitMethods>,
}

impl TraitMethodTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一个 trait 及其方法返回类型（同名 trait 合并方法，后到覆盖先到）。
    ///
    /// 合并规则：已有方法保持首次登记位置，同名方法只更新返回类型，新方法追加到
    /// 末尾；重复登记同一个 trait 不会增加 `trait_count`。
    pub fn register_trait(&mut self, trait_name: &str, methods: Vec<(String, Option<Type>)>) {
        let entry = self.traits.entry(trait_name.to_string()).or_default();
        for (name, ret) in methods {
            entry.insert(name, ret);
        }
    }

    /// 按 trait 名与方法名查返回类型。
    pub fn trait_method(&self, trait_name: &str, method: &str) -> Option<&Type> {
        self.traits.get(trait_name)?.get(method)
    }

    /// 按接收者类型解析方法返回类型；未命中返回 `None`，不猜测。
    ///
    /// 解析优先级按接收者类型分支：
    /// 1. `Type::Trait`（静态 trait 接收者，例如 trait 默认实现体里的 `self`）
    ///    直接按 trait 名查；
    /// 2. `Type::TraitObject`（`dyn Trait`）按 `trait_name` 直接查；
    /// 3. `Type::Concrete { traits, .. }` 按 `traits` 列表顺序找第一个登记了该
    ///    方法的方法表——列表里较早的 trait 命中即停止，后面的同名方法不参与；
    ///    非 trait 条目（`Type::Concrete`、标量等）跳过继续找。
    ///
    /// 其余接收者类型（标量、容器、函数等）返回 `None`。
    pub fn resolve_for_receiver(&self, receiver: &Type, method: &str) -> Option<Type> {
        match receiver {
            Type::Trait { name, .. } => self.trait_method(name, method).cloned(),
            Type::TraitObject { trait_name, .. } => self.trait_method(trait_name, method).cloned(),
            Type::Concrete { traits, .. } => traits.iter().find_map(|trait_ty| {
                let trait_name = match trait_ty {
                    Type::Trait { name, .. } => name,
                    Type::TraitObject { trait_name, .. } => trait_name,
                    _ => return None,
                };
                self.trait_method(trait_name, method).cloned()
            }),
            _ => None,
        }
    }

    /// 列出某个 trait 已登记的方法名（诊断用），按首次登记顺序。
    ///
    /// trait 未登记或没有方法时返回空表。
    pub fn method_names(&self, trait_name: &str) -> Vec<&str> {
        match self.traits.get(trait_name) {
            Some(methods) => methods.names(),
            None => Vec::new(),
        }
    }

    /// 已登记的 trait 数量（按 trait 名去重）。
    pub fn trait_count(&self) -> usize {
        self.traits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.traits.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一条带显式返回类型的方法登记项。
    fn method(name: &str, ret: Type) -> (String, Option<Type>) {
        (name.to_string(), Some(ret))
    }

    /// 构造 `dyn Trait` 接收者。
    fn dyn_trait(name: &str) -> Type {
        Type::TraitObject {
            trait_name: name.to_string(),
            generics: Vec::new(),
        }
    }

    /// 构造静态 trait 接收者。
    fn static_trait(name: &str) -> Type {
        Type::Trait {
            name: name.to_string(),
            generics: Vec::new(),
        }
    }

    /// 构造携带已实现 trait 列表的具体类型接收者。
    fn concrete(name: &str, traits: Vec<Type>) -> Type {
        Type::Concrete {
            name: name.to_string(),
            generics: Vec::new(),
            traits,
        }
    }

    #[test]
    fn resolve_through_trait_object() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![method("label", Type::String)]);
        let receiver = dyn_trait("Named");
        assert_eq!(
            table.resolve_for_receiver(&receiver, "label"),
            Some(Type::String)
        );
        assert_eq!(table.resolve_for_receiver(&receiver, "missing"), None);
    }

    #[test]
    fn resolve_through_static_trait_receiver() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![method("label", Type::String)]);
        let receiver = static_trait("Named");
        assert_eq!(
            table.resolve_for_receiver(&receiver, "label"),
            Some(Type::String)
        );
        assert_eq!(table.resolve_for_receiver(&receiver, "missing"), None);
    }

    #[test]
    fn concrete_resolution_follows_implemented_trait_order() {
        let mut table = TraitMethodTable::new();
        table.register_trait(
            "First",
            vec![
                method("describe", Type::Int),
                method("only_first", Type::Bool),
            ],
        );
        table.register_trait("Second", vec![method("describe", Type::String)]);

        let first_then_second =
            concrete("Point", vec![static_trait("First"), static_trait("Second")]);
        // 两个 trait 都有 describe：列表顺序在前的 First 胜出。
        assert_eq!(
            table.resolve_for_receiver(&first_then_second, "describe"),
            Some(Type::Int)
        );
        // 前一个 trait 没有该方法的继续往后找。
        assert_eq!(
            table.resolve_for_receiver(&first_then_second, "only_first"),
            Some(Type::Bool)
        );

        let second_then_first =
            concrete("Point", vec![static_trait("Second"), static_trait("First")]);
        assert_eq!(
            table.resolve_for_receiver(&second_then_first, "describe"),
            Some(Type::String)
        );
    }

    #[test]
    fn concrete_resolution_accepts_dyn_trait_entries() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![method("label", Type::String)]);
        let receiver = concrete("Point", vec![dyn_trait("Named")]);
        assert_eq!(
            table.resolve_for_receiver(&receiver, "label"),
            Some(Type::String)
        );
    }

    #[test]
    fn concrete_resolution_skips_non_trait_entries() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![method("label", Type::String)]);
        let receiver = concrete(
            "Point",
            vec![
                Type::Concrete {
                    name: "Nested".to_string(),
                    generics: Vec::new(),
                    traits: Vec::new(),
                },
                Type::Int,
                static_trait("Named"),
            ],
        );
        assert_eq!(
            table.resolve_for_receiver(&receiver, "label"),
            Some(Type::String)
        );
    }

    #[test]
    fn unresolved_method_returns_none() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![method("label", Type::String)]);
        assert_eq!(
            table.resolve_for_receiver(&dyn_trait("Named"), "missing"),
            None
        );
        assert_eq!(
            table.resolve_for_receiver(&static_trait("Named"), "missing"),
            None
        );
        assert_eq!(
            table.resolve_for_receiver(&concrete("Point", vec![static_trait("Named")]), "missing"),
            None
        );
    }

    #[test]
    fn unresolved_trait_returns_none() {
        let table = TraitMethodTable::new();
        assert_eq!(
            table.resolve_for_receiver(&dyn_trait("Unknown"), "label"),
            None
        );
        assert_eq!(
            table.resolve_for_receiver(&static_trait("Unknown"), "label"),
            None
        );
        assert_eq!(
            table.resolve_for_receiver(&concrete("Point", vec![static_trait("Unknown")]), "label"),
            None
        );
        assert_eq!(table.trait_method("Unknown", "label"), None);
    }

    #[test]
    fn non_trait_receiver_types_return_none() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![method("label", Type::String)]);
        for receiver in [
            Type::Int,
            Type::String,
            Type::List(Box::new(Type::Int)),
            Type::Nil,
            Type::Bool,
        ] {
            assert_eq!(table.resolve_for_receiver(&receiver, "label"), None);
        }
    }

    #[test]
    fn merged_trait_exposes_methods_from_all_registrations() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![method("label", Type::String)]);
        table.register_trait("Named", vec![method("renamed", Type::Int)]);
        assert_eq!(table.trait_method("Named", "label"), Some(&Type::String));
        assert_eq!(table.trait_method("Named", "renamed"), Some(&Type::Int));
        assert_eq!(table.trait_count(), 1);
        assert_eq!(table.method_names("Named"), vec!["label", "renamed"]);
    }

    #[test]
    fn merge_overrides_duplicate_method_and_keeps_first_position() {
        let mut table = TraitMethodTable::new();
        table.register_trait(
            "Named",
            vec![method("label", Type::String), method("size", Type::Int)],
        );
        table.register_trait(
            "Named",
            vec![method("size", Type::Float), method("extra", Type::Bool)],
        );
        // 后登记覆盖返回类型。
        assert_eq!(table.trait_method("Named", "size"), Some(&Type::Float));
        // 覆盖不改变首次登记位置，新方法追加在末尾。
        assert_eq!(table.method_names("Named"), vec!["label", "size", "extra"]);
    }

    #[test]
    fn method_names_lists_only_the_registered_trait() {
        let mut table = TraitMethodTable::new();
        table.register_trait(
            "Named",
            vec![method("label", Type::String), method("size", Type::Int)],
        );
        table.register_trait("Empty", Vec::new());
        assert_eq!(table.method_names("Named"), vec!["label", "size"]);
        assert!(table.method_names("Empty").is_empty());
        assert!(table.method_names("Missing").is_empty());
    }

    #[test]
    fn trait_count_counts_distinct_trait_names() {
        let mut table = TraitMethodTable::new();
        assert!(table.is_empty());
        assert_eq!(table.trait_count(), 0);
        table.register_trait("Named", vec![method("label", Type::String)]);
        table.register_trait("Named", vec![method("size", Type::Int)]);
        assert_eq!(table.trait_count(), 1);
        assert!(!table.is_empty());
        // 空方法表的 trait 也算一个已登记 trait，与 HM `trait_defs` 的键计数一致。
        table.register_trait("Empty", Vec::new());
        assert_eq!(table.trait_count(), 2);
    }

    #[test]
    fn missing_return_type_is_registered_as_none() {
        let mut table = TraitMethodTable::new();
        table.register_trait("Named", vec![("label".to_string(), None)]);
        assert_eq!(table.method_names("Named"), vec!["label"]);
        assert_eq!(
            table.resolve_for_receiver(&dyn_trait("Named"), "label"),
            None
        );
        assert_eq!(table.trait_method("Named", "label"), None);
    }
}
