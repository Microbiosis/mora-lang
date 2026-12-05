//! 红树（Red tree）：绿树 + 父指针 + 绝对偏移的按需视图。
//!
//! 子节点按需构造，父节点不持有子红节点，因此**不构成引用环**：红树随最后一个句柄释放即整体回收。

use std::sync::Arc;

use crate::common::diagnostic::Diagnostic;
use crate::common::span::SourceSpan;

use super::green::{GreenChild, GreenNode, GreenToken};
use super::kind::SyntaxKind;

/// 一个具体的 token 视图：绿 token + 父节点 + 绝对字节偏移。
pub struct SyntaxToken {
    green: GreenToken,
    parent: Arc<SyntaxNode>,
    offset: u32,
}

impl SyntaxToken {
    pub fn kind(&self) -> SyntaxKind {
        self.green.kind()
    }

    pub fn text(&self) -> &str {
        self.green.text()
    }

    pub fn offset(&self) -> u32 {
        self.offset
    }

    pub fn text_range(&self) -> (u32, u32) {
        (self.offset, self.offset + self.green.text_len())
    }

    pub fn parent(&self) -> &Arc<SyntaxNode> {
        &self.parent
    }
}

impl std::fmt::Debug for SyntaxToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyntaxToken")
            .field("kind", &self.kind())
            .field("offset", &self.offset)
            .field("text", &self.text())
            .finish()
    }
}

/// 一个具体的节点视图：绿节点 + 父节点 + 绝对字节偏移。
pub struct SyntaxNode {
    green: Arc<GreenNode>,
    parent: Option<Arc<SyntaxNode>>,
    offset: u32,
}

impl SyntaxNode {
    /// 以绿树根创建红树根。
    pub fn new_root(green: GreenNode) -> Arc<Self> {
        Arc::new(Self {
            green: Arc::new(green),
            parent: None,
            offset: 0,
        })
    }

    pub fn new_root_arc(green: Arc<GreenNode>) -> Arc<Self> {
        Arc::new(Self {
            green,
            parent: None,
            offset: 0,
        })
    }

    pub fn kind(&self) -> SyntaxKind {
        self.green.kind()
    }

    pub fn offset(&self) -> u32 {
        self.offset
    }

    pub fn text_range(&self) -> (u32, u32) {
        (self.offset, self.offset + self.green.text_len())
    }

    pub fn green(&self) -> &Arc<GreenNode> {
        &self.green
    }

    pub fn parent(&self) -> Option<&Arc<SyntaxNode>> {
        self.parent.as_ref()
    }

    /// 按需构造全部直接子元素（携带正确绝对偏移）。
    pub fn children(&self) -> Vec<SyntaxElement> {
        let mut out = Vec::with_capacity(self.green.children().len());
        let mut offset = self.offset;
        let parent = Arc::new(self.clone_shallow());
        for child in self.green.children() {
            match child {
                GreenChild::Node(node) => {
                    out.push(SyntaxElement::Node(Arc::new(SyntaxNode {
                        green: Arc::clone(node),
                        parent: Some(Arc::clone(&parent)),
                        offset,
                    })));
                }
                GreenChild::Token(token) => {
                    out.push(SyntaxElement::Token(Arc::new(SyntaxToken {
                        green: token.clone(),
                        parent: Arc::clone(&parent),
                        offset,
                    })));
                }
            }
            offset += child.text_len();
        }
        out
    }

    fn clone_shallow(&self) -> Self {
        Self {
            green: Arc::clone(&self.green),
            parent: self.parent.clone(),
            offset: self.offset,
        }
    }

    /// 全部 token（先序、显式栈），供 LSP 与测试按偏移遍历。
    pub fn descendant_tokens(&self) -> Vec<Arc<SyntaxToken>> {
        let mut out = Vec::new();
        let mut stack: Vec<SyntaxElement> =
            vec![SyntaxElement::Node(Arc::new(self.clone_shallow()))];
        while let Some(element) = stack.pop() {
            match element {
                SyntaxElement::Token(t) => out.push(t),
                SyntaxElement::Node(n) => {
                    let mut children = n.children();
                    children.reverse();
                    stack.extend(children);
                }
            }
        }
        out
    }

    /// 本子树完整文本（迭代实现，深层嵌套安全）。
    pub fn to_text(&self) -> String {
        self.green.to_text()
    }

    /// Alias for [`SyntaxNode::to_text`].
    pub fn text(&self) -> String {
        self.to_text()
    }

    /// Whether this subtree contains parser recovery or an invalid token.
    pub fn has_error_node(&self) -> bool {
        self.green.has_error_node()
    }

    /// Returns diagnostics with offsets adjusted to this red node's absolute position.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.green
            .diagnostics()
            .into_iter()
            .map(|mut diagnostic| {
                let span = diagnostic.span;
                diagnostic.span = SourceSpan::new(
                    span.source_id(),
                    self.offset as usize + span.start(),
                    self.offset as usize + span.end(),
                );
                diagnostic
            })
            .collect()
    }
}

impl Clone for SyntaxNode {
    fn clone(&self) -> Self {
        self.clone_shallow()
    }
}

/// 父指针链改为迭代式拆解：逐层递归 drop 会在深嵌套输入上打爆线程栈。
///
/// 绿树一侧（[`GreenNode`](super::green::GreenNode)）已经用显式栈做同样的事，
/// 红树这侧原先漏了：`Option<Arc<SyntaxNode>>` 逐层递归析构，在 3000 层管道
/// 这种深树上会 `fatal runtime error: stack overflow` 直接 abort，而不是返回
/// 「nesting too deep」诊断。
///
/// 这里改成显式 worklist：栈深恒为 1，链长只影响时间不影响栈。
impl Drop for SyntaxNode {
    fn drop(&mut self) {
        let mut pending = match self.parent.take() {
            Some(parent) => vec![parent],
            None => Vec::new(),
        };
        while let Some(node) = pending.pop() {
            // `Arc::into_inner` 失败说明还有别的持有者：只减计数，内层节点不由我们释放。
            let Some(mut owned) = Arc::into_inner(node) else {
                continue;
            };
            if let Some(parent) = owned.parent.take() {
                pending.push(parent);
            }
            // `owned` 在本轮结束时析构：它的 `parent` 已被 take 走（不会再次递归），
            // `green` 是 `Arc<GreenNode>`，其自身析构同样是迭代的。
        }
    }
}

impl std::fmt::Debug for SyntaxNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyntaxNode")
            .field("kind", &self.kind())
            .field("offset", &self.offset)
            .field("len", &self.green.text_len())
            .finish()
    }
}

/// 红树元素：节点或 token。
#[derive(Clone, Debug)]
pub enum SyntaxElement {
    Node(Arc<SyntaxNode>),
    Token(Arc<SyntaxToken>),
}

impl SyntaxElement {
    pub fn kind(&self) -> SyntaxKind {
        match self {
            SyntaxElement::Node(n) => n.kind(),
            SyntaxElement::Token(t) => t.kind(),
        }
    }

    pub fn offset(&self) -> u32 {
        match self {
            SyntaxElement::Node(n) => n.offset(),
            SyntaxElement::Token(t) => t.offset(),
        }
    }

    pub fn text_range(&self) -> (u32, u32) {
        match self {
            SyntaxElement::Node(n) => n.text_range(),
            SyntaxElement::Token(t) => t.text_range(),
        }
    }

    pub fn text(&self) -> String {
        match self {
            SyntaxElement::Node(n) => n.to_text(),
            SyntaxElement::Token(t) => t.text().to_string(),
        }
    }
}
