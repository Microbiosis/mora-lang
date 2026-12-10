//! 卫生宏作用域：节点只存一个 `Copy` 句柄，链式结构驻留在共享表里。

use std::num::NonZeroU32;

/// 一个宏展开作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MacroScopeId(NonZeroU32);

impl MacroScopeId {
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// 作用域栈：下标即 `MacroScopeId - 1`，父指针构成作用域链。
#[derive(Debug, Default)]
pub struct MacroScopeTable {
    parents: Vec<Option<MacroScopeId>>,
}

impl MacroScopeTable {
    /// 压入一个新作用域，`parent` 为外层作用域。
    pub fn push(&mut self, parent: Option<MacroScopeId>) -> MacroScopeId {
        self.parents.push(parent);
        let raw = u32::try_from(self.parents.len()).expect("macro scope table overflow");
        MacroScopeId(NonZeroU32::new(raw).expect("scopes are 1-based"))
    }

    /// Push a child of the scope set carried by a call site or template node.
    pub fn push_in(&mut self, parent: MacroScopeSet) -> MacroScopeId {
        self.push(parent.head())
    }

    pub fn parent_of(&self, id: MacroScopeId) -> Option<MacroScopeId> {
        self.parents.get(id.0.get() as usize - 1).copied().flatten()
    }

    pub fn len(&self) -> usize {
        self.parents.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parents.is_empty()
    }

    /// `target` 是否在 `set` 的作用域链上（卫生可见性判定）。
    pub fn chain_contains(&self, set: MacroScopeSet, target: MacroScopeId) -> bool {
        let mut cur = set.head();
        while let Some(id) = cur {
            if id == target {
                return true;
            }
            cur = self.parent_of(id);
        }
        false
    }
}

/// 节点级宏作用域集：`None` 表示源码直写（空集）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MacroScopeSet(Option<MacroScopeId>);

impl MacroScopeSet {
    pub fn empty() -> Self {
        Self(None)
    }

    pub fn from_head(head: MacroScopeId) -> Self {
        Self(Some(head))
    }

    pub fn head(self) -> Option<MacroScopeId> {
        self.0
    }

    pub fn is_empty(self) -> bool {
        self.0.is_none()
    }

    /// 在现有链上再压一层（宏内再展开宏）。
    pub fn extend(self, head: MacroScopeId) -> Self {
        Self(Some(head))
    }
}
