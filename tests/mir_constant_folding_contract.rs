//! Contract tests for neutral MIR constant folding and runtime parity.

use std::sync::Arc;

use mora::common::ScalarValue;
use mora::common::builtins::BuiltinKind;
use mora::mir::control::{
    BuiltinFnId, ControlConst, ControlInst, ControlProgram, OptLevel, optimize_program,
};
use mora::pipeline::{compile_source, compile_source_with_diagnostics};
use mora::runtime::CoreRuntime;
use mora::runtime::value::Value;
use mora::runtime::value::bytes::Bytes;
use mora::runtime::value::const_materialize::control_const_to_value;
use mora::runtime::vm::execute_program;

fn compile(source: &str, opt: OptLevel) -> mora::pipeline::CompiledProgram {
    compile_source_with_diagnostics(source, None, opt)
        .unwrap_or_else(|error| panic!("fixture must compile at {opt:?}: {error}"))
}

fn run(source: &str, opt: OptLevel) -> Result<Value, String> {
    let compiled = compile_source(source, None, opt).map_err(|error| error.to_string())?;
    let mut core = CoreRuntime::default();
    execute_program(Arc::new(compiled.control), &mut core)
        .map(|(value, _)| value)
        .map_err(|error| error.to_string())
}

fn control_binary_count(program: &ControlProgram) -> usize {
    program
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.insts)
        .filter(|instruction| matches!(instruction, ControlInst::Binary(..)))
        .count()
}

fn binary_count(program: &mora::pipeline::CompiledProgram) -> usize {
    control_binary_count(&program.control)
}

fn run_control(mut program: ControlProgram, opt: OptLevel) -> Result<Value, String> {
    optimize_program(&mut program, opt);
    let mut core = CoreRuntime::default();
    execute_program(Arc::new(program), &mut core)
        .map(|(value, _)| value)
        .map_err(|error| error.to_string())
}

fn replace_nth_const(program: &mut ControlProgram, index: usize, replacement: ControlConst) {
    let mut seen = 0usize;
    for function in &mut program.functions {
        for block in &mut function.blocks {
            for instruction in &mut block.insts {
                let ControlInst::Const(_, constant) = instruction else {
                    continue;
                };
                if seen == index {
                    *constant = replacement;
                    return;
                }
                seen += 1;
            }
        }
    }
    panic!("constant index {index} not found");
}

fn assert_constant_folds_to(source: &str, expected: Value) {
    let baseline = compile(source, OptLevel::None);
    let baseline_binaries = binary_count(&baseline);
    assert_eq!(
        run(source, OptLevel::None).expect("baseline execution"),
        expected
    );
    for opt in [OptLevel::Basic, OptLevel::Aggressive] {
        let optimized = compile(source, opt);
        assert!(
            binary_count(&optimized) < baseline_binaries,
            "constant expression must fold at {opt:?}: {source:?}"
        );
        assert_eq!(
            run(source, opt).expect("optimized execution"),
            expected,
            "optimized runtime value changed at {opt:?}: {source:?}"
        );
    }
}

fn assert_constant_error_preserved(source: &str, expected_fragment: &str) {
    let baseline_error =
        run(source, OptLevel::None).expect_err("fallible constant must fail at runtime");
    assert!(
        baseline_error.contains(expected_fragment),
        "unexpected runtime error for {source:?}: {baseline_error}"
    );
    let baseline_binaries = binary_count(&compile(source, OptLevel::None));
    for opt in [OptLevel::Basic, OptLevel::Aggressive] {
        let optimized_error = run(source, opt).expect_err("optimized constant must still fail");
        assert_eq!(
            optimized_error, baseline_error,
            "optimizer changed constant error behavior at {opt:?}: {source:?}"
        );
        assert_eq!(
            binary_count(&compile(source, opt)),
            baseline_binaries,
            "fallible constant must not be folded away at {opt:?}: {source:?}"
        );
    }
}

#[test]
fn optimizer_folding_matches_runtime_for_supported_constants() {
    let cases = [
        ("let result = 1 + 2\nresult\n", Value::Int(3)),
        ("let result = 1 + 2.5\nresult\n", Value::Float(3.5)),
        ("let result = 7 / 2\nresult\n", Value::Int(3)),
        ("let result = 7.0 / 2\nresult\n", Value::Float(3.5)),
        ("let result = 2 ** 3\nresult\n", Value::Int(8)),
        (
            "let result = \"a\" + \"b\"\nresult\n",
            Value::String("ab".into()),
        ),
        (
            "let result = b\"a\" + b\"b\"\nresult\n",
            Value::Bytes(Bytes::from_slice(b"ab")),
        ),
        ("let result = 'a' == 'a'\nresult\n", Value::Bool(true)),
        ("let result = 1 == 1.0\nresult\n", Value::Bool(true)),
        ("let result = 1 != 2\nresult\n", Value::Bool(true)),
        ("let result = 1 < 2.0\nresult\n", Value::Bool(true)),
        ("let result = 6 & 3\nresult\n", Value::Int(2)),
        ("let result = 1 << 3\nresult\n", Value::Int(8)),
    ];

    for (source, expected) in cases {
        let baseline = compile(source, OptLevel::None);
        let optimized = compile(source, OptLevel::Aggressive);
        assert!(
            binary_count(&optimized) < binary_count(&baseline),
            "constant expression must fold: {source:?}"
        );
        assert_eq!(
            run(source, OptLevel::None).expect("baseline execution"),
            expected
        );
        assert_eq!(
            run(source, OptLevel::Aggressive).expect("optimized execution"),
            expected,
            "optimized runtime value changed: {source:?}"
        );
    }
}

#[test]
fn optimizer_preserves_builtin_constants() {
    for (source, expected) in [
        (
            "let result = print\nresult\n",
            Value::Builtin(BuiltinKind::Print),
        ),
        (
            "let result = json\nresult\n",
            Value::Builtin(BuiltinKind::Json),
        ),
    ] {
        let baseline = compile(source, OptLevel::None);
        let optimized = compile(source, OptLevel::Aggressive);
        assert_eq!(binary_count(&baseline), binary_count(&optimized));
        assert_eq!(
            run(source, OptLevel::None).expect("baseline execution"),
            expected
        );
        assert_eq!(
            run(source, OptLevel::Aggressive).expect("optimized execution"),
            expected
        );
    }
}

#[test]
fn builtin_fn_kind_mapping_is_canonical_for_materialization() {
    for (id, expected) in [
        (BuiltinFnId::Print, BuiltinKind::Print),
        (BuiltinFnId::Range, BuiltinKind::Range),
        (BuiltinFnId::Len, BuiltinKind::Len),
        (BuiltinFnId::Tail, BuiltinKind::Tail),
        (BuiltinFnId::AssertEq, BuiltinKind::FreeFn("assert_eq")),
    ] {
        assert_eq!(id.builtin_kind(), expected);
        assert_eq!(
            control_const_to_value(&ControlConst::BuiltinFn(id)),
            Value::Builtin(expected)
        );
    }
}

#[test]
fn optimizer_preserves_fallible_constant_errors() {
    for source in [
        "let result = 1 / 0\nresult\n",
        "let result = 9223372036854775807 + 1\nresult\n",
        "let result = -9223372036854775807 - 2\nresult\n",
        "let result = 9007199254740993 > 9007199254740992.0\nresult\n",
    ] {
        let baseline = run(source, OptLevel::None);
        let optimized = run(source, OptLevel::Aggressive);
        assert!(
            baseline.is_err(),
            "fallible constant must fail at runtime: {source:?}"
        );
        assert_eq!(
            optimized, baseline,
            "optimizer changed constant error behavior: {source:?}"
        );
        assert_eq!(
            binary_count(&compile(source, OptLevel::None)),
            binary_count(&compile(source, OptLevel::Aggressive)),
            "fallible constant must not be folded away: {source:?}"
        );
    }
}

#[test]
fn optimizer_folds_same_dtype_scalar_operations() {
    let cases = [
        (
            "let result = 1i32 + 2i32\nresult\n",
            Value::Scalar(ScalarValue::I32(3)),
        ),
        (
            "let result = 7i32 - 2i32\nresult\n",
            Value::Scalar(ScalarValue::I32(5)),
        ),
        (
            "let result = 6i32 * 7i32\nresult\n",
            Value::Scalar(ScalarValue::I32(42)),
        ),
        (
            "let result = 7i32 / 2i32\nresult\n",
            Value::Scalar(ScalarValue::I32(3)),
        ),
        (
            "let result = 7i32 % 2i32\nresult\n",
            Value::Scalar(ScalarValue::I32(1)),
        ),
        (
            "let result = 2i32 ** 3i32\nresult\n",
            Value::Scalar(ScalarValue::I32(8)),
        ),
        (
            "let result = 1.5f32 + 2.0f32\nresult\n",
            Value::Scalar(ScalarValue::F32(3.5)),
        ),
        ("let result = 3i32 == 3i32\nresult\n", Value::Bool(true)),
        ("let result = 3i32 != 4i32\nresult\n", Value::Bool(true)),
        ("let result = 3i32 > 2i32\nresult\n", Value::Bool(true)),
        ("let result = 2i32 < 3i32\nresult\n", Value::Bool(true)),
        ("let result = 3i32 >= 3i32\nresult\n", Value::Bool(true)),
        ("let result = 3i32 <= 2i32\nresult\n", Value::Bool(false)),
        (
            "let result = 6i32 & 3i32\nresult\n",
            Value::Scalar(ScalarValue::I32(2)),
        ),
        (
            "let result = 6i32 | 3i32\nresult\n",
            Value::Scalar(ScalarValue::I32(7)),
        ),
        (
            "let result = 6i32 ^ 3i32\nresult\n",
            Value::Scalar(ScalarValue::I32(5)),
        ),
        (
            "let result = 1i32 << 3i32\nresult\n",
            Value::Scalar(ScalarValue::I32(8)),
        ),
        (
            "let result = 8i32 >> 2i32\nresult\n",
            Value::Scalar(ScalarValue::I32(2)),
        ),
    ];

    for (source, expected) in cases {
        assert_constant_folds_to(source, expected);
    }
}

#[test]
fn optimizer_preserves_scalar_string_concatenation() {
    for (source, scalar_index, expected) in [
        ("let result = \"value=\" + \"x\"\nresult\n", 1, "value=1"),
        ("let result = \"x\" + \" items\"\nresult\n", 0, "1 items"),
    ] {
        let mut program = compile(source, OptLevel::None).control;
        replace_nth_const(
            &mut program,
            scalar_index,
            ControlConst::Scalar(ScalarValue::I32(1)),
        );
        assert_eq!(
            run_control(program.clone(), OptLevel::None).expect("baseline execution"),
            Value::String(expected.into())
        );
        for opt in [OptLevel::Basic, OptLevel::Aggressive] {
            let mut optimized = program.clone();
            optimize_program(&mut optimized, opt);
            assert!(
                control_binary_count(&optimized) < control_binary_count(&program),
                "scalar string concatenation must fold at {opt:?}: {source:?}"
            );
            assert_eq!(
                run_control(program.clone(), opt).expect("optimized execution"),
                Value::String(expected.into())
            );
        }
    }
}

#[test]
fn optimizer_preserves_mismatched_scalar_comparison_errors() {
    // Construct the edge case in Control IR directly because source-level static
    // typing rejects mismatched scalar dtypes before optimization.
    for op in ["==", "!="] {
        let source = format!("let result = 1i32 {op} 1i32\nresult\n");
        let mut program = compile(&source, OptLevel::None).control;
        replace_nth_const(&mut program, 1, ControlConst::Scalar(ScalarValue::F32(1.0)));
        let baseline_error = run_control(program.clone(), OptLevel::None)
            .expect_err("mismatched scalar comparison must fail at runtime");
        assert!(
            baseline_error.contains("DType mismatch"),
            "unexpected baseline error: {baseline_error}"
        );
        let baseline_binaries = control_binary_count(&program);
        for opt in [OptLevel::Basic, OptLevel::Aggressive] {
            let mut optimized = program.clone();
            optimize_program(&mut optimized, opt);
            assert_eq!(
                control_binary_count(&optimized),
                baseline_binaries,
                "mismatched scalar comparison must remain unfolded at {opt:?}"
            );
            assert_eq!(
                run_control(program.clone(), opt)
                    .expect_err("optimized comparison must preserve the runtime error"),
                baseline_error
            );
        }
    }
}

#[test]
fn optimizer_folds_mixed_scalar_equality_like_runtime() {
    for (op, expected) in [("==", false), ("!=", true)] {
        let source = format!("let result = 1i32 {op} 1i32\nresult\n");
        let mut program = compile(&source, OptLevel::None).control;
        replace_nth_const(&mut program, 1, ControlConst::String("1".into()));
        assert_eq!(
            run_control(program.clone(), OptLevel::None).expect("baseline execution"),
            Value::Bool(expected)
        );
        for opt in [OptLevel::Basic, OptLevel::Aggressive] {
            let mut optimized = program.clone();
            optimize_program(&mut optimized, opt);
            assert!(
                control_binary_count(&optimized) < control_binary_count(&program),
                "mixed scalar equality must fold at {opt:?}"
            );
            assert_eq!(
                run_control(program.clone(), opt).expect("optimized execution"),
                Value::Bool(expected)
            );
        }
    }
}

#[test]
fn optimizer_preserves_mixed_scalar_operation_errors() {
    let mut program = compile("let result = 1i32 + 2i32\nresult\n", OptLevel::None).control;
    replace_nth_const(&mut program, 1, ControlConst::Int(2));
    let baseline_error = run_control(program.clone(), OptLevel::None)
        .expect_err("mixed scalar/int addition must fail at runtime");
    assert!(baseline_error.contains("DType mismatch"));
    let baseline_binaries = control_binary_count(&program);
    for opt in [OptLevel::Basic, OptLevel::Aggressive] {
        let mut optimized = program.clone();
        optimize_program(&mut optimized, opt);
        assert_eq!(control_binary_count(&optimized), baseline_binaries);
        assert_eq!(
            run_control(program.clone(), opt)
                .expect_err("optimized mixed operation must preserve the runtime error"),
            baseline_error
        );
    }
}

#[test]
fn optimizer_preserves_invalid_scalar_operation_errors() {
    for (source, expected_fragment) in [
        ("let result = 127i8 + 1i8\nresult\n", "integer overflow"),
        ("let result = 1i8 / 0i8\nresult\n", "division by zero"),
        ("let result = 1i8 % 0i8\nresult\n", "modulo by zero"),
        ("let result = 1.0f32 % 0.0f32\nresult\n", "modulo by zero"),
        (
            "let a: any = 1i8\nlet b: any = 1i16\na + b\n",
            "DType mismatch",
        ),
    ] {
        assert_constant_error_preserved(source, expected_fragment);
    }
}
