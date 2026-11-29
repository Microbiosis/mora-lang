//! Stage C / C2 验收：容错解析器把全仓 `.mora` 解析为结构树，且**零 `ErrorNode`**。
//!
//! 容错性由 `cst_lossless` 的无损不变量保证；本文件只回答一件事：
//! 仓库里所有真实 Mora 源码都能被结构化，没有落到错误恢复路径。

use std::collections::BTreeMap;

use mora::syntax::red::SyntaxNode;
use mora::syntax::{SyntaxKind, parse};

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

fn error_tokens(root: &SyntaxNode) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        if node.kind() == SyntaxKind::ErrorNode {
            let text = node.to_text();
            out.push((node.offset(), text));
            continue;
        }
        for child in node.children() {
            if let mora::syntax::red::SyntaxElement::Node(n) = child {
                stack.push((*n).clone());
            }
        }
    }
    out
}

#[test]
fn all_repo_mora_files_parse_without_error_nodes() {
    let files = repo_mora_files();
    assert!(
        files.len() >= 20,
        "expected many .mora files, got {}",
        files.len()
    );
    let mut failures: BTreeMap<String, Vec<(u32, String)>> = BTreeMap::new();
    for path in &files {
        let src = std::fs::read_to_string(path).expect("read");
        let root = parse(&src);
        assert_eq!(
            root.to_text(),
            src,
            "lossless roundtrip broke for {}",
            path.display()
        );
        let errs = error_tokens(&root);
        if !errs.is_empty() {
            let mut errs = errs;
            errs.sort_by_key(|(o, _)| *o);
            failures.insert(path.display().to_string(), errs);
        }
    }
    if !failures.is_empty() {
        let mut report = String::new();
        for (path, errs) in &failures {
            report.push_str(&format!("\n{path} ({} error nodes)\n", errs.len()));
            for (offset, text) in errs.iter().take(3) {
                report.push_str(&format!("  @{offset}: {:?}\n", text));
            }
        }
        panic!("files parsed with error recovery:{report}");
    }
}

#[test]
fn structured_tree_has_nested_statements() {
    let src = "task add(a: int, b: int): int\n  return a + b\nend\n\nlet x = add(1, 2)\n";
    let root = parse(src);
    let mut kinds = Vec::new();
    let mut stack = vec![(*root).clone()];
    while let Some(node) = stack.pop() {
        kinds.push(node.kind());
        for child in node.children() {
            if let mora::syntax::red::SyntaxElement::Node(n) = child {
                stack.push((*n).clone());
            }
        }
    }
    assert!(kinds.contains(&SyntaxKind::FnDef), "expected FnDef node");
    assert!(
        kinds.contains(&SyntaxKind::ParamList),
        "expected ParamList node"
    );
    assert!(
        kinds.contains(&SyntaxKind::ReturnStmt),
        "expected ReturnStmt node"
    );
    assert!(
        kinds.contains(&SyntaxKind::LetStmt),
        "expected LetStmt node"
    );
    assert!(
        kinds.contains(&SyntaxKind::CallExpr),
        "expected CallExpr node"
    );
}
