//! LSP definition provider: resolves through cached lexical references.

use std::collections::HashMap;

use super::position::{lsp_location, pos_of, position_to_offset};
use crate::common::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn definition_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
    else {
        return Value::Array(Vec::new());
    };
    let Some(position) = params.get("position") else {
        return Value::Array(Vec::new());
    };
    let (line, character) = pos_of(position.get("line"), position.get("character"));
    let Some(document) = docs.get(uri) else {
        return Value::Array(Vec::new());
    };
    let offset = position_to_offset(&document.text, line, character);
    let Some(symbol_id) = document
        .tree
        .snapshot
        .reference_at(offset)
        .and_then(|reference| reference.symbol_id)
    else {
        return Value::Array(Vec::new());
    };
    let Some(symbol) = document.tree.snapshot.symbol(symbol_id) else {
        return Value::Array(Vec::new());
    };
    Value::Array(vec![lsp_location(uri, &document.text, symbol.range)])
}
