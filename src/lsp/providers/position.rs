//! LSP 协议位置工具：UTF-16 码元 ↔ char 列、位置 → 字节偏移、标识符定位。
//!
//! 入站 Position.character 是 **UTF-16 码元**（不是 char 索引），出站 character 同口径。
//! 全部 provider 与增量同步都走本模块，保证同一仓库只有一套换算。

use std::collections::BTreeMap;

use crate::common::json::JsonValue;
use crate::common::types::Type;
use crate::hir::typed::is_user_presentable;

/// A half-open UTF-8 byte range in the document text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ByteRange {
    pub start: usize,
    pub end: usize,
}

impl ByteRange {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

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
    LspPositionIndex::new(text).offset(text, line, col)
}

/// 一次构建、整批复用的 LSP 行列 / UTF-8 字节换算索引。
pub(crate) struct LspPositionIndex {
    line_starts: Vec<usize>,
    utf16_columns: Vec<usize>,
}

impl LspPositionIndex {
    pub(crate) fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        let mut utf16_columns = vec![0; text.len() + 1];
        let mut column = 0usize;
        for (index, ch) in text.char_indices() {
            utf16_columns[index] = column;
            if ch == '\n' {
                line_starts.push(index + 1);
                column = 0;
            } else {
                column += ch.len_utf16();
            }
            utf16_columns[index + ch.len_utf8()] = column;
        }
        Self {
            line_starts,
            utf16_columns,
        }
    }

    pub(crate) fn position(&self, byte: usize) -> (usize, usize) {
        let byte = byte.min(self.utf16_columns.len() - 1);
        let line = self
            .line_starts
            .partition_point(|line_start| *line_start <= byte)
            .saturating_sub(1);
        (line, self.utf16_columns[byte])
    }

    pub(crate) fn offset(&self, text: &str, line: usize, character: usize) -> usize {
        let Some(&line_start) = self.line_starts.get(line) else {
            return text.len();
        };
        let line_end = self
            .line_starts
            .get(line + 1)
            .copied()
            .unwrap_or(text.len());
        let mut content_end = line_end;
        if content_end > line_start && text.as_bytes()[content_end - 1] == b'\n' {
            content_end -= 1;
            if content_end > line_start && text.as_bytes()[content_end - 1] == b'\r' {
                content_end -= 1;
            }
        }
        let mut byte = line_start;
        let mut units = 0usize;
        for (index, ch) in text[line_start..content_end].char_indices() {
            if units >= character {
                return line_start + index;
            }
            units += ch.len_utf16();
            byte = line_start + index + ch.len_utf8();
        }
        byte.min(content_end)
    }

    pub(crate) fn line_start(&self, line: usize, text_len: usize) -> usize {
        self.line_starts.get(line).copied().unwrap_or(text_len)
    }

    pub(crate) fn byte_at_scalar_column(&self, text: &str, line: usize, column: usize) -> usize {
        let mut byte = self.line_start(line, text.len());
        for _ in 0..column {
            match text[byte..].chars().next() {
                Some('\n') | None => break,
                Some(ch) => byte += ch.len_utf8(),
            }
        }
        byte
    }

    pub(crate) fn floor_char_boundary(&self, text: &str, mut byte: usize) -> usize {
        byte = byte.min(text.len());
        while byte > 0 && !text.is_char_boundary(byte) {
            byte -= 1;
        }
        byte
    }

    pub(crate) fn next_char_boundary(&self, text: &str, mut byte: usize) -> usize {
        byte = byte.min(text.len());
        while byte < text.len() && !text.is_char_boundary(byte) {
            byte += 1;
        }
        byte
    }
}

/// UTF-8 byte range → LSP Range；所有出站坐标都经过这里。
pub(crate) fn lsp_range(text: &str, range: ByteRange) -> JsonValue {
    let positions = LspPositionIndex::new(text);
    let (start_line, start_character) = positions.position(range.start);
    let (end_line, end_character) = positions.position(range.end);
    let point = |line, character| {
        let mut value = BTreeMap::new();
        value.insert("line".to_string(), JsonValue::Number(line as f64));
        value.insert("character".to_string(), JsonValue::Number(character as f64));
        JsonValue::Object(value)
    };
    let mut value = BTreeMap::new();
    value.insert("start".to_string(), point(start_line, start_character));
    value.insert("end".to_string(), point(end_line, end_character));
    JsonValue::Object(value)
}

pub(crate) fn lsp_location(uri: &str, text: &str, range: ByteRange) -> JsonValue {
    let mut value = BTreeMap::new();
    value.insert("uri".to_string(), JsonValue::String_(uri.to_string()));
    value.insert("range".to_string(), lsp_range(text, range));
    JsonValue::Object(value)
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
