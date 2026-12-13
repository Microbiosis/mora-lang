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
mod imports;
pub mod kind;
pub mod lexer;
pub(crate) mod literal;
pub mod parser;
pub mod precheck;
pub mod red;
pub mod reparse;

use std::sync::Arc;

pub use green::{GreenChild, GreenNode, GreenNodeBuilder, GreenToken};
pub(crate) use imports::discover_module_imports;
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

/// 以 v2 词法契约构建结构化绿树。
///
/// 注释只认 `//` 与 `/* */`，`--` 是两个一元负号 token；`task` / `import` /
/// `then` / `end` / `do` 都是普通标识符。生产 parse/execute 与 formatter
/// 消费同一套 v2 CST 构造路径。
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

/// 以 v2 词法契约解析红树根（格式化器区间入口）。
pub(crate) fn parse_v2(src: &str) -> Arc<SyntaxNode> {
    SyntaxNode::new_root(parse_green_v2(src))
}
