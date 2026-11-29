//! LSP definition provider —— 从光标处标识符跳转到其定义处。
//!
//! 定位流程：入站 position 经 position::pos_of 收口（负值不回绕）→
//! position_to_offset（UTF-16 → char）→ ident_at_offset 取词 → 在缓存的 HIR 里
//! 匹配同名 let / fn 定义。请求期只读 CachedDocumentTree。
//!
//! 坐标不变式：HIR span 的 line / column 均为 1 基（LSP 要求 0 基）：
//! line 出站前 saturating_sub(1)；column 指向整条语句而非标识符，需按标识符完整词
//! 双向就近查找定位。出站 character 必须是 UTF-16 码元。

use std::collections::{BTreeMap, HashMap};

use super::hir_tree;
use super::position::{
    char_to_utf16_col, ident_at_offset, locate_identifier, pos_of, position_to_offset,
};
use crate::flow::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn definition_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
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

    let defs = hir_tree::collect_definitions(&doc.tree.hir);
    let mut locations: Vec<Value> = Vec::new();
    for (name, span) in defs {
        if name != ident {
            continue;
        }
        let src_line = text.lines().nth(span.line).unwrap_or("");
        let ident_col = locate_identifier(src_line, span.column, &ident, span.column);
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
