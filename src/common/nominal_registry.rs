//! 名义类型登记表：名字 → 定义，并记录定义来源（模块）。
//!
//! 动机是 `src/typeck/imports.rs` 的现实缺陷：跨模块合并用的是 `HashMap::extend`，
//! 同名 `struct`/`enum` 会被**静默覆盖**——菱形导入下哪个定义胜出取决于合并顺序，
//! 而且没有任何信号告诉调用方发生了冲突。
//!
//! 本表把「定义」与「来源」分开存：插入时同模块重名是**直接错误**（重复声明），
//! 跨模块重名是**冲突记录**（保留先到者，逐条可查）。调用方拿到冲突后自行决定
//! 报错还是放行；表本身不做策略选择，也不丢信息。

use std::collections::HashMap;

/// 一条名义类型冲突：名字 + 先到来源 + 后到来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NominalCollision {
    pub name: String,
    pub first_module: String,
    pub duplicate_module: String,
}

/// 名义类型登记表。
#[derive(Debug)]
pub struct NominalRegistry<T> {
    defs: HashMap<String, T>,
    origins: HashMap<String, String>,
    collisions: Vec<NominalCollision>,
}

impl<T> Default for NominalRegistry<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> NominalRegistry<T> {
    pub fn new() -> Self {
        Self {
            defs: HashMap::new(),
            origins: HashMap::new(),
            collisions: Vec::new(),
        }
    }

    /// 插入一个定义。同一模块内重名返回 `Err`（重复声明），不写入；
    /// 不同模块重名写入冲突记录并保留先到者，返回 `Ok(())`。
    pub fn insert(&mut self, name: String, module: String, def: T) -> Result<(), NominalCollision> {
        match self.origins.get(&name) {
            None => {
                self.origins.insert(name.clone(), module);
                self.defs.insert(name, def);
                Ok(())
            }
            Some(first) if first == &module => Err(NominalCollision {
                name,
                first_module: first.clone(),
                duplicate_module: module,
            }),
            Some(first) => {
                let collision = NominalCollision {
                    name,
                    first_module: first.clone(),
                    duplicate_module: module,
                };
                // 同一冲突可能因菱形导入被多次合并，去重后只保留一条。
                if !self.collisions.contains(&collision) {
                    self.collisions.push(collision);
                }
                Ok(())
            }
        }
    }

    /// 合并另一张表（按对方各定义的来源模块登记），并**携带对方的冲突记录**。
    ///
    /// 携带是必要的：other 可能代表一个模块自身的符号表，它内部已经记录了
    /// 「模块自身声明 vs 其嵌套 import 同名类型」的冲突；若只复制定义与来源，
    /// 这类嵌套冲突会在逐层合并中丢失（历史上确实如此）。
    pub fn merge(&mut self, other: NominalRegistry<T>)
    where
        T: Clone,
    {
        let NominalRegistry {
            defs,
            origins,
            collisions,
        } = other;
        for (name, module) in origins {
            if let Some(def) = defs.get(&name) {
                let _ = self.insert(name, module, def.clone());
            }
        }
        for collision in collisions {
            if !self.collisions.contains(&collision) {
                self.collisions.push(collision);
            }
        }
    }

    /// 按名字迭代全部定义（顺序不保证；调用方只应做按名查找式消费）。
    pub fn iter(&self) -> impl Iterator<Item = (&String, &T)> {
        self.defs.iter()
    }

    pub fn get(&self, name: &str) -> Option<&T> {
        self.defs.get(name)
    }

    pub fn origin_of(&self, name: &str) -> Option<&str> {
        self.origins.get(name).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn collisions(&self) -> &[NominalCollision] {
        &self.collisions
    }
}

impl<T: Clone> Clone for NominalRegistry<T> {
    fn clone(&self) -> Self {
        Self {
            defs: self.defs.clone(),
            origins: self.origins.clone(),
            collisions: self.collisions.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> NominalRegistry<String> {
        NominalRegistry::new()
    }

    #[test]
    fn same_module_redeclaration_is_an_error() {
        let mut table = registry();
        table
            .insert("Point".into(), "std/geo".into(), "first".into())
            .expect("首次插入应成功");
        let error = table
            .insert("Point".into(), "std/geo".into(), "second".into())
            .expect_err("同模块重名必须被拒绝");
        assert_eq!(error.first_module, "std/geo");
        assert_eq!(table.get("Point"), Some(&"first".to_string()));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn cross_module_collision_is_recorded_not_overwritten() {
        let mut table = registry();
        table
            .insert("Point".into(), "std/a".into(), "from-a".into())
            .expect("首次插入");
        table
            .insert("Point".into(), "std/b".into(), "from-b".into())
            .expect("跨模块重名是冲突而非错误");
        assert_eq!(
            table.get("Point"),
            Some(&"from-a".to_string()),
            "先到者保留"
        );
        assert_eq!(table.origin_of("Point"), Some("std/a"));
        assert_eq!(
            table.collisions(),
            &[NominalCollision {
                name: "Point".into(),
                first_module: "std/a".into(),
                duplicate_module: "std/b".into(),
            }]
        );
    }

    #[test]
    fn merge_registers_each_definition_with_its_own_origin() {
        let mut left = registry();
        left.insert("A".into(), "m1".into(), "a".into())
            .expect("insert");
        let mut right = registry();
        right
            .insert("B".into(), "m2".into(), "b".into())
            .expect("insert");
        right
            .insert("A".into(), "m2".into(), "a2".into())
            .expect("insert");
        left.merge(right);
        assert_eq!(left.get("B"), Some(&"b".to_string()));
        assert_eq!(left.origin_of("A"), Some("m1"), "冲突后来源不变");
        assert_eq!(left.collisions().len(), 1);
    }
}
