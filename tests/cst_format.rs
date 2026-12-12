//! Stage C / C3 验收：CST 语义格式化器。
//!
//! 取代原 token 流格式化器的「保行数」契约，改用四条可直接验证的性质：
//! 1. 幂等：`format(format(x)) == format(x)`
//! 2. 无损：非 trivia token 序列（含注释）格式化前后完全一致
//! 3. 结构缩进：块体 +1 层，`end` / `else` 回到块起始层
//! 4. 区间格式化只改目标子树：前后缀逐字节不变

use mora::syntax::format::{format_cst_with_tokens, format_document, format_range};
use mora::syntax::green::{GreenChild, GreenNode};
use mora::syntax::{SyntaxKind, parse_green_v2};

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

/// 语义相关的 CST token：去掉空白与换行，保留注释、字面量与标识符原文。
fn significant_tokens(root: &GreenNode) -> Vec<(SyntaxKind, String)> {
    fn walk(node: &GreenNode, out: &mut Vec<(SyntaxKind, String)>) {
        for child in node.children() {
            match child {
                GreenChild::Token(token) => {
                    if !matches!(token.kind(), SyntaxKind::Whitespace | SyntaxKind::Newline) {
                        out.push((token.kind(), token.text().to_string()));
                    }
                }
                GreenChild::Node(child) => walk(child, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

/// 不重新词法化格式化产物；直接比较渲染器记录的 token 种类、文本和字节边界。
fn assert_rendered_tokens_match_source(
    source_tokens: &[(SyntaxKind, String)],
    rendered: &mora::syntax::format::FormattedDocument,
) {
    let rendered_tokens: Vec<(SyntaxKind, String)> = rendered
        .tokens
        .iter()
        .map(|token| (token.kind, token.text.clone()))
        .collect();
    assert_eq!(
        rendered_tokens, source_tokens,
        "rendered token stream changed"
    );

    let mut previous_end = 0usize;
    for token in &rendered.tokens {
        assert!(
            token.start >= previous_end,
            "rendered token boundaries overlap or reorder: {token:?}"
        );
        assert_eq!(
            token.end - token.start,
            token.text.len(),
            "rendered token boundary has the wrong width: {token:?}"
        );
        assert_eq!(
            &rendered.text[token.start..token.end],
            token.text,
            "rendered token does not match its output slice: {token:?}"
        );
        previous_end = token.end;
    }
}

#[test]
fn formatting_is_idempotent_on_every_repo_file() {
    let files = repo_mora_files();
    assert!(
        files.len() >= 20,
        "expected many .mora files, got {}",
        files.len()
    );
    for path in files {
        let src = std::fs::read_to_string(&path).expect("read");
        let once = format_document(&src);
        let twice = format_document(&once);
        assert_eq!(
            once,
            twice,
            "formatting is not idempotent for {}",
            path.display()
        );
    }
}

#[test]
fn formatting_preserves_the_token_stream() {
    let files = repo_mora_files();
    for path in files {
        let src = std::fs::read_to_string(&path).expect("read");
        let rendered = format_cst_with_tokens(&parse_green_v2(&src));
        assert_eq!(rendered.text, format_document(&src));
        assert_rendered_tokens_match_source(&significant_tokens(&parse_green_v2(&src)), &rendered);
    }
}

#[test]
fn nested_blocks_get_structural_indent() {
    let src = "fn f(a: int,b: int) -> int {\n      return a+b\n}\n";
    let expected = "fn f(a: int, b: int) -> int {\n  return a + b\n}\n";
    assert_eq!(format_document(src), expected);
}

#[test]
fn else_stays_at_block_level() {
    let src = "if x>2 then\n  print( \"hi\" ,x)\nelse\n  print(0)\nend\n";
    let expected = "if x > 2 then\n  print(\"hi\", x)\nelse\n  print(0)\nend\n";
    assert_eq!(format_document(src), expected);
}

#[test]
fn blank_runs_collapse_to_one_line() {
    let src = "let a = 1\n\n\n\n\nlet b = 2\n";
    assert_eq!(format_document(src), "let a = 1\n\nlet b = 2\n");
}

#[test]
fn comments_survive_with_block_indentation() {
    let src = "fn f() -> int {\n// keep me\nreturn 1\n}\n";
    let out = format_document(src);
    assert!(out.contains("// keep me"), "comment dropped: {out}");
    assert!(
        out.lines().any(|l| l == "  // keep me"),
        "comment not re-indented:\n{out}"
    );
}

#[test]
fn range_formatting_keeps_prefix_and_suffix_bytes() {
    let src = "let a=1\n\nlet b=2\n\nlet c=3\n";
    let start = src.find("let b").expect("find b");
    let end = start + "let b=2".len();
    let (s, e, replacement) = format_range(src, start, end).expect("range format");
    assert!(
        s <= start && end <= e,
        "returned range {s}..{e} does not cover the request {start}..{end}"
    );
    let mut rebuilt = String::new();
    rebuilt.push_str(&src[..s]);
    rebuilt.push_str(&replacement);
    rebuilt.push_str(&src[e..]);
    assert_eq!(
        rebuilt, "let a=1\n\nlet b = 2\n\nlet c=3\n",
        "range formatting must only rewrite the target subtree"
    );
}

#[test]
fn handle_brace_blocks_are_structurally_indented() {
    let source = "let h = handle Eff {\nperform Eff(1)\n} {\nprint(0)\n}\n";
    let once = format_document(source);
    assert_eq!(format_document(&once), once, "handle 格式化必须幂等");
    assert!(
        once.contains("\n  perform Eff(1)\n"),
        "handle body 必须缩进一层:\n{once}"
    );
    assert!(
        once.contains("\n  print(0)\n"),
        "handler 必须缩进一层:\n{once}"
    );
    assert!(
        once.lines().any(|line| line == "}"),
        "闭合花括号必须回到块起始层:\n{once}"
    );
}
