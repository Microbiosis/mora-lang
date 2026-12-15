//! Stage B / B2b-2b 验收：CST → HIR 全量翻译。

use mora::common::BinaryOp;
use mora::hir::{HirExpr, HirExprKind, HirStmt, HirStmtKind, NodeIdGen, parse_hir};

fn lower(source: &str) -> Vec<HirStmt> {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids)
        .unwrap_or_else(|errors| panic!("翻译失败 {errors:?}\n{source}"))
        .stmts
}

fn let_value(source: &str) -> HirExpr {
    for mut stmt in lower(source) {
        if matches!(&stmt.kind, HirStmtKind::Let { value: Some(_), .. }) {
            let kind = std::mem::replace(&mut stmt.kind, HirStmtKind::Break { label: None });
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
    let source = "struct P {\nx: int = 0\n}\n\nenum E {\nA\nB(int)\n}\n\nfn f(a: int) -> int {\nif a > 0 {\nreturn a\n} else {\nreturn 0\n}\n}\n\nlet q = f(1)\n";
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
        let program = parse_hir(&source, &mut ids).unwrap_or_else(|errors| {
            panic!(
                "{}: {} 处翻译错误，首 5 条: {:?}",
                path.display(),
                errors.len(),
                errors.iter().take(5).collect::<Vec<_>>()
            )
        });
        total += program.len();
    }
    assert!(total >= 200, "语句数量异常偏少: {total}");
}

#[test]
fn assign_keyword_is_not_a_target_name() {
    // `assign name = value`：关键字 assign 本身是 Ident token，不得被当作目标名。
    let source = "let mut x = 1\nx = 2\nx = 3\nx\n";
    let mut ids = mora::hir::NodeIdGen::new();
    let program = mora::hir::parse_hir(source, &mut ids)
        .unwrap_or_else(|errors| panic!("翻译必须无损: {errors:?}"));
    let mut targets = Vec::new();
    collect_assign_targets(&program.stmts, &mut targets);
    assert_eq!(
        targets,
        vec!["x".to_string(), "x".to_string()],
        "关键字不得成为目标名"
    );
}

/// D1 定稿回归：翻译错误是结构化的 HirLowerError，带 0 基 span，
/// Display 排成与 CLI 既有文本一致的 1 基行列。
#[test]
fn translation_error_carries_structured_span_and_cli_text() {
    let mut ids = NodeIdGen::new();
    let errors = parse_hir("fn empty_row() -> int io, 123 {\nreturn 1\n}\n", &mut ids)
        .err()
        .expect("非法 effect row 标签必须报翻译错误（Result 语义：失败不返回程序）");
    assert_eq!(errors.len(), 1, "必须恰一条翻译错误: {errors:?}");
    let error = errors.first().expect("上面已断言恰一条");
    assert!(
        error.message.contains("effect row"),
        "消息正文不含位置后缀: {error:?}"
    );
    let (line, column) = error.external_position().expect("翻译错误必须带结构化位置");
    assert_eq!((line, column), (1, 23), "非法 effect row 标签的位置");
    assert_eq!(
        error.to_string(),
        format!("{} at {line}:{column}", error.message),
        "Display 必须与 CLI 既有「消息 at 行:列」文本一致"
    );
    // 供 CLI 诊断排版：实现 std::error::Error 后可直接装箱/打印。
    let as_error: &dyn std::error::Error = error;
    assert!(as_error.to_string().contains("effect row"));
}

/// D1 定稿回归：翻译前置闸（词法 / 规模超限）的错误没有结构化 span，
/// 但消息文本本身已带 1 基行列，Display 原样保留。
#[test]
fn precheck_error_has_no_structured_span_but_keeps_position_text() {
    let source = format!("let x = {}1{}\n", "(".repeat(600), ")".repeat(600));
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(&source, &mut ids)
        .err()
        .expect("括号深度超过前置闸上限必须报翻译错误");
    assert!(!errors.is_empty());
    let error = errors.first().expect("至少一条错误");
    assert!(error.span.is_none(), "前置闸错误没有结构化 span: {error:?}");
    assert!(
        error.message.contains("nesting too deep"),
        "前置闸消息必须点名超限原因: {error:?}"
    );
    assert!(
        error.message.contains("at line 1, column"),
        "前置闸消息必须自带 1 基行列: {error:?}"
    );
    assert_eq!(
        error.to_string(),
        error.message,
        "无结构化位置时 Display 原样输出消息"
    );
}

fn collect_assign_targets(stmts: &[mora::hir::HirStmt], out: &mut Vec<String>) {
    use mora::hir::node::HirStmtKind;
    for stmt in stmts {
        match &stmt.kind {
            HirStmtKind::Assign { target, .. } => out.push(target.root_name().to_string()),
            HirStmtKind::Public { decl, .. } => {
                let one = std::slice::from_ref(decl.as_ref());
                collect_assign_targets(one, out);
            }
            _ => {}
        }
    }
}
