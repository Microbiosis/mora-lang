//! 打开文档的缓存前端树：CST + HIR + 只读分析快照。
//!
//! 三类请求数据只在 didOpen / didChange / didSave 时构建一次：
//! - CST：格式化与语法错误面；didChange 走增量重解析（只重解析脏区间）；
//! - HIR：定义 / 引用 / 折叠 / 语义高亮的符号来源；
//! - AnalysisSnapshot：类型结论，来自 typeck::elaborate::analyze_for_lsp。
//!
//! 硬约束：**请求期不重新解析 / 不重新推断**。请求只读 CachedDocumentTree；
//! 本模块的构建计数器用于测试断言（单请求期间三个计数都不增长）。

use std::cell::Cell;
use std::sync::Arc;

use crate::common::diagnostic::Diagnostic;
use crate::common::ids::SourceId;
use crate::hir::program::HirProgram;
use crate::hir::typed::AnalysisSnapshot;
use crate::hir::{NodeIdGen, parse_hir_from_cst};
use crate::syntax::green::GreenNode;
use crate::typeck::TypeError;

thread_local! {
    /// 本线程的 CST 全量解析次数（didOpen / 无增量基线的重建）。
    static PARSE_COUNT: Cell<u64> = const { Cell::new(0) };
    /// 本线程的 HIR 翻译次数。
    static HIR_COUNT: Cell<u64> = const { Cell::new(0) };
    /// 本线程的类型推断（elaborate）次数。
    static ELABORATE_COUNT: Cell<u64> = const { Cell::new(0) };
}

/// 当前线程三个构建阶段的累计调用次数：`(parse, hir, elaborate)`。
///
/// 计数器是**线程局部**的：LSP server 单线程同步处理消息，请求期不重建树这条
/// 不变量在同一线程内测量即可；并行测试因此不会互相污染。
pub fn build_counts() -> (u64, u64, u64) {
    (
        PARSE_COUNT.with(Cell::get),
        HIR_COUNT.with(Cell::get),
        ELABORATE_COUNT.with(Cell::get),
    )
}
/// 一份打开文档的缓存前端树。
pub struct CachedDocumentTree {
    /// 无损 CST（语法树，含 trivia）；格式化与增量重解析的输入。
    pub cst: Arc<GreenNode>,
    /// 所有权 HIR（语句 + 表达式），符号遍历的唯一来源。
    pub hir: HirProgram,
    /// 类型检查结论快照（按源码位置索引）。
    pub snapshot: AnalysisSnapshot,
    /// 树构建时一次推断出的类型诊断（未做覆盖门禁，允许部分类型缺失）。
    pub type_errors: Vec<TypeError>,
    /// HIR 边界保留的结构化诊断；LSP 按原始 SourceSpan 映射行列。
    pub hir_diagnostics: Vec<Diagnostic>,
    /// CST 恢复节点与无效 token 的结构化诊断。
    pub cst_diagnostics: Vec<Diagnostic>,
    /// HIR 翻译错误消息（管道层语法错误面）。
    pub syntax_errors: Vec<String>,
}

impl CachedDocumentTree {
    /// 从源码一次性构建（didOpen，或没有旧树时的 didChange）。
    pub fn build(text: &str) -> Self {
        Self::build_with_source_id(SourceId::fresh(), text)
    }

    /// Builds a document tree with the caller's stable source identity.
    pub(crate) fn build_with_source_id(source_id: SourceId, text: &str) -> Self {
        PARSE_COUNT.with(|count| count.set(count.get() + 1));
        let cst = Arc::new(crate::syntax::parse_green_with_source_id(source_id, text));
        Self::from_cst(cst, text)
    }

    /// didChange 重建：CST 只重解析脏区间（增量），HIR / 快照从新文本重建。
    ///
    /// 语义层没有增量算法：HIR 与类型推断都以整份新文本为输入。增量路径的意义是
    /// 保住 CST 的 Arc 复用（格式化请求直接复用），而不是省掉 HIR 构建。
    pub fn rebuild(previous: &Self, old_text: &str, new_text: &str) -> Self {
        let (start, end) = common_affix_span(old_text, new_text);
        let cst =
            crate::syntax::incremental_reparse(&previous.cst, old_text, new_text, start, end).root;
        Self::from_cst(cst, new_text)
    }

    /// 以既有 CST 为输入构建 HIR 与类型快照（全量解析路径）。
    fn from_cst(cst: Arc<GreenNode>, text: &str) -> Self {
        HIR_COUNT.with(|count| count.set(count.get() + 1));
        let cst_diagnostics = cst.diagnostics();
        let mut ids = NodeIdGen::new();
        // 翻译失败时不给半成品 HIR：LSP 保留空程序（符号/类型通道降级为空），
        // 但边界已产生的结构化诊断仍按 SourceSpan 发布。
        let (hir, syntax_errors, lowering_diagnostics) =
            match parse_hir_from_cst(&cst, text, &mut ids) {
                Ok(hir) => (hir, Vec::new(), Vec::new()),
                Err(errors) => {
                    let mut syntax_errors = Vec::new();
                    let mut diagnostics = Vec::new();
                    for error in errors {
                        if let Some(diagnostic) = error.diagnostic() {
                            diagnostics.push(diagnostic.clone());
                        } else {
                            syntax_errors.push(error.to_string());
                        }
                    }
                    (
                        crate::hir::HirProgram::new(Vec::new()),
                        syntax_errors,
                        diagnostics,
                    )
                }
            };
        ELABORATE_COUNT.with(|count| count.set(count.get() + 1));
        let (snapshot, type_errors, mut hir_diagnostics) =
            crate::typeck::elaborate::analyze_for_lsp(&hir, None);
        hir_diagnostics.extend(lowering_diagnostics);
        Self {
            cst,
            hir,
            snapshot,
            type_errors,
            hir_diagnostics,
            cst_diagnostics,
            syntax_errors,
        }
    }
}

/// 求旧文本与新文本的最小公共前后缀区间 `(start, old_end)`，供增量重解析定位脏区间。
pub fn common_affix_span(old: &str, new: &str) -> (usize, usize) {
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut prefix = 0usize;
    let limit = ob.len().min(nb.len());
    while prefix < limit && ob[prefix] == nb[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!old.is_char_boundary(prefix) || !new.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let mut suffix = 0usize;
    let tail_limit = (ob.len() - prefix).min(nb.len() - prefix);
    while suffix < tail_limit && ob[ob.len() - 1 - suffix] == nb[nb.len() - 1 - suffix] {
        suffix += 1;
    }
    while suffix > 0
        && (!old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix))
    {
        suffix -= 1;
    }
    (prefix, old.len() - suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_fills_tree_and_snapshot() {
        let tree = CachedDocumentTree::build("let a = 1\nlet b = a + 2.5\na");
        assert!(tree.syntax_errors.is_empty(), "{:?}", tree.syntax_errors);
        assert!(!tree.snapshot.is_empty());
        // 快照按 HIR 表达式 span（0 基）索引：第二行（0 基 line 1）必须有结论。
        assert!(
            tree.snapshot.entries().iter().any(|entry| entry.line == 1),
            "第二行应有类型结论: {:?}",
            tree.snapshot
                .entries()
                .iter()
                .map(|entry| (entry.line, entry.column))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn rebuild_reflects_edits() {
        let first = CachedDocumentTree::build("let a = 1\nlet b = 2\n");
        let second = CachedDocumentTree::rebuild(
            &first,
            "let a = 1\nlet b = 2\n",
            "let ax = 1\nlet b = 2\n",
        );
        let names: Vec<&str> = second
            .snapshot
            .bindings()
            .iter()
            .map(|b| b.name.as_str())
            .collect();
        assert!(names.contains(&"ax"));
        assert!(!names.contains(&"a"));
    }

    #[test]
    fn from_cst_reuses_supplied_tree_identity() {
        let source_id = SourceId::new(109);
        let cst = Arc::new(crate::syntax::parse_green_with_source_id(
            source_id,
            "let y = 2",
        ));
        let tree = CachedDocumentTree::from_cst(Arc::clone(&cst), "let x = 1");
        assert!(Arc::ptr_eq(&tree.cst, &cst));
        let crate::hir::HirStmtKind::Let { name, .. } = &tree.hir.stmts[0].kind else {
            panic!("fixture must lower to a let statement");
        };
        assert_eq!(name, "y");
        assert!(
            tree.hir
                .walk()
                .all(|node| node.span().source_span.source_id() == source_id)
        );
    }
}
