//! Contract tests for conclusion-driven HIR → ControlProgram lowering.

use std::collections::BTreeMap;
use std::sync::Arc;

use mora::common::types::{Type, TypeHint};
use mora::common::{Literal, Span};
use mora::hir::id::NodeIdRef;
use mora::hir::{
    HirCallee, HirExpr, HirExprKind, HirImplMethod, HirParam, HirProgram, HirSpan, HirStmt,
    HirStmtKind, HirStructField, HirTraitMethod, MacroScopeSet, NodeIdGen, TypedHirProgram,
};
use mora::mir::control::{ControlInst, lower_typed, verify_program};
use mora::runtime::vm::execute_program;
use mora::typeck::elaborate::elaborate;

fn span(line: usize) -> HirSpan {
    HirSpan::new(Span::new(line, 0))
}

fn expr(ids: &mut NodeIdGen, kind: HirExprKind) -> HirExpr {
    HirExpr::new(ids.alloc(), span(0), MacroScopeSet::empty(), kind)
}

fn stmt(ids: &mut NodeIdGen, kind: HirStmtKind) -> HirStmt {
    HirStmt::new(ids.alloc(), span(0), MacroScopeSet::empty(), kind)
}

fn int_lit(ids: &mut NodeIdGen, value: i64) -> HirExpr {
    expr(
        ids,
        HirExprKind::Literal(Literal::Int(value, Span::new(0, 0))),
    )
}

fn float_lit(ids: &mut NodeIdGen, value: f64) -> HirExpr {
    expr(
        ids,
        HirExprKind::Literal(Literal::Float(value, Span::new(0, 0))),
    )
}

fn string_lit(ids: &mut NodeIdGen, value: &str) -> HirExpr {
    expr(
        ids,
        HirExprKind::Literal(Literal::String(value.to_string(), Span::new(0, 0))),
    )
}

fn variable(ids: &mut NodeIdGen, name: &str) -> HirExpr {
    expr(ids, HirExprKind::Variable(name.to_string()))
}

fn let_stmt(ids: &mut NodeIdGen, name: &str, value: HirExpr) -> HirStmt {
    stmt(
        ids,
        HirStmtKind::Let {
            name: name.to_string(),
            type_hint: None,
            value: Some(value),
            init_body: None,
        },
    )
}

fn param(name: &str, ty: Option<Type>) -> HirParam {
    HirParam {
        name: name.to_string(),
        type_hint: ty.map(TypeHint),
        default: None,
    }
}

fn point_struct(ids: &mut NodeIdGen) -> HirStmt {
    stmt(
        ids,
        HirStmtKind::StructDef {
            name: "Point".to_string(),
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            fields: vec![HirStructField {
                name: "x".to_string(),
                type_hint: TypeHint(Type::Int),
                default: None,
                tags: Vec::new(),
            }],
        },
    )
}

fn point_constructor(ids: &mut NodeIdGen) -> HirExpr {
    let x = int_lit(ids, 7);
    expr(
        ids,
        HirExprKind::Call {
            callee: HirCallee::Name("Point::new".to_string()),
            args: Vec::new(),
            named_args: vec![("x".to_string(), x)],
        },
    )
}

fn method_fixture(method: &str) -> (HirProgram, BTreeMap<&'static str, NodeIdRef>) {
    let mut ids = NodeIdGen::new();
    let mut nodes = BTreeMap::new();
    let mut statements = vec![point_struct(&mut ids)];

    let self_value = variable(&mut ids, "self");
    let field = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(self_value),
            field: "x".to_string(),
        },
    );
    let body = stmt(&mut ids, HirStmtKind::Return(Some(field)));
    statements.push(stmt(
        &mut ids,
        HirStmtKind::ImplDef {
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            trait_name: None,
            trait_generics: Vec::new(),
            target_type: "Point".to_string(),
            target_generics: Vec::new(),
            methods: vec![HirImplMethod {
                name: method.to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None)],
                return_type: Some(TypeHint(Type::Int)),
                effect_annotation: None,
                body: Box::new(body),
                has_self: true,
            }],
        },
    ));

    let point = point_constructor(&mut ids);
    statements.push(let_stmt(&mut ids, "p", point));
    let receiver = variable(&mut ids, "p");
    let call = expr(
        &mut ids,
        HirExprKind::MethodCall {
            receiver: Box::new(receiver),
            method: method.to_string(),
            args: Vec::new(),
            named_args: Vec::new(),
        },
    );
    nodes.insert("method", call.id());
    statements.push(let_stmt(&mut ids, "answer", call));
    let answer = variable(&mut ids, "answer");
    statements.push(stmt(&mut ids, HirStmtKind::Expr(answer)));
    (HirProgram::new(statements), nodes)
}

fn elaborate_with_cleared(program: HirProgram, clear_table: Option<&str>) -> TypedHirProgram {
    let mut typed = elaborate(program, None).expect("fixture must elaborate");
    if let Some(table) = clear_table {
        mora::test_support::clear_lowering_conclusion(&mut typed, table);
    }
    typed
}

fn assert_internal_conclusion_error(error: &mora::error::MoraError, table: &str, node: NodeIdRef) {
    assert_eq!(error.kind_name(), "other", "{error:?}");
    let message = error.message();
    assert!(message.contains("internal error"), "{message}");
    assert!(message.contains(table), "{message}");
    assert!(
        message.contains(&format!("node #{}", node.get())),
        "{message}"
    );
}

#[test]
fn resolved_method_call_uses_resolution_evidence_and_preserves_behavior() {
    let (program, nodes) = method_fixture("get");
    let typed = elaborate(program, None).expect("method fixture must elaborate");
    let method = nodes["method"];
    let resolution = typed
        .results()
        .method_resolution(method)
        .expect("real method resolution");
    assert_eq!(resolution.method, "get");
    assert_eq!(
        resolution.owner,
        mora::common::results::MethodOwner::Inherent
    );

    let control = lower_typed(&typed, typed.results()).expect("resolved method must lower");
    verify_program(&control).expect("lowered program must verify");
    let mut runtime = mora::test_support::pipeline::runtime();
    let (value, _) =
        execute_program(Arc::new(control), &mut runtime).expect("lowered program must run");
    assert_eq!(format!("{value:?}"), "Int(7)");
}

#[test]
fn clearing_method_resolutions_fails_closed_without_name_fallback() {
    let (program, nodes) = method_fixture("get");
    let typed = elaborate_with_cleared(program, Some("method_resolutions"));
    let error =
        lower_typed(&typed, typed.results()).expect_err("missing method resolution must fail");
    assert_internal_conclusion_error(&error, "method_resolutions", nodes["method"]);
}

#[test]
fn module_method_name_does_not_replace_a_missing_resolution() {
    let mut ids = NodeIdGen::new();
    let receiver = variable(&mut ids, "math");
    let argument = float_lit(&mut ids, 9.0);
    let call = expr(
        &mut ids,
        HirExprKind::MethodCall {
            receiver: Box::new(receiver),
            method: "sqrt".to_string(),
            args: vec![argument],
            named_args: Vec::new(),
        },
    );
    let program = HirProgram::new(vec![stmt(&mut ids, HirStmtKind::Expr(call))]);
    let typed = elaborate_with_cleared(program, Some("method_resolutions"));
    let error =
        lower_typed(&typed, typed.results()).expect_err("module method needs resolution evidence");
    assert_eq!(error.kind_name(), "other");
    assert!(error.message().contains("method_resolutions"), "{error}");
}

fn trait_fixture() -> (HirProgram, BTreeMap<&'static str, NodeIdRef>) {
    let mut ids = NodeIdGen::new();
    let mut nodes = BTreeMap::new();
    let mut statements = vec![point_struct(&mut ids)];
    statements.push(stmt(
        &mut ids,
        HirStmtKind::TraitDef {
            name: "Describe".to_string(),
            type_params: Vec::new(),
            parents: Vec::new(),
            methods: vec![HirTraitMethod {
                name: "describe".to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None)],
                return_type: Some(TypeHint(Type::String)),
                effect_annotation: None,
                default_body: None,
                has_self: true,
            }],
        },
    ));
    let description = string_lit(&mut ids, "point");
    let body = stmt(&mut ids, HirStmtKind::Return(Some(description)));
    statements.push(stmt(
        &mut ids,
        HirStmtKind::ImplDef {
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            trait_name: Some("Describe".to_string()),
            trait_generics: Vec::new(),
            target_type: "Point".to_string(),
            target_generics: Vec::new(),
            methods: vec![HirImplMethod {
                name: "describe".to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None)],
                return_type: Some(TypeHint(Type::String)),
                effect_annotation: None,
                body: Box::new(body),
                has_self: true,
            }],
        },
    ));
    let point = point_constructor(&mut ids);
    statements.push(let_stmt(&mut ids, "p", point));
    let receiver = variable(&mut ids, "p");
    let call = expr(
        &mut ids,
        HirExprKind::MethodCall {
            receiver: Box::new(receiver),
            method: "describe".to_string(),
            args: Vec::new(),
            named_args: Vec::new(),
        },
    );
    nodes.insert("trait", call.id());
    statements.push(let_stmt(&mut ids, "description", call));
    let description = variable(&mut ids, "description");
    statements.push(stmt(&mut ids, HirStmtKind::Expr(description)));
    (HirProgram::new(statements), nodes)
}

fn dyn_trait_fixture() -> (HirProgram, NodeIdRef) {
    let mut ids = NodeIdGen::new();
    let inner = int_lit(&mut ids, 1);
    let cast = expr(
        &mut ids,
        HirExprKind::DynTrait {
            expr: Box::new(inner),
            trait_name: "Any".to_string(),
            generics: Vec::new(),
        },
    );
    let cast_id = cast.id();
    let mut statements = vec![let_stmt(&mut ids, "dynamic", cast)];
    let value = variable(&mut ids, "dynamic");
    statements.push(stmt(&mut ids, HirStmtKind::Expr(value)));
    (HirProgram::new(statements), cast_id)
}

fn tensor_fixture() -> (HirProgram, NodeIdRef) {
    let mut ids = NodeIdGen::new();
    let dim = int_lit(&mut ids, 2);
    let shape = expr(&mut ids, HirExprKind::List(vec![dim]));
    let dtype = string_lit(&mut ids, "f32");
    let device = string_lit(&mut ids, "cpu");
    let tensor = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("Tensor::zeros".to_string()),
            args: vec![shape, dtype, device],
            named_args: Vec::new(),
        },
    );
    let tensor_id = tensor.id();
    let mut statements = vec![let_stmt(&mut ids, "tensor", tensor)];
    let value = variable(&mut ids, "tensor");
    statements.push(stmt(&mut ids, HirStmtKind::Expr(value)));
    (HirProgram::new(statements), tensor_id)
}

fn literal_fixture() -> (HirProgram, NodeIdRef) {
    let mut ids = NodeIdGen::new();
    let literal = int_lit(&mut ids, 42);
    let id = literal.id();
    let program = HirProgram::new(vec![stmt(&mut ids, HirStmtKind::Expr(literal))]);
    (program, id)
}

#[test]
fn missing_trait_resolution_fails_closed() {
    let (program, nodes) = trait_fixture();
    let typed = elaborate_with_cleared(program, Some("trait_resolutions"));
    let error =
        lower_typed(&typed, typed.results()).expect_err("missing trait resolution must fail");
    assert_internal_conclusion_error(&error, "trait_resolutions", nodes["trait"]);
}

#[test]
fn missing_dyn_trait_cast_conclusion_fails_closed() {
    let (program, cast) = dyn_trait_fixture();
    let typed = elaborate_with_cleared(program, Some("cast_conclusions"));
    let error =
        lower_typed(&typed, typed.results()).expect_err("missing dyn cast conclusion must fail");
    assert_internal_conclusion_error(&error, "cast_conclusions", cast);
}

#[test]
fn missing_tensor_witness_fails_closed() {
    let (program, tensor) = tensor_fixture();
    let typed = elaborate_with_cleared(program, Some("tensor_witnesses"));
    assert!(typed.results().tensor_witness(tensor).is_none());
    let error = lower_typed(&typed, typed.results()).expect_err("missing tensor witness must fail");
    assert_internal_conclusion_error(&error, "tensor_witnesses", tensor);
}

#[test]
fn missing_expression_effect_row_fails_closed() {
    let mut ids = NodeIdGen::new();
    let receiver = variable(&mut ids, "math");
    let argument = float_lit(&mut ids, 9.0);
    let call = expr(
        &mut ids,
        HirExprKind::MethodCall {
            receiver: Box::new(receiver),
            method: "sqrt".to_string(),
            args: vec![argument],
            named_args: Vec::new(),
        },
    );
    let call_id = call.id();
    let program = HirProgram::new(vec![stmt(&mut ids, HirStmtKind::Expr(call))]);
    let typed = elaborate_with_cleared(program, Some("expr_effects"));
    let error =
        lower_typed(&typed, typed.results()).expect_err("missing expression effect row must fail");
    assert_internal_conclusion_error(&error, "expr_effects", call_id);
}

#[test]
fn missing_constant_conclusion_fails_closed() {
    let (program, literal) = literal_fixture();
    let typed = elaborate_with_cleared(program, Some("constant_conclusions"));
    assert!(typed.results().constant_conclusion(literal).is_none());
    let error =
        lower_typed(&typed, typed.results()).expect_err("missing constant conclusion must fail");
    assert_internal_conclusion_error(&error, "constant_conclusions", literal);
}

#[test]
fn missing_method_effect_row_reports_the_declaration() {
    let (program, _) = method_fixture("get");
    let typed = elaborate_with_cleared(program, Some("method_effect_rows"));
    let error =
        lower_typed(&typed, typed.results()).expect_err("missing method effect row must fail");
    assert_eq!(error.kind_name(), "other");
    let message = error.message();
    assert!(message.contains("method_effect_rows"), "{message}");
    assert!(message.contains("impl<Point>::get"), "{message}");
}

#[test]
fn valid_specialized_conclusions_lower_and_dynamic_entrypoint_is_equivalent() {
    let (dyn_program, cast) = dyn_trait_fixture();
    let dyn_typed = elaborate(dyn_program, None).expect("dyn fixture must elaborate");
    assert!(dyn_typed.results().cast_conclusion(cast).is_some());
    let dyn_control = lower_typed(&dyn_typed, dyn_typed.results()).expect("dyn cast must lower");

    let (tensor_program, tensor) = tensor_fixture();
    let tensor_typed = elaborate(tensor_program, None).expect("tensor fixture must elaborate");
    assert!(tensor_typed.results().tensor_witness(tensor).is_some());
    let tensor_control =
        lower_typed(&tensor_typed, tensor_typed.results()).expect("tensor must lower");
    assert!(
        tensor_control
            .func(tensor_control.entry)
            .blocks
            .iter()
            .any(|block| {
                block
                    .insts
                    .iter()
                    .any(|inst| matches!(inst, ControlInst::Call { .. }))
            })
    );

    let (method_program, _) = method_fixture("get");
    let method_typed = elaborate(method_program, None).expect("method fixture must elaborate");
    let direct = lower_typed(&method_typed, method_typed.results()).expect("direct lowering");
    let dynamic = mora::mir::control::lower_typed_with_dyn_globals(
        &method_typed,
        method_typed.results(),
        &[],
    )
    .expect("dynamic-global lowering");
    let mut direct_runtime = mora::test_support::pipeline::runtime();
    let mut dynamic_runtime = mora::test_support::pipeline::runtime();
    let (direct_value, _) =
        execute_program(Arc::new(direct), &mut direct_runtime).expect("direct run");
    let (dynamic_value, _) =
        execute_program(Arc::new(dynamic), &mut dynamic_runtime).expect("dynamic run");
    assert_eq!(format!("{direct_value:?}"), format!("{dynamic_value:?}"));
    assert!(!format!("{dyn_control:?}").is_empty());
}
