//! LSP 各 method 的 Provider 实现（统一消费 lsp::analysis::AnalysisSnapshot）。
//!
//! 每个 Provider 只读缓存快照；格式化额外读取 formatter-specific v2 CST。
//! 请求期不重新解析、不重新推断 —— 构建发生在 didOpen / didChange。

mod completion;
mod definition;
mod folding;
mod formatting;
pub(crate) mod hir_tree;
mod hover;
pub(crate) mod position;
mod references;
mod rename;
pub(crate) mod semantic;
mod symbols;

pub use completion::completion_v3;
pub use definition::definition_v3;
pub(crate) use folding::fold_ranges;
pub use folding::folding_range_v3;
pub use formatting::formatting;
pub use hover::hover_v3;
pub use references::references_v3;
pub use rename::rename_v3;
pub use semantic::semantic_tokens_v3;
pub use symbols::document_symbol_v3;

// UTF-16 ↔ char 的列转换与位置换算值得让集成测试直接钉住，
// 而不必每次都起一个 mora-lsp 进程。
pub use position::{char_to_utf16_col, position_to_offset, utf16_to_char_col};
