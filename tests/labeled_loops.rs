//! Contract tests for compile-time loop-label resolution and labeled jumps.

use std::sync::Arc;

use mora::error::MoraError;
use mora::hir::{HirStmtKind, NodeIdGen, parse_hir};
use mora::mir::control::{OptLevel, verify_program};
use mora::pipeline;
use mora::runtime::vm::{execute_program, run_main_task};
use mora::value::Value;

fn compile(source: &str) -> Result<pipeline::CompiledProgram, MoraError> {
    pipeline::compile_source(source, None, OptLevel::default())
}

fn compile_error(source: &str) -> String {
    compile(source)
        .expect_err("source must fail compilation")
        .to_string()
}

fn run(source: &str) -> Value {
    let compiled =
        compile(source).unwrap_or_else(|error| panic!("compile failed: {error}\n{source}"));
    verify_program(&compiled.control).expect("verify compiled control program");
    let (entry, modules) = compiled.into_runtime_parts();
    let mut core = mora::test_support::pipeline::runtime().with_precompiled_modules(modules);
    let program = Arc::new(entry);
    let (value, globals) =
        execute_program(Arc::clone(&program), &mut core).expect("execute program");
    run_main_task(program, globals, &mut core).expect("run main task");
    value
}

fn int(value: Value) -> i64 {
    match value {
        Value::Int(value) => value,
        other => panic!("expected int, got {other:?}"),
    }
}

#[test]
fn labeled_break_targets_nearest_visible_loop_and_cannot_cross_function() {
    let value = run("let n = 0\n\
         let i = 0\n\
         'outer: while i < 3 {\n\
           assign i = i + 1\n\
           loop {\n\
             assign n = n + 1\n\
             break 'outer\n\
           }\n\
         }\n\
         n");
    assert_eq!(
        int(value),
        1,
        "labeled break must exit the outer while immediately"
    );
}

#[test]
fn labeled_continue_targets_the_correct_loop() {
    let value = run("let n = 0\n\
         'outer: for x in [1, 2, 3] {\n\
           for y in [1, 2, 3] {\n\
             if y == 2 {\n\
               continue 'outer\n\
             }\n\
             assign n = n + 1\n\
           }\n\
         }\n\
         n");
    assert_eq!(
        int(value),
        3,
        "continue 'outer must advance the outer for loop"
    );
}

#[test]
fn nested_labels_resolve_to_the_nearest_visible_loop() {
    let value = run("let n = 0\n\
         'outer: for x in [1, 2] {\n\
           'outer: for y in [1, 2] {\n\
             if y == 2 {\n\
               break 'outer\n\
             }\n\
             assign n = n + 1\n\
           }\n\
           assign n = n + 10\n\
         }\n\
         n");
    assert_eq!(int(value), 22, "the inner shadowing label must win");
}

#[test]
fn label_and_variable_namespaces_do_not_collide() {
    let value = run("let outer = 7\n\
         'outer: for outer in [1, 2, 3] {\n\
           if outer == 2 {\n\
             break 'outer\n\
           }\n\
         }\n\
         outer");
    assert_eq!(
        int(value),
        7,
        "loop variable and label may share the same spelling"
    );
}

#[test]
fn cross_function_label_jumps_are_rejected() {
    let closure_error =
        compile_error("'outer: for x in [1] {\n  let f = fn() { break 'outer }\n}\n");
    assert!(
        closure_error.contains("cannot cross a function boundary"),
        "closure jump must report the function boundary: {closure_error}"
    );

    let sibling_error = compile_error(
        "task first()\n  'outer: for x in [1]\n  end\nend\n\
         task second()\n  break 'outer\nend\n",
    );
    assert!(
        sibling_error.contains("unresolved loop label 'outer"),
        "sibling function jump must not resolve the other function's label: {sibling_error}"
    );
}

#[test]
fn non_label_jump_suffixes_are_syntax_errors() {
    for source in [
        "break 1 + 2",
        "continue value",
        "break 'outer + 1",
        "continue 1",
    ] {
        let root = mora::syntax::parse(source);
        assert!(
            !root.diagnostics().is_empty(),
            "non-label suffix must produce a CST diagnostic: {source}"
        );
    }

    let root = mora::syntax::parse("return 1 + 2");
    assert!(
        root.diagnostics().is_empty(),
        "return expressions remain valid"
    );
}

#[test]
fn unlabeled_break_and_continue_behavior_is_unchanged() {
    assert_eq!(
        int(run(
            "let n = 0\nfor x in [1, 2, 3, 4, 5] {\n  if x == 3 { break }\n  assign n = n + 1\n}\nn"
        )),
        2
    );
    assert_eq!(
        int(run(
            "let n = 0\nfor x in [1, 2, 3, 4, 5] {\n  if x == 3 { continue }\n  assign n = n + x\n}\nn"
        )),
        12
    );
    assert_eq!(
        int(run(
            "let n = 0i\nlet k = 0i\nwhile k < 5i {\n  if k == 2i {\n    assign k = k + 1i\n    continue\n  }\n  assign n = n + 1\n  assign k = k + 1i\n}\nn"
        )),
        4
    );
}

#[test]
fn labeled_infinite_loop_break_runs_following_statement() {
    let value = run("let n = 0\n\
         'outer: loop {\n\
           assign n = n + 1\n\
           break 'outer\n\
         }\n\
         n + 7");
    assert_eq!(int(value), 8);
}

#[test]
fn hir_accepts_labeled_loops_and_jumps() {
    let source =
        "'outer: loop {\n  'inner: while true {\n    break 'outer\n    continue 'inner\n  }\n}\n";
    let mut ids = NodeIdGen::new();
    let program = parse_hir(source, &mut ids).expect("labeled HIR must lower");
    let HirStmtKind::While {
        label: outer_label,
        body,
        ..
    } = &program.stmts[0].kind
    else {
        panic!("outer loop must lower as a labeled while");
    };
    let HirStmtKind::Block(outer_body) = &body.kind else {
        panic!("loop body must be a block");
    };
    let HirStmtKind::While {
        label: inner_label,
        body: inner_body,
        ..
    } = &outer_body[0].kind
    else {
        panic!("inner loop must lower as a labeled while");
    };
    let HirStmtKind::Block(inner_body) = &inner_body.kind else {
        panic!("inner loop body must be a block");
    };
    let HirStmtKind::Break { label: break_label } = &inner_body[0].kind else {
        panic!("first jump must be break");
    };
    let HirStmtKind::Continue {
        label: continue_label,
    } = &inner_body[1].kind
    else {
        panic!("second jump must be continue");
    };
    assert!(outer_label.is_some() && inner_label.is_some());
    assert_ne!(
        outer_label, inner_label,
        "each label declaration needs its own identity"
    );
    assert_eq!(
        break_label, outer_label,
        "break must resolve to the outer label"
    );
    assert_eq!(
        continue_label, inner_label,
        "continue must resolve to the inner label"
    );
}

#[test]
fn unresolved_labels_fail_during_hir_lowering() {
    let mut ids = NodeIdGen::new();
    let errors = match parse_hir("break 'missing\n", &mut ids) {
        Err(errors) => errors,
        Ok(_) => panic!("unresolved label must fail HIR lowering"),
    };
    assert!(
        errors
            .iter()
            .any(|error| error.to_string().contains("unresolved loop label 'missing")),
        "diagnostic must name the unresolved label: {errors:?}"
    );
}

#[test]
fn unsupported_kernel_labels_fail_visibly() {
    let error = compile_error("kernel k()\n  'outer: for i in range(1)\n  end\nend\n");
    assert!(
        error.contains("labeled loops are not supported"),
        "kernel label must not be silently discarded: {error}"
    );
}

#[test]
fn parser_accepts_labels_only_on_loops() {
    for source in [
        "'outer: for x in [1] { break 'outer }",
        "'outer: while true { continue 'outer }",
        "'outer: loop { break 'outer }",
    ] {
        let root = mora::syntax::parse(source);
        assert!(
            root.diagnostics().is_empty(),
            "valid labeled loop rejected: {source}"
        );
    }

    for source in ["'outer: if true { }", "outer: loop { }", "'outer: return 1"] {
        let root = mora::syntax::parse(source);
        assert!(
            !root.diagnostics().is_empty(),
            "invalid label use accepted: {source}"
        );
    }
}
