//! ADR §7 effect-row CST/HIR regressions: canonical `-> T row` syntax.
//!
//! The CST keeps only row tokens in `EffectRowSpec`; HIR lowering validates
//! `pure`, label ordering/deduplication, and rejects removed legacy forms.

use std::sync::Arc;

use mora::common::types::{EffectRow, Type};
use mora::hir::{HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir};
use mora::syntax::red::{SyntaxElement, SyntaxNode};
use mora::syntax::{SyntaxKind, parse};
use mora::typeck::core::check_program;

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
    parse_hir(source, &mut ids).unwrap_or_else(|errors| panic!("HIR 翻译必须成功: {errors:?}"))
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
    let source = r#"fn pure_task(x: int) -> int pure {
return x
}
"#;
    let root = parse_lossless(source);
    let specs = nodes_of_kind(&root, SyntaxKind::EffectRowSpec);
    assert_eq!(specs.len(), 1, "`pure` 必须落成一个 EffectRowSpec 节点");
    assert_eq!(significant_tokens(&specs[0]), vec!["pure"]);

    let program = lower(source);
    assert_eq!(
        fn_effect(&program),
        Some(&EffectRow::Empty),
        "pure 必须 lowering 成空行"
    );
}

#[test]
fn tuple_return_type_precedes_the_effect_row() {
    let source = r#"fn tuple_result(x: int) -> (int, string) io, async {
  return (x, "ok")
}
"#;
    let root = parse_lossless(source);
    let specs = nodes_of_kind(&root, SyntaxKind::EffectRowSpec);
    assert_eq!(specs.len(), 1);
    assert_eq!(significant_tokens(&specs[0]), vec!["io", ",", "async"]);
    let program = lower(source);
    assert_eq!(
        fn_effect(&program),
        Some(&EffectRow::Cons(
            "io".to_string(),
            Box::new(EffectRow::Cons(
                "async".to_string(),
                Box::new(EffectRow::Empty)
            ))
        ))
    );
    let HirStmtKind::FnDef { return_type, .. } = &fn_def(&program).kind else {
        unreachable!("fn_def 已按 FnDef 过滤");
    };
    assert_eq!(
        return_type.as_ref().map(|hint| hint.to_type().clone()),
        Some(Type::Tuple(vec![
            Box::new(Type::Int),
            Box::new(Type::String)
        ])),
        "tuple return type must survive HIR lowering ahead of the effect row"
    );
}

#[test]
fn effect_labels_keep_source_order_and_dedupe() {
    let source = r#"fn io_async(x: int) -> int io, io, async {
return x
}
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
fn builtin_effect_labels_are_accepted_in_one_row() {
    let source = "fn f() -> int io, async, stm, io {\n  return 1\n}\n";
    assert_eq!(
        fn_effect(&lower(source)),
        Some(&EffectRow::Cons(
            "io".to_string(),
            Box::new(EffectRow::Cons(
                "async".to_string(),
                Box::new(EffectRow::Cons(
                    "stm".to_string(),
                    Box::new(EffectRow::Empty)
                ))
            ))
        ))
    );
}

#[test]
fn removed_row_variable_syntax_is_rejected() {
    let source = "fn open_row() -> int io, ..r {\n  return 1\n}\n";
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(source, &mut ids)
        .err()
        .expect("removed row-variable syntax must be rejected");
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("effect row")),
        "{errors:?}"
    );
}

#[test]
fn removed_bang_effect_syntax_is_rejected() {
    let source = "fn f() -> int ! io {\n  return 1\n}\n";
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(source, &mut ids)
        .err()
        .expect("removed bang effect syntax must be rejected");
    assert!(!errors.is_empty(), "{errors:?}");
}

#[test]
fn missing_annotation_stays_none() {
    let source = r#"fn plain() -> int {
return 1
}
"#;
    let root = parse_lossless(source);
    assert!(
        nodes_of_kind(&root, SyntaxKind::EffectRowSpec).is_empty(),
        "省略效果行时不得产出 EffectRowSpec"
    );
    assert_eq!(fn_effect(&lower(source)), None);
}

#[test]
fn omitted_effect_row_accepts_pure_body() {
    let program = lower("fn plain() -> int {\n  return 1\n}\n");
    let output = check_program(&program);
    assert!(output.errors.is_empty(), "{:?}", output.errors);
    assert_eq!(output.fn_effect_row("plain"), Some(&EffectRow::Empty));
}

#[test]
fn omitted_effect_row_rejects_effectful_body() {
    let program =
        lower("effect Eff(): nil\nfn impure() -> int {\n  perform Eff()\n  return 1\n}\n");
    let output = check_program(&program);
    let messages = output
        .errors
        .iter()
        .map(|error| error.message.as_str())
        .collect::<Vec<_>>();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("fn 'impure' declared effect row `! pure`")),
        "omitted effect row must be checked as explicit pure: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("body performs forbidden effect(s): Eff")),
        "effectful body must be rejected under the implicit pure row: {messages:?}"
    );
    assert_eq!(output.fn_effect_row("impure"), Some(&EffectRow::Empty));
}

#[test]
fn trait_and_impl_methods_keep_their_effect_rows() {
    let source = r#"trait Observed {
fn observe(self) -> int io
}
struct S {
x: int
}
impl Observed for S {
fn observe(self) -> int pure {
return self.x
}
}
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
        "trait 方法签名的 io 行必须进 HIR"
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
        "impl 方法签名的 pure 行必须进 HIR（空行仍是显式注解）"
    );
}

#[test]
fn trailing_comma_is_a_translation_error_not_a_guessed_row() {
    let source = "fn empty_row() -> int io, {\n  return 1\n}\n";
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(source, &mut ids)
        .err()
        .expect("trailing-comma effect row must be rejected");
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("effect row")),
        "{errors:?}"
    );
}

#[test]
fn malformed_effect_row_separators_are_translation_errors() {
    let cases = [
        "fn f() -> int io async {\n  return 1\n}\n",
        "fn f() -> int io, {\n  return 1\n}\n",
        "fn f() -> int io,,async {\n  return 1\n}\n",
    ];
    for source in cases {
        let mut ids = NodeIdGen::new();
        let errors = parse_hir(source, &mut ids)
            .err()
            .expect("malformed effect rows must be rejected");
        assert!(
            !errors.is_empty(),
            "{source:?} must produce a translation error"
        );
    }
}

#[test]
fn pure_combined_with_labels_is_a_translation_error() {
    let source = "fn mixed() -> int pure, io {\nreturn 1\n}\n";
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(source, &mut ids)
        .err()
        .expect("pure 与其他标签混用必须报翻译错误（失败不返回半成品 HIR）");
    assert_eq!(errors.len(), 1, "pure 与其他标签混用必须报错: {errors:?}");
    assert!(
        errors[0].message.contains("pure"),
        "错误必须点名 pure: {errors:?}"
    );
}
