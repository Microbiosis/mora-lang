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

fn open_tail(row: &EffectRow) -> Option<&str> {
    match row {
        EffectRow::Empty => None,
        EffectRow::Var(name) => Some(name),
        EffectRow::Cons(_, tail) => open_tail(tail),
    }
}

fn binding_type(program: &HirProgram, output: &HirInferOutput, name: &str) -> Option<Type> {
    program.stmts.iter().find_map(|stmt| match &stmt.kind {
        HirStmtKind::Let { name: binding, .. } if binding == name => {
            output.results.binding(stmt.id()).cloned()
        }
        _ => None,
    })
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
                .iter()
                .find_map(|(key, row)| match key {
                    mora::typeck::rules::traits::MethodEffectKey::Impl(key)
                        if key.trait_name == "Render"
                            && key.target_type == "Widget"
                            && key.method == "render" =>
                    {
                        Some(row)
                    }
                    _ => None,
                })
                .expect("impl method row")
        ),
        BTreeSet::from(["async".to_string(), "io".to_string()])
    );
    assert_eq!(
        labels(
            symbols
                .method_effect_rows
                .get(
                    &mora::typeck::rules::traits::MethodEffectKey::trait_default(
                        "DefaultRender",
                        "render",
                    )
                )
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

#[test]
fn effect_dispatch_uses_the_resolved_explicit_method_over_an_unrelated_default() {
    let source = r#"
trait A
  task value(self): int ! pure
    return 1
  end
end
trait B
  task value(self): int ! io
end
impl A for int
end
impl B for number
  task value(self): int ! io
    return perform io()
  end
end
task f(): int ! pure
  let n = 1
  return n.value()
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| { message.contains("forbidden effect") && message.contains("io") }),
        "the resolved explicit number impl must make the pure caller impure: {:?}",
        output.errors
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("int".into(), "value".into()))
                .expect("int dispatch")
        ),
        BTreeSet::from(["io".to_string()])
    );
}

#[test]
fn local_supertrait_defaults_project_effects_before_caller_and_boundary_checks() {
    let source = r#"
trait Parent
  task value(self): int ! io
    return perform io()
  end
end
trait Child: Parent
end
struct S
end
impl Child for S
end
task f(): int ! pure
  let s = S()
  return s.value()
end
let s = S()
let value = s.value()
"#;
    let (program, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| { message.contains("forbidden effect") && message.contains("io") }),
        "the pure caller must see the inherited default's io effect: {:?}",
        output.errors
    );
    let top_level_call = program
        .stmts
        .iter()
        .find_map(|stmt| match &stmt.kind {
            HirStmtKind::Let {
                name,
                value: Some(expr),
                ..
            } if name == "value" => Some(expr),
            _ => None,
        })
        .expect("top-level method call");
    assert_eq!(
        labels(
            output
                .results
                .expr_effect(top_level_call.id())
                .expect("top-level call effect row")
        ),
        BTreeSet::from(["io".to_string()]),
        "the boundary check must receive the inherited default's io row"
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("s".into(), "value".into()))
                .expect("concrete supertrait-default dispatch")
        ),
        BTreeSet::from(["io".to_string()])
    );
}

#[test]
fn effect_dispatch_does_not_merge_an_overridden_parent_impl() {
    let source = r#"
trait Parent
  task value(self): int ! io
end
trait Child: Parent
end
struct S
end
impl Parent for S
  task value(self): int ! io
    return perform io()
  end
end
impl Child for S
  task value(self): int ! pure
    return 1
  end
end
task f(): int ! pure
  let s = S()
  return s.value()
end
"#;
    let (_, output) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("s".into(), "value".into()))
                .expect("most-derived explicit dispatch")
        ),
        BTreeSet::new()
    );
}

#[test]
fn alpha_equivalent_blanket_impls_are_rejected_locally() {
    let (_, local) = infer(
        "trait Read<T>\n  task read(self): int\n    return 1\n  end\nend\n\
         struct Holder<T>\n  value: T\nend\n\
         impl<T> Read<T> for Holder<T>\nend\n\
         impl<U> Read<U> for Holder<U>\nend\n",
    );
    assert!(
        messages(&local.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "alpha-equivalent local blanket impls must be rejected: {:?}",
        local.errors
    );
}

#[test]
fn alpha_equivalent_blanket_impls_are_rejected_across_modules() {
    let errors = graph_errors(&[
        (
            "api",
            "export trait Read<T>\n  task read(self): int\n    return 1\n  end\nend\n\
             export struct Holder<T>\n  value: T\nend\n",
        ),
        (
            "left",
            "import \"api\"\nexport impl<T> Read<T> for Holder<T>\nend\n",
        ),
        (
            "right",
            "import \"api\"\nexport impl<U> Read<U> for Holder<U>\nend\n",
        ),
    ]);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "alpha-equivalent cross-module blanket impls must be rejected: {errors:?}"
    );
}

#[test]
fn distinct_generic_impl_identities_survive_local_dispatch() {
    let local_source = r#"
trait Read<T>
  task read(self): T
end
struct Holder<T>
  value: T
end
impl Read<int> for Holder<int>
  task read(self): int
    return self.value
  end
end
impl Read<string> for Holder<string>
  task read(self): string
    return self.value
  end
end
let int_holder = Holder(value = 1)
let int_value = int_holder.read()
let string_holder = Holder(value = "ok")
let string_value = string_holder.read()
"#;
    let (local_program, local) = infer(local_source);
    assert!(local.errors.is_empty(), "{:?}", local.errors);
    assert_eq!(
        binding_type(&local_program, &local, "int_value"),
        Some(Type::Int)
    );
    assert_eq!(
        binding_type(&local_program, &local, "string_value"),
        Some(Type::String)
    );
}

#[test]
fn distinct_generic_impl_identities_survive_imported_dispatch() {
    let graph = ModuleGraph::from_sources(&[
        (
            "api",
            "export trait Read<T>\n  task read(self): T\nend\n\
             export struct Holder<T>\n  value: T\nend\n",
        ),
        (
            "impls",
            "import \"api\"\n\
             export impl Read<int> for Holder<int>\n  task read(self): int\n    return self.value\n  end\nend\n\
             export impl Read<string> for Holder<string>\n  task read(self): string\n    return self.value\n  end\nend\n",
        ),
    ])
    .expect("distinct generic impl exports must resolve");
    let symbols = graph
        .imported_symbols(graph.root())
        .expect("imported generic impl symbols");
    assert_eq!(symbols.impl_records.len(), 2);
    assert_eq!(symbols.trait_impl_methods.len(), 2);

    let root = parse(
        "import \"api\"\nimport \"impls\"\n\
         let int_holder = Holder(value = 1)\nlet int_value = int_holder.read()\n\
         let string_holder = Holder(value = \"ok\")\nlet string_value = string_holder.read()\n",
    );
    let output = infer_program_with_imported(&root, symbols);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(binding_type(&root, &output, "int_value"), Some(Type::Int));
    assert_eq!(
        binding_type(&root, &output, "string_value"),
        Some(Type::String)
    );
}

#[test]
fn local_impls_are_checked_against_visible_imports() {
    let modules = std::collections::HashMap::from([
        (
            "api".to_string(),
            "export trait T\nend\nexport struct A\nend\n".to_string(),
        ),
        (
            "left".to_string(),
            "import \"api\"\nexport impl T for A\nend\n".to_string(),
        ),
        (
            "bad".to_string(),
            "import \"api\"\nexport impl T for A\nend\nexport impl T for A\nend\n".to_string(),
        ),
    ]);
    let root_local = parse("import \"left\"\nimpl T for A\nend\n");
    let output = mora::typeck::hir_hm::infer_program_with_modules(&root_local, Some(&modules));
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "a root-local impl must conflict with a visible imported impl: {:?}",
        output.errors
    );
}

#[test]
fn duplicate_impls_inside_one_imported_module_remain_distinct() {
    let modules = std::collections::HashMap::from([
        (
            "api".to_string(),
            "export trait Read<T>\n  task read(self): int\n    return 1\n  end\nend\n\
             export struct Holder<T>\n  value: T\nend\n"
                .to_string(),
        ),
        (
            "bad".to_string(),
            "import \"api\"\n\
             export impl<T> Read<T> for Holder<T>\nend\n\
             export impl<U> Read<U> for Holder<U>\nend\n"
                .to_string(),
        ),
    ]);
    let imported_local = parse("import \"bad\"\n");
    let output = mora::typeck::hir_hm::infer_program_with_modules(&imported_local, Some(&modules));
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "duplicate declarations inside one imported module must remain distinct: {:?}",
        output.errors
    );
}

#[test]
fn alpha_equivalent_two_binder_impls_are_rejected_locally() {
    let (_, output) = infer(
        "trait Pair<A, B>\n  task combine(self, a: A, b: B): int\n    return 1\n  end\nend\n\
         struct Holder<A, B>\n  first: A\n  second: B\nend\n\
         impl<Z, A> Pair<Z, A> for Holder<Z, A>\nend\n\
         impl<B, Y> Pair<B, Y> for Holder<B, Y>\nend\n",
    );
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "two-binder alpha-equivalent local impls must be rejected: {:?}",
        output.errors
    );
}

#[test]
fn alpha_equivalent_two_binder_default_only_impls_are_rejected_across_modules() {
    let errors = graph_errors(&[
        (
            "api",
            "export trait Pair<A, B>\n  task combine(self, a: A, b: B): int\n    return 1\n  end\nend\n\
             export struct Holder<A, B>\n  first: A\n  second: B\nend\n",
        ),
        (
            "left",
            "import \"api\"\nexport impl<Z, A> Pair<Z, A> for Holder<Z, A>\nend\n",
        ),
        (
            "right",
            "import \"api\"\nexport impl<B, Y> Pair<B, Y> for Holder<B, Y>\nend\n",
        ),
    ]);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "two-binder alpha-equivalent cross-module impls must be rejected: {errors:?}"
    );
}

#[test]
fn generic_impl_effect_rows_follow_the_receiver_instantiation() {
    let source = r#"
trait Read<T>
  task read(self): T ! ..e
end
struct Holder<T>
  value: T
end
impl Read<int> for Holder<int>
  task read(self): int ! pure
    return self.value
  end
end
impl Read<string> for Holder<string>
  task read(self): string ! io
    return perform io()
  end
end
task read_int(): int ! pure
  let holder = Holder(value = 1)
  return holder.read()
end
task read_string(): string ! pure
  let holder = Holder(value = "ok")
  return holder.read()
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("forbidden effect") && message.contains("io")),
        "the io string instantiation must reject a pure caller: {:?}",
        output.errors
    );
    assert!(
        !messages(&output.errors)
            .iter()
            .any(|message| message.contains("read_int") && message.contains("forbidden effect")),
        "the pure int instantiation must not inherit the string io row: {:?}",
        output.errors
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("holder<int>".into(), "read".into()))
                .expect("int generic dispatch")
        ),
        BTreeSet::new()
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("holder<string>".into(), "read".into()))
                .expect("string generic dispatch")
        ),
        BTreeSet::from(["io".to_string()])
    );
}

#[test]
fn generic_child_override_does_not_suppress_another_instantiations_default() {
    let source = r#"
trait Parent
  task value(self): int ! io
    return perform io()
  end
end
trait Child: Parent
end
struct Holder<T>
  value: T
end
impl Child for Holder<int>
  task value(self): int ! pure
    return 1
  end
end
impl Child for Holder<string>
end
task pure_int(): int ! pure
  let holder = Holder(value = 1)
  return holder.value()
end
task pure_string(): int ! pure
  let holder = Holder(value = "ok")
  return holder.value()
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("forbidden effect") && message.contains("io")),
        "the non-overridden instantiation must retain the inherited io default: {:?}",
        output.errors
    );
    assert!(
        !messages(&output.errors)
            .iter()
            .any(|message| message.contains("pure_int") && message.contains("forbidden effect")),
        "the pure child override must remain pure: {:?}",
        output.errors
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("holder<int>".into(), "value".into()))
                .expect("overridden generic dispatch")
        ),
        BTreeSet::new()
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("holder<string>".into(), "value".into()))
                .expect("inherited generic default dispatch")
        ),
        BTreeSet::from(["io".to_string()])
    );
}

#[test]
fn imported_inherent_generic_impls_keep_distinct_signatures_and_effects() {
    let graph = ModuleGraph::from_sources(&[(
        "api",
        r#"
export struct Holder<T>
  value: T
end
export impl Holder<int>
  task get(self): int ! pure
    return self.value
  end
end
export impl Holder<string>
  task get(self): string ! io
    return perform io()
  end
end
"#,
    )])
    .expect("generic inherent impl exports must resolve");
    let symbols = graph
        .imported_symbols(graph.root())
        .expect("imported inherent impl symbols");
    assert_eq!(
        symbols.inherent_impls.len(),
        2,
        "both generic inherent impl identities must survive import: {:?}",
        symbols.inherent_impls
    );

    let root = parse(
        r#"
import "api"
let int_holder = Holder(value = 1)
let int_value = int_holder.get()
let string_holder = Holder(value = "ok")
let string_value = string_holder.get()
task pure_int(): int ! pure
  let holder = Holder(value = 1)
  return holder.get()
end
task pure_string(): string ! pure
  let holder = Holder(value = "ok")
  return holder.get()
end
"#,
    );
    let output = infer_program_with_imported(&root, symbols);
    assert_eq!(binding_type(&root, &output, "int_value"), Some(Type::Int));
    assert_eq!(
        binding_type(&root, &output, "string_value"),
        Some(Type::String)
    );
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("forbidden effect") && message.contains("io")),
        "the imported string inherent impl must retain io: {:?}",
        output.errors
    );
    assert!(
        !messages(&output.errors)
            .iter()
            .any(|message| message.contains("pure_int") && message.contains("forbidden effect")),
        "the imported int inherent impl must remain pure: {:?}",
        output.errors
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("holder<int>".into(), "get".into()))
                .expect("imported int inherent dispatch")
        ),
        BTreeSet::new()
    );
    assert_eq!(
        labels(
            output
                .method_dispatch_rows
                .get(&("holder<string>".into(), "get".into()))
                .expect("imported string inherent dispatch")
        ),
        BTreeSet::from(["io".to_string()])
    );
}

#[test]
fn unrelated_open_effect_tails_get_a_fresh_non_user_identifier() {
    let source = r#"
task left(): int ! {..left}
  return 1
end
task right(): int ! {..right}
  return 2
end
task combined(): int ! {io, ..rho}
  let a = left()
  let b = right()
  return a + b
end
"#;
    let (_, output) = infer(source);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let row = output.fn_effect_rows.get("combined").expect("combined row");
    assert_eq!(labels(row), BTreeSet::from(["io".to_string()]));
    let tail = open_tail(row).expect("fresh open tail");
    assert!(
        !matches!(tail, "rho" | "left" | "right"),
        "fresh tail aliased a user row: {tail}"
    );
}

#[test]
fn generic_trait_arguments_with_one_receiver_shape_are_ambiguous() {
    let source = r#"
trait R<T>
  task go(self): int ! ..e
end
struct Holder
end
impl R<int> for Holder
  task go(self): int ! pure
    return 1
  end
end
impl R<string> for Holder
  task go(self): int ! io
    return perform io()
  end
end
task f(): int ! pure
  let holder = Holder()
  return holder.go()
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("ambiguous method 'go'")),
        "trait generic arguments must disambiguate impl identity instead of impl_key order: {:?}",
        output.errors
    );
}

#[test]
fn dyn_trait_effects_combine_default_and_explicit_override_rows() {
    let source = r#"
trait R
  task go(self): int ! ..e
    return 1
  end
end
struct Holder
end
impl R for Holder
  task go(self): int ! io
    return perform io()
  end
end
task f(): int ! pure
  let holder: dyn R = Holder()
  return holder.go()
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("forbidden effect") && message.contains("io")),
        "dynamic dispatch must retain an explicit io override beside a pure default: {:?}",
        output.errors
    );
}

#[test]
fn overlapping_impl_binder_arities_are_rejected_locally() {
    let source = r#"
trait T
  task go(self): int ! ..e
end
struct H
end
impl<A> T for H
  task go(self): int ! pure
    return 1
  end
end
impl<A, B> T for H
  task go(self): int ! io
    return perform io()
  end
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "different binder arities still overlap and must conflict: {:?}",
        output.errors
    );
}

#[test]
fn overlapping_impl_binder_arities_are_rejected_across_modules() {
    let errors = graph_errors(&[
        (
            "api",
            "export trait T\n  task go(self): int ! ..e\nend\nexport struct H\nend\n",
        ),
        (
            "left",
            "import \"api\"\nexport impl<A> T for H\n  task go(self): int ! pure\n    return 1\n  end\nend\n",
        ),
        (
            "right",
            "import \"api\"\nexport impl<A, B> T for H\n  task go(self): int ! io\n    return perform io()\n  end\nend\n",
        ),
    ]);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "cross-module binder-arity overlap must conflict: {errors:?}"
    );
}

#[test]
fn explicit_impl_does_not_suppress_another_identitys_inherited_default() {
    let source = r#"
trait R<T>
  task go(self): int ! io
    return perform io()
  end
end
struct Holder
end
impl R<int> for Holder
  task go(self): int ! pure
    return 1
  end
end
impl R<string> for Holder
end
task f(): int ! pure
  let holder = Holder()
  return holder.go()
end
"#;
    let (_, output) = infer(source);
    let errors = messages(&output.errors);
    let ambiguous = errors
        .iter()
        .any(|message| message.contains("ambiguous method 'go'"));
    let forbidden = errors
        .iter()
        .any(|message| message.contains("forbidden effect") && message.contains("io"));
    assert!(
        ambiguous || forbidden,
        "an explicit pure impl must not suppress another identity's inherited io default: {errors:?}"
    );
}

#[test]
fn structurally_overlapping_generic_impls_are_rejected_locally() {
    let source = r#"
trait T<A>
  task go(self): int ! ..e
end
struct H<A>
end
impl<A> T<A> for H<A>
  task go(self): int ! pure
    return 1
  end
end
impl<A, B> T<B> for H<A>
  task go(self): int ! io
    return perform io()
  end
end
"#;
    let (_, output) = infer(source);
    assert!(
        messages(&output.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "structurally overlapping generic impls must conflict before dispatch: {:?}",
        output.errors
    );
}

#[test]
fn structurally_overlapping_generic_impls_are_rejected_across_modules() {
    let errors = graph_errors(&[
        (
            "api",
            "export trait T<A>\n  task go(self): int ! ..e\nend\nexport struct H<A>\nend\n",
        ),
        (
            "left",
            "import \"api\"\nexport impl<A> T<A> for H<A>\n  task go(self): int ! pure\n    return 1\n  end\nend\n",
        ),
        (
            "right",
            "import \"api\"\nexport impl<A, B> T<B> for H<A>\n  task go(self): int ! io\n    return perform io()\n  end\nend\n",
        ),
    ]);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "cross-module structurally overlapping impls must conflict: {errors:?}"
    );
}
