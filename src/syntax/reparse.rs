//! 增量重解析：只重解析脏语句区间，其余顶层子树按 `Arc` 指针复用。
//!
//! 不变量：返回的绿树文本严格等于新的源码；未受影响的顶层子树与原树**同一 `Arc`**
//! （`Arc::ptr_eq` 成立），因此下游缓存（格式化、LSP 大纲）无需重建。
//!
//! 边界选择：脏区间扩张到「语句边界」而不是字节编辑点。语句边界一定是 token 边界，
//! 因此局部解析与整份解析的 token 化结果一致；编辑恰好发生在两条语句之间时，
//! 首尾两条语句都会被纳入脏区间。

use std::sync::Arc;

use super::green::{GreenChild, GreenNode};
use super::kind::SyntaxKind;
use super::lexer::{self, LosslessLexeme};

/// 增量重解析结果。
pub struct Reparse {
    pub root: Arc<GreenNode>,
    /// 被复用的顶层子树数量（`Arc` 指针相同）。
    pub reused: usize,
    /// 脏区间内重新解析的顶层子树数量。
    pub reparsed: usize,
}

/// 以 `edit_start..edit_end`（旧源码字节区间）为编辑范围做增量重解析。
///
/// 任一前提不成立（树与源码不匹配、区间非法、解析失败）即回退整份解析，
/// 因此调用方无需自行校验。
pub fn incremental_reparse(
    old: &Arc<GreenNode>,
    old_src: &str,
    new_src: &str,
    edit_start: usize,
    edit_end: usize,
) -> Reparse {
    incremental_reparse_with(old, old_src, new_src, edit_start, edit_end, lexer::tokenize)
}

/// 以 v2 词法契约增量重解析；仅供格式化器等前端工具使用。
pub(crate) fn incremental_reparse_v2(
    old: &Arc<GreenNode>,
    old_src: &str,
    new_src: &str,
    edit_start: usize,
    edit_end: usize,
) -> Reparse {
    incremental_reparse_with(
        old,
        old_src,
        new_src,
        edit_start,
        edit_end,
        lexer::tokenize_v2,
    )
}

fn incremental_reparse_with<F>(
    old: &Arc<GreenNode>,
    old_src: &str,
    new_src: &str,
    edit_start: usize,
    edit_end: usize,
    tokenize: F,
) -> Reparse
where
    F: for<'a> Fn(&'a str) -> Vec<LosslessLexeme<'a>>,
{
    let full = || Reparse {
        root: Arc::new(super::parser::parse(old.source_id(), tokenize(new_src))),
        reused: 0,
        reparsed: 0,
    };
    if old.text_len() as usize != old_src.len() || edit_start > edit_end || edit_end > old_src.len()
    {
        return full();
    }

    // 旧树顶层子元素的字节区间。
    let mut children: Vec<(usize, usize)> = Vec::with_capacity(old.children().len());
    let mut offset = 0usize;
    for child in old.children() {
        let len = child.text_len() as usize;
        children.push((offset, offset + len));
        offset += len;
    }
    let node_idx: Vec<usize> = old
        .children()
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, GreenChild::Node(_)))
        .map(|(i, _)| i)
        .collect();
    if node_idx.is_empty() {
        return full();
    }

    // 首条受影响语句：最后一个 start <= edit_start 的节点。
    let mut first = node_idx[0];
    for &i in &node_idx {
        if children[i].0 <= edit_start {
            first = i;
        }
    }
    // 末条受影响语句：第一个 end >= edit_end 的节点。
    let mut last = *node_idx.last().expect("non-empty");
    for &i in &node_idx {
        if children[i].1 >= edit_end {
            last = i;
            break;
        }
    }
    if last < first {
        last = first;
    }

    let span_start = children[first].0;
    let span_end_old = children[last].1;
    // 把尾部 trivia（行尾注释、空行）并入脏区间。
    let span_end_old = node_idx
        .iter()
        .find(|&&i| i > last)
        .map(|&i| children[i].0)
        .unwrap_or(old_src.len())
        .max(span_end_old);
    let delta = new_src.len() as isize - old_src.len() as isize;
    let span_end_new = (span_end_old as isize + delta).max(span_start as isize) as usize;
    if span_end_new > new_src.len() {
        return full();
    }

    let mut rebuilt: Vec<GreenChild> = Vec::new();
    let mut reused = 0usize;
    for (i, child) in old.children().iter().enumerate() {
        if children[i].1 <= span_start {
            rebuilt.push(child.clone());
            reused += 1;
        }
    }

    let middle = super::parser::parse(
        old.source_id(),
        tokenize(&new_src[span_start..span_end_new]),
    );
    let mut reparsed = 0usize;
    for child in middle.children() {
        if matches!(child, GreenChild::Node(_)) {
            reparsed += 1;
        }
        rebuilt.push(child.clone());
    }

    for (i, child) in old.children().iter().enumerate() {
        if children[i].0 >= span_end_old {
            rebuilt.push(child.clone());
            reused += 1;
        }
    }

    let root =
        Arc::new(GreenNode::new(SyntaxKind::SourceFile, rebuilt).with_source_id(old.source_id()));
    // 文本必须严格等于新源码；否则回退（防御性，不影响常规路径）。
    if root.to_text() != new_src {
        return full();
    }
    Reparse {
        root,
        reused,
        reparsed,
    }
}
