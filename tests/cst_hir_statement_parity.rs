//! CST -> HIR 顶层语句结构不变量：每个 CST 顶层语句节点都必须产出恰好一个 HIR 顶层 stmt。
//!
//! 为什么需要它：CST 解析器是容错的，任何「解析器把后续声明吞进某个节点」的缺陷都
//! 不会产生 ErrorNode，而是表现为 HIR 顶层 stmt 数比 CST 顶层语句节点数少——即
//! **静默截断**。这类缺陷此前只在具体功能上暴露（例如 `defer stream.close()` 把
//! std/net/http 的第 28 个之后的 task 全部吞掉，get/post 消失）。
//!
//! 本测试对全仓 std/ examples/ test_data/ 的每个 .mora 直接断言两侧计数相等，
//! 失败时打印文件与两个计数；不使用旧管线的任何产物。

use std::path::{Path, PathBuf};

use mora::hir::{NodeIdGen, parse_hir};
use mora::syntax::red::SyntaxElement;
use mora::syntax::{SyntaxKind, parse_green, red::SyntaxNode};

fn collect_mora_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_mora_files(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("mora") {
            out.push(path);
        }
    }
}

/// CST 顶层的语句节点数（容错解析后，SourceFile 的 Node 子元素）。
///
/// token 子元素只有空白/换行/注释与个别关键字 token；语句本身全部是 Node。
/// `ExportDecl` 是**标记节点**（只有 `export` 关键字），它与紧随其后的声明节点两者
/// 合成一个 HIR `Export` stmt，因此计数时排除。
fn cst_top_level_statements(root: &SyntaxNode) -> usize {
    root.children()
        .iter()
        .filter(|element| match element {
            SyntaxElement::Node(node) => node.kind() != SyntaxKind::ExportDecl,
            SyntaxElement::Token(_) => false,
        })
        .count()
}

#[test]
fn cst_and_hir_top_level_statement_counts_match_for_all_corpus_files() {
    let root_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for sub in ["std", "examples", "test_data"] {
        collect_mora_files(&root_dir.join(sub), &mut files);
    }
    files.sort();
    assert!(!files.is_empty(), "语料目录里必须有 .mora 文件");

    let mut failures = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root_dir)
            .unwrap_or(path)
            .display()
            .to_string()
            .replace('\\', "/");
        let source = std::fs::read_to_string(path).expect("读取 .mora 源码");
        let green = parse_green(&source);
        let cst_root = SyntaxNode::new_root(green);
        let cst_statements = cst_top_level_statements(&cst_root);
        let mut ids = NodeIdGen::new();
        let program = match parse_hir(&source, &mut ids) {
            Ok(program) => program,
            Err(errors) => {
                failures.push(format!(
                    "{rel}: HIR 翻译错误 {} 条（首个：{}）",
                    errors.len(),
                    errors
                        .first()
                        .map(|error| error.to_string())
                        .unwrap_or_default()
                ));
                continue;
            }
        };
        let hir_statements = program.stmts.len();
        if cst_statements != hir_statements {
            failures.push(format!(
                "{rel}: CST 顶层语句节点 {cst_statements} 个，HIR 顶层 stmt {hir_statements} 个"
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "CST/HIR 顶层语句结构不变量被破坏（疑似解析器静默截断）{} 个文件:\n{}",
        failures.len(),
        failures.join("\n")
    );
    println!("CST/HIR 顶层语句结构不变量: {} 个文件通过", files.len());
}

#[test]
fn std_net_http_keeps_every_top_level_task() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("std/net/http.mora");
    let source = std::fs::read_to_string(&path).expect("读取 std/net/http.mora");
    let mut ids = NodeIdGen::new();
    let program = parse_hir(&source, &mut ids)
        .unwrap_or_else(|errors| panic!("std/net/http 翻译必须无缺口: {errors:?}"));
    use mora::hir::HirStmtKind;
    let mut task_names = Vec::new();
    for stmt in program.stmts.iter() {
        let kind = match &stmt.kind {
            HirStmtKind::Export { decl, .. } => &decl.kind,
            other => other,
        };
        if let HirStmtKind::FnDef { name, .. } = kind {
            task_names.push(name.clone());
        }
    }
    // std/net/http 顶层 task 数：41（含 Foundation #1 新增的 bytes_response /
    // send_bytes_request_on / request_bytes）。若解析器再次吞声明，这里会变小。
    assert_eq!(
        task_names.len(),
        41,
        "std/net/http 顶层 task 数必须为 41（实际 {:?}）",
        task_names
    );
    for expected in [
        "bytes_response",
        "request_bytes",
        "get",
        "post",
        "open_sse",
        "https_get",
        "https_post_chunked",
    ] {
        assert!(
            task_names.iter().any(|name| name == expected),
            "std/net/http 必须保留顶层 task {expected}"
        );
    }
}

#[test]
fn syntax_kind_trivia_check_is_stable() {
    // 结构不变量依赖「语句全部是 Node」这一前提：换行/空白/注释是 trivia token。
    assert!(SyntaxKind::Newline.is_trivia());
    assert!(SyntaxKind::Whitespace.is_trivia());
    assert!(SyntaxKind::Comment.is_trivia());
    assert!(!SyntaxKind::FnDef.is_trivia());
}
