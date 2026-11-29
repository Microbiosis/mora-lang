//! v0.110.0: Canonical Heap-Framed Stackful Virtual Machine (`src/runtime/vm/`).
//!
//! The single execution kernel of the language: one explicit `Vec<CallFrame>` engine running
//! [`ControlProgram`] SSA IR, reached only through the single production path
//! `旧前端::compile → 见证树 → mir::control::lower_typed → ControlProgram →
//! elaborate → runtime::vm::execute_program`.
//! - Zero C-stack recursion across nested Mora calls, combinators (`map`/`filter`/`reduce`),
//!   `eval`, `macroexpand`, and `import`
//! - True O(1)-frame tail call optimization (`ControlTerminator::TailCall`)
//! - Native deep multi-shot delimited continuations (`ControlTerminator::Perform` + `HandleBarrier`)
//! - Exactly one compilation tier and one execution kernel: there is no AST, interpreter, or
//!   JIT tier left to fall back to.

pub mod builtins;
pub mod continuation;
pub mod engine;
pub(crate) mod loans;
pub mod value_ops;

use std::sync::Arc;

use crate::error::MoraResult;
use crate::mir::control::{ControlProgram, FnId, GlobalKind};
use crate::runtime::CoreRuntime;
use crate::value::Value;

pub use builtins::{
    CallAction, VmFuture, resolve_dyn_call, resolve_dyn_call_named, resolve_method_call,
    resolve_method_call_named, resolve_value_call, resolve_value_call_named,
};
pub use continuation::{
    CallFrame, CapturedContinuation, CapturedFrames, ModuleGlobals, RegSlot, UpvalueValue,
    init_globals, materialize_frame,
};
pub use engine::{VmEngine, VmOutcome, VmYield, collect_env_names};
pub use value_ops::{index_assign_value, index_value};

/// Execute a compiled [`ControlProgram`] entry function (`<main>`) and return `(result, globals)`.
///
/// The returned globals hold **the values that remain after `<main>` returned**. A script's
/// top-level binding dies with `<main>`: the P6-1 Perceus ownership pass transfers its
/// ownership out of the global slot at the binding's final read, so the slot is empty once the
/// value has been consumed. A host that must observe the globals' values after execution (the
/// REPL captures every global of a chunk into the session environment) compiles with
/// [`ControlProgram::preserve_globals_at_exit`], which keeps every `<main>`-private global in
/// its slot.
/// 运行时源码编译闭包：`eval` 与未预编译的 `import` 用它把源码编成 [`ControlProgram`]。
///
/// 入参：源码 + 必须按动态名解析的绑定名（`eval` 的词法可见名；`import` 传空切片）。
/// 由宿主在构造期注入（CLI 提供 `pipeline` 的编译闭包），运行时不依赖任何前端模块。
pub type SourceCompiler = Arc<dyn Fn(&str, &[String]) -> MoraResult<ControlProgram> + Send + Sync>;

pub fn execute_program(
    prog: Arc<ControlProgram>,
    core: &mut CoreRuntime,
) -> MoraResult<(Value, ModuleGlobals)> {
    execute_program_with(prog, core, None)
}

/// 注入源码编译闭包的 [`execute_program`]：`eval` 走新编译管线而不是运行时内置路径。
pub fn execute_program_with_compiler(
    prog: Arc<ControlProgram>,
    core: &mut CoreRuntime,
    compiler: SourceCompiler,
) -> MoraResult<(Value, ModuleGlobals)> {
    execute_program_with(prog, core, Some(compiler))
}

fn execute_program_with(
    prog: Arc<ControlProgram>,
    core: &mut CoreRuntime,
    compiler: Option<SourceCompiler>,
) -> MoraResult<(Value, ModuleGlobals)> {
    crate::mir::control::verify_program(&prog)?;
    let globals = init_globals(&prog);
    let entry = prog.entry;
    let frame = materialize_frame(prog, entry, Arc::clone(&globals), Arc::new(Vec::new()), &[])?;
    let injected = compiler.or_else(|| core.source_compiler.clone());
    let mut vm = VmEngine::new(core);
    if let Some(compiler) = injected {
        vm = vm.with_source_compiler(compiler);
    }
    let val = vm.run_frame(frame)?;
    Ok((val, globals))
}

/// Find and execute a zero-argument `task main()` inside `prog` sharing the module's `globals`.
pub fn run_main_task(
    prog: Arc<ControlProgram>,
    globals: ModuleGlobals,
    core: &mut CoreRuntime,
) -> MoraResult<Value> {
    run_main_task_with(prog, globals, core, None)
}

/// 注入源码编译闭包的 [`run_main_task`]。
pub fn run_main_task_with_compiler(
    prog: Arc<ControlProgram>,
    globals: ModuleGlobals,
    core: &mut CoreRuntime,
    compiler: SourceCompiler,
) -> MoraResult<Value> {
    run_main_task_with(prog, globals, core, Some(compiler))
}

fn run_main_task_with(
    prog: Arc<ControlProgram>,
    globals: ModuleGlobals,
    core: &mut CoreRuntime,
    compiler: Option<SourceCompiler>,
) -> MoraResult<Value> {
    let main_fn_id = prog.globals.iter().find_map(|meta| match meta.kind {
        GlobalKind::Task(fn_id) if meta.name == "main" && prog.func(fn_id).params.is_empty() => {
            Some(fn_id)
        }
        _ => None,
    });
    let Some(fn_id) = main_fn_id else {
        return Ok(Value::Nil);
    };
    let frame = materialize_frame(prog, fn_id, globals, Arc::new(Vec::new()), &[])?;
    let injected = compiler.or_else(|| core.source_compiler.clone());
    let mut vm = VmEngine::new(core);
    if let Some(compiler) = injected {
        vm = vm.with_source_compiler(compiler);
    }
    vm.run_frame(frame)
}

/// Discover all zero-argument `task test_*()` functions defined in `prog` in declaration order.
pub(crate) fn list_zero_arg_test_tasks(prog: &ControlProgram) -> Vec<(String, FnId)> {
    prog.globals
        .iter()
        .filter_map(|meta| match meta.kind {
            GlobalKind::Task(fn_id)
                if meta.name.starts_with("test_") && prog.func(fn_id).params.is_empty() =>
            {
                Some((meta.name.clone(), fn_id))
            }
            _ => None,
        })
        .collect()
}

/// P5-4B: Discover all zero-argument `task bench_*()` functions defined in `prog` in declaration order.
pub(crate) fn list_zero_arg_bench_tasks(prog: &ControlProgram) -> Vec<(String, FnId)> {
    prog.globals
        .iter()
        .filter_map(|meta| match meta.kind {
            GlobalKind::Task(fn_id)
                if meta.name.starts_with("bench_") && prog.func(fn_id).params.is_empty() =>
            {
                Some((meta.name.clone(), fn_id))
            }
            _ => None,
        })
        .collect()
}

/// Execute a specific zero-argument task (`fn_id`) inside `prog` with its initialized `globals`.
pub(crate) fn run_task_by_id(
    prog: Arc<ControlProgram>,
    fn_id: FnId,
    globals: ModuleGlobals,
    core: &mut CoreRuntime,
) -> MoraResult<Value> {
    let frame = materialize_frame(prog, fn_id, globals, Arc::new(Vec::new()), &[])?;
    let mut vm = VmEngine::new(core);
    vm.run_frame(frame)
}

/// Invoke an arbitrary first-class callable [`Value`] on `core`'s stackful VM.
pub fn execute_value(callee: Value, args: Vec<Value>, core: &mut CoreRuntime) -> MoraResult<Value> {
    execute_value_named(callee, args, Vec::new(), core)
}

/// Invoke an arbitrary first-class callable [`Value`] with named keyword arguments.
pub fn execute_value_named(
    callee: Value,
    args: Vec<Value>,
    named_args: Vec<(String, Value)>,
    core: &mut CoreRuntime,
) -> MoraResult<Value> {
    let action = resolve_value_call_named(callee, args, named_args, core)?;
    let mut vm = VmEngine::new(core);
    vm.execute_root_action(action)
}

/// Invoke `receiver.method(args...)` on `core`'s stackful VM.
pub fn execute_method(
    receiver: Value,
    method: &str,
    args: Vec<Value>,
    core: &mut CoreRuntime,
) -> MoraResult<Value> {
    execute_method_named(receiver, method, args, Vec::new(), core)
}

/// Invoke `receiver.method(args..., kw=val...)` on `core`'s stackful VM.
pub fn execute_method_named(
    receiver: Value,
    method: &str,
    args: Vec<Value>,
    named_args: Vec<(String, Value)>,
    core: &mut CoreRuntime,
) -> MoraResult<Value> {
    let action = resolve_method_call_named(
        core,
        receiver,
        method,
        args,
        named_args,
        crate::common::Span::default(),
    )?;
    let mut vm = VmEngine::new(core);
    vm.execute_root_action(action)
}

/// Invoke a named function/task/builtin/macro in `core`'s dynamic environment.
pub fn execute_named(name: &str, args: Vec<Value>, core: &mut CoreRuntime) -> MoraResult<Value> {
    let action = resolve_dyn_call(name, args, core, None)?;
    let mut vm = VmEngine::new(core);
    vm.execute_root_action(action)
}
