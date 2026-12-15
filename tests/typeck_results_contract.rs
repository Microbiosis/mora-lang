//! Contract tests for the neutral typed-result boundary and its real producers.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use mora::common::json::JsonValue;
use mora::common::results::{
    CastKind, ConstantValue, MethodOwner, MethodReturnKey, ProducerEvidence, TraitDispatchSurface,
    TypeckResults,
};
use mora::common::span::SourceSpan;
use mora::common::types::{DimExpr, EffectRow, ShapeType, Type, TypeVarId};
use mora::common::{DType, Device, Literal, Span};
use mora::hir::id::NodeIdRef;
use mora::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use mora::hir::{
    ExpansionFrame, ExpansionTable, HirCallee, HirExpr, HirExprKind, HirImplMethod, HirParam,
    HirProgram, HirSpan, HirStmt, HirStmtKind, HirStructField, HirTraitMethod, MacroScopeSet,
    NodeIdGen, TypedHirProgram, expression_count, expression_nodes,
};
use mora::lsp::providers::completion_v3;
use mora::lsp::server::DocumentState;
use mora::typeck::core::check_program;
use mora::typeck::elaborate::{analyze_for_lsp, elaborate};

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
            mutable: false,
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

fn source_span(source: u32, start: usize, end: usize) -> SourceSpan {
    SourceSpan::new(mora::common::ids::SourceId::new(source), start, end)
}

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read_source(relative: &str) -> String {
    std::fs::read_to_string(repo_root().join(relative))
        .unwrap_or_else(|error| panic!("read {relative}: {error}"))
}

fn collect_rust_sources(directory: &Path, output: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("read source directory") {
        let entry = entry.expect("source entry");
        let path = entry.path();
        if path.is_dir() {
            collect_rust_sources(&path, output);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            output.push(path);
        }
    }
}

fn row_labels(row: &EffectRow) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut current = row;
    loop {
        match current {
            EffectRow::Empty => break,
            EffectRow::Var(name) => {
                out.insert(format!("?{name}"));
                break;
            }
            EffectRow::Cons(head, tail) => {
                out.insert(head.clone());
                current = tail;
            }
        }
    }
    out
}

const EXPECTED_TABLES: [&str; 17] = [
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
    "tensor_lowering_plans",
    "macro_provenance",
    "module_exports",
    "struct_defs",
    "enum_defs",
    "compiled_kernels",
];

#[test]
fn producer_census_covers_every_table_with_real_callsite_evidence() {
    let results: TypeckResults<NodeIdRef> = TypeckResults::new();
    let census = results.producer_census();
    let expected: BTreeSet<&str> = EXPECTED_TABLES.into_iter().collect();
    assert_eq!(census.keys().copied().collect::<BTreeSet<_>>(), expected);

    for (table, evidence) in census {
        let _: ProducerEvidence = evidence;
        assert!(!evidence.producer.is_empty(), "{table} has no producer");
        assert!(evidence.callsites > 0, "{table} has no producer callsite");
        let source = read_source(evidence.source);
        let occurrences = source.matches(evidence.callsite).count();
        assert_eq!(
            occurrences, evidence.callsites,
            "{table} callsite {} occurs {occurrences} times in {}, census declares {}",
            evidence.callsite, evidence.source, evidence.callsites
        );
    }
}

/// Guard: the table declaration and the census must come from one declaration.
///
/// The typeck_result_tables macro generates both the container fields and
/// PRODUCER_CENSUS, so "a table without a census entry" is structurally impossible.
/// This guard additionally pins the macro-declared field names against the census
/// keys and forbids a hand-written container declaration outside the macro.
#[test]
fn census_is_derived_from_the_table_declaration_and_cannot_drift() {
    let source = read_source("src/common/results.rs");
    assert!(
        source.contains("typeck_result_tables!"),
        "tables and census must be derived from one macro declaration"
    );

    let invocation = source
        .split_once("typeck_result_tables! {")
        .expect("macro invocation")
        .1;
    let lines: Vec<&str> = invocation.lines().collect();
    let mut declared: BTreeSet<&str> = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        if !line.contains("=> (") || !line.trim_end().ends_with(");") {
            continue;
        }
        let Some(header) = lines[..index]
            .iter()
            .rev()
            .find(|candidate| !candidate.trim().is_empty())
        else {
            continue;
        };
        let Some((field, _)) = header.split_once(':') else {
            continue;
        };
        let field = field.trim();
        if field
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !field.is_empty()
        {
            declared.insert(field);
        }
    }

    let results: TypeckResults<NodeIdRef> = TypeckResults::new();
    let census: BTreeSet<&str> = results.producer_census().keys().copied().collect();
    assert_eq!(
        declared, census,
        "every declared table needs a census entry and vice versa"
    );

    let before_macro = source
        .split_once("macro_rules! typeck_result_tables {")
        .expect("macro definition")
        .0;
    assert!(
        !before_macro.contains("pub struct TypeckResults"),
        "container fields may only be declared inside the macro"
    );
}

#[test]
fn common_results_are_neutral_and_hir_only_specializes_the_contract() {
    let mut sources = Vec::new();
    collect_rust_sources(&repo_root().join("src/common"), &mut sources);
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

    let ids = read_source("src/common/ids.rs");
    let results = read_source("src/common/results.rs");
    let hir_ids = read_source("src/hir/id.rs");
    let hir_results = read_source("src/hir/results.rs");
    assert!(
        !ids.contains("NodeIdRef"),
        "common must not define or mint a node identity handle"
    );
    assert!(results.contains("pub struct TypeckResults<K: Eq + Hash>"));
    assert!(hir_ids.contains("pub struct NodeIdRef"));
    assert!(hir_results.contains("pub type TypeckResults ="));
}

/// I-7: the handle constructor may only exist inside hir.
#[test]
fn node_id_ref_handle_is_not_forgeable_outside_hir() {
    let mut sources = Vec::new();
    collect_rust_sources(&repo_root().join("src"), &mut sources);
    assert!(!sources.is_empty());
    let mut checked = 0usize;
    for path in sources {
        let relative = path
            .strip_prefix(repo_root())
            .expect("source under repo root");
        if relative.starts_with(Path::new("src/hir")) {
            continue;
        }
        checked += 1;
        let source = std::fs::read_to_string(&path).expect("read source");
        for line in source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
        {
            assert!(
                !line.contains("NodeIdRef::from_nonzero"),
                "{} must not mint a node identity handle",
                relative.display()
            );
            assert!(
                !line.contains("NodeIdRef(NonZeroU32")
                    && !line.contains("NodeIdRef(std::num::NonZeroU32"),
                "{} must not construct a node identity handle",
                relative.display()
            );
        }
    }
    assert!(checked > 0, "must actually scan modules outside hir");

    let hir_ids = read_source("src/hir/id.rs");
    assert!(
        hir_ids.contains("\n    fn from_nonzero("),
        "the constructor must stay module-private"
    );
    assert!(
        !hir_ids.contains("pub fn from_nonzero") && !hir_ids.contains("pub(crate) fn from_nonzero"),
        "the constructor must not be visible outside hir::id"
    );
}

fn param(name: &str, ty: Option<Type>) -> HirParam {
    HirParam {
        name: name.to_string(),
        type_hint: ty.map(mora::common::types::TypeHint),
        default: None,
        span: HirSpan::new(Span::new(0, 0)),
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

fn effect_row(labels: &[&str]) -> EffectRow {
    let mut row = EffectRow::Empty;
    for label in labels.iter().rev() {
        row = EffectRow::Cons((*label).to_string(), Box::new(row));
    }
    row
}

fn fn_def(
    ids: &mut NodeIdGen,
    name: &str,
    params: Vec<HirParam>,
    return_type: Option<Type>,
    body: HirStmt,
) -> HirStmt {
    fn_def_with_effect(ids, name, params, return_type, None, body)
}

fn fn_def_with_effect(
    ids: &mut NodeIdGen,
    name: &str,
    params: Vec<HirParam>,
    return_type: Option<Type>,
    effect_annotation: Option<EffectRow>,
    body: HirStmt,
) -> HirStmt {
    stmt(
        ids,
        HirStmtKind::FnDef {
            name: name.to_string(),
            type_params: Vec::new(),
            param_kinds: Vec::new(),
            params,
            return_type: return_type.map(mora::common::types::TypeHint),
            effect_annotation,
            body: Box::new(body),
        },
    )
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
                type_hint: mora::common::types::TypeHint(Type::Int),
                default: None,
                tags: Vec::new(),
            }],
        },
    )
}

fn named_type(name: &str) -> Type {
    Type::Concrete {
        name: name.to_string(),
        generics: Vec::new(),
        traits: Vec::new(),
    }
}

fn perform(ids: &mut NodeIdGen, effect: &str) -> HirExpr {
    expr(
        ids,
        HirExprKind::Perform {
            effect: effect.to_string(),
            args: Vec::new(),
        },
    )
}

fn contract_program() -> (HirProgram, BTreeMap<&'static str, NodeIdRef>) {
    let mut ids = NodeIdGen::new();
    let mut nodes = BTreeMap::new();
    let mut statements = Vec::new();

    statements.push(point_struct(&mut ids));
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
    let add = fn_def(
        &mut ids,
        "add_one",
        vec![param("x", Some(Type::Int))],
        Some(Type::Int),
        add_body,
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
    statements.push(fn_def_with_effect(
        &mut ids,
        "pause",
        Vec::new(),
        Some(Type::Nil),
        Some(effect_row(&["async"])),
        pause_body,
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
        call_site: source_span(5, 12, 20),
        def_site: source_span(9, 40, 51),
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
        HirStmtKind::Public {
            names: vec!["answer".to_string()],
            decl: Box::new(exported),
        },
    );
    nodes.insert("pub", export.id());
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
        results.method_return_type(&MethodReturnKey {
            target: "Point".to_string(),
            method: "get".to_string(),
            trait_name: None,
            impl_key: "<>::point<>".to_string(),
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
    assert!(results.has_method_effect_row(None, "Point", "get"));
    let method = results
        .method_resolution(nodes["method"])
        .expect("inherent method resolution");
    assert_eq!(method.owner, MethodOwner::Inherent);
    assert_eq!(results.resolve_symbol(method.method), "get");
    let trait_resolution = results
        .trait_resolution(nodes["trait"])
        .expect("trait resolution evidence");
    assert_eq!(
        results.resolve_symbol(trait_resolution.trait_name),
        "Describe"
    );
    assert_eq!(results.resolve_symbol(trait_resolution.method), "describe");
    assert_eq!(trait_resolution.surface, TraitDispatchSurface::Concrete);

    let cast_resolution = results
        .method_resolution(nodes["cast"])
        .expect("builtin cast method resolution");
    assert!(cast_resolution.has_builtin_signature);
    let cast = results
        .cast_conclusion(nodes["cast"])
        .expect("cast conclusion");
    assert_eq!(cast.kind, CastKind::ToInt);
    assert_eq!(results.resolve_type(cast.source), &Type::Float);
    assert_eq!(results.resolve_type(cast.target), &Type::Int);
    let constant = results
        .constant_conclusion(nodes["constant"])
        .expect("constant conclusion");
    assert_eq!(constant.value, ConstantValue::Int(42));
    assert_eq!(results.resolve_type(constant.ty), &Type::Int);
    let tensor = results
        .tensor_witness(nodes["tensor"])
        .expect("tensor witness");
    assert_eq!(
        results.resolve_type(tensor.dtype),
        &Type::Scalar(DType::F32)
    );
    assert_eq!(
        results.resolve_shape(tensor.shape),
        &ShapeType::Ranked(vec![DimExpr::Known(2)])
    );
    assert_eq!(
        results.resolve_device(tensor.device),
        &mora::common::types::DeviceType::Concrete(Device::Cpu)
    );
    let tensor_plan = results
        .tensor_lowering_plan(nodes["tensor"])
        .expect("tensor lowering plan");
    assert_eq!(&tensor_plan.result, tensor);
    assert_eq!(
        tensor_plan.operation,
        mora::common::results::TensorLoweringOperation::Value
    );
    assert!(tensor_plan.operands.is_none());
    let export = results
        .module_export(nodes["pub"])
        .expect("module export conclusion");
    let export_names: Vec<&str> = export
        .names
        .iter()
        .map(|&sym| results.resolve_symbol(sym))
        .collect();
    assert_eq!(export_names, vec!["answer"]);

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

/// I-4: neutral macro provenance must carry a real source identity and byte range.
#[test]
fn macro_provenance_carries_source_aware_spans() {
    let (program, nodes) = contract_program();
    let typed = elaborate(program, None).expect("contract program must elaborate");
    let provenance = typed
        .results()
        .macro_provenance(nodes["constant"])
        .expect("macro provenance");
    assert_eq!(provenance.macro_name, "origin");
    assert_eq!(provenance.call_site, source_span(5, 12, 20));
    assert_eq!(provenance.def_site, source_span(9, 40, 51));
    assert_eq!(provenance.call_site.source_id().get(), 5);
    assert_eq!(provenance.call_site.start(), 12);
    assert_eq!(provenance.call_site.end(), 20);
    assert_eq!(provenance.def_site.source_id().get(), 9);
    assert_eq!(provenance.def_site.start(), 40);
    assert_eq!(provenance.def_site.end(), 51);
}

/// I-1: return conclusions must apply the final substitution and stay usable.
///
/// Undeclared returns plus deferred numeric constraints: at record time the return
/// is still a metavariable and only becomes concrete after the numeric flush.
#[test]
fn return_conclusions_apply_the_final_substitution_and_stay_usable() {
    let mut ids = NodeIdGen::new();
    let mut statements = vec![point_struct(&mut ids)];

    let left = variable(&mut ids, "k");
    let right = int_lit(&mut ids, 2);
    let product = expr(
        &mut ids,
        HirExprKind::Binary {
            left: Box::new(left),
            op: mora::common::BinaryOp::Mul,
            right: Box::new(right),
        },
    );
    let bind_product = stmt(
        &mut ids,
        HirStmtKind::Let {
            mutable: false,
            name: "x".to_string(),
            type_hint: None,
            value: Some(product),
            init_body: None,
        },
    );
    let constrained_k = variable(&mut ids, "k");
    let constrain_k = stmt(
        &mut ids,
        HirStmtKind::Let {
            mutable: false,
            name: "n".to_string(),
            type_hint: Some(mora::common::types::TypeHint(Type::Int)),
            value: Some(constrained_k),
            init_body: None,
        },
    );
    let constrained_product = variable(&mut ids, "x");
    let constrain_product = stmt(
        &mut ids,
        HirStmtKind::Let {
            mutable: false,
            name: "y".to_string(),
            type_hint: Some(mora::common::types::TypeHint(Type::Int)),
            value: Some(constrained_product),
            init_body: None,
        },
    );
    let returned = variable(&mut ids, "x");
    let return_product = stmt(&mut ids, HirStmtKind::Return(Some(returned)));
    let body = stmt(
        &mut ids,
        HirStmtKind::Block(vec![
            bind_product,
            constrain_k,
            constrain_product,
            return_product,
        ]),
    );
    statements.push(fn_def(
        &mut ids,
        "scaled",
        vec![param("k", None)],
        None,
        body,
    ));

    let self_value = variable(&mut ids, "self");
    let field = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(self_value),
            field: "x".to_string(),
        },
    );
    let factor = variable(&mut ids, "k");
    let scaled = expr(
        &mut ids,
        HirExprKind::Binary {
            left: Box::new(field),
            op: mora::common::BinaryOp::Mul,
            right: Box::new(factor),
        },
    );
    let method_body = stmt(&mut ids, HirStmtKind::Return(Some(scaled)));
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
                name: "times".to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None), param("k", None)],
                return_type: None,
                effect_annotation: None,
                body: Box::new(method_body),
                has_self: true,
            }],
        },
    ));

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
    let receiver = variable(&mut ids, "p");
    let argument = int_lit(&mut ids, 3);
    let call = expr(
        &mut ids,
        HirExprKind::MethodCall {
            receiver: Box::new(receiver),
            method: "times".to_string(),
            args: vec![argument],
            named_args: Vec::new(),
        },
    );
    statements.push(let_stmt(&mut ids, "s", call));

    let program = HirProgram::new(statements);
    let typed = elaborate(program, None).expect("numeric program must elaborate");
    let results = typed.results();

    assert_eq!(
        results.fn_return_type("scaled"),
        Some(&Type::Int),
        "the deferred numeric return must survive final substitution as a concrete type"
    );
    assert_eq!(
        results.method_return_type(&MethodReturnKey {
            target: "Point".to_string(),
            method: "times".to_string(),
            trait_name: None,
            impl_key: "<>::point<>".to_string(),
        }),
        Some(&Type::Int),
        "the deferred numeric method return must survive final substitution as a concrete type"
    );
    for (name, ty) in results.fn_return_types() {
        assert!(
            !matches!(
                ty,
                Type::Any | Type::Unknown | Type::Error | Type::TypeVar(TypeVarId::Meta(_))
            ),
            "fn_return_types must not expose unresolved or recovery conclusions: {name} -> {ty:?}"
        );
    }
}

/// I-1 Round 2: usability is recursive and is applied after final substitution.
#[test]
fn return_contract_filter_rejects_nested_recovery_and_metavariables() {
    let mut ids = NodeIdGen::new();
    let cases = [
        ("any_fn", Type::List(Box::new(Type::Any))),
        (
            "meta_fn",
            Type::Tuple(vec![
                Box::new(Type::Int),
                Box::new(Type::TypeVar(TypeVarId::Meta(77))),
            ]),
        ),
    ];
    let mut statements = Vec::new();
    for (name, ty) in cases {
        let body = stmt(&mut ids, HirStmtKind::Block(Vec::new()));
        statements.push(fn_def(&mut ids, name, Vec::new(), Some(ty), body));
    }

    let mut statements = statements;
    statements.push(point_struct(&mut ids));
    let method_body = stmt(&mut ids, HirStmtKind::Block(Vec::new()));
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
                name: "nested".to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None)],
                return_type: Some(mora::common::types::TypeHint(Type::Result_(
                    Box::new(Type::Int),
                    Box::new(Type::Unknown),
                ))),
                effect_annotation: None,
                body: Box::new(method_body),
                has_self: true,
            }],
        },
    ));

    let output = check_program(&HirProgram::new(statements));
    for name in ["any_fn", "meta_fn"] {
        assert!(
            output.results.fn_return_type(name).is_none(),
            "nested recovery/open conclusions must be filtered: {name}"
        );
    }
    assert!(
        output
            .results
            .method_return_type(&MethodReturnKey {
                target: "Point".to_string(),
                method: "nested".to_string(),
                trait_name: None,
                impl_key: "<>::point<>".to_string(),
            })
            .is_none(),
        "nested method recovery/open conclusions must be filtered"
    );
}

/// I-2: per-node effect conclusions must agree with the function and method rows.
#[test]
fn expr_effects_agree_with_function_and_method_effect_rows() {
    let mut ids = NodeIdGen::new();
    let mut statements = vec![point_struct(&mut ids)];

    let sleep_arg = int_lit(&mut ids, 1);
    let sleep = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("sleep".to_string()),
            args: vec![sleep_arg],
            named_args: Vec::new(),
        },
    );
    let sleep_stmt = stmt(&mut ids, HirStmtKind::Expr(sleep));
    let inner_body = stmt(&mut ids, HirStmtKind::Block(vec![sleep_stmt]));
    statements.push(fn_def_with_effect(
        &mut ids,
        "pause",
        Vec::new(),
        Some(Type::Nil),
        Some(effect_row(&["async"])),
        inner_body,
    ));

    let forwarded = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("pause".to_string()),
            args: Vec::new(),
            named_args: Vec::new(),
        },
    );
    let forwarded_stmt = stmt(&mut ids, HirStmtKind::Expr(forwarded));
    let method_body = stmt(&mut ids, HirStmtKind::Block(vec![forwarded_stmt]));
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
                name: "rest".to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None)],
                return_type: Some(mora::common::types::TypeHint(Type::Nil)),
                effect_annotation: Some(effect_row(&["async"])),
                body: Box::new(method_body),
                has_self: true,
            }],
        },
    ));

    let program = HirProgram::new(statements);
    let output = check_program(&program);
    let results = &output.results;

    let body_labels = |body: &HirStmt| -> BTreeSet<String> {
        let mut stack: Vec<HirChildRef<'_>> = vec![HirChildRef::Stmt(body)];
        let mut buffer: Vec<HirChildRef<'_>> = Vec::new();
        let mut labels = BTreeSet::new();
        while let Some(node) = stack.pop() {
            buffer.clear();
            match node {
                HirChildRef::Expr(inner) => {
                    if let Some(row) = results.expr_effect(inner.id()) {
                        labels.extend(row_labels(row));
                    }
                    children_of_expr(inner, &mut buffer);
                }
                HirChildRef::Stmt(inner) => children_of_stmt(inner, &mut buffer),
            }
            for child in buffer.drain(..) {
                stack.push(child);
            }
        }
        labels
    };

    for statement in &program.stmts {
        match &statement.kind {
            HirStmtKind::FnDef { name, body, .. } => {
                let expected = output
                    .fn_effect_row(name)
                    .cloned()
                    .unwrap_or(EffectRow::Empty);
                assert_eq!(
                    body_labels(body),
                    row_labels(&expected),
                    "per-node rows must agree with the function row for {name}"
                );
            }
            HirStmtKind::ImplDef {
                trait_name,
                target_type,
                methods,
                ..
            } => {
                for method in methods {
                    let expected = output
                        .method_effect_rows()
                        .find_map(|(key, row)| match key {
                            mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                                if key.trait_name == trait_name.clone().unwrap_or_default()
                                    && key.target_type == *target_type
                                    && key.method == method.name =>
                            {
                                Some(row.clone())
                            }
                            _ => None,
                        })
                        .unwrap_or(EffectRow::Empty);
                    assert_eq!(
                        body_labels(&method.body),
                        row_labels(&expected),
                        "per-node rows must agree with the method row for {target_type}::{}",
                        method.name
                    );
                }
            }
            _ => {}
        }
    }
}

/// I-2 Round 2: every receiver form and lexical closure scope uses the same rule.
#[test]
fn effect_rows_resolve_every_receiver_form_and_closure_scope() {
    let mut ids = NodeIdGen::new();
    let mut nodes = BTreeMap::new();
    let leaf = named_type("Leaf");
    let box_ty = named_type("Box");

    let mut statements = vec![
        stmt(
            &mut ids,
            HirStmtKind::StructDef {
                name: "Leaf".to_string(),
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
        ),
        stmt(
            &mut ids,
            HirStmtKind::StructDef {
                name: "Box".to_string(),
                type_params: Vec::new(),
                const_params: Vec::new(),
                param_kinds: Vec::new(),
                fields: vec![HirStructField {
                    name: "leaf".to_string(),
                    type_hint: mora::common::types::TypeHint(leaf.clone()),
                    default: None,
                    tags: Vec::new(),
                }],
            },
        ),
    ];

    let touch_effect = perform(&mut ids, "Eff");
    let touch_body = stmt(&mut ids, HirStmtKind::Return(Some(touch_effect)));
    let touch_receiver = variable(&mut ids, "self");
    let self_touch = method_call(&mut ids, touch_receiver, "touch");
    nodes.insert("leaf_self_call", self_touch.id());
    let leaf_call_body = stmt(&mut ids, HirStmtKind::Return(Some(self_touch)));
    let leaf_impl = stmt(
        &mut ids,
        HirStmtKind::ImplDef {
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            trait_name: None,
            trait_generics: Vec::new(),
            target_type: "Leaf".to_string(),
            target_generics: Vec::new(),
            methods: vec![
                HirImplMethod {
                    name: "touch".to_string(),
                    type_params: Vec::new(),
                    param_kinds: Vec::new(),
                    params: vec![param("self", None)],
                    return_type: Some(mora::common::types::TypeHint(Type::Int)),
                    effect_annotation: Some(effect_row(&["Eff"])),
                    body: Box::new(touch_body),
                    has_self: true,
                },
                HirImplMethod {
                    name: "call".to_string(),
                    type_params: Vec::new(),
                    param_kinds: Vec::new(),
                    params: vec![param("self", None)],
                    return_type: Some(mora::common::types::TypeHint(Type::Int)),
                    effect_annotation: Some(effect_row(&["Eff"])),
                    body: Box::new(leaf_call_body),
                    has_self: true,
                },
            ],
        },
    );
    statements.push(stmt(
        &mut ids,
        HirStmtKind::Public {
            names: vec!["Leaf".to_string()],
            decl: Box::new(leaf_impl),
        },
    ));

    let box_self = variable(&mut ids, "self");
    let field_receiver = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(box_self),
            field: "leaf".to_string(),
        },
    );
    let box_call = method_call(&mut ids, field_receiver, "touch");
    nodes.insert("box_field_call", box_call.id());
    let box_call_body = stmt(&mut ids, HirStmtKind::Return(Some(box_call)));
    let box_impl = stmt(
        &mut ids,
        HirStmtKind::ImplDef {
            type_params: Vec::new(),
            const_params: Vec::new(),
            param_kinds: Vec::new(),
            trait_name: None,
            trait_generics: Vec::new(),
            target_type: "Box".to_string(),
            target_generics: Vec::new(),
            methods: vec![HirImplMethod {
                name: "call".to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None)],
                return_type: Some(mora::common::types::TypeHint(Type::Int)),
                effect_annotation: Some(effect_row(&["Eff"])),
                body: Box::new(box_call_body),
                has_self: true,
            }],
        },
    );
    statements.push(stmt(
        &mut ids,
        HirStmtKind::Public {
            names: vec!["Box".to_string()],
            decl: Box::new(box_impl),
        },
    ));

    let trait_touch_effect = perform(&mut ids, "Eff");
    let trait_touch_body = stmt(&mut ids, HirStmtKind::Return(Some(trait_touch_effect)));
    let trait_touch_receiver = variable(&mut ids, "self");
    let trait_self_touch = method_call(&mut ids, trait_touch_receiver, "touch");
    nodes.insert("trait_self_call", trait_self_touch.id());
    let trait_call_body = stmt(&mut ids, HirStmtKind::Return(Some(trait_self_touch)));
    let trait_def = stmt(
        &mut ids,
        HirStmtKind::TraitDef {
            name: "Touch".to_string(),
            type_params: Vec::new(),
            parents: Vec::new(),
            methods: vec![
                HirTraitMethod {
                    name: "touch".to_string(),
                    type_params: Vec::new(),
                    param_kinds: Vec::new(),
                    params: vec![param("self", None)],
                    return_type: Some(mora::common::types::TypeHint(Type::Int)),
                    effect_annotation: Some(effect_row(&["Eff"])),
                    default_body: Some(Box::new(trait_touch_body)),
                    has_self: true,
                },
                HirTraitMethod {
                    name: "call".to_string(),
                    type_params: Vec::new(),
                    param_kinds: Vec::new(),
                    params: vec![param("self", None)],
                    return_type: Some(mora::common::types::TypeHint(Type::Int)),
                    effect_annotation: Some(effect_row(&["Eff"])),
                    default_body: Some(Box::new(trait_call_body)),
                    has_self: true,
                },
            ],
        },
    );
    statements.push(stmt(
        &mut ids,
        HirStmtKind::Public {
            names: vec!["Touch".to_string()],
            decl: Box::new(trait_def),
        },
    ));

    let leaf_value = int_lit(&mut ids, 1);
    let make_leaf_value = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("Leaf".to_string()),
            args: Vec::new(),
            named_args: vec![("x".to_string(), leaf_value)],
        },
    );
    let make_body = stmt(&mut ids, HirStmtKind::Return(Some(make_leaf_value)));
    statements.push(fn_def(
        &mut ids,
        "make_leaf",
        Vec::new(),
        Some(leaf.clone()),
        make_body,
    ));

    let field_object = variable(&mut ids, "b");
    let field_value = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(field_object),
            field: "leaf".to_string(),
        },
    );
    let field_call = method_call(&mut ids, field_value, "touch");
    nodes.insert("field_call", field_call.id());
    let field_body = stmt(&mut ids, HirStmtKind::Return(Some(field_call)));
    statements.push(fn_def_with_effect(
        &mut ids,
        "field_receiver",
        vec![param("b", Some(box_ty))],
        Some(Type::Int),
        Some(effect_row(&["Eff"])),
        field_body,
    ));

    let index_object = variable(&mut ids, "xs");
    let index_value = int_lit(&mut ids, 0);
    let indexed_leaf = expr(
        &mut ids,
        HirExprKind::Index {
            object: Box::new(index_object),
            index: Box::new(index_value),
        },
    );
    let index_call = method_call(&mut ids, indexed_leaf, "touch");
    nodes.insert("index_call", index_call.id());
    let index_body = stmt(&mut ids, HirStmtKind::Return(Some(index_call)));
    statements.push(fn_def_with_effect(
        &mut ids,
        "index_receiver",
        vec![param("xs", Some(Type::List(Box::new(leaf.clone()))))],
        Some(Type::Int),
        Some(effect_row(&["Eff"])),
        index_body,
    ));

    let made_leaf = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("make_leaf".to_string()),
            args: Vec::new(),
            named_args: Vec::new(),
        },
    );
    let call_result = method_call(&mut ids, made_leaf, "touch");
    nodes.insert("call_result", call_result.id());
    let call_body = stmt(&mut ids, HirStmtKind::Return(Some(call_result)));
    statements.push(fn_def_with_effect(
        &mut ids,
        "call_receiver",
        Vec::new(),
        Some(Type::Int),
        Some(effect_row(&["Eff"])),
        call_body,
    ));

    let typed_receiver = variable(&mut ids, "l");
    let typed_call = method_call(&mut ids, typed_receiver, "touch");
    nodes.insert("typed_call", typed_call.id());
    let typed_body = stmt(&mut ids, HirStmtKind::Return(Some(typed_call)));
    statements.push(fn_def_with_effect(
        &mut ids,
        "typed_receiver",
        vec![param("l", Some(leaf.clone()))],
        Some(Type::Int),
        Some(effect_row(&["Eff"])),
        typed_body,
    ));

    let closure_receiver = variable(&mut ids, "x");
    let closure_call = method_call(&mut ids, closure_receiver, "touch");
    nodes.insert("closure_call", closure_call.id());
    let closure_body = stmt(&mut ids, HirStmtKind::Return(Some(closure_call)));
    let closure = expr(
        &mut ids,
        HirExprKind::Closure {
            type_params: Vec::new(),
            params: vec![param("x", Some(leaf))],
            body: Box::new(closure_body),
        },
    );
    nodes.insert("closure_def", closure.id());
    let closure_let = let_stmt(&mut ids, "f", closure);
    let one = int_lit(&mut ids, 1);
    let closure_return = stmt(&mut ids, HirStmtKind::Return(Some(one)));
    let closure_scope_body = stmt(
        &mut ids,
        HirStmtKind::Block(vec![closure_let, closure_return]),
    );
    statements.push(fn_def(
        &mut ids,
        "closure_scope",
        vec![param("l", Some(named_type("Leaf")))],
        Some(Type::Int),
        closure_scope_body,
    ));

    let output = check_program(&HirProgram::new(statements));
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let expected = BTreeSet::from(["Eff".to_string()]);
    for name in [
        "field_receiver",
        "index_receiver",
        "call_receiver",
        "typed_receiver",
    ] {
        assert_eq!(
            row_labels(
                output
                    .fn_effect_row(name)
                    .unwrap_or_else(|| panic!("{name} effect row"))
            ),
            expected,
            "function effect row for {name}"
        );
    }
    for (target, method) in [("Leaf", "call"), ("Box", "call")] {
        let row = output
            .method_effect_rows()
            .find_map(|(key, row)| match key {
                mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                    if key.trait_name.is_empty()
                        && key.target_type == target
                        && key.method == method =>
                {
                    Some(row)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{target}::{method} effect row"));
        assert_eq!(
            row_labels(row),
            expected,
            "method effect row for {target}::{method}"
        );
    }
    for node in [
        "leaf_self_call",
        "box_field_call",
        "trait_self_call",
        "field_call",
        "index_call",
        "call_result",
        "typed_call",
        "closure_call",
    ] {
        assert_eq!(
            row_labels(
                output
                    .results
                    .expr_effect(nodes[node])
                    .unwrap_or_else(|| panic!("{node} direct effect row"))
            ),
            expected,
            "direct effect row for {node}"
        );
    }
    assert_eq!(
        output.fn_effect_row("closure_scope"),
        Some(&EffectRow::Empty),
        "a non-IIFE closure body must not leak into its enclosing function row"
    );
    assert_eq!(
        output.results.expr_effect(nodes["closure_def"]),
        Some(&EffectRow::Empty),
        "the closure definition node itself is pure"
    );
}

/// I-3: cast conclusions need real resolution evidence; user-defined names must not
/// produce cast conclusions.
#[test]
fn cast_conclusions_require_resolution_evidence() {
    let (program, nodes) = contract_program();
    let typed = elaborate(program, None).expect("contract program must elaborate");
    let cast = typed
        .results()
        .cast_conclusion(nodes["cast"])
        .expect("builtin to_int must produce a cast conclusion");
    assert_eq!(cast.kind, CastKind::ToInt);

    let mut ids = NodeIdGen::new();
    let mut statements = vec![point_struct(&mut ids)];
    let self_value = variable(&mut ids, "self");
    let field = expr(
        &mut ids,
        HirExprKind::Field {
            object: Box::new(self_value),
            field: "x".to_string(),
        },
    );
    let user_body = stmt(&mut ids, HirStmtKind::Return(Some(field)));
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
                name: "to_int".to_string(),
                type_params: Vec::new(),
                param_kinds: Vec::new(),
                params: vec![param("self", None)],
                return_type: Some(mora::common::types::TypeHint(Type::Int)),
                effect_annotation: None,
                body: Box::new(user_body),
                has_self: true,
            }],
        },
    ));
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
    let receiver = variable(&mut ids, "p");
    let user_call = method_call(&mut ids, receiver, "to_int");
    let user_call_id = user_call.id();
    statements.push(let_stmt(&mut ids, "u", user_call));

    let program = HirProgram::new(statements);
    let typed = elaborate(program, None).expect("user to_int program must elaborate");
    let resolution = typed
        .results()
        .method_resolution(user_call_id)
        .expect("user method resolution");
    assert_eq!(resolution.owner, MethodOwner::Inherent);
    assert!(
        typed.results().cast_conclusion(user_call_id).is_none(),
        "a user-defined to_int must not produce a cast conclusion"
    );
}

/// I-3 Round 2: free-function builtin casts are recorded only for builtin bindings.
#[test]
fn builtin_free_function_casts_require_builtin_bindings() {
    let mut ids = NodeIdGen::new();
    let int_argument = expr(
        &mut ids,
        HirExprKind::Literal(Literal::Float(1.9, Span::new(0, 0))),
    );
    let int_call = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("int".to_string()),
            args: vec![int_argument],
            named_args: Vec::new(),
        },
    );
    let int_id = int_call.id();
    let float_argument = int_lit(&mut ids, 1);
    let float_call = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("float".to_string()),
            args: vec![float_argument],
            named_args: Vec::new(),
        },
    );
    let float_id = float_call.id();
    let program = HirProgram::new(vec![
        let_stmt(&mut ids, "i", int_call),
        let_stmt(&mut ids, "f", float_call),
    ]);
    let typed = elaborate(program, None).expect("builtin cast program must elaborate");
    let int_cast = typed
        .results()
        .cast_conclusion(int_id)
        .expect("builtin int(x) must record a cast conclusion");
    assert_eq!(int_cast.kind, CastKind::ToInt);
    assert_eq!(typed.results().resolve_type(int_cast.source), &Type::Float);
    assert_eq!(typed.results().resolve_type(int_cast.target), &Type::Int);
    let float_cast = typed
        .results()
        .cast_conclusion(float_id)
        .expect("builtin float(x) must record a cast conclusion");
    assert_eq!(float_cast.kind, CastKind::ToFloat);
    assert_eq!(typed.results().resolve_type(float_cast.source), &Type::Int);
    assert_eq!(
        typed.results().resolve_type(float_cast.target),
        &Type::Float
    );

    let mut ids = NodeIdGen::new();
    let int_return = variable(&mut ids, "s");
    let int_body = stmt(&mut ids, HirStmtKind::Return(Some(int_return)));
    let float_return = variable(&mut ids, "x");
    let float_body = stmt(&mut ids, HirStmtKind::Return(Some(float_return)));
    let user_int_argument = string_lit(&mut ids, "12");
    let user_int_call = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("int".to_string()),
            args: vec![user_int_argument],
            named_args: Vec::new(),
        },
    );
    let user_int_id = user_int_call.id();
    let user_float_argument = int_lit(&mut ids, 12);
    let user_float_call = expr(
        &mut ids,
        HirExprKind::Call {
            callee: HirCallee::Name("float".to_string()),
            args: vec![user_float_argument],
            named_args: Vec::new(),
        },
    );
    let user_float_id = user_float_call.id();
    let program = HirProgram::new(vec![
        fn_def(
            &mut ids,
            "int",
            vec![param("s", Some(Type::String))],
            Some(Type::String),
            int_body,
        ),
        fn_def(
            &mut ids,
            "float",
            vec![param("x", Some(Type::Int))],
            Some(Type::Int),
            float_body,
        ),
        let_stmt(&mut ids, "i", user_int_call),
        let_stmt(&mut ids, "f", user_float_call),
    ]);
    let typed = elaborate(program, None).expect("user cast-name program must elaborate");
    assert_eq!(typed.results().fn_return_type("int"), Some(&Type::String));
    assert_eq!(typed.results().fn_return_type("float"), Some(&Type::Int));
    assert!(
        typed.results().cast_conclusion(user_int_id).is_none(),
        "a user-defined int function must not produce a builtin cast conclusion"
    );
    assert!(
        typed.results().cast_conclusion(user_float_id).is_none(),
        "a user-defined float function must not produce a builtin cast conclusion"
    );
}

/// I-5: the user-facing LSP projection must not surface recovery conclusions.
#[test]
fn lsp_projection_fails_closed_for_recovery_conclusions() {
    let mut ids = NodeIdGen::new();
    let value = variable(&mut ids, "k");
    let body = stmt(&mut ids, HirStmtKind::Return(Some(value)));
    let program = HirProgram::new(vec![fn_def(
        &mut ids,
        "opaque",
        vec![param("k", None)],
        None,
        body,
    )]);
    let (snapshot, _errors, _diagnostics) = analyze_for_lsp(&program, None);
    assert!(
        snapshot.fn_return_type("opaque").is_none(),
        "unresolved conclusions must not reach user-facing completion text"
    );
}

/// I-5 Round 2: completion must use the same recursive fail-closed filter.
#[test]
fn lsp_completion_filters_unpresentable_binding_types() {
    let uri = "file:///r2-2-completion.mora";
    let doc = DocumentState::for_test(uri, "let opaque: any = 1\n");
    let docs = HashMap::from([(uri.to_string(), doc)]);
    let params = JsonValue::Object(BTreeMap::from([(
        "textDocument".to_string(),
        JsonValue::Object(BTreeMap::from([(
            "uri".to_string(),
            JsonValue::String_(uri.to_string()),
        )])),
    )]));
    let completions = completion_v3(&docs, &params);
    let item = completions
        .as_array()
        .expect("completion array")
        .iter()
        .find(|item| item.get("label").and_then(JsonValue::as_str) == Some("opaque"))
        .expect("opaque completion");
    assert_eq!(
        item.get("detail").and_then(JsonValue::as_str),
        Some("variable"),
        "an Any binding must not be formatted into completion detail"
    );
}

#[test]
fn hir_specialization_refers_to_the_neutral_contract() {
    let typed = elaborate(simple_program(), None).expect("simple program");
    let common: &TypeckResults<NodeIdRef> = typed.results();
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

#[test]
fn typeck_results_stores_interned_type_and_symbol_ids() {
    let program = simple_program();
    let typed = elaborate(program, None).expect("simple program elaborates");
    let results = typed.results();
    assert!(!results.arena().is_empty());
    let nodes = expression_nodes(typed.program());
    let first_id = results
        .expr_type_id(nodes[0].0)
        .expect("expression must have an interned TypeId");
    let second_id = results
        .expr_type_id(nodes[1].0)
        .expect("equal expression type must share an interned TypeId");
    assert_eq!(
        first_id, second_id,
        "equal int conclusions must share one TypeId"
    );
    assert_eq!(results.resolve_type(first_id), &Type::Int);

    let (contract, contract_nodes) = contract_program();
    let contract_typed = elaborate(contract, None).expect("contract program elaborates");
    let contract_results = contract_typed.results();
    let binding_id = contract_results
        .binding_id(contract_nodes["binding"])
        .expect("binding must have an interned TypeId");
    assert_eq!(contract_results.resolve_type(binding_id), &Type::Int);

    let effect_id = contract_results
        .expr_effect_id(contract_nodes["effect"])
        .expect("effect expression must have an interned EffectRowId");
    assert_eq!(
        contract_results.resolve_effect_row(effect_id),
        &EffectRow::Cons(
            mora::common::types::ambient::ASYNC_LABEL.to_string(),
            Box::new(EffectRow::Empty)
        )
    );

    let fn_sym = contract_results
        .symbols()
        .lookup("add_one")
        .expect("function name must be interned in symbols");
    assert_eq!(contract_results.resolve_symbol(fn_sym), "add_one");
    let fn_ret_id = contract_results
        .fn_return_type_id(fn_sym)
        .expect("fn return type must be keyed by SymbolId");
    assert_eq!(contract_results.resolve_type(fn_ret_id), &Type::Int);

    let witness = contract_results
        .tensor_witness(contract_nodes["tensor"])
        .expect("tensor witness");
    assert_eq!(
        contract_results.resolve_type(witness.dtype),
        &Type::Scalar(DType::F32)
    );
    assert_eq!(
        contract_results.resolve_shape(witness.shape),
        &ShapeType::Ranked(vec![DimExpr::Known(2)])
    );
    assert_eq!(
        contract_results.resolve_device(witness.device),
        &mora::common::types::DeviceType::Concrete(Device::Cpu)
    );

    let export = contract_results
        .module_export(contract_nodes["pub"])
        .expect("module export conclusion");
    let exported_names: Vec<&str> = export
        .names
        .iter()
        .map(|&sym| contract_results.resolve_symbol(sym))
        .collect();
    assert_eq!(exported_names, vec!["answer"]);

    let mut custom: TypeckResults<NodeIdRef> = TypeckResults::with_arena(
        mora::common::types::TypeArena::new(),
        mora::common::ids::SymbolTable::new(),
    );
    let custom_ty = custom.arena_mut().intern(Type::Bool);
    let custom_sym = custom.symbols_mut().intern("custom_sym");
    assert_eq!(custom.resolve_type(custom_ty), &Type::Bool);
    assert_eq!(custom.resolve_symbol(custom_sym), "custom_sym");
}

#[test]
fn local_nominal_defs_carry_interned_nominal_ids() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir(
        "struct Point {\n  x: int\n}\nenum Color {\n  Red\n}\n",
        &mut ids,
    )
    .expect("parse");
    let typed = elaborate(program, None).expect("elaborate");
    let results = typed.results();
    let point_id = results
        .struct_defs
        .get("Point")
        .expect("struct definition")
        .nominal_id
        .expect("struct nominal id");
    assert_eq!(results.resolve_nominal(point_id), "Point");
    assert_eq!(results.nominal_id("Point"), Some(point_id));
    let color_id = results
        .enum_defs
        .get("Color")
        .expect("enum definition")
        .nominal_id
        .expect("enum nominal id");
    assert_eq!(results.resolve_nominal(color_id), "Color");
    assert_eq!(results.nominal_id("Color"), Some(color_id));
}
