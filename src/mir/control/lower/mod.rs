//! HIR 到 ControlProgram 的降低（C1 单一入口）。
//!
//! 本模块执行 HIR 到 ControlProgram 的结论驱动 lowering：SSA 构造逻辑
//! （ProgramLowerer / FuncScope / 指令发射 / 基本块与终止符 / 捕获提升 / 尾调用 /
//! 默认参数前导）直接消费 TypedHirProgram 与 TypeckResults，从而与前端解析器彻底解耦。
//!
//! 三条硬约束：
//! 1. 零前端重入：本模块不读取源码文件、不调用任何解析器入口，
//!    import 的跨模块元信息只从 TypedHirProgram.imported 读取。
//! 2. 全构造覆盖：HIR 的每个语句/表达式变体都有明确分支；不能等价降低的构造
//!    直接返回错误（例如无运行时表示的 Tuple），不静默降级成 Nil/Unknown。
//! 3. 只消费已类型检查的程序：入口只接受 TypedHirProgram。
//!
//! 模块划分：state.rs（状态机与绑定解析）、validate.rs（结论校验）、analysis.rs（标识符扫描）、
//! expr.rs（表达式）、stmt.rs（语句与控制流）、pattern.rs（模式）。

mod analysis;
pub(super) mod exports;
pub(super) mod expr;
pub(super) mod function_kind;
pub(super) mod pattern;
pub(super) mod state;
pub(super) mod stmt;
pub(super) mod tensor;
pub(super) mod unpack;
mod validate;

use crate::hir::TypedHirProgram;
use crate::hir::results::TypeckResults;
use crate::mir::control::error::LoweringError;
use crate::mir::control::ir::{
    ControlInst, ControlProgram, ControlTerminator, FunctionKind, verify_program,
};

use state::{FlowState, FuncScope, ProgramLowerer, ScopeStack};

/// 唯一入口：把经类型检查的 HIR 降低为经 verify_program 校验的控制流 SSA 程序。
///
/// 顶层语句序列按尾位降低：最后一条语句的值成为 main 的返回值，与序列降低的
/// `in_tail = true` 语义一致。
pub fn lower_typed(
    typed: &TypedHirProgram,
    results: &TypeckResults,
) -> Result<ControlProgram, LoweringError> {
    let program = typed.program();
    let mut prog = ProgramLowerer::new(results);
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
    };
    verify_program(&out).map_err(|error| LoweringError::Other(error.to_string()))?;
    Ok(out)
}
