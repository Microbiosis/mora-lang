//! Stage B / B2b 验收：CST 类型语法解析器。',
//!
//! 两条：一是逐条核对语义（同一注解必须落到同一个 Type），二是全仓扫过所有 TypeRef。

use std::collections::HashSet;

use mora::common::types::{DeviceType, ShapeType, Type, TypeVarId};
use mora::hir::{TypeCtx, parse_type_ast, parse_type_ast_with_metadata};
use mora::syntax::green::{GreenChild, GreenNode};
use mora::syntax::{SyntaxKind, parse_green};

fn parse(src: &str) -> GreenNode {
    parse_green(src)
}

fn first_type_ref(node: &GreenNode) -> Option<&GreenNode> {
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if current.kind() == SyntaxKind::TypeRef {
            return Some(current);
        }
        for child in current.children() {
            if let GreenChild::Node(inner) = child {
                stack.push(inner);
            }
        }
    }
    None
}

fn type_of(annotation: &str) -> Type {
    let green = parse(&format!("let x: {annotation} = 1\n"));
    let node = first_type_ref(&green).expect("TypeRef");
    parse_type_ast(node, &TypeCtx::empty())
        .expect("valid type syntax")
        .into_type()
}

fn collect_type_refs<'a>(
    node: &'a GreenNode,
    out: &mut Vec<(&'a GreenNode, bool)>,
    allow_field_metadata: bool,
) {
    if node.kind() == SyntaxKind::TypeRef {
        out.push((node, allow_field_metadata));
        return;
    }
    let allow_field_metadata = allow_field_metadata
        || matches!(node.kind(), SyntaxKind::FieldDef | SyntaxKind::VariantDef);
    let declaration_header = matches!(node.kind(), SyntaxKind::TraitDef | SyntaxKind::ImplDef);
    for child in node.children() {
        if let GreenChild::Node(inner) = child {
            // Trait/impl headers are declaration syntax (generic params, `out`, `for`),
            // not source-level type annotations; method signatures are visited normally.
            if declaration_header && inner.kind() == SyntaxKind::TypeRef {
                continue;
            }
            collect_type_refs(inner, out, allow_field_metadata);
        }
    }
}

fn first_ident_text(node: &GreenNode) -> Option<String> {
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        for child in current.children() {
            match child {
                GreenChild::Token(token) if token.kind() == SyntaxKind::Ident => {
                    return Some(token.text().to_string());
                }
                GreenChild::Node(inner) => stack.push(inner),
                GreenChild::Token(_) => {}
            }
        }
    }
    None
}

fn declared_type_names(root: &GreenNode) -> HashSet<String> {
    let mut names = HashSet::new();
    for child in root.children() {
        let GreenChild::Node(node) = child else {
            continue;
        };
        if !matches!(
            node.kind(),
            SyntaxKind::StructDef | SyntaxKind::EnumDef | SyntaxKind::TraitDef
        ) {
            continue;
        }
        if let Some(name) = first_ident_text(node) {
            names.insert(name);
        }
    }
    names
}

#[test]
fn scalar_and_union_types() {
    assert_eq!(type_of("int"), Type::Int);
    assert_eq!(type_of("string"), Type::String);
    assert_eq!(type_of("bool"), Type::Bool);
    assert_eq!(type_of("nil"), Type::Nil);
    assert_eq!(type_of("any"), Type::Any);
    assert_eq!(
        type_of("number"),
        Type::Union(vec![Type::Int, Type::Float]),
        "number 是 int|float 的语法糖"
    );
    match type_of("string | number") {
        Type::Union(members) => assert_eq!(members.len(), 2),
        other => panic!("应解析为联合类型，实得 {other:?}"),
    }
}

#[test]
fn generic_types_map_to_dedicated_variants() {
    assert_eq!(type_of("list<string>"), Type::List(Box::new(Type::String)));
    assert_eq!(
        type_of("dict<string, any>"),
        Type::Dict(Box::new(Type::String), Box::new(Type::Any))
    );
    assert_eq!(type_of("channel<int>"), Type::Channel(Box::new(Type::Int)));
    assert_eq!(
        type_of("task_handle<string>"),
        Type::TaskHandle(Box::new(Type::String))
    );
    assert_eq!(
        type_of("result<int, string>"),
        Type::Result_(Box::new(Type::Int), Box::new(Type::String))
    );
    // 嵌套泛型以 >> 收尾，词法层是 Shr，解析器必须拆开。
    assert_eq!(
        type_of("list<list<int>>"),
        Type::List(Box::new(Type::List(Box::new(Type::Int))))
    );
    assert_eq!(
        type_of("dyn Named"),
        Type::TraitObject {
            trait_name: "Named".to_string(),
            generics: Vec::new()
        }
    );
}

#[test]
fn tensor_types_carry_dtype_shape_and_device() {
    match type_of("Tensor<f32, [4, 4], cuda>") {
        Type::Tensor {
            dtype,
            shape,
            device,
        } => {
            assert_eq!(
                *dtype,
                Type::Scalar(mora::common::DType::F32),
                "f32 是硬件宽度标量而非默认 Float"
            );
            match shape {
                ShapeType::Ranked(dims) => assert_eq!(dims.len(), 2),
                other => panic!("应为 Ranked，实得 {other:?}"),
            }
            match device {
                DeviceType::Concrete(mora::common::Device::Cuda(index)) => assert_eq!(index, 0),
                other => panic!("应为 cuda:0，实得 {other:?}"),
            }
        }
        other => panic!("应解析为 Tensor，实得 {other:?}"),
    }
    match type_of("Tensor<f16, [B, H*DH], vulkan:1>") {
        Type::Tensor { shape, device, .. } => {
            match shape {
                ShapeType::Ranked(dims) => {
                    assert_eq!(dims.len(), 2);
                    assert!(
                        matches!(dims[0], mora::common::types::DimExpr::Symbolic(ref name) if name == "B")
                    );
                }
                other => panic!("应为 Ranked，实得 {other:?}"),
            }
            assert!(matches!(
                device,
                DeviceType::Concrete(mora::common::Device::Vulkan(1))
            ));
        }
        other => panic!("应解析为 Tensor，实得 {other:?}"),
    }
    match type_of("Tensor<bf16, shape, _>") {
        Type::Tensor { shape, device, .. } => {
            assert!(
                matches!(shape, ShapeType::Unranked(Some(TypeVarId::Rigid(ref name))) if name == "shape")
            );
            assert!(matches!(device, DeviceType::Any));
        }
        other => panic!("应解析为 Tensor，实得 {other:?}"),
    }
}

#[test]
fn function_and_tuple_types() {
    assert_eq!(
        type_of("(int, string)"),
        Type::Tuple(vec![Box::new(Type::Int), Box::new(Type::String)])
    );
    assert_eq!(type_of("()"), Type::Tuple(Vec::new()));
    match type_of("fn(int, string) -> bool io, async") {
        Type::Arrow(first, second, row) => {
            assert_eq!(first.as_ref(), &Type::Int);
            match second.as_ref() {
                Type::Arrow(param, ret, inner_row) => {
                    assert_eq!(param.as_ref(), &Type::String);
                    assert_eq!(ret.as_ref(), &Type::Bool);
                    assert_eq!(inner_row.labels(), vec!["io", "async"]);
                }
                other => panic!("expected inner arrow, got {other:?}"),
            }
            assert_eq!(row.labels(), vec!["io", "async"]);
        }
        other => panic!("expected function type, got {other:?}"),
    }

    let mut effects = HashSet::new();
    effects.insert("Ask".to_string());
    let declared = HashSet::new();
    let green = parse("let x: fn(fn(int) -> int) -> int Ask = y\n");
    let node = first_type_ref(&green).expect("TypeRef");
    let ty = parse_type_ast(node, &TypeCtx::new(&[], &declared).with_effects(&effects))
        .expect("custom effect label in function type")
        .into_type();
    assert!(matches!(ty, Type::Arrow(_, _, _)));
}

#[test]
fn generic_parameters_and_declared_names() {
    let generics = vec!["T".to_string()];
    let mut declared = HashSet::new();
    declared.insert("McpTool".to_string());
    let ctx = TypeCtx::new(&generics, &declared);
    let green = parse("let x: T = 1\n");
    let node = first_type_ref(&green).expect("TypeRef");
    assert_eq!(
        parse_type_ast(node, &ctx)
            .expect("valid type syntax")
            .into_type(),
        Type::TypeVar(TypeVarId::Rigid("T".to_string()))
    );

    let green = parse("let x: McpTool = y\n");
    let node = first_type_ref(&green).expect("TypeRef");
    assert_eq!(
        parse_type_ast(node, &ctx)
            .expect("valid type syntax")
            .into_type(),
        Type::Trait {
            name: "McpTool".to_string(),
            generics: Vec::new()
        }
    );

    let green = parse("let x: ImportedThing = y\n");
    let node = first_type_ref(&green).expect("TypeRef");
    match parse_type_ast(node, &ctx)
        .expect("valid type syntax")
        .into_type()
    {
        Type::Concrete {
            name,
            generics,
            traits,
        } => {
            assert_eq!(name, "ImportedThing");
            assert!(generics.is_empty() && traits.is_empty());
        }
        other => panic!("未声明的名字应保留为 Concrete，实得 {other:?}"),
    }
}

#[test]
fn every_repo_type_annotation_parses() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "mora") {
                out.push(path);
            }
        }
    }
    let root_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for sub in ["std", "examples", "test_data"] {
        walk(&root_dir.join(sub), &mut files);
    }
    assert!(files.len() >= 20, "样本文件过少: {}", files.len());

    let mut total = 0usize;
    let mut unknown = 0usize;
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read");
        let green = parse(&source);
        let declared = declared_type_names(&green);
        let mut refs = Vec::new();
        collect_type_refs(&green, &mut refs, false);
        let ctx = TypeCtx::new(&[], &declared);
        for (node, allow_field_metadata) in refs {
            let parsed = if allow_field_metadata {
                parse_type_ast_with_metadata(node, &ctx, true)
            } else {
                parse_type_ast(node, &ctx)
            };
            let ty = parsed
                .unwrap_or_else(|error| panic!("{}: {error:?}", path.display()))
                .into_type();
            total += 1;
            if matches!(ty, Type::Unknown) {
                unknown += 1;
                eprintln!("Unknown type in {}: {:?}", path.display(), node.to_text());
            }
        }
    }
    assert!(total >= 100, "类型注解数量异常偏少: {total}");
    assert_eq!(unknown, 0, "{total} 个注解中有 {unknown} 个解析为 Unknown");
}

#[test]
fn bare_channel_and_task_handle_are_rejected_with_e2002_and_bad_device_never_yields_any() {
    for bare in ["channel", "task_handle", "taskhandle", "TaskHandle"] {
        let green = parse(&format!("let x: {bare} = 1\n"));
        let node = first_type_ref(&green).expect("TypeRef");
        let err = parse_type_ast(node, &TypeCtx::empty())
            .expect_err("bare container type must be rejected");
        assert_eq!(err.code, "E2002", "{bare}: {err:?}");
        assert!(
            err.message.contains("generic type argument"),
            "{bare}: {err:?}"
        );
    }

    for invalid_device in [
        "Tensor<f32, [2], Unknown>",
        "Tensor<f32, [2], Error>",
        "Tensor<f32, [2], 123>",
    ] {
        let green = parse(&format!("let x: {invalid_device} = 1\n"));
        let node = first_type_ref(&green).expect("TypeRef");
        let err = parse_type_ast(node, &TypeCtx::empty())
            .expect_err("invalid tensor device must fail closed");
        assert_eq!(err.code, "E2001", "{invalid_device}: {err:?}");
    }

    assert!(matches!(
        type_of("Tensor<f32, [2], any>"),
        Type::Tensor {
            device: DeviceType::Any,
            ..
        }
    ));
}
