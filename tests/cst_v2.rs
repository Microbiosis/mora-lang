use mora::common::ids::SourceId;
use mora::syntax::SyntaxKind;
use mora::syntax::green::{GreenChild, GreenNode};
use mora::syntax::parser::parse_into_green_with_source_id;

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
    let cst = parse_into_green_with_source_id(source_id, source);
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
    let cst = parse_into_green_with_source_id(SourceId::new(23), source);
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
    let cst = parse_into_green_with_source_id(SourceId::new(29), source);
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
