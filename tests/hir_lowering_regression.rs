//! HIR 前端缺口回归：复合模式 / TensorSlice / Try / DynTrait / Pipe / Quasiquote /
//! Quote / Worker.name / Transaction.compensation / Select 全部臂。
//!
//! 每项同时断言 CST 结构形状与 HIR 变体语义：CST 侧固定 token 归属与节点种类，
//! HIR 侧固定翻译后的结构。只看「parse_hir 零错误」不够——token 落进错误产生式
//! 也可能零错误（历史缺口正是这样漏掉的）。

use std::sync::Arc;

use mora::common::Literal;
use mora::hir::{
    HirCallee, HirExpr, HirExprKind, HirMatchArm, HirPattern, HirProgram, HirSelectArm,
    HirSliceAxis, HirStmt, HirStmtKind, NodeIdGen, children_of_expr, children_of_stmt, parse_hir,
};
use mora::syntax::red::{SyntaxElement, SyntaxNode};
use mora::syntax::{SyntaxKind, parse};

// ── 通用辅助 ─────────────────────────────────────────────────────

/// 解析 CST 并断言无损（绿树原文逐字节等于源码）。
fn parse_cst(source: &str) -> Arc<SyntaxNode> {
    let root = parse(source);
    assert_eq!(root.to_text(), source, "CST 必须无损");
    root
}

/// 翻译必须成功。
fn lower(source: &str) -> HirProgram {
    let mut ids = NodeIdGen::new();
    parse_hir(source, &mut ids)
        .unwrap_or_else(|errors| panic!("HIR 翻译必须成功: {errors:?}\n{source}"))
}

/// 翻译必须失败，且至少一条错误消息包含指定片段（负面用例）。
fn lower_err(source: &str, needle: &str) {
    let mut ids = NodeIdGen::new();
    let errors = parse_hir(source, &mut ids)
        .err()
        .expect("该源码必须报翻译错误");
    assert!(!errors.is_empty());
    assert!(
        errors.iter().any(|error| error.message.contains(needle)),
        "错误必须点名 {needle}: {errors:?}"
    );
}

/// 取块语句的语句列表（`HirStmtKind::Block` 的载荷）。
fn block_stmts(stmt: &HirStmt) -> &[HirStmt] {
    match &stmt.kind {
        HirStmtKind::Block(stmts) => stmts,
        other => panic!("期望块语句，实际 {other:?}"),
    }
}

/// 指定种类的全部节点（先序，显式栈）。
fn nodes_of_kind(root: &Arc<SyntaxNode>, kind: SyntaxKind) -> Vec<Arc<SyntaxNode>> {
    let mut out = Vec::new();
    let mut stack: Vec<Arc<SyntaxNode>> = vec![Arc::clone(root)];
    while let Some(node) = stack.pop() {
        if node.kind() == kind {
            out.push(Arc::clone(&node));
        }
        // 逆序压栈，弹出顺序才是源码顺序（先序）。
        let mut children: Vec<Arc<SyntaxNode>> = node
            .children()
            .into_iter()
            .filter_map(|element| match element {
                SyntaxElement::Node(child) => Some(child),
                SyntaxElement::Token(_) => None,
            })
            .collect();
        children.reverse();
        stack.extend(children);
    }
    out
}

/// 直属子节点的种类（不含 token）。
fn child_kinds(node: &Arc<SyntaxNode>) -> Vec<SyntaxKind> {
    node.children()
        .into_iter()
        .filter_map(|element| match element {
            SyntaxElement::Node(child) => Some(child.kind()),
            SyntaxElement::Token(_) => None,
        })
        .collect()
}

/// 显著 token 原文（按源码顺序）。
fn significant_tokens(node: &Arc<SyntaxNode>) -> Vec<String> {
    node.descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect()
}

/// 合法构造不得落进错误恢复节点。
fn assert_no_error_nodes(root: &Arc<SyntaxNode>) {
    assert!(
        nodes_of_kind(root, SyntaxKind::ErrorNode).is_empty(),
        "合法构造不应产生 ErrorNode: {:?}",
        nodes_of_kind(root, SyntaxKind::ErrorNode)
            .iter()
            .map(|node| node.to_text())
            .collect::<Vec<_>>()
    );
}

/// 先序收集整棵 HIR 的表达式节点（显式栈）。
fn all_exprs<'a>(program: &'a HirProgram) -> Vec<&'a HirExpr> {
    let mut out = Vec::new();
    let mut stack: Vec<mora::hir::HirChildRef<'a>> = program
        .stmts
        .iter()
        .rev()
        .map(mora::hir::HirChildRef::Stmt)
        .collect();
    let mut buffer = Vec::new();
    while let Some(node) = stack.pop() {
        buffer.clear();
        match node {
            mora::hir::HirChildRef::Expr(expr) => {
                out.push(expr);
                children_of_expr(expr, &mut buffer);
            }
            mora::hir::HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut buffer),
        }
        stack.extend(buffer.drain(..).rev());
    }
    out
}

/// 按谓词找第一个表达式节点。
fn find_expr(program: &HirProgram, pred: impl Fn(&HirExprKind) -> bool) -> &HirExpr {
    all_exprs(program)
        .into_iter()
        .find(|expr| pred(&expr.kind))
        .expect("没有找到目标表达式")
}

/// 第 index 条语句。
fn stmt_at(program: &HirProgram, index: usize) -> &HirStmt {
    program
        .stmts
        .get(index)
        .unwrap_or_else(|| panic!("程序缺少第 {index} 条语句"))
}

/// 第 index 条语句的 let 值。
fn let_value(program: &HirProgram, index: usize) -> &HirExpr {
    match &stmt_at(program, index).kind {
        HirStmtKind::Let {
            value: Some(value), ..
        } => value,
        other => panic!("第 {index} 条语句必须带值 let: {other:?}"),
    }
}

/// 第 index 条语句的 let 注解。
fn let_hint(program: &HirProgram, index: usize) -> Option<&mora::common::types::TypeHint> {
    match &stmt_at(program, index).kind {
        HirStmtKind::Let { type_hint, .. } => type_hint.as_ref(),
        other => panic!("第 {index} 条语句必须是 let: {other:?}"),
    }
}

fn is_int(expr: &HirExpr, expected: i64) -> bool {
    matches!(&expr.kind, HirExprKind::Literal(Literal::Int(value, _)) if *value == expected)
}

fn is_var(expr: &HirExpr, expected: &str) -> bool {
    matches!(&expr.kind, HirExprKind::Variable(name) if name == expected)
}

/// match 表达式的全部臂。
fn match_arms(program: &HirProgram) -> &[HirMatchArm] {
    match &find_expr(program, |kind| matches!(kind, HirExprKind::Match { .. })).kind {
        HirExprKind::Match { arms, .. } => arms,
        other => panic!("目标表达式不是 Match: {other:?}"),
    }
}

// ── 缺口 1：复合模式 ─────────────────────────────────────────────

const PATTERN_MATCH: &str = concat!(
    "match x with\n",
    "  [a, b, ..rest] -> 1\n",
    "  (a, b) -> 2\n",
    "  Point { x: a, y } -> 3\n",
    "  Some(a) -> 4\n",
    "  E::V(x) -> 5\n",
    "  a: int -> 6\n",
    "  {k: v, ..} -> 7\n",
    "  _ -> 8\n",
    "  ..rest -> 9\n",
    "  42 -> 10\n",
    "end\n",
);

#[test]
fn composite_pattern_cst_keeps_every_token_in_pattern_ref() {
    let root = parse_cst(PATTERN_MATCH);
    assert_no_error_nodes(&root);
    let arms = nodes_of_kind(&root, SyntaxKind::MatchArm);
    assert_eq!(arms.len(), 10, "十条臂");
    let patterns: Vec<Vec<String>> = arms
        .iter()
        .map(|arm| {
            let pattern = arm
                .children()
                .into_iter()
                .find_map(|element| match element {
                    SyntaxElement::Node(node) if node.kind() == SyntaxKind::PatternRef => {
                        Some(node)
                    }
                    _ => None,
                })
                .expect("每个臂都必须有 PatternRef");
            significant_tokens(&pattern)
        })
        .collect();
    assert_eq!(
        patterns[0],
        vec!["[", "a", ",", "b", ",", "..", "rest", "]"]
    );
    assert_eq!(patterns[1], vec!["(", "a", ",", "b", ")"]);
    assert_eq!(
        patterns[2],
        vec!["Point", "{", "x", ":", "a", ",", "y", "}"]
    );
    assert_eq!(patterns[3], vec!["Some", "(", "a", ")"]);
    assert_eq!(patterns[4], vec!["E", "::", "V", "(", "x", ")"]);
    assert_eq!(patterns[5], vec!["a", ":", "int"]);
    assert_eq!(patterns[6], vec!["{", "k", ":", "v", ",", "..", "}"]);
    assert_eq!(patterns[7], vec!["_"]);
    assert_eq!(patterns[8], vec!["..", "rest"]);
    assert_eq!(patterns[9], vec!["42"]);
}

#[test]
fn composite_patterns_lower_to_all_hir_pattern_variants() {
    let program = lower(&format!("let m = {PATTERN_MATCH}"));
    let arms = match_arms(&program);
    assert_eq!(arms.len(), 10);

    let HirPattern::ListVec { elements, rest } = &arms[0].pattern else {
        panic!("列表模式: {:?}", arms[0].pattern);
    };
    assert_eq!(elements.len(), 2);
    assert!(matches!(&elements[0], HirPattern::Variable(name) if name == "a"));
    assert!(matches!(&elements[1], HirPattern::Variable(name) if name == "b"));
    assert!(matches!(rest.as_deref(), Some(HirPattern::Variable(name)) if name == "rest"));

    let HirPattern::Tuple(items) = &arms[1].pattern else {
        panic!("元组模式: {:?}", arms[1].pattern);
    };
    assert_eq!(items.len(), 2);

    let HirPattern::Struct { name, fields, rest } = &arms[2].pattern else {
        panic!("struct 模式: {:?}", arms[2].pattern);
    };
    assert_eq!(name, "Point");
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].0, "x");
    assert!(matches!(&fields[0].1, HirPattern::Variable(name) if name == "a"));
    assert_eq!(fields[1].0, "y");
    assert!(matches!(&fields[1].1, HirPattern::Variable(name) if name == "y"));
    assert!(!rest);

    let HirPattern::Variant {
        enum_name,
        variant,
        fields,
    } = &arms[3].pattern
    else {
        panic!("变体模式: {:?}", arms[3].pattern);
    };
    assert!(enum_name.is_none());
    assert_eq!(variant, "Some");
    assert_eq!(fields.len(), 1);
    let HirPattern::Variant {
        enum_name, variant, ..
    } = &arms[4].pattern
    else {
        panic!("限定变体模式: {:?}", arms[4].pattern);
    };
    assert_eq!(enum_name.as_deref(), Some("E"));
    assert_eq!(variant, "V");

    let HirPattern::TypeAscription { name, pattern } = &arms[5].pattern else {
        panic!("类型标注模式: {:?}", arms[5].pattern);
    };
    assert_eq!(name, "a");
    assert!(matches!(pattern.as_ref(), HirPattern::Variable(name) if name == "int"));

    let HirPattern::Dict { required, rest } = &arms[6].pattern else {
        panic!("dict 模式: {:?}", arms[6].pattern);
    };
    assert_eq!(required.len(), 1);
    assert_eq!(required[0].0, "k");
    assert!(*rest);

    assert!(matches!(arms[7].pattern, HirPattern::Wildcard));
    assert!(matches!(&arms[8].pattern, HirPattern::Variable(name) if name == "rest"));
    assert!(
        matches!(&arms[9].pattern, HirPattern::Literal(Literal::Int(value, _)) if *value == 42)
    );
}

#[test]
fn nested_patterns_and_rest_stay_structural() {
    let program = lower("let m = match x with\n  [Some(a), ..tail] -> 1\n  _ -> 0\nend\n");
    let arms = match_arms(&program);
    let HirPattern::ListVec { elements, rest } = &arms[0].pattern else {
        panic!("列表模式: {:?}", arms[0].pattern);
    };
    let HirPattern::Variant {
        variant, fields, ..
    } = &elements[0]
    else {
        panic!("嵌套变体模式: {:?}", elements[0]);
    };
    assert_eq!(variant, "Some");
    assert_eq!(fields.len(), 1);
    assert!(matches!(rest.as_deref(), Some(HirPattern::Variable(name)) if name == "tail"));
}

#[test]
fn let_destructuring_is_reported_instead_of_binding_the_first_element() {
    // HIR 的 Let 只有单个绑定名；不能把模式里的第一个标识符静默当成名字。
    lower_err("let [a, b] = xs\n", "解构模式");
}

#[test]
fn malformed_composite_pattern_is_reported() {
    lower_err(
        "let m = match x with\n  [a b] -> 1\n  _ -> 0\nend\n",
        "列表模式",
    );
}

// ── 缺口 2a：TensorSlice（多轴 / 区间 / 省略 / 新轴） ──────────────

const SLICE_SOURCE: &str = concat!(
    "let a = t[0..4, :, -1]\n",
    "let b = t[1:4:2]\n",
    "let c = t[::2]\n",
    "let d = t[...]\n",
    "let e = t[None]\n",
    "let f = t[i]\n",
    "let g = t[i, j]\n",
);

#[test]
fn slice_cst_keeps_brackets_separators_and_axes() {
    let root = parse_cst(SLICE_SOURCE);
    assert_no_error_nodes(&root);
    let indexes = nodes_of_kind(&root, SyntaxKind::IndexExpr);
    assert_eq!(indexes.len(), 7, "七个下标表达式");
    assert_eq!(
        significant_tokens(&indexes[0]),
        vec!["[", "0", "..", "4", ",", ":", ",", "-", "1", "]"],
        "多轴切片的 token 必须全部留在 IndexExpr 内"
    );
    assert_eq!(
        child_kinds(&indexes[0]),
        vec![SyntaxKind::Expr, SyntaxKind::Expr, SyntaxKind::Expr],
        "每个轴上的表达式都必须结构化"
    );
    assert_eq!(
        significant_tokens(&indexes[2]),
        vec!["[", "::", "2", "]"],
        "t[::2] 的 :: 是轴分隔符，不是路径分隔符"
    );
    assert_eq!(significant_tokens(&indexes[3]), vec!["[", "...", "]"]);
    assert_eq!(significant_tokens(&indexes[5]), vec!["[", "i", "]"]);
}

#[test]
fn slice_axes_lower_to_tensor_slice_ranges() {
    let program = lower(SLICE_SOURCE);

    let HirExprKind::TensorSlice { target, axes } = &let_value(&program, 0).kind else {
        panic!(
            "多轴切片必须是 TensorSlice: {:?}",
            let_value(&program, 0).kind
        );
    };
    assert!(is_var(target, "t"));
    assert_eq!(axes.len(), 3);
    let HirSliceAxis::Range { start, stop, step } = &axes[0] else {
        panic!("第一轴是区间: {:?}", axes[0]);
    };
    assert!(start.as_deref().is_some_and(|expr| is_int(expr, 0)));
    assert!(stop.as_deref().is_some_and(|expr| is_int(expr, 4)));
    assert!(step.is_none());
    assert!(matches!(
        &axes[1],
        HirSliceAxis::Range {
            start: None,
            stop: None,
            step: None
        }
    ));
    let HirSliceAxis::Index(index) = &axes[2] else {
        panic!("第三轴是负下标: {:?}", axes[2]);
    };
    // 负号折叠进数值字面量（`-1` → Literal(Int(-1))）：与旧管线一元负号语义一致，
    // 且避免 `0 - 1.5f32` 这类混合类型减法（见 d356 的 `-1.5f32`）。
    assert!(
        matches!(&index.kind, HirExprKind::Literal(Literal::Int(-1, _))),
        "负下标的 -1 应折叠成负字面量: {:?}",
        index.kind
    );

    let HirExprKind::TensorSlice { axes, .. } = &let_value(&program, 1).kind else {
        panic!("带步长的区间仍是 TensorSlice");
    };
    let HirSliceAxis::Range { start, stop, step } = &axes[0] else {
        panic!("t[1:4:2] 是区间轴");
    };
    assert!(start.as_deref().is_some_and(|expr| is_int(expr, 1)));
    assert!(stop.as_deref().is_some_and(|expr| is_int(expr, 4)));
    assert!(step.as_deref().is_some_and(|expr| is_int(expr, 2)));

    let HirExprKind::TensorSlice { axes, .. } = &let_value(&program, 2).kind else {
        panic!("t[::2] 是 TensorSlice");
    };
    assert!(matches!(
        &axes[0],
        HirSliceAxis::Range {
            start: None,
            stop: None,
            step: Some(_)
        }
    ));

    let HirExprKind::TensorSlice { axes, .. } = &let_value(&program, 3).kind else {
        panic!("t[...] 是 TensorSlice");
    };
    assert!(matches!(axes[0], HirSliceAxis::Ellipsis));

    let HirExprKind::TensorSlice { axes, .. } = &let_value(&program, 4).kind else {
        panic!("t[None] 是 TensorSlice");
    };
    assert!(matches!(axes[0], HirSliceAxis::NewAxis));

    let HirExprKind::Index { object, index } = &let_value(&program, 5).kind else {
        panic!(
            "单轴纯下标必须还是 Index: {:?}",
            let_value(&program, 5).kind
        );
    };
    assert!(is_var(object, "t"));
    assert!(is_var(index, "i"));

    let HirExprKind::TensorSlice { axes, .. } = &let_value(&program, 6).kind else {
        panic!("t[i, j] 是多轴 TensorSlice");
    };
    assert_eq!(axes.len(), 2);
    assert!(matches!(&axes[0], HirSliceAxis::Index(expr) if is_var(expr, "i")));
    assert!(matches!(&axes[1], HirSliceAxis::Index(expr) if is_var(expr, "j")));
}

#[test]
fn empty_index_expression_is_reported() {
    lower_err("let a = t[]\n", "下标表达式不能为空");
}

// ── 缺口 2b：Try（后缀 ?） ────────────────────────────────────────

#[test]
fn try_postfix_cst_and_hir() {
    let source = "let a = f()?\nlet b = x?\nlet c = obj.get(k)?\n";
    let root = parse_cst(source);
    assert_no_error_nodes(&root);
    let exprs = nodes_of_kind(&root, SyntaxKind::Expr);
    assert!(
        exprs
            .iter()
            .any(|expr| significant_tokens(expr) == vec!["f", "(", ")", "?"]),
        "? 是表达式链的直属 token"
    );

    let program = lower(source);
    let HirExprKind::Try { expr } = &let_value(&program, 0).kind else {
        panic!("f()? 必须落成 Try: {:?}", let_value(&program, 0).kind);
    };
    assert!(matches!(
        &expr.kind,
        HirExprKind::Call {
            callee: HirCallee::Name(name),
            ..
        } if name == "f"
    ));
    assert!(matches!(&let_value(&program, 1).kind, HirExprKind::Try { expr } if is_var(expr, "x")));
    assert!(matches!(
        &let_value(&program, 2).kind,
        HirExprKind::Try { expr }
            if matches!(&expr.kind, HirExprKind::MethodCall { method, .. } if method == "get")
    ));
}

// ── 缺口 2c：DynTrait（as dyn / let 注解 coercion） ───────────────

#[test]
fn as_dyn_cst_and_hir() {
    let source = "let a = v as dyn Trait\nlet b = v as dyn Trait<int>\nlet c = v as int\n";
    let root = parse_cst(source);
    assert_no_error_nodes(&root);
    let first = nodes_of_kind(&root, SyntaxKind::Expr)
        .into_iter()
        .find(|expr| significant_tokens(expr) == vec!["v", "as", "dyn", "Trait"])
        .expect("as dyn 必须是表达式链上的结构");
    assert_eq!(
        child_kinds(&first),
        vec![SyntaxKind::PathExpr, SyntaxKind::TypeRef],
        "as 后的 dyn Trait 必须落成 TypeRef 子树"
    );

    let program = lower(source);
    let HirExprKind::DynTrait {
        expr,
        trait_name,
        generics,
    } = &let_value(&program, 0).kind
    else {
        panic!(
            "v as dyn Trait 必须落成 DynTrait: {:?}",
            let_value(&program, 0).kind
        );
    };
    assert!(is_var(expr, "v"));
    assert_eq!(trait_name, "Trait");
    assert!(generics.is_empty());

    let HirExprKind::DynTrait {
        trait_name,
        generics,
        ..
    } = &let_value(&program, 1).kind
    else {
        panic!("v as dyn Trait<int> 必须落成 DynTrait");
    };
    assert_eq!(trait_name, "Trait");
    assert_eq!(generics.len(), 1);
    assert_eq!(generics[0].to_type(), &mora::common::types::Type::Int);

    let HirExprKind::NumericCast { expr, target } = &let_value(&program, 2).kind else {
        panic!("数值 as 必须保留为显式 NumericCast");
    };
    assert!(is_var(expr, "v"));
    assert_eq!(target.to_type(), &mora::common::types::Type::Int);
}

#[test]
fn let_dyn_annotation_coerces_the_value() {
    let program = lower("let d: dyn Describable = w\n");
    let hint = let_hint(&program, 0).expect("dyn 注解必须保留");
    assert!(
        matches!(
            hint.to_type(),
            mora::common::types::Type::TraitObject { trait_name, .. } if trait_name == "Describable"
        ),
        "let 注解必须是 TraitObject: {:?}",
        hint.to_type()
    );
    let HirExprKind::DynTrait {
        expr, trait_name, ..
    } = &let_value(&program, 0).kind
    else {
        panic!(
            "let x: dyn Trait = v 的值侧必须包一层 DynTrait: {:?}",
            let_value(&program, 0).kind
        );
    };
    assert_eq!(trait_name, "Describable");
    assert!(is_var(expr, "w"));
}

#[test]
fn let_annotation_is_not_taken_from_the_value() {
    // 闭包形参上的注解不是 let 注解：let_annotation 只认 = 之前的直属 TypeRef。
    let program = lower("let f = fn(x: int) x end\n");
    assert!(
        let_hint(&program, 0).is_none(),
        "闭包形参的类型不能被错当成 let 注解"
    );
}

// ── 缺口 2d：Pipe（|>） ──────────────────────────────────────────

#[test]
fn pipe_cst_and_hir() {
    let source = "let a = 1 |> f\nlet b = x |> g(2)\nlet c = x |> (1 + 2)\nlet d = x |> f |> g\n";
    let root = parse_cst(source);
    assert_no_error_nodes(&root);
    let pipe = nodes_of_kind(&root, SyntaxKind::Expr)
        .into_iter()
        .find(|expr| significant_tokens(expr) == vec!["1", "|>", "f"])
        .expect("|> 是表达式链上的中缀 token");
    assert_eq!(
        child_kinds(&pipe),
        vec![SyntaxKind::PathExpr, SyntaxKind::Expr],
        "管道两侧必须是结构化表达式"
    );

    let program = lower(source);
    let HirExprKind::Pipe { left, right } = &let_value(&program, 0).kind else {
        panic!("1 |> f 必须落成 Pipe: {:?}", let_value(&program, 0).kind);
    };
    assert!(is_int(left, 1));
    assert!(is_var(right, "f"));

    // 右值是直接调用时按旧管线折叠口径降成方法调用：x |> g(2) == x.g(2)。
    let HirExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &let_value(&program, 1).kind
    else {
        panic!(
            "x |> g(2) 必须折叠成方法调用: {:?}",
            let_value(&program, 1).kind
        );
    };
    assert!(is_var(receiver, "x"));
    assert_eq!(method, "g");
    assert_eq!(args.len(), 1);
    assert!(is_int(&args[0], 2));

    let HirExprKind::Pipe { right, .. } = &let_value(&program, 2).kind else {
        panic!("x |> (1 + 2) 是 Pipe 形态");
    };
    assert!(matches!(right.kind, HirExprKind::Binary { .. }));

    // 左结合：x |> f |> g == (x |> f) |> g
    let HirExprKind::Pipe { left, right } = &let_value(&program, 3).kind else {
        panic!("链式管道还是 Pipe");
    };
    assert!(matches!(left.kind, HirExprKind::Pipe { .. }));
    assert!(is_var(right, "g"));
}

// ── 缺口 2e：Quasiquote / Quote ──────────────────────────────────

const QUASIQUOTE_BACKTICK: &str = "let a = `hello ,x world`\n";
const QUASIQUOTE_LINE: &str = "let x = 3\nlet q = `,x\nprint(q)\n";
const QUASIQUOTE_SPLICE: &str = "let q = `,,items\n";
const QUASIQUOTE_STATIC_PAREN: &str = "let ys = [1, 2]\nlet q = `(+ 1 ,,ys)\nprint(q)\n";

#[test]
fn quasiquote_cst_keeps_comma_as_a_direct_token() {
    let root = parse_cst(QUASIQUOTE_BACKTICK);
    assert_no_error_nodes(&root);
    let qq = nodes_of_kind(&root, SyntaxKind::QuasiquoteExpr);
    assert_eq!(qq.len(), 1, "反引号模板必须落成 QuasiquoteExpr");
    let texts: Vec<String> = qq[0]
        .children()
        .into_iter()
        .filter(|element| matches!(element, SyntaxElement::Token(_)))
        .filter_map(|element| match element {
            SyntaxElement::Token(token) if !token.kind().is_trivia() => {
                Some(token.text().to_string())
            }
            _ => None,
        })
        .collect();
    // 直接子 token：开引号、静态文本 token、逗号、静态文本 token、闭引号。
    assert!(
        texts.contains(&",".to_string()),
        "unquote 的逗号必须是直属 token"
    );
    assert!(
        child_kinds(&qq[0]).contains(&SyntaxKind::Expr),
        "unquote 的表达式必须是结构子树"
    );
}

#[test]
fn quasiquote_backtick_form_lowers_to_string_and_unquote_segments() {
    let program = lower(QUASIQUOTE_BACKTICK);
    let HirExprKind::Quasiquote { segments } = &let_value(&program, 0).kind else {
        panic!("模板必须落成 Quasiquote: {:?}", let_value(&program, 0).kind);
    };
    assert_eq!(
        segments.len(),
        3,
        "静态文本 / unquote / 静态文本: {segments:?}"
    );
    assert!(matches!(
        &segments[0].kind,
        HirExprKind::Literal(Literal::String(text, _)) if text == "hello "
    ));
    assert!(is_var(&segments[1], "x"));
    match &segments[2].kind {
        HirExprKind::Literal(Literal::String(text, _)) if text == " world" => {}
        other => panic!("第三段应冻结 ' world'，实得 {other:?}"),
    }
}

#[test]
fn quasiquote_line_form_ends_at_newline_and_does_not_swallow_following_statements() {
    let root = parse_cst(QUASIQUOTE_LINE);
    assert_no_error_nodes(&root);
    let qq = nodes_of_kind(&root, SyntaxKind::QuasiquoteExpr);
    assert_eq!(qq.len(), 1);
    assert!(
        !qq[0].to_text().contains("print"),
        "换行是模板终止符：模板不能吞掉下一条语句，实得 {:?}",
        qq[0].to_text()
    );

    let program = lower(QUASIQUOTE_LINE);
    assert_eq!(program.stmts.len(), 3, "let x / let q / print 三条语句");
    let HirExprKind::Quasiquote { segments } = &let_value(&program, 1).kind else {
        panic!("行内模板必须落成 Quasiquote");
    };
    assert_eq!(segments.len(), 1, "只有一段 unquote: {segments:?}");
    assert!(is_var(&segments[0], "x"));
    assert!(
        matches!(&stmt_at(&program, 2).kind, HirStmtKind::Expr(expr) if matches!(&expr.kind, HirExprKind::Call { .. })),
        "模板之后的 print 必须是独立语句"
    );
}

#[test]
fn quasiquote_splice_pushes_the_marker_segment() {
    let program = lower(QUASIQUOTE_SPLICE);
    let HirExprKind::Quasiquote { segments } = &let_value(&program, 0).kind else {
        panic!("splice 模板必须落成 Quasiquote");
    };
    assert_eq!(segments.len(), 2, "标记 + unquote 表达式: {segments:?}");
    assert!(matches!(
        &segments[0].kind,
        HirExprKind::Literal(Literal::Bool(true, _))
    ));
    assert!(is_var(&segments[1], "items"));
}

#[test]
fn quasiquote_pure_static_template_is_one_frozen_segment() {
    let program = lower("let q = `10+20`\n");
    let HirExprKind::Quasiquote { segments } = &let_value(&program, 0).kind else {
        panic!("模板必须落成 Quasiquote");
    };
    assert_eq!(
        segments.len(),
        1,
        "纯静态模板只有一段冻结文本: {segments:?}"
    );
    assert!(matches!(
        &segments[0].kind,
        HirExprKind::Literal(Literal::String(text, _)) if text == "10+20"
    ));
}

#[test]
fn quasiquote_comma_at_bracket_depth_stays_static() {
    let program = lower(QUASIQUOTE_STATIC_PAREN);
    let HirExprKind::Quasiquote { segments } = &let_value(&program, 1).kind else {
        panic!("括号模板必须落成 Quasiquote");
    };
    assert_eq!(segments.len(), 1, "括号内逗号是静态文本: {segments:?}");
    assert!(matches!(
        &segments[0].kind,
        HirExprKind::Literal(Literal::String(text, _)) if text == "(+ 1 ,,ys)"
    ));
}

#[test]
fn quote_captures_source_text_as_a_quote_call() {
    let source = "let q = quote(fn(z) z + 1 end)\n";
    let root = parse_cst(source);
    assert_no_error_nodes(&root);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::QuoteExpr).len(),
        1,
        "quote(...) 必须落成 QuoteExpr"
    );

    let program = lower(source);
    let HirExprKind::Call {
        callee,
        args,
        named_args,
    } = &let_value(&program, 0).kind
    else {
        panic!("quote 必须落成内建调用: {:?}", let_value(&program, 0).kind);
    };
    assert!(matches!(callee, HirCallee::Name(name) if name == "quote"));
    assert!(named_args.is_empty());
    assert_eq!(args.len(), 1);
    assert!(matches!(
        &args[0].kind,
        HirExprKind::Literal(Literal::String(text, _)) if text == "fn(z) z + 1 end"
    ));
}

// ── 缺口 3a：Worker.name ────────────────────────────────────────

#[test]
fn worker_name_is_a_direct_token_and_reaches_hir() {
    let source = "worker w do\nprint(1)\nend\n";
    let root = parse_cst(source);
    assert_no_error_nodes(&root);
    let blocks = nodes_of_kind(&root, SyntaxKind::BlockStmt);
    assert_eq!(blocks.len(), 1);
    assert_eq!(
        significant_tokens(&blocks[0]),
        vec!["worker", "w", "do", "print", "(", "1", ")", "end"],
        "worker 名字与 do 必须留在块节点里"
    );

    let program = lower(source);
    let HirStmtKind::Worker { name, body } = &stmt_at(&program, 0).kind else {
        panic!("worker 必须落成 Worker: {:?}", stmt_at(&program, 0).kind);
    };
    assert_eq!(name, "w", "Worker.name 必须取关键字后的名字 token");
    assert!(matches!(&body.kind, HirStmtKind::Block(stmts) if stmts.len() == 1));
}

#[test]
fn worker_without_do_and_nested_in_parallel_keeps_the_name() {
    let program = lower("parallel\n  worker w1\n    let x = 1\n  end\nend\n");
    let HirStmtKind::Parallel { body } = &stmt_at(&program, 0).kind else {
        panic!("parallel 必须落成 Parallel");
    };
    let HirStmtKind::Block(stmts) = &body.kind else {
        panic!("parallel 体必须是块");
    };
    let HirStmtKind::Worker { name, body } = &stmts[0].kind else {
        panic!("parallel 体里的 worker 必须是 Worker");
    };
    assert_eq!(name, "w1");
    assert!(matches!(&body.kind, HirStmtKind::Block(items) if items.len() == 1));
}

#[test]
fn worker_without_name_is_reported() {
    lower_err("worker\nprint(1)\nend\n", "worker 缺少名字");
}

// ── 缺口 3b：Transaction.compensation ───────────────────────────

#[test]
fn transaction_cst_splits_body_and_compensation_at_the_keyword() {
    let source = "transaction\ncommit\ncompensation\nrollback\nend\n";
    let root = parse_cst(source);
    assert_no_error_nodes(&root);
    let transactions = nodes_of_kind(&root, SyntaxKind::TransactionStmt);
    assert_eq!(
        transactions.len(),
        1,
        "transaction 必须落成 TransactionStmt"
    );
    assert_eq!(
        significant_tokens(&transactions[0]),
        vec!["transaction", "commit", "compensation", "rollback", "end"],
        "compensation 关键字必须留在语句节点内"
    );
    assert_eq!(
        child_kinds(&transactions[0]),
        vec![SyntaxKind::Expr, SyntaxKind::Expr],
        "体与补偿各自是语句节点"
    );
}

#[test]
fn transaction_hir_has_body_commit_and_compensation_rollback() {
    let program = lower("transaction\ncommit\ncompensation\nrollback\nend\n");
    let HirStmtKind::Transaction { body, compensation } = &stmt_at(&program, 0).kind else {
        panic!("transaction 必须落成 Transaction");
    };
    let HirStmtKind::Block(body_items) = &body.kind else {
        panic!("body 必须是块");
    };
    assert_eq!(body_items.len(), 1);
    assert!(matches!(body_items[0].kind, HirStmtKind::Commit));
    let HirStmtKind::Block(compensation_items) = &compensation.kind else {
        panic!("compensation 必须是块");
    };
    assert_eq!(compensation_items.len(), 1);
    assert!(matches!(compensation_items[0].kind, HirStmtKind::Rollback));
}

#[test]
fn transaction_without_compensation_keeps_an_empty_block() {
    let program = lower("transaction\nlet a = 1\nend\n");
    let HirStmtKind::Transaction { body, compensation } = &stmt_at(&program, 0).kind else {
        panic!("transaction 必须落成 Transaction");
    };
    assert!(matches!(&body.kind, HirStmtKind::Block(items) if items.len() == 1));
    assert!(
        matches!(&compensation.kind, HirStmtKind::Block(items) if items.is_empty()),
        "没有 compensation 段时补偿必须是空块"
    );
}

#[test]
fn empty_compensation_section_is_an_empty_block() {
    let program = lower("transaction\nprint(1)\ncompensation\nend\n");
    let HirStmtKind::Transaction { compensation, .. } = &stmt_at(&program, 0).kind else {
        panic!("transaction 必须落成 Transaction");
    };
    assert!(matches!(&compensation.kind, HirStmtKind::Block(items) if items.is_empty()));
}

#[test]
fn bare_commit_and_rollback_statements_are_control_statements() {
    let program = lower("commit\nrollback\n");
    assert!(matches!(&stmt_at(&program, 0).kind, HirStmtKind::Commit));
    assert!(matches!(&stmt_at(&program, 1).kind, HirStmtKind::Rollback));
}

// ── 缺口 3c：Select 全部臂 ──────────────────────────────────────

const SELECT_ALL_ARMS: &str = concat!(
    "select\n",
    "  case msg = ch.recv() => print(1)\n",
    "  case ch.send(7) => print(2)\n",
    "  case timeout(100) => print(3)\n",
    "  case default -> print(4)\n",
    "end\n",
);

#[test]
fn select_cst_parses_every_arm_condition_as_an_expression() {
    let root = parse_cst(SELECT_ALL_ARMS);
    assert_no_error_nodes(&root);
    let selects = nodes_of_kind(&root, SyntaxKind::SelectStmt);
    assert_eq!(selects.len(), 1);
    let arms = nodes_of_kind(&root, SyntaxKind::MatchArm);
    assert_eq!(arms.len(), 4, "四个臂都必须落成 MatchArm");
    assert_eq!(
        significant_tokens(&arms[0]),
        vec![
            "case", "msg", "=", "ch", ".", "recv", "(", ")", "=>", "print", "(", "1", ")"
        ],
        "绑定臂必须是 表达式 = 表达式 的结构"
    );
    assert_eq!(
        child_kinds(&arms[0]),
        vec![SyntaxKind::Expr, SyntaxKind::Expr, SyntaxKind::Expr],
        "绑定名 / 通道 / 臂体都是表达式子树"
    );
}

#[test]
fn select_hir_produces_all_four_arm_kinds() {
    let program = lower(SELECT_ALL_ARMS);
    let HirStmtKind::Select { arms } = &stmt_at(&program, 0).kind else {
        panic!("select 必须落成 Select");
    };
    assert_eq!(arms.len(), 4);

    let HirSelectArm::Recv {
        binding,
        channel,
        body,
    } = &arms[0]
    else {
        panic!("第一臂是绑定 recv: {:?}", arms[0]);
    };
    assert_eq!(binding.as_deref(), Some("msg"));
    assert!(is_var(channel, "ch"));
    assert!(!matches!(&body.kind, HirStmtKind::Block(items) if items.is_empty()));

    let HirSelectArm::Send { channel, value, .. } = &arms[1] else {
        panic!("第二臂是 send: {:?}", arms[1]);
    };
    assert!(is_var(channel, "ch"));
    assert!(is_int(value, 7));

    let HirSelectArm::Timeout { ms, .. } = &arms[2] else {
        panic!("第三臂是 timeout: {:?}", arms[2]);
    };
    assert!(is_int(ms, 100));

    assert!(
        matches!(&arms[3], HirSelectArm::Default { .. }),
        "第四臂是 default: {:?}",
        arms[3]
    );
}

#[test]
fn select_recv_without_binding_and_do_block_body() {
    let program = lower("select\n  case ch.recv() -> do\n    print(1)\n  end\nend\n");
    let HirStmtKind::Select { arms } = &stmt_at(&program, 0).kind else {
        panic!("select 必须落成 Select");
    };
    let HirSelectArm::Recv { binding, body, .. } = &arms[0] else {
        panic!("无绑定 recv 臂");
    };
    assert!(binding.is_none());
    assert!(
        matches!(&body.kind, HirStmtKind::Block(items) if items.len() == 1),
        "do ... end 臂体必须是语句块"
    );
}

#[test]
fn invalid_select_arm_condition_is_reported() {
    lower_err(
        "select\n  case foo(1) => print(1)\nend\n",
        "无法识别的 select 臂条件",
    );
}

// ── 能力保留证据：旧管线的 quasiquote / 同像性 fixture ─────────────

/// 旧 witness 管线的 e2e fixture 在新 HIR 前端必须仍可翻译（0 错误）。
///
/// fixture 在 cutover 中可能迁走，因此文件不存在时跳过；存在时它覆盖的是
/// 反引号模板的行终止形态、双逗号 splice 与 quote(expr) 源码冻结。
#[test]
fn legacy_homoiconicity_fixtures_still_translate() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/e2e");
    for name in ["quasiquote.mora", "lisp.mora"] {
        let path = dir.join(name);
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        lower(&source);
    }
}

// ── `defer` 内联单语句形态（第三形态）─────────────────────────────
//
// 缺陷：CST 只支持 `defer do ... end` / `defer { ... }`。`defer stream.close()` 这类
// 内联形态会被解析成「`defer` + 后续语句直到某处 end」——把紧随其后的所有声明吞进
// defer 体，直到文件 EOF 都不产生 ErrorNode，HIR 因此静默少掉整段声明。

/// `defer <单条语句>`：CST 的 Defer 块只有一个语句子节点，且不消费 `end`。
#[test]
fn inline_defer_cst_body_is_a_single_statement() {
    let source =
        "task f(): nil\n  defer stream.close()\n  return\nend\n\ntask g(): nil\n  return\nend\n";
    let root = parse_cst(source);
    let blocks = nodes_of_kind(&root, SyntaxKind::BlockStmt);
    assert_eq!(blocks.len(), 1, "本程序只有 defer 一个块语句");
    let block = &blocks[0];
    let children = child_kinds(block);
    assert_eq!(
        children.len(),
        1,
        "defer 内联形态的体必须恰好一条语句（实际 {children:?}）"
    );
    let body_kind = children[0];
    assert!(
        !matches!(
            body_kind,
            SyntaxKind::BlockStmt | SyntaxKind::ErrorNode | SyntaxKind::Newline
        ),
        "defer 体应是表达式/语句节点（实际 {body_kind:?}）"
    );
    // 后续 task 必须是 defer 所在 task 的兄弟，而不是被吞进 defer 体。
    let top_tasks = nodes_of_kind(&root, SyntaxKind::FnDef);
    assert_eq!(top_tasks.len(), 2, "两个 task 都必须是顶层声明");
}

/// `defer <单条语句>`：HIR 里 defer 体是一条语句，后续 FnDef 仍存在。
#[test]
fn inline_defer_hir_keeps_following_declarations() {
    let source =
        "task f(): nil\n  defer stream.close()\n  return\nend\n\ntask g(): nil\n  return\nend\n";
    let program = lower(source);
    assert_eq!(program.stmts.len(), 2, "两个 task 都必须翻译出来");
    let first = &program.stmts[0];
    let HirStmtKind::FnDef { name, body, .. } = &first.kind else {
        panic!("第一条语句应为 FnDef，实际 {:?}", first.kind);
    };
    assert_eq!(name, "f");
    let mut defer_count = 0usize;
    for stmt in block_stmts(body).iter() {
        if let HirStmtKind::Defer { body: defer_body } = &stmt.kind {
            defer_count += 1;
            let HirStmtKind::Block(stmts) = &defer_body.kind else {
                panic!("defer 体必须是一个块，实际 {:?}", defer_body.kind);
            };
            assert_eq!(stmts.len(), 1, "defer 体必须恰好一条语句");
        }
    }
    assert_eq!(defer_count, 1, "task f 里应有一个 defer");
    let second = &program.stmts[1];
    assert!(
        matches!(&second.kind, HirStmtKind::FnDef { name, .. } if name == "g"),
        "defer 之后的 task g 必须仍是兄弟声明，实际 {:?}",
        second.kind
    );
}

/// 三种 defer 形态都保留：内联 / `do ... end` / `{ ... }`。
#[test]
fn all_three_defer_forms_translate() {
    let source = "task f(): nil\n  defer a()\n  defer do\n    b()\n  end\n  defer {\n    c()\n  }\n  return\nend\n";
    let program = lower(source);
    let HirStmtKind::FnDef { body, .. } = &program.stmts[0].kind else {
        panic!("应是 FnDef");
    };
    let defers = block_stmts(body)
        .iter()
        .filter(|stmt| matches!(stmt.kind, HirStmtKind::Defer { .. }))
        .count();
    assert_eq!(defers, 3, "三种形态都应翻译成 Defer");
}

/// 内联 defer 的体也可以是 `assign` 这类语句（对齐 旧前端 的 statement 形态）。
#[test]
fn inline_defer_body_may_be_an_assignment_statement() {
    let source = "task f(): nil\n  defer assign counter = counter + 1\n  return\nend\n";
    let program = lower(source);
    let HirStmtKind::FnDef { body, .. } = &program.stmts[0].kind else {
        panic!("应是 FnDef");
    };
    let mut found = false;
    for stmt in block_stmts(body).iter() {
        if let HirStmtKind::Defer { body } = &stmt.kind {
            found = true;
            let HirStmtKind::Block(stmts) = &body.kind else {
                panic!("defer 体必须是块");
            };
            assert_eq!(stmts.len(), 1);
        }
    }
    assert!(found, "应翻译出 defer");
}
// ── 花括号 if / match（含 when 守卫）/ select default ─────────────

/// `if cond { … } else { … }`：花括号分支不带 `end`，else 分支同样按语句序列 lowering。
#[test]
fn brace_if_cst_and_hir() {
    let source = "task f(x: int): int\n  if x > 0 {\n    1\n  } else {\n    2\n  }\nend\n";
    let root = parse_cst(source);
    let ifs = nodes_of_kind(&root, SyntaxKind::IfExpr);
    assert_eq!(ifs.len(), 1, "应有一个 IfExpr");
    let branches = nodes_of_kind(&root, SyntaxKind::ElseBranch);
    assert_eq!(branches.len(), 1, "花括号 else 应产生一个 ElseBranch 节点");
    let program = lower(source);
    let HirStmtKind::FnDef { body, .. } = &program.stmts[0].kind else {
        panic!("应是 FnDef");
    };
    let stmts = block_stmts(body);
    let if_expr = stmts
        .iter()
        .find_map(|stmt| match &stmt.kind {
            HirStmtKind::Expr(expr) if matches!(expr.kind, HirExprKind::If { .. }) => Some(expr),
            _ => None,
        })
        .expect("应翻译出 if 表达式");
    let HirExprKind::If {
        then_branch,
        else_branch,
        ..
    } = &if_expr.kind
    else {
        panic!("应是 If");
    };
    assert_eq!(block_stmts(then_branch).len(), 1, "then 分支应有一条语句");
    let else_branch = else_branch.as_deref().expect("必须有 else 分支");
    assert_eq!(block_stmts(else_branch).len(), 1, "else 分支应有一条语句");
}

/// `match v { pat when guard => body, … }`：花括号形态 + `when` 守卫进 HIR arm.guard。
#[test]
fn brace_match_with_guard_cst_and_hir() {
    let source = "let v = 1\nlet r = match v {\n  x when x > 0 => \"pos\"\n  _ => \"neg\"\n}\nr\n";
    let root = parse_cst(source);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::MatchGuard).len(),
        1,
        "应有一个 MatchGuard"
    );
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::MatchArm).len(),
        2,
        "应有两个 arm"
    );
    let program = lower(source);
    let HirStmtKind::Let { value, .. } = &program.stmts[1].kind else {
        panic!("第二条语句应是 let");
    };
    let value = value.as_ref().expect("let 右值存在");
    let HirExprKind::Match { arms, .. } = &value.kind else {
        panic!("右值应是 match，实际 {:?}", value.kind);
    };
    assert_eq!(arms.len(), 2);
    assert!(arms[0].guard.is_some(), "第一个 arm 必须带 when 守卫");
    assert!(arms[1].guard.is_none(), "第二个 arm 没有守卫");
}

/// `select` 的 `default ->` 臂：CST 有该 arm，HIR 是 `HirSelectArm::Default`。
#[test]
fn select_default_arm_cst_and_hir() {
    let source = "let ch = channel(1)\nselect\n  case v = ch.recv() => v\n  default -> -1\nend\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::SelectStmt).len(), 1);
    let program = lower(source);
    let select = program
        .stmts
        .iter()
        .find(|stmt| matches!(stmt.kind, HirStmtKind::Select { .. }))
        .expect("应翻译出 select");
    let HirStmtKind::Select { arms } = &select.kind else {
        unreachable!();
    };
    assert_eq!(arms.len(), 2, "应有 recv 与 default 两个臂");
    assert!(
        arms.iter()
            .any(|arm| matches!(arm, HirSelectArm::Default { .. })),
        "default 臂必须翻译成 HirSelectArm::Default"
    );
}

/// struct 字段 `@tag(...)`：CST 里装饰器 token 归属字段节点，HIR 里进 `HirStructField.tags`。
#[test]
fn struct_field_tags_cst_and_hir() {
    let source =
        "struct Layer\n  w: int\n  buf: int @tag(buffer=\"true\", desc=\"buffer field\")\nend\n";
    let root = parse_cst(source);
    let fields = nodes_of_kind(&root, SyntaxKind::FieldDef);
    assert_eq!(
        fields.len(),
        2,
        "两个字段各一个 FieldDef（装饰器不产生额外字段）"
    );
    let tagged_tokens: Vec<String> = fields[1]
        .descendant_tokens()
        .iter()
        .map(|token| token.text().to_string())
        .collect();
    assert!(
        tagged_tokens.iter().any(|text| text == "@"),
        "装饰器 token 应在字段节点内"
    );
    let program = lower(source);
    let HirStmtKind::StructDef { fields, .. } = &program.stmts[0].kind else {
        panic!("应是 StructDef");
    };
    assert_eq!(fields.len(), 2);
    assert!(fields[0].tags.is_empty());
    assert_eq!(
        fields[1].tags,
        vec![
            ("buffer".to_string(), "true".to_string()),
            ("desc".to_string(), "buffer field".to_string()),
        ]
    );
}

// ── 花括号循环体：for/while … { … }（C2a 修复） ────────────────────

/// `for i in xs { … }` / `while cond { … }`：花括号循环体是直属语句，不消费 `end`。
#[test]
fn brace_for_and_while_bodies_are_direct_statements() {
    let source = "let xs = [1, 2]\nfor x in xs {\n  print(x)\n}\nwhile false {\n  print(1)\n}\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::ForStmt).len(), 1);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::WhileStmt).len(), 1);
    let program = lower(source);
    let HirStmtKind::Loop { body, .. } = &program.stmts[1].kind else {
        panic!("第二条语句应是 Loop: {:?}", program.stmts[1].kind);
    };
    assert_eq!(block_stmts(body).len(), 1, "for 花括号体应有一条打印语句");
    let HirStmtKind::While { cond, body, .. } = &program.stmts[2].kind else {
        panic!("第三条语句应是 While: {:?}", program.stmts[2].kind);
    };
    assert!(
        matches!(&cond.kind, HirExprKind::Literal(Literal::Bool(false, _))),
        "while 条件应是字面量 false: {:?}",
        cond.kind
    );
    assert_eq!(block_stmts(body).len(), 1, "while 花括号体应有一条打印语句");
}

// ── 语句原始语：eval 断言 / aggregate 贡献（C2a 补齐 HIR 通道） ──

/// `eval "name" given, expect...`：CST 是 EvalAssertStmt，HIR 是 HirStmtKind::Eval。
#[test]
fn eval_assert_statement_cst_and_hir() {
    let source = "eval \"sum\" 1 + 2, 3, 3\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::EvalAssertStmt).len(), 1);
    let program = lower(source);
    let HirStmtKind::Eval {
        name,
        given,
        expects,
        tolerance,
        replay_path,
    } = &program.stmts[0].kind
    else {
        panic!("应是 Eval 语句: {:?}", program.stmts[0].kind);
    };
    assert_eq!(name, "sum");
    assert!(
        matches!(&given.kind, HirExprKind::Binary { .. }),
        "given 应是二元加法: {:?}",
        given.kind
    );
    assert_eq!(expects.len(), 2, "应有两个 expect 表达式");
    assert_eq!(*tolerance, None);
    assert_eq!(*replay_path, None);
}

/// `eval(1 + 1)`（语句位、无名字）：同样降为 Eval，given 是括号内表达式。
#[test]
fn eval_assert_statement_without_name() {
    let source = "eval(1 + 1)\n";
    let program = lower(source);
    let HirStmtKind::Eval { name, expects, .. } = &program.stmts[0].kind else {
        panic!("应是 Eval 语句: {:?}", program.stmts[0].kind);
    };
    assert_eq!(name, "");
    assert!(expects.is_empty());
}

/// `aggregate name, value`：聚合器名不求值，value 是贡献值表达式。
#[test]
fn aggregate_statement_cst_and_hir() {
    let source = "aggregate acc, 1 + 2\n";
    let root = parse_cst(source);
    assert_eq!(nodes_of_kind(&root, SyntaxKind::AggregateStmt).len(), 1);
    let program = lower(source);
    let HirStmtKind::Aggregate { name, value } = &program.stmts[0].kind else {
        panic!("应是 Aggregate 语句: {:?}", program.stmts[0].kind);
    };
    assert_eq!(name, "acc");
    assert!(
        matches!(&value.kind, HirExprKind::Binary { .. }),
        "aggregate 的 value 应是二元加法: {:?}",
        value.kind
    );
}
