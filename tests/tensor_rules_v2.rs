//! R4-1 contracts for tensor rule ownership, static metadata, and lowering evidence.

use std::path::Path;

use mora::common::results::TensorLoweringOperation;
use mora::common::types::{DeviceType, DimExpr, ShapeType, Type};
use mora::common::{BinaryOp, DType, Device};
use mora::hir::{HirProgram, HirStmtKind, NodeIdGen, NodeIdRef, TypedHirProgram, parse_hir};
use mora::mir::control::lower::lower_typed;
use mora::mir::control::verify_program;
use mora::typeck::core::{CoreCheckOutput, check_program};
use mora::typeck::elaborate::elaborate as elaborate_program;

fn parse(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids)
        .unwrap_or_else(|errors| panic!("failed to parse {source:?}: {errors:?}"))
}

fn infer(source: &str) -> (HirProgram, CoreCheckOutput) {
    let program = parse(source);
    let output = check_program(&program);
    (program, output)
}

fn elaborate(source: &str) -> TypedHirProgram {
    elaborate_program(parse(source), None).expect("tensor fixture must elaborate")
}

fn messages(errors: &[mora::common::type_error::TypeError]) -> Vec<String> {
    errors.iter().map(|error| error.message.clone()).collect()
}

fn binding_type(program: &HirProgram, output: &CoreCheckOutput, name: &str) -> Option<Type> {
    program.stmts.iter().find_map(|stmt| match &stmt.kind {
        HirStmtKind::Let { name: binding, .. } if binding == name => {
            output.results.binding(stmt.id()).cloned()
        }
        _ => None,
    })
}

fn let_value_node(program: &HirProgram, name: &str) -> NodeIdRef {
    program
        .stmts
        .iter()
        .find_map(|stmt| match &stmt.kind {
            HirStmtKind::Let {
                mutable: false,
                name: binding,
                value: Some(value),
                ..
            } if binding == name => Some(value.id()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing let binding {name}"))
}

fn tensor(dtype: DType, dims: &[usize], device: Device) -> Type {
    Type::Tensor {
        dtype: Box::new(Type::from_dtype(dtype)),
        shape: ShapeType::Ranked(
            dims.iter()
                .map(|dim| DimExpr::Known(*dim))
                .collect::<Vec<_>>(),
        ),
        device: DeviceType::Concrete(device),
    }
}

fn assert_internal_conclusion_error(
    error: &mora::pipeline::LoweringError,
    table: &str,
    node: NodeIdRef,
) {
    assert!(
        matches!(error, mora::pipeline::LoweringError::Other(_)),
        "{error:?}"
    );
    let message = error.message();
    assert!(message.contains("internal error"), "{message}");
    assert!(message.contains(table), "{message}");
    assert!(
        message.contains(&format!("node #{}", node.get())),
        "{message}"
    );
}

#[test]
fn tensor_rule_owner_is_the_only_public_domain_entrypoint() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let owner = std::fs::read_to_string(root.join("src/typeck/rules/tensor.rs"))
        .expect("dedicated tensor rule owner must exist");
    assert!(owner.contains("crate::typeck::tensor_rules"), "{owner}");
    let rules_mod = std::fs::read_to_string(root.join("src/typeck/rules/mod.rs"))
        .expect("domain rule module manifest must exist");
    assert!(rules_mod.contains("pub mod tensor;"), "{rules_mod}");
    let typeck_mod = std::fs::read_to_string(root.join("src/typeck/mod.rs"))
        .expect("typeck module manifest must exist");
    assert!(
        !typeck_mod.contains("pub mod tensor_rules;"),
        "{typeck_mod}"
    );
}

#[test]
fn tensor_rules_reject_non_positive_static_dimensions() {
    for source in [
        "Tensor::zeros([0], \"f32\")\n",
        "Tensor::zeros([-1], \"f32\")\n",
        "let x = Tensor::ones([2, 3], \"f32\")\nx.reshape([0, 6])\n",
    ] {
        let (_, output) = infer(source);
        assert!(
            messages(&output.errors)
                .iter()
                .any(|message| message.contains("positive tensor dimension")),
            "expected positive-dimension diagnostic for {source:?}: {:?}",
            output.errors
        );
    }
}

#[test]
fn tensor_rules_reject_cross_device_arithmetic_and_matmul() {
    for source in [
        "let a = Tensor::ones([2, 2], \"f32\", \"cpu\")\n\
         let b = Tensor::ones([2, 2], \"f32\", \"cuda:0\")\n\
         a + b\n",
        "let a = Tensor::ones([2, 3], \"f32\", \"cpu\")\n\
         let b = Tensor::ones([3, 2], \"f32\", \"metal:0\")\n\
         a @ b\n",
    ] {
        let (_, output) = infer(source);
        assert!(
            messages(&output.errors)
                .iter()
                .any(|message| message.contains("same device")),
            "expected same-device diagnostic for {source:?}: {:?}",
            output.errors
        );
    }
}

#[test]
fn tensor_matmul_infers_static_shape_dtype_device_and_plan() {
    let source = "let a = Tensor::ones([2, 3], \"f32\", \"cpu\")\n\
                  let b = Tensor::ones([3, 4], \"f32\", \"cpu\")\n\
                  let c = a @ b\n";
    let (program, output) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        binding_type(&program, &output, "c"),
        Some(tensor(DType::F32, &[2, 4], Device::Cpu))
    );

    let typed = elaborate(source);
    let node = let_value_node(typed.program(), "c");
    let witness = typed
        .results()
        .tensor_witness(node)
        .expect("matmul witness");
    let plan = typed
        .results()
        .tensor_lowering_plan(node)
        .expect("matmul lowering plan");
    assert_eq!(plan.result, *witness);
    assert_eq!(
        plan.operation,
        TensorLoweringOperation::Binary {
            op: BinaryOp::MatMul
        }
    );
}

#[test]
fn tensor_method_dispatch_is_dtype_and_device_sensitive() {
    let source = "let x = Tensor::ones([2, 3], \"f32\", \"cpu\")\n\
                  let y = x.to_dtype(\"bf16\").to_device(\"cuda:0\")\n\
                  let z = y.softmax()\n";
    let (program, output) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        binding_type(&program, &output, "y"),
        Some(tensor(DType::BF16, &[2, 3], Device::Cuda(0)))
    );
    assert_eq!(
        binding_type(&program, &output, "z"),
        Some(tensor(DType::BF16, &[2, 3], Device::Cuda(0)))
    );
    let y = let_value_node(&program, "y");
    let z = let_value_node(&program, "z");
    assert_eq!(
        output
            .results
            .method_resolution(y)
            .map(|r| output.results.resolve_symbol(r.method)),
        Some("to_device")
    );
    assert_eq!(
        output
            .results
            .method_resolution(z)
            .map(|r| output.results.resolve_symbol(r.method)),
        Some("softmax")
    );

    let (_, bad) = infer("let x = Tensor::ones([2, 3], \"i32\", \"cpu\")\nx.softmax()\n");
    assert!(
        messages(&bad.errors)
            .iter()
            .any(|message| message.contains("floating-point tensor DType")),
        "{:?}",
        bad.errors
    );
}

#[test]
fn tensor_witness_and_lowering_plan_are_produced_and_consumed() {
    let typed = elaborate("let x = Tensor::zeros([2], \"f32\", \"cpu\")\nx\n");
    let node = let_value_node(typed.program(), "x");
    let witness = typed
        .results()
        .tensor_witness(node)
        .expect("tensor witness");
    let plan = typed
        .results()
        .tensor_lowering_plan(node)
        .expect("tensor lowering plan");
    assert_eq!(plan.result, *witness);
    assert_eq!(plan.operation, TensorLoweringOperation::Value);

    let control = lower_typed(&typed, typed.results()).expect("witness-backed tensor must lower");
    verify_program(&control).expect("witness-backed tensor program must verify");
}

#[test]
fn missing_tensor_witness_fails_closed_in_lowering() {
    let mut typed = elaborate("let x = Tensor::zeros([2], \"f32\", \"cpu\")\nx\n");
    let node = let_value_node(typed.program(), "x");
    mora::test_support::clear_lowering_conclusion(&mut typed, "tensor_witnesses");
    let error = lower_typed(&typed, typed.results()).expect_err("missing witness must fail");
    assert_internal_conclusion_error(&error, "tensor_witnesses", node);
}

#[test]
fn missing_tensor_lowering_plan_fails_closed_in_lowering() {
    let mut typed = elaborate("let x = Tensor::zeros([2], \"f32\", \"cpu\")\nx\n");
    let node = let_value_node(typed.program(), "x");
    mora::test_support::clear_lowering_conclusion(&mut typed, "tensor_lowering_plans");
    let error = lower_typed(&typed, typed.results()).expect_err("missing plan must fail");
    assert_internal_conclusion_error(&error, "tensor_lowering_plans", node);
}

#[test]
fn tampered_tensor_witness_fails_closed_in_lowering() {
    let mut typed = elaborate("let x = Tensor::zeros([2], \"f32\", \"cpu\")\nx\n");
    let node = let_value_node(typed.program(), "x");
    let witness = *typed
        .results()
        .tensor_witness(node)
        .expect("tensor witness");
    let dtype = typed.results().resolve_type(witness.dtype).clone();
    let shape = typed.results().resolve_shape(witness.shape).clone();
    mora::test_support::set_lowering_tensor_witness(
        &mut typed,
        node,
        dtype,
        shape,
        DeviceType::Concrete(Device::Cuda(0)),
    );
    let error = lower_typed(&typed, typed.results()).expect_err("tampered witness must fail");
    assert_internal_conclusion_error(&error, "tensor_witnesses", node);
}

#[test]
fn tampered_tensor_lowering_plan_fails_closed_in_lowering() {
    let mut typed = elaborate("let x = Tensor::zeros([2], \"f32\", \"cpu\")\nx\n");
    let node = let_value_node(typed.program(), "x");
    let plan = typed
        .results()
        .tensor_lowering_plan(node)
        .expect("tensor lowering plan")
        .clone();
    mora::test_support::set_lowering_tensor_plan(
        &mut typed,
        node,
        TensorLoweringOperation::Binary { op: BinaryOp::Add },
        plan.result,
        None,
    );
    let error = lower_typed(&typed, typed.results()).expect_err("tampered plan must fail");
    assert_internal_conclusion_error(&error, "tensor_lowering_plans", node);

    let mut binary = elaborate(
        "let a = Tensor::ones([2, 3], \"f32\", \"cpu\")\n\
         let b = Tensor::ones([3, 4], \"f32\", \"cpu\")\n\
         let c = a @ b\nc\n",
    );
    let binary_node = let_value_node(binary.program(), "c");
    let binary_plan = binary
        .results()
        .tensor_lowering_plan(binary_node)
        .expect("binary tensor lowering plan")
        .clone();
    mora::test_support::set_lowering_tensor_plan(
        &mut binary,
        binary_node,
        binary_plan.operation,
        binary_plan.result,
        Some((Type::Int, Type::Int)),
    );
    let error = lower_typed(&binary, binary.results())
        .expect_err("tampered operand evidence must fail closed");
    assert_internal_conclusion_error(&error, "tensor_lowering_plans", binary_node);
}
