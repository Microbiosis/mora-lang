//! Contract tests for neutral MIR constant folding and runtime parity.

use std::sync::Arc;

use mora::common::builtins::BuiltinKind;
use mora::mir::control::{ControlInst, OptLevel};
use mora::pipeline::{compile_source, compile_source_with_diagnostics};
use mora::runtime::CoreRuntime;
use mora::runtime::value::Value;
use mora::runtime::value::bytes::Bytes;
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

fn binary_count(program: &mora::pipeline::CompiledProgram) -> usize {
    program
        .control
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.insts)
        .filter(|instruction| matches!(instruction, ControlInst::Binary(..)))
        .count()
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
