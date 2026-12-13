//! Contract tests for neutral common-domain errors and their MoraError projections.

use mora::common::BinaryOp;
use mora::common::Span;
use mora::common::diagnostic::{Diagnostic, Label, Severity, Suggestion};
use mora::common::dtype::{DType, DTypeError, Device, ScalarError, ScalarValue};
use mora::common::ids::SourceId;
use mora::common::kernel_ir::{KernelExpr, KernelIrError, KernelProgram, KernelStmt};
use mora::common::span::SourceSpan;
use mora::common::type_error::{TypeError, format_error};
use mora::error::MoraError;
use mora::runtime::value::Value;
use mora::runtime::value_ops::{eval_binary, eval_unary_neg_fbip};

fn assert_runtime(error: MoraError, message: &str) {
    assert_eq!(error.kind_name(), "runtime");
    assert_eq!(error.message(), message);
    assert_eq!(error.to_string(), message);
}

#[test]
fn dtype_and_device_errors_preserve_existing_messages() {
    let overflow: DTypeError = DType::I8.check_int_range(128).unwrap_err();
    assert_eq!(
        overflow.to_string(),
        "Integer literal 128 out of range for dtype 'i8' (valid range: -128..=127)"
    );
    assert_eq!(
        MoraError::from(overflow).message(),
        "Integer literal 128 out of range for dtype 'i8' (valid range: -128..=127)"
    );

    let unsupported = DType::F32.check_int_range(1).unwrap_err();
    assert_eq!(
        unsupported.to_string(),
        "DType 'f32' does not support integer range check"
    );

    for (raw, expected) in [
        ("cuda:nope", "Invalid CUDA device index in 'cuda:nope'"),
        ("metal:-1", "Invalid Metal device index in 'metal:-1'"),
        (
            "vulkan:65536",
            "Invalid Vulkan device index in 'vulkan:65536'",
        ),
        (
            "tpu",
            "Unknown device 'tpu' (expected 'cpu', 'cuda:N', 'metal:N', or 'vulkan:N')",
        ),
    ] {
        let error = Device::parse(raw).unwrap_err();
        assert_eq!(error.to_string(), expected);
        assert_runtime(MoraError::from(error), expected);
    }
}

#[test]
fn scalar_errors_preserve_existing_messages() {
    let cases = [
        (
            ScalarValue::from_i64_checked(128, DType::I8).unwrap_err(),
            "integer overflow: 128 out of range for i8",
        ),
        (
            ScalarValue::I32(i32::MIN).neg().unwrap_err(),
            "integer overflow in unary negation of i32::MIN",
        ),
        (
            ScalarValue::U64(1).neg().unwrap_err(),
            "cannot negate unsigned integer scalar of dtype 'u64'",
        ),
        (
            ScalarValue::eval_binary(&BinaryOp::Add, ScalarValue::I8(1), ScalarValue::I16(2))
                .unwrap_err(),
            "DType mismatch: cannot apply Add to 'i8' and 'i16' without explicit cast",
        ),
        (
            ScalarValue::eval_binary(&BinaryOp::Div, ScalarValue::I8(1), ScalarValue::I8(0))
                .unwrap_err(),
            "division by zero in 'i8' arithmetic",
        ),
        (
            ScalarValue::eval_binary(
                &BinaryOp::Add,
                ScalarValue::U64(u64::MAX),
                ScalarValue::U64(1),
            )
            .unwrap_err(),
            "u64 overflow: 18446744073709551615 + 1",
        ),
    ];
    for (error, expected) in cases {
        assert_eq!(error.to_string(), expected);
        assert_runtime(MoraError::from(error), expected);
    }
}

#[test]
fn kernel_ir_errors_preserve_serialization_messages_and_round_trip() {
    let program = KernelProgram {
        name: "add".to_string(),
        params: Vec::new(),
        shared: Vec::new(),
        body: vec![KernelStmt::Assign {
            name: "x".to_string(),
            expr: KernelExpr::ConstI32(7),
        }],
    };
    let bytes = program.encode_bytes();
    assert_eq!(KernelProgram::decode_bytes(&bytes).unwrap(), program);
    assert_eq!(
        KernelProgram::decode_bytes(&bytes).unwrap().encode_bytes(),
        bytes
    );

    let trailing = KernelProgram::decode_bytes(&[bytes.as_slice(), &[0]].concat()).unwrap_err();
    assert_eq!(
        trailing.to_string(),
        "trailing 1 bytes in KernelProgram binary payload"
    );
    let projected: MoraError = trailing.into();
    assert_eq!(projected.kind_name(), "serialization");
    assert_eq!(
        projected.message(),
        "trailing 1 bytes in KernelProgram binary payload"
    );
    assert_eq!(
        projected.to_string(),
        "serialization error: trailing 1 bytes in KernelProgram binary payload"
    );

    let truncated: KernelIrError = KernelProgram::decode_bytes(&[]).unwrap_err();
    assert_eq!(
        truncated.to_string(),
        "unexpected EOF reading u32 in KernelProgram"
    );
    let eof: MoraError = truncated.into();
    assert_eq!(eof.kind_name(), "serialization");
    assert_eq!(eof.message(), "unexpected EOF reading u32 in KernelProgram");
}

#[test]
fn projections_preserve_runtime_error_behavior() {
    let mismatch = eval_binary(
        Value::Scalar(ScalarValue::I8(1)),
        &BinaryOp::Add,
        Value::Scalar(ScalarValue::I16(2)),
    )
    .unwrap_err();
    assert_runtime(
        mismatch,
        "DType mismatch: cannot apply Add to 'i8' and 'i16' without explicit cast",
    );

    let overflow =
        eval_unary_neg_fbip(Value::Scalar(ScalarValue::I32(i32::MIN)), None, None).unwrap_err();
    assert_runtime(overflow, "integer overflow in unary negation of i32::MIN");

    let source: ScalarError = ScalarValue::U8(1).neg().unwrap_err();
    let projected = MoraError::from(source).with_prefix("ctx: ");
    assert_eq!(projected.kind_name(), "runtime");
    assert_eq!(
        projected.message(),
        "ctx: cannot negate unsigned integer scalar of dtype 'u8'"
    );
}

#[test]
fn public_type_error_constructors_preserve_fields_and_spans() {
    let plain = TypeError::new(7, "plain message");
    assert_eq!(plain.line, 7);
    assert_eq!(plain.column, 0);
    assert_eq!(plain.message, "plain message");
    assert_eq!(plain.expected, None);
    assert_eq!(plain.actual, None);
    assert_eq!(plain.hint, None);
    assert_eq!(plain.diagnostic, None);

    let spanned = TypeError::from_span(&Span::new(8, 9), "spanned message");
    assert_eq!((spanned.line, spanned.column), (8, 9));
    assert_eq!(spanned.message, "spanned message");

    let detailed = TypeError::from_span_with_detail(
        &Span::new(10, 11),
        "span detail",
        "expected span",
        "actual span",
        "span hint",
    );
    assert_eq!((detailed.line, detailed.column), (10, 11));
    assert_eq!(detailed.message, "span detail");
    assert_eq!(detailed.expected.as_deref(), Some("expected span"));
    assert_eq!(detailed.actual.as_deref(), Some("actual span"));
    assert_eq!(detailed.hint.as_deref(), Some("span hint"));

    let detailed = TypeError::with_detail(
        12,
        "line detail",
        "expected line",
        "actual line",
        "line hint",
    );
    assert_eq!((detailed.line, detailed.column), (12, 0));
    assert_eq!(detailed.message, "line detail");
    assert_eq!(detailed.expected.as_deref(), Some("expected line"));
    assert_eq!(detailed.actual.as_deref(), Some("actual line"));
    assert_eq!(detailed.hint.as_deref(), Some("line hint"));

    let hinted = detailed.with_hint("replacement hint");
    assert_eq!(hinted.hint.as_deref(), Some("replacement hint"));
}

#[test]
fn public_type_error_formatting_preserves_legacy_diagnostics() {
    assert_eq!(
        format_error(&TypeError::new(0, "unknown position")),
        "Type error (位置未跟踪): unknown position"
    );
    assert_eq!(
        format_error(&TypeError::new(3, "line only")),
        "Type error at line 3: line only"
    );
    assert_eq!(
        format_error(&TypeError::from_span(&Span::new(4, 5), "spanned")),
        "Type error at line 4:5: spanned"
    );
    assert_eq!(
        format_error(&TypeError::with_detail(
            6,
            "mismatch",
            "int",
            "string",
            "check the annotation",
        )),
        "Type error at line 6: mismatch\n  expected: int\n  actual:   string\n  hint:     check the annotation"
    );
}

fn structured_type_error() -> (TypeError, Diagnostic) {
    let source_id = SourceId::new(7);
    let diagnostic = Diagnostic {
        code: "E9999".to_string(),
        severity: Severity::Error,
        message: "structured message".to_string(),
        span: SourceSpan::new(source_id, 10, 15),
        labels: vec![
            Label::primary(SourceSpan::new(source_id, 10, 12), "primary label"),
            Label::secondary(SourceSpan::new(source_id, 13, 15), "secondary label"),
        ],
        notes: vec!["structured note".to_string()],
        suggestions: vec![Suggestion::new(
            SourceSpan::new(source_id, 10, 15),
            "replacement",
            "structured suggestion",
        )],
    };
    let error = TypeError {
        line: 0,
        column: 0,
        message: "legacy message".to_string(),
        expected: None,
        actual: None,
        hint: None,
        diagnostic: Some(diagnostic.clone()),
    };
    (error, diagnostic)
}

#[test]
fn public_type_error_formatting_preserves_structured_diagnostics() {
    let (error, _) = structured_type_error();
    assert_eq!(
        format_error(&error),
        "E9999: structured message\n  primary 7 at 10..12: primary label\n  secondary 7 at 13..15: secondary label\n  note: structured note\n  suggestion 7 at 10..15: structured suggestion"
    );
}

#[test]
fn public_type_error_mora_projection_preserves_variants_spans_and_diagnostics() {
    let legacy = TypeError::from_span_with_detail(
        &Span::new(4, 5),
        "legacy mismatch",
        "int",
        "string",
        "legacy hint",
    );
    let projected = MoraError::from(legacy.clone());
    assert_eq!(projected.kind_name(), "typeck");
    assert_eq!(projected.span(), Some(Span::new(4, 5)));
    assert_eq!(projected.message(), format_error(&legacy));
    assert_eq!(
        projected.to_string(),
        format!("typeck error: {}", format_error(&legacy))
    );
    assert!(matches!(
        projected,
        MoraError::Spanned { ref source, .. }
            if matches!(source.as_ref(), MoraError::Typeck(_))
    ));

    let unspanned = MoraError::from(TypeError::new(0, "unknown position"));
    assert_eq!(unspanned.span(), None);
    assert!(matches!(unspanned, MoraError::Typeck(_)));

    let (structured, diagnostic) = structured_type_error();
    let projected = MoraError::from(structured.clone());
    assert_eq!(projected.span(), None);
    assert_eq!(projected.diagnostics(), &[diagnostic]);
    assert_eq!(projected.message(), format_error(&structured));
    assert!(matches!(projected, MoraError::TypeckDiagnostics { .. }));

    let first = TypeError::from_span(&Span::new(8, 9), "first");
    let (second, diagnostic) = structured_type_error();
    let projected = MoraError::from_type_errors(&[first.clone(), second.clone()]);
    assert_eq!(projected.span(), Some(Span::new(8, 9)));
    assert_eq!(projected.diagnostics(), &[diagnostic]);
    assert_eq!(
        projected.message(),
        format!("{}\n{}", format_error(&first), format_error(&second))
    );
    assert!(matches!(
        projected,
        MoraError::Spanned { ref source, .. }
            if matches!(source.as_ref(), MoraError::TypeckDiagnostics { .. })
    ));
}
