//! Contract tests for the neutral typed-result boundary and its real producers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use mora::common::results::{
    CastKind, ConstantValue, MethodOwner, MethodReturnKey, ProducerEvidence, TypeckResults,
};
use mora::common::span::SourceSpan;
use mora::common::types::{DimExpr, EffectRow, ShapeType, Type};
use mora::common::{DType, Device, Literal, Span};
use mora::hir::id::NodeIdRef;
use mora::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use mora::hir::{
    ExpansionFrame, ExpansionTable, HirCallee, HirExpr, HirExprKind, HirImplMethod, HirParam,
    HirProgram, HirSpan, HirStmt, HirStmtKind, HirStructField, HirTraitMethod, MacroScopeSet,
    NodeIdGen, TypedHirProgram, expression_count, expression_nodes,
};
use mora::typeck::elaborate::{analyze_for_lsp, elaborate};
use mora::typeck::hir_hm::infer_program;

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

const EXPECTED_TABLES: [&str; 16] = [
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

fn fn_def(
    ids: &mut NodeIdGen,
    name: &str,
    params: Vec<HirParam>,
    return_type: Option<Type>,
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
            effect_annotation: None,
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
    statements.push(fn_def(
        &mut ids,
        "pause",
        Vec::new(),
        Some(Type::Nil),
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
        results.method_return_type(&MethodReturnKey {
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
    let body = stmt(&mut ids, HirStmtKind::Return(Some(product)));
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

    for (name, ty) in results.fn_return_types() {
        assert!(
            !matches!(
                ty,
                Type::Any
                    | Type::Unknown
                    | Type::Error
                    | Type::TypeVar(mora::common::types::TypeVarId::Meta(_))
            ),
            "fn_return_types must not expose unresolved or recovery conclusions: {name} -> {ty:?}"
        );
    }
    if let Some(ty) = results.method_return_type(&MethodReturnKey {
        target: "Point".to_string(),
        method: "times".to_string(),
        trait_name: None,
    }) {
        assert!(
            !matches!(
                ty,
                Type::Any
                    | Type::Unknown
                    | Type::Error
                    | Type::TypeVar(mora::common::types::TypeVarId::Meta(_))
            ),
            "method_return_types must not expose a mid-inference snapshot: {ty:?}"
        );
    }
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
    statements.push(fn_def(
        &mut ids,
        "pause",
        Vec::new(),
        Some(Type::Nil),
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
                effect_annotation: None,
                body: Box::new(method_body),
                has_self: true,
            }],
        },
    ));

    let program = HirProgram::new(statements);
    let output = infer_program(&program);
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
                    .fn_effect_rows
                    .get(name)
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
                    let key = (
                        trait_name.clone().unwrap_or_default(),
                        target_type.clone(),
                        method.name.clone(),
                    );
                    let expected = output
                        .method_effect_rows
                        .get(&key)
                        .cloned()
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
