//! Legacy-token projection used only by the mechanical migrator.
//!
//! The production parser has one v2 grammar. Migration first reclassifies the
//! removed spellings into that grammar without changing source offsets, then
//! records edits against the original token stream.

use crate::syntax::SyntaxKind;
use crate::syntax::lexer::LosslessLexeme;

use super::corpus::{
    is_statement_start, matching_paren, next_significant, next_significant_same_line,
};

pub(super) fn project_legacy_tokens<'a>(
    tokens: &'a [LosslessLexeme<'a>],
) -> Vec<LosslessLexeme<'a>> {
    let mut projected = Vec::with_capacity(tokens.len());
    let mut index = 0usize;
    while let Some(&token) = tokens.get(index) {
        match token.kind {
            SyntaxKind::TaskKw => {
                let mut token = token;
                token.kind = SyntaxKind::FnKw;
                projected.push(token);
            }
            SyntaxKind::ImportKw => {
                let mut token = token;
                token.kind = SyntaxKind::ModKw;
                projected.push(token);
            }
            SyntaxKind::Ident if token.text == "export" && is_statement_start(tokens, index) => {
                let mut token = token;
                token.kind = SyntaxKind::PubKw;
                projected.push(token);
            }
            SyntaxKind::Ident if token.text == "assign" && is_statement_start(tokens, index) => {
                let mut token = token;
                token.kind = SyntaxKind::Whitespace;
                projected.push(token);
            }
            SyntaxKind::At => {
                let Some(name) = next_significant(tokens, index + 1) else {
                    projected.push(token);
                    index += 1;
                    continue;
                };
                let Some(open) = next_significant_same_line(tokens, name + 1) else {
                    projected.push(token);
                    index += 1;
                    continue;
                };
                let is_tag = tokens[name].kind == SyntaxKind::Ident
                    && tokens[name].text == "tag"
                    && tokens[open].kind == SyntaxKind::LParen;
                let close = is_tag.then(|| matching_paren(tokens, open)).flatten();
                if let Some(close) = close {
                    let mut hash = token;
                    hash.kind = SyntaxKind::Hash;
                    projected.push(hash);
                    projected.push(LosslessLexeme {
                        kind: SyntaxKind::LBracket,
                        start: token.end,
                        end: token.end,
                        text: "",
                    });
                    projected.extend_from_slice(&tokens[index + 1..=close]);
                    projected.push(LosslessLexeme {
                        kind: SyntaxKind::RBracket,
                        start: tokens[close].end,
                        end: tokens[close].end,
                        text: "",
                    });
                    index = close + 1;
                    continue;
                }
                projected.push(token);
            }
            _ => projected.push(token),
        }
        index += 1;
    }
    project_function_signatures(&mut projected);
    projected
}

fn project_function_signatures(tokens: &mut [LosslessLexeme<'_>]) {
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].kind != SyntaxKind::FnKw {
            index += 1;
            continue;
        }
        let Some(name) = next_significant(tokens, index + 1) else {
            index += 1;
            continue;
        };
        if tokens[name].kind != SyntaxKind::Ident {
            index += 1;
            continue;
        }
        let Some(open) = (name + 1..tokens.len())
            .take_while(|&candidate| tokens[candidate].kind != SyntaxKind::Newline)
            .find(|&candidate| tokens[candidate].kind == SyntaxKind::LParen)
        else {
            index += 1;
            continue;
        };
        let Some(close) = matching_paren(tokens, open) else {
            index += 1;
            continue;
        };
        let Some(colon) = next_significant_same_line(tokens, close + 1) else {
            index = close + 1;
            continue;
        };
        if tokens[colon].kind == SyntaxKind::Colon {
            tokens[colon].kind = SyntaxKind::Arrow;
            let mut depth = 0i32;
            for token in tokens.iter_mut().skip(colon + 1) {
                match token.kind {
                    SyntaxKind::Newline | SyntaxKind::LBrace if depth == 0 => break,
                    SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::Less => depth += 1,
                    SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::Greater => depth -= 1,
                    SyntaxKind::Shr => depth -= 2,
                    SyntaxKind::Bang if depth == 0 => {
                        token.kind = SyntaxKind::Whitespace;
                        break;
                    }
                    _ => {}
                }
            }
        }
        index = close + 1;
    }
}
