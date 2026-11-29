//! 节点身份：不可伪造、不可复制的单调分配器。

use std::num::NonZeroU32;

/// 唯一节点身份。字段私有，只能由 `NodeIdGen::alloc` 产出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(NonZeroU32);

impl NodeId {
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// 单调分配器。
///
/// **不属于任何树**：`HirProgram` 无法自行铸造 `NodeId`，分配器由编译单元显式持有并
/// 逐个传给需要新建节点的阶段。因此同一模板可被实例化任意次（借用检查不会与
/// 树内不可变借用冲突），并发 `eval` 之间也不会共享计数器。
#[derive(Debug)]
pub struct NodeIdGen {
    next: u32,
}

impl Default for NodeIdGen {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeIdGen {
    pub fn new() -> Self {
        Self { next: 1 }
    }

    pub fn alloc(&mut self) -> NodeId {
        let raw = self.next;
        self.next = raw.checked_add(1).expect("NodeId space exhausted");
        NodeId(NonZeroU32::new(raw).expect("NodeId starts at 1"))
    }

    /// 已分配数量（诊断用）。
    pub fn allocated(&self) -> u32 {
        self.next - 1
    }
}
