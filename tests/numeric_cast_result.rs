//! Contract tests for checked numeric `as`, explicit RNE conversion, and L3001.

use std::process::Command;
use std::sync::Arc;

use mora::common::diagnostic::Severity;
use mora::common::results::{CastConclusion, CastKind, MethodOwner, TraitDispatchSurface};
use mora::common::type_error::TypeError;
use mora::common::types::Type;
use mora::common::{CastPlan, DType, ScalarValue};
use mora::error::MoraError;
use mora::hir::{
    HirCallee, HirChildRef, HirExprKind, HirProgram, NodeIdGen, TypedHirProgram, parse_hir,
};
use mora::mir::control::lower::lower_typed;
use mora::mir::control::{OptLevel, verify_program};
use mora::runtime::value::Value;
use mora::runtime::vm::execute_program;
use mora::test_support::TempDir;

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
fn u64_constant_folding_preserves_full_payload() {
    for (source, expected) in [
        ("9223372036854775808.0", 9_223_372_036_854_775_808),
        ("18446744073709549568.0", 18_446_744_073_709_549_568),
    ] {
        let folded = run(&format!("let x = {source} as u64\nx\n"));
        assert_eq!(
            ok_payload(&folded),
            &Value::Scalar(ScalarValue::U64(expected))
        );

        let runtime = run(&format!("let x = {source}\nx as u64\n"));
        assert_eq!(
            ok_payload(&runtime),
            &Value::Scalar(ScalarValue::U64(expected))
        );
    }
    assert_eq!(
        binding_type("let x = 9223372036854775808.0 as u64\nx\n", "x").name(),
        "result<u64, CastError>"
    );
}

#[test]
fn user_defined_conversion_methods_keep_authoritative_dispatch() {
    let source = r#"
impl int {
  fn to(self, value: string) -> string {
    return "user:" + value
  }
  fn to_dtype(self, dtype: string) -> string {
    return "user_dtype:" + dtype
  }
}
let a = 7.to("i32")
let b = 7.to_dtype(dtype="f16")
[a, b]
"#;
    assert_eq!(
        run(source),
        Value::List(
            vec![
                Value::String("user:i32".to_string()),
                Value::String("user_dtype:f16".to_string()),
            ]
            .into()
        )
    );
}

#[test]
fn user_defined_conversion_named_arguments_are_validated() {
    assert!(elaborate("impl int {\n  fn to(self, value: string) -> string {\n    return value\n  }\n}\n7.to(bogus=\"i32\")\n").is_err());
    assert!(elaborate("impl int {\n  fn to(self, value: string) -> string {\n    return value\n  }\n}\n7.to(\"i32\", value=\"f16\")\n").is_err());
}

#[test]
fn scalar_trait_default_to_dtype_controls_type_and_runtime() {
    let source = r#"
trait Convert {
  fn to_dtype(self, dtype: string) -> string {
    return "default:" + dtype
  }
}
impl Convert for int {
}
let converted = 7.to_dtype("f16")
converted
"#;
    let program = typed(source);
    let call_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "to_dtype") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("scalar trait-default to_dtype call");
    let resolution = program
        .results()
        .method_resolution(call_id)
        .expect("trait-default method resolution");
    assert_eq!(resolution.owner, MethodOwner::Trait("Convert".to_string()));
    assert!(program.results().trait_resolution(call_id).is_some());
    assert!(program.results().cast_conclusion(call_id).is_none());
    assert_eq!(binding_type(source, "converted"), Type::String);
    assert_eq!(run(source), Value::String("default:f16".to_string()));
}

#[test]
fn scalar_trait_default_to_int_controls_type_and_runtime() {
    let source = r#"
trait Convert {
  fn to_int(self) -> string {
    return "default:int"
  }
}
impl Convert for int {
}
let converted = 7.to_int()
converted
"#;
    assert_eq!(binding_type(source, "converted"), Type::String);
    assert_eq!(run(source), Value::String("default:int".to_string()));
}

#[test]
fn builtin_scalar_conversion_named_arguments_are_validated() {
    for source in [
        "1.to_dtype(bogus=\"f16\")\n",
        "1.to_dtype(dtype=\"f16\")\n",
        "1.to_dtype(\"f16\", target=\"f32\")\n",
        "1.to_dtype(target=\"f16\", target=\"f32\")\n",
        "1.to(target=\"f16\", bogus=\"f32\")\n",
        "1.to_int(target=1)\n",
        "1.to_float(bogus=1)\n",
    ] {
        assert!(
            elaborate(source).is_err(),
            "invalid builtin scalar conversion arguments must fail statically: {source}"
        );
    }

    assert_eq!(
        run("let dtype = \"f16\"\n1.to_dtype(target=dtype)\n"),
        Value::Scalar(ScalarValue::F16(0x3c00))
    );
}

#[test]
fn spurious_cast_plan_on_scalar_trait_default_fails_closed() {
    let mut program = typed(
        "trait Convert {\n  fn to_dtype(self, dtype: string) -> f16 {\n    return 1.0f16\n  }\n}\nimpl Convert for int {\n}\n7.to_dtype(\"i32\")\n",
    );
    let call_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "to_dtype") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("scalar trait-default to_dtype call");
    let target = program
        .results()
        .expr_type(call_id)
        .cloned()
        .expect("trait-default result type");
    let target_dtype = target
        .as_dtype()
        .expect("numeric trait-default result dtype");
    mora::test_support::set_lowering_cast_conclusion(
        &mut program,
        call_id,
        CastConclusion {
            source: Type::Int,
            target,
            kind: CastKind::ToDType,
            plan: Some(CastPlan::ToDType {
                source: DType::I64,
                target: Some(target_dtype),
            }),
        },
    );
    let error = lower_typed(&program, program.results())
        .expect_err("scalar trait-default method must reject a numeric cast plan");
    assert_eq!(error.kind_name(), "other");
    assert!(error.message().contains("method resolution"), "{error}");
}

#[test]
fn builtin_scalar_conversions_remain_available_without_user_traits() {
    assert_eq!(
        binding_type("let x = 1.9\nlet y = x.to_int()\ny\n", "y"),
        Type::Int
    );
    assert_eq!(
        binding_type("let x = 1\nlet y = x.to_float()\ny\n", "y"),
        Type::Float
    );
    assert_eq!(run("1.9.to_int()\n"), Value::Int(1));
    assert_eq!(run("1.to_float()\n"), Value::Float(1.0));
    assert_eq!(
        run("1.to_dtype(\"f16\")\n"),
        Value::Scalar(ScalarValue::F16(0x3c00))
    );
    assert_eq!(
        run("1.to(target=\"f16\")\n"),
        Value::Scalar(ScalarValue::F16(0x3c00))
    );
}

#[test]
fn supertrait_dispatch_prefers_the_most_derived_default() {
    let source = r#"
trait Parent {
  fn to_int(self) -> string {
    return "parent"
  }
}
trait Child: Parent {
  fn to_int(self) -> int {
    return 42
  }
}
impl Child for int {
}
let converted = 7.to_int()
converted
"#;
    let program = typed(source);
    let call_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "to_int") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("supertrait default call");
    let resolution = program
        .results()
        .method_resolution(call_id)
        .expect("supertrait method resolution");
    assert_eq!(resolution.owner, MethodOwner::Trait("Child".to_string()));
    assert_eq!(
        program
            .results()
            .trait_resolution(call_id)
            .map(|r| r.trait_name.as_str()),
        Some("Child")
    );
    assert!(program.results().cast_conclusion(call_id).is_none());
    assert_eq!(binding_type(source, "converted"), Type::Int);
    assert_eq!(run(source), Value::Int(42));

    let explicit = r#"
trait Parent {
  fn to_int(self) -> string {
    return "parent"
  }
}
trait Child: Parent {
  fn to_int(self) -> int
}
impl Child for int {
  fn to_int(self) -> int {
    return 43
  }
}
let converted = 7.to_int()
converted
"#;
    assert_eq!(binding_type(explicit, "converted"), Type::Int);
    assert_eq!(run(explicit), Value::Int(43));
}

#[test]
fn dyn_child_dispatch_uses_static_child_contract() {
    let source = r#"
trait Parent {
  fn to_int(self) -> string {
    return "parent"
  }
}
trait Child: Parent {
  fn to_int(self) -> int {
    return 42
  }
}
impl Parent for int {
  fn to_int(self) -> string {
    return "explicit-parent"
  }
}
impl Child for int {
}
let child = 7 as dyn Child
let converted = child.to_int()
converted
"#;
    let program = typed(source);
    let call_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "to_int") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("dyn Child method call");
    let resolution = program
        .results()
        .method_resolution(call_id)
        .expect("dyn Child method resolution");
    assert_eq!(resolution.owner, MethodOwner::Trait("Child".to_string()));
    let trait_resolution = program
        .results()
        .trait_resolution(call_id)
        .expect("dyn Child trait resolution");
    assert_eq!(trait_resolution.trait_name, "Child");
    assert_eq!(
        trait_resolution.surface,
        TraitDispatchSurface::StaticTrait {
            contract_trait: "Child".to_string(),
        }
    );
    assert!(program.results().cast_conclusion(call_id).is_none());
    assert_eq!(program.results().expr_type(call_id), Some(&Type::Int));
    assert_eq!(binding_type(source, "converted"), Type::Int);
    assert_eq!(run(source), Value::Int(42));
}

#[test]
fn independent_trait_dispatch_is_an_explicit_ambiguity() {
    for source in [
        r#"
trait A {
  fn to_int(self) -> int {
    return 1
  }
}
trait B {
  fn to_int(self) -> string {
    return "b"
  }
}
impl A for int {
}
impl B for int {
}
7.to_int()
"#,
        r#"
trait A {
  fn to_int(self) -> int
}
trait B {
  fn to_int(self) -> string
}
impl A for int {
  fn to_int(self) -> int {
    return 1
  }
}
impl B for int {
  fn to_int(self) -> string {
    return "b"
  }
}
7.to_int()
"#,
    ] {
        let errors = elaborate(source).expect_err("independent trait methods must be ambiguous");
        let message = format!("{errors:?}");
        assert!(message.contains("ambiguous"), "{message}");
        assert!(message.contains('A'), "{message}");
        assert!(message.contains('B'), "{message}");
    }
}

#[test]
fn number_builtin_conversion_keywords_are_validated() {
    for source in [
        "fn f(x: number) {\n  return x.to_int(bogus=1)\n}\n",
        "fn f(x: number) {\n  return x.to_float(target=1)\n}\n",
        "fn f(x: number) {\n  return x.to_dtype(bogus=\"f16\")\n}\n",
        "fn f(x: number) {\n  return x.to_dtype(dtype=\"f16\")\n}\n",
        "fn f(x: number) {\n  return x.to_dtype(\"f16\", target=\"f32\")\n}\n",
        "fn f(x: number) {\n  return x.to_dtype(target=\"f16\", target=\"f32\")\n}\n",
        "fn f(x: number) {\n  return x.to_dtype()\n}\n",
        "fn f(x: number) {\n  return x.to_dtype(\"f16\", \"f32\")\n}\n",
        "fn f(x: number) {\n  return x.to_int(1)\n}\n",
        "fn f(x: number) {\n  return x.to_float(1)\n}\n",
    ] {
        assert!(
            elaborate(source).is_err(),
            "invalid number builtin arguments must fail statically: {source}"
        );
    }
}

#[test]
fn number_builtin_target_keyword_flattens_to_the_runtime_slot() {
    let source = r#"
fn convert(x: number) -> f16 {
  return x.to_dtype(target="f16")
}
let from_int = convert(1)
let from_float = convert(1.5)
[from_int, from_float]
"#;
    assert_eq!(
        run(source),
        Value::List(
            vec![
                Value::Scalar(ScalarValue::F16(0x3c00)),
                Value::Scalar(ScalarValue::F16(0x3e00)),
            ]
            .into()
        )
    );
    assert_eq!(
        run(
            "fn convert(x: number) {\n  let target = \"f16\"\n  return x.to(target=target)\n}\nconvert(1)\n"
        ),
        Value::Scalar(ScalarValue::F16(0x3c00))
    );
    assert_eq!(
        run(
            "fn convert(x: number) {\n  return x.to_dtype(target=\"f16\").to_int()\n}\nconvert(1)\n"
        ),
        Value::Int(1)
    );
}

#[test]
fn number_user_trait_dispatch_precedes_builtin_fallback() {
    let source = r#"
trait Convert {
  fn to_int(self) -> string {
    return "user"
  }
}
impl Convert for number {
}
fn convert(x: number) -> string {
  return x.to_int()
}
[convert(1), convert(1.5)]
"#;
    let program = typed(source);
    let call_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "to_int") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("number trait call");
    let resolution = program
        .results()
        .method_resolution(call_id)
        .expect("number trait method resolution");
    assert_eq!(resolution.owner, MethodOwner::Trait("Convert".to_string()));
    assert_eq!(
        program
            .results()
            .trait_resolution(call_id)
            .map(|r| r.trait_name.as_str()),
        Some("Convert")
    );
    assert!(program.results().cast_conclusion(call_id).is_none());
    assert_eq!(program.results().expr_type(call_id), Some(&Type::String));
    assert_eq!(
        run(source),
        Value::List(
            vec![
                Value::String("user".to_string()),
                Value::String("user".to_string()),
            ]
            .into()
        )
    );
}

#[test]
fn total_float_widening_preserves_runtime_non_finite_values() {
    let nan = run("let x = 0.0f16 / 0.0f16\nx as float\n");
    assert!(
        matches!(nan, Value::Float(value) if value.is_nan()),
        "{nan:?}"
    );
    let infinity = run("let x = 1.0f16 / 0.0f16\nx as float\n");
    assert_eq!(infinity, Value::Float(f64::INFINITY));
}

#[test]
fn total_float_widening_preserves_constant_non_finite_values() {
    let nan = run("let x = (0.0f16 / 0.0f16) as float\nx\n");
    assert!(
        matches!(nan, Value::Float(value) if value.is_nan()),
        "{nan:?}"
    );
    let infinity = run("let x = (1.0f16 / 0.0f16) as float\nx\n");
    assert_eq!(infinity, Value::Float(f64::INFINITY));
}

#[test]
fn rne_overflow_is_source_independent_at_float_boundaries() {
    #[derive(Clone, Copy)]
    enum Expected {
        Scalar(ScalarValue),
        Overflow,
    }

    for (dtype, integer, expected) in [
        ("fp8", "448", Expected::Scalar(ScalarValue::FP8E4M3(0x7e))),
        ("fp8", "449", Expected::Scalar(ScalarValue::FP8E4M3(0x7e))),
        ("fp8", "464", Expected::Scalar(ScalarValue::FP8E4M3(0x7e))),
        ("fp8", "465", Expected::Overflow),
        ("fp8", "479", Expected::Overflow),
        ("fp8", "480", Expected::Overflow),
        ("f16", "65504", Expected::Scalar(ScalarValue::F16(0x7bff))),
        ("f16", "65505", Expected::Scalar(ScalarValue::F16(0x7bff))),
        ("f16", "65519", Expected::Scalar(ScalarValue::F16(0x7bff))),
        ("f16", "65520", Expected::Overflow),
        (
            "fp8_e5m2",
            "57345",
            Expected::Scalar(ScalarValue::FP8E5M2(0x7b)),
        ),
        ("fp8_e5m2", "61440", Expected::Overflow),
    ] {
        for source in [integer.to_string(), format!("{integer}.0")] {
            let program = format!("let x = {source}\nx.to_dtype(\"{dtype}\")\n");
            match expected {
                Expected::Scalar(value) => {
                    assert_eq!(run(&program), Value::Scalar(value), "{program}")
                }
                Expected::Overflow => assert!(
                    run_error(&program).to_string().contains("Overflow"),
                    "{program}"
                ),
            }
        }
    }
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
        "let x = 480\nx.to_dtype(\"fp8\")\n",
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

    let parameter_lints = lints("fn f(x: float) {\n  return x.to_int()\n}\nf(1.9)\n");
    assert_eq!(parameter_lints.len(), 1);
    assert_eq!(parameter_lints[0].severity, Severity::Warning);
    assert_eq!(
        lints("fn f(x: int) {\n  return x.to_float()\n}\nf(1)\n").len(),
        1
    );
    assert!(lints("(1.9).to_int()\n").is_empty());
    assert!(lints("let x = 1.9\nx.to_int()\n").is_empty());
    assert!(lints("let x = 1\nx.to_float()\n").is_empty());
    assert!(
        typed("fn f(x: float) {\n  return x.to_int()\n}\nf(1.9)\n")
            .program()
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "L3001")
    );
}

#[test]
fn l3001_method_results_are_untrusted() {
    let method_lints = lints(
        "impl int {\n  fn next(self) -> int {\n    return self + 1\n  }\n}\n1.next().to_int()\n",
    );
    assert_eq!(method_lints.len(), 1, "{method_lints:?}");
}

#[test]
fn l3001_pattern_bindings_shadow_outer_trust() {
    let match_lints = lints(
        "let x = 1.9\nmatch (1, 2) {\n  (x, y) when x.to_int() > 0 -> x.to_int()\n  _ -> 0\n}\nx.to_int()\n",
    );
    assert_eq!(match_lints.len(), 2, "{match_lints:?}");

    let unpack_lints = lints(
        "let x = 1.9\nlet y = 2.9\nlet t = Tensor::ones([1], \"f32\")\nlet _ = unpack t as x: Tensor<D, [N], Dev> {\n  y.to_int()\n} else {\n  x.to_int()\n}\n",
    );
    assert!(unpack_lints.is_empty(), "{unpack_lints:?}");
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
fn spurious_cast_conclusion_on_user_method_fails_closed() {
    let mut program = typed(
        "impl int {\n  fn to(self, dtype: string) -> f16 {\n    return 1.0f16\n  }\n}\n7.to(\"i32\")\n",
    );
    let call_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "to") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("user-defined to method call");
    let target = program
        .results()
        .expr_type(call_id)
        .cloned()
        .expect("method result type");
    let target_dtype = target.as_dtype().expect("numeric method result dtype");
    mora::test_support::set_lowering_cast_conclusion(
        &mut program,
        call_id,
        CastConclusion {
            source: Type::Int,
            target,
            kind: CastKind::ToDType,
            plan: Some(CastPlan::ToDType {
                source: DType::I64,
                target: Some(target_dtype),
            }),
        },
    );
    let error = lower_typed(&program, program.results())
        .expect_err("user-defined method must not accept a numeric cast plan");
    assert_eq!(error.kind_name(), "other");
    assert!(error.message().contains("method resolution"), "{error}");

    let mut builtin = typed("let x = 1.9\nx.to_int()\n");
    let builtin_call = builtin
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "to_int") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("builtin to_int call");
    assert!(
        builtin
            .results()
            .method_resolution(builtin_call)
            .is_some_and(|resolution| resolution.has_builtin_signature)
    );
    mora::test_support::clear_lowering_method_builtin_signature(&mut builtin, builtin_call);
    let error = lower_typed(&builtin, builtin.results())
        .expect_err("missing builtin signature evidence must fail closed");
    assert_eq!(error.kind_name(), "other");
    assert!(error.message().contains("method_resolutions"), "{error}");
}

#[test]
fn spurious_cast_conclusion_on_non_cast_expression_fails_closed() {
    let mut program = typed("fn identity(x: float) -> float {\n  return x\n}\nidentity(1.9)\n");
    let call_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(&expr.kind, HirExprKind::Call { callee: HirCallee::Name(name), .. } if name == "identity") =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("ordinary function call");
    mora::test_support::set_lowering_cast_conclusion(
        &mut program,
        call_id,
        CastConclusion {
            source: Type::Float,
            target: Type::Float,
            kind: CastKind::ToFloat,
            plan: Some(CastPlan::ToFloat { source: DType::F64 }),
        },
    );
    let error = lower_typed(&program, program.results())
        .expect_err("ordinary function call must not accept a cast conclusion");
    assert_eq!(error.kind_name(), "other");
    assert!(error.message().contains("cast_conclusions"), "{error}");

    let mut program = typed("1.9\n");
    let literal_id = program
        .program()
        .walk()
        .find_map(|node| match node {
            HirChildRef::Expr(expr)
                if matches!(
                    expr.kind,
                    HirExprKind::Literal(mora::common::Literal::Float(_, _))
                ) =>
            {
                Some(expr.id())
            }
            _ => None,
        })
        .expect("float literal");
    mora::test_support::set_lowering_cast_conclusion(
        &mut program,
        literal_id,
        CastConclusion {
            source: Type::Float,
            target: Type::Float,
            kind: CastKind::ToFloat,
            plan: Some(CastPlan::ToFloat { source: DType::F64 }),
        },
    );
    let error = lower_typed(&program, program.results())
        .expect_err("non-cast literal must not accept a cast conclusion");
    assert_eq!(error.kind_name(), "other");
    assert!(error.message().contains("cast_conclusions"), "{error}");
}

#[test]
fn vm_aot_and_optimizer_preserve_cast_parity() {
    // Native JIT compiles tensor DAG kernels only; scalar casts execute in the
    // ControlProgram VM. Optimizer levels and MORABC02 AOT are therefore the
    // independent scalar parity tiers, with the JIT switch confirming no hidden tier.
    let source = r#"
let a = 1.9
let b = 0.0 - 1.9
let c = 1e19
let d = 9007199254740993
let out = str(a as int) + "|" + str(b as int) + "|" + str(c as int) + "|" + str(d as float) + "|" + str(9223372036854775808.0 as u64) + "|" + str((0.0f16 / 0.0f16) as float)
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
    assert!(
        outputs[0].contains("result::Ok(9223372036854775808)"),
        "{}",
        outputs[0]
    );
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

#[test]
fn cli_check_emits_non_blocking_l3001_warning_and_exits_zero() {
    let directory = TempDir::new("r2_4_cli_l3001");
    let source_path = directory.path().join("warn.mora");
    std::fs::write(
        &source_path,
        "fn convert(x: float) -> int {\n  return x.to_int()\n}\nconvert(1.9)\n",
    )
    .expect("write L3001 fixture");

    let check = Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg("--check")
        .arg(&source_path)
        .output()
        .expect("run mora --check");
    let stdout = String::from_utf8_lossy(&check.stdout);
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(
        check.status.success(),
        "L3001 must not block compilation\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("warning[L3001]"),
        "mora --check must emit L3001 warning on stderr\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("No type errors found."),
        "mora --check must still report success on stdout\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}
