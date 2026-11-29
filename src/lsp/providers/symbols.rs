//! LSP documentSymbol provider —— 列出文档内的 let / fn 符号。
//!
//! 符号来自缓存 HIR 的定义提取，kind 固定为 13（SymbolKind::Variable）。
//! 请求期只读 CachedDocumentTree。

use std::collections::{BTreeMap, HashMap};

use super::hir_tree;
use super::position::{char_to_utf16_col, locate_identifier};
use crate::flow::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn document_symbol_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let uri = match params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(|u| u.as_str())
    {
        Some(s) => s,
        None => return Value::Array(vec![]),
    };
    let Some(doc) = docs.get(uri) else {
        return Value::Array(vec![]);
    };
    let text = &doc.text;

    let defs = hir_tree::collect_definitions(&doc.tree.hir);
    let mut symbols: Vec<Value> = Vec::new();
    for (name, span) in defs {
        let src_line = text.lines().nth(span.line).unwrap_or("");
        let ident_col =
            locate_identifier(src_line, span.column, &name, span.column.saturating_sub(1));
        let name_len = name.chars().count();
        let mut m = BTreeMap::new();
        m.insert("name".to_string(), Value::String_(name.clone()));
        m.insert("kind".to_string(), Value::Number(13.0));
        m.insert(
            "location".to_string(),
            Value::Object({
                let mut loc = BTreeMap::new();
                loc.insert("uri".to_string(), Value::String_(uri.to_string()));
                loc.insert(
                    "range".to_string(),
                    Value::Object({
                        let mut r = BTreeMap::new();
                        r.insert(
                            "start".to_string(),
                            Value::Object({
                                let mut s = BTreeMap::new();
                                s.insert("line".to_string(), Value::Number(span.line as f64));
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
                                s.insert("line".to_string(), Value::Number(span.line as f64));
                                s.insert(
                                    "character".to_string(),
                                    Value::Number(
                                        char_to_utf16_col(src_line, ident_col + name_len) as f64,
                                    ),
                                );
                                s
                            }),
                        );
                        r
                    }),
                );
                loc
            }),
        );
        symbols.push(Value::Object(m));
    }
    Value::Array(symbols)
}
