//! Mora 核心编译器与运行时库（v0.110.0）
//!
//! AI-native 静态类型语言核心，面向大模型底层、计算图与算子、大模型推理/训练与资源动态调控，
//! 并具备 Go 式云原生并发与 HTTP/MCP 原语友好支持。
//! 暴露 syntax / hir / mir / typeck / runtime / value / flow / lsp / cli 等模块，
//! 让 CLI binary（`src/main.rs`）和 LSP server binary（`src/bin/lsp.rs`）共享。

// v0.104.6 D475: 测试用临时目录/文件 —— **本仓唯一的临时文件创建入口**
// （`tests/test_tempdir_hygiene.rs` 守卫：别处直接调 `temp_dir()` 即判失败）
pub mod test_support;
// v0.75.53: CLI 子命令（共享编译/路径辅助，从 main.rs 拆出）
pub mod cli;
// v0.75.98: MoraError —— 全仓统一错误枚举
pub mod common;
pub mod error;
pub mod flow;
pub mod hir;
pub mod lsp;
/// Mechanical legacy-to-v2 source migration skeleton.
pub mod migrate;
pub mod mir;
/// 单一 v2 编译管线（source provider -> ModuleGraph -> CST -> HIR -> macros -> typeck -> lowering -> v7）。
pub mod pipeline;
pub mod runtime;
/// v0.113.0 Stage C：无损 Red-Green CST。
pub mod syntax;
pub mod typeck;
pub mod value;
