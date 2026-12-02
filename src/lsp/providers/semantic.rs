//! LSP semanticTokens provider —— 基于缓存 HIR 发出语义高亮 token。
//!
//! token 种类与 server.rs 声明的 legend 同源（TOKEN_TYPES），索引不得手写；
//! 当前只发出 function / variable / string / float 四类，其余为占位。
//! 请求期只读 CachedDocumentTree。
//!
//! 坐标不变式：先收集绝对位置、按文档顺序排序，再做 5 元组 delta 编码；
//! deltaStart / length 的单位是 UTF-16 码元。

use std::collections::HashMap;

use super::hir_tree;
use super::position::char_to_utf16_col;
use crate::common::Literal;
use crate::flow::json::JsonValue as Value;
use crate::hir::{HirCallee, HirExpr, HirExprKind};
use crate::lsp::server::DocumentState;

/// semantic token 的 legend（客户端按 legend.tokenTypes[type] 取名）。
pub const TOKEN_TYPES: &[&str] = &[
    "keyword", "function", "variable", "string", "float", "comment", "type", "operator",
];

// 索引 = TOKEN_TYPES 里的位置（0 起）。不得手写别的数字。
const IDX_FUNCTION: f64 = 1.0;
const IDX_VARIABLE: f64 = 2.0;
const IDX_STRING: f64 = 3.0;
const IDX_FLOAT: f64 = 4.0;

/// 一个 token 的绝对位置（0 基行、char 列）与类别。
struct SemToken {
    line: usize,
    col: usize,
    len: usize,
    kind: f64,
}

pub fn semantic_tokens_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let uri = match params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(|u| u.as_str())
    {
        Some(s) => s,
        None => return Value::Object(std::collections::BTreeMap::new()),
    };
    let Some(doc) = docs.get(uri) else {
        return Value::Object(std::collections::BTreeMap::new());
    };
    let text = &doc.text;
    let lines: Vec<&str> = text.lines().collect();

    // ① 收集绝对位置（可能乱序）
    let mut toks: Vec<SemToken> = Vec::new();
    hir_tree::walk_program(
        &doc.tree.hir,
        |_| {},
        |expr| collect(expr, &lines, &mut toks),
    );
    // ② 按文档顺序排序 —— delta 编码必须建立在文档顺序上。
    toks.sort_by_key(|t| (t.line, t.col));

    // ③ 编码成 5 元组
    let mut data: Vec<f64> = Vec::new();
    let mut last_line = 0usize;
    let mut last_col = 0usize;
    let mut first = true;
    for t in &toks {
        if t.len == 0 {
            continue;
        }
        let line_text = lines.get(t.line).copied().unwrap_or("");
        let col_u16 = char_to_utf16_col(line_text, t.col);
        let len_u16 = char_to_utf16_col(
            &line_text
                .chars()
                .skip(t.col)
                .take(t.len)
                .collect::<String>(),
            usize::MAX,
        );
        let (dl, dc) = if first {
            first = false;
            (t.line as isize, col_u16 as isize)
        } else if t.line == last_line {
            (0, col_u16 as isize - last_col as isize)
        } else {
            (t.line as isize - last_line as isize, col_u16 as isize)
        };
        data.push(dl as f64);
        data.push(dc as f64);
        data.push(len_u16 as f64);
        data.push(t.kind);
        data.push(0.0);
        last_line = t.line;
        last_col = col_u16;
    }

    let mut m = std::collections::BTreeMap::new();
    m.insert(
        "data".to_string(),
        Value::Array(data.into_iter().map(Value::Number).collect()),
    );
    Value::Object(m)
}

/// 表达式自身对应的可高亮 token 原文与类别；不可高亮则 None。
fn token_of(expr: &HirExpr) -> Option<(String, f64)> {
    match &expr.kind {
        HirExprKind::Variable(n) => Some((n.clone(), IDX_VARIABLE)),
        HirExprKind::Literal(Literal::String(s, _)) => Some((s.clone(), IDX_STRING)),
        HirExprKind::Literal(Literal::Bytes(b, _)) => {
            Some((String::from_utf8_lossy(b).into_owned(), IDX_STRING))
        }
        HirExprKind::Literal(Literal::Int(n, _))
        | HirExprKind::Literal(Literal::TypedInt(n, _, _)) => Some((n.to_string(), IDX_FLOAT)),
        HirExprKind::Literal(Literal::Float(n, _))
        | HirExprKind::Literal(Literal::TypedFloat(n, _, _)) => Some((format!("{}", n), IDX_FLOAT)),
        HirExprKind::Call { callee, .. } => match callee {
            HirCallee::Name(n) | HirCallee::GenericName { name: n, .. } | HirCallee::Var(n) => {
                Some((n.clone(), IDX_FUNCTION))
            }
            HirCallee::Method(_, m) => Some((m.clone(), IDX_FUNCTION)),
            _ => None,
        },
        _ => None,
    }
}

/// 遍历整棵 HIR 收集可高亮 token（长度取 token 自身字符数，位置按完整词就近定位）。
fn collect(expr: &HirExpr, lines: &[&str], out: &mut Vec<SemToken>) {
    let Some((tok_text, kind)) = token_of(expr) else {
        return;
    };
    if tok_text.is_empty() {
        return;
    }
    let line0 = expr.span.span.line;
    let span_col = expr.span.span.column;
    if let Some(line) = lines.get(line0)
        && let Some(col) = locate_token(line, &tok_text, span_col)
    {
        out.push(SemToken {
            line: line0,
            col,
            len: tok_text.chars().count(),
            kind,
        });
    }
}

/// 在一行里找 needle 的完整词出现位置，尽量靠近 hint。
fn locate_token(line: &str, needle: &str, hint: usize) -> Option<usize> {
    let chars: Vec<char> = line.chars().collect();
    let key: Vec<char> = needle.chars().collect();
    if key.is_empty() || key.len() > chars.len() {
        return None;
    }
    let from = hint.min(chars.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let hit = |i: usize| {
        if i + key.len() > chars.len() {
            return false;
        }
        chars[i..i + key.len()] == key[..]
            && !i
                .checked_sub(1)
                .and_then(|k| chars.get(k))
                .is_some_and(|c| is_word(*c))
            && !chars.get(i + key.len()).is_some_and(|c| is_word(*c))
    };
    (from..=chars.len() - key.len())
        .find(|&i| hit(i))
        .or_else(|| (0..from).rev().find(|&i| hit(i)))
}
