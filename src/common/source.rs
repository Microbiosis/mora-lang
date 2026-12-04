//! Source text storage and lookup shared by frontend producers and consumers.

use crate::common::ids::{ModuleId, SourceId};
use crate::common::span::{SourcePosition, SourceRange, SourceSpan};

/// Owned source text with zero-based byte offsets for each line start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceText {
    pub source_id: SourceId,
    pub text: String,
    pub line_index: Vec<usize>,
}

impl SourceText {
    pub fn new(source_id: SourceId, text: impl Into<String>) -> Self {
        let text = text.into();
        let mut line_index = vec![0];
        for (offset, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                line_index.push(offset + 1);
            }
        }
        Self {
            source_id,
            text,
            line_index,
        }
    }

    /// Maps a UTF-8 byte offset to a zero-based line and byte column.
    pub fn line_column(&self, byte_offset: usize) -> Option<SourcePosition> {
        if byte_offset > self.text.len() || !self.text.is_char_boundary(byte_offset) {
            return None;
        }
        let line = self
            .line_index
            .partition_point(|line_start| *line_start <= byte_offset)
            .checked_sub(1)?;
        let line_start = *self.line_index.get(line)?;
        Some(SourcePosition {
            line,
            column: byte_offset - line_start,
        })
    }

    /// Maps a source-aware byte range to zero-based line and byte-column positions.
    pub fn line_column_range(&self, span: SourceSpan) -> Option<SourceRange> {
        if span.source_id() != self.source_id || span.start() > span.end() {
            return None;
        }
        Some(SourceRange {
            start: self.line_column(span.start())?,
            end: self.line_column(span.end())?,
        })
    }
}

/// Resolves a stable module identity to its owned source text.
pub trait SourceProvider {
    fn resolve(&self, module: ModuleId) -> Option<SourceText>;
}
