//! 节点身份：不可伪造、不可复制的单调分配器。

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};

/// 侧表查询用的非拥有节点身份句柄。
///
/// 字段与构造器都私有：只有本模块的 [`NodeId::as_ref`] 能铸造句柄，crate 内其它
/// 模块（`common` / `typeck` / `lsp` …）都拿不到构造入口，因此无法伪造一个树从未
/// 发放过的节点身份。
///
/// ```compile_fail
/// let forged = mora::hir::NodeIdRef::from_nonzero(std::num::NonZeroU32::new(1).unwrap());
/// ```
///
/// ```compile_fail
/// let forged = mora::hir::NodeIdRef(std::num::NonZeroU32::new(1).unwrap());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeIdRef(NonZeroU32);

impl NodeIdRef {
    fn from_nonzero(raw: NonZeroU32) -> Self {
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// 唯一节点身份。字段私有，只能由 [`NodeIdGen::alloc`] 产出。
///
/// `NodeId` 不实现 `Clone` 或 `Copy`：身份随节点所有权移动，不能通过隐式复制
/// 制造两棵共享身份的树。侧表与只读遍历使用 [`NodeIdRef`] 非拥有句柄。
///
/// ```compile_fail
/// let mut ids = mora::hir::NodeIdGen::new();
/// let id = ids.alloc();
/// let _duplicate = id.clone();
/// ```
#[derive(Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(NonZeroU32);

impl NodeId {
    pub fn get(&self) -> u32 {
        self.0.get()
    }

    /// 获取用于侧表查询的非拥有身份句柄。
    pub fn as_ref(&self) -> NodeIdRef {
        NodeIdRef::from_nonzero(self.0)
    }
}

/// 单调分配器。
///
/// 分配器由编译单元显式持有；身份从进程级单调空间分配，因此不同编译单元与
/// 并发前端任务之间也不会碰撞。每个分配器仍独立记录自己的分配数量。
#[derive(Debug)]
pub struct NodeIdGen {
    allocated: u32,
}

impl Default for NodeIdGen {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeIdGen {
    pub fn new() -> Self {
        Self { allocated: 0 }
    }

    pub fn alloc(&mut self) -> NodeId {
        static NEXT: AtomicU32 = AtomicU32::new(1);

        let raw = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                (current != u32::MAX).then(|| current + 1)
            })
            .expect("NodeId space exhausted");
        self.allocated = self
            .allocated
            .checked_add(1)
            .expect("NodeIdGen allocation count exhausted");
        NodeId(NonZeroU32::new(raw).expect("NodeId starts at 1"))
    }

    /// 已分配数量（诊断用）。
    pub fn allocated(&self) -> u32 {
        self.allocated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_generators_share_one_monotonic_identity_space() {
        let mut first = NodeIdGen::new();
        let mut second = NodeIdGen::new();
        let first_id = first.alloc();
        let second_id = second.alloc();
        assert!(first_id < second_id);
        assert_ne!(first_id.as_ref(), second_id.as_ref());
        assert_eq!(first.allocated(), 1);
        assert_eq!(second.allocated(), 1);
    }
}
