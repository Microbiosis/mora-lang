//! 递归下降前哨：在构造 CST 之前用 O(n) 迭代扫描拦下两类输入。
//!
//! 1. **深嵌套**：CST 解析器是递归下降，5000 层括号会在 2 MiB 测试线程栈上
//!    直接爆栈（进程 abort，无诊断、无退出码）。旧前端用 `token_bracket_depth`
//!    在递归之前拦；新前端把同一判据放在这里。
//! 2. **超长单行语句**：`1+1+…` / `s[0][0]…` / `s.len().len()…` 的括号深度恒为 1，
//!    但解析产物是线性深度 n 的树，下游遍历同样会爆栈；旧前端用
//!    `max_statement_tokens` 兜住。
//!
//! 另外把新词法器记录的**精确词法原因**（未闭合字符串、多字符字符字面量等）
//! 投影成带行列的诊断文本——否则它们只能退化成「Unexpected character」。
//!
//! 本模块只读 token 序列，不建树、不递归，因此对任意输入都是 1 MiB 线程栈安全。

use super::green::{GreenChild, GreenNode, GreenToken};
use super::kind::SyntaxKind;
use super::lexer::{LosslessLexeme, tokenize_with_errors};

/// 括号 / 方括号 / 花括号的最大嵌套深度（与旧前端 `MAX_NESTING_DEPTH` 对齐）。
pub const MAX_NESTING_DEPTH: usize = 512;

/// 单行语句的最大非 trivia token 数（与旧前端 `MAX_STATEMENT_TOKENS` 对齐）。
pub const MAX_STATEMENT_TOKENS: usize = 1024;

/// 在构造绿树之前收集全部「前置」诊断：词法错误 + 规模超限。
///
/// 返回空表示可以安全进入递归下降。
pub fn precheck_errors(src: &str) -> Vec<String> {
    let (tokens, lexical_errors) = tokenize_with_errors(src);
    let mut errors: Vec<String> = Vec::new();
    for error in lexical_errors {
        errors.push(format!(
            "{} at {}",
            error.message,
            position(src, error.offset)
        ));
    }
    let (depth, offset) = bracket_depth(&tokens);
    if depth > MAX_NESTING_DEPTH {
        errors.push(format!(
            "source nesting too deep: bracket depth {} exceeds limit {} at {}",
            depth,
            MAX_NESTING_DEPTH,
            position(src, offset)
        ));
    }
    if let Some((count, offset)) = statement_tokens(&tokens) {
        errors.push(format!(
            "statement too long: {} tokens on one line exceeds limit {} at {}",
            count,
            MAX_STATEMENT_TOKENS,
            position(src, offset)
        ));
    }
    errors
}

/// token 序列是否触发递归下降前的规模闸（parse_green 用它直接返回安全树）。
pub fn recursion_hazard(tokens: &[LosslessLexeme]) -> bool {
    let (depth, _) = bracket_depth(tokens);
    depth > MAX_NESTING_DEPTH || statement_tokens(tokens).is_some()
}

/// 整份源码作为一个 Error token 的 SourceFile。
///
/// `to_text()` 仍逐字节等于源码（无损不变量在超限输入上同样成立），
/// 但解析器不再递归——诊断由 [`precheck_errors`] 给出。
pub fn whole_source_tree(src: &str) -> GreenNode {
    if src.is_empty() {
        return GreenNode::new(SyntaxKind::SourceFile, Vec::new());
    }
    GreenNode::new(
        SyntaxKind::SourceFile,
        vec![GreenChild::Token(GreenToken::new(SyntaxKind::Error, src))],
    )
}

/// 括号类 token 的最大嵌套深度及其首次出现的字节偏移。
fn bracket_depth(tokens: &[LosslessLexeme]) -> (usize, usize) {
    let mut depth = 0usize;
    let mut max_depth = 0usize;
    let mut max_offset = 0usize;
    for token in tokens {
        match token.kind {
            SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => {
                depth += 1;
                if depth > max_depth {
                    max_depth = depth;
                    max_offset = token.start;
                }
            }
            SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    (max_depth, max_offset)
}

/// 单行非 trivia token 数的首个超限行：返回（token 数，行首字节偏移）。
fn statement_tokens(tokens: &[LosslessLexeme]) -> Option<(usize, usize)> {
    let mut count = 0usize;
    let mut line_offset = 0usize;
    let mut first_violation: Option<(usize, usize)> = None;
    for token in tokens {
        match token.kind {
            SyntaxKind::Newline => {
                if count > MAX_STATEMENT_TOKENS && first_violation.is_none() {
                    first_violation = Some((count, line_offset));
                }
                count = 0;
                line_offset = token.end;
            }
            kind if kind.is_trivia() => {}
            _ => {
                if count == 0 {
                    line_offset = token.start;
                }
                count += 1;
            }
        }
    }
    if count > MAX_STATEMENT_TOKENS && first_violation.is_none() {
        first_violation = Some((count, line_offset));
    }
    first_violation
}

/// 字节偏移 -> 1 基行列（与管线既有诊断口径一致）。
fn position(src: &str, offset: usize) -> String {
    let bound = offset.min(src.len());
    let mut line = 1usize;
    let mut column = 1usize;
    for ch in src[..bound].chars() {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    format!("line {line}, column {column}")
}
