//! LSP 格式化 provider：薄封装 `crate::syntax::format`（CST 语义格式化器）。
//!
//! v0.113.0 Stage C/C3：退役原 827 行 token 流格式化器。旧实现必须维持
//! 「输出换行数 == 输入换行数」才能保证区间编辑行号自洽，因此无法修正错误缩进、
//! 无法合并空行。新实现按 CST 结构计算缩进，区间格式化直接定位**覆盖请求区间的
//! 最小语句/声明子树**，只替换该子树，前后缀逐字节不变 —— 不再依赖任何行数不变式。

use std::collections::{BTreeMap, HashMap};

use crate::flow::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

use super::position;

pub fn formatting(docs: &HashMap<String, DocumentState>, params: &Value, range: bool) -> Value {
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

    if !range {
        // C4：复用 didChange 期间增量维护的格式化专用 v2 CST，避免请求期重解析。
        let formatted = crate::syntax::format::format_cst(&doc.tree.formatter_cst);
        let end = byte_to_position(text, text.len());
        return single_edit((0, 0), end, formatted);
    }

    let Some(range_value) = params.get("range") else {
        return Value::Array(vec![]);
    };
    let Some(start) = range_value.get("start") else {
        return Value::Array(vec![]);
    };
    let Some(end) = range_value.get("end") else {
        return Value::Array(vec![]);
    };
    let (l0, l1) = position::pos_of(start.get("line"), end.get("line"));
    let c0 = position::pos_of(start.get("character"), start.get("character")).0;
    let c1 = position::pos_of(end.get("character"), end.get("character")).0;
    let Some(start_byte) = position_to_byte(text, l0, c0) else {
        return Value::Array(vec![]);
    };
    let Some(end_byte) = position_to_byte(text, l1, c1) else {
        return Value::Array(vec![]);
    };
    let (start_byte, end_byte) = if start_byte <= end_byte {
        (start_byte, end_byte)
    } else {
        (end_byte, start_byte)
    };
    let Some((s, e, replacement)) = crate::syntax::format::format_range_cst(
        &doc.tree.formatter_cst,
        text,
        start_byte,
        end_byte,
    ) else {
        return Value::Array(vec![]);
    };
    single_edit(
        byte_to_position(text, s),
        byte_to_position(text, e),
        replacement,
    )
}

fn single_edit(start: (u32, u32), end: (u32, u32), new_text: String) -> Value {
    let point = |line: u32, character: u32| {
        let mut p = BTreeMap::new();
        p.insert("line".to_string(), Value::Number(f64::from(line)));
        p.insert("character".to_string(), Value::Number(f64::from(character)));
        Value::Object(p)
    };
    let mut r = BTreeMap::new();
    r.insert("start".to_string(), point(start.0, start.1));
    r.insert("end".to_string(), point(end.0, end.1));
    let mut m = BTreeMap::new();
    m.insert("range".to_string(), Value::Object(r));
    m.insert("newText".to_string(), Value::String_(new_text));
    Value::Array(vec![Value::Object(m)])
}

/// LSP (line, UTF-16 column) → 字节偏移；行号越界返回 `None`。
fn position_to_byte(text: &str, line: usize, character: usize) -> Option<usize> {
    let mut offset = 0usize;
    for (idx, current) in text.split('\n').enumerate() {
        if idx == line {
            let mut utf16 = 0usize;
            for (byte, ch) in current.char_indices() {
                if utf16 >= character {
                    return Some(offset + byte);
                }
                utf16 += ch.len_utf16();
            }
            return Some(offset + current.len());
        }
        offset += current.len() + 1;
    }
    None
}

/// 字节偏移 → LSP (line, UTF-16 column)。
fn byte_to_position(text: &str, byte: usize) -> (u32, u32) {
    let byte = byte.min(text.len());
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (idx, ch) in text.char_indices() {
        if idx >= byte {
            break;
        }
        if ch == '\n' {
            line += 1;
            line_start = idx + 1;
        }
    }
    let column: usize = text[line_start..byte].chars().map(char::len_utf16).sum();
    (line, u32::try_from(column).unwrap_or(u32::MAX))
}
