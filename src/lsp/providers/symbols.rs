//! LSP documentSymbol provider: projects cached declarations.

use std::collections::{BTreeMap, HashMap};

use super::position::lsp_location;
use crate::common::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

pub fn document_symbol_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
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
    Value::Array(
        document
            .tree
            .snapshot
            .symbols
            .iter()
            .filter(|symbol| matches!(symbol.kind, "let" | "fn"))
            .map(|symbol| {
                let mut value = BTreeMap::new();
                value.insert("name".to_string(), Value::String_(symbol.name.clone()));
                value.insert("kind".to_string(), Value::Number(13.0));
                value.insert(
                    "location".to_string(),
                    lsp_location(uri, &document.text, symbol.range),
                );
                Value::Object(value)
            })
            .collect(),
    )
}
