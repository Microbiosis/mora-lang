//! Structured compiler diagnostics shared by CLI, LSP, and frontend passes.

use crate::common::Span;
use crate::common::ids::SourceId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

/// A source range highlighted by a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub source_id: SourceId,
    pub span: Span,
    pub message: String,
    pub primary: bool,
}

impl Label {
    pub fn primary(source_id: SourceId, span: Span, message: impl Into<String>) -> Self {
        Self {
            source_id,
            span,
            message: message.into(),
            primary: true,
        }
    }

    pub fn secondary(source_id: SourceId, span: Span, message: impl Into<String>) -> Self {
        Self {
            source_id,
            span,
            message: message.into(),
            primary: false,
        }
    }
}

/// A machine-applicable replacement for a source range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub source_id: SourceId,
    pub span: Span,
    pub replacement: String,
    pub message: String,
}

impl Suggestion {
    pub fn new(
        source_id: SourceId,
        span: Span,
        replacement: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            source_id,
            span,
            replacement: replacement.into(),
            message: message.into(),
        }
    }
}

/// A stable diagnostic code with its severity, message, and related source data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub span: Span,
    pub labels: Vec<Label>,
    pub notes: Vec<String>,
    pub suggestions: Vec<Suggestion>,
}

impl Diagnostic {
    pub fn new(
        code: impl Into<String>,
        severity: Severity,
        message: impl Into<String>,
        span: Span,
    ) -> Self {
        Self {
            code: code.into(),
            severity,
            message: message.into(),
            span,
            labels: Vec::new(),
            notes: Vec::new(),
            suggestions: Vec::new(),
        }
    }
}
