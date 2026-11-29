//! effect row 注解的 CST / HIR 结构回归：`! pure`、标签集合、`..r` 行变量。
//!
//! 两层都要断言：CST 只把 `!` 之后的注解 token 留在 EffectRowSpec 里，语义
//! （pure / 标签顺序 / 行变量）由 HIR lowering 按
//! `旧前端::parse_effect_row_annotation` 同一份规则还原成
//! `crate::common::types::EffectRow`。只看「零 ErrorNode + 无损往返」既证明不了
//! 注解落在正确产生式里，也证明不了标签顺序与行变量位置。

use std::sync::Arc;

use mora::common::types::EffectRow;
use mora::hir::{HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir};
use mora::syntax::red::{SyntaxElement, SyntaxNode};
use mora::syntax::{SyntaxKind, parse};

/// 全部指定种类的节点（先序，显式栈）。
fn nodes_of_kind(root: &Arc<SyntaxNode>, kind: SyntaxKind) -> Vec<Arc<SyntaxNode>> {
    let mut out = Vec::new();
    let mut stack: Vec<Arc<SyntaxNode>> = vec![Arc::clone(root)];
    while let Some(node) = stack.pop() {
        if node.kind() == kind {
            out.push(Arc::clone(&node));
        }
        for element in node.children() {
            if let SyntaxElement::Node(child) = element {
                stack.push(child);
            }
        }
    }
    out
}

/// 节点的全部非 trivia token 文本（按源码顺序）。
fn significant_tokens(node: &Arc<SyntaxNode>) -> Vec<String> {
    node.descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect()
}

/// CST 必须无损：树的原文逐字节等于源码。
fn parse_lossless(source: &str) -> Arc<SyntaxNode> {
    let root = parse(source);
    assert_eq!(root.to_text(), source, "CST 必须无损");
    root
}

/// 翻译必须成功：错误为空。
fn lower(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    let (program, errors) = parse_hir(source, &mut ids);
    assert!(errors.is_empty(), "HIR 翻译必须成功: {errors:?}");
    program
}

/// 取程序里唯一的顶层 FnDef。
fn fn_def(program: &HirProgram) -> &HirStmt {
    program
        .stmts
        .iter()
        .find(|stmt| matches!(stmt.kind, HirStmtKind::FnDef { .. }))
        .expect("程序里必须有 FnDef")
}

/// 取顶层 FnDef 的 effect 注解。
fn fn_effect(program: &HirProgram) -> Option<&EffectRow> {
    let HirStmtKind::FnDef {
        effect_annotation, ..
    } = &fn_def(program).kind
    else {
        unreachable!("fn_def 已经按 FnDef 过滤");
    };
    effect_annotation.as_ref()
}

#[test]
fn pure_is_an_empty_row_in_cst_and_hir() {
    let source = r#"task pure_task(x: int): int ! pure
return x
end
"#;
    let root = parse_lossless(source);
    let specs = nodes_of_kind(&root, SyntaxKind::EffectRowSpec);
    assert_eq!(specs.len(), 1, "`! pure` 必须落成一个 EffectRowSpec 节点");
    assert_eq!(significant_tokens(&specs[0]), vec!["pure"]);

    let program = lower(source);
    assert_eq!(
        fn_effect(&program),
        Some(&EffectRow::Empty),
        "pure 必须 lowering 成空行"
    );
}

#[test]
fn empty_braced_row_is_an_empty_row() {
    let source = r#"task nothing(): int ! {}
return 1
end
"#;
    let root = parse_lossless(source);
    let specs = nodes_of_kind(&root, SyntaxKind::EffectRowSpec);
    assert_eq!(specs.len(), 1);
    assert_eq!(significant_tokens(&specs[0]), vec!["{", "}"]);
    assert_eq!(fn_effect(&lower(source)), Some(&EffectRow::Empty));
}

#[test]
fn effect_labels_keep_source_order_and_dedupe() {
    let source = r#"task io_async(x: int): int ! io, io, async
return x
end
"#;
    let root = parse_lossless(source);
    let specs = nodes_of_kind(&root, SyntaxKind::EffectRowSpec);
    assert_eq!(
        significant_tokens(&specs[0]),
        vec!["io", ",", "io", ",", "async"]
    );

    let program = lower(source);
    let row = fn_effect(&program).expect("有 ! 注解就必须有 effect row");
    assert_eq!(
        row.labels(),
        vec!["io", "async"],
        "标签去重且保留首次出现的顺序"
    );
    assert_eq!(
        row,
        &EffectRow::Cons(
            "io".to_string(),
            Box::new(EffectRow::Cons(
                "async".to_string(),
                Box::new(EffectRow::Empty)
            ))
        )
    );
}

#[test]
fn braced_labels_without_tail_match_the_unbraced_form() {
    let braced = "task f(): int ! {io, async}\nreturn 1\nend\n";
    let unbraced = "task f(): int ! io, async\nreturn 1\nend\n";
    let braced_row = fn_effect(&lower(braced)).cloned();
    let unbraced_row = fn_effect(&lower(unbraced)).cloned();
    assert_eq!(braced_row, unbraced_row, "花括号只影响写法，不影响行");
    assert_eq!(
        braced_row,
        Some(EffectRow::Cons(
            "io".to_string(),
            Box::new(EffectRow::Cons(
                "async".to_string(),
                Box::new(EffectRow::Empty)
            ))
        ))
    );
}

#[test]
fn braced_row_variable_closes_the_label_chain() {
    let source = r#"task open_row(): int ! {io, ..r}
return 1
end
"#;
    let root = parse_lossless(source);
    let specs = nodes_of_kind(&root, SyntaxKind::EffectRowSpec);
    assert_eq!(
        significant_tokens(&specs[0]),
        vec!["{", "io", ",", "..", "r", "}"],
        "行变量必须以 .. 与名字两个 token 保留在注解节点里"
    );

    let program = lower(source);
    assert_eq!(
        fn_effect(&program),
        Some(&EffectRow::Cons(
            "io".to_string(),
            Box::new(EffectRow::Var("r".to_string()))
        )),
        "行变量必须成为 Cons 链的尾巴，而不是一个普通标签"
    );
}

#[test]
fn bare_row_variable_is_the_whole_row() {
    let source = r#"task only_tail(): int ! ..e
return 1
end
"#;
    let program = lower(source);
    assert_eq!(fn_effect(&program), Some(&EffectRow::Var("e".to_string())));
}

#[test]
fn missing_annotation_stays_none() {
    let source = r#"task plain(): int
return 1
end
"#;
    let root = parse_lossless(source);
    assert!(
        nodes_of_kind(&root, SyntaxKind::EffectRowSpec).is_empty(),
        "没有 ! 时不得产出 EffectRowSpec"
    );
    assert_eq!(fn_effect(&lower(source)), None);
}

#[test]
fn trait_and_impl_methods_keep_their_effect_rows() {
    let source = r#"trait Observed
task observe(self): int ! io
end
struct S
x: int
end
impl Observed for S
task observe(self): int ! pure
return self.x
end
end
"#;
    let program = lower(source);

    let trait_stmt = program
        .stmts
        .iter()
        .find(|stmt| matches!(stmt.kind, HirStmtKind::TraitDef { .. }))
        .expect("程序里必须有 TraitDef");
    let HirStmtKind::TraitDef { methods, .. } = &trait_stmt.kind else {
        unreachable!("已按 TraitDef 过滤");
    };
    assert_eq!(
        methods[0].effect_annotation,
        Some(EffectRow::Cons(
            "io".to_string(),
            Box::new(EffectRow::Empty)
        )),
        "trait 方法签名的 ! io 必须进 HIR"
    );

    let impl_stmt = program
        .stmts
        .iter()
        .find(|stmt| matches!(stmt.kind, HirStmtKind::ImplDef { .. }))
        .expect("程序里必须有 ImplDef");
    let HirStmtKind::ImplDef { methods, .. } = &impl_stmt.kind else {
        unreachable!("已按 ImplDef 过滤");
    };
    assert_eq!(
        methods[0].effect_annotation,
        Some(EffectRow::Empty),
        "impl 方法签名的 ! pure 必须进 HIR（空行仍是显式注解）"
    );
}

#[test]
fn empty_annotation_is_a_translation_error_not_a_guessed_row() {
    let source = "task empty_row(): int !\nreturn 1\nend\n";
    let mut ids = NodeIdGen::new();
    let (program, errors) = parse_hir(source, &mut ids);
    assert_eq!(
        errors.len(),
        1,
        "空 effect row 注解必须报一条翻译错误: {errors:?}"
    );
    assert!(
        errors[0].contains("effect row"),
        "错误必须点名 effect row: {errors:?}"
    );
    assert!(program.stmts.is_empty(), "无法还原注解时不能产出半个 FnDef");
}

#[test]
fn malformed_effect_row_separators_are_translation_errors() {
    let cases = [
        ("task f(): int ! io async\nreturn 1\nend\n", "逗号"),
        ("task f(): int ! io,\nreturn 1\nend\n", "逗号"),
        ("task f(): int ! {, io}\nreturn 1\nend\n", "空条目"),
    ];
    for (source, needle) in cases {
        let mut ids = NodeIdGen::new();
        let (program, errors) = parse_hir(source, &mut ids);
        assert_eq!(errors.len(), 1, "{source:?} 必须报一条翻译错误: {errors:?}");
        assert!(
            errors[0].contains(needle),
            "{source:?} 的错误必须点名 {needle}: {errors:?}"
        );
        assert!(
            program.stmts.is_empty(),
            "{source:?} 非法注解不得产出 FnDef"
        );
    }
}

#[test]
fn pure_combined_with_labels_is_a_translation_error() {
    let source = "task mixed(): int ! pure, io\nreturn 1\nend\n";
    let mut ids = NodeIdGen::new();
    let (program, errors) = parse_hir(source, &mut ids);
    assert_eq!(errors.len(), 1, "pure 与其他标签混用必须报错: {errors:?}");
    assert!(errors[0].contains("pure"), "错误必须点名 pure: {errors:?}");
    assert!(program.stmts.is_empty(), "非法注解不得产出 FnDef");
}
