//! HIR 翻译错误：带位置的结构化诊断。
//!
//! 翻译器（[crate::hir::lower::Lower]）只上报「无法确定语义」的构造，绝不猜测；
//! [crate::hir::parse_hir] 把全部错误汇总为 `Vec<HirLowerError>` 交给调用方。
//!
//! 位置口径：`span` 是 HIR 的 0 基行列（与 [crate::hir::span::HirSpan] 一致）；
//! [Display](std::fmt::Display) 排版成对外的 1 基行列，与 CLI 既有诊断文本逐字一致。
//! `span == None` 表示错误来自翻译前置闸（词法 / 规模超限），其消息已由
//! [crate::syntax::precheck_errors] 携带 1 基行列文本。

use std::fmt;

use crate::common::Span;
use crate::common::diagnostic::Diagnostic;

/// 一条 HIR 翻译错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HirLowerError {
    /// 节点文本自身的位置（0 基行列）；前置闸错误为 `None`。
    pub span: Option<Span>,
    /// 不含位置后缀的消息正文。
    pub message: String,
    /// 前端边界已经产生的结构化诊断；字符串错误没有此载荷。
    diagnostic: Option<Diagnostic>,
}

impl HirLowerError {
    /// 构造一条错误；`span` 用 HIR 的 0 基行列。
    pub fn new(span: Option<Span>, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
            diagnostic: None,
        }
    }

    /// 用已有边界诊断构造翻译错误，保留稳定代码与源码字节区间。
    pub(crate) fn from_diagnostic(diagnostic: Diagnostic, span: Option<Span>) -> Self {
        Self {
            span,
            message: diagnostic.message.clone(),
            diagnostic: Some(diagnostic),
        }
    }

    pub fn diagnostic(&self) -> Option<&Diagnostic> {
        self.diagnostic.as_ref()
    }

    /// 对外的 1 基行列；前置闸错误没有结构化位置时返回 `None`。
    pub fn external_position(&self) -> Option<(usize, usize)> {
        self.span.map(|span| (span.line + 1, span.column + 1))
    }
}

impl fmt::Display for HirLowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.external_position() {
            Some((line, column)) => write!(f, "{} at {line}:{column}", self.message),
            None => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for HirLowerError {}

/// HIR-local parse or kernel lowering error.
///
/// The bare decoder/kernel message remains available through [`Self::message`];
/// [`Display`](std::fmt::Display) preserves the historical parse-error prefix for
/// callers that render the error directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HirParseError {
    message: String,
}

impl HirParseError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Return the decoder or kernel message without the parse-error prefix.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for HirParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "parse error: {}", self.message)
    }
}

impl std::error::Error for HirParseError {}
