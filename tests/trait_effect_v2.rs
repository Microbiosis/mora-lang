//! R3-5 contracts for trait coherence, deterministic dispatch, and effect rows.

use std::collections::BTreeSet;

use mora::common::types::{EffectRow, Type};
use mora::hir::{HirExpr, HirExprKind, HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir};
use mora::typeck::hir_hm::{HirInferOutput, infer_program, infer_program_with_imported};
use mora::typeck::modules::graph::{ModuleGraph, ModuleGraphError};
use mora::typeck::modules::hir::collect_imported_symbols_hir;
use mora::typeck::solver::row::{apply_row, unify_row};
use mora::typeck::solver::unify::Substitution;

fn parse(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids)
        .unwrap_or_else(|errors| panic!("failed to parse {source:?}: {errors:?}"))
}

fn infer(source: &str) -> (HirProgram, HirInferOutput) {
    let program = parse(source);
    let output = infer_program(&program);
    (program, output)
}

fn messages(errors: &[mora::typeck::TypeError]) -> Vec<String> {
    errors.iter().map(|error| error.message.clone()).collect()
}

fn labels(row: &EffectRow) -> BTreeSet<String> {
    row.labels().into_iter().map(str::to_string).collect()
}

fn has_open_tail(row: &EffectRow) -> bool {
    match row {
        EffectRow::Empty => false,
        EffectRow::Var(_) => true,
        EffectRow::Cons(_, tail) => has_open_tail(tail),
    }
}

fn arrow_row(ty: &Type) -> Option<&EffectRow> {
    match ty {
        Type::ForAll(_, inner) => arrow_row(inner),
        Type::Arrow(_, _, row) => Some(row),
        _ => None,
    }
}

fn graph_errors(sources: &[(&str, &str)]) -> Vec<String> {
    match ModuleGraph::from_sources(sources) {
        Ok(_) => Vec::new(),
        Err(errors) => errors
            .into_iter()
            .map(|error| match error {
                ModuleGraphError::Type(error) => error.message,
                ModuleGraphError::Syntax(error) => error.message,
            })
            .collect(),
    }
}

#[test]
fn duplicate_impl_coherence_is_rejected_locally_and_across_modules() {
    let (_, local) = infer("trait T\nend\nstruct A\nend\nimpl T for A\nend\nimpl T for A\nend\n");
    assert!(
        messages(&local.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "local duplicate impl must be rejected: {:?}",
        local.errors
    );

    let errors = graph_errors(&[
        ("api", "export trait T\nend\nexport struct A\nend\n"),
        ("left", "import \"api\"\nexport impl T for A\nend\n"),
        ("right", "import \"api\"\nexport impl T for A\nend\n"),
    ]);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "cross-module duplicate impl must be rejected: {errors:?}"
    );
}

#[test]
fn function_effect_rows_infer_annotations_and_reject_pure_perform() {
    let (_, annotated) = infer("task f(): int ! io, async, io\n  return 1\nend\n");
    assert!(annotated.errors.is_empty(), "{:?}", annotated.errors);
    assert_eq!(
        labels(annotated.fn_effect_rows.get("f").expect("function row")),
        BTreeSet::from(["async".to_string(), "io".to_string()])
    );
    let signature = annotated
        .top_bindings
        .iter()
        .find(|(name, _)| name == "f")
        .map(|(_, ty)| ty)
        .expect("function signature");
    assert_eq!(
        labels(arrow_row(signature).expect("arrow row")),
        BTreeSet::from(["async".to_string(), "io".to_string()])
    );

    let (_, impure) = infer("task f(): int ! pure\n  return perform io()\nend\n");
    assert!(
        messages(&impure.errors)
            .iter()
            .any(|message| message.contains("forbidden effect") && message.contains("io")),
        "a pure annotation must reject perform io(): {:?}",
        impure.errors
    );
}

#[test]
fn effect_label_unification_is_unordered_deduplicated_and_residual() {
    let left = EffectRow::Cons(
        "io".into(),
        Box::new(EffectRow::Cons("async".into(), Box::new(EffectRow::Empty))),
    );
    let right = EffectRow::Cons(
        "async".into(),
        Box::new(EffectRow::Cons(
            "io".into(),
            Box::new(EffectRow::Cons("io".into(), Box::new(EffectRow::Empty))),
        )),
    );
    let mut subst = Substitution::new();
    unify_row(&left, &right, &mut subst).expect("label order and duplicates are immaterial");

    let open = EffectRow::Cons("io".into(), Box::new(EffectRow::Var("r".into())));
    unify_row(&open, &left, &mut subst).expect("open row binds only the missing labels");
    assert_eq!(
        labels(&apply_row(&open, &subst)),
        BTreeSet::from(["async".to_string(), "io".to_string()])
    );
}

#[test]
fn open_effect_row_tail_survives_inference_and_import() {
    let (_, output) = infer("task f(): int ! {io, ..r}\n  return 1\nend\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let row = output.fn_effect_rows.get("f").expect("function row");
    assert_eq!(labels(row), BTreeSet::from(["io".to_string()]));
    assert!(has_open_tail(row), "open row tail was erased: {row:?}");

    let root = parse("import \"open\"\n");
    let modules = std::collections::HashMap::from([(
        "open".to_string(),
        "export task f(): int ! {io, ..r}\n  return 1\nend\n".to_string(),
    )]);
    let (symbols, errors) = collect_imported_symbols_hir(&root, Some(&modules));
    assert!(errors.is_empty(), "{errors:?}");
    let exported = symbols.fn_effect_rows.get("f").expect("exported row");
    assert!(
        has_open_tail(exported),
        "export erased the row tail: {exported:?}"
    );
}

#[test]
fn handlers_compute_the_unordered_residual_effect_row() {
    let source = r#"
task f(): int ! io
  return handle async {
    perform io()
    perform async()
    perform io()
  } { 0 }
end
"#;
    let (program, output) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let handle = program
        .stmts
        .iter()
        .find_map(|stmt| match &stmt.kind {
            HirStmtKind::FnDef { body, .. } => match &body.kind {
                HirStmtKind::Block(stmts) => stmts.iter().find(|stmt| {
                    matches!(
                        &stmt.kind,
                        HirStmtKind::Return(Some(HirExpr {
                            kind: HirExprKind::Handle { .. },
                            ..
                        }))
                    )
                }),
                _ => None,
            },
            _ => None,
        })
        .expect("handle statement");
    let HirStmtKind::Return(Some(expr)) = &handle.kind else {
        unreachable!();
    };
    let row = output.results.expr_effect(expr.id()).expect("handle row");
    assert_eq!(labels(row), BTreeSet::from(["io".to_string()]));
}

#[test]
fn effect_and_type_names_cannot_collide_locally_or_across_modules() {
    let (_, local) = infer("effect Clash(): int\nstruct Clash\nend\n");
    assert!(
        messages(&local.errors)
            .iter()
            .any(|message| message.contains("Clash")
                && (message.contains("collision") || message.contains("conflict"))),
        "local effect/type collision must be rejected: {:?}",
        local.errors
    );

    let errors = graph_errors(&[
        ("effects", "effect Clash(): int\n"),
        ("types", "export struct Clash\nend\n"),
    ]);
    assert!(
        errors.iter().any(|message| message.contains("Clash")
            && (message.contains("collision") || message.contains("conflict"))),
        "cross-module effect/type collision must be rejected: {errors:?}"
    );
}

#[test]
fn concrete_method_effects_do_not_inherit_generic_number_effects() {
    let source = r#"
trait Label
  task label(self): string ! ..e
end
impl Label for number
  task label(self): string ! pure
    return "number"
  end
end
impl Label for int
  task label(self): string ! io
    return perform io()
  end
end
task f(): string ! pure
  let n = 1
  return n.label()
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| { message.contains("forbidden effect") && message.contains("io") }),
        "exact int dispatch must retain io so a pure caller is rejected: {:?}",
        output.errors
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("int".into(), "label".into()))
                .expect("int dispatch")
        ),
        BTreeSet::from(["io".to_string()])
    );
}

#[test]
fn cross_module_signatures_and_dispatch_keep_their_effect_rows() {
    let graph = ModuleGraph::from_sources(&[(
        "api",
        r#"
export trait Render
  task render(self, suffix: string): string ! io, async
end
export struct Widget
  value: int
end
export impl Render for Widget
  task render(self, suffix: string): string ! async, io, async
    return perform io()
  end
end
export trait Read<T>
  task read(self): T
end
export struct Holder<T>
  value: T
end
export impl<T> Read<T> for Holder<T>
  task read(self): T
    return self.value
  end
end
export trait DefaultRender
  task render(self): string ! io
    return perform io()
  end
end
export struct DefaultWidget
end
export impl DefaultRender for DefaultWidget
end
export task decorate(value: string): string ! async, io, async
  return value
end
"#,
    )])
    .expect("module graph must resolve");
    let symbols = graph
        .imported_symbols(graph.root())
        .expect("imported symbols");
    assert!(
        symbols
            .trait_impl_pairs
            .contains(&("Render".into(), "Widget".into()))
    );
    assert_eq!(
        labels(
            symbols
                .fn_effect_rows
                .get("decorate")
                .expect("function row")
        ),
        BTreeSet::from(["async".to_string(), "io".to_string()])
    );
    assert_eq!(
        labels(
            symbols
                .method_effect_rows
                .get(&("Render".into(), "Widget".into(), "render".into(),))
                .expect("impl method row")
        ),
        BTreeSet::from(["async".to_string(), "io".to_string()])
    );
    assert_eq!(
        labels(
            symbols
                .method_effect_rows
                .get(&(
                    "DefaultRender".into(),
                    "DefaultWidget".into(),
                    "render".into(),
                ))
                .expect("default method row")
        ),
        BTreeSet::from(["io".to_string()])
    );
    let render = symbols
        .trait_defs
        .get("Render")
        .expect("trait export")
        .methods
        .iter()
        .find(|method| method.name == "render")
        .expect("render contract");
    assert_eq!(render.params.len(), 1);
    assert_eq!(render.params[0].1, Type::String);
    assert_eq!(render.return_type, Type::String);
    assert_eq!(
        labels(render.effect_row.as_ref().expect("trait effect row")),
        BTreeSet::from(["async".to_string(), "io".to_string()])
    );

    let root = parse(
        r#"
import "api"
let widget = Widget(value = 1)
let rendered = widget.render("!")
let dynamic: dyn Render = widget
let dynamic_rendered = dynamic.render("?")
let holder = Holder(value = 42)
let value = holder.read()
let default_widget = DefaultWidget()
let default_rendered = default_widget.render()
let decorated = decorate("ok")
"#,
    );
    let output = infer_program_with_imported(&root, symbols);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let method_calls: Vec<&HirExpr> = root
        .stmts
        .iter()
        .filter_map(|stmt| match &stmt.kind {
            HirStmtKind::Let {
                value:
                    Some(HirExpr {
                        kind: HirExprKind::MethodCall { .. },
                        ..
                    }),
                ..
            } => {
                let HirStmtKind::Let {
                    value: Some(expr), ..
                } = &stmt.kind
                else {
                    unreachable!()
                };
                Some(expr)
            }
            _ => None,
        })
        .collect();
    assert_eq!(method_calls.len(), 4);
    for (call, owner) in method_calls
        .iter()
        .zip(["Render", "Render", "Read", "DefaultRender"])
    {
        let resolution = output
            .results
            .method_resolution(call.id())
            .expect("method resolution");
        assert_eq!(
            resolution.owner,
            mora::common::results::MethodOwner::Trait(owner.into())
        );
    }
    let bindings: Vec<&HirStmt> = root
        .stmts
        .iter()
        .filter(|stmt| matches!(stmt.kind, HirStmtKind::Let { .. }))
        .collect();
    for name in [
        "rendered",
        "dynamic_rendered",
        "default_rendered",
        "decorated",
    ] {
        let stmt = bindings
            .iter()
            .find(|stmt| {
                matches!(&stmt.kind,
            HirStmtKind::Let { name: binding, .. } if binding == name)
            })
            .expect("let binding");
        assert_eq!(
            output.results.binding(stmt.id()),
            Some(&Type::String),
            "{name}"
        );
    }
    let value = bindings
        .iter()
        .find(|stmt| {
            matches!(&stmt.kind,
        HirStmtKind::Let { name: binding, .. } if binding == "value")
        })
        .expect("value binding");
    assert_eq!(output.results.binding(value.id()), Some(&Type::Int));
}
