//! LSP hover provider —— 显示光标处符号的种类与推断类型。
//!
//! 类型来源按优先级回退：源码里的显式 `: <Type>` 标注 → 快照里的同名绑定（当前行 →
//! 之前最近声明 → 任意同名声明）→ 光标处表达式的位置结论 → 内建 / 模块签名 →
//! `<inferred>`。
//!
//! 请求期只读 CachedDocumentTree 的 HIR 与分析快照，不重新解析 / 推断。
//! 坐标不变式：入站 character 是 UTF-16 码元，出站 character 同口径；HIR span 的
//! line / column 与 LSP 同为 0 基。

use std::collections::{BTreeMap, HashMap};

use super::hir_tree;
use super::position::{
    char_to_utf16_col, format_type, ident_with_col_at_offset, pos_of, position_to_offset,
    utf16_to_char_col,
};
use crate::flow::json::JsonValue as Value;
use crate::hir::typed::AnalysisSnapshot;
use crate::lsp::server::DocumentState;

/// 提取 `let <ident>: <Type>` 在 hover 行之前（含本行）最近的一条显式标注。
fn explicit_annotation(text: &str, ident: &str, hover_line: usize) -> Option<String> {
    let mut latest: Option<String> = None;
    for (idx, line) in text.lines().enumerate() {
        if idx > hover_line && latest.is_some() {
            break;
        }
        let t = line.trim_start();
        let rest = match t.strip_prefix("let ") {
            Some(r) => r,
            None => continue,
        };
        let rest = match rest.strip_prefix(ident) {
            Some(r) => r,
            None => continue,
        };
        let rest = match rest.chars().next() {
            Some(c) if c.is_alphanumeric() || c == '_' => continue,
            _ => rest,
        };
        let after_colon = match rest.trim_start().strip_prefix(':') {
            Some(r) => r.trim_start(),
            None => {
                if idx <= hover_line {
                    latest = None;
                }
                continue;
            }
        };
        let ty: String = after_colon
            .chars()
            .take_while(|c| !matches!(c, '=' | ';' | '\r'))
            .collect();
        let ty = ty.trim().trim_end_matches('{').trim();
        if !ty.is_empty() && (idx <= hover_line || latest.is_none()) {
            latest = Some(ty.to_string());
        }
    }
    latest
}

/// 快照里与 hover 位置最近的一条绑定结论。
fn binding_type<'a>(
    snapshot: &'a AnalysisSnapshot,
    ident: &str,
    hover_line: usize,
) -> Option<&'a crate::common::types::Type> {
    let target_line = hover_line;
    // 1. 优先恰好声明在悬停行的绑定。
    if let Some(binding) = snapshot
        .bindings()
        .iter()
        .rev()
        .find(|binding| binding.name == ident && binding.line == target_line)
    {
        return Some(&binding.ty);
    }
    // 2. 光标之前最近的一条同名声明（按行号、出现顺序取最后一条）。
    if let Some((_, binding)) = snapshot
        .bindings()
        .iter()
        .enumerate()
        .filter(|(_, binding)| binding.name == ident && binding.line <= target_line)
        .max_by_key(|(idx, binding)| (binding.line, *idx))
    {
        return Some(&binding.ty);
    }
    // 3. 任意同名声明（前向引用的 fn）。
    snapshot
        .bindings()
        .iter()
        .rev()
        .find(|binding| binding.name == ident)
        .map(|binding| &binding.ty)
}

/// 悬停文本里展示的类型（优先显式标注，缺失时给 <inferred>）。
fn resolve_hover_type(
    text: &str,
    snapshot: &AnalysisSnapshot,
    ident: &str,
    hover_line: usize,
    ident_col_1based: usize,
) -> String {
    if let Some(explicit) = explicit_annotation(text, ident, hover_line) {
        return explicit;
    }
    if let Some(ty) = binding_type(snapshot, ident, hover_line)
        && let Some(formatted) = format_type(ty)
    {
        return formatted;
    }
    // 4. 光标标识符位置的表达式结论（快照按 HIR 表达式 span 起点索引，0 基）。
    if let Some(formatted) = snapshot
        .type_at(hover_line, ident_col_1based.saturating_sub(1))
        .and_then(format_type)
    {
        return formatted;
    }
    // 5. 顶层环境：内建 / 模块签名。
    if let Some(formatted) = hir_tree::builtin_or_module_type(ident)
        .as_ref()
        .and_then(format_type)
    {
        return formatted;
    }
    "<inferred>".to_string()
}

pub fn hover_v3(
    docs: &HashMap<String, DocumentState>,
    params: &Value,
) -> crate::error::MoraResult<Value> {
    let uri = params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(|u| u.as_str())
        .ok_or_else(|| crate::error::MoraError::Runtime("missing textDocument.uri".to_string()))?;
    let pos = params
        .get("position")
        .ok_or_else(|| crate::error::MoraError::Runtime("missing position".to_string()))?;
    let (line, col) = pos_of(pos.get("line"), pos.get("character"));

    let doc = docs
        .get(uri)
        .ok_or_else(|| crate::error::MoraError::Runtime("document not found".to_string()))?;
    let text = &doc.text;
    let offset = position_to_offset(text, line, col);
    let (ident, ident_col_1based) = match ident_with_col_at_offset(text, offset) {
        Some(pair) => pair,
        None => return Ok(Value::Null),
    };

    let kind = hir_tree::classify_symbol_kind(&doc.tree.hir, &ident);
    let ty_str = resolve_hover_type(text, &doc.tree.snapshot, &ident, line, ident_col_1based);
    let contents = format!("```mora\n{} {}: {}\n```", kind, ident, ty_str);

    let mut m = BTreeMap::new();
    m.insert(
        "contents".to_string(),
        Value::Object({
            let mut inner = BTreeMap::new();
            inner.insert("kind".to_string(), Value::String_("markdown".to_string()));
            inner.insert("value".to_string(), Value::String_(contents));
            inner
        }),
    );
    let src_line = text.lines().nth(line).unwrap_or("");
    let col_char = utf16_to_char_col(src_line, col);
    let col_u16 = char_to_utf16_col(src_line, col_char);
    let start_u16 = char_to_utf16_col(src_line, col_char.saturating_sub(ident.chars().count()));
    m.insert(
        "range".to_string(),
        Value::Object({
            let mut r = BTreeMap::new();
            r.insert(
                "start".to_string(),
                Value::Object({
                    let mut s = BTreeMap::new();
                    s.insert("line".to_string(), Value::Number(line as f64));
                    s.insert("character".to_string(), Value::Number(start_u16 as f64));
                    s
                }),
            );
            r.insert(
                "end".to_string(),
                Value::Object({
                    let mut s = BTreeMap::new();
                    s.insert("line".to_string(), Value::Number(line as f64));
                    s.insert("character".to_string(), Value::Number(col_u16 as f64));
                    s
                }),
            );
            r
        }),
    );
    Ok(Value::Object(m))
}
