//! Semantics-preserving formatting over the v2 concrete syntax tree.
//!
//! Every end-to-end case here uses the v2 lexical contract: comments are `//`
//! and `/* */`, and `--` is two unary minus tokens. Legacy `--` comment
//! projections belong to the pre-cutover production lexer and are covered only
//! through synthetic CST `Comment` tokens.

use mora::syntax::SyntaxKind;
use mora::syntax::format::{format_cst, format_cst_with_tokens, format_document};
use mora::syntax::green::{GreenChild, GreenNode};

fn format_source(source: &str) -> String {
    format_document(source)
}

#[test]
fn formatter_preserves_double_minus_and_is_idempotent() {
    let source = "let x=--1\n";
    let once = format_source(source);
    let twice = format_source(&once);
    assert_eq!(once, "let x = - -1\n");
    assert_eq!(twice, once);
}

#[test]
fn formatter_keeps_v2_comments_and_separates_double_minus() {
    let source = "let x=- -1 // keep\nlet y=2 // trailing\nlet z=--2\n";
    let expected = "let x = - -1 // keep\nlet y = 2 // trailing\nlet z = - -2\n";
    assert_eq!(format_source(source), expected);
}

#[test]
fn formatter_preserves_compact_v2_comments() {
    let source = "//compact header\nlet x=1//compact trailing\nlet y=--2\n";
    let expected = "//compact header\nlet x = 1 //compact trailing\nlet y = - -2\n";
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
fn formatter_does_not_reinterpret_comment_tokens_from_cst() {
    let root = GreenNode::new(
        SyntaxKind::SourceFile,
        vec![
            GreenChild::Token(mora::syntax::GreenToken::new(SyntaxKind::LetKw, "let")),
            GreenChild::Token(mora::syntax::GreenToken::new(SyntaxKind::Whitespace, " ")),
            GreenChild::Token(mora::syntax::GreenToken::new(SyntaxKind::Ident, "x")),
            GreenChild::Token(mora::syntax::GreenToken::new(SyntaxKind::Whitespace, " ")),
            GreenChild::Token(mora::syntax::GreenToken::new(SyntaxKind::Assign, "=")),
            GreenChild::Token(mora::syntax::GreenToken::new(SyntaxKind::Whitespace, " ")),
            GreenChild::Token(mora::syntax::GreenToken::new(
                SyntaxKind::Comment,
                "// operand comment",
            )),
            GreenChild::Token(mora::syntax::GreenToken::new(SyntaxKind::Newline, "\n")),
        ],
    );
    assert_eq!(format_cst(&root), "let x = // operand comment\n");
}

#[test]
fn formatter_preserves_exact_token_text_and_boundaries() {
    let source = "print(// compact comment\n1)\n";
    let rendered = format_cst_with_tokens(&mora::syntax::parse_green_v2(source));
    assert_eq!(rendered.text, "print( // compact comment\n1)\n");

    let actual: Vec<_> = rendered
        .tokens
        .iter()
        .map(|token| (token.kind, token.text.as_str(), token.start, token.end))
        .collect();
    let expected = [
        (SyntaxKind::Ident, "print", 0, 5),
        (SyntaxKind::LParen, "(", 5, 6),
        (SyntaxKind::Comment, "// compact comment", 7, 25),
        (SyntaxKind::IntLit, "1", 26, 27),
        (SyntaxKind::RParen, ")", 27, 28),
    ];
    assert_eq!(actual, expected, "exact rendered token stream changed");
}

#[test]
fn formatter_drops_trailing_whitespace_from_line_comments() {
    let formatted = format_source("let x = 1 // trailing spaces   \nlet y = 2\n");
    assert_eq!(formatted, "let x = 1 // trailing spaces\nlet y = 2\n");
    assert!(
        formatted.lines().all(|line| line == line.trim_end()),
        "formatted output keeps trailing whitespace:\n{formatted:?}"
    );
}

#[test]
fn formatter_drops_blank_line_indentation_inside_block_comments() {
    let formatted = format_source("/* head   \n   \n  tail */\nlet x=1\n");
    assert_eq!(formatted, "/* head\n\n  tail */\nlet x = 1\n");
    assert!(
        formatted.lines().all(|line| line == line.trim_end()),
        "formatted output keeps blank-line indentation:\n{formatted:?}"
    );
}

#[test]
fn formatter_output_preserves_stdout_and_exit_status() {
    use std::process::Command;

    use mora::test_support::TempDir;

    let directory = TempDir::new("cst_format_execution_parity");
    let original_path = directory.file("original.mora");
    let formatted_path = directory.file("formatted.mora");
    let source = "print(// compact comment\n1)\n";
    std::fs::write(&original_path, source).expect("write original fixture");
    std::fs::write(&formatted_path, format_source(source)).expect("write formatted fixture");

    let run = |path: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_mora"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .arg("run")
            .arg(path)
            .output()
            .expect("run formatted fixture")
    };
    let original = run(&original_path);
    let formatted = run(&formatted_path);
    assert!(
        original.status.success(),
        "original fixture failed:\n{}",
        String::from_utf8_lossy(&original.stderr)
    );
    assert_eq!(
        original.status.code(),
        formatted.status.code(),
        "exit status changed"
    );
    assert_eq!(original.stdout, formatted.stdout, "stdout changed");
    assert_eq!(String::from_utf8_lossy(&original.stdout), "1\n");
}
