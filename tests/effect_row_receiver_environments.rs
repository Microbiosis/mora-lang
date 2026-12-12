//! Regressions for effect-row receiver environments and inferred dispatch results.

use std::collections::BTreeSet;

use mora::common::types::EffectRow;
use mora::hir::id::NodeIdRef;
use mora::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use mora::hir::{HirExpr, HirExprKind, HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir};
use mora::typeck::hir_hm::{HirInferOutput, infer_program};

const LEAF_EFFECT_DEFS: &str = r#"
effect Eff(): int

struct Leaf {
  x: int
}

impl Leaf {
  fn touch(self) -> int Eff {
    return perform Eff()
  }
}
"#;

fn lower(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("HIR lowering failed: {errors:?}"))
}

fn infer(source: &str) -> (HirInferOutput, HirProgram) {
    let program = lower(source);
    let output = infer_program(&program);
    (output, program)
}

fn assert_no_errors(output: &HirInferOutput) {
    assert!(
        output.errors.is_empty(),
        "unexpected type errors: {:?}",
        output.errors
    );
}

fn assert_effect(output: &HirInferOutput, id: NodeIdRef, expected: &[&str]) {
    let row = output
        .results
        .expr_effect(id)
        .unwrap_or_else(|| panic!("missing expression effect row for {id:?}"));
    let actual: BTreeSet<String> = row.labels().into_iter().map(str::to_string).collect();
    let expected: BTreeSet<String> = expected.iter().map(|label| (*label).to_string()).collect();
    assert_eq!(
        actual, expected,
        "wrong direct effect row for {id:?}: {row:?}"
    );
}

fn fn_row<'a>(output: &'a HirInferOutput, name: &str) -> &'a EffectRow {
    output
        .fn_effect_rows
        .get(name)
        .unwrap_or_else(|| panic!("missing effect row for function {name}"))
}

fn fn_body<'a>(program: &'a HirProgram, name: &str) -> &'a HirStmt {
    program
        .stmts
        .iter()
        .find_map(|stmt| {
            let target = match &stmt.kind {
                HirStmtKind::Public { decl, .. } => decl.as_ref(),
                _ => stmt,
            };
            match &target.kind {
                HirStmtKind::FnDef {
                    name: candidate,
                    body,
                    ..
                } if candidate == name => Some(body.as_ref()),
                _ => None,
            }
        })
        .unwrap_or_else(|| panic!("missing function {name}"))
}

fn visit_expr<'a>(expr: &'a HirExpr, f: &mut impl FnMut(&'a HirExpr)) {
    f(expr);
    let mut children = Vec::new();
    children_of_expr(expr, &mut children);
    for child in children {
        match child {
            HirChildRef::Expr(child) => visit_expr(child, f),
            HirChildRef::Stmt(child) => visit_stmt(child, f),
        }
    }
}

fn visit_stmt<'a>(stmt: &'a HirStmt, f: &mut impl FnMut(&'a HirExpr)) {
    let mut children = Vec::new();
    children_of_stmt(stmt, &mut children);
    for child in children {
        match child {
            HirChildRef::Expr(child) => visit_expr(child, f),
            HirChildRef::Stmt(child) => visit_stmt(child, f),
        }
    }
}

fn method_calls_in_fn(program: &HirProgram, name: &str, method: &str) -> Vec<NodeIdRef> {
    let mut calls = Vec::new();
    visit_stmt(fn_body(program, name), &mut |expr| {
        if let HirExprKind::MethodCall {
            method: candidate, ..
        } = &expr.kind
            && candidate == method
        {
            calls.push(expr.id());
        }
    });
    calls
}

fn perform_ids(program: &HirProgram, effect: &str) -> Vec<NodeIdRef> {
    let mut ids = Vec::new();
    for stmt in &program.stmts {
        visit_stmt(stmt, &mut |expr| {
            if let HirExprKind::Perform {
                effect: candidate, ..
            } = &expr.kind
                && candidate == effect
            {
                ids.push(expr.id());
            }
        });
    }
    ids
}

#[test]
fn top_level_bindings_and_exports_feed_expression_effect_rows() {
    let source = format!(
        r#"{LEAF_EFFECT_DEFS}
struct Holder {{
  v: int
}}

impl Holder {{
  fn run(self) -> int Eff {{
    return perform Eff()
  }}
}}

fn mk() -> Holder {{
  return Holder(v = 1)
}}

{{export_prefix}}let h = mk()
h.run()
"#
    );
    for export_prefix in ["", "pub "] {
        let (output, program) = infer(&source.replace("{export_prefix}", export_prefix));
        assert_eq!(output.errors.len(), 1, "{:?}", output.errors);
        assert!(
            output.errors[0].message.contains("Eff"),
            "{:?}",
            output.errors
        );
        let mut run_calls = Vec::new();
        for stmt in &program.stmts {
            visit_stmt(stmt, &mut |expr| {
                if let HirExprKind::MethodCall { method, .. } = &expr.kind
                    && method == "run"
                {
                    run_calls.push(expr.id());
                }
            });
        }
        assert_eq!(run_calls.len(), 1);
        assert_effect(&output, run_calls[0], &["Eff"]);
    }
}

#[test]
fn non_iife_closure_inside_handle_has_its_own_ambient_set() {
    let source = r#"
effect Eff(): int

let f = handle Eff {
  fn() { perform Eff() }
} {
  fn() { 0 }
}
"#;
    let (output, program) = infer(source);
    assert_no_errors(&output);
    let performs = perform_ids(&program, "Eff");
    assert_eq!(performs.len(), 1);
    assert_effect(&output, performs[0], &["Eff"]);
}

#[test]
fn unannotated_closure_parameter_shadows_outer_receiver() {
    let source = format!(
        r#"{LEAF_EFFECT_DEFS}
fn outer(x: Leaf) {{
  let f = fn(x) {{ x.touch() }}
  return 0
}}
"#
    );
    let (output, program) = infer(&source);
    assert_no_errors(&output);
    let calls = method_calls_in_fn(&program, "outer", "touch");
    assert_eq!(calls.len(), 1);
    assert_effect(&output, calls[0], &[]);
    assert_eq!(fn_row(&output, "outer").labels(), Vec::<&str>::new());
}

#[test]
fn self_shadowing_let_initializer_uses_the_previous_binding() {
    let source = format!(
        r#"{LEAF_EFFECT_DEFS}
fn outer(l: Leaf) -> int Eff {{
  let l = l.touch()
  return l
}}
"#
    );
    let (output, program) = infer(&source);
    assert_no_errors(&output);
    let calls = method_calls_in_fn(&program, "outer", "touch");
    assert_eq!(calls.len(), 1);
    assert_effect(&output, calls[0], &["Eff"]);
    assert_eq!(fn_row(&output, "outer").labels(), vec!["Eff"]);
}

#[test]
fn chained_unannotated_returns_and_closure_captures_use_inferred_receivers() {
    let source = format!(
        r#"{LEAF_EFFECT_DEFS}
struct Holder {{
  leaf: Leaf
}}

impl Holder {{
  fn get_leaf(self) {{
    return self.leaf
  }}
}}

fn chained(h: Holder) -> int Eff {{
  return h.get_leaf().touch()
}}

fn capture(l: Leaf) {{
  let f = fn() {{ l.touch() }}
  return 0
}}
"#
    );
    let (output, program) = infer(&source);
    assert_no_errors(&output);

    let chained = method_calls_in_fn(&program, "chained", "touch");
    assert_eq!(chained.len(), 1);
    assert_effect(&output, chained[0], &["Eff"]);
    assert_eq!(fn_row(&output, "chained").labels(), vec!["Eff"]);

    let captured = method_calls_in_fn(&program, "capture", "touch");
    assert_eq!(captured.len(), 1);
    assert_effect(&output, captured[0], &["Eff"]);
    assert_eq!(fn_row(&output, "capture").labels(), Vec::<&str>::new());
}

#[test]
fn builtin_net_and_ext_method_chains_use_dispatch_return_types() {
    let source = r#"
fn builtin_chain() -> int async {
  return context().spawn(fn() { 1 }).join()
}

fn net_chain() -> string io, async {
  return tcp_listen("127.0.0.1:0").accept().read()
}

fn ext_chain() -> any io {
  return file.check_path("demo").join("child").touch()
}
"#;
    let (output, program) = infer(source);
    assert_no_errors(&output);

    let join = method_calls_in_fn(&program, "builtin_chain", "join");
    assert_eq!(join.len(), 1);
    assert_effect(&output, join[0], &["async"]);

    let read = method_calls_in_fn(&program, "net_chain", "read");
    assert_eq!(read.len(), 1);
    assert_effect(&output, read[0], &["async", "io"]);

    let touch = method_calls_in_fn(&program, "ext_chain", "touch");
    assert_eq!(touch.len(), 1);
    assert_effect(&output, touch[0], &["io"]);
}

#[test]
fn trait_object_self_and_unannotated_function_returns_feed_chains() {
    let source = format!(
        r#"{LEAF_EFFECT_DEFS}
struct Holder {{
  leaf: Leaf
}}

impl Holder {{
  fn get_leaf(self) {{
    return self.leaf
  }}

  fn self_leaf(self) -> Self {{
    return self
  }}
}}

trait Provider {{
  fn leaf(self) -> Leaf Eff
}}

impl Provider for Holder {{
  fn leaf(self) -> Leaf Eff {{
    perform Eff()
    return self.get_leaf()
  }}
}}

fn make_holder() {{
  return Holder(leaf = Leaf(x = 1))
}}

fn inferred_fn_chain() -> int Eff {{
  return make_holder().get_leaf().touch()
}}

fn self_chain(h: Holder) -> int Eff {{
  return h.self_leaf().get_leaf().touch()
}}

fn dyn_chain(h: Holder) -> int Eff {{
  let p: dyn Provider = h
  return p.leaf().touch()
}}
"#
    );
    let (output, program) = infer(&source);
    assert_no_errors(&output);

    for name in ["inferred_fn_chain", "self_chain", "dyn_chain"] {
        let calls = method_calls_in_fn(&program, name, "touch");
        assert_eq!(calls.len(), 1, "touch call in {name}");
        assert_effect(&output, calls[0], &["Eff"]);
        assert_eq!(fn_row(&output, name).labels(), vec!["Eff"]);
    }

    let trait_calls = method_calls_in_fn(&program, "dyn_chain", "leaf");
    assert_eq!(trait_calls.len(), 1);
    assert_effect(&output, trait_calls[0], &["Eff"]);
}
