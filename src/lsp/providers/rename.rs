//! LSP rename provider —— 产出会改写用户文件的 WorkspaceEdit。
//!
//! 编辑点 = 同名 let / fn 定义 + 全部读点；HIR span 起点落在整条语句上，
//! 故需按标识符完整词双向就近查找定位到标识符本身。请求期只读 CachedDocumentTree。
//!
//! 坐标不变式：出站 range 的 character 必须是 UTF-16 码元 —— 这是唯一会改写
//! 用户文件的 provider，列号错一位就会改坏文件。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::hir_tree;
use super::position::{
    char_to_utf16_col, ident_at_offset, locate_identifier, pos_of, position_to_offset,
};
use crate::flow::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn rename_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let uri = match params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(|u| u.as_str())
    {
        Some(s) => s,
        None => return Value::Null,
    };
    let new_name = match params.get("newName").and_then(|n| n.as_str()) {
        Some(s) => s.to_string(),
        None => return Value::Null,
    };
    let pos = match params.get("position") {
        Some(p) => p,
        None => return Value::Null,
    };
    let (line, col) = pos_of(pos.get("line"), pos.get("character"));

    let Some(doc) = docs.get(uri) else {
        return Value::Null;
    };
    let text = &doc.text;
    let offset = position_to_offset(text, line, col);
    let old_name = match ident_at_offset(text, offset) {
        Some(s) => s,
        None => return Value::Null,
    };

    let defs = hir_tree::collect_definitions(&doc.tree.hir);
    let refs = hir_tree::collect_references(&doc.tree.hir, &old_name);

    let locate = |span: crate::common::Span| -> Option<(usize, usize)> {
        let src_line = text.lines().nth(span.line)?;
        let column = locate_identifier(src_line, span.column, &old_name, 0);
        Some((span.line, column))
    };

    let mut edits: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (name, span) in &defs {
        if name == &old_name
            && let Some(pos) = locate(*span)
        {
            edits.insert(pos);
        }
    }
    for span in &refs {
        if let Some(pos) = locate(*span) {
            edits.insert(pos);
        }
    }

    let mut edit_list: Vec<Value> = Vec::new();
    for (l, c) in &edits {
        let src_line = text.lines().nth(*l).unwrap_or("");
        let start_u16 = char_to_utf16_col(src_line, *c);
        let end_u16 = start_u16 + old_name.chars().count();
        let mut m = BTreeMap::new();
        m.insert(
            "range".to_string(),
            Value::Object({
                let mut r = BTreeMap::new();
                r.insert(
                    "start".to_string(),
                    Value::Object({
                        let mut p = BTreeMap::new();
                        p.insert("line".to_string(), Value::Number(*l as f64));
                        p.insert("character".to_string(), Value::Number(start_u16 as f64));
                        p
                    }),
                );
                r.insert(
                    "end".to_string(),
                    Value::Object({
                        let mut p = BTreeMap::new();
                        p.insert("line".to_string(), Value::Number(*l as f64));
                        p.insert("character".to_string(), Value::Number(end_u16 as f64));
                        p
                    }),
                );
                r
            }),
        );
        m.insert("newText".to_string(), Value::String_(new_name.clone()));
        edit_list.push(Value::Object(m));
    }

    let mut changes = BTreeMap::new();
    changes.insert(uri.to_string(), Value::Array(edit_list));

    let mut result = BTreeMap::new();
    result.insert("changes".to_string(), Value::Object(changes));
    Value::Object(result)
}
