//! HIR 到 ControlProgram 的降低（C1 单一入口）。
//!
//! 本模块是旧 lowering 的 HIR 版本：SSA 构造逻辑（ProgramLowerer /
//! FuncScope / 指令发射 / 基本块与终止符 / 捕获提升 / 尾调用 / 默认参数前导）
//! 保持不变，只把遍历层换成 HIR，从而与前端解析器彻底解耦。
//!
//! 三条硬约束：
//! 1. 零前端重入：本模块不读取源码文件、不调用任何解析器入口，
//!    import 的跨模块元信息只从 TypedHirProgram.imported 读取。
//! 2. 全构造覆盖：HIR 的每个语句/表达式变体都有明确分支；不能等价降低的构造
//!    直接返回错误（例如无运行时表示的 Tuple），不静默降级成 Nil/Unknown。
//! 3. 只消费已类型检查的程序：入口只接受 TypedHirProgram。
//!
//! 模块划分：scope.rs（状态机与绑定解析）、expr.rs（表达式）、stmt.rs（语句与
//! 控制流）、pattern.rs（模式）、kernel.rs（GPU kernel 单次降级）。

pub(super) mod exports;
pub(super) mod expr;
pub(super) mod function_kind;
pub(super) mod kernel;
pub(super) mod pattern;
pub(super) mod state;
pub(super) mod stmt;
pub(super) mod unpack;

use crate::error::MoraResult;
use crate::hir::{TypeckResults, TypedHirProgram};
use crate::mir::control::ir::{
    ControlInst, ControlProgram, ControlTerminator, FunctionKind, verify_program,
};

use state::{FlowState, FuncScope, ProgramLowerer, ScopeStack};

/// 唯一入口：把经类型检查的 HIR 降低为经 verify_program 校验的控制流 SSA 程序。
///
/// 顶层语句序列按尾位降低：最后一条语句的值成为 main 的返回值，与旧
/// 序列降低的 in_tail = true 语义一致。
pub fn lower_typed(typed: &TypedHirProgram, results: &TypeckResults) -> MoraResult<ControlProgram> {
    lower_typed_inner(typed, results, &[])
}

/// 带动态全局名的降低入口（REPL / `eval` 使用）。
///
/// `dyn_names` 里的名字不被预扫描成模块全局槽：运行期按动态名解析到调用方环境
/// （`Value` 动态查找），因此增量片段可以引用先前会话里的绑定与宿主注入的名字。
/// 其余语义与 [`lower_typed`] 完全一致（同一构造器、同一校验）。
pub fn lower_typed_with_dyn_globals(
    typed: &TypedHirProgram,
    results: &TypeckResults,
    dyn_names: &[String],
) -> MoraResult<ControlProgram> {
    lower_typed_inner(typed, results, dyn_names)
}

fn lower_typed_inner(
    typed: &TypedHirProgram,
    results: &TypeckResults,
    dyn_names: &[String],
) -> MoraResult<ControlProgram> {
    let program = typed.program();
    let mut prog = ProgramLowerer::new_with_dyn_globals(dyn_names, results);
    prog.load_imported_meta(typed.imported());
    prog.exports.load(program);
    let main_id = prog.reserve_fn();
    let main_sym = prog.intern("<main>");
    let closure_exports = prog.pre_scan_top_level(&program.stmts);

    let mut stack = ScopeStack::new(FuncScope::new(
        main_id,
        FunctionKind::Main,
        Some(main_sym),
        &[],
        &mut prog,
    ));
    for slot in closure_exports {
        stack.current_mut().emit(ControlInst::ExportGlobal(slot));
    }

    match stmt::lower_stmt_list(&mut stack, &mut prog, &program.stmts, true)? {
        FlowState::Active(r) => stack
            .current_mut()
            .terminate(ControlTerminator::Return(Some(r))),
        FlowState::Terminated => {}
    }

    let scope = stack.frames.pop().expect("main frame");
    prog.functions[main_id.0 as usize] = scope.finish();
    prog.propagate_shared_upvalues();

    let out = ControlProgram {
        symbols: prog.symbols,
        functions: prog.functions,
        entry: main_id,
        globals: prog.globals,
        preserve_globals_at_exit: false,
    };
    verify_program(&out)?;
    Ok(out)
}
