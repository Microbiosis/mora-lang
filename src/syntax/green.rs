//! 不可变绿树（Green tree）：只存结构与长度，不存父指针，可跨子树共享。

use std::sync::Arc;

use super::kind::SyntaxKind;

/// 一个绿 token：种类 + 原始文本（含 trivia 与错误片段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GreenToken {
    kind: SyntaxKind,
    text: Arc<str>,
}

impl GreenToken {
    pub fn new(kind: SyntaxKind, text: impl Into<Arc<str>>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }

    pub fn kind(&self) -> SyntaxKind {
        self.kind
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn text_len(&self) -> u32 {
        u32::try_from(self.text.len()).unwrap_or(u32::MAX)
    }
}

/// 绿节点的子元素。
#[derive(Debug, Clone)]
pub enum GreenChild {
    Node(Arc<GreenNode>),
    Token(GreenToken),
}

impl GreenChild {
    pub fn text_len(&self) -> u32 {
        match self {
            GreenChild::Node(n) => n.text_len(),
            GreenChild::Token(t) => t.text_len(),
        }
    }
}

/// 不可变绿节点：结构 + 文本长度。
///
/// 不持有父指针，因此可被红树按需共享；子树可整体复用（增量重解析的基础）。
#[derive(Debug)]
pub struct GreenNode {
    kind: SyntaxKind,
    text_len: u32,
    children: Vec<GreenChild>,
}

impl GreenNode {
    pub fn new(kind: SyntaxKind, children: Vec<GreenChild>) -> Self {
        let text_len = children.iter().map(GreenChild::text_len).sum();
        Self {
            kind,
            text_len,
            children,
        }
    }

    pub fn kind(&self) -> SyntaxKind {
        self.kind
    }

    pub fn text_len(&self) -> u32 {
        self.text_len
    }

    pub fn children(&self) -> &[GreenChild] {
        &self.children
    }

    /// 把本子树全部 token 文本按序写入 `out`（显式栈，1 MiB 线程栈安全）。
    pub fn write_text(&self, out: &mut String) {
        let mut stack: Vec<(&GreenNode, usize)> = vec![(self, 0)];
        while let Some((node, idx)) = stack.pop() {
            let Some(child) = node.children.get(idx) else {
                continue;
            };
            stack.push((node, idx + 1));
            match child {
                GreenChild::Token(t) => out.push_str(t.text()),
                GreenChild::Node(n) => stack.push((n, 0)),
            }
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::with_capacity(self.text_len as usize);
        self.write_text(&mut out);
        out
    }
}

/// 深层嵌套析构改为显式栈：避免 1 MiB 线程栈上的递归 drop 溢出。
///
/// 只有 `Arc` 强引用计数降到 1 时才就地拆解，否则只减少计数（子子树可能被共享）。
impl Drop for GreenNode {
    fn drop(&mut self) {
        let mut pending: Vec<Arc<GreenNode>> = Vec::new();
        for child in std::mem::take(&mut self.children) {
            if let GreenChild::Node(node) = child {
                pending.push(node);
            }
        }
        while let Some(node) = pending.pop() {
            let Some(mut owned) = Arc::into_inner(node) else {
                continue;
            };
            for child in std::mem::take(&mut owned.children) {
                if let GreenChild::Node(node) = child {
                    pending.push(node);
                }
            }
        }
    }
}

/// 绿树构建器：按 `start_node` / `token` / `finish_node` 协议构造。
///
/// 必须在 `finish` 时恰好留下一个根节点；未闭合的节点会触发明确 panic（构建器缺陷，
/// 不是用户输入问题）。
pub struct GreenNodeBuilder {
    stack: Vec<(SyntaxKind, Vec<GreenChild>)>,
    finished: Option<GreenNode>,
}

impl Default for GreenNodeBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl GreenNodeBuilder {
    pub fn new() -> Self {
        Self {
            stack: Vec::new(),
            finished: None,
        }
    }

    pub fn start_node(&mut self, kind: SyntaxKind) {
        self.stack.push((kind, Vec::new()));
    }

    pub fn token(&mut self, kind: SyntaxKind, text: &str) {
        let token = GreenChild::Token(GreenToken::new(kind, text));
        match self.stack.last_mut() {
            Some((_, children)) => children.push(token),
            None => panic!("GreenNodeBuilder::token called before start_node"),
        }
    }

    pub fn finish_node(&mut self) {
        let (kind, children) = self
            .stack
            .pop()
            .expect("GreenNodeBuilder::finish_node without matching start_node");
        let node = GreenChild::Node(Arc::new(GreenNode::new(kind, children)));
        match self.stack.last_mut() {
            Some((_, parent_children)) => parent_children.push(node),
            None => {
                let GreenChild::Node(root) = node else {
                    unreachable!()
                };
                self.finished = Some(Arc::into_inner(root).expect("freshly built root is unique"));
            }
        }
    }

    pub fn finish(self) -> GreenNode {
        self.finished
            .expect("GreenNodeBuilder::finish called with an unbalanced tree")
    }
}
