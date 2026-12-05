//! Semantics-preserving formatting over the v2 concrete syntax tree.

use mora::syntax::format::format_document;

fn format_source(source: &str) -> String {
    format_document(source)
}

#[test]
fn formatter_preserves_double_minus_and_is_idempotent() {
    let source = "let x=--1\n";
    let once = format_source(source);
    let twice = format_source(&once);
    assert_eq!(once, twice);
    assert!(once.contains("- -1") || once.contains("-(-1)"), "{once}");
}

#[test]
fn formatter_preserves_comments_while_separating_inline_double_minus() {
    let source = "let x=--1 // keep\nlet y=2 -- trailing\nlet z=-- 2\n";
    let expected = "let x = - -1 // keep\nlet y = 2 -- trailing\nlet z = - -2\n";
    assert_eq!(format_source(source), expected);
}

#[test]
fn formatter_preserves_mutable_borrow_token_boundaries() {
    for (source, expected) in [
        ("let x=&mut value\n", "let x = &mut value\n"),
        ("let x=& mut\n", "let x = & mut\n"),
    ] {
        assert_eq!(format_source(source), expected, "{source}");
    }
}

#[test]
fn formatter_preserves_separated_punctuation_tokens() {
    for (source, expected) in [
        ("let x=1 . 2\n", "let x = 1 .2\n"),
        ("let x=a : : b\n", "let x = a: : b\n"),
        ("let x=a . . b\n", "let x = a. .b\n"),
        ("let x=a , , b\n", "let x = a, , b\n"),
        ("let x=- >2\n", "let x = - > 2\n"),
    ] {
        assert_eq!(format_source(source), expected, "{source}");
    }
}

#[test]
fn formatter_preserves_line_and_block_comment_text() {
    let source = "// line\nlet x=1/* block\n   text */\n";
    assert_eq!(
        format_source(source),
        "// line\nlet x = 1 /* block\n   text */\n"
    );
}

#[test]
fn formatter_preserves_compact_legacy_comments() {
    let source = "--compact header\nlet x=1--compact trailing\nlet y=--2\n";
    let expected = "--compact header\nlet x = 1 --compact trailing\nlet y = - -2\n";
    assert_eq!(format_source(source), expected);
}
