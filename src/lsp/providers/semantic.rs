//! LSP semantic tokens encoded from the cached analysis projection.

use std::collections::HashMap;

use super::position::LspPositionIndex;
use crate::common::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub const TOKEN_TYPES: &[&str] = &[
    "keyword", "function", "variable", "string", "float", "comment", "type", "operator",
];

pub fn semantic_tokens_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
    else {
        return Value::Object(std::collections::BTreeMap::new());
    };
    let Some(document) = docs.get(uri) else {
        return Value::Object(std::collections::BTreeMap::new());
    };
    let positions = LspPositionIndex::new(&document.text);
    let mut data = Vec::new();
    let mut last_line = 0usize;
    let mut last_column = 0usize;
    let mut first = true;
    for token in document.tree.snapshot.semantic_tokens() {
        let (line, start) = positions.position(token.range.start);
        let (_, end) = positions.position(token.range.end);
        let length = end.saturating_sub(start);
        if length == 0 {
            continue;
        }
        let (delta_line, delta_column) = if first {
            first = false;
            (line as isize, start as isize)
        } else if line == last_line {
            (0, start as isize - last_column as isize)
        } else {
            (line as isize - last_line as isize, start as isize)
        };
        data.extend([
            Value::Number(delta_line as f64),
            Value::Number(delta_column as f64),
            Value::Number(length as f64),
            Value::Number(token.kind),
            Value::Number(0.0),
        ]);
        last_line = line;
        last_column = start;
    }
    let mut result = std::collections::BTreeMap::new();
    result.insert("data".to_string(), Value::Array(data));
    Value::Object(result)
}
