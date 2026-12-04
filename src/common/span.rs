//! Source-aware positions and byte ranges shared by frontend contracts.

use crate::common::ids::SourceId;

/// A half-open byte range in one source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceSpan {
    source_id: SourceId,
    start: usize,
    end: usize,
}

impl SourceSpan {
    /// Creates a source span, panicking when `start` is greater than `end`.
    pub fn new(source_id: SourceId, start: usize, end: usize) -> Self {
        assert!(start <= end, "source span start must not exceed end");
        Self {
            source_id,
            start,
            end,
        }
    }

    /// Creates a source span when its byte range is ordered.
    pub fn try_new(source_id: SourceId, start: usize, end: usize) -> Option<Self> {
        (start <= end).then(|| Self::new(source_id, start, end))
    }

    pub const fn source_id(self) -> SourceId {
        self.source_id
    }

    pub const fn start(self) -> usize {
        self.start
    }

    pub const fn end(self) -> usize {
        self.end
    }
}

/// A zero-based line and UTF-8 byte-column position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourcePosition {
    pub line: usize,
    pub column: usize,
}

/// A half-open source range mapped to zero-based line and byte-column positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceRange {
    pub start: SourcePosition,
    pub end: SourcePosition,
}
