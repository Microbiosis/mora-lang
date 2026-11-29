//! `SpanIndex`：源码位置 → 节点身份的反向索引。
//!
//! 存在的理由是一个**已确认的迁移依赖**：现有 HM/`lower_typed` 的侧表以 `Span` 为键
//! （`src/typeck/hm/mod.rs` 的 `closure_param_specs` / `closure_rows` / `inferred_spans`），
//! 而它们要迁移到 `NodeId` 必须先回答「这个位置对应哪个节点」。
//!
//! 同一位置可能对应多个节点（外层语句与它的首个子表达式可能同起点），因此索引**保留全部**
//! 节点并显式暴露歧义，而不是随便取一个：迁移时歧义必须被看见，否则结论会挂错节点。

use std::collections::HashMap;

use crate::common::Span;
use crate::hir::NodeId;
use crate::hir::program::HirProgram;
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};

/// 位置索引。
#[derive(Debug, Default)]
pub struct SpanIndex {
    by_position: HashMap<(usize, usize), Vec<NodeId>>,
    ambiguous: usize,
}

impl SpanIndex {
    /// 从程序构建（显式栈遍历，语句与表达式节点都登记）。
    pub fn build(program: &HirProgram) -> Self {
        let mut index = Self::default();
        let mut stack: Vec<HirChildRef<'_>> = Vec::new();
        for stmt in program.stmts.iter().rev() {
            stack.push(HirChildRef::Stmt(stmt));
        }
        let mut buffer = Vec::new();
        while let Some(node) = stack.pop() {
            buffer.clear();
            match node {
                HirChildRef::Expr(expr) => {
                    index.record(expr.span.span, expr.id);
                    children_of_expr(expr, &mut buffer);
                }
                HirChildRef::Stmt(stmt) => {
                    index.record(stmt.span.span, stmt.id);
                    children_of_stmt(stmt, &mut buffer);
                }
            }
            for child in buffer.drain(..).rev() {
                stack.push(child);
            }
        }
        index
    }

    fn record(&mut self, span: Span, id: NodeId) {
        let entry = self
            .by_position
            .entry((span.line, span.column))
            .or_default();
        entry.push(id);
        if entry.len() == 2 {
            self.ambiguous += 1;
        }
    }

    /// 该位置上的全部节点（空切片表示无节点）。
    pub fn nodes_at(&self, span: Span) -> &[NodeId] {
        self.by_position
            .get(&(span.line, span.column))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 仅当该位置**恰好**对应一个节点时返回它；歧义或不存在的返回 `None`。
    pub fn unique_at(&self, span: Span) -> Option<NodeId> {
        match self.nodes_at(span) {
            [id] => Some(*id),
            _ => None,
        }
    }

    /// 已登记的不同位置数。
    pub fn position_count(&self) -> usize {
        self.by_position.len()
    }

    /// 对应多个节点的位置数。
    pub fn ambiguous_positions(&self) -> usize {
        self.ambiguous
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::id::NodeIdGen;
    use crate::hir::parse_hir;

    fn program(source: &str) -> HirProgram {
        let mut ids = NodeIdGen::new();
        let (program, errors) = parse_hir(source, &mut ids);
        assert!(errors.is_empty(), "翻译必须成功: {errors:?}");
        program
    }

    #[test]
    fn bookkeeping_matches_recorded_nodes() {
        let program = program("let a = 1 + 2\n");
        let index = SpanIndex::build(&program);
        let total: usize = index.by_position.values().map(Vec::len).sum();
        assert!(
            total >= 3,
            "至少 let、字面量与二元表达式应该入索引，实得 {total}"
        );
        assert_eq!(
            index.ambiguous,
            index
                .by_position
                .values()
                .filter(|ids| ids.len() > 1)
                .count(),
            "歧义计数必须与真实分布一致"
        );
        for ((line, column), ids) in &index.by_position {
            let span = Span::new(*line, *column);
            assert_eq!(index.nodes_at(span), ids.as_slice());
            if ids.len() == 1 {
                assert_eq!(index.unique_at(span), Some(ids[0]));
            } else {
                assert_eq!(index.unique_at(span), None, "歧义位置不得给出唯一结论");
            }
        }
    }

    #[test]
    fn repo_files_index_without_loss() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "mora") {
                    out.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        for sub in ["std", "examples", "test_data"] {
            walk(&root.join(sub), &mut files);
        }
        assert!(files.len() >= 20, "样本过少: {}", files.len());
        let mut positions = 0usize;
        let mut ambiguous = 0usize;
        for path in files {
            let source = std::fs::read_to_string(&path).expect("read");
            let program = program(&source);
            let index = SpanIndex::build(&program);
            assert!(index.position_count() > 0, "{} 索引为空", path.display());
            positions += index.position_count();
            ambiguous += index.ambiguous_positions();
        }
        assert!(positions >= 5_000, "登记位置数量异常偏少: {positions}");
        assert!(
            ambiguous * 4 < positions,
            "歧义占比过高（{ambiguous}/{positions}），迁移到 NodeId 键前必须先解决"
        );
        println!("SpanIndex: {positions} 个位置，其中 {ambiguous} 个对应多个节点");
    }
}
