//! Contract tests for neutral common-domain errors and their MoraError projections.

use mora::common::BinaryOp;
use mora::common::dtype::{DType, DTypeError, Device, ScalarError, ScalarValue};
use mora::common::kernel_ir::{KernelExpr, KernelIrError, KernelProgram, KernelStmt};
use mora::error::MoraError;
use mora::flow::{eval_binary, eval_unary_neg_fbip};
use mora::value::Value;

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
