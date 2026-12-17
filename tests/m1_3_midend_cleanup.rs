//! M1-3: legacy dyn instructions / Value variants removed, Pipe desugared to value call,
//! LoadDyn fails closed, exact integer indexing, verify error category, exhaustive match
//! dead-path termination, lock-free immutable globals, and retired eval/aggregate/builtins.

use std::sync::Arc;

use mora::error::MoraError;
use mora::hir::{HirCallee, HirExprKind, HirStmtKind, NodeIdGen, parse_hir};
use mora::mir::control::error::VerifyError;
use mora::mir::control::{
    BasicBlock, BlockId, CalleeTarget, ControlFunction, ControlInst, ControlProgram,
    ControlTerminator, FnId, FunctionKind, GlobalKind, OptLevel, SymbolTable, VReg,
};
use mora::runtime::value::Value;
use mora::runtime::vm::{GlobalCell, execute_program};
use mora::test_support::pipeline;

fn eval(src: &str) -> Value {
    let mut core = pipeline::runtime();
    let (prog, errors) =
        pipeline::compile_and_opt(src, Some(OptLevel::None)).expect("compile program");
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    let (val, _) = execute_program(Arc::new(prog), &mut core).expect("execute program");
    val
}

fn execute_source_err(src: &str) -> MoraError {
    let (prog, errors) =
        pipeline::compile_and_opt(src, Some(OptLevel::None)).expect("compile program");
    assert!(
        errors.is_empty(),
        "unexpected type errors before execution: {errors:?}"
    );
    let mut core = pipeline::runtime();
    execute_program(Arc::new(prog), &mut core).expect_err("execution must fail")
}

fn single_block_program(
    symbols: SymbolTable,
    n_regs: u32,
    insts: Vec<ControlInst>,
    terminator: ControlTerminator,
) -> ControlProgram {
    let inst_kill_masks = vec![Default::default(); insts.len()];
    ControlProgram {
        symbols,
        functions: vec![ControlFunction {
            id: FnId(0),
            name: None,
            kind: FunctionKind::Main,
            params: Vec::new(),
            param_has_default: Vec::new(),
            param_borrows: Vec::new(),
            upvalues: Vec::new(),
            shared_locals: Vec::new(),
            n_locals: 0,
            n_regs,
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: Vec::new(),
                insts,
                inst_kill_masks,
                terminator,
                term_kill_mask: Default::default(),
            }],
            entry: BlockId(0),
            handler_k_slot: None,
            handler_arg_slots: Vec::new(),
        }],
        entry: FnId(0),
        globals: Vec::new(),
    }
}

#[test]
fn m1_3_legacy_control_inst_and_value_variants_are_removed() {
    let root = env!("CARGO_MANIFEST_DIR");
    let inst_src = std::fs::read_to_string(format!("{root}/src/mir/control/ir/inst.rs"))
        .expect("read inst.rs");
    for forbidden in ["DefineDyn", "AssignDyn", "EvalAssert", "Pipe {"] {
        assert!(
            !inst_src.contains(forbidden),
            "inst.rs must not retain legacy instruction {forbidden}"
        );
    }

    let value_src = std::fs::read_to_string(format!("{root}/src/runtime/value/mod.rs"))
        .expect("read value/mod.rs");
    let enum_start = value_src
        .find("pub enum Value {")
        .expect("Value enum declaration");
    let enum_end = value_src[enum_start..]
        .find("impl PartialEq for Value")
        .expect("PartialEq impl after Value enum");
    let value_enum = &value_src[enum_start..enum_start + enum_end];
    for forbidden in ["Compose", "Partial", "Curry", "Cons"] {
        let retained = value_enum.lines().any(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with(&format!("{forbidden}("))
                || trimmed.starts_with(&format!("{forbidden} {{"))
                || trimmed.starts_with(&format!("{forbidden},"))
        });
        assert!(
            !retained,
            "Value enum must not retain legacy variant {forbidden}"
        );
    }

    let closure_start = value_src
        .find("    Closure {")
        .expect("Closure variant declaration");
    let closure_end = value_src[closure_start..]
        .find("\n    },")
        .expect("Closure variant end");
    let closure_block = &value_src[closure_start..closure_start + closure_end + 7];
    assert!(
        !closure_block.contains("params:"),
        "Value::Closure must not allocate parameter names: {closure_block}"
    );

    let builtins_src = std::fs::read_to_string(format!("{root}/src/common/builtins/mod.rs"))
        .expect("read common/builtins/mod.rs");
    assert!(
        !builtins_src.contains("MergeStrategy"),
        "MergeStrategy must be removed from common builtins"
    );
}

#[test]
fn m1_3_pipe_lowers_to_value_call_and_executes() {
    let src = "let inc = fn(x) { x + 1 }\nlet out = 5 |> inc\nout\n";
    let (prog, errors) =
        pipeline::compile_and_opt(src, Some(OptLevel::None)).expect("compile pipe program");
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    let main = prog.func(prog.entry);
    assert!(
        main.blocks.iter().any(|block| {
            block.insts.iter().any(|inst| {
                matches!(
                    inst,
                    ControlInst::Call {
                        target: CalleeTarget::Value(_),
                        args,
                        ..
                    } if args.len() == 1
                )
            })
        }),
        "Pipe must desugar to a one-argument value call"
    );
    assert_eq!(eval(src), Value::Int(6));
}

#[test]
fn m1_3_load_dyn_missing_symbol_fails_closed() {
    let mut symbols = SymbolTable::new();
    let symbol = symbols.intern("missing_symbol");
    let prog = single_block_program(
        symbols,
        1,
        vec![ControlInst::LoadDyn(VReg(0), symbol)],
        ControlTerminator::Return(Some(VReg(0))),
    );
    let mut core = pipeline::runtime();
    let err = execute_program(Arc::new(prog), &mut core)
        .expect_err("missing dynamic symbol must fail closed");
    assert!(
        matches!(err, MoraError::Runtime(_)),
        "expected runtime error, got {err:?}"
    );
    let message = format!("{err}");
    assert!(
        message.contains("undefined symbol") && message.contains("missing_symbol"),
        "unexpected fail-closed message: {message}"
    );
}

#[test]
fn m1_3_list_int_index_rejects_large_i64_without_f64_rounding() {
    let err = execute_source_err("[1, 2][9223372036854775807]\n");
    assert!(matches!(err, MoraError::Runtime(_)), "got {err:?}");
    let message = format!("{err}");
    assert!(
        message.contains("9223372036854775807"),
        "list index error must preserve the exact integer, got {message}"
    );
}

#[test]
fn m1_3_string_int_index_rejects_large_i64_exactly() {
    let err = execute_source_err("\"ab\"[9223372036854775807]\n");
    assert!(matches!(err, MoraError::Runtime(_)), "got {err:?}");
    let message = format!("{err}");
    assert!(
        message.contains("9223372036854775807"),
        "string index error must preserve the exact integer, got {message}"
    );
}

#[test]
fn m1_3_index_assign_rejects_large_i64_without_rounding() {
    let err = execute_source_err("let mut xs = [1, 2]\nxs[9223372036854775807] = 3\nxs\n");
    assert!(matches!(err, MoraError::Runtime(_)), "got {err:?}");
    let message = format!("{err}");
    assert!(
        message.contains("9223372036854775807"),
        "index assignment error must preserve the exact integer, got {message}"
    );
}

#[test]
fn m1_3_verify_error_uses_verify_prefix_and_category() {
    let verify = VerifyError::new("bad control program");
    assert_eq!(format!("{verify}"), "verify error: bad control program");

    let err = MoraError::Verify("bad control program".to_string());
    assert_eq!(err.kind_name(), "verify");
    assert_eq!(err.message(), "bad control program");
    assert_eq!(format!("{err}"), "verify error: bad control program");

    let prefixed = err.with_prefix("import 'm.mora': ");
    assert_eq!(prefixed.kind_name(), "verify");
    assert_eq!(
        format!("{prefixed}"),
        "verify error: import 'm.mora': bad control program"
    );
}

#[test]
fn m1_3_exhaustive_match_all_terminating_arms_emit_unreachable() {
    let src = "let v = match 1 {\n  0 -> 10\n  _ -> 20\n}\nv\n";
    let (prog, errors) =
        pipeline::compile_and_opt(src, Some(OptLevel::None)).expect("compile exhaustive match");
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    assert!(
        prog.functions.iter().any(|function| {
            function
                .blocks
                .iter()
                .any(|block| matches!(block.terminator, ControlTerminator::Unreachable))
        }),
        "match dead path must terminate with ControlTerminator::Unreachable"
    );
    assert_eq!(eval(src), Value::Int(20));
}

#[test]
fn m1_3_global_meta_marks_mutability_and_immutable_slots_use_once_lock() {
    let src = "let x = 1\nlet mut y = 2\ny = 3\nx + y\n";
    let (prog, errors) =
        pipeline::compile_and_opt(src, Some(OptLevel::None)).expect("compile globals program");
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    let x_idx = prog
        .globals
        .iter()
        .position(|meta| meta.kind == GlobalKind::Var && prog.symbols.resolve(meta.name_sym) == "x")
        .expect("global x");
    let y_idx = prog
        .globals
        .iter()
        .position(|meta| meta.kind == GlobalKind::Var && prog.symbols.resolve(meta.name_sym) == "y")
        .expect("global y");
    assert!(!prog.globals[x_idx].mutable, "let x must be immutable");
    assert!(prog.globals[y_idx].mutable, "let mut y must be mutable");

    let mut core = pipeline::runtime();
    let (val, globals) =
        execute_program(Arc::new(prog), &mut core).expect("execute globals program");
    assert_eq!(val, Value::Int(4));
    match &globals.slots[x_idx] {
        GlobalCell::Immutable(cell) => {
            assert_eq!(cell.get().cloned(), Some(Value::Int(1)));
            assert!(
                cell.set(Value::Int(9)).is_err(),
                "immutable global slot must reject re-initialization"
            );
        }
        other => panic!("x must use the lock-free OnceLock slot, got {other:?}"),
    }
    assert!(
        matches!(&globals.slots[y_idx], GlobalCell::Mutable(_)),
        "let mut y must use the mutable slot, got {:?}",
        globals.slots[y_idx]
    );
}

#[test]
fn m1_3_mutable_global_reassignment_uses_mutable_slot() {
    let src = "let mut y = 2\ny = 3\ny\n";
    let (prog, errors) = pipeline::compile_and_opt(src, Some(OptLevel::None))
        .expect("compile mutable global program");
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    let y_idx = prog
        .globals
        .iter()
        .position(|meta| meta.kind == GlobalKind::Var && prog.symbols.resolve(meta.name_sym) == "y")
        .expect("global y");
    assert!(prog.globals[y_idx].mutable, "let mut y must be mutable");
    let mut core = pipeline::runtime();
    let (val, globals) =
        execute_program(Arc::new(prog), &mut core).expect("execute mutable global program");
    assert_eq!(val, Value::Int(3));
    assert!(
        matches!(&globals.slots[y_idx], GlobalCell::Mutable(_)),
        "mutable global must use Mutable slot, got {:?}",
        globals.slots[y_idx]
    );
}

#[test]
fn m1_3_eval_and_aggregate_statements_are_retired() {
    for source in ["eval \"sum\" 1 + 2, 3, 3\n", "aggregate acc, 1 + 2\n"] {
        assert!(
            !mora::pipeline::syntax_errors(source).is_empty(),
            "retired statement must fail syntax: {source:?}"
        );
        let mut ids = NodeIdGen::new();
        assert!(
            parse_hir(source, &mut ids).is_err(),
            "retired statement must fail HIR lowering: {source:?}"
        );
    }

    let source = "eval(1 + 1)\n";
    let mut ids = NodeIdGen::new();
    let program = parse_hir(source, &mut ids).expect("eval call still parses as an ordinary call");
    let HirStmtKind::Expr(expr) = &program.stmts[0].kind else {
        panic!("expected expression statement: {:?}", program.stmts[0].kind);
    };
    let HirExprKind::Call { callee, .. } = &expr.kind else {
        panic!("expected call expression: {:?}", expr.kind);
    };
    assert!(
        matches!(callee, HirCallee::Name(name) if name == "eval"),
        "expected callee named eval, got {callee:?}"
    );
    let (_, errors) =
        pipeline::compile_and_opt(source, Some(OptLevel::None)).expect("lenient compile");
    assert!(
        !pipeline::errors_of(&errors).is_empty(),
        "retired eval call must be unbound"
    );
}

#[test]
fn m1_3_legacy_callable_and_merge_builtins_are_unbound() {
    for name in ["compose", "partial", "curry", "uncurry", "merge_with"] {
        let src = format!("let v = {name}\nv\n");
        let (_, errors) = pipeline::compile_and_opt(&src, Some(OptLevel::None))
            .expect("lenient compile for retired builtin");
        assert!(
            !pipeline::errors_of(&errors).is_empty(),
            "retired builtin {name} must be unbound"
        );
    }
}

#[test]
fn m1_3_cons_car_cdr_use_list_semantics_and_apply_still_works() {
    let src = "let xs = cons(1, [2, 3])\n(car(xs), cdr(xs), apply(fn(a, b) { a + b }, [4, 5]))\n";
    let value = eval(src);
    assert_eq!(
        value,
        Value::Tuple(
            vec![
                Value::Int(1),
                Value::List(vec![Value::Int(2), Value::Int(3)].into()),
                Value::Int(9),
            ]
            .into()
        )
    );
    assert_eq!(
        eval("cons(7, nil)\n"),
        Value::List(vec![Value::Int(7)].into())
    );
    let err = execute_source_err("cons(1, 2)\n");
    assert!(matches!(err, MoraError::Runtime(_)), "got {err:?}");
    assert!(
        format!("{err}").contains("cons: tail must be a list or nil"),
        "unexpected cons error: {err}"
    );
}

#[test]
fn m1_3_closure_invocation_and_display_work_without_param_names() {
    assert_eq!(
        eval("let add = fn(a, b) { a + b }\nadd(2, 3)\n"),
        Value::Int(5)
    );
    assert_eq!(
        eval("let f = fn(x) { x + 1 }\nstr(f)\n"),
        Value::String("<closure>".to_string())
    );
}
