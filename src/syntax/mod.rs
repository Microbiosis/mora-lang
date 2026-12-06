//! v0.113.0 Stage C：无损 Red-Green CST（`src/syntax/`）。
//!
//! 当前已落地 **C1 基座**：无损词法（每个源字节恰属一个 token）+ 不可变绿树 + 按需红树视图。
//! 结构化节点（表达式 / 语句 / 类型注解 / 容错恢复）由后续 C2 的容错解析器在同一
//! `GreenNodeBuilder` 协议上填充；本模块的不变量不随结构演进改变：
//!
//! - `parse(src).to_text() == src` 对任意输入成立（含残缺源码）；
//! - 红树不构成引用环，绿子树可被多处共享；
//! - 深层析构与遍历均为显式栈，1 MiB 线程栈安全。

pub mod format;
pub mod green;
pub mod kind;
pub mod lexer;
pub mod parser;
pub mod precheck;
pub mod red;
pub mod reparse;

use std::sync::Arc;

pub use green::{GreenChild, GreenNode, GreenNodeBuilder, GreenToken};
pub use kind::SyntaxKind;
pub use lexer::{
    Lexeme, LexicalError, LosslessLexeme, TokenKind, lex, tokenize, tokenize_with_errors,
};
pub use precheck::precheck_errors;
pub use red::{SyntaxElement, SyntaxNode, SyntaxToken};
pub use reparse::{Reparse, incremental_reparse};

/// 把源码解析为结构化绿树（容错；失败片段落入 `ErrorNode`）。
pub fn parse_green(src: &str) -> GreenNode {
    parser::parse_into_green(src)
}

/// 以 v2 词法契约构建结构化绿树（仅格式化器等前端工具入口）。
///
/// 注释只认 `//` 与 `/* */`，`--` 是两个一元负号 token；关键字分类沿用
/// 当前解析器消费的表。生产 parse/execute 管线的切换属于 R5-2，本入口
/// 不改变 `parse_green` / `parse` 的行为。
///
/// 这是 v2 契约唯一的公开入口：格式化器契约测试（`tests/cst_format*.rs`，
/// 独立 crate）必须能观察 `format_document` 实际消费的同一棵 v2 CST，
/// 因此无法降为 `pub(crate)`；`tokenize_v2` / `tokenize_v2_with_errors` /
/// `parse_v2` 都只在 crate 内部使用，保持 `pub(crate)`。
pub fn parse_green_v2(src: &str) -> GreenNode {
    parser::parse(
        crate::common::ids::SourceId::new(0),
        lexer::tokenize_v2(src),
    )
}

/// 把源码解析为带真实来源身份的结构化绿树。
pub fn parse_green_with_source_id(source_id: crate::common::ids::SourceId, src: &str) -> GreenNode {
    parser::parse(source_id, tokenize(src))
}

/// 把源码解析为红树根（按需构造子视图）。
pub fn parse(src: &str) -> Arc<SyntaxNode> {
    SyntaxNode::new_root(parse_green(src))
}

/// 以 v2 词法契约解析红树根（仅格式化器区间入口；生产管线切换属于 R5-2）。
pub(crate) fn parse_v2(src: &str) -> Arc<SyntaxNode> {
    SyntaxNode::new_root(parse_green_v2(src))
}
