//! Public frontend type errors and their diagnostic formatter.

use crate::common::Span;
use crate::common::diagnostic::Diagnostic;

/// 类型错误 + 位置 + 修复建议（v0.05）
#[derive(Debug, Clone, PartialEq)]
pub struct TypeError {
    pub line: usize,
    pub column: usize,
    pub message: String,
    /// 期望的类型（可选）
    pub expected: Option<String>,
    /// 实际的类型（可选）
    pub actual: Option<String>,
    /// 修复建议（可选）
    pub hint: Option<String>,
    /// Full frontend diagnostic when the producer has one. Legacy type errors
    /// keep this empty; macro and HIR diagnostics must not be flattened.
    pub diagnostic: Option<Diagnostic>,
}

impl TypeError {
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            column: 0,
            message: message.into(),
            expected: None,
            actual: None,
            hint: None,
            diagnostic: None,
        }
    }

    pub(crate) fn from_diagnostic(diagnostic: Diagnostic) -> Self {
        Self {
            line: 0,
            column: 0,
            message: diagnostic.message.clone(),
            expected: None,
            actual: None,
            hint: None,
            diagnostic: Some(diagnostic),
        }
    }

    pub(crate) fn prefix_message(&mut self, prefix: &str) {
        self.message = format!("{prefix}{}", self.message);
        if let Some(diagnostic) = &mut self.diagnostic {
            diagnostic.message = format!("{prefix}{}", diagnostic.message);
        }
    }

    /// v0.05: 从 Span 构造 (line + column)
    pub fn from_span(span: &Span, message: impl Into<String>) -> Self {
        Self {
            line: span.line,
            column: span.column,
            message: message.into(),
            expected: None,
            actual: None,
            hint: None,
            diagnostic: None,
        }
    }

    /// v0.05: 从 Span + 详情构造
    pub fn from_span_with_detail(
        span: &Span,
        message: impl Into<String>,
        expected: impl Into<String>,
        actual: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            line: span.line,
            column: span.column,
            message: message.into(),
            expected: Some(expected.into()),
            actual: Some(actual.into()),
            hint: Some(hint.into()),
            diagnostic: None,
        }
    }

    /// 完整构造：定位 + 期望 + 实际 + 修复建议
    pub fn with_detail(
        line: usize,
        message: impl Into<String>,
        expected: impl Into<String>,
        actual: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            line,
            column: 0,
            message: message.into(),
            expected: Some(expected.into()),
            actual: Some(actual.into()),
            hint: Some(hint.into()),
            diagnostic: None,
        }
    }

    /// 加修复建议
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

/// 格式化错误信息（含修复建议）
pub fn format_error(err: &TypeError) -> String {
    // Source-projected errors keep the established line/column CLI rendering; the
    // structured `Diagnostic` stays available to LSP/JSON consumers via the field.
    if err.line == 0
        && let Some(diagnostic) = &err.diagnostic
    {
        let mut rendered = format!("{}: {}", diagnostic.code, diagnostic.message);
        for label in &diagnostic.labels {
            let kind = if label.primary {
                "primary"
            } else {
                "secondary"
            };
            rendered.push_str(&format!(
                "\n  {kind} {} at {}..{}: {}",
                label.span.source_id().get(),
                label.span.start(),
                label.span.end(),
                label.message
            ));
        }
        for note in &diagnostic.notes {
            rendered.push_str(&format!("\n  note: {note}"));
        }
        for suggestion in &diagnostic.suggestions {
            rendered.push_str(&format!(
                "\n  suggestion {} at {}..{}: {}",
                suggestion.span.source_id().get(),
                suggestion.span.start(),
                suggestion.span.end(),
                suggestion.message
            ));
        }
        return rendered;
    }
    // v0.104.6 D126：`line == 0` 表示这条诊断**没有可用的位置**（`Span::default()`），
    // 典型来源是约束求解阶段 —— `Constraint` 不携带 span，于是
    // `unify` 失败时只能报 `span: None`，一路渲染成「line 0」。
    // 「第 0 行」是误导性的（源码没有第 0 行），**宁可诚实说位置未知**。
    //
    // 根治方案（让 `Constraint` 携带 span、从构造点一路带到 unify）触及
    // 泛化/量化逻辑，风险高于本轮的其它改动，已记入 CHANGELOG D126 待办。
    let mut s = if err.line == 0 {
        "Type error (位置未跟踪)".to_string()
    } else if err.column > 0 {
        format!("Type error at line {}:{}", err.line, err.column)
    } else {
        format!("Type error at line {}", err.line)
    };
    s.push_str(&format!(": {}", err.message));
    if let (Some(exp), Some(act)) = (&err.expected, &err.actual) {
        s.push_str(&format!("\n  expected: {}", exp));
        s.push_str(&format!("\n  actual:   {}", act));
    }
    if let Some(hint) = &err.hint {
        s.push_str(&format!("\n  hint:     {}", hint));
    }
    s
}
