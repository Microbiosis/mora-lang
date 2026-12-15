//! Contracts for the positive tensor-dimension domain.

use mora::common::types::Type;
use mora::hir::NodeIdGen;
use mora::test_support::pipeline::type_errors;
use mora::typeck::rules::tensor::{
    CallArg, StaticValue, tensor_assoc_type, tensor_assoc_violation,
};

fn messages(errors: &[mora::common::type_error::TypeError]) -> Vec<String> {
    errors.iter().map(|error| error.message.clone()).collect()
}

fn assert_dimension_error(source: &str) {
    let errors = type_errors(source).expect("source must parse and lower");
    assert!(
        messages(&errors)
            .iter()
            .any(|message| { message.contains("dimension") && message.contains(">= 1") }),
        "known non-positive dimensions must be rejected statically: {source}: {errors:?}"
    );
}

#[test]
fn negative_and_zero_constructor_dimensions_are_static_errors() {
    for source in [
        "let t = Tensor::zeros([-1])\n",
        "let t = Tensor::ones([0])\n",
        "let t = Tensor::full([0], 1.0)\n",
        "let t = Tensor::from_bytes(b\"\", [0], \"u8\")\n",
        "let t = Tensor::eye(0)\n",
        "let t = Tensor::arange(0)\n",
        "let t = Tensor::from_list([[]])\n",
        "let t = Tensor::zeros([1 - 1])\n",
    ] {
        assert_dimension_error(source);
    }
}

#[test]
fn positive_constructor_dimensions_remain_accepted() {
    for source in [
        "let t = Tensor::zeros([1])\n",
        "let t = Tensor::ones([2, 3])\n",
        "let t = Tensor::full([4], 1.0)\n",
        "let t = Tensor::from_bytes(b\"abcd\", [4], \"u8\")\n",
        "let t = Tensor::eye(2)\n",
        "let t = Tensor::arange(5)\n",
        "let t = Tensor::from_list([[1, 2], [3, 4]])\n",
    ] {
        let errors = type_errors(source).expect("source must parse and lower");
        assert!(
            errors.is_empty(),
            "positive dimensions must pass: {source}: {errors:?}"
        );
    }
}

#[test]
fn zero_dimension_annotations_are_static_errors() {
    assert_dimension_error("let t: tensor<f32, [0]> = Tensor::ones([1], \"f32\")\n");
    let positive = type_errors("let t: tensor<f32, [2, 3]> = Tensor::ones([2, 3], \"f32\")\n")
        .expect("source must parse and lower");
    assert!(
        positive.is_empty(),
        "positive annotation must pass: {positive:?}"
    );
}

#[test]
fn negative_dimension_annotations_fail_at_hir_boundary() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir("let t: tensor<f32, [-3]> = Tensor::ones([1])\n", &mut ids)
        .expect("HIR lowering must preserve structured type diagnostics");
    assert!(
        program.diagnostics().iter().any(|diagnostic| {
            diagnostic.code == "E2001" && diagnostic.message.contains("tensor dimension")
        }),
        "negative annotated dimensions need a dimension-specific HIR diagnostic: {:?}",
        program.diagnostics()
    );
}

#[test]
fn reshape_rejects_non_positive_target_dimensions() {
    for source in [
        "let t = Tensor::ones([2]).reshape([0])\n",
        "let t = Tensor::ones([2]).reshape([-1])\n",
        "let t = Tensor::ones([2]).reshape(2, 0)\n",
    ] {
        assert_dimension_error(source);
    }
}

#[test]
fn dynamic_dimensions_are_not_rejected_statically() {
    let errors = type_errors("let n = 2\nlet t = Tensor::zeros([n])\n")
        .expect("source must parse and lower");
    assert!(
        errors.is_empty(),
        "runtime dimensions must remain dynamic: {errors:?}"
    );
}

#[test]
fn constant_dimension_expressions_are_evaluated_across_boundaries() {
    for source in [
        "let t = Tensor::zeros([1 - 2])\n",
        "let t = Tensor::ones([2 * 0])\n",
        "let t = Tensor::full([4 / 2 - 2], 1.0)\n",
        "let t = Tensor::from_bytes(b\"\", [1 - 2], \"u8\")\n",
        "let t = Tensor::eye(1 - 2)\n",
        "let t = Tensor::arange(1 - 2)\n",
        "let t: tensor<f32, [1 - 2]> = Tensor::ones([1])\n",
        "let t = Tensor::ones([2]).reshape([1 - 2])\n",
        "let t = Tensor::ones([2]).reshape(1 - 2)\n",
    ] {
        assert_dimension_error(source);
    }
}

#[test]
fn float_dimensions_are_rejected_when_non_positive() {
    for source in [
        "let t = Tensor::zeros([0.0])\n",
        "let t = Tensor::ones([-1.0])\n",
        "let t = Tensor::full([0.0], 1.0)\n",
        "let t = Tensor::from_bytes(b\"\", [0.0], \"u8\")\n",
        "let t = Tensor::eye(0.0)\n",
        "let t = Tensor::eye(1.0, 0.0)\n",
        "let t = Tensor::ones([2]).reshape([0.0])\n",
        "let t = Tensor::ones([2]).reshape(0.0)\n",
        "let t = Tensor::ones([2]).reshape([1.0 - 2.0])\n",
    ] {
        assert_dimension_error(source);
    }
}

#[test]
fn statically_empty_arange_forms_are_rejected() {
    for source in [
        "let t = Tensor::arange(0)\n",
        "let t = Tensor::arange(-1)\n",
        "let t = Tensor::arange(1, 1)\n",
        "let t = Tensor::arange(2, 1)\n",
        "let t = Tensor::arange(0, 5, 0)\n",
        "let t = Tensor::arange(0, 5, -1)\n",
        "let t = Tensor::arange(5, 0, 1)\n",
        "let t = Tensor::arange(stop=0)\n",
        "let t = Tensor::arange(start=0)\n",
        "let t = Tensor::arange(stop=-1)\n",
        "let t = Tensor::arange(start=1, stop=1)\n",
        "let t = Tensor::arange(start=2, stop=1)\n",
        "let t = Tensor::arange(start=0, stop=5, step=0)\n",
        "let t = Tensor::arange(start=0, stop=5, step=-1)\n",
        "let t = Tensor::arange(start=5, stop=0, step=1)\n",
        "let t = Tensor::arange(step=0)\n",
        "let t = Tensor::arange(step=-1.0)\n",
        "let t = Tensor::arange(0.0)\n",
        "let t = Tensor::arange(1.0, 1.0)\n",
        "let t = Tensor::arange(2.0, 1.0)\n",
        "let t = Tensor::arange(0.0, 5.0, 0.0)\n",
        "let t = Tensor::arange(0.0, 5.0, -1.0)\n",
        "let t = Tensor::arange(stop=0.0)\n",
        "let t = Tensor::arange(start=1.0, stop=1.0)\n",
        "let t = Tensor::arange(start=0.0, stop=5.0, step=0.0)\n",
    ] {
        assert_dimension_error(source);
    }
}

#[test]
fn non_empty_arange_forms_remain_accepted() {
    for source in [
        "let t = Tensor::arange(5)\n",
        "let t = Tensor::arange(1, 5)\n",
        "let t = Tensor::arange(1, 5, 2)\n",
        "let t = Tensor::arange(0.0, 5.0)\n",
        "let t = Tensor::arange(0.0, 5.0, 1.0)\n",
        "let t = Tensor::arange(stop=5)\n",
        "let t = Tensor::arange(start=5)\n",
        "let t = Tensor::arange(start=1, stop=5)\n",
        "let t = Tensor::arange(start=0, stop=5, step=2)\n",
        "let t = Tensor::arange(stop=5.0)\n",
        "let t = Tensor::arange(start=0.0, stop=5.0, step=1.0)\n",
    ] {
        let errors = type_errors(source).expect("source must parse and lower");
        assert!(
            errors.is_empty(),
            "non-empty arange forms must pass: {source}: {errors:?}"
        );
    }
}

#[test]
fn tensor_rule_never_synthesizes_a_zero_dimension_shape() {
    let shape = CallArg::literal(
        Type::List(Box::new(Type::Int)),
        StaticValue::List(vec![StaticValue::Int(0)]),
    );
    assert!(
        tensor_assoc_violation("zeros", std::slice::from_ref(&shape), &[]).is_some(),
        "the tensor rule must own the static non-positive-dimension rejection"
    );
    assert_eq!(
        tensor_assoc_type(
            "zeros",
            &[shape],
            &[],
            &mut mora::typeck::solver::HMInference::new()
        ),
        None,
        "the pure result-type rule must not synthesize an invalid zero-dimension shape"
    );
    let stop = CallArg::literal(Type::Int, StaticValue::Int(0));
    assert!(
        tensor_assoc_violation("arange", std::slice::from_ref(&stop), &[]).is_some(),
        "a statically empty arange must also violate the positive-dimension domain"
    );
}
