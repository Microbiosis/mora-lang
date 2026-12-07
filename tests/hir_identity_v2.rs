//! Contract tests for owned HIR identity and typed syntax boundaries.

use std::collections::HashSet;

use mora::common::types::{ShapeType, Type};
use mora::hir::results::TypeckResults;
use mora::hir::{
    CloneCtx, ExpansionFrame, ExpansionTable, HirExpr, HirExprKind, HirProgram, HirSpan, HirStmt,
    HirStmtKind, MacroScopeSet, MacroScopeTable, NodeIdGen, TypeCtx, TypedHirError,
    TypedHirProgram, clone_expr, expression_nodes, parse_hir, parse_type_ast,
};
use mora::syntax::green::{GreenChild, GreenNode};
use mora::syntax::{SyntaxKind, parse_green};

fn first_type_ref(node: &GreenNode) -> &GreenNode {
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if current.kind() == SyntaxKind::TypeRef {
            return current;
        }
        for child in current.children() {
            if let GreenChild::Node(inner) = child {
                stack.push(inner);
            }
        }
    }
    panic!("fixture must contain a TypeRef");
}

fn type_ast(annotation: &str) -> Result<mora::hir::TypeAst, mora::hir::TypeSyntaxError> {
    type_ast_from_source(&format!("let x: {annotation} = 1\n"))
}

fn type_ast_from_source(source: &str) -> Result<mora::hir::TypeAst, mora::hir::TypeSyntaxError> {
    let green = parse_green(source);
    parse_type_ast(first_type_ref(&green), &TypeCtx::empty())
}

#[test]
fn hir_node_ids_are_unique_and_types_cannot_use_recovery_values() {
    let mut ids = NodeIdGen::new();
    let hir = parse_hir("let x: Unknown = 1", &mut ids).unwrap();
    assert!(hir.diagnostics().iter().any(|d| d.code == "E2001"));
    assert!(
        hir.walk()
            .all(|node| node.span().source_span.source_id().get() != 0),
        "HIR nodes must retain the CST source identity"
    );
    let ids: Vec<_> = hir.walk().map(|node| node.id()).collect();
    let unique: HashSet<_> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len());

    let HirStmtKind::Let { type_hint, .. } = &hir.stmts[0].kind else {
        panic!("fixture must lower to a let statement");
    };
    assert!(
        type_hint.is_none(),
        "recovery syntax must not become a type hint"
    );
}

#[test]
fn type_ast_rejects_recovery_and_malformed_syntax() {
    for annotation in [
        "Unknown",
        "unknown",
        "Error",
        "error",
        "list<>",
        "dict<int>",
        "int |",
        "list<int>>",
    ] {
        let error = type_ast(annotation).expect_err(annotation);
        assert_eq!(error.code, "E2001", "{annotation}: {error:?}");
        assert!(!error.message.trim().is_empty(), "{annotation}: {error:?}");
    }
}

#[test]
fn type_ast_preserves_valid_syntax_text_span_and_type() {
    let ast = type_ast("list<int | string>").expect("valid type syntax");
    assert_eq!(ast.text(), "list<int | string> ");
    assert_eq!(ast.span().start(), 0);
    assert_eq!(ast.span().end(), 19);
    assert_eq!(
        ast.ty(),
        &Type::List(Box::new(Type::Union(vec![Type::Int, Type::String])))
    );

    let red = mora::syntax::parse("let x: list<int | string> = 1\n");
    let mut stack = vec![red.clone()];
    let mut type_ref = None;
    while let Some(node) = stack.pop() {
        if node.kind() == SyntaxKind::TypeRef {
            type_ref = Some(node);
            break;
        }
        for child in node.children() {
            if let mora::syntax::SyntaxElement::Node(child) = child {
                stack.push(child);
            }
        }
    }
    let absolute =
        mora::hir::parse_type_ast_syntax(type_ref.as_ref().expect("TypeRef"), &TypeCtx::empty())
            .expect("valid red-tree type syntax");
    assert_eq!(absolute.span().start(), 7);
    assert_eq!(absolute.span().end(), 26);
}

#[test]
fn dyn_trait_names_reject_recovery_values_case_insensitively() {
    for annotation in [
        "dyn Unknown",
        "dyn Error",
        "dyn unknown",
        "dyn error",
        "list<dyn Unknown>",
        "dyn 123",
    ] {
        let error = type_ast(annotation).expect_err(annotation);
        assert_eq!(error.code, "E2001", "{annotation}: {error:?}");
    }
}

#[test]
fn as_dyn_coercion_rejects_recovery_trait_names() {
    for name in ["Unknown", "Error", "unknown", "error"] {
        let source = format!("let x = 1 as dyn {name}\n");
        let mut ids = NodeIdGen::new();
        let hir = parse_hir(&source, &mut ids).expect("invalid dyn cast is recoverable");
        let diagnostic = hir
            .diagnostics()
            .iter()
            .find(|diagnostic| diagnostic.code == "E2001")
            .unwrap_or_else(|| panic!("{name}: missing E2001 diagnostic"));
        let start = source.find(name).expect("trait name start");
        assert_eq!(diagnostic.span.start(), start, "{name}");
        assert_eq!(diagnostic.span.end(), start + name.len(), "{name}");

        let HirStmtKind::Let { value, .. } = &hir.stmts[0].kind else {
            panic!("fixture must lower to a let statement");
        };
        let value = value.as_ref().expect("let initializer");
        assert!(
            !matches!(&value.kind, HirExprKind::DynTrait { .. }),
            "{name}: invalid cast must not produce a trait object"
        );
    }

    let mut ids = NodeIdGen::new();
    let hir = parse_hir("let x = 1 as dyn Trait\n", &mut ids).expect("valid dyn cast");
    assert!(hir.diagnostics().is_empty(), "{:?}", hir.diagnostics());
    let HirStmtKind::Let { value, .. } = &hir.stmts[0].kind else {
        panic!("fixture must lower to a let statement");
    };
    let value = value.as_ref().expect("let initializer");
    let HirExprKind::DynTrait { trait_name, .. } = &value.kind else {
        panic!(
            "valid dyn cast must produce a trait object: {:?}",
            value.kind
        );
    };
    assert_eq!(trait_name, "Trait");
}

#[test]
fn malformed_tensor_argument_lists_are_rejected() {
    for annotation in ["Tensor<f32, >", "Tensor<f32, [1], >"] {
        let error = type_ast(annotation).expect_err(annotation);
        assert_eq!(error.code, "E2001", "{annotation}: {error:?}");
    }
}

#[test]
fn rank_zero_tensor_shape_is_valid() {
    let ast = type_ast("Tensor<f64, [], cpu>").expect("rank-zero tensor shape must parse");
    assert_eq!(ast.text(), "Tensor<f64, [], cpu> ");
    match ast.ty() {
        Type::Tensor { shape, .. } => assert_eq!(shape, &ShapeType::Ranked(Vec::new())),
        other => panic!("expected tensor type, got {other:?}"),
    }
}

#[test]
fn nested_generic_call_arguments_are_lowered() {
    let source = "task identity<T>(x: T): T\n  x\nend\nidentity<list<int>>([1])\n";
    let mut ids = NodeIdGen::new();
    let hir = parse_hir(source, &mut ids).expect("nested generic call must lower");
    assert!(hir.diagnostics().is_empty(), "{:?}", hir.diagnostics());
}

#[test]
fn nested_generic_header_arguments_preserve_trivia() {
    let mut ids = NodeIdGen::new();
    let source = "struct Holder<T>\n  value: T\nend\nimpl<T> Holder<list<T>>\nend\n";
    let hir = parse_hir(source, &mut ids).expect("nested generic header must lower");
    assert!(hir.diagnostics().is_empty(), "{:?}", hir.diagnostics());
}

#[test]
fn generic_argument_diagnostic_span_includes_source_trivia() {
    let source = "foo<list<Unknown, int>, string>()";
    let mut ids = NodeIdGen::new();
    let hir = parse_hir(source, &mut ids).expect("invalid generic argument is recoverable");
    let diagnostic = hir
        .diagnostics()
        .iter()
        .find(|diagnostic| diagnostic.code == "E2001")
        .expect("E2001 diagnostic");
    let start = source.find("list<Unknown, int>").expect("argument start");
    let end = start + "list<Unknown, int>".len();
    assert_eq!(diagnostic.span.start(), start);
    assert_eq!(diagnostic.span.end(), end);
}

#[test]
fn node_ids_from_independent_generators_do_not_collide() {
    let mut first = NodeIdGen::new();
    let mut second = NodeIdGen::new();
    let first_id = first.alloc();
    let second_id = second.alloc();
    assert_ne!(first_id.as_ref(), second_id.as_ref());
}

#[test]
fn walk_preserves_macro_scopes_and_expansion_provenance() {
    let mut ids = NodeIdGen::new();
    let mut scopes = MacroScopeTable::default();
    let template_scope = scopes.push(None);
    let template = HirExpr::new(
        ids.alloc(),
        HirSpan::at(
            mora::common::ids::SourceId::new(7),
            42,
            mora::common::Span::new(4, 2),
        ),
        MacroScopeSet::from_head(template_scope),
        HirExprKind::Variable("x".to_string()),
    );
    let mut expansions = ExpansionTable::default();
    let expansion = expansions.push(ExpansionFrame {
        call_site: mora::common::span::SourceSpan::new(mora::common::ids::SourceId::new(3), 12, 18),
        def_site: mora::common::span::SourceSpan::new(mora::common::ids::SourceId::new(7), 42, 48),
        macro_name: "m".to_string(),
        parent: None,
    });
    let mut clone_ctx = CloneCtx::new(&mut ids, &mut scopes, Some(expansion), Some(template_scope));
    let cloned = clone_expr(&template, &mut clone_ctx);
    let stmt = HirStmt::new(
        ids.alloc(),
        HirSpan::new(mora::common::Span::new(1, 0)),
        MacroScopeSet::empty(),
        HirStmtKind::Expr(cloned),
    );
    let mut program = HirProgram::new(vec![stmt]);
    program.expansions = expansions;
    program.macro_scopes = scopes;

    let generated: Vec<_> = hir_nodes_with_expansion(&program, expansion);
    assert_eq!(generated.len(), 1);
    assert_eq!(
        generated[0].0.span.source_span.source_id(),
        mora::common::ids::SourceId::new(7)
    );
    assert_eq!(generated[0].0.span.source_span.start(), 42);
    assert!(program.macro_scopes.parent_of(generated[0].1).is_some());
}

fn hir_nodes_with_expansion(
    program: &HirProgram,
    expansion: mora::hir::ExpansionId,
) -> Vec<(&HirExpr, mora::hir::MacroScopeId)> {
    program
        .walk()
        .filter_map(|node| match node {
            mora::hir::HirChildRef::Expr(expr) if expr.span.expansion == Some(expansion) => {
                Some((expr, expr.scopes.head().expect("generated scope")))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn typed_hir_rejects_production_diagnostics_even_with_full_coverage() {
    let mut ids = NodeIdGen::new();
    let program = parse_hir("let x: Unknown = 1", &mut ids).unwrap();
    let mut results = TypeckResults::new();
    for (id, _) in expression_nodes(&program) {
        results.insert_expr_type(id, Type::Int);
    }
    let error =
        TypedHirProgram::elaborate(program, results).expect_err("diagnostics must fail closed");
    match error {
        TypedHirError::Diagnostics(diagnostics) => {
            assert!(
                diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "E2001")
            );
        }
        other => panic!("expected production diagnostics, got {other:?}"),
    }
}

#[test]
fn secondary_type_grammar_rejects_recovery_and_missing_operands() {
    for annotation in [
        "Tensor<f32, Unknown, cpu>",
        "Tensor<f32, [Error], cpu>",
        "Tensor<f32, [1 + ], cpu>",
        "Tensor<f32, [()], cpu>",
        "Tensor<f32, [1], Unknown>",
    ] {
        let error = type_ast(annotation).expect_err(annotation);
        assert_eq!(error.code, "E2001", "{annotation}: {error:?}");
    }

    let error = type_ast_from_source("type T = <const> int\n").expect_err("const parameter");
    assert_eq!(error.code, "E2001", "{error:?}");
}

#[test]
fn numeric_parse_failures_are_e2001_instead_of_zero() {
    for annotation in [
        "Tensor<f32, [9999999999999999999999999999999999999999], cpu>",
        "Tensor<f32, [1i999], cpu>",
        "Tensor<f32, [-1], cpu>",
    ] {
        let error = type_ast(annotation).expect_err(annotation);
        assert_eq!(error.code, "E2001", "{annotation}: {error:?}");
        assert!(!error.message.trim().is_empty(), "{annotation}: {error:?}");
    }

    assert_eq!(
        type_ast("4i32").expect("typed integer").ty(),
        &Type::ConstInt(4)
    );

    let source = "identity<9999999999999999999999999999999999999999>(1)\n";
    let mut ids = NodeIdGen::new();
    let hir = parse_hir(source, &mut ids).expect("invalid const argument is recoverable");
    assert!(
        hir.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "E2001" && diagnostic.message.contains("integer")),
        "{:?}",
        hir.diagnostics()
    );
}

#[test]
fn generic_call_and_header_lists_reject_empty_comma_items() {
    for source in [
        "task identity<T>(x: T): T\n  x\nend\nidentity<int,>(1)\n",
        "task identity<T>(x: T): T\n  x\nend\nidentity<,int>(1)\n",
        "task identity<T>(x: T): T\n  x\nend\nidentity<int,,string>(1)\n",
        "struct Holder<T,>\nend\n",
        "struct Holder<,T>\nend\n",
        "struct Holder<T,,U>\nend\n",
    ] {
        let mut ids = NodeIdGen::new();
        let hir = parse_hir(source, &mut ids).expect("malformed generic list is recoverable");
        assert!(
            hir.diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.code == "E2001"),
            "{source}: {:?}",
            hir.diagnostics()
        );
    }
}

#[test]
fn tag_suffix_is_rejected_outside_field_metadata() {
    let source = "let x: int @tag(foo=\"bar\") = 1\n";
    let mut ids = NodeIdGen::new();
    let hir = parse_hir(source, &mut ids).expect("invalid let annotation is recoverable");
    assert!(
        hir.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "E2001"),
        "{:?}",
        hir.diagnostics()
    );
}

#[test]
fn field_tag_stripping_uses_decorator_token_offset() {
    let source =
        "struct S\n  value: int /* @tag(fake=\"x\") */ @tag(foo=\"bar\") @tag(flag)\nend\n";
    let mut ids = NodeIdGen::new();
    let hir = parse_hir(source, &mut ids).expect("field metadata must remain valid");
    assert!(hir.diagnostics().is_empty(), "{:?}", hir.diagnostics());

    let red = mora::syntax::parse(source);
    let mut stack = vec![red];
    let mut type_ref = None;
    while let Some(node) = stack.pop() {
        if node.kind() == SyntaxKind::TypeRef {
            type_ref = Some(node);
            break;
        }
        for child in node.children() {
            if let mora::syntax::SyntaxElement::Node(child) = child {
                stack.push(child);
            }
        }
    }
    let ast =
        mora::hir::parse_type_ast_syntax(type_ref.as_ref().expect("TypeRef"), &TypeCtx::empty())
            .expect("field type prefix");
    let prefix = "int /* @tag(fake=\"x\") */ ";
    assert_eq!(ast.text(), prefix);
    let start = source.find("int").expect("type start");
    assert_eq!(ast.span().start(), start);
    assert_eq!(ast.span().end(), start + prefix.len());
}

#[test]
fn field_metadata_rejects_trailing_non_decorator_tokens() {
    for suffix in [
        "| string",
        "trailing_identifier",
        "@tag(flag) trailing_identifier",
    ] {
        let source = format!("struct S\n  value: int @tag(foo=\"bar\") {suffix}\nend\n");
        let errors = match parse_hir(&source, &mut NodeIdGen::new()) {
            Err(errors) => errors,
            Ok(_) => panic!("non-decorator tokens after field metadata must fail closed: {source}"),
        };
        assert!(
            errors.iter().any(|error| {
                error
                    .diagnostic()
                    .is_some_and(|diagnostic| diagnostic.code == "E2001")
            }),
            "{source}: {errors:?}"
        );
    }
}

#[test]
fn required_invalid_types_keep_specific_e2001_through_pipeline() {
    for (source, expected) in [
        ("type T = Unknown\n", "'Unknown' is a recovery value"),
        ("struct S\n  value: list<>\nend\n", "generic argument list"),
    ] {
        let error = mora::pipeline::compile_source_with_diagnostics(
            source,
            None,
            mora::mir::control::OptLevel::default(),
        )
        .expect_err("required invalid type must fail compilation");
        match error {
            mora::pipeline::PipelineError::Syntax(message) => {
                assert!(message.contains("E2001"), "{source}: {message}");
                assert!(message.contains(expected), "{source}: {message}");
                assert!(
                    !message.contains("invalid type syntax"),
                    "{source}: {message}"
                );
            }
            other => panic!("expected syntax diagnostic, got {other:?}"),
        }
    }
}

#[test]
fn cli_invalid_type_annotations_keep_e2001_in_optional_and_required_positions() {
    for source in ["let x: Unknown = 1\n", "type T = Unknown\n"] {
        let file = mora::test_support::TempFile::new("r1_5_e2001_cli", "invalid_type.mora");
        std::fs::write(file.path(), source).expect("write invalid annotation fixture");
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_mora"))
            .arg(file.path())
            .output()
            .expect("run Mora CLI");
        assert!(
            !output.status.success(),
            "{source}: CLI accepted invalid type"
        );
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(text.contains("E2001"), "{source}: {text}");
        assert!(
            text.contains("'Unknown' is a recovery value"),
            "{source}: {text}"
        );
    }
}
