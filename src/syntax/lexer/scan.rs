//! Byte-oriented scanner shared by the v2 and lossless lexer views.

use super::keywords;
use super::{Lexeme, TokenKind};
use crate::common::ids::SourceId;
use crate::common::span::SourceSpan;
use crate::syntax::kind::SyntaxKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanMode {
    /// Significant-token v2 lexing (`lex`): v2 keyword kinds, trivia omitted.
    V2,
    /// Lossless projection of the v2 lexical contract for CST construction:
    /// `//` and `/* */` are the only comments and `--` is two unary minus
    /// tokens, while keyword classification stays on the table the resilient
    /// parser consumes until the production cutover.
    V2Lossless,
    /// Lossless projection that still accepts the removed `--` line comment.
    LegacyLossless,
}

pub(super) struct ScannedToken {
    pub kind: TokenKind,
    pub syntax_kind: SyntaxKind,
    pub start: usize,
    pub end: usize,
    pub error: Option<String>,
}

/// Lexes significant v2 tokens, omitting whitespace and comments.
pub fn lex(source: &str, source_id: SourceId) -> Vec<Lexeme> {
    scan(source, ScanMode::V2)
        .into_iter()
        .filter(|token| !token.kind.is_trivia())
        .map(|token| Lexeme {
            kind: token.kind,
            text: source[token.start..token.end].to_string(),
            span: SourceSpan::new(source_id, token.start, token.end),
        })
        .collect()
}

pub(super) fn scan(source: &str, mode: ScanMode) -> Vec<ScannedToken> {
    let mut scanner = Scanner {
        source,
        mode,
        pos: 0,
        out: Vec::new(),
    };
    while scanner.pos < source.len() {
        scanner.next_token();
    }
    scanner.out
}

struct Scanner<'a> {
    source: &'a str,
    mode: ScanMode,
    pos: usize,
    out: Vec<ScannedToken>,
}

impl<'a> Scanner<'a> {
    fn peek(&self, offset: usize) -> Option<char> {
        self.source[self.pos..].chars().nth(offset)
    }

    fn starts_with(&self, pattern: &str) -> bool {
        self.source[self.pos..].starts_with(pattern)
    }

    fn bump_char(&mut self) -> char {
        let ch = self.source[self.pos..]
            .chars()
            .next()
            .expect("scanner position must be on a UTF-8 boundary");
        self.pos += ch.len_utf8();
        ch
    }

    fn emit(&mut self, kind: TokenKind, start: usize) {
        self.emit_with_syntax_kind(kind, kind.legacy_syntax_kind(), start, None);
    }

    fn emit_with_syntax_kind(
        &mut self,
        kind: TokenKind,
        syntax_kind: SyntaxKind,
        start: usize,
        error: Option<String>,
    ) {
        debug_assert!(self.pos > start, "scanner must always advance");
        self.out.push(ScannedToken {
            kind,
            syntax_kind,
            start,
            end: self.pos,
            error,
        });
    }

    fn emit_error(&mut self, start: usize, message: impl Into<String>) {
        self.emit_with_syntax_kind(
            TokenKind::Error,
            SyntaxKind::Error,
            start,
            Some(message.into()),
        );
    }

    fn next_token(&mut self) {
        let start = self.pos;
        let ch = self.source[self.pos..]
            .chars()
            .next()
            .expect("scanner position must be on a UTF-8 boundary");

        if ch == '\n' || ch == '\r' {
            if ch == '\r' && self.peek(1) == Some('\n') {
                self.pos += 2;
            } else {
                self.bump_char();
            }
            self.emit(TokenKind::Newline, start);
            return;
        }

        if matches!(ch, ' ' | '\t' | '\u{0b}' | '\u{0c}') {
            while matches!(self.peek(0), Some(' ' | '\t' | '\u{0b}' | '\u{0c}')) {
                self.bump_char();
            }
            self.emit(TokenKind::Whitespace, start);
            return;
        }

        if self.starts_with("/*") {
            self.scan_block_comment(start);
            return;
        }
        if self.starts_with("//")
            || (self.mode == ScanMode::LegacyLossless && self.starts_with("--"))
        {
            self.scan_line_comment(start);
            return;
        }

        if ch == 'b' && self.peek(1) == Some('"') {
            self.scan_bytes(start);
            return;
        }
        if ch == '"' {
            self.scan_string(start);
            return;
        }
        if ch == '\'' {
            self.scan_char_or_lifetime(start);
            return;
        }
        if ch.is_ascii_digit() {
            self.scan_number(start);
            return;
        }
        if is_ident_start(ch) {
            self.scan_identifier(start);
            return;
        }

        self.scan_operator(start, ch);
    }

    fn scan_line_comment(&mut self, start: usize) {
        while self.peek(0).is_some_and(|ch| ch != '\n' && ch != '\r') {
            self.bump_char();
        }
        self.emit(TokenKind::Comment, start);
    }

    fn scan_block_comment(&mut self, start: usize) {
        self.pos += 2;
        let mut depth = 1usize;
        while self.peek(0).is_some() {
            if self.starts_with("/*") {
                self.pos += 2;
                depth += 1;
            } else if self.starts_with("*/") {
                self.pos += 2;
                depth -= 1;
                if depth == 0 {
                    self.emit(TokenKind::Comment, start);
                    return;
                }
            } else {
                self.bump_char();
            }
        }
        self.emit_error(start, "Unterminated block comment");
    }

    fn scan_identifier(&mut self, start: usize) {
        while self.peek(0).is_some_and(is_ident_continue) {
            self.bump_char();
        }
        let text = &self.source[start..self.pos];
        match self.mode {
            ScanMode::V2 => {
                let kind = keywords::keyword(text).unwrap_or(TokenKind::Identifier);
                self.emit_with_syntax_kind(kind, SyntaxKind::Ident, start, None);
            }
            ScanMode::V2Lossless => {
                let kind = keywords::lossless_keyword(text).unwrap_or(SyntaxKind::Ident);
                self.emit_with_syntax_kind(TokenKind::Identifier, kind, start, None);
            }
            ScanMode::LegacyLossless => {
                let kind = keywords::legacy_keyword(text).unwrap_or(SyntaxKind::Ident);
                self.emit_with_syntax_kind(TokenKind::Identifier, kind, start, None);
            }
        }
    }

    fn scan_char_error_tail(&mut self) {
        while let Some(ch) = self.peek(0) {
            if ch == '\n' || ch == '\r' {
                break;
            }
            self.bump_char();
            if ch == '\'' {
                break;
            }
        }
    }

    fn scan_char_or_lifetime(&mut self, start: usize) {
        self.bump_char();
        if self.peek(0) == Some('\\') {
            let escaped = self.peek(1);
            let closed = self.peek(2) == Some('\'');
            match escaped {
                Some('n' | 't' | 'r' | '0' | '\\' | '\'') if closed => {
                    self.bump_char();
                    self.bump_char();
                    self.bump_char();
                    self.emit(TokenKind::CharLiteral, start);
                    return;
                }
                Some(other) if closed => {
                    self.bump_char();
                    self.bump_char();
                    self.bump_char();
                    self.emit_error(start, format!("Unsupported char escape '\\{other}'"));
                    return;
                }
                _ => {}
            }
            self.scan_char_error_tail();
            self.emit_error(start, "Unterminated char literal");
            return;
        }

        if self.peek(0).is_some_and(|ch| ch != '\'') && self.peek(1) == Some('\'') {
            self.bump_char();
            self.bump_char();
            self.emit(TokenKind::CharLiteral, start);
            return;
        }

        if self.peek(0).is_some_and(|ch| ch.is_ascii_alphabetic()) {
            while self.peek(0).is_some_and(is_ident_continue) {
                self.bump_char();
            }
            if self.peek(0) != Some('\'') {
                self.emit(TokenKind::Lifetime, start);
                return;
            }
        }

        self.scan_char_error_tail();
        self.emit_error(start, "Char literal must contain exactly one character");
    }

    fn scan_string(&mut self, start: usize) {
        self.bump_char();
        let mut terminated = false;
        while let Some(ch) = self.peek(0) {
            if ch == '\n' || ch == '\r' {
                break;
            }
            self.bump_char();
            if ch == '\\'
                && self
                    .peek(0)
                    .is_some_and(|next| next != '\n' && next != '\r')
            {
                self.bump_char();
            } else if ch == '"' {
                terminated = true;
                break;
            }
        }
        if terminated {
            self.emit(TokenKind::StringLiteral, start);
        } else {
            self.emit_error(start, "Unterminated string");
        }
    }

    fn scan_bytes(&mut self, start: usize) {
        self.pos += 2;
        let mut terminated = false;
        while let Some(ch) = self.peek(0) {
            if ch == '\n' || ch == '\r' {
                break;
            }
            self.bump_char();
            if ch == '\\'
                && self
                    .peek(0)
                    .is_some_and(|next| next != '\n' && next != '\r')
            {
                self.bump_char();
            } else if ch == '"' {
                terminated = true;
                break;
            }
        }
        if terminated {
            self.emit(TokenKind::BytesLiteral, start);
        } else {
            self.emit_error(start, "Unterminated byte string");
        }
    }

    fn scan_number(&mut self, start: usize) {
        while self
            .peek(0)
            .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
        {
            self.bump_char();
        }
        let mut is_float = false;
        if self.peek(0) == Some('.')
            && !self.starts_with("..")
            && self.peek(1).is_some_and(|ch| ch.is_ascii_digit())
        {
            is_float = true;
            self.bump_char();
            while self
                .peek(0)
                .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
            {
                self.bump_char();
            }
        }
        if matches!(self.peek(0), Some('e' | 'E')) {
            let saved = self.pos;
            self.bump_char();
            if matches!(self.peek(0), Some('+' | '-')) {
                self.bump_char();
            }
            if self.peek(0).is_some_and(|ch| ch.is_ascii_digit()) {
                is_float = true;
                while self.peek(0).is_some_and(|ch| ch.is_ascii_digit()) {
                    self.bump_char();
                }
            } else {
                self.pos = saved;
            }
        }

        let suffix_start = self.pos;
        if self.peek(0).is_some_and(|ch| ch.is_ascii_alphabetic()) {
            while self
                .peek(0)
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                self.bump_char();
            }
        }
        let has_suffix = self.pos > suffix_start;
        let kind = match (is_float, has_suffix) {
            (false, false) => TokenKind::IntLiteral,
            (true, false) => TokenKind::FloatLiteral,
            (false, true) => TokenKind::TypedIntLiteral,
            (true, true) => TokenKind::TypedFloatLiteral,
        };
        self.emit(kind, start);
    }

    fn scan_operator(&mut self, start: usize, ch: char) {
        let kind = if self.starts_with("...") {
            self.pos += 3;
            TokenKind::DotDotDot
        } else if self.starts_with("..") {
            self.pos += 2;
            TokenKind::DotDot
        } else if self.starts_with("**") {
            self.pos += 2;
            TokenKind::StarStar
        } else if self.starts_with("->") {
            self.pos += 2;
            TokenKind::Arrow
        } else if self.starts_with("=>") {
            self.pos += 2;
            TokenKind::FatArrow
        } else if self.starts_with("==") {
            self.pos += 2;
            TokenKind::EqEq
        } else if self.starts_with("!=") {
            self.pos += 2;
            TokenKind::NotEq
        } else if self.starts_with(">>") {
            self.pos += 2;
            TokenKind::Shr
        } else if self.starts_with(">=") {
            self.pos += 2;
            TokenKind::GreaterEq
        } else if self.starts_with("<<") {
            self.pos += 2;
            TokenKind::Shl
        } else if self.starts_with("<=") {
            self.pos += 2;
            TokenKind::LessEq
        } else if self.starts_with("|>") {
            self.pos += 2;
            TokenKind::PipeArrow
        } else if self.starts_with("::") {
            self.pos += 2;
            TokenKind::ColonColon
        } else if self.starts_with(",,") {
            self.pos += 2;
            TokenKind::CommaComma
        } else if self.starts_with("&mut")
            && !self.source[self.pos + 4..]
                .chars()
                .next()
                .is_some_and(is_ident_continue)
        {
            self.pos += 4;
            TokenKind::AmpMut
        } else {
            let kind = match ch {
                '+' => TokenKind::Plus,
                '-' => TokenKind::Minus,
                '*' => TokenKind::Star,
                '/' => TokenKind::Slash,
                '%' => TokenKind::Percent,
                '=' => TokenKind::Assign,
                '>' => TokenKind::Greater,
                '<' => TokenKind::Less,
                '^' => TokenKind::Caret,
                '|' => TokenKind::Pipe,
                '&' => TokenKind::Amp,
                '!' => TokenKind::Bang,
                '@' => TokenKind::At,
                '?' => TokenKind::Question,
                '`' => TokenKind::Backtick,
                '(' => TokenKind::LParen,
                ')' => TokenKind::RParen,
                '[' => TokenKind::LBracket,
                ']' => TokenKind::RBracket,
                '{' => TokenKind::LBrace,
                '}' => TokenKind::RBrace,
                '.' => TokenKind::Dot,
                ',' => TokenKind::Comma,
                ':' => TokenKind::Colon,
                ';' => TokenKind::Semicolon,
                '#' => TokenKind::Hash,
                _ => TokenKind::Error,
            };
            self.bump_char();
            kind
        };
        self.emit(kind, start);
    }
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}
