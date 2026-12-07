//! Contract tests for the neutral typed-result boundary and its real producers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use mora::common::ids::NodeIdRef;
use mora::common::results::{
    CastKind, ConstantValue, MethodOwner, ProducerEvidence, TypeckResults,
};
use mora::common::types::{DimExpr, EffectRow, ShapeType, Type};
use mora::common::{DType, Device, Literal, Span};
use mora::hir::{
    ExpansionFrame, ExpansionTable, HirCallee, HirExpr, HirExprKind, HirImplMethod, HirParam,
    HirProgram, HirSpan, HirStmt, HirStmtKind, HirStructField, HirTraitMethod, MacroScopeSet,
    NodeIdGen, TypedHirProgram, expression_count, expression_nodes,
};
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

fn simple_program() -> HirProgram {
    let mut ids = NodeIdGen::new();
    let left = int_lit(&mut ids, 1);
    let right = int_lit(&mut ids, 2);
    let sum = expr(
        &mut ids,
        HirExprKind::Binary {
            left: Box::new(left),
            op: mora::common::BinaryOp::Add,
            right: Box::new(right),
        },
    );
    HirProgram::new(vec![let_stmt(&mut ids, "x", sum)])
}

fn production_sources() -> String {
    [
        "src/typeck/hir_hm/env.rs",
        "src/typeck/hir_hm/method_dispatch.rs",
        "src/typeck/hir_hm/stmt.rs",
        "src/typeck/elaborate.rs",
    ]
    .into_iter()
    .map(|path| {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
            .unwrap_or_else(|error| panic!("read {path}: {error}"))
    })
    .collect::<Vec<_>>()
    .join("\n")
}

#[test]
fn producer_census_covers_every_table_with_real_callsite_evidence() {
    let results = TypeckResults::new();
    let census = results.producer_census();
    let expected: BTreeSet<&str> = [
        "expr_types",
        "bindings",
        "fn_return_types",
        "method_return_types",
        "expr_effects",
        "method_effect_rows",
        "method_resolutions",
        "trait_resolutions",
        "cast_conclusions",
        "constant_conclusions",
        "tensor_witnesses",
        "macro_provenance",
        "module_exports",
        "struct_defs",
        "enum_defs",
        "compiled_kernels",
    ]
    .into_iter()
    .collect();
    assert_eq!(census.keys().copied().collect::<BTreeSet<_>>(), expected);

    let sources = production_sources();
    for (table, evidence) in census {
        let _: ProducerEvidence = evidence;
        assert!(!evidence.producer.is_empty(), "{table} has no producer");
        assert!(evidence.callsites > 0, "{table} has no producer callsite");
        assert!(
            sources.contains(evidence.callsite),
            "{table} callsite {} is missing",
            evidence.callsite
        );
    }
}

fn collect_common_sources(directory: &Path, output: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("read common source directory") {
        let entry = entry.expect("common source entry");
        let path = entry.path();
        if path.is_dir() {
            collect_common_sources(&path, output);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            output.push(path);
        }
    }
}

#[test]
fn common_results_are_neutral_and_hir_only_reexports_the_contract() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    collect_common_sources(&root.join("src/common"), &mut sources);
    assert!(!sources.is_empty());
    for path in sources {
        let source = std::fs::read_to_string(&path).expect("read common source");
        for line in source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
        {
            assert!(
                !line.contains("crate::hir"),
                "{} depends on hir",
                path.display()
            );
            assert!(
                !line.contains("crate::typeck"),
                "{} depends on typeck",
                path.display()
            );
        }
    }

    let ids = std::fs::read_to_string(root.join("src/common/ids.rs")).expect("read common ids");
    let results =
        std::fs::read_to_string(root.join("src/common/results.rs")).expect("read results");
    let hir_results =
        std::fs::read_to_string(root.join("src/hir/results.rs")).expect("read hir results");
    assert!(ids.contains("pub struct NodeIdRef"));
    assert!(results.contains("pub struct TypeckResults"));
    assert!(hir_results.contains("pub use crate::common::results::TypeckResults"));
}

fn param(name: &str, ty: Option<Type>) -> HirParam {
    HirParam {
        name: name.to_string(),
        type_hint: ty.map(mora::common::types::TypeHint),
        default: None,
    }
}

fn method_call(ids: &mut NodeIdGen, receiver: HirExpr, method: &str) -> HirExpr {
    expr(
        ids,
        HirExprKind::MethodCall {
            receiver: Box::new(receiver),
            method: method.to_string(),
            args: Vec::new(),
            named_args: Vec::new(),
        },
    )
}

fn contract_program() -> (HirProgram, BTreeMap<&'static str, NodeIdRef>) {
    let mut ids = NodeIdGen::new();
    let mut nodes = BTreeMap::new();
    let mut statements = Vec::new();

    statements.push(stmt(
        &mut ids,
        HirStmtKind::StructDef {
            name: "Point".to_string(),
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            fields: vec![HirStructField {
                name: "x".to_string(),
                type_hint: mora::common::types::TypeHint(Type::Int),
                default: None,
                tags: Vec::new(),
            }],
        },
    ));
    statements.push(stmt(
        &mut ids,
        HirStmtKind::EnumDef {
            name: "Color".to_string(),
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            variants: vec![mora::hir::HirEnumVariant {
                name: "Red".to_string(),
                payload_types: Vec::new(),
            }],
        },
    ));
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
                return_type: Some(mora::common::types::TypeHint(Type::String)),
                effect_annotation: None,
                default_body: None,
                has_self: true,
            }],
        },
    ));

    let self_value = variable(&mut ids, "self");
    let field = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(self_value),
            field: "x".to_string(),
        },
    );
    let get_body = stmt(&mut ids, HirStmtKind::Return(Some(field)));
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
                return_type: Some(mora::common::types::TypeHint(Type::Int)),
                effect_annotation: None,
                body: Box::new(get_body),
                has_self: true,
            }],
        },
    ));

    let description = string_lit(&mut ids, "point");
    let describe_body = stmt(&mut ids, HirStmtKind::Return(Some(description)));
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
                return_type: Some(mora::common::types::TypeHint(Type::String)),
                effect_annotation: None,
                body: Box::new(describe_body),
                has_self: true,
            }],
        },
    ));

    let add_left = variable(&mut ids, "x");
    let add_right = int_lit(&mut ids, 1);
    let add_value = expr(
        &mut ids,
        HirExprKind::Binary {
            left: Box::new(add_left),
            op: mora::common::BinaryOp::Add,
            right: Box::new(add_right),
        },
    );
    let add_body = stmt(&mut ids, HirStmtKind::Return(Some(add_value)));
    let add = stmt(
        &mut ids,
        HirStmtKind::FnDef {
            name: "add_one".to_string(),
            type_params: Vec::new(),
            param_kinds: Vec::new(),
            params: vec![param("x", Some(Type::Int))],
            return_type: Some(mora::common::types::TypeHint(Type::Int)),
            effect_annotation: None,
            body: Box::new(add_body),
        },
    );
    nodes.insert("fn", add.id());
    statements.push(add);

    let sleep_arg = int_lit(&mut ids, 1);
    let sleep = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("sleep".to_string()),
            args: vec![sleep_arg],
            named_args: Vec::new(),
        },
    );
    nodes.insert("effect", sleep.id());
    let sleep_stmt = stmt(&mut ids, HirStmtKind::Expr(sleep));
    let pause_body = stmt(&mut ids, HirStmtKind::Block(vec![sleep_stmt]));
    statements.push(stmt(
        &mut ids,
        HirStmtKind::FnDef {
            name: "pause".to_string(),
            type_params: Vec::new(),
            param_kinds: Vec::new(),
            params: Vec::new(),
            return_type: Some(mora::common::types::TypeHint(Type::Nil)),
            effect_annotation: None,
            body: Box::new(pause_body),
        },
    ));

    let kernel = stmt(
        &mut ids,
        HirStmtKind::KernelDef {
            name: "empty_kernel".to_string(),
            params: Vec::new(),
            shared: Vec::new(),
            body: Vec::new(),
        },
    );
    nodes.insert("kernel", kernel.id());
    statements.push(kernel);

    let mut expansions = ExpansionTable::default();
    let expansion = expansions.push(ExpansionFrame {
        call_site: Span::new(1, 0),
        def_site: Span::new(2, 0),
        macro_name: "origin".to_string(),
        parent: None,
    });
    let constant = HirExpr::new(
        ids.alloc(),
        HirSpan::expanded(Span::new(3, 0), expansion),
        MacroScopeSet::empty(),
        HirExprKind::Literal(Literal::Int(42, Span::new(3, 0))),
    );
    nodes.insert("constant", constant.id());
    let exported = let_stmt(&mut ids, "answer", constant);
    nodes.insert("binding", exported.id());
    let export = stmt(
        &mut ids,
        HirStmtKind::Export {
            names: vec!["answer".to_string()],
            decl: Box::new(exported),
        },
    );
    nodes.insert("export", export.id());
    statements.push(export);

    let point_x = int_lit(&mut ids, 1);
    let point = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("Point".to_string()),
            args: Vec::new(),
            named_args: vec![("x".to_string(), point_x)],
        },
    );
    statements.push(let_stmt(&mut ids, "p", point));

    let get_receiver = variable(&mut ids, "p");
    let get_call = method_call(&mut ids, get_receiver, "get");
    nodes.insert("method", get_call.id());
    statements.push(let_stmt(&mut ids, "g", get_call));

    let describe_receiver = variable(&mut ids, "p");
    let describe_call = method_call(&mut ids, describe_receiver, "describe");
    nodes.insert("trait", describe_call.id());
    statements.push(let_stmt(&mut ids, "d", describe_call));

    let cast_receiver = expr(
        &mut ids,
        HirExprKind::Literal(Literal::Float(1.9, Span::new(0, 0))),
    );
    let cast = expr(
        &mut ids,
        HirExprKind::MethodCall {
            receiver: Box::new(cast_receiver),
            method: "to_int".to_string(),
            args: Vec::new(),
            named_args: Vec::new(),
        },
    );
    nodes.insert("cast", cast.id());
    statements.push(let_stmt(&mut ids, "truncated", cast));

    let tensor_dim = int_lit(&mut ids, 2);
    let tensor_shape = expr(&mut ids, HirExprKind::List(vec![tensor_dim]));
    let tensor_dtype = string_lit(&mut ids, "f32");
    let tensor_device = string_lit(&mut ids, "cpu");
    let tensor = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("Tensor::zeros".to_string()),
            args: vec![tensor_shape, tensor_dtype, tensor_device],
            named_args: Vec::new(),
        },
    );
    nodes.insert("tensor", tensor.id());
    statements.push(let_stmt(&mut ids, "t", tensor));

    let mut program = HirProgram::new(statements);
    program.expansions = expansions;
    (program, nodes)
}

#[test]
fn real_producers_populate_every_required_conclusion_table() {
    let (program, nodes) = contract_program();
    let typed = elaborate(program, None).expect("contract program must elaborate");
    let results = typed.results();

    assert_eq!(results.expr_type(nodes["constant"]), Some(&Type::Int));
    assert_eq!(results.binding(nodes["binding"]), Some(&Type::Int));
    assert_eq!(results.fn_return_type("add_one"), Some(&Type::Int));
    assert_eq!(
        results.method_return_type(&mora::common::results::MethodReturnKey {
            target: "Point".to_string(),
            method: "get".to_string(),
            trait_name: None,
        }),
        Some(&Type::Int)
    );
    assert_eq!(
        results.expr_effect(nodes["effect"]),
        Some(&EffectRow::Cons(
            mora::common::types::ambient::ASYNC_LABEL.to_string(),
            Box::new(EffectRow::Empty)
        ))
    );
    assert!(
        results
            .method_effect_row(&(String::new(), "Point".to_string(), "get".to_string()))
            .is_some()
    );
    let method = results
        .method_resolution(nodes["method"])
        .expect("inherent method resolution");
    assert_eq!(method.owner, MethodOwner::Inherent);
    assert_eq!(method.method, "get");
    let trait_resolution = results
        .trait_resolution(nodes["trait"])
        .expect("trait resolution evidence");
    assert_eq!(trait_resolution.trait_name, "Describe");
    assert_eq!(trait_resolution.method, "describe");

    let cast = results
        .cast_conclusion(nodes["cast"])
        .expect("cast conclusion");
    assert_eq!(cast.kind, CastKind::ToInt);
    assert_eq!(cast.source, Type::Float);
    assert_eq!(cast.target, Type::Int);
    let constant = results
        .constant_conclusion(nodes["constant"])
        .expect("constant conclusion");
    assert_eq!(constant.value, ConstantValue::Int(42));
    assert_eq!(constant.ty, Type::Int);
    let tensor = results
        .tensor_witness(nodes["tensor"])
        .expect("tensor witness");
    assert_eq!(tensor.dtype, Type::Scalar(DType::F32));
    assert_eq!(tensor.shape, ShapeType::Ranked(vec![DimExpr::Known(2)]));
    assert_eq!(
        tensor.device,
        mora::common::types::DeviceType::Concrete(Device::Cpu)
    );
    let provenance = results
        .macro_provenance(nodes["constant"])
        .expect("macro provenance");
    assert_eq!(provenance.macro_name, "origin");
    let export = results
        .module_export(nodes["export"])
        .expect("module export conclusion");
    assert_eq!(export.names, vec!["answer".to_string()]);

    assert!(results.struct_defs.get("Point").is_some());
    assert!(results.enum_defs.get("Color").is_some());
    assert_eq!(
        results
            .compiled_kernel(nodes["kernel"])
            .map(|kernel| kernel.name.as_str()),
        Some("empty_kernel")
    );
    assert!(
        results
            .producer_census()
            .values()
            .all(|evidence| evidence.callsites > 0)
    );
}

#[test]
fn hir_transition_aliases_refer_to_the_common_contract() {
    let typed = elaborate(simple_program(), None).expect("simple program");
    let common: &mora::common::results::TypeckResults = typed.results();
    let transition: &mora::hir::results::TypeckResults = common;
    assert_eq!(transition.expr_type_count(), common.expr_type_count());
    let _: NodeIdRef = expression_nodes(typed.program())[0].0;
}

#[test]
fn every_typed_expression_has_a_result_and_missing_conclusions_fail_closed() {
    let typed = elaborate(simple_program(), None).expect("simple program must elaborate");
    let results = typed.results();
    assert_eq!(results.expr_type_count(), expression_count(typed.program()));
    for (id, _) in expression_nodes(typed.program()) {
        assert_eq!(results.expr_type(id), Some(&Type::Int), "node {id:?}");
    }

    let program = simple_program();
    let expected_missing = expression_count(&program);
    let error = TypedHirProgram::elaborate(program, TypeckResults::new())
        .expect_err("missing expression conclusions must fail closed");
    assert_eq!(error.missing_types().len(), expected_missing);
}
