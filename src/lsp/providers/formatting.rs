//! LSP formatting provider: consumes the formatter-specific cached v2 CST.

use std::collections::{BTreeMap, HashMap};

use crate::common::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

use super::position::{ByteRange, lsp_range, pos_of, position_to_offset};

pub fn formatting(docs: &HashMap<String, DocumentState>, params: &Value, range: bool) -> Value {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
    else {
        return Value::Array(Vec::new());
    };
    let Some(document) = docs.get(uri) else {
        return Value::Array(Vec::new());
    };
    let text = &document.text;

    if !range {
        let formatted = crate::syntax::format::format_cst(&document.tree.formatter_cst);
        return single_edit(text, ByteRange::new(0, text.len()), formatted);
    }

    let Some(range_value) = params.get("range") else {
        return Value::Array(Vec::new());
    };
    let Some(start) = range_value.get("start") else {
        return Value::Array(Vec::new());
    };
    let Some(end) = range_value.get("end") else {
        return Value::Array(Vec::new());
    };
    let (start_line, start_character) = pos_of(start.get("line"), start.get("character"));
    let (end_line, end_character) = pos_of(end.get("line"), end.get("character"));
    let start_byte = position_to_offset(text, start_line, start_character);
    let end_byte = position_to_offset(text, end_line, end_character);
    let (start_byte, end_byte) = if start_byte <= end_byte {
        (start_byte, end_byte)
    } else {
        (end_byte, start_byte)
    };
    let Some((start, end, replacement)) = crate::syntax::format::format_range_cst(
        &document.tree.formatter_cst,
        text,
        start_byte,
        end_byte,
    ) else {
        return Value::Array(Vec::new());
    };
    single_edit(text, ByteRange::new(start, end), replacement)
}

fn single_edit(text: &str, range: ByteRange, new_text: String) -> Value {
    let mut edit = BTreeMap::new();
    edit.insert("range".to_string(), lsp_range(text, range));
    edit.insert("newText".to_string(), Value::String_(new_text));
    Value::Array(vec![Value::Object(edit)])
}
