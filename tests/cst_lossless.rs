//! Stage C / C1 验收：无损 CST 基座。
//!
//! 三项不变量：
//! 1. **无损**：`parse(src).to_text() == src`，对全仓 `.mora` 与残缺输入都成立。
//! 2. **覆盖**：token 偏移连续、无重叠，拼接严格还原源码。
//! 3. **结构安全**：50,000 层嵌套在 128 KiB 线程栈上可构造、遍历与析构。

use std::sync::Arc;

use mora::syntax::green::{GreenChild, GreenNode, GreenNodeBuilder};
use mora::syntax::{SyntaxKind, parse, tokenize};

fn repo_mora_files() -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "mora") {
                out.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for sub in ["std", "examples", "test_data"] {
        walk(&root.join(sub), &mut out);
    }
    out
}

#[test]
fn every_repo_mora_file_roundtrips_losslessly() {
    let files = repo_mora_files();
    assert!(
        files.len() >= 20,
        "expected many .mora files, got {}",
        files.len()
    );
    for path in files {
        let src = std::fs::read_to_string(&path).expect("read");
        let root = parse(&src);
        assert_eq!(
            root.to_text(),
            src,
            "lossless roundtrip failed for {}",
            path.display()
        );
    }
}

#[test]
fn tokens_cover_the_source_contiguously() {
    let src = "struct P\n  x: int\nend\n\n-- 注释\ntask f(a: int): int\n  return a + 1\nend\n";
    let lexemes = tokenize(src);
    let mut offset = 0usize;
    for lexeme in &lexemes {
        assert_eq!(lexeme.start, offset, "gap or overlap before {:?}", lexeme);
        offset = lexeme.end;
    }
    assert_eq!(offset, src.len(), "tokens must cover the whole source");
    let joined: String = lexemes.iter().map(|l| l.text(src)).collect();
    assert_eq!(joined, src);
}

#[test]
fn trivia_and_comments_are_preserved_as_tokens() {
    let src = "-- header\n\nlet x = 1  -- trailing\n";
    let kinds: Vec<SyntaxKind> = tokenize(src).iter().map(|l| l.kind).collect();
    assert!(kinds.contains(&SyntaxKind::Comment));
    assert!(kinds.contains(&SyntaxKind::Newline));
    assert!(kinds.contains(&SyntaxKind::Whitespace));
    assert_eq!(parse(src).to_text(), src);
}

#[test]
fn malformed_input_still_roundtrips() {
    // 未闭合字符串、非法字符、残缺块 —— 编辑器打字中途的真实形态。
    for src in [
        "let x = \"unterminated",
        "let § = 1",
        "if x then\n  y = 2\n",
        "task",
        "",
    ] {
        assert_eq!(parse(src).to_text(), src, "roundtrip failed for {src:?}");
    }
}

#[test]
fn red_tree_offsets_and_parent_links_are_consistent() {
    let src = "let x = 1\n\nprint(x)\n";
    let root = parse(src);
    let tokens = root.descendant_tokens();
    let mut offset = 0u32;
    for token in &tokens {
        assert_eq!(token.offset(), offset, "token offset drift at {:?}", token);
        offset += token.text().len() as u32;
        // 结构化后 token 可嵌套多层：父节点区间必须包含它。
        let (ps, pe) = token.parent().text_range();
        let (ts, te) = token.text_range();
        assert!(
            ps <= ts && te <= pe,
            "token {:?} range {ts}..{te} escapes parent {ps}..{pe}",
            token.text()
        );
    }
    assert_eq!(offset as usize, src.len());
    assert_eq!(root.text_range(), (0, src.len() as u32));
}

fn deep_tree(depth: usize) -> GreenNode {
    let mut builder = GreenNodeBuilder::new();
    for _ in 0..depth {
        builder.start_node(SyntaxKind::SourceFile);
    }
    builder.token(SyntaxKind::Ident, "x");
    for _ in 0..depth {
        builder.finish_node();
    }
    builder.finish()
}

#[test]
fn deep_nesting_is_stack_safe_in_a_small_thread() {
    let handle = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| {
            let root = deep_tree(50_000);
            assert_eq!(root.text_len(), 1);
            assert_eq!(root.to_text(), "x");
            drop(root);
        })
        .expect("spawn");
    handle
        .join()
        .expect("deep tree must not overflow the stack");
}

#[test]
fn green_subtrees_are_shared_not_copied() {
    let shared = Arc::new(GreenNode::new(
        SyntaxKind::SourceFile,
        vec![GreenChild::Token(mora::syntax::green::GreenToken::new(
            SyntaxKind::Ident,
            "shared",
        ))],
    ));
    let parent_a = GreenNode::new(
        SyntaxKind::SourceFile,
        vec![GreenChild::Node(Arc::clone(&shared))],
    );
    let parent_b = GreenNode::new(
        SyntaxKind::SourceFile,
        vec![GreenChild::Node(Arc::clone(&shared))],
    );
    assert_eq!(Arc::strong_count(&shared), 3);
    drop(parent_a);
    assert_eq!(Arc::strong_count(&shared), 2);
    assert_eq!(parent_b.to_text(), "shared");
}
