//! Stage C / C4 验收：增量重解析。
//!
//! 两条硬性性质：
//! 1. **等价**：增量结果与整份解析结果结构逐节点相同（kind + token 文本 + 子节点顺序）。
//! 2. **复用**：未受影响的顶层子树是同一个 `Arc`（`Arc::ptr_eq`），复用率 ≥ 99%。

use std::sync::Arc;

use mora::common::ids::SourceId;
use mora::syntax::green::{GreenChild, GreenNode};
use mora::syntax::parser::parse;
use mora::syntax::{incremental_reparse, parse_green, tokenize};

fn green_eq(a: &GreenNode, b: &GreenNode) -> bool {
    if a.kind() != b.kind()
        || a.text_len() != b.text_len()
        || a.children().len() != b.children().len()
        || a.source_id() != b.source_id()
        || a.diagnostics() != b.diagnostics()
    {
        return false;
    }
    let mut stack = vec![(a, b)];
    while let Some((x, y)) = stack.pop() {
        for (cx, cy) in x.children().iter().zip(y.children()) {
            match (cx, cy) {
                (GreenChild::Token(tx), GreenChild::Token(ty)) => {
                    if tx.kind() != ty.kind() || tx.text() != ty.text() {
                        return false;
                    }
                }
                (GreenChild::Node(nx), GreenChild::Node(ny)) => {
                    if nx.kind() != ny.kind() || nx.text_len() != ny.text_len() {
                        return false;
                    }
                    if nx.children().len() != ny.children().len() {
                        return false;
                    }
                    stack.push((nx, ny));
                }
                _ => return false,
            }
        }
    }
    true
}

fn reused_nodes(old: &GreenNode, new: &GreenNode) -> (usize, usize) {
    let old_nodes: Vec<&Arc<GreenNode>> = old
        .children()
        .iter()
        .filter_map(|c| match c {
            GreenChild::Node(n) => Some(n),
            GreenChild::Token(_) => None,
        })
        .collect();
    let new_nodes: Vec<&Arc<GreenNode>> = new
        .children()
        .iter()
        .filter_map(|c| match c {
            GreenChild::Node(n) => Some(n),
            GreenChild::Token(_) => None,
        })
        .collect();
    let reused = new_nodes
        .iter()
        .filter(|n| old_nodes.iter().any(|o| Arc::ptr_eq(o, n)))
        .count();
    (reused, new_nodes.len())
}

fn big_source(items: usize) -> String {
    let mut out = String::new();
    for i in 0..items {
        out.push_str(&format!("let value_{i}: int = {i} * 2\n"));
    }
    out
}

#[test]
fn single_statement_edit_reuses_every_other_subtree() {
    let src = big_source(200);
    let old = Arc::new(parse_green(&src));
    let needle = "let value_100: int = 100 * 2";
    let at = src.find(needle).expect("needle");
    let new_src = format!(
        "{}{}{}",
        &src[..at],
        "let value_100: int = 999",
        &src[at + needle.len()..]
    );
    let out = incremental_reparse(&old, &src, &new_src, at, at + needle.len());
    assert_eq!(out.root.to_text(), new_src);
    assert!(
        green_eq(&out.root, &parse_green(&new_src)),
        "incremental tree diverged from full parse"
    );
    let (reused, total) = reused_nodes(&old, &out.root);
    let ratio = reused as f64 / total as f64;
    assert!(
        ratio >= 0.99,
        "reuse ratio too low: {reused}/{total} = {ratio}"
    );
    assert_eq!(
        out.reparsed, 1,
        "only one top-level item should be reparsed"
    );
}

#[test]
fn edit_at_file_boundaries_stays_equivalent() {
    let src = big_source(20);
    let old = Arc::new(parse_green(&src));
    for (tag, at, end, replacement) in [
        ("head", 0usize, 0usize, "let prefix = 0\n"),
        ("tail", src.len(), src.len(), "let suffix = 1\n"),
        ("middle", 40, 40, "-- inserted comment\n"),
    ] {
        let mut new_src = src.clone();
        new_src.replace_range(at..end, replacement);
        let out = incremental_reparse(&old, &src, &new_src, at, end);
        assert_eq!(out.root.to_text(), new_src, "[{tag}] text mismatch");
        assert!(
            green_eq(&out.root, &parse_green(&new_src)),
            "[{tag}] structural divergence"
        );
    }
}

#[test]
fn deleting_a_statement_stays_equivalent() {
    let src = big_source(50);
    let old = Arc::new(parse_green(&src));
    let needle = "let value_7: int = 7 * 2\n";
    let at = src.find(needle).expect("needle");
    let mut new_src = src.clone();
    new_src.replace_range(at..at + needle.len(), "");
    let out = incremental_reparse(&old, &src, &new_src, at, at + needle.len());
    assert_eq!(out.root.to_text(), new_src);
    assert!(green_eq(&out.root, &parse_green(&new_src)));
}

#[test]
fn real_repo_file_edit_stays_equivalent() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/std/testing.mora");
    let src = std::fs::read_to_string(path).expect("read");
    let old = Arc::new(parse_green(&src));
    let at = src.find("\n").map(|i| i + 1).unwrap_or(0);
    let mut new_src = src.clone();
    new_src.insert(at, '-');
    let out = incremental_reparse(&old, &src, &new_src, at, at);
    assert_eq!(out.root.to_text(), new_src);
    assert!(green_eq(&out.root, &parse_green(&new_src)));
}

#[test]
fn malformed_statement_edit_reuses_unchanged_siblings() {
    let src = "let before = 0\nfor x in xs junk junk2 end\nlet after = 1\n";
    let old = Arc::new(parse_green(src));
    let at = src.find("junk").expect("malformed token");
    let new_src = format!("{}junk3{}", &src[..at], &src[at + "junk".len()..]);

    let out = incremental_reparse(&old, src, &new_src, at, at + "junk".len());
    assert_eq!(out.root.to_text(), new_src);
    assert!(green_eq(&out.root, &parse_green(&new_src)));
    assert!(out.root.diagnostics().iter().any(|d| d.code == "E1001"));

    let old_before = top_level_statement(&old, "let before = 0");
    let old_after = top_level_statement(&old, "let after = 1");
    let new_before = top_level_statement(&out.root, "let before = 0");
    let new_after = top_level_statement(&out.root, "let after = 1");
    assert!(Arc::ptr_eq(old_before, new_before));
    assert!(Arc::ptr_eq(old_after, new_after));
}

fn top_level_statement<'a>(root: &'a GreenNode, text: &str) -> &'a Arc<GreenNode> {
    root.children()
        .iter()
        .find_map(|child| match child {
            GreenChild::Node(node) if node.to_text() == text => Some(node),
            _ => None,
        })
        .expect("top-level statement")
}

#[test]
fn incremental_reparse_preserves_nonzero_source_id() {
    let source_id = SourceId::new(47);
    let old_source = "let before = 0\nfor x in xs junk end\nlet after = 1\n";
    let old = Arc::new(parse(source_id, tokenize(old_source)));
    let at = old_source.find("junk").expect("malformed token");
    let new_source = format!(
        "{}junk3{}",
        &old_source[..at],
        &old_source[at + "junk".len()..]
    );

    let out = incremental_reparse(&old, old_source, &new_source, at, at + "junk".len());
    assert_eq!(out.root.source_id(), source_id);
    assert!(green_eq(
        &out.root,
        &parse(source_id, tokenize(&new_source))
    ));
    let diagnostics = out.root.diagnostics();
    assert!(!diagnostics.is_empty());
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.span.source_id() == source_id)
    );
}
