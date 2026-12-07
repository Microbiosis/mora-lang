//! Contract tests for checked numeric `as`, explicit RNE conversion, and L3001.

use std::process::Command;
use std::sync::Arc;

use mora::common::diagnostic::Severity;
use mora::common::types::Type;
use mora::common::{CastPlan, ScalarValue};
use mora::error::MoraError;
use mora::hir::{HirChildRef, HirProgram, NodeIdGen, TypedHirProgram, parse_hir};
use mora::mir::control::{OptLevel, lower_typed, verify_program};
use mora::runtime::vm::execute_program;
use mora::test_support::TempDir;
use mora::typeck::TypeError;
use mora::value::Value;

fn parse(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("parse failed: {errors:?}"))
}

fn elaborate(source: &str) -> Result<TypedHirProgram, Vec<TypeError>> {
    mora::typeck::elaborate::elaborate(parse(source), None)
}

fn typed(source: &str) -> TypedHirProgram {
    elaborate(source).unwrap_or_else(|errors| panic!("typecheck failed: {errors:?}"))
}

fn binding_type(source: &str, name: &str) -> Type {
    mora::test_support::pipeline::binding_types(source)
        .unwrap_or_else(|error| panic!("binding type inference failed: {error}"))
        .into_iter()
        .find(|(candidate, _)| candidate == name)
        .unwrap_or_else(|| panic!("missing binding {name}"))
        .1
}

fn run(source: &str) -> Value {
    let compiled = mora::pipeline::compile_source(source, None, OptLevel::Basic)
        .unwrap_or_else(|error| panic!("compile failed: {error}\n{source}"));
    let mut runtime = mora::test_support::pipeline::runtime();
    execute_program(Arc::new(compiled.control), &mut runtime)
        .unwrap_or_else(|error| panic!("runtime failed: {error}\n{source}"))
        .0
}

fn run_error(source: &str) -> MoraError {
    let compiled = mora::pipeline::compile_source(source, None, OptLevel::Basic)
        .unwrap_or_else(|error| panic!("compile failed: {error}\n{source}"));
    let mut runtime = mora::test_support::pipeline::runtime();
    execute_program(Arc::new(compiled.control), &mut runtime)
        .expect_err("source must produce a runtime MoraError")
}

fn ok_payload(value: &Value) -> &Value {
    let Value::EnumVariant {
        enum_name,
        variant,
        payload,
        ..
    } = value
    else {
        panic!("expected result::Ok, got {value:?}");
    };
    assert_eq!(enum_name, "result");
    assert_eq!(variant, "Ok");
    payload.first().expect("Ok payload")
}

fn assert_cast_error(value: &Value, expected: &str) {
    let Value::EnumVariant {
        enum_name,
        variant,
        payload,
        ..
    } = value
    else {
        panic!("expected result::Err(CastError), got {value:?}");
    };
    assert_eq!(enum_name, "result");
    assert_eq!(variant, "Err");
    let error = payload.first().expect("Err payload");
    let Value::EnumVariant {
        enum_name,
        variant,
        payload,
        ..
    } = error
    else {
        panic!("expected CastError payload, got {error:?}");
    };
    assert_eq!(enum_name, "CastError");
    assert_eq!(variant, expected);
    assert!(payload.is_empty(), "CastError variants are payload-free");
}

fn lints(source: &str) -> Vec<mora::common::diagnostic::Diagnostic> {
    let hir = parse(source);
    let (_, errors, diagnostics) = mora::typeck::elaborate::analyze_for_lsp(&hir, None);
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.code == "L3001")
        .collect()
}

#[test]
fn checked_cast_has_result_type_and_constants_fail_statically() {
    assert!(elaborate("let x = 1e19 as int\nx\n").is_err());
    assert!(elaborate("let x = 9007199254740993 as float\nx\n").is_err());
    assert!(elaborate("let x = 4294967296 as u32\nx\n").is_err());
    assert!(elaborate("let x = 0.0 / 0.0 as int\nx\n").is_err());
    assert_eq!(
        binding_type("let x = 1.9 as int\nx\n", "x").name(),
        "result<int, CastError>"
    );
}

#[test]
fn scalar_matrix_distinguishes_total_and_checked_conversions() {
    assert_eq!(binding_type("let x = 1 as int\nx\n", "x"), Type::Int);
    assert_eq!(binding_type("let x = 1u8 as int\nx\n", "x"), Type::Int);
    assert_eq!(binding_type("let x = 1i32 as float\nx\n", "x"), Type::Float);
    assert_eq!(binding_type("let x = 1f16 as float\nx\n", "x"), Type::Float);
    assert_eq!(
        binding_type("let x = 1 as i32\nx\n", "x").name(),
        "result<i32, CastError>"
    );
    assert_eq!(
        binding_type("let x = 1u64 as int\nx\n", "x").name(),
        "result<int, CastError>"
    );
    assert_eq!(
        binding_type("let x = 1 as float\nx\n", "x").name(),
        "result<float, CastError>"
    );
    assert_eq!(
        binding_type("let x = 1.0f32 as f16\nx\n", "x").name(),
        "result<f16, CastError>"
    );
}

#[test]
fn float_to_int_truncates_and_reports_all_cast_errors() {
    assert_eq!(ok_payload(&run("let x = 1.9\nx as int\n")), &Value::Int(1));
    assert_eq!(
        ok_payload(&run("let x = 0.0 - 1.9\nx as int\n")),
        &Value::Int(-1)
    );
    assert_cast_error(&run("let x = 1e19\nx as int\n"), "Overflow");
    assert_cast_error(&run("let x = 0.0 / 0.0\nx as int\n"), "NonFinite");
    assert_cast_error(&run("let x = 1.0 / 0.0\nx as int\n"), "NonFinite");
    assert_cast_error(&run("let x = 128\nx as i8\n"), "Overflow");
    assert_cast_error(&run("let x = 0i - 1i\nx as u32\n"), "Overflow");
    assert_cast_error(
        &run("let x = 9007199254740993\nx as float\n"),
        "NotRepresentable",
    );
    assert_cast_error(&run("let x = 1.1\nx as f16\n"), "NotRepresentable");
}

#[test]
fn constant_folding_to_ok_preserves_result_type() {
    let typed = typed("let x = 1.9 as int\nx\n");
    let cast_id = typed
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr) if typed.results().cast_conclusion(expr.id()).is_some() => {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("numeric cast node");
    assert_eq!(
        typed
            .results()
            .expr_type(cast_id)
            .map(Type::name)
            .as_deref(),
        Some("result<int, CastError>")
    );
    let control = lower_typed(&typed, typed.results()).expect("folded cast must lower");
    verify_program(&control).expect("folded cast ControlProgram must verify");
    let mut runtime = mora::test_support::pipeline::runtime();
    let value = execute_program(Arc::new(control), &mut runtime)
        .expect("folded cast must run")
        .0;
    assert_eq!(ok_payload(&value), &Value::Int(1));
}

#[test]
fn to_dtype_and_to_use_round_to_nearest_even() {
    assert_eq!(
        run("let x = 1.00048828125\nx.to_dtype(\"f16\")\n"),
        Value::Scalar(ScalarValue::F16(0x3c00))
    );
    assert_eq!(
        run("let x = 1.00146484375\nx.to(\"f16\")\n"),
        Value::Scalar(ScalarValue::F16(0x3c02))
    );
    assert_eq!(
        run("let x = 1.5\nx.to_dtype(\"i32\")\n"),
        Value::Scalar(ScalarValue::I32(2))
    );
    assert_eq!(
        run("let x = 2.5\nx.to(\"i32\")\n"),
        Value::Scalar(ScalarValue::I32(2))
    );
    assert_eq!(
        run("let x = 0.0 - 1.5\nx.to_dtype(\"i32\")\n"),
        Value::Scalar(ScalarValue::I32(-2))
    );
    assert_eq!(
        binding_type("let x = 2.5\nlet y = x.to_dtype(\"i32\")\ny\n", "y"),
        Type::Scalar(mora::common::DType::I32)
    );
    assert_eq!(
        run("let x = 16777217\nx.to_dtype(\"f32\")\n"),
        Value::Scalar(ScalarValue::F32(16_777_216.0))
    );
    assert_eq!(
        run("let x = 16777219\nx.to_dtype(\"f32\")\n"),
        Value::Scalar(ScalarValue::F32(16_777_220.0))
    );

    for source in [
        "let x = 449\nx.to_dtype(\"fp8\")\n",
        "let x = 1e19\nx.to_dtype(\"f16\")\n",
        "let x = 0.0 / 0.0\nx.to(\"f16\")\n",
        "let x = 1.0 / 0.0\nx.to_dtype(\"f16\")\n",
    ] {
        let error = run_error(source);
        assert!(error.to_string().contains("to_dtype"), "{error}");
    }
}

#[test]
fn to_int_and_to_float_keep_pure_types_runtime_errors_and_l3001() {
    assert_eq!(
        binding_type("let x = 1.9\nlet y = x.to_int()\ny\n", "y"),
        Type::Int
    );
    assert_eq!(
        binding_type("let x = 1\nlet y = x.to_float()\ny\n", "y"),
        Type::Float
    );
    assert_eq!(run("let x = 1.9\nx.to_int()\n"), Value::Int(1));
    assert_eq!(run("let x = 1\nx.to_float()\n"), Value::Float(1.0));
    assert!(
        run_error("let x = 1e19\nx.to_int()\n")
            .to_string()
            .contains("to_int")
    );
    assert!(
        run_error("let x = 0.0 / 0.0\nx.to_int()\n")
            .to_string()
            .contains("to_int")
    );
    assert!(
        run_error("let x = 1.0 / 0.0\nx.to_int()\n")
            .to_string()
            .contains("to_int")
    );
    assert!(
        run_error("let x = 9007199254740993\nx.to_float()\n")
            .to_string()
            .contains("to_float")
    );
    assert!(
        run_error("let x = 0.0 / 0.0\nx.to_float()\n")
            .to_string()
            .contains("to_float")
    );

    let parameter_lints = lints("task f(x: float)\n  return x.to_int()\nend\nf(1.9)\n");
    assert_eq!(parameter_lints.len(), 1);
    assert_eq!(parameter_lints[0].severity, Severity::Warning);
    assert_eq!(
        lints("task f(x: int)\n  return x.to_float()\nend\nf(1)\n").len(),
        1
    );
    assert!(lints("(1.9).to_int()\n").is_empty());
    assert!(lints("let x = 1.9\nx.to_int()\n").is_empty());
    assert!(lints("let x = 1\nx.to_float()\n").is_empty());
    assert!(
        typed("task f(x: float)\n  return x.to_int()\nend\nf(1.9)\n")
            .program()
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "L3001")
    );
}

#[test]
fn missing_cast_conclusion_fails_closed_in_lowering() {
    let mut program = typed("let x = 1.9\nx as int\n");
    mora::test_support::clear_lowering_conclusion(&mut program, "cast_conclusions");
    let error = lower_typed(&program, program.results())
        .expect_err("missing cast conclusion must fail closed");
    assert_eq!(error.kind_name(), "other");
    assert!(error.message().contains("cast_conclusions"), "{error}");

    let mut program = typed("let x = 1.9\nx as int\n");
    mora::test_support::clear_lowering_cast_plans(&mut program);
    let error =
        lower_typed(&program, program.results()).expect_err("missing CastPlan must fail closed");
    assert!(error.message().contains("CastPlan"), "{error}");

    let mut program = typed("let x = 1.9\nx as int\n");
    let cast = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr) if program.results().cast_conclusion(expr.id()).is_some() => {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("numeric cast node");
    mora::test_support::set_lowering_cast_plan(
        &mut program,
        cast,
        CastPlan::As {
            source: mora::common::DType::F64,
            target: mora::common::DType::F32,
            checked: true,
        },
    );
    let error = lower_typed(&program, program.results())
        .expect_err("inconsistent CastPlan must fail closed");
    assert!(error.message().contains("CastPlan"), "{error}");

    let mut program = typed("let x = 1.9\nx.to_int()\n");
    mora::test_support::clear_lowering_cast_plans(&mut program);
    let error = lower_typed(&program, program.results())
        .expect_err("builtin numeric method without a CastPlan must fail closed");
    assert!(error.message().contains("CastPlan"), "{error}");
}

#[test]
fn vm_aot_and_optimizer_preserve_cast_parity() {
    let source = r#"
let a = 1.9
let b = 0.0 - 1.9
let c = 1e19
let d = 9007199254740993
let out = [a as int, b as int, c as int, d as float]
out
"#;
    let mut outputs = Vec::new();
    for level in [OptLevel::None, OptLevel::Basic, OptLevel::Aggressive] {
        let compiled =
            mora::pipeline::compile_source(source, None, level).expect("compile cast parity");
        verify_program(&compiled.control).expect("verify cast parity");
        let mut runtime = mora::test_support::pipeline::runtime();
        let value = execute_program(Arc::new(compiled.control), &mut runtime)
            .expect("run cast parity")
            .0;
        outputs.push(format!("{value}"));
    }
    assert!(
        outputs.windows(2).all(|pair| pair[0] == pair[1]),
        "{outputs:?}"
    );
    assert!(outputs[0].contains("result::Ok(1)"), "{}", outputs[0]);
    assert!(outputs[0].contains("result::Ok(-1)"), "{}", outputs[0]);
    assert!(outputs[0].contains("CastError::Overflow"), "{}", outputs[0]);
    assert!(
        outputs[0].contains("CastError::NotRepresentable"),
        "{}",
        outputs[0]
    );

    let directory = TempDir::new("r2_4_numeric_cast_aot");
    let source_path = directory.path().join("cast.mora");
    let bytecode_path = directory.path().join("cast.morac");
    std::fs::write(&source_path, format!("{source}\nprint(out)\n")).expect("write cast source");
    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["build", "--bytecode"])
        .arg(&source_path)
        .arg("-o")
        .arg(&bytecode_path)
        .output()
        .expect("build cast bytecode");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let mut cli_outputs = Vec::new();
    for disable_jit in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mora"));
        command.arg(&bytecode_path);
        if disable_jit {
            command.env("MORA_DISABLE_NATIVE_JIT", "1");
        }
        let output = command.output().expect("run cast bytecode");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        cli_outputs.push(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"));
    }
    assert_eq!(cli_outputs[0], cli_outputs[1]);
    assert!(
        cli_outputs[0].contains("result::Ok(1)"),
        "{}",
        cli_outputs[0]
    );
    assert!(
        cli_outputs[0].contains("CastError::Overflow"),
        "{}",
        cli_outputs[0]
    );
}
