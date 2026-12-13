//! Lexical module-discovery projection used before CST/HIR construction.
//!
//! This is not a second parser. It only identifies top-level `mod`/`use`
//! specifiers so the compile-time module graph can close before the single
//! CST/HIR path parses the root. Full parsing remains authoritative and the
//! graph verifies that HIR import paths match this projection.

use super::SyntaxKind;
use super::lexer::tokenize;

pub(crate) fn discover_module_imports(source: &str) -> Vec<String> {
    let tokens = tokenize(source);
    let mut imports = Vec::new();
    let mut brace_depth = 0usize;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = tokens[index];
        match token.kind {
            SyntaxKind::LBrace => {
                brace_depth += 1;
            }
            SyntaxKind::RBrace => {
                brace_depth = brace_depth.saturating_sub(1);
            }
            SyntaxKind::ModKw | SyntaxKind::UseKw if brace_depth == 0 => {
                if let Some(path) = import_path(&tokens, index + 1) {
                    imports.push(path);
                }
            }
            _ => {}
        }
        index += 1;
    }
    imports
}

fn import_path(tokens: &[super::LosslessLexeme<'_>], start: usize) -> Option<String> {
    let mut index = start;
    while let Some(token) = tokens.get(index) {
        if token.kind == SyntaxKind::Newline {
            return None;
        }
        if !token.kind.is_trivia() {
            break;
        }
        index += 1;
    }

    let mut raw = String::new();
    let mut quoted = None;
    while let Some(token) = tokens.get(index) {
        match token.kind {
            SyntaxKind::Newline | SyntaxKind::Semicolon | SyntaxKind::RBrace => break,
            kind if kind.is_trivia() => {}
            SyntaxKind::StringLit => {
                quoted = Some(token.text.trim_matches('"').to_string());
            }
            _ if quoted.is_none() => raw.push_str(token.text),
            _ => {}
        }
        index += 1;
    }
    let path = quoted.unwrap_or(raw);
    (!path.is_empty()).then_some(path)
}
