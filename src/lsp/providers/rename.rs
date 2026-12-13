//! LSP rename provider: emits edits for one resolved lexical symbol.

use std::collections::{BTreeMap, HashMap};

use super::position::{lsp_range, pos_of, position_to_offset};
use crate::common::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn rename_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
    else {
        return Value::Null;
    };
    let Some(new_name) = params.get("newName").and_then(Value::as_str) else {
        return Value::Null;
    };
    let Some(position) = params.get("position") else {
        return Value::Null;
    };
    let (line, character) = pos_of(position.get("line"), position.get("character"));
    let Some(document) = docs.get(uri) else {
        return Value::Null;
    };
    let offset = position_to_offset(&document.text, line, character);
    let Some(symbol_id) = document
        .tree
        .snapshot
        .reference_at(offset)
        .and_then(|reference| reference.symbol_id)
    else {
        return Value::Null;
    };
    let mut references: Vec<_> = document.tree.snapshot.references_for(symbol_id).collect();
    references.sort_by_key(|reference| (reference.range.start, reference.range.end));
    references.dedup_by_key(|reference| reference.range);
    if references.is_empty() {
        return Value::Null;
    }
    let edits: Vec<Value> = references
        .into_iter()
        .map(|reference| {
            let mut edit = BTreeMap::new();
            edit.insert(
                "range".to_string(),
                lsp_range(&document.text, reference.range),
            );
            edit.insert("newText".to_string(), Value::String_(new_name.to_string()));
            Value::Object(edit)
        })
        .collect();
    let mut changes = BTreeMap::new();
    changes.insert(uri.to_string(), Value::Array(edits));
    let mut result = BTreeMap::new();
    result.insert("changes".to_string(), Value::Object(changes));
    Value::Object(result)
}
