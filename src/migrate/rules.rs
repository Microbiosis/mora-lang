//! Rule table for the supported mechanical v2 migration subset.

use crate::lexer::{Lexer, TokenType};
use crate::syntax::SyntaxKind;
use crate::syntax::lexer::{LosslessLexeme, tokenize_legacy_with_errors};

use super::diagnostic::{MigrationDiagnostic, MigrationSpan};

type RuleFn = fn(&mut RuleContext<'_>);

const MAX_MIGRATION_NESTING: usize = 256;

const RULES: [RuleFn; 8] = [
    comment_rule,
    task_rule,
    import_rule,
    export_rule,
    assign_rule,
    tag_rule,
    label_rule,
    loop_rule,
];

#[derive(Debug, Clone)]
struct Edit {
    old_span: MigrationSpan,
    replacement: String,
}

#[derive(Debug, Clone, Copy)]
struct AppliedEdit {
    old_span: MigrationSpan,
    new_span: MigrationSpan,
    replacement_len: usize,
}

struct RuleContext<'a> {
    tokens: &'a [LosslessLexeme<'a>],
    edits: &'a mut Vec<Edit>,
    covered: &'a mut [bool],
}

impl RuleContext<'_> {
    fn text(&self, index: usize) -> &str {
        self.tokens[index].text
    }

    fn mark(&mut self, start: usize, end: usize) {
        for index in start..end {
            if !matches!(
                self.tokens[index].kind,
                SyntaxKind::Whitespace | SyntaxKind::Newline
            ) {
                self.covered[index] = true;
            }
        }
    }

    fn replace_token(&mut self, index: usize, replacement: &str) {
        let token = self.tokens[index];
        self.edits.push(Edit {
            old_span: MigrationSpan::new(token.start, token.end),
            replacement: replacement.to_string(),
        });
    }

    fn insert_at(&mut self, offset: usize, replacement: &str) {
        self.edits.push(Edit {
            old_span: MigrationSpan::new(offset, offset),
            replacement: replacement.to_string(),
        });
    }

    fn open_block_after_header(&mut self, newline: usize) {
        let Some(last_significant) = (0..newline)
            .rev()
            .find(|&index| !self.tokens[index].kind.is_trivia())
        else {
            return;
        };
        self.insert_at(self.tokens[last_significant].end, " {");
    }

    fn next_significant_same_line(&self, mut index: usize) -> Option<usize> {
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                SyntaxKind::Whitespace | SyntaxKind::Comment => index += 1,
                SyntaxKind::Newline => return None,
                _ => return Some(index),
            }
        }
        None
    }

    fn next_non_whitespace(&self, mut index: usize) -> Option<usize> {
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                SyntaxKind::Whitespace => index += 1,
                SyntaxKind::Comment | SyntaxKind::Newline => return None,
                _ => return Some(index),
            }
        }
        None
    }

    fn line_end(&self, start: usize) -> usize {
        (start..self.tokens.len())
            .find(|&index| self.tokens[index].kind == SyntaxKind::Newline)
            .unwrap_or(self.tokens.len())
    }

    fn rest_of_line_is_trivia(&self, start: usize) -> bool {
        let end = self.line_end(start);
        self.tokens[start..end]
            .iter()
            .all(|token| matches!(token.kind, SyntaxKind::Whitespace | SyntaxKind::Comment))
    }

    fn is_statement_start(&self, index: usize) -> bool {
        for previous in (0..index).rev() {
            match self.tokens[previous].kind {
                SyntaxKind::Whitespace | SyntaxKind::Comment => continue,
                kind => {
                    return matches!(
                        kind,
                        SyntaxKind::Newline | SyntaxKind::EndKw | SyntaxKind::RBrace
                    );
                }
            }
        }
        true
    }
}

pub(crate) fn migrate(source: &str) -> Result<String, Vec<MigrationDiagnostic>> {
    let (tokens, lexical_errors) = tokenize_legacy_with_errors(source);
    if let Some(diagnostic) = nesting_diagnostic(&tokens) {
        return Err(vec![diagnostic]);
    }
    let mut edits = Vec::new();
    let mut covered = vec![false; tokens.len()];
    for rule in RULES {
        rule(&mut RuleContext {
            tokens: &tokens,
            edits: &mut edits,
            covered: &mut covered,
        });
    }

    edits.sort_by(|left, right| {
        left.old_span
            .start
            .cmp(&right.old_span.start)
            .then(left.old_span.end.cmp(&right.old_span.end))
    });

    let mut output = String::with_capacity(source.len());
    let mut applied = Vec::new();
    let mut diagnostics = Vec::new();
    let mut cursor = 0;
    for edit in edits {
        if edit.old_span.start < cursor
            || edit.old_span.end < edit.old_span.start
            || edit.old_span.end > source.len()
        {
            diagnostics.push(MigrationDiagnostic {
                old_span: edit.old_span,
                new_span: MigrationSpan::new(edit.old_span.start, edit.old_span.start),
                reason: "migration rules produced overlapping or invalid edits".to_string(),
            });
            continue;
        }
        output.push_str(&source[cursor..edit.old_span.start]);
        let new_start = output.len();
        output.push_str(&edit.replacement);
        applied.push(AppliedEdit {
            old_span: edit.old_span,
            new_span: MigrationSpan::new(new_start, output.len()),
            replacement_len: edit.replacement.len(),
        });
        cursor = edit.old_span.end;
    }
    output.push_str(&source[cursor..]);

    for error in &lexical_errors {
        let char_len = source[error.offset..]
            .chars()
            .next()
            .map_or(0, char::len_utf8);
        let old_span = MigrationSpan::new(error.offset, error.offset + char_len);
        diagnostics.push(MigrationDiagnostic {
            old_span,
            new_span: map_span(old_span, &applied),
            reason: error.message.clone(),
        });
    }

    for (index, token) in tokens.iter().enumerate() {
        if covered[index] || matches!(token.kind, SyntaxKind::Whitespace | SyntaxKind::Newline) {
            continue;
        }
        if token.kind == SyntaxKind::Error
            && lexical_errors
                .iter()
                .any(|error| error.offset == token.start)
        {
            continue;
        }
        let old_span = MigrationSpan::new(token.start, token.end);
        diagnostics.push(MigrationDiagnostic {
            old_span,
            new_span: map_span(old_span, &applied),
            reason: format!(
                "unsupported construct for mechanical v2 migration: {:?}",
                token.kind
            ),
        });
    }

    diagnostics.sort_by(|left, right| {
        left.old_span
            .start
            .cmp(&right.old_span.start)
            .then(left.old_span.end.cmp(&right.old_span.end))
            .then(left.reason.cmp(&right.reason))
    });
    if diagnostics.is_empty() {
        Ok(output)
    } else {
        Err(diagnostics)
    }
}

pub(super) fn nesting_diagnostic(tokens: &[LosslessLexeme]) -> Option<MigrationDiagnostic> {
    let mut depth = 0usize;
    for token in tokens {
        match token.kind {
            SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => {
                depth += 1;
                if depth > MAX_MIGRATION_NESTING {
                    let span = MigrationSpan::new(token.start, token.end);
                    return Some(MigrationDiagnostic {
                        old_span: span,
                        new_span: span,
                        reason: format!(
                            "migration nesting too deep: bracket depth {} exceeds limit {}",
                            depth, MAX_MIGRATION_NESTING
                        ),
                    });
                }
            }
            SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    None
}

fn map_span(span: MigrationSpan, applied: &[AppliedEdit]) -> MigrationSpan {
    MigrationSpan::new(
        map_offset(span.start, applied),
        map_offset(span.end, applied),
    )
}

fn map_offset(offset: usize, applied: &[AppliedEdit]) -> usize {
    let mut mapped = offset;
    for edit in applied {
        if edit.old_span.end <= offset {
            mapped = mapped - edit.old_span.len() + edit.replacement_len;
        } else if edit.old_span.start <= offset {
            return edit.new_span.start + (offset - edit.old_span.start).min(edit.replacement_len);
        } else {
            break;
        }
    }
    mapped
}

fn next_significant(tokens: &[LosslessLexeme], mut index: usize) -> Option<usize> {
    while let Some(token) = tokens.get(index) {
        if token.kind.is_trivia() {
            index += 1;
        } else {
            return Some(index);
        }
    }
    None
}

fn simple_empty_block(tokens: &[LosslessLexeme], start: usize) -> Option<(usize, usize)> {
    let newline =
        (start + 1..tokens.len()).find(|&index| tokens[index].kind == SyntaxKind::Newline)?;
    if !(start + 1..newline).any(|index| !tokens[index].kind.is_trivia()) {
        return None;
    }
    let end = next_significant(tokens, newline + 1)?;
    (tokens[end].kind == SyntaxKind::EndKw).then_some((newline, end))
}

fn significant_indices(tokens: &[LosslessLexeme], start: usize, end: usize) -> Vec<usize> {
    (start..end)
        .filter(|&index| !tokens[index].kind.is_trivia())
        .collect()
}

struct ParameterParser<'a> {
    tokens: &'a [LosslessLexeme<'a>],
    indices: &'a [usize],
    position: usize,
}

impl<'a> ParameterParser<'a> {
    fn parse(tokens: &'a [LosslessLexeme<'a>], indices: &'a [usize]) -> bool {
        let mut parser = Self {
            tokens,
            indices,
            position: 0,
        };
        if !parser.eat(SyntaxKind::LParen) {
            return false;
        }
        if parser.eat(SyntaxKind::RParen) {
            return parser.at_end();
        }
        loop {
            if !parser.parameter() {
                return false;
            }
            if parser.eat(SyntaxKind::RParen) {
                return parser.at_end();
            }
            if !parser.eat(SyntaxKind::Comma) || parser.at(SyntaxKind::RParen) {
                return false;
            }
        }
    }

    fn parameter(&mut self) -> bool {
        if self.kind() != Some(SyntaxKind::Ident) {
            return false;
        }
        self.position += 1;
        if self.eat(SyntaxKind::Colon) {
            return self.type_ref(0);
        }
        true
    }

    fn type_ref(&mut self, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING || !self.type_atom() {
            return false;
        }
        while self.eat(SyntaxKind::ColonColon) {
            if !self.type_atom() {
                return false;
            }
        }
        if self.eat(SyntaxKind::Less) {
            loop {
                if !self.type_ref(depth + 1) {
                    return false;
                }
                if self.eat(SyntaxKind::Greater) {
                    break;
                }
                if !self.eat(SyntaxKind::Comma) {
                    return false;
                }
            }
        }
        true
    }

    fn type_atom(&mut self) -> bool {
        match self.kind() {
            Some(SyntaxKind::Ident | SyntaxKind::SelfKw) => {
                self.position += 1;
                true
            }
            _ => false,
        }
    }

    fn kind(&self) -> Option<SyntaxKind> {
        self.indices
            .get(self.position)
            .map(|&index| self.tokens[index].kind)
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.kind() == Some(kind) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn at(&self, kind: SyntaxKind) -> bool {
        self.kind() == Some(kind)
    }

    fn at_end(&self) -> bool {
        self.position == self.indices.len()
    }
}

fn valid_parameter_list(tokens: &[LosslessLexeme], open: usize, end: usize) -> bool {
    let indices = significant_indices(tokens, open, end);
    ParameterParser::parse(tokens, &indices)
}

struct ExpressionParser<'a> {
    tokens: &'a [LosslessLexeme<'a>],
    indices: &'a [usize],
    position: usize,
}

impl<'a> ExpressionParser<'a> {
    fn parse(tokens: &'a [LosslessLexeme<'a>], indices: &'a [usize]) -> bool {
        let mut parser = Self {
            tokens,
            indices,
            position: 0,
        };
        parser.expression(0, 0) && parser.at_end()
    }

    fn expression(&mut self, minimum_precedence: u8, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING || !self.unary(depth) {
            return false;
        }
        while let Some((precedence, right_associative)) = self.infix() {
            if precedence < minimum_precedence {
                break;
            }
            self.position += 1;
            let next_minimum = if right_associative {
                precedence
            } else {
                precedence + 1
            };
            if !self.expression(next_minimum, depth + 1) {
                return false;
            }
        }
        true
    }

    fn unary(&mut self, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING {
            return false;
        }
        match self.kind() {
            Some(SyntaxKind::Minus | SyntaxKind::Bang | SyntaxKind::Amp | SyntaxKind::AmpMut) => {
                self.position += 1;
                self.unary(depth + 1)
            }
            Some(SyntaxKind::Ident) if self.text() == "not" => {
                self.position += 1;
                self.unary(depth + 1)
            }
            _ => self.postfix(depth),
        }
    }

    fn postfix(&mut self, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING || !self.primary(depth) {
            return false;
        }
        loop {
            match self.kind() {
                Some(SyntaxKind::LParen) => {
                    self.position += 1;
                    if !self.call_arguments(depth + 1) {
                        return false;
                    }
                }
                Some(SyntaxKind::LBracket) => {
                    self.position += 1;
                    if !self.expression(0, depth + 1) || !self.eat(SyntaxKind::RBracket) {
                        return false;
                    }
                }
                Some(SyntaxKind::Dot | SyntaxKind::ColonColon) => {
                    self.position += 1;
                    if self.kind() != Some(SyntaxKind::Ident) {
                        return false;
                    }
                    self.position += 1;
                }
                Some(SyntaxKind::Question) => {
                    if self
                        .indices
                        .get(self.position + 1)
                        .map(|&index| self.tokens[index].kind)
                        == Some(SyntaxKind::Question)
                    {
                        return false;
                    }
                    self.position += 1;
                }
                _ => return true,
            }
        }
    }

    fn primary(&mut self, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING {
            return false;
        }
        match self.kind() {
            Some(SyntaxKind::Ident) if self.is_contextual_construct() => false,
            Some(
                SyntaxKind::Ident
                | SyntaxKind::IntLit
                | SyntaxKind::FloatLit
                | SyntaxKind::TypedIntLit
                | SyntaxKind::TypedFloatLit
                | SyntaxKind::StringLit
                | SyntaxKind::BytesLit
                | SyntaxKind::CharLit
                | SyntaxKind::Lifetime
                | SyntaxKind::TrueKw
                | SyntaxKind::FalseKw
                | SyntaxKind::NilKw
                | SyntaxKind::SelfKw,
            ) => {
                if !self.valid_primary_token() {
                    return false;
                }
                self.position += 1;
                true
            }
            Some(SyntaxKind::LParen) => {
                self.position += 1;
                self.parenthesized(depth + 1)
            }
            Some(SyntaxKind::LBracket) => {
                self.position += 1;
                self.list(depth + 1)
            }
            _ => false,
        }
    }

    fn parenthesized(&mut self, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING {
            return false;
        }
        if self.eat(SyntaxKind::RParen) {
            return true;
        }
        loop {
            if !self.expression(0, depth + 1) {
                return false;
            }
            if self.eat(SyntaxKind::RParen) {
                return true;
            }
            if !self.eat(SyntaxKind::Comma) || self.at(SyntaxKind::RParen) {
                return false;
            }
        }
    }

    fn list(&mut self, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING {
            return false;
        }
        if self.eat(SyntaxKind::RBracket) {
            return true;
        }
        loop {
            if !self.expression(0, depth + 1) {
                return false;
            }
            if self.eat(SyntaxKind::RBracket) {
                return true;
            }
            if !self.eat(SyntaxKind::Comma) || self.at(SyntaxKind::RBracket) {
                return false;
            }
        }
    }

    fn call_arguments(&mut self, depth: usize) -> bool {
        if depth >= MAX_MIGRATION_NESTING {
            return false;
        }
        if self.eat(SyntaxKind::RParen) {
            return true;
        }
        loop {
            if self.kind() == Some(SyntaxKind::Ident)
                && self
                    .indices
                    .get(self.position + 1)
                    .map(|&index| self.tokens[index].kind)
                    == Some(SyntaxKind::Assign)
            {
                self.position += 2;
            }
            if !self.expression(0, depth + 1) {
                return false;
            }
            if self.eat(SyntaxKind::RParen) {
                return true;
            }
            if !self.eat(SyntaxKind::Comma) || self.at(SyntaxKind::RParen) {
                return false;
            }
        }
    }

    fn is_contextual_construct(&self) -> bool {
        match self.text() {
            "perform" | "handle" => true,
            "select" => matches!(
                self.next_significant_raw_kind(),
                Some(SyntaxKind::LBrace | SyntaxKind::Ident | SyntaxKind::LParen)
            ),
            "spawn" => self.next_same_line_kind().is_some_and(|kind| {
                !matches!(
                    kind,
                    SyntaxKind::Assign
                        | SyntaxKind::Dot
                        | SyntaxKind::Comma
                        | SyntaxKind::RParen
                        | SyntaxKind::RBracket
                        | SyntaxKind::RBrace
                        | SyntaxKind::Newline
                        | SyntaxKind::Plus
                        | SyntaxKind::Minus
                        | SyntaxKind::Star
                        | SyntaxKind::StarStar
                        | SyntaxKind::Slash
                        | SyntaxKind::Percent
                        | SyntaxKind::EqEq
                        | SyntaxKind::NotEq
                        | SyntaxKind::Greater
                        | SyntaxKind::Less
                        | SyntaxKind::GreaterEq
                        | SyntaxKind::LessEq
                        | SyntaxKind::Arrow
                        | SyntaxKind::FatArrow
                        | SyntaxKind::Colon
                )
            }),
            "no_grad" => matches!(
                self.next_same_line_kind(),
                Some(SyntaxKind::Newline | SyntaxKind::DoKw | SyntaxKind::LBrace)
            ),
            "unpack" => self.is_unpack_form(),
            _ => false,
        }
    }

    fn next_significant_raw_kind(&self) -> Option<SyntaxKind> {
        let current = *self.indices.get(self.position)?;
        self.tokens[current + 1..]
            .iter()
            .find(|token| !token.kind.is_trivia())
            .map(|token| token.kind)
    }

    fn next_same_line_kind(&self) -> Option<SyntaxKind> {
        let current = *self.indices.get(self.position)?;
        for token in &self.tokens[current + 1..] {
            match token.kind {
                SyntaxKind::Whitespace | SyntaxKind::Comment => continue,
                kind => return Some(kind),
            }
        }
        None
    }

    fn is_unpack_form(&self) -> bool {
        let Some(&current) = self.indices.get(self.position) else {
            return false;
        };
        let end = self.indices.last().copied().unwrap_or(current);
        let mut index = current + 1;
        let mut paren = 0i32;
        let mut bracket = 0i32;
        let mut brace = 0i32;
        let mut saw_first = false;
        while index <= end {
            let token = self.tokens[index];
            if token.kind.is_trivia() {
                index += 1;
                continue;
            }
            if !saw_first {
                saw_first = true;
                if matches!(
                    token.kind,
                    SyntaxKind::Assign
                        | SyntaxKind::LParen
                        | SyntaxKind::Dot
                        | SyntaxKind::Comma
                        | SyntaxKind::Colon
                        | SyntaxKind::InKw
                        | SyntaxKind::EndKw
                ) {
                    return false;
                }
            }
            match token.kind {
                SyntaxKind::EndKw | SyntaxKind::InKw => return false,
                SyntaxKind::LParen => paren += 1,
                SyntaxKind::RParen => paren -= 1,
                SyntaxKind::LBracket => bracket += 1,
                SyntaxKind::RBracket => bracket -= 1,
                SyntaxKind::LBrace => brace += 1,
                SyntaxKind::RBrace => brace -= 1,
                SyntaxKind::AsKw if paren == 0 && bracket == 0 && brace == 0 => {
                    let mut name = index + 1;
                    while name <= end && self.tokens[name].kind.is_trivia() {
                        name += 1;
                    }
                    if self.tokens.get(name).map(|token| token.kind) != Some(SyntaxKind::Ident) {
                        return false;
                    }
                    let mut colon = name + 1;
                    while colon <= end && self.tokens[colon].kind.is_trivia() {
                        colon += 1;
                    }
                    return self.tokens.get(colon).map(|token| token.kind)
                        == Some(SyntaxKind::Colon);
                }
                _ => {}
            }
            index += 1;
        }
        false
    }

    fn valid_primary_token(&self) -> bool {
        match self.kind() {
            Some(
                SyntaxKind::Ident
                | SyntaxKind::TrueKw
                | SyntaxKind::FalseKw
                | SyntaxKind::NilKw
                | SyntaxKind::SelfKw,
            ) => true,
            Some(
                SyntaxKind::IntLit
                | SyntaxKind::FloatLit
                | SyntaxKind::TypedIntLit
                | SyntaxKind::TypedFloatLit
                | SyntaxKind::CharLit,
            ) => valid_decoded_literal(self.text()),
            Some(SyntaxKind::StringLit) => valid_string_literal(self.text()),
            Some(SyntaxKind::BytesLit) => valid_bytes_literal(self.text()),
            Some(SyntaxKind::Lifetime) => valid_lifetime_literal(self.text()),
            _ => false,
        }
    }

    fn infix(&self) -> Option<(u8, bool)> {
        Some(match self.kind()? {
            SyntaxKind::PipeArrow => (4, false),
            SyntaxKind::EqEq | SyntaxKind::NotEq => (3, false),
            SyntaxKind::Less | SyntaxKind::Greater | SyntaxKind::LessEq | SyntaxKind::GreaterEq => {
                (5, false)
            }
            SyntaxKind::Pipe => (6, false),
            SyntaxKind::Caret => (7, false),
            SyntaxKind::Amp => (8, false),
            SyntaxKind::Shl | SyntaxKind::Shr => (9, false),
            SyntaxKind::Plus | SyntaxKind::Minus => (10, false),
            SyntaxKind::Star | SyntaxKind::Slash | SyntaxKind::Percent => (11, false),
            SyntaxKind::At => (12, false),
            SyntaxKind::StarStar => (13, true),
            SyntaxKind::Ident => match self.text() {
                "or" => (1, false),
                "and" => (2, false),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn kind(&self) -> Option<SyntaxKind> {
        self.indices
            .get(self.position)
            .map(|&index| self.tokens[index].kind)
    }

    fn text(&self) -> &'a str {
        let index = self.indices[self.position];
        self.tokens[index].text
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.kind() == Some(kind) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn at(&self, kind: SyntaxKind) -> bool {
        self.kind() == Some(kind)
    }

    fn at_end(&self) -> bool {
        self.position == self.indices.len()
    }
}

pub(super) fn valid_expression_tokens(tokens: &[LosslessLexeme], start: usize, end: usize) -> bool {
    let indices = significant_indices(tokens, start, end);
    ExpressionParser::parse(tokens, &indices)
}

pub(super) fn valid_tag_token_range(tokens: &[LosslessLexeme], open: usize, close: usize) -> bool {
    let mut edits = Vec::new();
    let mut covered = vec![false; tokens.len()];
    valid_tag_arguments(
        &RuleContext {
            tokens,
            edits: &mut edits,
            covered: &mut covered,
        },
        open,
        close,
    )
}

pub(super) fn valid_decoded_literal(text: &str) -> bool {
    let tokens = Lexer::new(text).scan_tokens();
    tokens.len() == 2
        && matches!(
            &tokens[0].token_type,
            TokenType::Int(_)
                | TokenType::Float(_)
                | TokenType::TypedInt(_, _)
                | TokenType::TypedFloat(_, _)
                | TokenType::Char(_)
        )
        && matches!(&tokens[1].token_type, TokenType::EOF)
}

pub(super) fn valid_string_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return false;
    }
    let mut index = 1;
    while index < bytes.len() - 1 {
        match bytes[index] {
            b'\\' => {
                index += 1;
                if index >= bytes.len() - 1
                    || !matches!(bytes[index], b'"' | b'\\' | b'n' | b't' | b'r' | b'0')
                {
                    return false;
                }
                index += 1;
            }
            b'"' | b'\n' | b'\r' => return false,
            0..=0x1f if bytes[index] != b'\t' => return false,
            0x7f => return false,
            _ => index += 1,
        }
    }
    true
}

pub(super) fn valid_bytes_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 3 || !text.starts_with("b\"") || bytes[bytes.len() - 1] != b'"' {
        return false;
    }
    let mut index = 2;
    while index < bytes.len() - 1 {
        match bytes[index] {
            b'\\' => {
                index += 1;
                if index >= bytes.len() - 1 {
                    return false;
                }
                match bytes[index] {
                    b'"' | b'\'' | b'\\' | b'n' | b'r' | b't' | b'0' => index += 1,
                    b'x' => {
                        if index + 2 >= bytes.len() - 1
                            || !bytes[index + 1].is_ascii_hexdigit()
                            || !bytes[index + 2].is_ascii_hexdigit()
                        {
                            return false;
                        }
                        index += 3;
                    }
                    _ => return false,
                }
            }
            b'"' => return false,
            byte if byte == b'\t' || (0x20..0x7f).contains(&byte) => index += 1,
            _ => return false,
        }
    }
    true
}

pub(super) fn valid_lifetime_literal(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next() == Some('\'')
        && chars.next().is_some_and(|ch| ch.is_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_alphanumeric())
}

fn comment_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::Comment {
            continue;
        }
        let is_line_comment = context.text(index).starts_with("--");
        if is_line_comment {
            let start = context.tokens[index].start;
            context.edits.push(Edit {
                old_span: MigrationSpan::new(start, start + 2),
                replacement: "//".to_string(),
            });
            context.mark(index, index + 1);
        }
    }
}

fn task_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::TaskKw {
            continue;
        }
        let Some((newline, end)) = simple_empty_block(context.tokens, index) else {
            continue;
        };
        if !valid_task_header(context, index, newline) {
            continue;
        }
        context.replace_token(index, "fn");
        context.open_block_after_header(newline);
        context.replace_token(end, "}");
        context.mark(index, newline);
        context.mark(end, end + 1);
    }
}

fn valid_task_header(context: &RuleContext<'_>, task: usize, newline: usize) -> bool {
    let header = significant_indices(context.tokens, task + 1, newline);
    let Some(&last) = header.last() else {
        return false;
    };
    header.len() >= 3
        && context.tokens[header[0]].kind == SyntaxKind::Ident
        && context.tokens[header[1]].kind == SyntaxKind::LParen
        && context.tokens[last].kind == SyntaxKind::RParen
        && valid_parameter_list(context.tokens, header[1], last + 1)
}

fn import_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::ImportKw || !context.is_statement_start(index)
        {
            continue;
        }
        let Some(string) = context.next_significant_same_line(index + 1) else {
            continue;
        };
        if context.tokens[string].kind == SyntaxKind::StringLit
            && valid_string_literal(context.text(string))
            && context.rest_of_line_is_trivia(string + 1)
        {
            context.replace_token(index, "mod");
            context.mark(index, string + 1);
        }
    }
}

fn export_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::Ident
            || context.text(index) != "export"
            || !context.is_statement_start(index)
        {
            continue;
        }
        let Some(task) = context.next_significant_same_line(index + 1) else {
            continue;
        };
        if context.tokens[task].kind == SyntaxKind::TaskKw
            && simple_empty_block(context.tokens, task)
                .is_some_and(|(newline, _)| valid_task_header(context, task, newline))
        {
            context.replace_token(index, "pub");
            context.mark(index, index + 1);
        }
    }
}

fn assign_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::Ident
            || context.text(index) != "assign"
            || !context.is_statement_start(index)
        {
            continue;
        }
        let Some(place) = context.next_non_whitespace(index + 1) else {
            continue;
        };
        if context.tokens[place].kind != SyntaxKind::Ident
            || !(index + 1..place).all(|token| context.tokens[token].kind == SyntaxKind::Whitespace)
        {
            continue;
        }
        let Some(equals) = context.next_non_whitespace(place + 1) else {
            continue;
        };
        if context.tokens[equals].kind != SyntaxKind::Assign
            || !(place + 1..equals)
                .all(|token| context.tokens[token].kind == SyntaxKind::Whitespace)
        {
            continue;
        }
        let line_end = context.line_end(equals + 1);
        if !valid_expression_tokens(context.tokens, equals + 1, line_end) {
            continue;
        }
        context.edits.push(Edit {
            old_span: MigrationSpan::new(context.tokens[index].start, context.tokens[place].start),
            replacement: String::new(),
        });
        context.mark(index, line_end);
    }
}

fn tag_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::Ident || !context.is_statement_start(index) {
            continue;
        }
        let Some(colon) = context.next_significant_same_line(index + 1) else {
            continue;
        };
        if context.tokens[colon].kind != SyntaxKind::Colon {
            continue;
        }
        let Some(type_token) = context.next_significant_same_line(colon + 1) else {
            continue;
        };
        if context.tokens[type_token].kind != SyntaxKind::Ident {
            continue;
        }
        let Some(tags) = parse_tag_sequence(context, type_token) else {
            continue;
        };
        let last_close = tags.last().map_or(0, |(_, close)| *close);
        for (at, close) in tags {
            context.replace_token(at, "#[");
            context.insert_at(context.tokens[close].end, "]");
        }
        context.mark(index, last_close + 1);
    }
}

fn parse_tag_sequence(context: &RuleContext<'_>, type_token: usize) -> Option<Vec<(usize, usize)>> {
    let mut at = context.next_significant_same_line(type_token + 1)?;
    if context.tokens[at].kind != SyntaxKind::At {
        return None;
    }
    let mut tags = Vec::new();
    loop {
        let close = parse_tag_attribute(context, at)?;
        tags.push((at, close));
        match context.next_significant_same_line(close + 1) {
            Some(next) if context.tokens[next].kind == SyntaxKind::At => at = next,
            None if context.rest_of_line_is_trivia(close + 1) => return Some(tags),
            _ => return None,
        }
    }
}

fn parse_tag_attribute(context: &RuleContext<'_>, at: usize) -> Option<usize> {
    if context.tokens[at].kind != SyntaxKind::At {
        return None;
    }
    let name = context.next_significant_same_line(at + 1)?;
    if context.tokens[name].kind != SyntaxKind::Ident || context.text(name) != "tag" {
        return None;
    }
    let open = context.next_significant_same_line(name + 1)?;
    if context.tokens[open].kind != SyntaxKind::LParen {
        return None;
    }
    let mut depth = 0usize;
    for (index, token) in context.tokens.iter().enumerate().skip(open) {
        match token.kind {
            SyntaxKind::Newline => return None,
            SyntaxKind::LParen => depth += 1,
            SyntaxKind::RParen => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return valid_tag_arguments(context, open, index).then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn valid_tag_arguments(context: &RuleContext<'_>, open: usize, close: usize) -> bool {
    let arguments = significant_indices(context.tokens, open + 1, close);
    if arguments.is_empty() {
        return true;
    }
    let mut depth = 0usize;
    let mut argument_start = open + 1;
    for index in open + 1..close {
        match context.tokens[index].kind {
            SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => depth += 1,
            SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace => {
                let Some(remaining) = depth.checked_sub(1) else {
                    return false;
                };
                depth = remaining;
            }
            SyntaxKind::Comma if depth == 0 => {
                if !valid_tag_argument(context, argument_start, index) {
                    return false;
                }
                argument_start = index + 1;
            }
            _ => {}
        }
    }
    depth == 0 && valid_tag_argument(context, argument_start, close)
}

fn valid_tag_argument(context: &RuleContext<'_>, start: usize, end: usize) -> bool {
    let argument = significant_indices(context.tokens, start, end);
    argument.len() >= 3
        && context.tokens[argument[0]].kind == SyntaxKind::Ident
        && context.tokens[argument[1]].kind == SyntaxKind::Assign
        && valid_expression_tokens(context.tokens, argument[2], end)
}

fn label_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::Ident || !context.is_statement_start(index) {
            continue;
        }
        let Some(colon) = context.next_significant_same_line(index + 1) else {
            continue;
        };
        if context.tokens[colon].kind != SyntaxKind::Colon {
            continue;
        }
        let Some(loop_keyword) = context.next_significant_same_line(colon + 1) else {
            continue;
        };
        if context.tokens[loop_keyword].kind == SyntaxKind::ForKw
            && simple_empty_block(context.tokens, loop_keyword)
                .is_some_and(|(newline, _)| valid_for_header(context, loop_keyword, newline))
        {
            context.insert_at(context.tokens[index].start, "'");
            context.mark(index, colon + 1);
        }
    }
}

fn loop_rule(context: &mut RuleContext<'_>) {
    for index in 0..context.tokens.len() {
        if context.tokens[index].kind != SyntaxKind::ForKw {
            continue;
        }
        let Some((newline, end)) = simple_empty_block(context.tokens, index) else {
            continue;
        };
        if !valid_for_header(context, index, newline) {
            continue;
        }
        context.open_block_after_header(newline);
        context.replace_token(end, "}");
        context.mark(index, newline);
        context.mark(end, end + 1);
    }
}

fn valid_for_header(context: &RuleContext<'_>, for_token: usize, newline: usize) -> bool {
    let header = significant_indices(context.tokens, for_token + 1, newline);
    header.len() >= 3
        && context.tokens[header[0]].kind == SyntaxKind::Ident
        && context.tokens[header[1]].kind == SyntaxKind::InKw
        && valid_expression_tokens(context.tokens, header[2], newline)
}
