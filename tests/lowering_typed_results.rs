//! Contract tests for conclusion-driven HIR → ControlProgram lowering.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use mora::common::types::{Type, TypeHint};
use mora::common::{Literal, Span};
use mora::hir::id::NodeIdRef;
use mora::hir::{
    HirCallee, HirExpr, HirExprKind, HirImplMethod, HirParam, HirProgram, HirSpan, HirSpawnTarget,
    HirStmt, HirStmtKind, HirStructField, HirTraitMethod, MacroScopeSet, NodeIdGen,
    TypedHirProgram,
};
use mora::mir::control::lower::lower_typed;
use mora::mir::control::{ControlInst, OptLevel, verify_program};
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
            mutable: false,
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
        span: span(0),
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

    let result = int_lit(&mut ids, 7);
    let body = stmt(&mut ids, HirStmtKind::Return(Some(result)));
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

fn collision_fixture() -> (HirProgram, BTreeMap<&'static str, NodeIdRef>) {
    let mut ids = NodeIdGen::new();
    let mut nodes = BTreeMap::new();
    let mut statements = vec![stmt(
        &mut ids,
        HirStmtKind::StructDef {
            name: "Collision".to_string(),
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            fields: vec![HirStructField {
                name: "get".to_string(),
                type_hint: TypeHint(Type::Int),
                default: None,
                tags: Vec::new(),
            }],
        },
    )];
    let result = string_lit(&mut ids, "method");
    let body = stmt(&mut ids, HirStmtKind::Return(Some(result)));
    statements.push(stmt(
        &mut ids,
        HirStmtKind::ImplDef {
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            trait_name: None,
            trait_generics: Vec::new(),
            target_type: "Collision".to_string(),
            target_generics: Vec::new(),
            methods: vec![HirImplMethod {
                name: "get".to_string(),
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
    let field_value = int_lit(&mut ids, 7);
    let constructor = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("Collision::new".to_string()),
            args: Vec::new(),
            named_args: vec![("get".to_string(), field_value)],
        },
    );
    statements.push(let_stmt(&mut ids, "collision", constructor));
    let object = variable(&mut ids, "collision");
    let field = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(object),
            field: "get".to_string(),
        },
    );
    nodes.insert("field", field.id());
    statements.push(let_stmt(&mut ids, "field_value", field));
    let receiver = variable(&mut ids, "collision");
    let method = expr(
        &mut ids,
        HirExprKind::MethodCall {
            receiver: Box::new(receiver),
            method: "get".to_string(),
            args: Vec::new(),
            named_args: Vec::new(),
        },
    );
    nodes.insert("method", method.id());
    statements.push(let_stmt(&mut ids, "answer", method));
    let answer = variable(&mut ids, "answer");
    statements.push(stmt(&mut ids, HirStmtKind::Expr(answer)));
    (HirProgram::new(statements), nodes)
}

fn spawn_fixture() -> (HirProgram, NodeIdRef) {
    let mut ids = NodeIdGen::new();
    let mut statements = vec![point_struct(&mut ids)];
    let point = point_constructor(&mut ids);
    statements.push(let_stmt(&mut ids, "p", point));
    let receiver = variable(&mut ids, "p");
    let spawn = expr(
        &mut ids,
        HirExprKind::Spawn {
            target: HirSpawnTarget::MethodCall {
                receiver: Box::new(receiver),
                method: "get".to_string(),
                args: Vec::new(),
                named_args: Vec::new(),
            },
        },
    );
    let spawn_id = spawn.id();
    statements.push(stmt(&mut ids, HirStmtKind::Expr(spawn)));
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
                name: "get".to_string(),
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
    (HirProgram::new(statements), spawn_id)
}

fn trait_default_fixture() -> HirProgram {
    let mut ids = NodeIdGen::new();
    let result = string_lit(&mut ids, "default");
    let body = stmt(&mut ids, HirStmtKind::Return(Some(result)));
    HirProgram::new(vec![stmt(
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
                default_body: Some(Box::new(body)),
                has_self: true,
            }],
        },
    )])
}

fn trait_default_spawn_fixture() -> (HirProgram, NodeIdRef) {
    let mut ids = NodeIdGen::new();
    let mut statements = vec![point_struct(&mut ids)];
    let result = string_lit(&mut ids, "default");
    let body = stmt(&mut ids, HirStmtKind::Return(Some(result)));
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
                default_body: Some(Box::new(body)),
                has_self: true,
            }],
        },
    ));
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
            methods: Vec::new(),
        },
    ));
    let point = point_constructor(&mut ids);
    statements.push(let_stmt(&mut ids, "p", point));
    let receiver = variable(&mut ids, "p");
    let spawn = expr(
        &mut ids,
        HirExprKind::Spawn {
            target: HirSpawnTarget::MethodCall {
                receiver: Box::new(receiver),
                method: "describe".to_string(),
                args: Vec::new(),
                named_args: Vec::new(),
            },
        },
    );
    let spawn_id = spawn.id();
    statements.push(stmt(&mut ids, HirStmtKind::Expr(spawn)));
    (HirProgram::new(statements), spawn_id)
}

fn elaborate_with_cleared(program: HirProgram, clear_table: Option<&str>) -> TypedHirProgram {
    let mut typed = elaborate(program, None).expect("fixture must elaborate");
    if let Some(table) = clear_table {
        mora::test_support::clear_lowering_conclusion(&mut typed, table);
    }
    typed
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
fn resolved_method_call_uses_resolution_evidence_and_preserves_behavior() {
    let (program, nodes) = method_fixture("get");
    let typed = elaborate(program, None).expect("method fixture must elaborate");
    let method = nodes["method"];
    let resolution = typed
        .results()
        .method_resolution(method)
        .expect("real method resolution");
    assert_eq!(typed.results().resolve_symbol(resolution.method), "get");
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
fn valid_specialized_conclusions_lower_and_execute() {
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
    let mut runtime = mora::test_support::pipeline::runtime();
    let (direct_value, _) =
        execute_program(Arc::new(direct), &mut runtime).expect("precompiled run");
    assert!(!format!("{dyn_control:?}").is_empty());
    assert!(!format!("{direct_value:?}").is_empty());
}

#[test]
fn field_and_method_name_collision_uses_checked_member_resolution() {
    let (program, nodes) = collision_fixture();
    let typed = elaborate(program, None).expect("collision fixture must elaborate");
    assert_eq!(
        typed.results().expr_type(nodes["method"]),
        Some(&Type::String)
    );
    let resolution = typed
        .results()
        .method_resolution(nodes["method"])
        .expect("method resolution");
    assert_eq!(typed.results().resolve_symbol(resolution.method), "get");
    assert_eq!(
        resolution.owner,
        mora::common::results::MethodOwner::Inherent
    );
    assert_eq!(
        resolution.member,
        mora::common::results::MethodMember::Method
    );
    let field_resolution = typed
        .results()
        .method_resolution(nodes["field"])
        .expect("field resolution");
    assert_eq!(
        field_resolution.member,
        mora::common::results::MethodMember::Field
    );

    let control = lower_typed(&typed, typed.results()).expect("collision fixture must lower");
    verify_program(&control).expect("collision ControlProgram must verify");
    let has_field = control.functions.iter().any(|function| {
        function.blocks.iter().any(|block| {
            block.insts.iter().any(|inst| {
                matches!(inst, ControlInst::ProjectField { field, .. } if control.symbols.resolve(*field) == "get")
            })
        })
    });
    let has_method = control.functions.iter().any(|function| {
        function.blocks.iter().any(|block| {
            block.insts.iter().any(|inst| {
                matches!(inst, ControlInst::MethodCall { method, .. } if control.symbols.resolve(*method) == "get")
            })
        })
    });
    assert!(has_field, "field syntax must lower as a field projection");
    assert!(has_method, "method syntax must lower as a method call");

    let mut runtime = mora::test_support::pipeline::runtime();
    let (value, _) =
        execute_program(Arc::new(control), &mut runtime).expect("collision fixture must run");
    assert_eq!(format!("{value:?}"), "String(\"method\")");
}

#[test]
fn dynamic_any_field_collision_projects_field_without_static_slot() {
    let (program, _) = collision_fixture();
    let mut ids = NodeIdGen::new();
    let mut statements = program.stmts;
    let collision = variable(&mut ids, "collision");
    statements.push(stmt(
        &mut ids,
        HirStmtKind::Let {
            mutable: false,
            name: "x".to_string(),
            type_hint: Some(TypeHint(Type::Any)),
            value: Some(collision),
            init_body: None,
        },
    ));
    let object = variable(&mut ids, "x");
    let field = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(object),
            field: "get".to_string(),
        },
    );
    let field_id = field.id();
    statements.push(let_stmt(&mut ids, "dynamic_value", field));
    let dynamic_value = variable(&mut ids, "dynamic_value");
    statements.push(stmt(&mut ids, HirStmtKind::Expr(dynamic_value)));

    let typed =
        elaborate(HirProgram::new(statements), None).expect("dynamic collision must elaborate");
    let resolution = typed
        .results()
        .method_resolution(field_id)
        .expect("dynamic field resolution");
    assert_eq!(
        typed.results().resolve_type(resolution.receiver),
        &Type::Any
    );
    assert_eq!(
        resolution.member,
        mora::common::results::MethodMember::Field
    );

    let control = lower_typed(&typed, typed.results()).expect("dynamic collision must lower");
    verify_program(&control).expect("dynamic collision ControlProgram must verify");
    assert!(
        control.functions.iter().any(|function| {
            function.blocks.iter().any(|block| {
                block.insts.iter().any(|inst| {
                    matches!(
                        inst,
                        ControlInst::ProjectField { field, slot: None, .. }
                            if control.symbols.resolve(*field) == "get"
                    )
                })
            })
        }),
        "dynamic field evidence must lower as ProjectField with slot None"
    );

    let mut runtime = mora::test_support::pipeline::runtime();
    let (value, _) =
        execute_program(Arc::new(control), &mut runtime).expect("dynamic collision must run");
    assert_eq!(format!("{value:?}"), "Int(7)");
}

#[test]
fn clearing_spawn_expression_effect_row_fails_closed() {
    let (program, spawn) = spawn_fixture();
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(output.results.expr_effect(spawn).is_some());
    let typed = elaborate_with_cleared(program, Some("expr_effects"));
    let error =
        lower_typed(&typed, typed.results()).expect_err("spawn effect row must be required");
    assert_internal_conclusion_error(&error, "expr_effects", spawn);
}

#[test]
fn clearing_spawned_method_effect_row_fails_at_the_spawn_node() {
    let (program, spawn) = spawn_fixture();
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(output.results.has_method_effect_row(None, "Point", "get"));
    let typed = elaborate_with_cleared(program, Some("method_effect_rows"));
    let error = lower_typed(&typed, typed.results())
        .expect_err("spawned method effect row must be required");
    assert_eq!(error.kind_name(), "other");
    let message = error.message();
    assert!(message.contains("method_effect_rows"), "{message}");
    assert!(
        message.contains(&format!("node #{}", spawn.get())),
        "{message}"
    );
}

#[test]
fn clearing_trait_default_method_effect_row_fails_closed() {
    let program = trait_default_fixture();
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(
        output
            .results
            .method_effect_row(
                &mora::typeck::rules::traits::MethodEffectKey::trait_default(
                    "Describe", "describe",
                ),
            )
            .is_some()
    );
    let typed = elaborate_with_cleared(program, Some("method_effect_rows"));
    let error = lower_typed(&typed, typed.results())
        .expect_err("trait default method effect row must be required");
    assert_eq!(error.kind_name(), "other");
    let message = error.message();
    assert!(message.contains("method_effect_rows"), "{message}");
    assert!(message.contains("trait Describe::describe"), "{message}");
}

#[test]
fn spawn_uses_trait_default_method_effect_row() {
    let (program, _) = trait_default_spawn_fixture();
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(
        output
            .results
            .method_effect_row(
                &mora::typeck::rules::traits::MethodEffectKey::trait_default(
                    "Describe", "describe",
                ),
            )
            .is_some()
    );
    assert!(
        output
            .results
            .method_effect_row_for(Some("Describe"), "Point", "describe")
            .is_some()
    );

    let typed = elaborate(program, None).expect("trait-default spawn fixture must elaborate");
    let control = lower_typed(&typed, typed.results()).expect("trait-default spawn must lower");
    verify_program(&control).expect("trait-default spawn ControlProgram must verify");

    // 只清掉「继承投影」这一条键：trait 默认方法体自身的声明行仍在，所以 TraitDef
    // 降级不受影响，缺失结论必须精确落在 spawn 节点上。`NodeId` 来自进程级计数器，
    // 所以节点 id 必须取自本次构建的 fixture。
    let (program, spawn) = trait_default_spawn_fixture();
    let mut typed = elaborate(program, None).expect("trait-default spawn fixture must elaborate");
    let projected_key = typed
        .results()
        .method_effect_rows()
        .find(|(key, _)| {
            matches!(key, mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == "Describe"
                    && key.target_type == "Point"
                    && key.method == "describe")
        })
        .map(|(key, _)| key.clone())
        .expect("projected trait-default effect row");
    mora::test_support::clear_lowering_method_effect_row(&mut typed, projected_key);
    let error = lower_typed(&typed, typed.results())
        .expect_err("inherited trait-default spawn effect row must be required");
    assert_internal_conclusion_error(&error, "method_effect_rows", spawn);
}

#[test]
fn spawn_uses_supertrait_default_method_effect_row() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(
        r#"
trait Parent {
  fn describe(self) -> string {
    return "parent"
  }
}
trait Child: Parent {
}
struct Point {
}
impl Child for Point {
}
let p = Point()
let h = spawn p.describe()
h.join()
"#,
        &mut ids,
    )
    .expect("parse supertrait-default spawn fixture");
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert!(
        output
            .results
            .method_effect_row(
                &mora::typeck::rules::traits::MethodEffectKey::trait_default("Parent", "describe",),
            )
            .is_some(),
        "supertrait default declaration row must be present"
    );
    assert!(
        output
            .results
            .method_effect_row_for(Some("Parent"), "Point", "describe")
            .is_some(),
        "supertrait default effect row must be projected to Point"
    );

    let typed = elaborate(program, None).expect("supertrait-default spawn fixture must elaborate");
    let control =
        lower_typed(&typed, typed.results()).expect("supertrait-default spawn must lower");
    verify_program(&control).expect("supertrait-default spawn ControlProgram must verify");
    let mut runtime = mora::test_support::pipeline::runtime();
    let (value, _) = execute_program(Arc::new(control), &mut runtime)
        .expect("supertrait-default spawn must run");
    assert_eq!(format!("{value:?}"), "String(\"parent\")");
}

#[test]
fn imported_supertrait_default_method_effect_rows_feed_spawn_lowering() {
    let modules = HashMap::from([
        (
            "virtual/parent".to_string(),
            r#"
pub trait Parent {
  fn describe(self) -> string {
    return "parent"
  }
}
"#
            .to_string(),
        ),
        (
            "virtual/child".to_string(),
            r#"
mod "virtual/parent"

pub trait Child: Parent {
}

pub struct Point {
}

pub impl Child for Point {
}
"#
            .to_string(),
        ),
    ]);
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(
        r#"
mod "virtual/child"
let p = Point()
let h = spawn p.describe()
h.join()
"#,
        &mut ids,
    )
    .expect("parse imported supertrait-default spawn fixture");
    let (symbols, errors) =
        mora::typeck::modules::hir::collect_imported_symbols_hir(&program, Some(&modules));
    assert!(errors.is_empty(), "import pre-scan failed: {errors:?}");
    assert_eq!(
        symbols
            .trait_defs
            .get("Child")
            .map(|def| def.parents.clone()),
        Some(vec!["Parent".to_string()]),
        "imported Child must retain its Parent supertrait"
    );
    assert!(
        symbols
            .trait_impl_pairs
            .contains(&("Child".to_string(), "Point".to_string())),
        "imported Child impl pair must be visible"
    );
    assert!(
        symbols.method_effect_rows.iter().any(|(key, _)| {
            matches!(key, mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == "Parent"
                    && key.target_type == "Point"
                    && key.method == "describe")
        }),
        "import pre-scan must project the Parent default row to Point: {:?}",
        symbols.method_effect_rows
    );
    let output = mora::typeck::hir_hm::infer_program_with_modules(&program, Some(&modules));
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert!(
        output
            .results
            .method_effect_row(
                &mora::typeck::rules::traits::MethodEffectKey::trait_default("Parent", "describe",),
            )
            .is_some(),
        "imported supertrait default declaration row must be present"
    );
    assert!(
        output
            .results
            .method_effect_row_for(Some("Parent"), "Point", "describe")
            .is_some(),
        "imported supertrait default effect row must be projected to Point"
    );

    let typed =
        TypedHirProgram::elaborate_with_imports(program, output.results, output.imported_infos)
            .expect("imported supertrait-default spawn fixture must elaborate");
    let control =
        lower_typed(&typed, typed.results()).expect("imported supertrait-default spawn must lower");
    verify_program(&control).expect("imported supertrait-default spawn ControlProgram must verify");
}

#[test]
fn imported_supertrait_default_effect_rows_project_to_local_impls_without_overriding_explicit_methods()
 {
    let modules = HashMap::from([
        (
            "virtual/parent".to_string(),
            r#"
pub trait Parent {
  fn describe(self) -> string async {
    return "parent"
  }
}
"#
            .to_string(),
        ),
        (
            "virtual/child".to_string(),
            r#"
mod "virtual/parent"

pub trait Child: Parent {
}
"#
            .to_string(),
        ),
    ]);
    let source = r#"
mod "virtual/child"

struct Point {
}

impl Child for Point {
}

struct Override {
}

impl Child for Override {
  fn describe(self) -> string pure {
    return "override"
  }
}

let p = Point()
let h = spawn p.describe()
h.join()
"#;
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(source, &mut ids)
        .expect("parse imported supertrait default with local implementors");
    let (symbols, errors) =
        mora::typeck::modules::hir::collect_imported_symbols_hir(&program, Some(&modules));
    assert!(errors.is_empty(), "import pre-scan failed: {errors:?}");
    assert_eq!(
        symbols
            .trait_defs
            .get("Child")
            .map(|def| def.parents.clone()),
        Some(vec!["Parent".to_string()]),
        "imported Child must retain its Parent supertrait"
    );
    assert!(
        !symbols
            .trait_impl_pairs
            .contains(&("Child".to_string(), "Point".to_string())),
        "the local Child/Point impl must not be visible during import pre-scan"
    );

    let output = mora::typeck::hir_hm::infer_program_with_modules(&program, Some(&modules));
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let default_key = output
        .results
        .method_effect_rows()
        .find(|(key, _)| {
            matches!(key, mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == "Parent"
                    && key.target_type == "Point"
                    && key.method == "describe")
        })
        .map(|(key, _)| key.clone())
        .expect("imported supertrait default row must be projected to Point");
    let default_row = output
        .results
        .method_effect_row(&default_key)
        .unwrap_or_else(|| {
            panic!("imported supertrait default row {default_key:?} must be projected")
        });
    assert_eq!(default_row.labels(), vec!["async".to_string()]);

    assert!(
        output
            .results
            .method_effect_row_for(Some("Child"), "Override", "describe")
            .is_some_and(|row| row.labels().is_empty()),
        "the explicit local override must retain its own pure effect row"
    );
    assert!(
        output
            .results
            .method_effect_row_for(Some("Parent"), "Override", "describe")
            .is_none(),
        "the imported default must not overwrite an explicit local override"
    );

    let typed = elaborate(program, Some(&modules))
        .expect("imported supertrait default with local implementors must elaborate");
    assert!(
        typed.results().method_effect_row(&default_key).is_some(),
        "elaboration must retain the projected imported default row"
    );
    let control = lower_typed(&typed, typed.results())
        .expect("imported supertrait default with local implementors must lower");
    verify_program(&control).expect("imported local-implementor ControlProgram must verify");

    let compiled = mora::pipeline::compile_source(source, Some(&modules), OptLevel::default())
        .expect("imported supertrait default with local implementors must compile");
    let (entry, modules) = compiled.into_runtime_parts();
    let mut runtime = mora::test_support::pipeline::runtime().with_precompiled_modules(modules);
    let (value, _) = execute_program(Arc::new(entry), &mut runtime)
        .expect("imported supertrait default spawn must run");
    assert_eq!(format!("{value:?}"), "String(\"parent\")");
}

#[test]
fn imported_method_effect_rows_feed_spawn_lowering() {
    let modules = HashMap::from([
        (
            "virtual/describe".to_string(),
            r#"
pub trait Describe {
  fn describe(self) -> int {
    return 1
  }
}
"#
            .to_string(),
        ),
        (
            "virtual/router".to_string(),
            r#"
mod "virtual/describe"

pub struct Router {
}

pub impl Router {
  fn serve(self) -> int {
    return 1
  }
}

pub impl Describe for Router {
}
"#
            .to_string(),
        ),
    ]);
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(
        r#"
mod "virtual/router"
let router = Router()
let server = spawn router.serve()
let description = spawn router.describe()
[server, description]
"#,
        &mut ids,
    )
    .expect("parse imported-method spawn fixture");
    let output = mora::typeck::hir_hm::infer_program_with_modules(&program, Some(&modules));
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert!(
        output
            .results
            .has_method_effect_row(None, "Router", "serve"),
        "imported inherent method effect row must reach TypeckResults"
    );
    assert!(
        output
            .results
            .method_effect_row(
                &mora::typeck::rules::traits::MethodEffectKey::trait_default(
                    "Describe", "describe",
                ),
            )
            .is_some(),
        "imported trait-default declaration row must reach TypeckResults"
    );
    assert!(
        output
            .results
            .method_effect_row_for(Some("Describe"), "Router", "describe")
            .is_some(),
        "imported trait-default projection must reach TypeckResults"
    );

    let typed =
        TypedHirProgram::elaborate_with_imports(program, output.results, output.imported_infos)
            .expect("imported-method spawn fixture must elaborate");
    let control = lower_typed(&typed, typed.results()).expect("imported-method spawns must lower");
    verify_program(&control).expect("imported-method spawn ControlProgram must verify");
}

#[test]
fn pre_change_control_program_golden_matches_current_lowering() {
    let directory = mora::test_support::TempDir::new("r2_3_ssa_equivalence");
    let source_path = directory.path().join("equivalence.mora");
    let current_path = directory.path().join("current.morac");
    std::fs::write(
        &source_path,
        include_str!("fixtures/r2_3_ssa_equivalence.mora"),
    )
    .expect("write equivalence source");
    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["build", "--bytecode"])
        .arg(&source_path)
        .arg("-o")
        .arg(&current_path)
        .output()
        .expect("build current ControlProgram bytecode");
    assert!(
        build.status.success(),
        "current bytecode build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let current = std::fs::read(&current_path).expect("read current bytecode");
    let golden: &[u8] = include_bytes!("fixtures/r2_3_ssa_equivalence.morac");
    assert_eq!(&current[..8], b"MORABC02");
    assert_eq!(
        current, golden,
        "post-change SSA must match pre-change golden"
    );

    let golden_run = Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/r2_3_ssa_equivalence.morac"),
        )
        .output()
        .expect("run pre-change golden bytecode");
    let current_run = Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg(&current_path)
        .output()
        .expect("run current bytecode");
    assert!(golden_run.status.success());
    assert!(current_run.status.success());
    assert_eq!(golden_run.stdout, current_run.stdout);
    assert_eq!(golden_run.stderr, current_run.stderr);
}

#[test]
fn spawn_effect_lookup_requires_the_selected_generic_impl_identity() {
    let source = r#"
mod "api"
mod "impls"
let int_holder: Holder<int> = Holder()
let string_holder: Holder<string> = Holder()
let int_task = spawn int_holder.go()
let string_task = spawn string_holder.go()
"#;
    let modules = HashMap::from([
        (
            "api".to_string(),
            "pub trait R<T> {\n  fn go(self) -> int io\n}\npub struct Holder<T> {\n}\n"
                .to_string(),
        ),
        (
            "impls".to_string(),
            "mod \"api\"\npub impl R<int> for Holder<int> {\n  fn go(self) -> int pure {\n    return 1\n  }\n}\npub impl R<string> for Holder<string> {\n  fn go(self) -> int io {\n    return perform io()\n  }\n}\n"
                .to_string(),
        ),
    ]);
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(source, &mut ids).expect("parse generic spawn fixture");
    let output = mora::typeck::hir_hm::infer_program_with_modules(&program, Some(&modules));
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let spawns: Vec<NodeIdRef> = program
        .stmts
        .iter()
        .filter_map(|stmt| {
            let target = match &stmt.kind {
                HirStmtKind::Public { decl, .. } => decl.as_ref(),
                _ => stmt,
            };
            match &target.kind {
                HirStmtKind::Let {
                    mutable: false,
                    value:
                        Some(
                            value @ HirExpr {
                                kind: HirExprKind::Spawn { .. },
                                ..
                            },
                        ),
                    ..
                } => Some(value.id()),
                _ => None,
            }
        })
        .collect();
    assert_eq!(spawns.len(), 2, "both generic impl spawns must be present");
    let selected_key = output
        .results
        .method_effect_rows()
        .find_map(|(key, row)| match key {
            mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                if key.trait_name == "R"
                    && key.target_type == "Holder"
                    && key.method == "go"
                    && row.labels().contains(&"io") =>
            {
                Some(key.clone())
            }
            _ => None,
        })
        .expect("selected string impl io effect row");

    let mut typed =
        TypedHirProgram::elaborate_with_imports(program, output.results, output.imported_infos)
            .expect("generic spawn fixture must elaborate");
    lower_typed(&typed, typed.results()).expect("generic spawns must lower");
    mora::test_support::clear_lowering_method_effect_row(
        &mut typed,
        mora::typeck::rules::traits::MethodEffectKey::Impl(selected_key),
    );
    let error = lower_typed(&typed, typed.results())
        .expect_err("the selected generic impl effect row must be required");
    assert_internal_conclusion_error(&error, "method_effect_rows", spawns[1]);
}

fn top_level_spawn_ids(program: &HirProgram) -> Vec<NodeIdRef> {
    program
        .stmts
        .iter()
        .filter_map(|stmt| {
            let target = match &stmt.kind {
                HirStmtKind::Public { decl, .. } => decl.as_ref(),
                _ => stmt,
            };
            match &target.kind {
                HirStmtKind::Let {
                    mutable: false,
                    value:
                        Some(
                            value @ HirExpr {
                                kind: HirExprKind::Spawn { .. },
                                ..
                            },
                        ),
                    ..
                } => Some(value.id()),
                _ => None,
            }
        })
        .collect()
}

#[test]
fn required_dyn_trait_method_spawn_uses_declaration_effect_row() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(
        r#"
trait R {
  fn go(self) -> int io
}
struct Holder {
}
impl R for Holder {
  fn go(self) -> int io {
    return perform io()
  }
}
let holder: dyn R = Holder()
let h = spawn holder.go()
h.join()
"#,
        &mut ids,
    )
    .expect("parse required dyn trait spawn fixture");
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let spawn = top_level_spawn_ids(&program)[0];
    let declaration_key = mora::typeck::rules::traits::MethodEffectKey::trait_default("R", "go");
    assert_eq!(
        output
            .results
            .method_resolution(spawn)
            .and_then(|resolution| resolution.method_effect_key.clone()),
        Some(declaration_key.clone()),
        "a required dyn method must select its exact declaration effect key"
    );
    assert_eq!(
        output
            .results
            .method_effect_row(&declaration_key)
            .map(|row| row.labels()),
        Some(vec!["io"])
    );

    let typed = TypedHirProgram::elaborate(program, output.results)
        .expect("required dyn trait spawn fixture must elaborate");
    let control =
        lower_typed(&typed, typed.results()).expect("required dyn trait method spawn must lower");
    verify_program(&control).expect("required dyn trait spawn ControlProgram must verify");
}

#[test]
fn required_dyn_trait_method_spawn_fails_closed_without_declaration_row() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(
        r#"
trait R {
  fn go(self) -> int io
}
struct Holder {
}
impl R for Holder {
  fn go(self) -> int io {
    return perform io()
  }
}
let holder: dyn R = Holder()
let h = spawn holder.go()
h.join()
"#,
        &mut ids,
    )
    .expect("parse required dyn trait spawn fixture");
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let spawn = top_level_spawn_ids(&program)[0];
    let declaration_key = mora::typeck::rules::traits::MethodEffectKey::trait_default("R", "go");
    assert!(
        output.results.method_effect_row(&declaration_key).is_some(),
        "the required method declaration row must be registered before fail-closed lowering"
    );

    let mut typed = TypedHirProgram::elaborate(program, output.results)
        .expect("required dyn trait spawn fixture must elaborate");
    mora::test_support::clear_lowering_method_effect_row(&mut typed, declaration_key);
    let error = lower_typed(&typed, typed.results())
        .expect_err("the required dyn method declaration row must be required");
    assert_internal_conclusion_error(&error, "method_effect_rows", spawn);
}

#[test]
fn diamond_supertrait_default_spawn_uses_shared_parent_key() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(
        r#"
trait Parent {
  fn go(self) -> int io {
    return len([])
  }
}
trait Left: Parent {
}
trait Right: Parent {
}
struct Holder {
}
impl Left for Holder {
}
impl Right for Holder {
}
let holder = Holder()
let h = spawn holder.go()
h.join()
"#,
        &mut ids,
    )
    .expect("parse diamond-supertrait default spawn fixture");
    let output = mora::typeck::hir_hm::infer_program(&program);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let spawn = top_level_spawn_ids(&program)[0];
    let parent_key = mora::typeck::rules::traits::MethodEffectKey::trait_default("Parent", "go");
    assert_eq!(
        output
            .results
            .method_resolution(spawn)
            .and_then(|resolution| resolution.method_effect_key.clone()),
        Some(parent_key.clone()),
        "diamond paths must select the one shared Parent default identity"
    );
    assert_eq!(
        output
            .results
            .method_effect_row(&parent_key)
            .map(|row| row.labels()),
        Some(vec!["io"])
    );

    let typed = TypedHirProgram::elaborate(program, output.results)
        .expect("diamond-supertrait default spawn fixture must elaborate");
    let control =
        lower_typed(&typed, typed.results()).expect("diamond-supertrait default spawn must lower");
    verify_program(&control).expect("diamond-supertrait default spawn ControlProgram must verify");
    let mut runtime = mora::test_support::pipeline::runtime();
    let (value, _) = execute_program(Arc::new(control), &mut runtime)
        .expect("diamond-supertrait default spawn must run");
    assert_eq!(format!("{value:?}"), "Int(0)");
}

#[test]
fn lowering_preserves_typeck_symbol_ids_into_control_program() {
    let src = r#"
struct Counter {
  val: int
}
impl Counter {
  fn inc(self) -> int {
    return self.val + 1
  }
}
let c = Counter(val = 41)
let out = c.inc()
"#;
    let compiled = mora::pipeline::compile_source(src, None, mora::pipeline::OptLevel::None)
        .expect("compile");
    let typeck_syms = compiled.typed_hir.results().symbols();
    let control_syms = &compiled.control.symbols;
    for name in ["Counter", "val", "inc", "c", "out"] {
        let tid = typeck_syms
            .lookup(name)
            .unwrap_or_else(|| panic!("typeck missing symbol {name}"));
        let cid = control_syms
            .lookup(name)
            .unwrap_or_else(|| panic!("control program missing symbol {name}"));
        assert_eq!(tid, cid, "SymbolId drifted across lowering for {name}");
    }
}
