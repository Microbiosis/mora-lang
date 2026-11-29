//! LSP references provider —— 列出光标处标识符的全部引用。
//!
//! 读点来自缓存 HIR 的 Variable 表达式；声明点（let / fn 绑定）按 LSP 的
//! context.includeDeclaration / context.onlyDeclaration 决定是否并入。
//! 请求期只读 CachedDocumentTree。

use std::collections::{BTreeMap, HashMap};

use super::hir_tree;
use super::position::{
    char_to_utf16_col, ident_at_offset, locate_identifier, pos_of, position_to_offset,
};
use crate::flow::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn references_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let uri = match params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(|u| u.as_str())
    {
        Some(s) => s,
        None => return Value::Array(vec![]),
    };
    let pos = match params.get("position") {
        Some(p) => p,
        None => return Value::Array(vec![]),
    };
    let (line, col) = pos_of(pos.get("line"), pos.get("character"));

    let Some(doc) = docs.get(uri) else {
        return Value::Array(vec![]);
    };
    let text = &doc.text;
    let offset = position_to_offset(text, line, col);
    let ident = match ident_at_offset(text, offset) {
        Some(s) => s,
        None => return Value::Array(vec![]),
    };

    let spans = hir_tree::collect_references(&doc.tree.hir, &ident);

    // includeDeclaration（默认 false）与 onlyDeclaration：声明点不在读点集合里。
    let ctx = params.get("context");
    let flag = |k: &str| match ctx.and_then(|c| c.get(k)) {
        Some(Value::Bool(b)) => *b,
        _ => false,
    };
    let include_declaration = flag("includeDeclaration");
    let only_declaration = flag("onlyDeclaration");

    let mut spans: Vec<crate::common::Span> = if only_declaration { Vec::new() } else { spans };
    if include_declaration || only_declaration {
        for (name, span) in hir_tree::collect_definitions(&doc.tree.hir) {
            if name == ident
                && !spans
                    .iter()
                    .any(|s| s.line == span.line && s.column == span.column)
            {
                spans.push(span);
            }
        }
    }
    let mut locations: Vec<Value> = Vec::new();
    for span in spans {
        let src_line = text.lines().nth(span.line).unwrap_or("");
        let ident_col =
            locate_identifier(src_line, span.column, &ident, span.column.saturating_sub(1));
        let ident_len = ident.chars().count();
        let mut m = BTreeMap::new();
        m.insert("uri".to_string(), Value::String_(uri.to_string()));
        m.insert(
            "range".to_string(),
            Value::Object({
                let mut r = BTreeMap::new();
                r.insert(
                    "start".to_string(),
                    Value::Object({
                        let mut s = BTreeMap::new();
                        s.insert(
                            "line".to_string(),
                            Value::Number(span.line as f64),
                        );
                        s.insert(
                            "character".to_string(),
                            Value::Number(char_to_utf16_col(src_line, ident_col) as f64),
                        );
                        s
                    }),
                );
                r.insert(
                    "end".to_string(),
                    Value::Object({
                        let mut s = BTreeMap::new();
                        s.insert(
                            "line".to_string(),
                            Value::Number(span.line as f64),
                        );
                        s.insert(
                            "character".to_string(),
                            Value::Number(char_to_utf16_col(src_line, ident_col + ident_len) as f64),
                        );
                        s
                    }),
                );
                r
            }),
        );
        locations.push(Value::Object(m));
    }
    Value::Array(locations)
}
