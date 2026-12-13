//! Structured diagnostics for mechanical source migration.

use std::fmt;

/// A half-open byte range in either the old or migrated source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MigrationSpan {
    pub start: usize,
    pub end: usize,
}

impl MigrationSpan {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub const fn len(self) -> usize {
        self.end - self.start
    }

    pub const fn is_empty(self) -> bool {
        self.start == self.end
    }
}

/// A migration failure with locations in both source versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationDiagnostic {
    pub old_span: MigrationSpan,
    pub new_span: MigrationSpan,
    pub reason: String,
}

impl fmt::Display for MigrationDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (old {}..{}, new {}..{})",
            self.reason,
            self.old_span.start,
            self.old_span.end,
            self.new_span.start,
            self.new_span.end
        )
    }
}

impl std::error::Error for MigrationDiagnostic {}
