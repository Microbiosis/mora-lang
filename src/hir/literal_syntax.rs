//! CST 字面量解码：把无损 token 的原文还原为 `Literal`。
//!
//! 数字后缀（`8i8` / `255u8` / `1.5f16` / `2.0bf16`）、字符串转义、字符转义属于词法层语义，
//! 实现集中在 `crate::lexer` 的解码器里。这里**调用**它解码单个 token 原文，而不是再写一份
//! 转义/数值解析 —— 两份解码必然发散。
//!
//! 解码失败返回**词法层的原始诊断**（`Unknown numeric suffix` / `Invalid integer literal` /
//! `Char literal must contain exactly one character` 等），让 HIR 侧原样上报给用户，
//! 不在这里改写成另一套措辞。
//!
//! 收敛点：B5 退役 `旧前端` 时，`crate::lexer` 的解码器迁入 `src/syntax/`，
//! 本文件是它唯一的 HIR 侧调用点，迁移只改这一行依赖。

use crate::common::{Literal, Span};
use crate::lexer::{Lexer, TokenType};
use crate::syntax::SyntaxKind;

/// 解码一个字面量 token。`span` 是该 token 在源码中的位置。
///
/// 返回 `Err(词法诊断)` 表示：字面量非法（非法位宽后缀、越界、非法转义、多字符字符字面量等）。
/// 调用方必须把它上报为翻译错误，不能静默丢弃（否则父节点会把实参/操作数悄悄吃掉）。
pub fn parse_literal(
    kind: SyntaxKind,
    text: &str,
    span: Span,
) -> Result<Literal, crate::error::MoraError> {
    match kind {
        SyntaxKind::TrueKw => Ok(Literal::Bool(true, span)),
        SyntaxKind::FalseKw => Ok(Literal::Bool(false, span)),
        SyntaxKind::NilKw => Ok(Literal::Nil(span)),
        SyntaxKind::IntLit
        | SyntaxKind::FloatLit
        | SyntaxKind::TypedIntLit
        | SyntaxKind::TypedFloatLit
        | SyntaxKind::StringLit
        | SyntaxKind::BytesLit
        | SyntaxKind::CharLit => {
            let mut lexer = Lexer::new(text);
            let token = lexer.scan_tokens().into_iter().next().ok_or_else(|| {
                crate::error::MoraError::Parse(format!("Invalid literal: {text}"))
            })?;
            match token.token_type {
                TokenType::Int(value) => Ok(Literal::Int(value, span)),
                TokenType::Float(value) => Ok(Literal::Float(value, span)),
                TokenType::TypedInt(value, dtype) => {
                    if let Err(error) = dtype.check_int_range(value) {
                        return Err(crate::error::MoraError::Parse(format!(
                            "Invalid integer literal {text}: {error}"
                        )));
                    }
                    Ok(Literal::TypedInt(value, dtype, span))
                }
                TokenType::TypedFloat(value, dtype) => Ok(Literal::TypedFloat(value, dtype, span)),
                TokenType::String(value) => Ok(Literal::String(value, span)),
                TokenType::Bytes(value) => Ok(Literal::Bytes(value, span)),
                TokenType::Char(value) => Ok(Literal::Char(value, span)),
                // 词法层已经给出带原因的诊断（非法位宽后缀 / 越界 / 转义非法……），
                // 原样透传，避免 HIR 侧再造一套措辞。
                TokenType::Error(message) => Err(crate::error::MoraError::Parse(message)),
                other => Err(crate::error::MoraError::Parse(format!(
                    "Invalid literal {text}: unexpected token {other:?}",
                ))),
            }
        }
        _ => Err(crate::error::MoraError::Parse(format!(
            "Invalid literal token kind {kind:?}: {text}"
        ))),
    }
}

/// 该 `SyntaxKind` 是否是字面量 token。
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
