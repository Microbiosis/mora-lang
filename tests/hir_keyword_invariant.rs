//! 上下文关键字不得作为普通变量出现在 HIR 里。
//!
//! `spawn` 错位的直接特征就是 `HirExprKind::Variable("spawn")`：词法上是 Ident，
//! 语法上却是上下文关键字。它一旦作为变量出现，说明 token 被某条通用产生式吃掉了。
//! 零 ErrorNode 与无损往返都发现不了这一类，只有对 HIR 结构本身做断言才行。

use mora::hir::node::HirExprKind;
use mora::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use mora::hir::{NodeIdGen, parse_hir};

const CONTEXT_KEYWORDS: &[&str] = &[
    "spawn",
    "perform",
    "handle",
    "assign",
    "export",
    "impl",
    "trait",
    "kernel",
    "select",
    "parallel",
    "worker",
    "defer",
    "no_grad",
    "transaction",
    "commit",
    "rollback",
    "eval",
    "aggregate",
    "while",
    "match",
    "let",
    "return",
    "break",
    "continue",
    "import",
    "enum",
    "struct",
    "macro",
    "task",
    "if",
    "then",
    "else",
    "end",
    "with",
    "case",
    "resume",
];

#[test]
fn context_keywords_never_appear_as_variables() {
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
    assert!(files.len() >= 20);
    let mut violations: Vec<String> = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read");
        let mut ids = NodeIdGen::new();
        let (hir, errors) = parse_hir(&source, &mut ids);
        assert!(errors.is_empty(), "{}: {errors:?}", path.display());
        let mut stack: Vec<HirChildRef> = hir.stmts.iter().rev().map(HirChildRef::Stmt).collect();
        let mut buffer = Vec::new();
        while let Some(node) = stack.pop() {
            buffer.clear();
            match node {
                HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut buffer),
                HirChildRef::Expr(expr) => {
                    if let HirExprKind::Variable(name) = &expr.kind
                        && CONTEXT_KEYWORDS.contains(&name.as_str())
                    {
                        violations.push(format!(
                            "{}: {} @ {}:{}",
                            path.display(),
                            name,
                            expr.span.span.line + 1,
                            expr.span.span.column + 1
                        ));
                    }
                    children_of_expr(expr, &mut buffer);
                }
            }
            stack.extend(buffer.drain(..).rev());
        }
    }
    assert!(
        violations.is_empty(),
        "上下文关键字被当成变量（token 落错产生式）共 {} 处:\n{}",
        violations.len(),
        violations
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
