//! 无损词法器：对任意输入产出**完全覆盖**的 token 序列。
//!
//! 与 `crate::lexer`（parser 使用、`Vec<char>` 定位、默认丢弃空白）不同，本词法器
//! 以字节偏移定位并保留全部 trivia，满足不变量：
//!
//! `tokenize(src).iter().map(text).collect::<String>() == src`
//!
//! 该不变量对**任意**输入成立：无法归类的字节一律产出至少消费一个字符的 `Error` token，
//! 因此扫描总是前进、永不丢字节（编辑器打字中途的残缺源码同样满足）。

use super::kind::SyntaxKind;

/// 一条词法诊断：字节偏移 + 精确原因。
///
/// 词法错误本身仍以 SyntaxKind::Error token 落进绿树（保持无损与容错），
/// 这里额外保留「为什么错」——管线在构造 CST 之前就把它们变成可读诊断，
/// 而不是退化成无信息量的「Unexpected character」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexicalError {
    pub offset: usize,
    pub message: String,
}

/// 一个词法单元：种类 + 源字节区间 `[start, end)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lexeme {
    pub kind: SyntaxKind,
    pub start: usize,
    pub end: usize,
}

impl Lexeme {
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start..self.end]
    }

    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end == self.start
    }
}

struct Scanner<'a> {
    src: &'a str,
    pos: usize,
    out: Vec<Lexeme>,
    errors: Vec<LexicalError>,
}

/// 只取词法 token（诊断丢弃）。需要诊断时用 tokenize_with_errors。
pub fn tokenize(src: &str) -> Vec<Lexeme> {
    tokenize_with_errors(src).0
}

/// 词法 token + 词法诊断（错误原因保留在第二个返回值里）。
pub fn tokenize_with_errors(src: &str) -> (Vec<Lexeme>, Vec<LexicalError>) {
    let mut sc = Scanner {
        src,
        pos: 0,
        out: Vec::new(),
        errors: Vec::new(),
    };
    while sc.pos < src.len() {
        sc.next_token();
    }
    (sc.out, sc.errors)
}

impl<'a> Scanner<'a> {
    fn peek(&self, offset: usize) -> Option<char> {
        self.src[self.pos..].chars().nth(offset)
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.src[self.pos..].starts_with(pat)
    }

    fn emit(&mut self, kind: SyntaxKind, start: usize) {
        debug_assert!(self.pos > start, "scanner must always advance");
        self.out.push(Lexeme {
            kind,
            start,
            end: self.pos,
        });
    }

    /// 发出一个错误 token，并记录精确原因（供 precheck 变成可读诊断）。
    fn emit_error(&mut self, start: usize, message: impl Into<String>) {
        self.errors.push(LexicalError {
            offset: start,
            message: message.into(),
        });
        self.emit(SyntaxKind::Error, start);
    }

    /// 非法字符字面量的恢复扫描：消费到闭合单引号（含）或行尾为止。
    fn scan_char_error_tail(&mut self) {
        while let Some(c) = self.peek(0) {
            if c == '\n' || c == '\r' {
                break;
            }
            self.bump_char();
            if c == '\'' {
                break;
            }
        }
    }

    fn bump_char(&mut self) -> usize {
        let ch = self.src[self.pos..].chars().next().unwrap_or(' ');
        self.pos += ch.len_utf8();
        ch.len_utf8()
    }

    fn next_token(&mut self) {
        let start = self.pos;
        let ch = self.src[self.pos..].chars().next().unwrap_or(' ');

        // trivia
        if ch == '\n' || ch == '\r' {
            if ch == '\r' && self.peek(1) == Some('\n') {
                self.pos += 2;
            } else {
                self.pos += 1;
            }
            self.emit(SyntaxKind::Newline, start);
            return;
        }
        if ch == ' ' || ch == '\t' || ch == '\u{0b}' || ch == '\u{0c}' {
            while matches!(self.peek(0), Some(' ' | '\t' | '\u{0b}' | '\u{0c}')) {
                self.bump_char();
            }
            self.emit(SyntaxKind::Whitespace, start);
            return;
        }
        if self.starts_with("--") {
            while let Some(c) = self.peek(0) {
                if c == '\n' || c == '\r' {
                    break;
                }
                self.bump_char();
            }
            self.emit(SyntaxKind::Comment, start);
            return;
        }

        // 字节串字面量 b"..."
        if ch == 'b' && self.peek(1) == Some('"') {
            self.bump_char(); // b
            self.bump_char(); // "
            let mut terminated = false;
            while let Some(c) = self.peek(0) {
                if c == '\n' || c == '\r' {
                    break;
                }
                self.bump_char();
                if c == '\\' && self.peek(0).is_some_and(|n| n != '\n' && n != '\r') {
                    self.bump_char();
                } else if c == '"' {
                    terminated = true;
                    break;
                }
            }
            if terminated {
                self.emit(SyntaxKind::BytesLit, start);
            } else {
                self.emit_error(start, "Unterminated byte string");
            }
            return;
        }

        // 字符串
        if ch == '"' {
            self.bump_char();
            let mut terminated = false;
            while let Some(c) = self.peek(0) {
                if c == '\n' || c == '\r' {
                    break;
                }
                self.bump_char();
                if c == '\\' && self.peek(0).is_some_and(|n| n != '\n' && n != '\r') {
                    self.bump_char();
                } else if c == '"' {
                    terminated = true;
                    break;
                }
            }
            if terminated {
                self.emit(SyntaxKind::StringLit, start);
            } else {
                self.emit_error(start, "Unterminated string");
            }
            return;
        }

        // 字符字面量 / 生命周期
        //
        // 歧义消解与 旧前端 lexer 同一判据：'x' 是字符；'a 后面紧跟
        // > / ) / , / 空白 / 换行 / 非字母数字时是生命周期；其余 'ab' 形态
        // 是**非法字符字面量**（多字符），必须报出精确原因而不是静默当生命周期。
        if ch == '\'' {
            self.bump_char();
            // 转义单字符：'\n' / '\\' / '\'' / '\t' / '\r' / '\0'
            if self.peek(0) == Some('\\') {
                let escaped = self.peek(1);
                let closed = self.peek(2) == Some('\'');
                match escaped {
                    Some('n' | 't' | 'r' | '0' | '\\' | '\'') if closed => {
                        self.bump_char();
                        self.bump_char();
                        self.bump_char();
                        self.emit(SyntaxKind::CharLit, start);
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
            // 单字符形式：任意一个字符 + 闭合引号。
            if self.peek(0).is_some_and(|c| c != '\'') && self.peek(1) == Some('\'') {
                self.bump_char();
                self.bump_char();
                self.emit(SyntaxKind::CharLit, start);
                return;
            }
            // 生命周期：'ident 之后不再是标识符字符。
            let first = self.peek(0);
            if first.is_some_and(|c| c.is_ascii_alphabetic()) {
                let next = self.peek(1);
                let lifetime_end = match next {
                    None => true,
                    Some(c) => {
                        matches!(c, '>' | ')' | ',' | ' ' | '\n' | '\0')
                            || !c.is_ascii_alphanumeric()
                    }
                };
                if lifetime_end {
                    while self.peek(0).is_some_and(is_ident_continue) {
                        self.bump_char();
                    }
                    self.emit(SyntaxKind::Lifetime, start);
                    return;
                }
            }
            // 非法字符字面量：吞到闭合引号或行尾，并报出精确原因。
            self.scan_char_error_tail();
            self.emit_error(start, "Char literal must contain exactly one character");
            return;
        }

        // 数字
        if ch.is_ascii_digit() {
            self.scan_number(start);
            return;
        }

        // 标识符 / 关键字
        if is_ident_start(ch) {
            while self.peek(0).is_some_and(is_ident_continue) {
                self.bump_char();
            }
            let text = &self.src[start..self.pos];
            let kind = SyntaxKind::keyword(text).unwrap_or(SyntaxKind::Ident);
            self.emit(kind, start);
            return;
        }

        // 运算符与标点（最长匹配优先）
        let kind = if self.starts_with("...") {
            self.pos += 3;
            SyntaxKind::DotDotDot
        } else if self.starts_with("..") {
            self.pos += 2;
            SyntaxKind::DotDot
        } else if self.starts_with("**") {
            self.pos += 2;
            SyntaxKind::StarStar
        } else if self.starts_with("->") {
            self.pos += 2;
            SyntaxKind::Arrow
        } else if self.starts_with("=>") {
            self.pos += 2;
            SyntaxKind::FatArrow
        } else if self.starts_with("==") {
            self.pos += 2;
            SyntaxKind::EqEq
        } else if self.starts_with("!=") {
            self.pos += 2;
            SyntaxKind::NotEq
        } else if self.starts_with(">>") {
            self.pos += 2;
            SyntaxKind::Shr
        } else if self.starts_with(">=") {
            self.pos += 2;
            SyntaxKind::GreaterEq
        } else if self.starts_with("<<") {
            self.pos += 2;
            SyntaxKind::Shl
        } else if self.starts_with("<=") {
            self.pos += 2;
            SyntaxKind::LessEq
        } else if self.starts_with("|>") {
            self.pos += 2;
            SyntaxKind::PipeArrow
        } else if self.starts_with("::") {
            self.pos += 2;
            SyntaxKind::ColonColon
        } else if self.starts_with(",,") {
            self.pos += 2;
            SyntaxKind::CommaComma
        } else if self.starts_with("&mut")
            && !self.src[self.pos + 4..]
                .chars()
                .next()
                .is_some_and(is_ident_continue)
        {
            self.pos += 4;
            SyntaxKind::AmpMut
        } else {
            let one = match ch {
                '+' => SyntaxKind::Plus,
                '-' => SyntaxKind::Minus,
                '*' => SyntaxKind::Star,
                '/' => SyntaxKind::Slash,
                '%' => SyntaxKind::Percent,
                '=' => SyntaxKind::Assign,
                '>' => SyntaxKind::Greater,
                '<' => SyntaxKind::Less,
                '^' => SyntaxKind::Caret,
                '|' => SyntaxKind::Pipe,
                '&' => SyntaxKind::Amp,
                '!' => SyntaxKind::Bang,
                '@' => SyntaxKind::At,
                '?' => SyntaxKind::Question,
                '\u{0060}' => SyntaxKind::Backtick,
                '(' => SyntaxKind::LParen,
                ')' => SyntaxKind::RParen,
                '[' => SyntaxKind::LBracket,
                ']' => SyntaxKind::RBracket,
                '{' => SyntaxKind::LBrace,
                '}' => SyntaxKind::RBrace,
                '.' => SyntaxKind::Dot,
                ',' => SyntaxKind::Comma,
                ':' => SyntaxKind::Colon,
                ';' => SyntaxKind::Semicolon,
                _ => SyntaxKind::Error,
            };
            if one == SyntaxKind::Error {
                self.bump_char();
            } else {
                self.pos += ch.len_utf8();
            }
            one
        };
        self.emit(kind, start);
    }

    fn scan_number(&mut self, start: usize) {
        while self.peek(0).is_some_and(|c| c.is_ascii_digit() || c == '_') {
            self.bump_char();
        }
        let mut is_float = false;
        if self.peek(0) == Some('.')
            && !self.starts_with("..")
            && self.peek(1).is_some_and(|c| c.is_ascii_digit())
        {
            is_float = true;
            self.bump_char();
            while self.peek(0).is_some_and(|c| c.is_ascii_digit() || c == '_') {
                self.bump_char();
            }
        }
        if matches!(self.peek(0), Some('e' | 'E')) {
            let save = self.pos;
            self.bump_char();
            if matches!(self.peek(0), Some('+' | '-')) {
                self.bump_char();
            }
            if self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                is_float = true;
                while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                    self.bump_char();
                }
            } else {
                self.pos = save;
            }
        }
        // 位宽后缀（i4/i8/i16/i32/u8../f16/bf16/fp8/fp8_e5m2/i8_e4m3/f32/f64）。
        // 后缀以字母开头，内部可含下划线（fp8_e5m2 是**一个**后缀，不是 fp8 + 标识符）；
        // 与旧前端 number_from 的后缀收集口径一致。
        let suffix_start = self.pos;
        let mut has_suffix = false;
        if self.peek(0).is_some_and(|c| c.is_ascii_alphabetic()) {
            has_suffix = true;
            while self
                .peek(0)
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                self.bump_char();
            }
        }
        let suffix = if has_suffix {
            &self.src[suffix_start..self.pos]
        } else {
            ""
        };
        let kind = match (is_float, suffix.is_empty()) {
            (false, true) => SyntaxKind::IntLit,
            (true, true) => SyntaxKind::FloatLit,
            (false, false) => SyntaxKind::TypedIntLit,
            (true, false) => SyntaxKind::TypedFloatLit,
        };
        self.emit(kind, start);
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}
