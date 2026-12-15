//! Structured diagnostics and external span projection for the bidirectional core.

use crate::common::Span;
use crate::common::diagnostic::{Diagnostic, Label, Severity};
use crate::common::ids::SourceId;
use crate::common::span::SourceSpan;
use crate::common::type_error::TypeError;
use crate::typeck::solver::error::TypeError as HmTypeError;

use super::{CoreError, CoreErrorKind};

impl CoreError {
    /// Stable diagnostic code (`E3001`..`E3005`).
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// Project this core error into a structured frontend [`Diagnostic`].
    pub fn into_diagnostic(&self) -> Diagnostic {
        let span = self
            .source_span
            .unwrap_or_else(|| SourceSpan::new(SourceId::new(0), 0, 0));
        let message = self.message().to_string();
        let mut diagnostic = Diagnostic::new(self.code(), Severity::Error, message.clone(), span);
        if let Some(primary) = self.source_span {
            diagnostic.labels.push(Label::primary(primary, message));
        }
        diagnostic
    }

    /// Project this core error into the public [`TypeError`] carrier, preserving
    /// 1-based line/column coordinates alongside the structured [`Diagnostic`].
    pub fn into_type_error(&self) -> TypeError {
        let diagnostic = self.into_diagnostic();
        let ext = external_span(self.span);
        let mut error = TypeError::from_span(&ext, diagnostic.message.clone());
        error.diagnostic = Some(diagnostic);
        error
    }

    pub(super) fn message(&self) -> &str {
        match &self.kind {
            CoreErrorKind::UnsupportedHir(detail)
            | CoreErrorKind::MalformedHir(detail)
            | CoreErrorKind::TypeError(detail)
            | CoreErrorKind::AnyNotAllowed(detail) => detail,
        }
    }
}

/// Build a structured diagnostic for a solver error that has source provenance.
pub(crate) fn hm_error_diagnostic(
    error: &HmTypeError,
    external: &TypeError,
    source_span: SourceSpan,
) -> Diagnostic {
    let message = external.message.clone();
    let mut diagnostic =
        Diagnostic::new(error.code(), Severity::Error, message.clone(), source_span);
    diagnostic.labels.push(Label::primary(source_span, message));
    if let Some(expected) = &external.expected {
        diagnostic.notes.push(format!("expected: {expected}"));
    }
    if let Some(actual) = &external.actual {
        diagnostic.notes.push(format!("actual: {actual}"));
    }
    if let Some(hint) = &external.hint {
        diagnostic.notes.push(format!("hint: {hint}"));
    }
    diagnostic
}

/// Convert 0-based HIR line/column coordinates to 1-based external diagnostic coordinates.
pub(crate) fn external_span(span: Span) -> Span {
    Span::new(span.line + 1, span.column + 1)
}

/// Convert all embedded HIR spans inside a solver [`HmTypeError`] to 1-based coordinates.
pub(crate) fn externalize_hm_error(error: HmTypeError) -> HmTypeError {
    use HmTypeError::*;
    match error {
        UnboundVariable { name, span } => UnboundVariable {
            name,
            span: external_span(span),
        },
        DuplicateNominalType {
            kind,
            name,
            first,
            duplicate,
        } => DuplicateNominalType {
            kind,
            name,
            first: first.map(external_span),
            duplicate: duplicate.map(external_span),
        },
        ArityMismatch {
            expected,
            actual,
            span,
        } => ArityMismatch {
            expected,
            actual,
            span: external_span(span),
        },
        NotAClosure { found, span } => NotAClosure {
            found,
            span: external_span(span),
        },
        UnificationFailure {
            expected,
            got,
            span,
        } => UnificationFailure {
            expected,
            got,
            span: span.map(external_span),
        },
        OccursCheck { var, with_ty, span } => OccursCheck {
            var,
            with_ty,
            span: span.map(external_span),
        },
        GeneralizationFailed { reason, span } => GeneralizationFailed {
            reason,
            span: span.map(external_span),
        },
        InvalidLiteral { what, value, span } => InvalidLiteral {
            what,
            value,
            span: span.map(external_span),
        },
        EffectRowMismatch {
            expected,
            got,
            span,
        } => EffectRowMismatch {
            expected,
            got,
            span: span.map(external_span),
        },
        NonExhaustiveMatch { span } => NonExhaustiveMatch {
            span: span.map(external_span),
        },
        DictValueTypeMismatch {
            key,
            expected,
            got,
            span,
        } => DictValueTypeMismatch {
            key,
            expected,
            got,
            span: span.map(external_span),
        },
        ListElementTypeMismatch {
            index,
            expected,
            got,
            span,
        } => ListElementTypeMismatch {
            index,
            expected,
            got,
            span: span.map(external_span),
        },
        UnsatisfiedDimConstraint {
            constraint,
            context,
            span,
        } => UnsatisfiedDimConstraint {
            constraint,
            context,
            span: span.map(external_span),
        },
        ConflictingTraitOutParamImpl {
            trait_name,
            first_out,
            second_out,
            span,
        } => ConflictingTraitOutParamImpl {
            trait_name,
            first_out,
            second_out,
            span: span.map(external_span),
        },
        InvalidEinsumSpec { spec, reason, span } => InvalidEinsumSpec {
            spec,
            reason,
            span: span.map(external_span),
        },
        WithHint { inner, hint } => WithHint {
            inner: Box::new(externalize_hm_error(*inner)),
            hint,
        },
    }
}
