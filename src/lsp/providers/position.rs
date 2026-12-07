//! LSP 协议位置工具：UTF-16 码元 ↔ char 列、位置 → 字节偏移、标识符定位。
//!
//! 入站 Position.character 是 **UTF-16 码元**（不是 char 索引），出站 character 同口径。
//! 全部 provider 与增量同步都走本模块，保证同一仓库只有一套换算。

use std::collections::BTreeMap;

use crate::common::types::Type;
use crate::flow::json::JsonValue;
use crate::hir::typed::is_user_presentable;

/// 入站 position / range 的唯一收口：i64 → usize 的非负转换。
///
/// LSP 规定 line / character 从 0 起，但畸形客户端会发负数；负数经整数 `as` 会回绕成
/// usize::MAX，实测会静默命中文件末尾的标识符并返回荒谬的出站 range。
pub fn pos_of(line: Option<&JsonValue>, ch: Option<&JsonValue>) -> (usize, usize) {
    let l = line.and_then(|n| n.as_i64()).unwrap_or(0).max(0) as usize;
    let c = ch.and_then(|n| n.as_i64()).unwrap_or(0).max(0) as usize;
    (l, c)
}

/// 文本位置（0 基行、UTF-16 列）→ 字节偏移。
///
/// 入站 col 是 LSP Position.character（UTF-16 码元）；先换算成本行 char 索引，再定位字节。
pub fn position_to_offset(text: &str, line: usize, col: usize) -> usize {
    let line_text = text.lines().nth(line).unwrap_or("");
    let col = utf16_to_char_col(line_text, col);
    let mut current_line = 0;
    let mut current_col = 0;
    for (i, c) in text.char_indices() {
        if current_line == line && current_col == col {
            return i;
        }
        if c == '\n' {
            current_line += 1;
            current_col = 0;
        } else {
            current_col += 1;
        }
    }
    text.len()
}

/// LSP Position.character（UTF-16 码元）→ 本行的 char 索引（越过行尾夹到行尾）。
pub fn utf16_to_char_col(line: &str, col: usize) -> usize {
    let mut units = 0usize;
    for (i, c) in line.chars().enumerate() {
        if units >= col {
            return i;
        }
        units += c.len_utf16();
    }
    line.chars().count()
}

/// 本行的 char 索引 → LSP Position.character（UTF-16 码元）；越过行尾夹到行尾。
pub fn char_to_utf16_col(line: &str, col: usize) -> usize {
    let mut units = 0usize;
    for (i, c) in line.chars().enumerate() {
        if i >= col {
            break;
        }
        units += c.len_utf16();
    }
    units
}

/// 创建 LSP completion item。
pub(crate) fn make_completion(label: &str, kind: f64, detail: Option<&str>) -> JsonValue {
    let mut m = BTreeMap::new();
    m.insert("label".to_string(), JsonValue::String_(label.to_string()));
    m.insert("kind".to_string(), JsonValue::Number(kind));
    if let Some(d) = detail {
        m.insert("detail".to_string(), JsonValue::String_(d.to_string()));
    }
    JsonValue::Object(m)
}

/// 把已推出的类型格式化成悬停 / 补全里展示的文本；未解析的类型返回 None。
pub(crate) fn format_type(ty: &Type) -> Option<String> {
    if !is_user_presentable(ty) {
        return None;
    }
    match ty {
        Type::ForAll(vars, inner) if vars.is_empty() => format_type(inner),
        other => Some(other.name()),
    }
}

/// 光标偏移处若落在标识符上，返回 (标识符, 标识符起始 char 列（1 基）)。
pub(crate) fn ident_with_col_at_offset(text: &str, offset: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if offset > bytes.len() {
        return None;
    }
    let mut start = offset;
    while start > 0 {
        let prev = bytes[start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            start -= 1;
        } else {
            break;
        }
    }
    let mut end = offset;
    while end < bytes.len() {
        let c = bytes[end];
        if c.is_ascii_alphanumeric() || c == b'_' {
            end += 1;
        } else {
            break;
        }
    }
    if start == end {
        return None;
    }
    let ident = std::str::from_utf8(&bytes[start..end]).ok()?.to_string();
    let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let col_1based = text[line_start..start].chars().count() + 1;
    Some((ident, col_1based))
}

/// 光标偏移处若落在标识符上，返回该标识符。
pub(crate) fn ident_at_offset(text: &str, offset: usize) -> Option<String> {
    ident_with_col_at_offset(text, offset).map(|(ident, _)| ident)
}

/// 在 span 起点所在行按完整词双向就近查找标识符，返回 0 基 char 列。
///
/// 绑定 / 表达式的 span 起点落在语句开头（`let x = 1` 在 `l`）或整条表达式上，
/// 不是标识符本身；直接透传会让跳转 / 重命名 / 符号定位整体偏移。
pub(crate) fn locate_identifier(
    line: &str,
    column_1based: usize,
    name: &str,
    fallback: usize,
) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let key: Vec<char> = name.chars().collect();
    if key.is_empty() || key.len() > chars.len() {
        return fallback;
    }
    let from = column_1based.min(chars.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let hit = |i: usize| {
        if i + key.len() > chars.len() {
            return false;
        }
        chars[i..i + key.len()] == key[..]
            && !i
                .checked_sub(1)
                .and_then(|k| chars.get(k))
                .is_some_and(|c| is_word(*c))
            && !chars.get(i + key.len()).is_some_and(|c| is_word(*c))
    };
    (from..=chars.len() - key.len())
        .find(|&i| hit(i))
        .or_else(|| (0..from).rev().find(|&i| hit(i)))
        .unwrap_or(fallback)
}
