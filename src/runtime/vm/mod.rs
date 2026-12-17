//! v0.110.0: Canonical Heap-Framed Stackful Virtual Machine (`src/runtime/vm/`).
//!
//! The single execution kernel of the language: one explicit `Vec<CallFrame>` engine running
//! [`ControlProgram`] SSA IR, reached only through the single production path
//! `syntax → hir → macro → typeck::elaborate → mir::control::lower_typed → ControlProgram →
//! runtime::vm::execute_program`.
//! - Zero C-stack recursion across nested Mora calls, combinators (`map`/`filter`/`reduce`),
//!   and precompiled module imports
//! - True O(1)-frame tail call optimization (`ControlTerminator::TailCall`)
//! - Native deep multi-shot delimited continuations (`ControlTerminator::Perform` + `HandleBarrier`)
//! - Exactly one compilation tier and one execution kernel: there is no AST, interpreter,
//!   runtime source compiler, or JIT tier left to fall back to.

pub mod builtins;
pub mod continuation;
pub mod engine;
pub(crate) mod loans;
pub mod value_ops;

use std::sync::Arc;

use crate::error::MoraResult;
use crate::mir::control::{ControlProgram, FnId, GlobalKind};
use crate::runtime::CoreRuntime;
use crate::runtime::value::Value;

pub use builtins::{
    CallAction, VmFuture, resolve_dyn_call, resolve_dyn_call_named, resolve_method_call,
    resolve_method_call_named, resolve_value_call, resolve_value_call_named,
};
pub use continuation::{
    CallFrame, CapturedContinuation, CapturedFrames, GlobalCell, ModuleGlobals,
    ModuleInstanceTable, RegSlot, UpvalueValue, init_globals, materialize_frame,
};
pub use engine::{VmEngine, VmOutcome, VmYield};
pub use value_ops::{index_assign_value, index_value};

/// Execute a precompiled [`ControlProgram`] entry function (`<main>`) and return `(result, globals)`.
///
/// The returned globals hold the values that remain after `<main>` returns. Runtime execution
/// never reads or compiles source text; imported modules must already be attached to the
/// runtime through [`CoreRuntime::with_precompiled_modules`].
pub fn execute_program(
    prog: Arc<ControlProgram>,
    core: &mut CoreRuntime,
) -> MoraResult<(Value, ModuleGlobals)> {
    crate::mir::control::verify_program(&prog)
        .map_err(|error| crate::error::MoraError::Verify(error.message().to_string()))?;
    let globals = init_globals(&prog);
    let entry = prog.entry;
    let frame = materialize_frame(prog, entry, Arc::clone(&globals), Arc::new(Vec::new()), &[])?;
    let mut vm = VmEngine::new(core);
    let val = vm.run_frame(frame)?;
    Ok((val, globals))
}

/// Find and execute a zero-argument `task main()` inside a precompiled program.
pub fn run_main_task(
    prog: Arc<ControlProgram>,
    globals: ModuleGlobals,
    core: &mut CoreRuntime,
) -> MoraResult<Value> {
    let main_sym = prog.symbols.lookup("main");
    let main_fn_id = prog.globals.iter().find_map(|meta| match meta.kind {
        GlobalKind::Task(fn_id)
            if Some(meta.name_sym) == main_sym && prog.func(fn_id).params.is_empty() =>
        {
            Some(fn_id)
        }
        _ => None,
    });
    let Some(fn_id) = main_fn_id else {
        return Ok(Value::Nil);
    };
    let frame = materialize_frame(prog, fn_id, globals, Arc::new(Vec::new()), &[])?;
    let mut vm = VmEngine::new(core);
    vm.run_frame(frame)
}

/// Discover all zero-argument `task test_*()` functions defined in `prog` in declaration order.
pub(crate) fn list_zero_arg_test_tasks(prog: &ControlProgram) -> Vec<(String, FnId)> {
    prog.globals
        .iter()
        .filter_map(|meta| match meta.kind {
            GlobalKind::Task(fn_id) if prog.func(fn_id).params.is_empty() => {
                let name = prog.symbols.resolve(meta.name_sym);
                name.starts_with("test_").then(|| (name.to_string(), fn_id))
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
            GlobalKind::Task(fn_id) if prog.func(fn_id).params.is_empty() => {
                let name = prog.symbols.resolve(meta.name_sym);
                name.starts_with("bench_")
                    .then(|| (name.to_string(), fn_id))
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
