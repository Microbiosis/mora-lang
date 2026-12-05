use mora::common::ids::SourceId;
use mora::syntax::SyntaxKind;
use mora::syntax::green::{GreenChild, GreenNode};
use mora::syntax::parser::parse;
use mora::syntax::tokenize;

fn parse_source(source_id: SourceId, source: &str) -> GreenNode {
    parse(source_id, tokenize(source))
}

fn error_nodes(root: &GreenNode) -> Vec<(usize, usize, String)> {
    let mut found = Vec::new();
    let mut stack = vec![(root, 0usize)];
    while let Some((node, offset)) = stack.pop() {
        if node.kind() == SyntaxKind::ErrorNode {
            found.push((offset, offset + node.text_len() as usize, node.to_text()));
            continue;
        }
        let mut child_offset = offset;
        let mut children = Vec::new();
        for child in node.children() {
            children.push((child, child_offset));
            child_offset += child.text_len() as usize;
        }
        for (child, child_offset) in children.into_iter().rev() {
            if let GreenChild::Node(child) = child {
                stack.push((child, child_offset));
            }
        }
    }
    found
}

#[test]
fn parser_never_silently_discards_unexpected_tokens() {
    let source = "for x in xs junk junk2 end";
    let source_id = SourceId::new(17);
    let cst = parse_source(source_id, source);
    assert!(cst.has_error_node());
    assert_eq!(cst.text(), source);
    assert!(
        cst.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "E1001")
    );
    assert!(
        cst.diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.span.source_id() == source_id)
    );
}

#[test]
fn diagnostics_match_error_node_spans() {
    let source = "for x in xs junk junk2 end";
    let cst = parse_source(SourceId::new(23), source);
    let errors = error_nodes(&cst);
    let diagnostics = cst.diagnostics();

    assert_eq!(errors.len(), 2);
    assert_eq!(diagnostics.len(), errors.len());
    for ((start, end, text), diagnostic) in errors.iter().zip(&diagnostics) {
        assert_eq!(diagnostic.code, "E1001");
        assert_eq!(diagnostic.span.start(), *start);
        assert_eq!(diagnostic.span.end(), *end);
        assert_eq!(&source[*start..*end], text);
    }
}

#[test]
fn match_arm_without_arrow_is_not_silently_accepted() {
    let source = "match value { 1 }";
    let cst = parse_source(SourceId::new(29), source);
    assert!(cst.has_error_node());
    assert_eq!(cst.text(), source);
    assert!(cst.diagnostics().iter().any(|d| d.code == "E1001"));
}

#[test]
fn red_tree_diagnostics_use_absolute_offsets() {
    let source = "let before = 0\nfor x in xs junk end";
    let root = mora::syntax::parse(source);
    let for_node = root
        .children()
        .into_iter()
        .find_map(|child| match child {
            mora::syntax::SyntaxElement::Node(node) if node.kind() == SyntaxKind::ForStmt => {
                Some(node)
            }
            _ => None,
        })
        .expect("for statement");

    assert!(root.has_error_node());
    assert_eq!(root.text(), source);
    assert_eq!(root.diagnostics(), for_node.diagnostics());
    assert!(root.diagnostics().iter().all(|d| d.span.start() > 0));
}

#[test]
fn parser_consumes_lossless_lexemes_and_public_parse_forwards_source_id() {
    let source = "let x = 1\n";
    let source_id = SourceId::new(31);
    let lexemes = tokenize(source);
    let from_lexemes = parse(source_id, lexemes);
    let from_public_api = parse(source_id, tokenize(source));

    assert_eq!(from_lexemes.text(), source);
    assert_eq!(from_public_api.text(), source);
    assert!(from_lexemes.diagnostics().is_empty());
    assert!(from_public_api.diagnostics().is_empty());
}

#[test]
fn match_missing_arrow_diagnostic_has_context_and_arm_end_span() {
    let source = "match value { 1 }";
    let source_id = SourceId::new(37);
    let cst = parse_source(source_id, source);
    let diagnostic = cst
        .diagnostics()
        .into_iter()
        .find(|diagnostic| {
            diagnostic
                .message
                .contains("expected '->' or '=>' after match arm pattern")
        })
        .expect("contextual missing-arrow diagnostic");

    assert_eq!(diagnostic.code, "E1001");
    assert_eq!(diagnostic.span.source_id(), source_id);
    assert_eq!(
        diagnostic.span.start(),
        source.find('}').expect("closing brace")
    );
    assert_eq!(diagnostic.span.end(), diagnostic.span.start());
}

#[test]
fn select_missing_arrow_and_trailing_tokens_are_visible() {
    let source = "select\n  case ch.recv() junk\nend";
    let source_id = SourceId::new(41);
    let cst = parse_source(source_id, source);
    let diagnostics = cst.diagnostics();
    let missing_arrow = diagnostics
        .iter()
        .find(|diagnostic| {
            diagnostic
                .message
                .contains("expected '->' or '=>' after select arm condition")
        })
        .expect("contextual select missing-arrow diagnostic");
    let trailing = diagnostics
        .iter()
        .find(|diagnostic| {
            diagnostic.span.start() == source.find("junk").expect("trailing token")
                && diagnostic.span.end()
                    == source.find("junk").expect("trailing token") + "junk".len()
        })
        .expect("trailing token diagnostic");

    assert_eq!(cst.text(), source);
    assert_eq!(missing_arrow.span.source_id(), source_id);
    assert_eq!(missing_arrow.span.start(), source.find("junk").unwrap());
    assert_eq!(missing_arrow.span.end(), missing_arrow.span.start());
    assert_eq!(trailing.code, "E1001");
    assert_eq!(trailing.span.source_id(), source_id);
}

#[test]
fn error_token_diagnostic_uses_exact_invalid_character_span() {
    let source = "let x: §\n";
    let source_id = SourceId::new(43);
    let cst = parse_source(source_id, source);
    let diagnostic = cst
        .diagnostics()
        .into_iter()
        .find(|diagnostic| diagnostic.message == "invalid token")
        .expect("invalid token diagnostic");

    assert_eq!(diagnostic.code, "E1001");
    assert_eq!(diagnostic.span.source_id(), source_id);
    assert_eq!(
        diagnostic.span.start(),
        source.find('§').expect("invalid character")
    );
    assert_eq!(
        diagnostic.span.end(),
        source.find('§').expect("invalid character") + '§'.len_utf8()
    );
}
