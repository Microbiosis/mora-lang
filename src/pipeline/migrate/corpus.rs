//! CST-guided mechanical migration for the complete versioned Mora corpus.

use std::collections::HashSet;

use crate::common::ids::SourceId;
use crate::syntax::SyntaxKind;
use crate::syntax::green::{GreenChild, GreenNode};
use crate::syntax::lexer::{LosslessLexeme, tokenize_legacy_with_errors};
use crate::syntax::parser;

use super::diagnostic::{MigrationDiagnostic, MigrationSpan};
use super::projection::project_legacy_tokens;
use super::rules::{
    nesting_diagnostic, valid_bytes_literal, valid_decoded_literal, valid_lifetime_literal,
    valid_string_literal, valid_tag_token_range,
};

#[derive(Debug, Clone)]
struct Edit {
    old_span: MigrationSpan,
    replacement: String,
}

pub(super) fn migrate(source: &str) -> Result<String, Vec<MigrationDiagnostic>> {
    let (source_tokens, lexical_errors) = tokenize_legacy_with_errors(source);
    if let Some(diagnostic) = nesting_diagnostic(&source_tokens) {
        return Err(vec![diagnostic]);
    }
    if !lexical_errors.is_empty() {
        return Err(lexical_errors
            .into_iter()
            .map(|error| {
                let end = error.offset
                    + source[error.offset..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8);
                let span = MigrationSpan::new(error.offset, end);
                MigrationDiagnostic {
                    old_span: span,
                    new_span: span,
                    reason: error.message,
                }
            })
            .collect());
    }

    let parse_tokens = project_legacy_tokens(&source_tokens);
    let root = parser::parse_legacy(SourceId::new(0), parse_tokens);
    validate_cst(&root, &source_tokens)?;

    let mut edits = Vec::new();
    collect_token_edits(&source_tokens, &mut edits);
    collect_cst_edits(&root, &mut edits);
    collect_mutability_edits(&root, &mut edits);
    edits.sort_by(|left, right| {
        left.old_span
            .start
            .cmp(&right.old_span.start)
            .then(left.old_span.end.cmp(&right.old_span.end))
    });
    apply_edits(source, edits)
}

fn collect_mutability_edits(root: &GreenNode, edits: &mut Vec<Edit>) {
    let mut assigned = HashSet::new();
    let mut bindings = Vec::new();
    let mut stack = vec![(root, 0usize)];
    while let Some((node, base)) = stack.pop() {
        match node.kind() {
            SyntaxKind::AssignStmt => {
                if let Some(target) = direct_child(node, SyntaxKind::Expr)
                    && let Some(identifier) = first_token_of_kind(target, SyntaxKind::Ident)
                {
                    assigned.insert(identifier.text().to_string());
                }
            }
            SyntaxKind::LetStmt => {
                let mut saw_let = false;
                let mut mutable = false;
                let mut binding = None;
                for (relative, child) in direct_children(node) {
                    match child {
                        GreenChild::Token(token) if token.kind() == SyntaxKind::LetKw => {
                            saw_let = true;
                        }
                        GreenChild::Token(token) if token.kind() == SyntaxKind::MutKw => {
                            mutable = true;
                        }
                        GreenChild::Token(token)
                            if saw_let
                                && token.kind() == SyntaxKind::Ident
                                && binding.is_none() =>
                        {
                            binding = Some((token.text().to_string(), base + relative));
                        }
                        _ => {}
                    }
                }
                if let Some((name, start)) = binding {
                    bindings.push((name, start, mutable));
                }
            }
            _ => {}
        }
        let mut child_base = base;
        let mut children = Vec::new();
        for child in node.children() {
            children.push((child, child_base));
            child_base += child.text_len() as usize;
        }
        for (child, child_base) in children.into_iter().rev() {
            if let GreenChild::Node(child) = child {
                stack.push((child, child_base));
            }
        }
    }
    for (name, start, mutable) in bindings {
        if !mutable && assigned.contains(&name) {
            edits.push(Edit {
                old_span: MigrationSpan::new(start, start),
                replacement: "mut ".into(),
            });
        }
    }
}

fn validate_cst(
    root: &GreenNode,
    tokens: &[LosslessLexeme<'_>],
) -> Result<(), Vec<MigrationDiagnostic>> {
    let mut diagnostics = Vec::new();
    for diagnostic in root.diagnostics() {
        let span = MigrationSpan::new(diagnostic.span.start(), diagnostic.span.end());
        diagnostics.push(MigrationDiagnostic {
            old_span: span,
            new_span: span,
            reason: diagnostic.message.clone(),
        });
    }
    for (index, token) in tokens.iter().enumerate() {
        let valid = match token.kind {
            SyntaxKind::IntLit
            | SyntaxKind::FloatLit
            | SyntaxKind::TypedIntLit
            | SyntaxKind::TypedFloatLit
            | SyntaxKind::CharLit => valid_decoded_literal(token.text),
            SyntaxKind::StringLit => valid_string_literal(token.text),
            SyntaxKind::BytesLit => valid_bytes_literal(token.text),
            SyntaxKind::Lifetime => valid_lifetime_literal(token.text),
            _ => true,
        };
        let adjacent_identifier = matches!(
            token.kind,
            SyntaxKind::IntLit
                | SyntaxKind::FloatLit
                | SyntaxKind::TypedIntLit
                | SyntaxKind::TypedFloatLit
        ) && tokens
            .get(index + 1)
            .is_some_and(|next| next.kind == SyntaxKind::Ident && next.start == token.end);
        if !valid || adjacent_identifier {
            let span = MigrationSpan::new(token.start, token.end);
            diagnostics.push(MigrationDiagnostic {
                old_span: span,
                new_span: span,
                reason: format!(
                    "invalid literal spelling for mechanical v2 migration: {}",
                    token.text
                ),
            });
        }
    }
    validate_tree(root, tokens, &mut diagnostics);
    if diagnostics.is_empty() {
        Ok(())
    } else {
        diagnostics.sort_by(|left, right| {
            left.old_span
                .start
                .cmp(&right.old_span.start)
                .then(left.old_span.end.cmp(&right.old_span.end))
                .then(left.reason.cmp(&right.reason))
        });
        Err(diagnostics)
    }
}

fn validate_tree(
    node: &GreenNode,
    tokens: &[LosslessLexeme<'_>],
    diagnostics: &mut Vec<MigrationDiagnostic>,
) {
    let mut stack = vec![(node, 0usize, None)];
    while let Some((node, base, parent_kind)) = stack.pop() {
        match node.kind() {
            SyntaxKind::ModuleDecl => validate_import(node, base, diagnostics),
            SyntaxKind::LetStmt => validate_let(node, base, tokens, diagnostics),
            SyntaxKind::AssignStmt => validate_assignment(node, base, tokens, diagnostics),
            SyntaxKind::ForStmt => validate_for(node, base, tokens, diagnostics),
            SyntaxKind::FnDef => validate_fn(node, base, diagnostics),
            SyntaxKind::Expr
                if parent_kind == Some(SyntaxKind::SourceFile)
                    && is_bare_expression_statement(node) =>
            {
                let span = MigrationSpan::new(base, base + node.text_len() as usize);
                diagnostics.push(MigrationDiagnostic {
                    old_span: span,
                    new_span: span,
                    reason: "unsupported bare identifier statement for mechanical v2 migration"
                        .into(),
                });
            }
            _ => {}
        }
        let mut child_base = base;
        let mut children = Vec::new();
        for child in node.children() {
            children.push((child, child_base));
            child_base += child.text_len() as usize;
        }
        for (child, child_base) in children.into_iter().rev() {
            if let GreenChild::Node(child) = child {
                stack.push((child, child_base, Some(node.kind())));
            }
        }
    }
}

fn validate_import(node: &GreenNode, base: usize, diagnostics: &mut Vec<MigrationDiagnostic>) {
    let Some(string) = first_token_of_kind(node, SyntaxKind::StringLit) else {
        push_node_diagnostic(
            node,
            base,
            "import requires a string literal module path",
            diagnostics,
        );
        return;
    };
    if !valid_string_literal(string.text()) {
        push_node_diagnostic(
            node,
            base,
            "import module path is not a valid string literal",
            diagnostics,
        );
    }
}

fn validate_let(
    node: &GreenNode,
    base: usize,
    tokens: &[LosslessLexeme<'_>],
    diagnostics: &mut Vec<MigrationDiagnostic>,
) {
    let Some(expr) = direct_child(node, SyntaxKind::Expr) else {
        return;
    };
    let start = base + child_offset(node, SyntaxKind::Expr).expect("let initializer child");
    let end = start + expr.text_len() as usize;
    reject_trailing_same_line_token(tokens, end, diagnostics);
}

fn validate_assignment(
    node: &GreenNode,
    base: usize,
    tokens: &[LosslessLexeme<'_>],
    diagnostics: &mut Vec<MigrationDiagnostic>,
) {
    let Some((relative_start, expr)) =
        direct_children(node)
            .into_iter()
            .rev()
            .find_map(|(offset, child)| match child {
                GreenChild::Node(child) if child.kind() == SyntaxKind::Expr => {
                    Some((offset, child))
                }
                _ => None,
            })
    else {
        push_node_diagnostic(
            node,
            base,
            "assignment requires a right-hand side",
            diagnostics,
        );
        return;
    };
    let start = base + relative_start;
    let end = start + expr.text_len() as usize;
    if expression_contains_contextual(&expr, start, tokens)
        || disallowed_expression_tokens(tokens, start, end)
    {
        push_node_diagnostic(
            node,
            base,
            "assignment right-hand side contains an unsupported contextual construct",
            diagnostics,
        );
    }
    reject_trailing_same_line_token(tokens, end, diagnostics);
}

fn reject_trailing_same_line_token(
    tokens: &[LosslessLexeme<'_>],
    end: usize,
    diagnostics: &mut Vec<MigrationDiagnostic>,
) {
    let Some(next) = tokens.iter().position(|token| token.start >= end) else {
        return;
    };
    let mut index = next;
    while index < tokens.len()
        && matches!(
            tokens[index].kind,
            SyntaxKind::Whitespace | SyntaxKind::Comment
        )
    {
        index += 1;
    }
    if let Some(token) = tokens.get(index)
        && !matches!(
            token.kind,
            SyntaxKind::Newline | SyntaxKind::EndKw | SyntaxKind::RBrace | SyntaxKind::Semicolon
        )
    {
        let span = MigrationSpan::new(token.start, token.end);
        diagnostics.push(MigrationDiagnostic {
            old_span: span,
            new_span: span,
            reason: "unsupported trailing token after expression".into(),
        });
    }
}

fn validate_for(
    node: &GreenNode,
    base: usize,
    tokens: &[LosslessLexeme<'_>],
    diagnostics: &mut Vec<MigrationDiagnostic>,
) {
    let Some(expr) = direct_child(node, SyntaxKind::Expr) else {
        push_node_diagnostic(node, base, "for-loop requires an iterable", diagnostics);
        return;
    };
    let start = base + child_offset(node, SyntaxKind::Expr).expect("iterable child");
    let end = start + expr.text_len() as usize;
    if expression_contains_contextual(expr, start, tokens)
        || disallowed_expression_tokens(tokens, start, end)
    {
        push_node_diagnostic(
            node,
            base,
            "for-loop iterable contains an unsupported contextual construct",
            diagnostics,
        );
    }
}

fn validate_fn(node: &GreenNode, base: usize, diagnostics: &mut Vec<MigrationDiagnostic>) {
    let children = direct_children(node);
    let has_name = children.iter().any(
        |(_, child)| matches!(child, GreenChild::Token(token) if token.kind() == SyntaxKind::Ident),
    );
    let has_params = children.iter().any(|(_, child)| {
        matches!(child, GreenChild::Node(child) if child.kind() == SyntaxKind::ParamList)
    });
    if !has_name || !has_params {
        push_node_diagnostic(
            node,
            base,
            "named function requires a name and parameter list",
            diagnostics,
        );
        return;
    }
    let Some(params) = direct_child(node, SyntaxKind::ParamList) else {
        return;
    };
    let params_base = base + child_offset(node, SyntaxKind::ParamList).expect("parameter list");
    validate_param_list(params, params_base, diagnostics);
}

fn validate_param_list(node: &GreenNode, base: usize, diagnostics: &mut Vec<MigrationDiagnostic>) {
    let children = direct_children(node);
    let params: Vec<&GreenNode> = children
        .iter()
        .filter_map(|(_, child)| match child {
            GreenChild::Node(child) if child.kind() == SyntaxKind::Param => Some(child.as_ref()),
            _ => None,
        })
        .collect();
    let has_comma = children.iter().any(
        |(_, child)| matches!(child, GreenChild::Token(token) if token.kind() == SyntaxKind::Comma),
    );
    if params.is_empty() && has_comma {
        push_node_diagnostic(
            node,
            base,
            "parameter list contains an empty parameter",
            diagnostics,
        );
    }
    let mut offset = base;
    for child in node.children() {
        if let GreenChild::Node(child) = child
            && child.kind() == SyntaxKind::Param
        {
            validate_param(child, offset, diagnostics);
        }
        offset += child.text_len() as usize;
    }
}

fn validate_param(node: &GreenNode, base: usize, diagnostics: &mut Vec<MigrationDiagnostic>) {
    let children = direct_children(node);
    let has_name = children.iter().any(|(_, child)| match child {
        GreenChild::Token(token) => matches!(token.kind(), SyntaxKind::Ident | SyntaxKind::SelfKw),
        GreenChild::Node(child) => matches!(child.kind(), SyntaxKind::PatternRef),
    });
    if !has_name {
        push_node_diagnostic(
            node,
            base,
            "parameter requires a name or pattern",
            diagnostics,
        );
        return;
    }
    let has_colon = children.iter().any(
        |(_, child)| matches!(child, GreenChild::Token(token) if token.kind() == SyntaxKind::Colon),
    );
    if has_colon {
        let has_type = children.iter().any(|(_, child)| {
            matches!(child, GreenChild::Node(child) if child.kind() == SyntaxKind::TypeRef && child.text_len() > 0)
        });
        if !has_type {
            push_node_diagnostic(
                node,
                base,
                "parameter type annotation is empty",
                diagnostics,
            );
        }
    }
    let has_default = children.iter().any(|(_, child)| {
        matches!(child, GreenChild::Token(token) if token.kind() == SyntaxKind::Assign)
    });
    if has_default
        && !children.iter().any(|(_, child)| {
            matches!(child, GreenChild::Node(child) if child.kind() == SyntaxKind::Expr)
        })
    {
        push_node_diagnostic(node, base, "parameter default value is empty", diagnostics);
    }
}

fn disallowed_expression_tokens(tokens: &[LosslessLexeme<'_>], start: usize, end: usize) -> bool {
    let indices: Vec<usize> = tokens
        .iter()
        .enumerate()
        .filter_map(|(index, token)| {
            (token.start >= start && token.end <= end && !token.kind.is_trivia()).then_some(index)
        })
        .collect();
    for &index in &indices {
        let token = tokens[index];
        if token.kind == SyntaxKind::AsKw {
            let Some(next) = next_significant(tokens, index + 1) else {
                return true;
            };
            if matches!(
                tokens[next].kind,
                SyntaxKind::Newline
                    | SyntaxKind::EndKw
                    | SyntaxKind::RBrace
                    | SyntaxKind::RParen
                    | SyntaxKind::RBracket
                    | SyntaxKind::Comma
            ) {
                return true;
            }
        }
        if token.kind == SyntaxKind::Question
            && tokens
                .get(index + 1)
                .is_some_and(|next| next.kind == SyntaxKind::Question)
        {
            return true;
        }
    }
    if let Some(&last) = indices.last() {
        let token = tokens[last];
        if matches!(
            token.kind,
            SyntaxKind::Plus
                | SyntaxKind::Minus
                | SyntaxKind::Star
                | SyntaxKind::Slash
                | SyntaxKind::Percent
                | SyntaxKind::EqEq
                | SyntaxKind::NotEq
                | SyntaxKind::Less
                | SyntaxKind::Greater
                | SyntaxKind::LessEq
                | SyntaxKind::GreaterEq
                | SyntaxKind::Pipe
                | SyntaxKind::PipeArrow
                | SyntaxKind::Amp
                | SyntaxKind::Caret
                | SyntaxKind::Shl
                | SyntaxKind::Shr
                | SyntaxKind::StarStar
        ) || (token.kind == SyntaxKind::Ident && matches!(token.text, "and" | "or"))
        {
            return true;
        }
    }
    false
}

fn is_bare_top_level_identifier(node: &GreenNode) -> bool {
    node.children().len() == 1
        && matches!(&node.children()[0], GreenChild::Token(token) if token.kind() == SyntaxKind::Ident)
}

fn is_bare_expression_statement(node: &GreenNode) -> bool {
    node.children().len() == 1
        && matches!(&node.children()[0], GreenChild::Node(child) if child.kind() == SyntaxKind::PathExpr && is_bare_top_level_identifier(child))
}

fn expression_contains_contextual(
    node: &GreenNode,
    base: usize,
    tokens: &[LosslessLexeme<'_>],
) -> bool {
    let mut stack = vec![(node, base)];
    while let Some((node, base)) = stack.pop() {
        match node.kind() {
            SyntaxKind::IfExpr
            | SyntaxKind::UnpackExpr
            | SyntaxKind::SpawnExpr
            | SyntaxKind::PerformExpr
            | SyntaxKind::HandleExpr
            | SyntaxKind::BlockStmt => return true,
            SyntaxKind::ClosureExpr => continue,
            SyntaxKind::PathExpr if is_bare_top_level_identifier(node) => {
                let Some(token) = tokens.iter().find(|token| token.start == base) else {
                    continue;
                };
                match token.text {
                    "perform" | "handle" => return true,
                    "select" => {
                        if next_significant(tokens, token_index(tokens, token) + 1).is_some_and(
                            |next| {
                                matches!(
                                    tokens[next].kind,
                                    SyntaxKind::LBrace | SyntaxKind::Ident | SyntaxKind::LParen
                                )
                            },
                        ) {
                            return true;
                        }
                    }
                    "spawn" => {
                        if next_same_line_token(tokens, token_index(tokens, token) + 1).is_some_and(
                            |next| {
                                !matches!(
                                    tokens[next].kind,
                                    SyntaxKind::Newline
                                        | SyntaxKind::EndKw
                                        | SyntaxKind::RBrace
                                        | SyntaxKind::Semicolon
                                        | SyntaxKind::Dot
                                        | SyntaxKind::Comma
                                        | SyntaxKind::RParen
                                        | SyntaxKind::RBracket
                                )
                            },
                        ) {
                            return true;
                        }
                    }
                    "no_grad" => {
                        if next_same_line_token(tokens, token_index(tokens, token) + 1).is_some_and(
                            |next| {
                                matches!(
                                    tokens[next].kind,
                                    SyntaxKind::Newline | SyntaxKind::DoKw | SyntaxKind::LBrace
                                )
                            },
                        ) {
                            return true;
                        }
                    }
                    "unpack"
                        if next_significant(tokens, token_index(tokens, token) + 1).is_some() =>
                    {
                        return true;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        let mut child_base = base;
        let mut children = Vec::new();
        for child in node.children() {
            children.push((child, child_base));
            child_base += child.text_len() as usize;
        }
        for (child, child_base) in children.into_iter().rev() {
            if let GreenChild::Node(child) = child {
                stack.push((child, child_base));
            }
        }
    }
    false
}

fn token_index(tokens: &[LosslessLexeme<'_>], token: &LosslessLexeme<'_>) -> usize {
    tokens
        .iter()
        .position(|candidate| candidate.start == token.start)
        .expect("token belongs to migration stream")
}

fn push_node_diagnostic(
    node: &GreenNode,
    base: usize,
    reason: &str,
    diagnostics: &mut Vec<MigrationDiagnostic>,
) {
    let span = MigrationSpan::new(base, base + node.text_len() as usize);
    diagnostics.push(MigrationDiagnostic {
        old_span: span,
        new_span: span,
        reason: reason.to_string(),
    });
}

fn collect_signature_edits(tokens: &[LosslessLexeme<'_>], edits: &mut Vec<Edit>) {
    let mut index = 0usize;
    while index < tokens.len() {
        if !matches!(tokens[index].kind, SyntaxKind::TaskKw | SyntaxKind::FnKw) {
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
            let leading_space = tokens.get(colon.wrapping_sub(1)).is_none_or(|token| {
                token.end != tokens[colon].start || token.kind != SyntaxKind::Whitespace
            });
            let trailing_space = tokens.get(colon + 1).is_none_or(|token| {
                token.start != tokens[colon].end || token.kind != SyntaxKind::Whitespace
            });
            let mut replacement = String::new();
            if leading_space {
                replacement.push(' ');
            }
            replacement.push_str("->");
            if trailing_space {
                replacement.push(' ');
            }
            edits.push(Edit {
                old_span: MigrationSpan::new(tokens[colon].start, tokens[colon].end),
                replacement,
            });
            let mut depth = 0i32;
            for (relative, token) in tokens[colon + 1..].iter().enumerate() {
                let bang = colon + 1 + relative;
                match token.kind {
                    SyntaxKind::Newline | SyntaxKind::LBrace if depth == 0 => break,
                    SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::Less => depth += 1,
                    SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::Greater => depth -= 1,
                    SyntaxKind::Shr => depth -= 2,
                    SyntaxKind::Bang if depth == 0 => {
                        let previous_whitespace =
                            tokens.get(bang.wrapping_sub(1)).is_some_and(|token| {
                                token.end == tokens[bang].start
                                    && token.kind == SyntaxKind::Whitespace
                            });
                        let next_whitespace = tokens.get(bang + 1).is_some_and(|token| {
                            token.start == tokens[bang].end && token.kind == SyntaxKind::Whitespace
                        });
                        let (end, replacement) = if next_whitespace {
                            (tokens[bang + 1].end, String::new())
                        } else if previous_whitespace {
                            (token.end, String::new())
                        } else {
                            (token.end, " ".to_string())
                        };
                        edits.push(Edit {
                            old_span: MigrationSpan::new(token.start, end),
                            replacement,
                        });
                        break;
                    }
                    _ => {}
                }
            }
        }
        index = close + 1;
    }
}

fn collect_token_edits(tokens: &[LosslessLexeme<'_>], edits: &mut Vec<Edit>) {
    collect_signature_edits(tokens, edits);
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            SyntaxKind::TaskKw => edits.push(Edit {
                old_span: MigrationSpan::new(token.start, token.end),
                replacement: "fn".into(),
            }),
            SyntaxKind::ImportKw => edits.push(Edit {
                old_span: MigrationSpan::new(token.start, token.end),
                replacement: "mod".into(),
            }),
            SyntaxKind::Comment if token.text.starts_with("--") => edits.push(Edit {
                old_span: MigrationSpan::new(token.start, token.start + 2),
                replacement: "//".into(),
            }),
            SyntaxKind::At => {
                let Some(name) = next_significant(tokens, index + 1) else {
                    continue;
                };
                if tokens[name].kind != SyntaxKind::Ident || tokens[name].text != "tag" {
                    continue;
                }
                let Some(open) = next_significant(tokens, name + 1) else {
                    continue;
                };
                if tokens[open].kind != SyntaxKind::LParen {
                    continue;
                }
                let Some(close) = matching_paren(tokens, open) else {
                    continue;
                };
                if !valid_tag_token_range(tokens, open, close) {
                    continue;
                }
                edits.push(Edit {
                    old_span: MigrationSpan::new(token.start, token.end),
                    replacement: "#[".into(),
                });
                edits.push(Edit {
                    old_span: MigrationSpan::new(tokens[close].end, tokens[close].end),
                    replacement: "]".into(),
                });
            }
            SyntaxKind::Ident if is_statement_start(tokens, index) => {
                if token.text == "export" {
                    edits.push(Edit {
                        old_span: MigrationSpan::new(token.start, token.end),
                        replacement: "pub".into(),
                    });
                } else if token.text == "assign" {
                    let Some(place) = next_non_whitespace(tokens, index + 1) else {
                        continue;
                    };
                    if tokens[place].kind == SyntaxKind::Ident {
                        edits.push(Edit {
                            old_span: MigrationSpan::new(token.start, tokens[place].start),
                            replacement: String::new(),
                        });
                    }
                } else if token.text != "commit" && token.text != "rollback" {
                    let Some(colon) = next_significant_same_line(tokens, index + 1) else {
                        continue;
                    };
                    if tokens[colon].kind != SyntaxKind::Colon {
                        continue;
                    }
                    let Some(loop_keyword) = next_significant_same_line(tokens, colon + 1) else {
                        continue;
                    };
                    if tokens[loop_keyword].kind == SyntaxKind::ForKw
                        || tokens[loop_keyword].kind == SyntaxKind::LoopKw
                        || (tokens[loop_keyword].kind == SyntaxKind::Ident
                            && tokens[loop_keyword].text == "while")
                    {
                        edits.push(Edit {
                            old_span: MigrationSpan::new(token.start, token.start),
                            replacement: "'".into(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_cst_edits(root: &GreenNode, edits: &mut Vec<Edit>) {
    let mut stack = vec![(root, 0usize)];
    while let Some((node, base)) = stack.pop() {
        collect_block_edits(node, base, edits);
        let mut offset = base;
        let mut children = Vec::new();
        for child in node.children() {
            children.push((child, offset));
            offset += child.text_len() as usize;
        }
        for (child, child_base) in children.into_iter().rev() {
            if let GreenChild::Node(child) = child {
                stack.push((child, child_base));
            }
        }
    }
}

fn collect_block_edits(node: &GreenNode, base: usize, edits: &mut Vec<Edit>) {
    let children = direct_children(node);
    let Some((end_relative, end_token)) = children.iter().find_map(|(offset, child)| match child {
        GreenChild::Token(token) if token.kind() == SyntaxKind::EndKw => Some((*offset, token)),
        _ => None,
    }) else {
        return;
    };
    let end = base + end_relative;
    edits.push(Edit {
        old_span: MigrationSpan::new(end, end + end_token.text_len() as usize),
        replacement: "}".into(),
    });

    match node.kind() {
        SyntaxKind::FnDef
        | SyntaxKind::StructDef
        | SyntaxKind::EnumDef
        | SyntaxKind::TraitDef
        | SyntaxKind::ImplDef
        | SyntaxKind::MacroDef
        | SyntaxKind::KernelDef => {
            if let Some(open) = header_body_boundary(node, base) {
                edits.push(Edit {
                    old_span: MigrationSpan::new(open, open),
                    replacement: " {".into(),
                });
            }
        }
        SyntaxKind::ClosureExpr => {
            if let Some((arrow, token)) = children.iter().find_map(|(offset, child)| match child {
                GreenChild::Token(token) if token.kind() == SyntaxKind::FatArrow => {
                    Some((*offset, token))
                }
                _ => None,
            }) {
                let arrow = base + arrow;
                edits.push(Edit {
                    old_span: MigrationSpan::new(arrow, arrow + token.text_len() as usize),
                    replacement: "{".into(),
                });
            } else if let Some(open) = header_body_boundary(node, base) {
                edits.push(Edit {
                    old_span: MigrationSpan::new(open, open),
                    replacement: " {".into(),
                });
            }
        }
        SyntaxKind::IfExpr => {
            if let Some((then, token)) = children.iter().find_map(|(offset, child)| match child {
                GreenChild::Token(token) if token.kind() == SyntaxKind::ThenKw => {
                    Some((*offset, token))
                }
                _ => None,
            }) {
                let then = base + then;
                edits.push(Edit {
                    old_span: MigrationSpan::new(then, then + token.text_len() as usize),
                    replacement: "{".into(),
                });
            } else if let Some(open) = first_header_expr_end(node, base) {
                edits.push(Edit {
                    old_span: MigrationSpan::new(open, open),
                    replacement: " {".into(),
                });
            }
            collect_else_edits(node, base, edits);
        }
        SyntaxKind::ForStmt | SyntaxKind::WhileStmt => {
            let open = first_header_expr_end(node, base).or_else(|| {
                children.iter().find_map(|(offset, child)| match child {
                    GreenChild::Token(token) if token.kind() == SyntaxKind::LoopKw => {
                        Some(base + *offset + token.text_len() as usize)
                    }
                    _ => None,
                })
            });
            if let Some(open) = open {
                edits.push(Edit {
                    old_span: MigrationSpan::new(open, open),
                    replacement: " {".into(),
                });
            }
        }
        SyntaxKind::MatchExpr => {
            if let Some((with, token)) = children.iter().find_map(|(offset, child)| match child {
                GreenChild::Token(token) if token.kind() == SyntaxKind::WithKw => {
                    Some((*offset, token))
                }
                _ => None,
            }) {
                let with = base + with;
                edits.push(Edit {
                    old_span: MigrationSpan::new(with, with + token.text_len() as usize),
                    replacement: "{".into(),
                });
            }
        }
        SyntaxKind::UnpackExpr => {
            if let Some((in_token, token)) = children.iter().find_map(|(offset, child)| match child
            {
                GreenChild::Token(token) if token.kind() == SyntaxKind::InKw => {
                    Some((*offset, token))
                }
                _ => None,
            }) {
                let in_token = base + in_token;
                edits.push(Edit {
                    old_span: MigrationSpan::new(in_token, in_token + token.text_len() as usize),
                    replacement: "{".into(),
                });
            }
        }
        SyntaxKind::SelectStmt | SyntaxKind::BlockStmt => {
            if let Some((offset, child)) =
                children.iter().find(|(_, child)| !child_is_trivia(child))
            {
                let open = base + *offset + child.text_len() as usize;
                edits.push(Edit {
                    old_span: MigrationSpan::new(open, open),
                    replacement: " {".into(),
                });
            }
        }
        _ => {}
    }
}

fn collect_else_edits(node: &GreenNode, base: usize, edits: &mut Vec<Edit>) {
    let children = direct_children(node);
    let Some((else_relative, else_node)) =
        children.iter().find_map(|(offset, child)| match child {
            GreenChild::Node(child) if child.kind() == SyntaxKind::ElseBranch => {
                Some((*offset, child.as_ref()))
            }
            _ => None,
        })
    else {
        return;
    };
    let else_start = base + else_relative;
    let else_children = direct_children(else_node);
    let else_if = else_children.iter().any(|(_, child)| {
        matches!(child, GreenChild::Node(child) if child.kind() == SyntaxKind::IfExpr)
    }) && !else_children.iter().any(|(_, child)| {
        matches!(child, GreenChild::Token(token) if token.kind() == SyntaxKind::Newline)
    });
    if else_if {
        return;
    }
    let Some((else_keyword, _)) = else_children.iter().find(|(_, child)| {
        matches!(child, GreenChild::Token(token) if token.kind() == SyntaxKind::ElseKw)
    }) else {
        return;
    };
    let else_keyword = else_start + *else_keyword;
    edits.push(Edit {
        old_span: MigrationSpan::new(else_keyword + 4, else_keyword + 4),
        replacement: " {".into(),
    });
    edits.push(Edit {
        old_span: MigrationSpan::new(else_start, else_start),
        replacement: "} ".into(),
    });
}

fn header_body_boundary(node: &GreenNode, base: usize) -> Option<usize> {
    let mut previous = None;
    for (offset, child) in direct_children(node) {
        if matches!(&child, GreenChild::Token(token) if token.kind() == SyntaxKind::EndKw) {
            break;
        }
        if child_is_trivia(&child) {
            continue;
        }
        if let GreenChild::Node(child) = &child
            && !is_header_node(child.kind())
        {
            return previous;
        }
        previous = Some(base + offset + child.text_len() as usize);
    }
    previous
}

fn first_header_expr_end(node: &GreenNode, base: usize) -> Option<usize> {
    direct_children(node)
        .into_iter()
        .find_map(|(offset, child)| match child {
            GreenChild::Node(child) if child.kind() == SyntaxKind::Expr => {
                Some(base + offset + child.text_len() as usize)
            }
            _ => None,
        })
}

fn is_header_node(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::GenericArgs
            | SyntaxKind::ParamList
            | SyntaxKind::Param
            | SyntaxKind::TypeRef
            | SyntaxKind::TypeList
            | SyntaxKind::EffectRowSpec
            | SyntaxKind::PatternRef
            | SyntaxKind::ArgList
    )
}

fn child_is_trivia(child: &GreenChild) -> bool {
    matches!(child, GreenChild::Token(token) if token.kind().is_trivia())
}

fn direct_children(node: &GreenNode) -> Vec<(usize, GreenChild)> {
    let mut offset = 0usize;
    node.children()
        .iter()
        .map(|child| {
            let start = offset;
            offset += child.text_len() as usize;
            (start, child.clone())
        })
        .collect()
}

fn first_token_of_kind(
    node: &GreenNode,
    kind: SyntaxKind,
) -> Option<&crate::syntax::green::GreenToken> {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        let mut children = Vec::new();
        for child in node.children() {
            match child {
                GreenChild::Token(token) if token.kind() == kind => return Some(token),
                GreenChild::Node(child) => children.push(child.as_ref()),
                _ => {}
            }
        }
        stack.extend(children.into_iter().rev());
    }
    None
}

fn direct_child(node: &GreenNode, kind: SyntaxKind) -> Option<&GreenNode> {
    node.children().iter().find_map(|child| match child {
        GreenChild::Node(child) if child.kind() == kind => Some(child.as_ref()),
        _ => None,
    })
}

fn child_offset(node: &GreenNode, kind: SyntaxKind) -> Option<usize> {
    let mut offset = 0usize;
    for child in node.children() {
        if matches!(child, GreenChild::Node(child) if child.kind() == kind) {
            return Some(offset);
        }
        offset += child.text_len() as usize;
    }
    None
}

pub(super) fn next_significant(tokens: &[LosslessLexeme<'_>], mut index: usize) -> Option<usize> {
    while let Some(token) = tokens.get(index) {
        if token.kind.is_trivia() {
            index += 1;
        } else {
            return Some(index);
        }
    }
    None
}

fn next_non_whitespace(tokens: &[LosslessLexeme<'_>], mut index: usize) -> Option<usize> {
    while let Some(token) = tokens.get(index) {
        match token.kind {
            SyntaxKind::Whitespace => index += 1,
            SyntaxKind::Comment | SyntaxKind::Newline => return None,
            _ => return Some(index),
        }
    }
    None
}

fn next_same_line_token(tokens: &[LosslessLexeme<'_>], mut index: usize) -> Option<usize> {
    while let Some(token) = tokens.get(index) {
        match token.kind {
            SyntaxKind::Whitespace | SyntaxKind::Comment => index += 1,
            SyntaxKind::Newline => return Some(index),
            _ => return Some(index),
        }
    }
    None
}

pub(super) fn next_significant_same_line(
    tokens: &[LosslessLexeme<'_>],
    mut index: usize,
) -> Option<usize> {
    while let Some(token) = tokens.get(index) {
        match token.kind {
            SyntaxKind::Whitespace | SyntaxKind::Comment => index += 1,
            SyntaxKind::Newline => return None,
            _ => return Some(index),
        }
    }
    None
}

pub(super) fn matching_paren(tokens: &[LosslessLexeme<'_>], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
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

pub(super) fn is_statement_start(tokens: &[LosslessLexeme<'_>], index: usize) -> bool {
    for previous in (0..index).rev() {
        match tokens[previous].kind {
            SyntaxKind::Whitespace | SyntaxKind::Comment => continue,
            kind => {
                return matches!(
                    kind,
                    SyntaxKind::Newline
                        | SyntaxKind::EndKw
                        | SyntaxKind::RBrace
                        | SyntaxKind::LBrace
                        | SyntaxKind::Semicolon
                );
            }
        }
    }
    true
}

fn apply_edits(source: &str, edits: Vec<Edit>) -> Result<String, Vec<MigrationDiagnostic>> {
    let mut output = String::with_capacity(source.len());
    let mut diagnostics = Vec::new();
    let mut cursor = 0usize;
    for edit in edits {
        if edit.old_span.start < cursor
            || edit.old_span.end < edit.old_span.start
            || edit.old_span.end > source.len()
        {
            diagnostics.push(MigrationDiagnostic {
                old_span: edit.old_span,
                new_span: MigrationSpan::new(edit.old_span.start, edit.old_span.start),
                reason: "migration rules produced overlapping or invalid edits".into(),
            });
            continue;
        }
        output.push_str(&source[cursor..edit.old_span.start]);
        output.push_str(&edit.replacement);
        cursor = edit.old_span.end;
    }
    output.push_str(&source[cursor..]);
    if diagnostics.is_empty() {
        Ok(output)
    } else {
        Err(diagnostics)
    }
}
