//! Tier 0 → Tier 1 / W2.3 替换集成测试
//!
//! 直接调用 `mora::runtime::vm::{execute_program, run_main_task}`，
//! 验证语法/语义/类型/标准库/运行时都通过 Control SSA VM 完整执行。

use std::sync::Arc;

use mora::mir::control::ControlProgram;
use mora::runtime::CoreRuntime;
use mora::runtime::value::Value;
use mora::runtime::vm::{ModuleGlobals, execute_program, run_main_task};

/// 公共执行入口：compile → typeck → execute_program → run_main_task
fn run_via_execute(source: &str) -> Result<(), String> {
    let (prog, witnesses) =
        mora::test_support::pipeline::compile(source).map_err(|e| e.to_string())?;
    let type_errs = mora::test_support::pipeline::errors_of(&witnesses);
    if !type_errs.is_empty() {
        return Err(format!(
            "typeck: {} error(s); first = {}",
            type_errs.len(),
            type_errs[0].message
        ));
    }
    let mut core = mora::test_support::pipeline::runtime();
    let prog_arc = Arc::new(prog);
    let (_, globals) = execute_program(prog_arc.clone(), &mut core).map_err(|e| e.to_string())?;
    let _ = run_main_task(prog_arc, globals, &mut core).map_err(|e| e.to_string())?;
    Ok(())
}

fn run_bundle_last(source: &str) -> Result<Value, String> {
    let (prog, modules) =
        mora::test_support::pipeline::compile_bundle(source).map_err(|e| e.to_string())?;
    let mut core = mora::test_support::pipeline::runtime().with_precompiled_modules(modules);
    execute_program(Arc::new(prog), &mut core)
        .map(|(v, _)| v)
        .map_err(|e| e.to_string())
}

// ─── 1. 语法 (syntax) ───────────────────────────────────────────────
// Let / Define / Call / task main 全套必须经 MIR 而非 AST execute 落地。
#[test]
fn syntax_let_print_task_main_runs_via_mir() {
    let src = r#"
fn main() {
  let greeting = "Hello, Tier 1!"
  print(greeting)
}
"#;
    run_via_execute(src).expect("syntax path must execute via MIR");
}

// ─── 2. 语义 (semantics) ───────────────────────────────────────────
// for / if / return / match 走 MIR lowering → MirInst::For/If/Return/MatchExpr。
// 注：v0.55 语法 `if cond then body end`；使用 len/range builtin 避免 sandbox。
// 注：单 task 内联验证控制流语义——跨 task 调用依赖 task registry，
// 而当前 `run_main_task` 只扫描自身 func body 的 TaskDef（Tier1 简化），
// 完整跨 task 调用在 Tier 2 阶段补齐。
#[test]
fn semantics_control_flow_runs_via_mir() {
    // v0.75.11: `if ... then` 要求 then 与分支同行（表达式语法）；
    // 块式 if 用 brace 形态 `if cond { ... }`。
    let src = r#"
fn main() {
  let total = 0
  for i in range(0, 10, 1) {
    let total = total + i
  }
  if total > 0 { print("positive") }
  print("sum=" + str(total))
}
"#;
    run_via_execute(src).expect("control flow must execute via MIR");
}

// ─── 3. 类型系统 (type system) ──────────────────────────────────────
// 旧 MIR 路径上的表达式类型检查 必须在 MIR 路径之前通过，验证解耦。
// type alias + enum 经 MIR 落到 env（α.3）。
// 注：脚本内多个 task 跨 task 调用时，MIR task 注册表只覆盖同一 func body；
// 单 task 内联 if/return 同样能验证类型→MIR 链。
#[test]
fn typeck_passes_then_mir_runs() {
    let src = r#"
type Bytes = number

fn main() {
  let n = 5
  let label = "zero"
  if n > 0 { let label = "positive" }
  if n < 0 { let label = "negative" }
  print(label)
}
"#;
    run_via_execute(src).expect("typeck + MIR path must succeed");
}

// ─── 4. 标准库 / API (stdlib) ──────────────────────────────────────
// `len(list)` 与 `range(...)` 是 AST builtin 层派发的代表：
// MIR `MirInst::Call("len", ...)` → `mir_call_function("len")` → AST `call_function("len")`。
// 它们证明 MIR 路径不解释 List/Dict/builtin，而只调度 builtin 名字。
#[test]
fn stdlib_builtin_dispatch_via_mir() {
    let src = r#"
fn main() {
  let xs = [1, 2, 3, 4, 5]
  let n = len(xs)
  let nums = range(0, n, 1)
  print(n)
  print(nums)
}
"#;
    run_via_execute(src).expect("stdlib builtin dispatch must execute via MIR");
}

// ─── 5. 运行时 (runtime) ───────────────────────────────────────────
// Transaction 走 MirInst::Transaction——成功路径合并 child_env，失败路径
// 触发 compensation 后返回 "Transaction rolled back"。
//
#[test]
fn runtime_transaction_success_path_via_mir() {
    let src = r#"
mod "std/sync"
let mut x = 0i
let r = transaction(fn() {
  x = 2i
  return x
}, fn() {
  x = 99i
  return nil
})
x
"#;
    let v = run_bundle_last(src).expect("transaction success path");
    assert_eq!(v, Value::Int(2), "成功路径应保留 body 对 x 的修改");
}

#[test]
fn runtime_transaction_rollback_path_via_mir() {
    let src = r#"
mod "std/sync"
let mut x = 0i
let r = transaction(fn() {
  x = 1i
  rollback()
  return x
}, fn() {
  x = 99i
  return nil
})
x
"#;
    let v = run_bundle_last(src).expect("transaction rollback path returns");
    assert_eq!(v, Value::Int(99), "回滚后应执行 compensation 并保留 x=99");
}

#[allow(clippy::type_complexity)]
#[test]
fn tier1_public_api_is_stable() {
    let _fns_exist: (
        fn(
            Arc<ControlProgram>,
            &mut CoreRuntime,
        ) -> mora::error::MoraResult<(Value, ModuleGlobals)>,
        fn(Arc<ControlProgram>, ModuleGlobals, &mut CoreRuntime) -> mora::error::MoraResult<Value>,
    ) = (execute_program, run_main_task);
}

// ─── 6. M1-3：merge_with 与 core parallel 均已清退 ─────────────────────

#[test]
fn merge_with_is_retired_and_worker_blocks_remain_rejected() {
    let (_, errors) =
        mora::test_support::pipeline::compile_and_opt("merge_with(\"x\", \"grow_only_set\")", None)
            .expect("retired merge_with parses with type errors");
    assert!(
        !mora::test_support::pipeline::errors_of(&errors).is_empty(),
        "retired merge_with must not typecheck"
    );
    let src = "let mut x = []\nparallel {\n  worker w1 {\n    x = [1.0, 2.0]\n  }\n  worker w2 {\n    x = [2.0, 3.0]\n  }\n}\nx\n";
    let rejected = match mora::test_support::pipeline::compile_and_opt(src, None) {
        Err(_) => true,
        Ok((_, errors)) => !mora::test_support::pipeline::errors_of(&errors).is_empty(),
    };
    assert!(
        rejected,
        "core `parallel`/`worker` blocks must be rejected after sinking to std/sync"
    );
}

#[test]
fn merge_with_lww_default_overwrites() {
    let src = "let mut x = []\nparallel {\n  worker w1 {\n    x = [1.0, 2.0]\n  }\n  worker w2 {\n    x = [2.0, 3.0]\n  }\n}\nx\n";
    assert!(
        mora::test_support::pipeline::compile(src).is_err(),
        "core `parallel`/`worker` blocks must be rejected after sinking to std/sync"
    );
}
