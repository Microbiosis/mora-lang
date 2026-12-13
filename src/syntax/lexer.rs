//! Mora v2 lexer.
//!
//! [`lex`] produces significant tokens with owned text and source-aware byte
//! spans. The CST parser uses the lossless projection from the same scanner so
//! every source byte remains representable while CST construction is migrated.

mod keywords;
mod scan;

use crate::common::span::SourceSpan;

use super::kind::SyntaxKind;

pub use keywords::keyword;
pub(crate) use keywords::lossless_keyword;
pub use scan::lex;

/// Lexical classification for a significant v2 token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Identifier,
    IntLiteral,
    FloatLiteral,
    TypedIntLiteral,
    TypedFloatLiteral,
    StringLiteral,
    BytesLiteral,
    CharLiteral,
    Lifetime,

    Let,
    Mut,
    Fn,
    Mod,
    Use,
    Pub,
    Const,
    Struct,
    Enum,
    Trait,
    Impl,
    Dyn,
    If,
    Else,
    Loop,
    While,
    For,
    In,
    Match,
    Return,
    Break,
    Continue,
    Effect,
    Pure,
    Io,
    Async,
    Stm,
    Perform,
    Handle,
    Spawn,
    Channel,
    Select,
    Context,
    Sleep,
    Kernel,
    Shared,
    SyncThreads,
    Launch,
    Unpack,
    True,
    False,
    Nil,
    Type,
    Macro,
    Quote,
    Quasiquote,
    Self_,
    As,
    With,
    Where,

    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    Percent,
    Assign,
    EqEq,
    NotEq,
    Greater,
    Less,
    GreaterEq,
    LessEq,
    Shl,
    Shr,
    Caret,
    Pipe,
    PipeArrow,
    Bang,
    At,
    Arrow,
    FatArrow,
    Question,
    ColonColon,
    Backtick,
    CommaComma,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Dot,
    DotDot,
    DotDotDot,
    Comma,
    Colon,
    Semicolon,
    Amp,
    AmpMut,
    Hash,

    Whitespace,
    Newline,
    Comment,
    Error,
}

impl TokenKind {
    pub(crate) const fn is_trivia(self) -> bool {
        matches!(self, Self::Whitespace | Self::Newline | Self::Comment)
    }

    pub(crate) const fn legacy_syntax_kind(self) -> SyntaxKind {
        match self {
            Self::Identifier
            | Self::Let
            | Self::Const
            | Self::Struct
            | Self::Enum
            | Self::Trait
            | Self::Impl
            | Self::Dyn
            | Self::If
            | Self::Else
            | Self::Loop
            | Self::While
            | Self::For
            | Self::In
            | Self::Match
            | Self::Return
            | Self::Break
            | Self::Continue
            | Self::Effect
            | Self::Pure
            | Self::Io
            | Self::Async
            | Self::Stm
            | Self::Perform
            | Self::Handle
            | Self::Spawn
            | Self::Channel
            | Self::Select
            | Self::Context
            | Self::Sleep
            | Self::Kernel
            | Self::Shared
            | Self::SyncThreads
            | Self::Launch
            | Self::Unpack
            | Self::True
            | Self::False
            | Self::Nil
            | Self::Type
            | Self::Macro
            | Self::Quote
            | Self::Quasiquote
            | Self::Self_
            | Self::As
            | Self::With
            | Self::Where => SyntaxKind::Ident,
            Self::Mut => SyntaxKind::MutKw,
            Self::Fn => SyntaxKind::FnKw,
            Self::Mod => SyntaxKind::ModKw,
            Self::Use => SyntaxKind::UseKw,
            Self::Pub => SyntaxKind::PubKw,
            Self::IntLiteral => SyntaxKind::IntLit,
            Self::FloatLiteral => SyntaxKind::FloatLit,
            Self::TypedIntLiteral => SyntaxKind::TypedIntLit,
            Self::TypedFloatLiteral => SyntaxKind::TypedFloatLit,
            Self::StringLiteral => SyntaxKind::StringLit,
            Self::BytesLiteral => SyntaxKind::BytesLit,
            Self::CharLiteral => SyntaxKind::CharLit,
            Self::Lifetime => SyntaxKind::Lifetime,
            Self::Plus => SyntaxKind::Plus,
            Self::Minus => SyntaxKind::Minus,
            Self::Star => SyntaxKind::Star,
            Self::StarStar => SyntaxKind::StarStar,
            Self::Slash => SyntaxKind::Slash,
            Self::Percent => SyntaxKind::Percent,
            Self::Assign => SyntaxKind::Assign,
            Self::EqEq => SyntaxKind::EqEq,
            Self::NotEq => SyntaxKind::NotEq,
            Self::Greater => SyntaxKind::Greater,
            Self::Less => SyntaxKind::Less,
            Self::GreaterEq => SyntaxKind::GreaterEq,
            Self::LessEq => SyntaxKind::LessEq,
            Self::Shl => SyntaxKind::Shl,
            Self::Shr => SyntaxKind::Shr,
            Self::Caret => SyntaxKind::Caret,
            Self::Pipe => SyntaxKind::Pipe,
            Self::PipeArrow => SyntaxKind::PipeArrow,
            Self::Bang => SyntaxKind::Bang,
            Self::At => SyntaxKind::At,
            Self::Arrow => SyntaxKind::Arrow,
            Self::FatArrow => SyntaxKind::FatArrow,
            Self::Question => SyntaxKind::Question,
            Self::ColonColon => SyntaxKind::ColonColon,
            Self::Backtick => SyntaxKind::Backtick,
            Self::CommaComma => SyntaxKind::CommaComma,
            Self::LParen => SyntaxKind::LParen,
            Self::RParen => SyntaxKind::RParen,
            Self::LBracket => SyntaxKind::LBracket,
            Self::RBracket => SyntaxKind::RBracket,
            Self::LBrace => SyntaxKind::LBrace,
            Self::RBrace => SyntaxKind::RBrace,
            Self::Dot => SyntaxKind::Dot,
            Self::DotDot => SyntaxKind::DotDot,
            Self::DotDotDot => SyntaxKind::DotDotDot,
            Self::Comma => SyntaxKind::Comma,
            Self::Colon => SyntaxKind::Colon,
            Self::Semicolon => SyntaxKind::Semicolon,
            Self::Amp => SyntaxKind::Amp,
            Self::AmpMut => SyntaxKind::AmpMut,
            Self::Hash => SyntaxKind::Hash,
            Self::Error => SyntaxKind::Error,
            Self::Whitespace => SyntaxKind::Whitespace,
            Self::Newline => SyntaxKind::Newline,
            Self::Comment => SyntaxKind::Comment,
        }
    }
}

/// A significant v2 token and its exact source range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lexeme {
    pub kind: TokenKind,
    pub text: String,
    pub span: SourceSpan,
}

/// A lossless token used by CST construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LosslessLexeme<'a> {
    pub kind: SyntaxKind,
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
}

impl LosslessLexeme<'_> {
    pub fn len(self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(self) -> bool {
        self.end == self.start
    }
}

/// A lexical diagnostic with a byte offset and precise reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexicalError {
    pub offset: usize,
    pub message: String,
}

/// Returns every source byte as a token for lossless CST construction.
pub fn tokenize(source: &str) -> Vec<LosslessLexeme<'_>> {
    tokenize_with_errors(source).0
}

/// Returns the lossless token stream and lexical diagnostics under the v2 contract.
pub fn tokenize_with_errors(source: &str) -> (Vec<LosslessLexeme<'_>>, Vec<LexicalError>) {
    project(source, scan::scan(source, scan::ScanMode::V2Lossless))
}

/// Returns the legacy token stream used only by the mechanical migrator.
pub(crate) fn tokenize_legacy_with_errors(
    source: &str,
) -> (Vec<LosslessLexeme<'_>>, Vec<LexicalError>) {
    project(source, scan::scan(source, scan::ScanMode::LegacyLossless))
}

/// Returns every source byte as a token under the v2 lexical contract.
///
/// Comments are `//` and `/* */` only; `--` is two unary minus tokens.
/// Crate-internal: the formatter builds its CST through
/// [`super::parse_green_v2`], which is the single public v2 entry point.
pub(crate) fn tokenize_v2(source: &str) -> Vec<LosslessLexeme<'_>> {
    tokenize_v2_with_errors(source).0
}

/// Returns the v2-contract lossless token stream and lexical diagnostics.
pub(crate) fn tokenize_v2_with_errors(
    source: &str,
) -> (Vec<LosslessLexeme<'_>>, Vec<LexicalError>) {
    project(source, scan::scan(source, scan::ScanMode::V2Lossless))
}

fn project(
    source: &str,
    scanned: Vec<scan::ScannedToken>,
) -> (Vec<LosslessLexeme<'_>>, Vec<LexicalError>) {
    let mut tokens = Vec::with_capacity(scanned.len());
    let mut errors = Vec::new();
    for token in scanned {
        if let Some(message) = token.error {
            errors.push(LexicalError {
                offset: token.start,
                message,
            });
        }
        tokens.push(LosslessLexeme {
            kind: token.syntax_kind,
            start: token.start,
            end: token.end,
            text: &source[token.start..token.end],
        });
    }
    (tokens, errors)
}
