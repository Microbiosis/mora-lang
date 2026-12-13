//! Literal decoding shared by HIR lowering and the mechanical migrator.
//!
//! The production CST lexer classifies literal tokens; this module owns their
//! semantic decoding without depending on HIR, typechecking, or runtime layers.

use crate::common::{DType, Literal, Span};

use super::SyntaxKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiteralError(String);

impl LiteralError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for LiteralError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LiteralError {}

/// Decode one literal token and attach its original source position.
pub fn decode_literal(kind: SyntaxKind, text: &str, span: Span) -> Result<Literal, LiteralError> {
    match kind {
        SyntaxKind::TrueKw => Ok(Literal::Bool(true, span)),
        SyntaxKind::FalseKw => Ok(Literal::Bool(false, span)),
        SyntaxKind::NilKw => Ok(Literal::Nil(span)),
        SyntaxKind::IntLit
        | SyntaxKind::FloatLit
        | SyntaxKind::TypedIntLit
        | SyntaxKind::TypedFloatLit => decode_number(text).map(|value| value.with_span(span)),
        SyntaxKind::StringLit => decode_string(text).map(|value| Literal::String(value, span)),
        SyntaxKind::BytesLit => decode_bytes(text).map(|value| Literal::Bytes(value, span)),
        SyntaxKind::CharLit => decode_char(text).map(|value| Literal::Char(value, span)),
        other => Err(LiteralError::new(format!(
            "Invalid literal token kind {other:?}: {text}"
        ))),
    }
}

#[derive(Debug)]
enum NumberLiteral {
    Int(i64),
    Float(f64),
    TypedInt(i64, DType),
    TypedFloat(f64, DType),
}

impl NumberLiteral {
    fn with_span(self, span: Span) -> Literal {
        match self {
            Self::Int(value) => Literal::Int(value, span),
            Self::Float(value) => Literal::Float(value, span),
            Self::TypedInt(value, dtype) => Literal::TypedInt(value, dtype, span),
            Self::TypedFloat(value, dtype) => Literal::TypedFloat(value, dtype, span),
        }
    }
}

fn decode_number(text: &str) -> Result<NumberLiteral, LiteralError> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'_') {
        index += 1;
    }

    let mut has_dot = false;
    if index + 1 < bytes.len() && bytes[index] == b'.' && bytes[index + 1].is_ascii_digit() {
        has_dot = true;
        index += 1;
        while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'_') {
            index += 1;
        }
    }

    let mut has_exp = false;
    if index < bytes.len() && matches!(bytes[index], b'e' | b'E') {
        has_exp = true;
        index += 1;
        if index < bytes.len() && matches!(bytes[index], b'+' | b'-') {
            index += 1;
        }
        if index >= bytes.len() || !bytes[index].is_ascii_digit() {
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            return Err(LiteralError::new(format!(
                "Invalid exponent in float literal: {text}"
            )));
        }
        while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'_') {
            index += 1;
        }
    }

    let raw_number = &text[..index];
    let suffix = &text[index..];
    if !suffix
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(LiteralError::new(format!(
            "Invalid numeric literal: {text}"
        )));
    }
    let number_bytes = raw_number.as_bytes();
    for (offset, byte) in number_bytes.iter().enumerate() {
        if *byte == b'_'
            && (offset == 0
                || offset + 1 == number_bytes.len()
                || !number_bytes[offset - 1].is_ascii_digit()
                || !number_bytes[offset + 1].is_ascii_digit())
        {
            return Err(LiteralError::new(format!(
                "Invalid numeric literal: {text}"
            )));
        }
    }
    let clean_number: String = raw_number.chars().filter(|ch| *ch != '_').collect();

    if suffix.is_empty() {
        if has_dot || has_exp {
            let value = clean_number
                .parse::<f64>()
                .map_err(|_| LiteralError::new(format!("Invalid float literal: {text}")))?;
            check_float_range(&clean_number, value)?;
            return Ok(NumberLiteral::Float(value));
        }
        let value = clean_number
            .parse::<i64>()
            .map_err(|_| LiteralError::new(integer_range_message(&clean_number)))?;
        return Ok(NumberLiteral::Int(value));
    }

    let suffix = suffix.to_ascii_lowercase();
    match suffix.as_str() {
        "f" | "f16" | "f32" | "f64" | "bf16" | "fp8" | "fp8_e4m3" | "fp8e4m3" | "fp8_e5m2"
        | "fp8e5m2" => {
            let value = clean_number
                .parse::<f64>()
                .map_err(|_| LiteralError::new(format!("Invalid float literal: {text}")))?;
            check_float_range(&clean_number, value)?;
            let dtype = DType::from_literal_suffix(&suffix).expect("valid float suffix");
            if dtype == DType::F64 {
                Ok(NumberLiteral::Float(value))
            } else {
                Ok(NumberLiteral::TypedFloat(dtype.quantize_f64(value), dtype))
            }
        }
        "i" | "i4" | "i8" | "i16" | "i32" | "i64" | "u" | "u8" | "u16" | "u32" | "u64" => {
            if has_dot || has_exp {
                return Err(LiteralError::new(format!(
                    "Float literal cannot have integer suffix: {text}"
                )));
            }
            let value = clean_number
                .parse::<i64>()
                .map_err(|_| LiteralError::new(format!("Invalid integer literal: {text}")))?;
            let dtype = DType::from_literal_suffix(&suffix).expect("valid integer suffix");
            dtype
                .check_int_range(value)
                .map_err(|_| LiteralError::new(format!("Invalid integer literal: {text}")))?;
            if matches!(suffix.as_str(), "i" | "i64" | "u") {
                Ok(NumberLiteral::Int(value))
            } else {
                Ok(NumberLiteral::TypedInt(value, dtype))
            }
        }
        _ => Err(LiteralError::new(format!(
            "Unknown numeric suffix '{suffix}' in literal: {text}"
        ))),
    }
}

fn integer_range_message(clean_number: &str) -> String {
    let shown = if clean_number.len() > 24 {
        format!("{}… ({} 位)", &clean_number[..24], clean_number.len())
    } else {
        clean_number.to_string()
    };
    format!(
        "Integer literal out of range: {shown} exceeds i64 max (9223372036854775807). \
         Use a float literal (e.g. `.0` or `1e...`) or `std/math/bigint`."
    )
}

fn check_float_range(text: &str, value: f64) -> Result<(), LiteralError> {
    let has_nonzero_digit = text.chars().any(|ch| ('1'..='9').contains(&ch));
    if value.is_infinite() {
        let shown = if text.len() > 24 {
            format!("{}… ({} 位)", &text[..24], text.len())
        } else {
            text.to_string()
        };
        return Err(LiteralError::new(format!(
            "Float literal out of range: {shown} exceeds f64 max (~1.797e308). \
             Use `std/math/bigint` for exact arbitrary-precision integers."
        )));
    }
    if value == 0.0 && has_nonzero_digit {
        return Err(LiteralError::new(format!(
            "Float literal out of range: {text} underflows to 0 (f64 min normal ~2.2e-308)"
        )));
    }
    Ok(())
}

fn decode_string(text: &str) -> Result<String, LiteralError> {
    let mut chars = text.chars();
    if chars.next() != Some('"') {
        return Err(LiteralError::new("Unterminated string"));
    }
    let mut value = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Ok(value),
            '\\' => {
                let escaped = chars
                    .next()
                    .ok_or_else(|| LiteralError::new("Unterminated string"))?;
                match escaped {
                    '"' => value.push('"'),
                    '\\' => value.push('\\'),
                    'n' => value.push('\n'),
                    't' => value.push('\t'),
                    'r' => value.push('\r'),
                    '0' => value.push('\0'),
                    other => {
                        value.push('\\');
                        value.push(other);
                    }
                }
            }
            '\n' | '\r' => return Err(LiteralError::new("Unterminated string")),
            other if other.is_control() && !matches!(other, '\t') => {
                return Err(LiteralError::new("control character in string literal"));
            }
            other => value.push(other),
        }
    }
    Err(LiteralError::new("Unterminated string"))
}

fn decode_bytes(text: &str) -> Result<Vec<u8>, LiteralError> {
    let mut chars = text.chars();
    if chars.next() != Some('b') || chars.next() != Some('"') {
        return Err(LiteralError::new("Unterminated byte string"));
    }
    let mut value = Vec::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Ok(value),
            '\\' => {
                let escaped = chars
                    .next()
                    .ok_or_else(|| LiteralError::new("Unterminated byte string"))?;
                match escaped {
                    '"' => value.push(b'"'),
                    '\'' => value.push(b'\''),
                    '\\' => value.push(b'\\'),
                    'n' => value.push(b'\n'),
                    'r' => value.push(b'\r'),
                    't' => value.push(b'\t'),
                    '0' => value.push(0),
                    'x' => {
                        let high =
                            chars.next().and_then(|ch| ch.to_digit(16)).ok_or_else(|| {
                                LiteralError::new("Invalid \\xHH escape in byte literal")
                            })?;
                        let low = chars.next().and_then(|ch| ch.to_digit(16)).ok_or_else(|| {
                            LiteralError::new("Invalid \\xHH escape in byte literal")
                        })?;
                        value.push(((high << 4) | low) as u8);
                    }
                    other => {
                        return Err(LiteralError::new(format!(
                            "Unsupported byte escape '\\{other}'"
                        )));
                    }
                }
            }
            '\n' | '\r' => return Err(LiteralError::new("Unterminated byte string")),
            other if !other.is_ascii() => {
                return Err(LiteralError::new(
                    "Byte literal may only contain ASCII characters or \\xHH escapes",
                ));
            }
            other if other.is_control() && other != '\t' => {
                return Err(LiteralError::new("control character in byte literal"));
            }
            other => value.push(other as u8),
        }
    }
    Err(LiteralError::new("Unterminated byte string"))
}

fn decode_char(text: &str) -> Result<char, LiteralError> {
    let mut chars = text.chars().peekable();
    if chars.next() != Some('\'') {
        return Err(LiteralError::new("Unterminated char literal"));
    }
    let value = if chars.peek() == Some(&'\\') {
        chars.next();
        let escaped = chars
            .next()
            .ok_or_else(|| LiteralError::new("Unterminated char escape"))?;
        match escaped {
            '\'' => '\'',
            '\\' => '\\',
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            other => {
                return Err(LiteralError::new(format!(
                    "Unsupported char escape '\\{other}'"
                )));
            }
        }
    } else {
        let Some(value) = chars.next() else {
            return Err(LiteralError::new("Unterminated char literal"));
        };
        value
    };
    if chars.next() != Some('\'') {
        return Err(LiteralError::new(
            "Char literal must contain exactly one character",
        ));
    }
    Ok(value)
}
