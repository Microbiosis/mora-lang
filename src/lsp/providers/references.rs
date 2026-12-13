//! LSP references provider: reads resolved snapshot references only.

use std::collections::HashMap;

use super::position::{lsp_location, pos_of, position_to_offset};
use crate::common::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn references_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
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
    let context = params.get("context");
    let flag = |name| {
        matches!(
            context.and_then(|context| context.get(name)),
            Some(Value::Bool(true))
        )
    };
    let include_declaration = flag("includeDeclaration");
    let only_declaration = flag("onlyDeclaration");
    let mut references: Vec<_> = document
        .tree
        .snapshot
        .references_for(symbol_id)
        .filter(|reference| {
            if only_declaration {
                reference.declaration
            } else {
                include_declaration || !reference.declaration
            }
        })
        .collect();
    references.sort_by_key(|reference| (reference.range.start, reference.range.end));
    Value::Array(
        references
            .into_iter()
            .map(|reference| lsp_location(uri, &document.text, reference.range))
            .collect(),
    )
}
