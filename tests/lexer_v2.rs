use mora::common::ids::SourceId;
use mora::syntax::lexer::{Lexeme, TokenKind, lex};

#[test]
fn double_minus_is_two_unary_tokens_and_comments_are_removed() {
    let tokens = lex(
        "--1 // comment\n/* block */ let mut x = 1",
        SourceId::new(1),
    );
    assert_eq!(
        tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
        vec![
            TokenKind::Minus,
            TokenKind::Minus,
            TokenKind::IntLiteral,
            TokenKind::Let,
            TokenKind::Mut,
            TokenKind::Identifier,
            TokenKind::Assign,
            TokenKind::IntLiteral,
        ]
    );
    assert!(!tokens.iter().any(|token| token.text.contains("comment")));
}

#[test]
fn lexemes_keep_source_ids_and_utf8_byte_spans() {
    let source = "// α\nlet μ = \"🦀\" + 1";
    let source_id = SourceId::new(42);
    let tokens = lex(source, source_id);
    assert_eq!(tokens.len(), 6);

    assert_lexeme(&tokens[0], TokenKind::Let, "let", 6, 9, source_id);
    assert_lexeme(&tokens[1], TokenKind::Identifier, "μ", 10, 12, source_id);
    assert_lexeme(&tokens[2], TokenKind::Assign, "=", 13, 14, source_id);
    assert_lexeme(
        &tokens[3],
        TokenKind::StringLiteral,
        "\"🦀\"",
        15,
        21,
        source_id,
    );
    assert_lexeme(&tokens[4], TokenKind::Plus, "+", 22, 23, source_id);
    assert_lexeme(&tokens[5], TokenKind::IntLiteral, "1", 24, 25, source_id);
}

#[test]
fn operators_use_longest_match_and_respect_identifier_boundaries() {
    let tokens = lex(
        "-> => == != << >> .. ... |> :: ,, &mut | @ ? # &mutx",
        SourceId::new(7),
    );
    assert_eq!(
        tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
        vec![
            TokenKind::Arrow,
            TokenKind::FatArrow,
            TokenKind::EqEq,
            TokenKind::NotEq,
            TokenKind::Shl,
            TokenKind::Shr,
            TokenKind::DotDot,
            TokenKind::DotDotDot,
            TokenKind::PipeArrow,
            TokenKind::ColonColon,
            TokenKind::CommaComma,
            TokenKind::AmpMut,
            TokenKind::Pipe,
            TokenKind::At,
            TokenKind::Question,
            TokenKind::Hash,
            TokenKind::Amp,
            TokenKind::Identifier,
        ]
    );
    assert_eq!(tokens.last().map(|token| token.text.as_str()), Some("mutx"));
}

#[test]
fn keywords_follow_v2_and_removed_keywords_become_identifiers() {
    let tokens = lex(
        "fn main let mut pub mod use struct enum trait impl if else loop while for in match return break continue true false nil task import export assign",
        SourceId::new(8),
    );
    assert_eq!(
        tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
        vec![
            TokenKind::Fn,
            TokenKind::Identifier,
            TokenKind::Let,
            TokenKind::Mut,
            TokenKind::Pub,
            TokenKind::Mod,
            TokenKind::Use,
            TokenKind::Struct,
            TokenKind::Enum,
            TokenKind::Trait,
            TokenKind::Impl,
            TokenKind::If,
            TokenKind::Else,
            TokenKind::Loop,
            TokenKind::While,
            TokenKind::For,
            TokenKind::In,
            TokenKind::Match,
            TokenKind::Return,
            TokenKind::Break,
            TokenKind::Continue,
            TokenKind::True,
            TokenKind::False,
            TokenKind::Nil,
            TokenKind::Identifier,
            TokenKind::Identifier,
            TokenKind::Identifier,
            TokenKind::Identifier,
        ]
    );
}

#[test]
fn reserved_effect_labels_have_dedicated_token_kinds() {
    let tokens = lex("pure io async stm", SourceId::new(11));
    assert_eq!(
        tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
        vec![
            TokenKind::Pure,
            TokenKind::Io,
            TokenKind::Async,
            TokenKind::Stm,
        ]
    );

    for (text, kind) in [
        ("pure", TokenKind::Pure),
        ("io", TokenKind::Io),
        ("async", TokenKind::Async),
        ("stm", TokenKind::Stm),
    ] {
        assert_eq!(mora::syntax::lexer::keyword(text), Some(kind));
        assert_eq!(mora::syntax::SyntaxKind::keyword(text), None);
    }

    let lossless = mora::syntax::tokenize("pure io async stm");
    assert!(
        lossless
            .iter()
            .filter(|token| !token.kind.is_trivia())
            .all(|token| token.kind == mora::syntax::SyntaxKind::Ident)
    );
}

#[test]
fn malformed_input_emits_error_tokens_without_losing_bytes() {
    let source = "§ \"abc /*";
    let tokens = lex(source, SourceId::new(9));
    assert_eq!(tokens.len(), 2);
    assert_lexeme(&tokens[0], TokenKind::Error, "§", 0, 2, SourceId::new(9));
    assert_lexeme(
        &tokens[1],
        TokenKind::Error,
        "\"abc /*",
        3,
        source.len(),
        SourceId::new(9),
    );

    let source = "ok /* open";
    let tokens = lex(source, SourceId::new(10));
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].kind, TokenKind::Identifier);
    assert_eq!(tokens[1].kind, TokenKind::Error);
    assert_eq!(tokens[1].text, "/* open");
    assert_eq!(tokens[1].span.start(), 3);
    assert_eq!(tokens[1].span.end(), source.len());
}

fn assert_lexeme(
    token: &Lexeme,
    kind: TokenKind,
    text: &str,
    start: usize,
    end: usize,
    source_id: SourceId,
) {
    assert_eq!(token.kind, kind);
    assert_eq!(token.text, text);
    assert_eq!(token.span.source_id(), source_id);
    assert_eq!(token.span.start(), start);
    assert_eq!(token.span.end(), end);
}
