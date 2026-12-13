//! Mora LSP server 实现
//!
//! 入口：`pub fn run()`
//!
//! 内部模块：
//! - `transport` — JSON-RPC 帧解析（Content-Length 协议）
//! - `server` — 主循环 + 路由 + diagnostics（JSON 统一复用 `crate::common::json`）
//! - `providers` — 各 LSP method 的实现

/// 打开文档的缓存前端树（CST + HIR + 分析快照）。
pub mod analysis;
pub mod document;
/// LSP-local protocol error contract.
pub mod error;
pub mod providers;
pub mod server;
pub mod transport;

pub fn run() {
    let mut s = server::Server::new();
    if let Err(e) = s.run() {
        eprintln!("[mora-lsp] fatal: {}", e);
        std::process::exit(1);
    }
}
