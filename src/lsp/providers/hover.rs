//! LSP hover provider: reads pre-rendered snapshot entries only.

use std::collections::{BTreeMap, HashMap};

use super::position::{lsp_range, pos_of, position_to_offset};
use crate::common::json::JsonValue as Value;
use crate::lsp::error::LspProtocolError;
use crate::lsp::server::DocumentState;

pub fn hover_v3(
    docs: &HashMap<String, DocumentState>,
    params: &Value,
) -> Result<Value, LspProtocolError> {
    let uri = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
        .ok_or_else(|| LspProtocolError::new("missing textDocument.uri".to_string()))?;
    let position = params
        .get("position")
        .ok_or_else(|| LspProtocolError::new("missing position".to_string()))?;
    let (line, character) = pos_of(position.get("line"), position.get("character"));
    let document = docs
        .get(uri)
        .ok_or_else(|| LspProtocolError::new("document not found".to_string()))?;
    let offset = position_to_offset(&document.text, line, character);
    let Some(hover) = document
        .tree
        .snapshot
        .hover
        .iter()
        .filter(|hover| hover.range.start <= offset && offset <= hover.range.end)
        .min_by_key(|hover| hover.range.end - hover.range.start)
    else {
        return Ok(Value::Null);
    };

    let mut contents = BTreeMap::new();
    contents.insert("kind".to_string(), Value::String_("markdown".to_string()));
    contents.insert("value".to_string(), Value::String_(hover.contents.clone()));
    let mut result = BTreeMap::new();
    result.insert("contents".to_string(), Value::Object(contents));
    result.insert("range".to_string(), lsp_range(&document.text, hover.range));
    Ok(Value::Object(result))
}
