//! Rule table for the supported mechanical v2 migration subset.

use crate::syntax::green::{GreenChild, GreenNode};
use crate::syntax::lexer::{Lexeme, tokenize_with_errors};
use crate::syntax::{SyntaxKind, parse_green};

use super::diagnostic::{MigrationDiagnostic, MigrationSpan};

type RuleFn = fn(&mut RuleContext<'_>);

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
    source: &'a str,
    tokens: &'a [Lexeme],
    edits: &'a mut Vec<Edit>,
    covered: &'a mut [bool],
}

impl RuleContext<'_> {
    fn text(&self, index: usize) -> &str {
        self.tokens[index].text(self.source)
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
    let (tokens, lexical_errors) = tokenize_with_errors(source);
    let mut edits = Vec::new();
    let mut covered = vec![false; tokens.len()];
    for rule in RULES {
        rule(&mut RuleContext {
            source,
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

fn next_significant(tokens: &[Lexeme], mut index: usize) -> Option<usize> {
    while let Some(token) = tokens.get(index) {
        if token.kind.is_trivia() {
            index += 1;
        } else {
            return Some(index);
        }
    }
    None
}

fn simple_empty_block(tokens: &[Lexeme], start: usize) -> Option<(usize, usize)> {
    let newline =
        (start + 1..tokens.len()).find(|&index| tokens[index].kind == SyntaxKind::Newline)?;
    if !(start + 1..newline).any(|index| !tokens[index].kind.is_trivia()) {
        return None;
    }
    let end = next_significant(tokens, newline + 1)?;
    (tokens[end].kind == SyntaxKind::EndKw).then_some((newline, end))
}

fn significant_indices(tokens: &[Lexeme], start: usize, end: usize) -> Vec<usize> {
    (start..end)
        .filter(|&index| !tokens[index].kind.is_trivia())
        .collect()
}

fn has_single_statement(source: &str, expected: SyntaxKind) -> bool {
    if !crate::pipeline::syntax_errors(source).is_empty() {
        return false;
    }
    let root = parse_green(source);
    if green_has_error(&root) {
        return false;
    }
    let mut children = root
        .children()
        .iter()
        .filter(|child| !green_child_is_trivia(child));
    matches!(children.next(), Some(GreenChild::Node(node)) if node.kind() == expected)
        && children.next().is_none()
}

fn green_child_is_trivia(child: &GreenChild) -> bool {
    match child {
        GreenChild::Token(token) => token.kind().is_trivia(),
        GreenChild::Node(_) => false,
    }
}

fn green_has_error(node: &GreenNode) -> bool {
    let mut pending = vec![node];
    while let Some(node) = pending.pop() {
        if node.kind() == SyntaxKind::ErrorNode {
            return true;
        }
        for child in node.children() {
            match child {
                GreenChild::Node(child) => pending.push(child),
                GreenChild::Token(token) if token.kind() == SyntaxKind::Error => return true,
                GreenChild::Token(_) => {}
            }
        }
    }
    false
}

fn balanced_delimiters(tokens: &[Lexeme], start: usize, end: usize) -> bool {
    let mut pending = Vec::new();
    for token in &tokens[start..end] {
        match token.kind {
            SyntaxKind::LParen => pending.push(SyntaxKind::RParen),
            SyntaxKind::LBracket => pending.push(SyntaxKind::RBracket),
            SyntaxKind::LBrace => pending.push(SyntaxKind::RBrace),
            SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace
                if pending.pop() != Some(token.kind) =>
            {
                return false;
            }
            _ => {}
        }
    }
    pending.is_empty()
}

fn outer_parameter_list_closes_last(tokens: &[Lexeme], open: usize, end: usize) -> bool {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().take(end).skip(open) {
        match token.kind {
            SyntaxKind::LParen => depth += 1,
            SyntaxKind::RParen => {
                let Some(remaining) = depth.checked_sub(1) else {
                    return false;
                };
                if remaining == 0 {
                    return index + 1 == end;
                }
                depth = remaining;
            }
            _ => {}
        }
    }
    false
}

fn has_consecutive_postfix_tries(tokens: &[Lexeme], start: usize, end: usize) -> bool {
    let mut previous_was_try = false;
    for index in significant_indices(tokens, start, end) {
        if tokens[index].kind == SyntaxKind::Question {
            if previous_was_try {
                return true;
            }
            previous_was_try = true;
        } else {
            previous_was_try = false;
        }
    }
    false
}

fn valid_expression_tokens(source: &str, tokens: &[Lexeme], start: usize, end: usize) -> bool {
    if !balanced_delimiters(tokens, start, end) || has_consecutive_postfix_tries(tokens, start, end)
    {
        return false;
    }
    let significant = significant_indices(tokens, start, end);
    let Some(&last) = significant.last() else {
        return false;
    };
    !matches!(
        tokens[last].kind,
        SyntaxKind::Plus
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
            | SyntaxKind::Shl
            | SyntaxKind::Shr
            | SyntaxKind::Caret
            | SyntaxKind::Pipe
            | SyntaxKind::PipeArrow
            | SyntaxKind::Amp
            | SyntaxKind::At
    ) && !matches!(tokens[last].text(source), "and" | "or")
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
        if !valid_task_header(context, index, newline, end) {
            continue;
        }
        context.replace_token(index, "fn");
        context.open_block_after_header(newline);
        context.replace_token(end, "}");
        context.mark(index, newline);
        context.mark(end, end + 1);
    }
}

fn valid_task_header(context: &RuleContext<'_>, task: usize, newline: usize, end: usize) -> bool {
    let header = significant_indices(context.tokens, task + 1, newline);
    let Some(&last) = header.last() else {
        return false;
    };
    if header.len() < 3
        || context.tokens[header[0]].kind != SyntaxKind::Ident
        || context.tokens[header[1]].kind != SyntaxKind::LParen
        || context.tokens[last].kind != SyntaxKind::RParen
        || !balanced_delimiters(context.tokens, header[1], last + 1)
        || !outer_parameter_list_closes_last(context.tokens, header[1], last + 1)
    {
        return false;
    }
    let fragment = &context.source[context.tokens[task].start..context.tokens[end].end];
    has_single_statement(fragment, SyntaxKind::FnDef)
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
            && simple_empty_block(context.tokens, task).is_some()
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
        let Some(&last_rhs) = significant_indices(context.tokens, equals + 1, line_end).last()
        else {
            continue;
        };
        if !valid_expression_tokens(context.source, context.tokens, equals + 1, line_end) {
            continue;
        }
        let fragment = &context.source[context.tokens[index].start..context.tokens[last_rhs].end];
        if !has_single_statement(fragment, SyntaxKind::AssignStmt) {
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
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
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
        if context.tokens[loop_keyword].kind == SyntaxKind::ForKw {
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
        if !valid_for_header(context, index, newline, end) {
            continue;
        }
        context.open_block_after_header(newline);
        context.replace_token(end, "}");
        context.mark(index, newline);
        context.mark(end, end + 1);
    }
}

fn valid_for_header(
    context: &RuleContext<'_>,
    for_token: usize,
    newline: usize,
    end: usize,
) -> bool {
    let header = significant_indices(context.tokens, for_token + 1, newline);
    if header.len() < 3
        || context.tokens[header[0]].kind != SyntaxKind::Ident
        || context.tokens[header[1]].kind != SyntaxKind::InKw
    {
        return false;
    }
    let expression =
        &context.source[context.tokens[header[2]].start..context.tokens[newline].start];
    if !valid_expression_tokens(context.source, context.tokens, header[2], newline) {
        return false;
    }
    let assignment = format!("assign __migration = {expression}");
    if !has_single_statement(&assignment, SyntaxKind::AssignStmt) {
        return false;
    }
    let fragment = &context.source[context.tokens[for_token].start..context.tokens[end].end];
    has_single_statement(fragment, SyntaxKind::ForStmt)
}
