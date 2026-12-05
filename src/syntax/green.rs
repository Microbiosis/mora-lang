//! 不可变绿树（Green tree）：只存结构与长度，不存父指针，可跨子树共享。

use std::sync::Arc;

use crate::common::diagnostic::{Diagnostic, Severity};
use crate::common::ids::SourceId;
use crate::common::span::SourceSpan;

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
    source_id: SourceId,
    message: Option<String>,
}

impl GreenNode {
    pub fn new(kind: SyntaxKind, children: Vec<GreenChild>) -> Self {
        let text_len = children.iter().map(GreenChild::text_len).sum();
        Self {
            kind,
            text_len,
            children,
            source_id: SourceId::new(0),
            message: None,
        }
    }

    pub(crate) fn with_source_id(mut self, source_id: SourceId) -> Self {
        self.source_id = source_id;
        self
    }

    pub(crate) fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// The source identity shared by this tree and its HIR/diagnostic consumers.
    pub fn source_id(&self) -> SourceId {
        self.source_id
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

    /// Whether this subtree contains parser recovery or an invalid token.
    pub fn has_error_node(&self) -> bool {
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.kind == SyntaxKind::ErrorNode {
                return true;
            }
            for child in &node.children {
                match child {
                    GreenChild::Token(token) if token.kind() == SyntaxKind::Error => return true,
                    GreenChild::Node(child) => stack.push(child),
                    _ => {}
                }
            }
        }
        false
    }

    /// Returns source-aware diagnostics for recovery nodes and invalid tokens.
    ///
    /// Offsets are relative to this green node. The traversal is iterative so
    /// deeply nested user input cannot overflow the call stack.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        let mut stack = vec![(self, 0usize, 0usize, 0usize)];
        while let Some((node, base, next_child, child_offset)) = stack.pop() {
            if node.kind == SyntaxKind::ErrorNode {
                diagnostics.push(Diagnostic::new(
                    "E1001",
                    Severity::Error,
                    node.message.as_deref().unwrap_or("unexpected token in CST"),
                    SourceSpan::new(self.source_id, base, base + node.text_len as usize),
                ));
                continue;
            }
            let Some(child) = node.children.get(next_child) else {
                continue;
            };
            let child_start = child_offset;
            let next_offset = child_start + child.text_len() as usize;
            stack.push((node, base, next_child + 1, next_offset));
            match child {
                GreenChild::Token(token) => {
                    if token.kind() == SyntaxKind::Error {
                        diagnostics.push(Diagnostic::new(
                            "E1001",
                            Severity::Error,
                            "invalid token",
                            SourceSpan::new(self.source_id, child_start, next_offset),
                        ));
                    }
                }
                GreenChild::Node(child) => {
                    stack.push((child, child_start, 0, child_start));
                }
            }
        }
        diagnostics
    }

    /// Alias for [`GreenNode::to_text`] used by CST consumers.
    pub fn text(&self) -> String {
        self.to_text()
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
    stack: Vec<(SyntaxKind, Vec<GreenChild>, Option<String>)>,
    finished: Option<GreenNode>,
    source_id: SourceId,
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
            source_id: SourceId::new(0),
        }
    }

    pub(crate) fn with_source_id(mut self, source_id: SourceId) -> Self {
        self.source_id = source_id;
        self
    }

    pub fn start_node(&mut self, kind: SyntaxKind) {
        self.stack.push((kind, Vec::new(), None));
    }

    pub(crate) fn start_node_with_message(&mut self, kind: SyntaxKind, message: impl Into<String>) {
        self.stack.push((kind, Vec::new(), Some(message.into())));
    }

    pub fn token(&mut self, kind: SyntaxKind, text: &str) {
        let token = GreenChild::Token(GreenToken::new(kind, text));
        match self.stack.last_mut() {
            Some((_, children, _)) => children.push(token),
            None => panic!("GreenNodeBuilder::token called before start_node"),
        }
    }

    pub fn finish_node(&mut self) {
        let (kind, children, message) = self
            .stack
            .pop()
            .expect("GreenNodeBuilder::finish_node without matching start_node");
        let mut node = GreenNode::new(kind, children).with_source_id(self.source_id);
        if let Some(message) = message {
            node = node.with_message(message);
        }
        let node = GreenChild::Node(Arc::new(node));
        match self.stack.last_mut() {
            Some((_, parent_children, _)) => parent_children.push(node),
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
