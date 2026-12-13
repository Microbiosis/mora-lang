//! Stage B / B2b 验收：CST 字面量解码。',
//!
//! 一是解码语义（进制、后缀、转义、位宽越界），二是全仓扫过所有字面量 token。

use mora::common::{DType, Literal, Span};
use mora::hir::error::HirParseError;
use mora::hir::{NodeIdGen, parse_hir, parse_literal};
use mora::syntax::{SyntaxKind, parse_green, tokenize};

fn span() -> Span {
    Span::new(1, 0)
}

fn decode(kind: SyntaxKind, text: &str) -> Result<Literal, HirParseError> {
    parse_literal(kind, text, span())
}

#[test]
fn integer_and_float_literals() {
    assert!(matches!(
        decode(SyntaxKind::IntLit, "42").ok(),
        Some(Literal::Int(42, _))
    ));
    // Mora 的数字字面量只有十进制（含下划线分隔）；词法层不接受 0x/0b 前缀，
    // 因此这里不做进制断言，避免把不存在的语法当成契约。
    assert!(matches!(
        decode(SyntaxKind::IntLit, "1_000_000").ok(),
        Some(Literal::Int(1_000_000, _))
    ));
    assert!(
        matches!(decode(SyntaxKind::FloatLit, "1.5").ok(), Some(Literal::Float(value, _)) if (value - 1.5).abs() < 1e-9)
    );
}

#[test]
fn typed_width_literals_keep_their_dtype() {
    match decode(SyntaxKind::TypedIntLit, "8i8").ok() {
        Some(Literal::TypedInt(8, DType::I8, _)) => {}
        other => panic!("8i8 应解码为 TypedInt(I8)，实得 {other:?}"),
    }
    match decode(SyntaxKind::TypedIntLit, "255u8").ok() {
        Some(Literal::TypedInt(255, DType::U8, _)) => {}
        other => panic!("255u8 应解码为 TypedInt(U8)，实得 {other:?}"),
    }
    match decode(SyntaxKind::TypedFloatLit, "1.5f16").ok() {
        Some(Literal::TypedFloat(value, DType::F16, _)) if (value - 1.5).abs() < 1e-6 => {}
        other => panic!("1.5f16 应解码为 TypedFloat(F16)，实得 {other:?}"),
    }
    assert!(
        decode(SyntaxKind::TypedIntLit, "999i8").is_err(),
        "超出 i8 范围的常量必须被拒绝（与旧前端一致）"
    );
}

#[test]
fn string_and_char_escapes_are_decoded() {
    match decode(SyntaxKind::StringLit, "\"a\\nb\"").ok() {
        Some(Literal::String(value, _)) => assert_eq!(value, "a\nb"),
        other => panic!("字符串应解码为带换行的值，实得 {other:?}"),
    }
    match decode(SyntaxKind::StringLit, "\"quote: \\\"\"").ok() {
        Some(Literal::String(value, _)) => assert_eq!(value, "quote: \""),
        other => panic!("转义引号解码失败: {other:?}"),
    }
    match decode(SyntaxKind::CharLit, "'x'").ok() {
        Some(Literal::Char(value, _)) => assert_eq!(value, 'x'),
        other => panic!("字符字面量解码失败: {other:?}"),
    }
    assert!(matches!(
        decode(SyntaxKind::TrueKw, "true").ok(),
        Some(Literal::Bool(true, _))
    ));
    assert!(matches!(
        decode(SyntaxKind::FalseKw, "false").ok(),
        Some(Literal::Bool(false, _))
    ));
    assert!(matches!(
        decode(SyntaxKind::NilKw, "nil").ok(),
        Some(Literal::Nil(_))
    ));
}

#[test]
fn every_repo_literal_decodes() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "mora") {
                out.push(path);
            }
        }
    }
    let root_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for sub in ["std", "examples", "test_data"] {
        walk(&root_dir.join(sub), &mut files);
    }
    assert!(files.len() >= 20, "样本文件过少: {}", files.len());

    let mut total = 0usize;
    let mut failed = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read");
        let green = parse_green(&source);
        let _ = &green;
        for token in tokenize(&source) {
            if !mora::hir::is_literal_token(token.kind) {
                continue;
            }
            total += 1;
            let text = token.text;
            if parse_literal(token.kind, text, span()).is_err() {
                failed.push(format!("{}: {:?} {:?}", path.display(), token.kind, text));
            }
        }
    }
    assert!(total >= 500, "字面量数量异常偏少: {total}");
    assert!(
        failed.is_empty(),
        "{total} 个字面量中 {} 个解码失败:\n{}",
        failed.len(),
        failed
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// 解码失败时**原样透传词法层诊断**：措辞与原因都来自 `crate::lexer`，
/// 不在 HIR 侧另造一套；调用方据此上报翻译错误，不能静默丢弃字面量。
#[test]
fn invalid_literals_surface_lexer_diagnostics() {
    let cases = [
        (SyntaxKind::TypedIntLit, "1i7", "Unknown numeric suffix"),
        (SyntaxKind::TypedFloatLit, "1.5f7", "Unknown numeric suffix"),
        (SyntaxKind::TypedIntLit, "999i8", "Invalid integer literal"),
        (SyntaxKind::CharLit, "'\\q'", "char"),
    ];
    for (kind, text, needle) in cases {
        let error = decode(kind, text).expect_err("非法字面量必须解码失败");
        assert!(
            error
                .message()
                .to_lowercase()
                .contains(&needle.to_lowercase()),
            "{text} 的诊断应含 {needle:?}，实得: {error}"
        );
    }
}

#[test]
fn invalid_literal_error_preserves_decoder_text_and_parse_prefix() {
    let cases = [
        (
            SyntaxKind::TypedIntLit,
            "1i7",
            "Unknown numeric suffix 'i7' in literal: 1i7",
        ),
        (
            SyntaxKind::TypedIntLit,
            "999i8",
            "Invalid integer literal: 999i8",
        ),
        (
            SyntaxKind::CharLit,
            "'\\q'",
            "Unsupported char escape '\\q'",
        ),
    ];
    for (kind, text, message) in cases {
        let error = decode(kind, text).expect_err("invalid literal must fail");
        assert_eq!(error.message(), message);
        assert_eq!(error.to_string(), format!("parse error: {message}"));
    }
}

#[test]
fn hir_literal_lowering_preserves_decoder_message_and_position() {
    let mut ids = NodeIdGen::new();
    let errors = match parse_hir("let x = 999i8\n", &mut ids) {
        Ok(_) => panic!("invalid literal must fail HIR lowering"),
        Err(errors) => errors,
    };
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].message, "Invalid integer literal: 999i8");
    assert_eq!(
        errors[0].to_string(),
        "Invalid integer literal: 999i8 at 1:9"
    );
}
