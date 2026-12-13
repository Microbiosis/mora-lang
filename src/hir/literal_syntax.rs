//! CST literal decoding delegates to the syntax layer's single decoder.

use super::error::HirParseError;
use crate::common::{Literal, Span};
use crate::syntax::SyntaxKind;

/// Decode one literal token, preserving the lexer-level diagnostic text.
pub fn parse_literal(kind: SyntaxKind, text: &str, span: Span) -> Result<Literal, HirParseError> {
    crate::syntax::literal::decode_literal(kind, text, span)
        .map_err(|message| HirParseError::new(message.to_string()))
}

/// Whether `kind` is a literal token.
pub fn is_literal_token(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::IntLit
            | SyntaxKind::FloatLit
            | SyntaxKind::TypedIntLit
            | SyntaxKind::TypedFloatLit
            | SyntaxKind::StringLit
            | SyntaxKind::BytesLit
            | SyntaxKind::CharLit
            | SyntaxKind::TrueKw
            | SyntaxKind::FalseKw
            | SyntaxKind::NilKw
    )
}
