//! R3-5 contracts for trait coherence, deterministic dispatch, and effect rows.

use std::collections::BTreeSet;

use mora::common::types::{EffectRow, Type};
use mora::hir::{HirExpr, HirExprKind, HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir};
use mora::test_support::TestModuleSyntaxProjection;
use mora::typeck::hir_hm::{HirInferOutput, infer_program, infer_program_with_imported};
use mora::typeck::modules::graph::{ModuleGraph, ModuleGraphError};
use mora::typeck::modules::hir::collect_imported_symbols_hir;
use mora::typeck::solver::row::{FreshVars, apply_row, rename_row, unify_row};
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

fn messages(errors: &[mora::common::type_error::TypeError]) -> Vec<String> {
    errors.iter().map(|error| error.message.clone()).collect()
}

fn labels(row: &EffectRow) -> BTreeSet<String> {
    row.labels().into_iter().map(str::to_string).collect()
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
    match ModuleGraph::from_sources(&TestModuleSyntaxProjection, sources) {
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
    let (_, local) = infer("trait T {\n}\nstruct A {\n}\nimpl T for A {\n}\nimpl T for A {\n}\n");
    assert!(
        messages(&local.errors)
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "local duplicate impl must be rejected: {:?}",
        local.errors
    );

    let errors = graph_errors(&[
        ("api", "pub trait T {\n}\npub struct A {\n}\n"),
        ("left", "mod \"api\"\npub impl T for A {\n}\n"),
        ("right", "mod \"api\"\npub impl T for A {\n}\n"),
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
    let (_, annotated) = infer("fn f() -> int io, async, io {\n  return 1\n}\n");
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

    let (_, impure) = infer("fn f() -> int pure {\n  return perform io()\n}\n");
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
fn declared_effect_row_survives_inference_and_import() {
    let (_, output) = infer("fn f() -> int io {\n  return 1\n}\n");
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    let row = output.fn_effect_rows.get("f").expect("function row");
    assert_eq!(labels(row), BTreeSet::from(["io".to_string()]));

    let root = parse("mod \"declared\"\n");
    let modules = std::collections::HashMap::from([(
        "declared".to_string(),
        "pub fn f() -> int io {\n  return 1\n}\n".to_string(),
    )]);
    let (symbols, errors) = collect_imported_symbols_hir(&root, Some(&modules));
    assert!(errors.is_empty(), "{errors:?}");
    let exported = symbols.fn_effect_rows.get("f").expect("exported row");
    assert_eq!(labels(exported), BTreeSet::from(["io".to_string()]));
}

#[test]
fn handlers_compute_the_unordered_residual_effect_row() {
    let source = r#"
fn f() -> int io {
  return handle async {
    perform io()
    perform async()
    perform io()
  } { 0 }
}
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
    let (_, local) = infer("effect Clash(): int\nstruct Clash {\n}\n");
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
        ("types", "pub struct Clash {\n}\n"),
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
trait Label {
  fn label(self) -> string io
}
impl Label for number {
  fn label(self) -> string pure {
    return "number"
  }
}
impl Label for int {
  fn label(self) -> string io {
    return perform io()
  }
}
fn f() -> string pure {
  let n = 1
  return n.label()
}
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
    let graph = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[(
            "api",
            r#"
pub trait Render {
  fn render(self, suffix: string) -> string io, async
}
pub struct Widget {
  value: int
}
pub impl Render for Widget {
  fn render(self, suffix: string) -> string async, io, async {
    return perform io()
  }
}
pub trait Read<T> {
  fn read(self) -> T
}
pub struct Holder<T> {
  value: T
}
pub impl<T> Read<T> for Holder<T> {
  fn read(self) -> T {
    return self.value
  }
}
pub trait DefaultRender {
  fn render(self) -> string io {
    return perform io()
  }
}
pub struct DefaultWidget {
}
pub impl DefaultRender for DefaultWidget {
}
pub fn decorate(value: string) -> string async, io, async {
  return value
}
"#,
        )],
    )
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
mod "api"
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
                mutable: false,
                value:
                    Some(HirExpr {
                        kind: HirExprKind::MethodCall { .. },
                        ..
                    }),
                ..
            } => {
                let HirStmtKind::Let {
                    mutable: false,
                    value: Some(expr),
                    ..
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
trait A {
  fn value(self) -> int pure {
    return 1
  }
}
trait B {
  fn value(self) -> int io
}
impl A for int {
}
impl B for number {
  fn value(self) -> int io {
    return perform io()
  }
}
fn f() -> int pure {
  let n = 1
  return n.value()
}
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
trait Parent {
  fn value(self) -> int io {
    return perform io()
  }
}
trait Child: Parent {
}
struct S {
}
impl Child for S {
}
fn f() -> int pure {
  let s = S()
  return s.value()
}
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
                mutable: false,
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
trait Parent {
  fn value(self) -> int io
}
trait Child: Parent {
}
struct S {
}
impl Parent for S {
  fn value(self) -> int io {
    return perform io()
  }
}
impl Child for S {
  fn value(self) -> int pure {
    return 1
  }
}
fn f() -> int pure {
  let s = S()
  return s.value()
}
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
        "trait Read<T> {\n  fn read(self) -> int {\n    return 1\n  }\n}\nstruct Holder<T> {\n  value: T\n}\nimpl<T> Read<T> for Holder<T> {\n}\nimpl<U> Read<U> for Holder<U> {\n}\n",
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
            "pub trait Read<T> {\n  fn read(self) -> int {\n    return 1\n  }\n}\npub struct Holder<T> {\n  value: T\n}\n",
        ),
        (
            "left",
            "mod \"api\"\npub impl<T> Read<T> for Holder<T> {\n}\n",
        ),
        (
            "right",
            "mod \"api\"\npub impl<U> Read<U> for Holder<U> {\n}\n",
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
trait Read<T> {
  fn read(self) -> T
}
struct Holder<T> {
  value: T
}
impl Read<int> for Holder<int> {
  fn read(self) -> int {
    return self.value
  }
}
impl Read<string> for Holder<string> {
  fn read(self) -> string {
    return self.value
  }
}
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
    let graph = ModuleGraph::from_sources(&TestModuleSyntaxProjection, &[
        (
            "api",
            "pub trait Read<T> {\n  fn read(self) -> T\n}\npub struct Holder<T> {\n  value: T\n}\n",
        ),
        (
            "impls",
            "mod \"api\"\npub impl Read<int> for Holder<int> {\n  fn read(self) -> int {\n    return self.value\n  }\n}\npub impl Read<string> for Holder<string> {\n  fn read(self) -> string {\n    return self.value\n  }\n}\n",
        ),
    ])
    .expect("distinct generic impl exports must resolve");
    let symbols = graph
        .imported_symbols(graph.root())
        .expect("imported generic impl symbols");
    assert_eq!(symbols.impl_records.len(), 2);
    assert_eq!(symbols.trait_impl_methods.len(), 2);

    let root = parse(
        "mod \"api\"\nmod \"impls\"\nlet int_holder = Holder(value = 1)\nlet int_value = int_holder.read()\nlet string_holder = Holder(value = \"ok\")\nlet string_value = string_holder.read()\n",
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
            "pub trait T {\n}\npub struct A {\n}\n".to_string(),
        ),
        (
            "left".to_string(),
            "mod \"api\"\npub impl T for A {\n}\n".to_string(),
        ),
        (
            "bad".to_string(),
            "mod \"api\"\npub impl T for A {\n}\npub impl T for A {\n}\n".to_string(),
        ),
    ]);
    let root_local = parse("mod \"left\"\nimpl T for A {\n}\n");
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
            "pub trait Read<T> {\n  fn read(self) -> int {\n    return 1\n  }\n}\npub struct Holder<T> {\n  value: T\n}\n"
                .to_string(),
        ),
        (
            "bad".to_string(),
            "mod \"api\"\npub impl<T> Read<T> for Holder<T> {\n}\npub impl<U> Read<U> for Holder<U> {\n}\n"
                .to_string(),
        ),
    ]);
    let imported_local = parse("mod \"bad\"\n");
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
        "trait Pair<A, B> {\n  fn combine(self, a: A, b: B) -> int {\n    return 1\n  }\n}\nstruct Holder<A, B> {\n  first: A\n  second: B\n}\nimpl<Z, A> Pair<Z, A> for Holder<Z, A> {\n}\nimpl<B, Y> Pair<B, Y> for Holder<B, Y> {\n}\n",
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
            "pub trait Pair<A, B> {\n  fn combine(self, a: A, b: B) -> int {\n    return 1\n  }\n}\npub struct Holder<A, B> {\n  first: A\n  second: B\n}\n",
        ),
        (
            "left",
            "mod \"api\"\npub impl<Z, A> Pair<Z, A> for Holder<Z, A> {\n}\n",
        ),
        (
            "right",
            "mod \"api\"\npub impl<B, Y> Pair<B, Y> for Holder<B, Y> {\n}\n",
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
trait Read<T> {
  fn read(self) -> T io
}
struct Holder<T> {
  value: T
}
impl Read<int> for Holder<int> {
  fn read(self) -> int pure {
    return self.value
  }
}
impl Read<string> for Holder<string> {
  fn read(self) -> string io {
    return perform io()
  }
}
fn read_int() -> int pure {
  let holder = Holder(value = 1)
  return holder.read()
}
fn read_string() -> string pure {
  let holder = Holder(value = "ok")
  return holder.read()
}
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
trait Parent {
  fn value(self) -> int io {
    return perform io()
  }
}
trait Child: Parent {
}
struct Holder<T> {
  value: T
}
impl Child for Holder<int> {
  fn value(self) -> int pure {
    return 1
  }
}
impl Child for Holder<string> {
}
fn pure_int() -> int pure {
  let holder = Holder(value = 1)
  return holder.value()
}
fn pure_string() -> int pure {
  let holder = Holder(value = "ok")
  return holder.value()
}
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
    let graph = ModuleGraph::from_sources(
        &TestModuleSyntaxProjection,
        &[(
            "api",
            r#"
pub struct Holder<T> {
  value: T
}
pub impl Holder<int> {
  fn get(self) -> int pure {
    return self.value
  }
}
pub impl Holder<string> {
  fn get(self) -> string io {
    return perform io()
  }
}
"#,
        )],
    )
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
mod "api"
let int_holder = Holder(value = 1)
let int_value = int_holder.get()
let string_holder = Holder(value = "ok")
let string_value = string_holder.get()
fn pure_int() -> int pure {
  let holder = Holder(value = 1)
  return holder.get()
}
fn pure_string() -> string pure {
  let holder = Holder(value = "ok")
  return holder.get()
}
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
fn fresh_row_variables_do_not_alias_user_names() {
    let mut fresh = FreshVars::new();
    let left = rename_row(&EffectRow::Var("left".into()), &mut fresh);
    let right = rename_row(&EffectRow::Var("right".into()), &mut fresh);
    assert_ne!(left, right);
    for row in [left, right] {
        let EffectRow::Var(name) = row else {
            panic!("renamed row must remain a variable");
        };
        assert!(!matches!(name.as_str(), "left" | "right" | "rho"));
    }
}

#[test]
fn generic_trait_arguments_with_one_receiver_shape_are_ambiguous() {
    let source = r#"
trait R<T> {
  fn go(self) -> int io
}
struct Holder {
}
impl R<int> for Holder {
  fn go(self) -> int pure {
    return 1
  }
}
impl R<string> for Holder {
  fn go(self) -> int io {
    return perform io()
  }
}
fn f() -> int pure {
  let holder = Holder()
  return holder.go()
}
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
trait R {
  fn go(self) -> int io {
    return 1
  }
}
struct Holder {
}
impl R for Holder {
  fn go(self) -> int io {
    return perform io()
  }
}
fn f() -> int pure {
  let holder: dyn R = Holder()
  return holder.go()
}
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
trait T {
  fn go(self) -> int io
}
struct H {
}
impl<A> T for H {
  fn go(self) -> int pure {
    return 1
  }
}
impl<A, B> T for H {
  fn go(self) -> int io {
    return perform io()
  }
}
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
            "pub trait T {\n  fn go(self) -> int io\n}\npub struct H {\n}\n",
        ),
        (
            "left",
            "mod \"api\"\npub impl<A> T for H {\n  fn go(self) -> int pure {\n    return 1\n  }\n}\n",
        ),
        (
            "right",
            "mod \"api\"\npub impl<A, B> T for H {\n  fn go(self) -> int io {\n    return perform io()\n  }\n}\n",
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
trait R<T> {
  fn go(self) -> int io {
    return perform io()
  }
}
struct Holder {
}
impl R<int> for Holder {
  fn go(self) -> int pure {
    return 1
  }
}
impl R<string> for Holder {
}
fn f() -> int pure {
  let holder = Holder()
  return holder.go()
}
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
trait T<A> {
  fn go(self) -> int io
}
struct H<A> {
}
impl<A> T<A> for H<A> {
  fn go(self) -> int pure {
    return 1
  }
}
impl<A, B> T<B> for H<A> {
  fn go(self) -> int io {
    return perform io()
  }
}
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
            "pub trait T<A> {\n  fn go(self) -> int io\n}\npub struct H<A> {\n}\n",
        ),
        (
            "left",
            "mod \"api\"\npub impl<A> T<A> for H<A> {\n  fn go(self) -> int pure {\n    return 1\n  }\n}\n",
        ),
        (
            "right",
            "mod \"api\"\npub impl<A, B> T<B> for H<A> {\n  fn go(self) -> int io {\n    return perform io()\n  }\n}\n",
        ),
    ]);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "cross-module structurally overlapping impls must conflict: {errors:?}"
    );
}

#[test]
fn trait_method_table_distinguishes_omitted_and_explicit_any_returns_and_container_impls_stay_polymorphic()
 {
    use mora::typeck::trait_methods::TraitMethodTable;

    // 1. TraitMethodTable distinguishes omitted return types (None) from explicit `-> any`.
    let mut table = TraitMethodTable::new();
    table.register_trait(
        "Named",
        vec![
            ("omitted".to_string(), None),
            ("dynamic".to_string(), Some(Type::Any)),
        ],
    );
    assert_eq!(table.method_names("Named"), vec!["omitted", "dynamic"]);
    assert_eq!(table.trait_method("Named", "omitted"), None);
    assert_eq!(table.trait_method("Named", "dynamic"), Some(&Type::Any));
    let receiver = Type::TraitObject {
        trait_name: "Named".to_string(),
        generics: Vec::new(),
    };
    assert_eq!(table.resolve_for_receiver(&receiver, "omitted"), None);
    assert_eq!(
        table.resolve_for_receiver(&receiver, "dynamic"),
        Some(Type::Any)
    );

    // 2. Unparameterized container impl targets bind rigid params instead of Type::Any
    //    and dispatch cleanly on concrete list/dict values.
    let container_impl_src = r#"
trait Show {
  fn describe(self) -> string
}
impl Show for list {
  fn describe(self) -> string {
    return "list"
  }
}
impl Show for dict {
  fn describe(self) -> string {
    return "dict"
  }
}
let a: string = [1, 2].describe()
let b: string = {"k": 1}.describe()
"#;
    let (program, output) = infer(container_impl_src);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(binding_type(&program, &output, "a"), Some(Type::String));
    assert_eq!(binding_type(&program, &output, "b"), Some(Type::String));

    // 3. Runtime scalar `.to_dtype(var)` returns a closed numeric scalar union, not Type::Any.
    let (_, bad_cast) = infer("let dt = \"f16\"\nlet bad: string = 1.to_dtype(target=dt)\n");
    assert!(
        !bad_cast.errors.is_empty(),
        "runtime scalar .to_dtype(var) must not degrade to Any and unify with string"
    );
}
