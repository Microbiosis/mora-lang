//! Stage B / B2b-2b 验收：CST → HIR 全量翻译。

use mora::common::BinaryOp;
use mora::hir::{HirExpr, HirExprKind, HirStmt, HirStmtKind, NodeIdGen, parse_hir};

fn lower(source: &str) -> Vec<HirStmt> {
    let mut ids = NodeIdGen::new();
    let (program, errors) = parse_hir(source, &mut ids);
    assert!(errors.is_empty(), "翻译失败 {errors:?}\n{source}");
    program.stmts
}

fn let_value(source: &str) -> HirExpr {
    for mut stmt in lower(source) {
        if matches!(&stmt.kind, HirStmtKind::Let { value: Some(_), .. }) {
            let kind = std::mem::replace(&mut stmt.kind, HirStmtKind::Commit);
            if let HirStmtKind::Let { value, .. } = kind {
                return value.expect("已确认存在");
            }
        }
    }
    panic!("没有 let 绑定");
}

#[test]
fn precedence_and_associativity() {
    match &let_value("let a = 1 + 2 * 3\n").kind {
        HirExprKind::Binary { op, right, .. } => {
            assert_eq!(*op, BinaryOp::Add);
            assert!(matches!(
                right.kind,
                HirExprKind::Binary {
                    op: BinaryOp::Mul,
                    ..
                }
            ));
        }
        other => panic!("根应为 Add，实得 {other:?}"),
    }
    match &let_value("let a = 1 - 2 - 3\n").kind {
        HirExprKind::Binary { left, .. } => {
            assert!(matches!(
                left.kind,
                HirExprKind::Binary {
                    op: BinaryOp::Sub,
                    ..
                }
            ));
        }
        other => panic!("左结合失败: {other:?}"),
    }
    match &let_value("let a = 2 ** 3 ** 2\n").kind {
        HirExprKind::Binary { op, right, .. } => {
            assert_eq!(*op, BinaryOp::Pow);
            assert!(matches!(
                right.kind,
                HirExprKind::Binary {
                    op: BinaryOp::Pow,
                    ..
                }
            ));
        }
        other => panic!("右结合失败: {other:?}"),
    }
}

#[test]
fn calls_methods_and_fields() {
    match &let_value("let a = f(1).g(2)\n").kind {
        HirExprKind::MethodCall {
            method,
            receiver,
            args,
            ..
        } => {
            assert_eq!(method, "g");
            assert_eq!(args.len(), 1);
            assert!(matches!(receiver.kind, HirExprKind::Call { .. }));
        }
        other => panic!("应为方法调用，实得 {other:?}"),
    }
    match &let_value("let a = p.x + p.y\n").kind {
        HirExprKind::Binary { left, right, .. } => {
            assert!(matches!(left.kind, HirExprKind::Field { .. }));
            assert!(matches!(right.kind, HirExprKind::Field { .. }));
        }
        other => panic!("字段访问失败: {other:?}"),
    }
}

#[test]
fn statements_and_declarations_translate() {
    let source = "struct P\nx: int = 0\nend\n\nenum E\nA\nB(int)\nend\n\ntask f(a: int): int\nif a > 0 then\nreturn a\nelse\nreturn 0\nend\nend\n\nlet q = f(1)\n";
    let stmts = lower(source);
    assert!(
        stmts
            .iter()
            .any(|s| matches!(s.kind, HirStmtKind::StructDef { .. }))
    );
    assert!(
        stmts
            .iter()
            .any(|s| matches!(s.kind, HirStmtKind::EnumDef { .. }))
    );
    assert!(
        stmts
            .iter()
            .any(|s| matches!(s.kind, HirStmtKind::FnDef { .. }))
    );
    assert!(
        stmts
            .iter()
            .any(|s| matches!(s.kind, HirStmtKind::Let { .. }))
    );
}

#[test]
fn every_repo_file_translates() {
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
    let mut total = 0usize;
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read");
        let mut ids = NodeIdGen::new();
        let (program, errors) = parse_hir(&source, &mut ids);
        assert!(
            errors.is_empty(),
            "{}: {} 处翻译错误，首 5 条: {:?}",
            path.display(),
            errors.len(),
            errors.iter().take(5).collect::<Vec<_>>()
        );
        total += program.len();
    }
    assert!(total >= 200, "语句数量异常偏少: {total}");
}

#[test]
fn assign_keyword_is_not_a_target_name() {
    // `assign name = value`：关键字 assign 本身是 Ident token，不得被当作目标名。
    let source = "let x = 1\nassign x = 2\nx = 3\nx\n";
    let mut ids = mora::hir::NodeIdGen::new();
    let (program, errors) = mora::hir::parse_hir(source, &mut ids);
    assert!(errors.is_empty(), "翻译必须无损: {errors:?}");
    let mut targets = Vec::new();
    collect_assign_targets(&program.stmts, &mut targets);
    assert_eq!(
        targets,
        vec!["x".to_string(), "x".to_string()],
        "assign 关键字不得成为目标名"
    );
}

fn collect_assign_targets(stmts: &[mora::hir::HirStmt], out: &mut Vec<String>) {
    use mora::hir::node::HirStmtKind;
    for stmt in stmts {
        match &stmt.kind {
            HirStmtKind::Assign { target, .. } => out.push(target.clone()),
            HirStmtKind::Export { decl, .. } => {
                let one = std::slice::from_ref(decl.as_ref());
                collect_assign_targets(one, out);
            }
            _ => {}
        }
    }
}
