//! 标准库**模块化规范门禁**：库模块顶层只允许声明，不允许可执行语句。
//!
//! **库是库，普通程序是普通程序，不能一概而论。**
//!
//! - **普通程序**（入口）顶层可以写语句——它就是程序的执行体；
//! - **库**（被 `import` 的模块）顶层**只允许声明**：导入一个库不应当产生副作用，
//!   否则库的行为依赖导入顺序，公开面也就不是「声明」而是「声明 + 隐藏的初始化」。
//!
//! 现状：编译器对两者**一视同仁**——被 import 的模块，其顶层语句会在 import 时执行
//! （实测：库模块顶层的 `print` 出现在主程序语句之前）。本门禁先把**官方库**钉住，
//! 编译器侧的强制（拒绝 import 带顶层语句的模块 / 模块顶层不执行）是下一步。
//!
//! 允许的顶层项：函数、结构体、枚举、trait、impl、类型别名、kernel 块、宏定义、
//! 效果签名、`import`，以及包住声明的 `export`。

use mora::hir::node::{HirExpr, HirExprKind, HirStmt, HirStmtKind};
use mora::hir::{NodeIdGen, parse_hir};

mod common;
use common::stdlib::{is_declaration, manifest_dir, std_library_files};

/// 顶层项的种类名（用于报错）。
fn kind_name(stmt: &HirStmt) -> &'static str {
    match &stmt.kind {
        HirStmtKind::Let { .. } => "let（模块级变量）",
        HirStmtKind::Assign { .. } => "assign",
        HirStmtKind::IndexAssign { .. } => "索引赋值",
        HirStmtKind::Block(_) => "块",
        HirStmtKind::Loop { .. } => "loop",
        HirStmtKind::While { .. } => "while",
        HirStmtKind::Return(_) => "return",
        HirStmtKind::Break(_) => "break",
        HirStmtKind::Continue(_) => "continue",
        HirStmtKind::NoGrad { .. } => "no_grad",
        HirStmtKind::Defer { .. } => "defer",
        HirStmtKind::Parallel { .. } => "parallel",
        HirStmtKind::Worker { .. } => "worker",
        HirStmtKind::Transaction { .. } => "transaction",
        HirStmtKind::Eval { .. } => "eval",
        HirStmtKind::Aggregate { .. } => "aggregate",
        HirStmtKind::Commit => "commit",
        HirStmtKind::Rollback => "rollback",
        HirStmtKind::Select { .. } => "select",
        HirStmtKind::Expr(_) => "表达式语句",
        _ => "其他",
    }
}

#[test]
fn library_modules_declare_only_at_top_level() {
    let root = manifest_dir().join("std");
    let mut files = Vec::new();
    std_library_files(&root, &mut files);
    files.sort();
    assert!(!files.is_empty(), "std/ 下应当有 .mora 库文件");

    let mut problems = Vec::new();
    for file in &files {
        let src = std::fs::read_to_string(file).expect("读 .mora 库文件");
        let mut ids = NodeIdGen::new();
        let program = match parse_hir(&src, &mut ids) {
            Ok(program) => program,
            Err(errors) => {
                problems.push(format!(
                    "{}: 解析失败（{:?}）",
                    file.strip_prefix(manifest_dir())
                        .unwrap_or(file)
                        .to_string_lossy(),
                    errors
                ));
                continue;
            }
        };
        for stmt in &program.stmts {
            if !is_declaration(stmt) {
                problems.push(format!(
                    "{}:{} 库模块顶层只允许声明，却出现了可执行语句（{}）",
                    file.strip_prefix(manifest_dir())
                        .unwrap_or(file)
                        .to_string_lossy(),
                    stmt.span.span.line + 1,
                    kind_name(stmt)
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "标准库模块化规范门禁失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}
