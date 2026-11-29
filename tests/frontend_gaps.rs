//! 前端能力缺口的结构回归：effect 签名、kernel/macro 形参、export trait/macro/kernel。
//!
//! 这三类构造在 CST 与 HIR 两层都要有结构断言，因为「零 ErrorNode + 无损往返」
//! 只能证明 token 没有落进错误恢复，不能证明 token 落在正确产生式里：
//! - `effect Ask(string): string` 曾被拆成 `Variable("effect")` + 兄弟调用语句；
//! - `kernel` / `macro` 形参表曾被声明头当成一段 TypeRef 吞掉，HIR 恒为空；
//! - `export trait/macro/kernel` 在 export 分派里没有分支，声明被拆成残缺语句。
//!
//! 本文件从 CST 与 HIR 两侧固定修复后的形状。

use std::collections::HashMap;
use std::sync::Arc;

use mora::common::Literal;
use mora::common::kernel_ir::{KernelParamType, KernelScalarType, KernelSharedArray};
use mora::common::types::Type;
use mora::hir::{HirExprKind, HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir};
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

fn child_of_kind(node: &Arc<SyntaxNode>, kind: SyntaxKind) -> Option<Arc<SyntaxNode>> {
    node.children()
        .into_iter()
        .find_map(|element| match element {
            SyntaxElement::Node(child) if child.kind() == kind => Some(child),
            _ => None,
        })
}

fn child_kinds(node: &Arc<SyntaxNode>) -> Vec<SyntaxKind> {
    node.children()
        .into_iter()
        .filter_map(|element| match element {
            SyntaxElement::Node(child) => Some(child.kind()),
            SyntaxElement::Token(_) => None,
        })
        .collect()
}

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

fn stmt_of_kind(program: &HirProgram, index: usize) -> &HirStmt {
    program
        .stmts
        .get(index)
        .unwrap_or_else(|| panic!("程序里缺少第 {index} 条语句"))
}

// ── 缺口 1：effect 签名声明 ──────────────────────────────────────────

#[test]
fn effect_signature_is_a_cst_node_and_reaches_hir() {
    let source = "effect Ask(string, int): string\n";
    let root = parse_lossless(source);

    let effects = nodes_of_kind(&root, SyntaxKind::EffectSig);
    assert_eq!(effects.len(), 1, "effect 声明必须落成 EffectSig 节点");
    let effect = &effects[0];
    assert_eq!(
        child_kinds(effect),
        vec![SyntaxKind::TypeList, SyntaxKind::TypeRef],
        "EffectSig 必须把形参表与结果类型建成结构子树"
    );
    assert_eq!(
        significant_tokens(effect),
        vec![
            "effect", "Ask", "(", "string", ",", "int", ")", ":", "string"
        ],
        "EffectSig 必须保留关键字、名字、形参表与结果类型"
    );
    // 声明位置不能残留 `Variable("effect")` 那条错误产生式。
    assert!(
        nodes_of_kind(&root, SyntaxKind::CallExpr).is_empty(),
        "effect 声明不应被拆成调用表达式"
    );

    let program = lower(source);
    let HirStmtKind::EffectSig {
        name,
        params,
        result,
    } = &stmt_of_kind(&program, 0).kind
    else {
        panic!(
            "effect 声明在 HIR 里必须是 EffectSig: {:?}",
            stmt_of_kind(&program, 0).kind
        );
    };
    assert_eq!(name, "Ask");
    assert_eq!(params.len(), 2, "两项提示类型都必须进 HIR");
    assert_eq!(params[0].to_type(), &Type::String);
    assert_eq!(params[1].to_type(), &Type::Int);
    assert_eq!(
        result.as_ref().map(|hint| hint.to_type()),
        Some(&Type::String)
    );
}

#[test]
fn effect_signature_without_params_or_result_stays_empty() {
    let source = "effect Ping()\n";
    let root = parse_lossless(source);
    let effects = nodes_of_kind(&root, SyntaxKind::EffectSig);
    assert_eq!(effects.len(), 1);
    assert_eq!(
        child_kinds(&effects[0]),
        vec![SyntaxKind::TypeList],
        "无结果类型时只应有形参表子树"
    );

    let program = lower(source);
    let HirStmtKind::EffectSig {
        name,
        params,
        result,
    } = &stmt_of_kind(&program, 0).kind
    else {
        panic!("effect 声明在 HIR 里必须是 EffectSig");
    };
    assert_eq!(name, "Ping");
    assert!(params.is_empty(), "空形参表不得填入假类型");
    assert!(result.is_none(), "省略结果类型必须保留 None（结果多态）");
}

#[test]
fn effect_word_outside_the_declaration_form_stays_an_identifier() {
    let source = "effect = 1\n";
    let root = parse_lossless(source);
    assert!(
        nodes_of_kind(&root, SyntaxKind::EffectSig).is_empty(),
        "effect 后不是「标识符 + 左括号」时不得按声明解析"
    );
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::AssignStmt).len(),
        1,
        "effect 作为变量名时必须仍是赋值语句"
    );

    let call = "effect(1)\n";
    let root = parse_lossless(call);
    assert!(nodes_of_kind(&root, SyntaxKind::EffectSig).is_empty());
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::CallExpr).len(),
        1,
        "effect(...) 是普通调用"
    );
}

#[test]
fn effect_signature_module_fixture_translates_and_projects_through_imports() {
    // 旧管线 fixture（tier1 类型检查使用）在新 HIR 路径也必须可翻译。
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/effect_sig_module.mora");
    let source = std::fs::read_to_string(&path).expect("读取 effect 签名 fixture");
    let program = lower(&source);
    assert!(
        matches!(
            &stmt_of_kind(&program, 0).kind,
            HirStmtKind::EffectSig { name, .. } if name == "Ask"
        ),
        "fixture 里的 effect 声明必须落成 EffectSig"
    );

    // 导入方：effect 契约不受 export 限制，随 import 全量传播。
    let mut ids = NodeIdGen::new();
    let (root, errors) = parse_hir("import \"mod_a.mora\"\n", &mut ids);
    assert!(errors.is_empty(), "导入方翻译必须成功: {errors:?}");
    let mut modules: HashMap<String, String> = HashMap::new();
    modules.insert("mod_a.mora".to_string(), source);
    let (symbols, errors) =
        mora::typeck::modules::hir::collect_imported_symbols_hir(&root, Some(&modules));
    assert!(errors.is_empty(), "HIR import 预扫描不应报错: {errors:?}");
    let (name, signature) = symbols
        .effect_signatures
        .first()
        .expect("effect 签名必须投影进导入符号表");
    assert_eq!(name, "Ask");
    assert_eq!(signature.params, vec![Type::String]);
    assert_eq!(signature.result, Type::String);
}

// ── 缺口 3：kernel 形参表 ────────────────────────────────────────────

#[test]
fn kernel_params_are_structural_in_cst_and_hir() {
    let source = "kernel saxpy(a: f32, x: buf<f32>, out: buf<f32>, n: i32)\nlet idx = global_id()\nlet v = a * x[idx]\nend\n";
    let root = parse_lossless(source);

    let kernels = nodes_of_kind(&root, SyntaxKind::KernelDef);
    assert_eq!(kernels.len(), 1);
    let param_list = child_of_kind(&kernels[0], SyntaxKind::ParamList)
        .expect("KernelDef 必须有 ParamList 子节点");
    assert_eq!(
        nodes_of_kind(&param_list, SyntaxKind::Param).len(),
        4,
        "四个 kernel 形参都必须是结构化的 Param 节点"
    );
    assert_eq!(
        significant_tokens(&param_list),
        vec![
            "(", "a", ":", "f32", ",", "x", ":", "buf", "<", "f32", ">", ",", "out", ":", "buf",
            "<", "f32", ">", ",", "n", ":", "i32", ")",
        ],
        "形参表必须保留名字与类型 token"
    );

    let program = lower(source);
    let HirStmtKind::KernelDef { name, params, .. } = &stmt_of_kind(&program, 0).kind else {
        panic!(
            "kernel 声明在 HIR 里必须是 KernelDef: {:?}",
            stmt_of_kind(&program, 0).kind
        );
    };
    assert_eq!(name, "saxpy", "kernel 名不得取成关键字 `kernel` 本身");
    let actual: Vec<(&str, KernelParamType)> = params
        .iter()
        .map(|param| (param.name.as_str(), param.ty))
        .collect();
    assert_eq!(
        actual,
        vec![
            ("a", KernelParamType::F32),
            ("x", KernelParamType::BufF32),
            ("out", KernelParamType::BufF32),
            ("n", KernelParamType::I32),
        ],
        "kernel 形参名与参数种类必须原样进 HIR"
    );
}

#[test]
fn kernel_param_types_cover_scalar_buffer_and_tensor_forms() {
    let source = "kernel kinds(a: f64, b: buf<bf16>, c: buf<u8>, d: buf<i32>, e: buf<f16>, f: tensor<f32, [4], cpu>, g: tensor)\nend\n";
    let program = lower(source);
    let HirStmtKind::KernelDef { params, .. } = &stmt_of_kind(&program, 0).kind else {
        panic!("kernel 声明在 HIR 里必须是 KernelDef");
    };
    let actual: Vec<KernelParamType> = params.iter().map(|param| param.ty).collect();
    assert_eq!(
        actual,
        vec![
            KernelParamType::F64,
            KernelParamType::BufBF16,
            KernelParamType::BufU8,
            KernelParamType::BufI32,
            KernelParamType::BufF16,
            KernelParamType::BufF32,
            KernelParamType::BufF32,
        ],
        "标量 / buf<dtype> / tensor<...> / 无实参 tensor 都要按同一份映射归类"
    );
}

#[test]
fn unsupported_kernel_param_type_fails_translation_instead_of_guessing() {
    let source = "kernel bad(x: list<int>)\nend\n";
    let mut ids = NodeIdGen::new();
    let (program, errors) = parse_hir(source, &mut ids);
    assert_eq!(
        errors.len(),
        1,
        "不支持的形参类型必须报一条翻译错误: {errors:?}"
    );
    assert!(
        errors[0].contains("kernel 形参类型"),
        "错误必须点名 kernel 形参类型: {errors:?}"
    );
    assert!(
        program.stmts.is_empty(),
        "无法归类时不能产出半成品 KernelDef"
    );
}

// ── 缺口 3：macro 形参表 ────────────────────────────────────────────

#[test]
fn macro_params_are_structural_in_cst_and_hir() {
    let source = "macro add(a, b)\na + b\nend\n";
    let root = parse_lossless(source);

    let macros = nodes_of_kind(&root, SyntaxKind::MacroDef);
    assert_eq!(macros.len(), 1);
    let param_list =
        child_of_kind(&macros[0], SyntaxKind::ParamList).expect("MacroDef 必须有 ParamList 子节点");
    assert_eq!(
        nodes_of_kind(&param_list, SyntaxKind::Param).len(),
        2,
        "两个宏形参都必须是结构化的 Param 节点"
    );

    let program = lower(source);
    let HirStmtKind::MacroDef {
        name,
        params,
        body: _,
    } = &stmt_of_kind(&program, 0).kind
    else {
        panic!(
            "macro 声明在 HIR 里必须是 MacroDef: {:?}",
            stmt_of_kind(&program, 0).kind
        );
    };
    assert_eq!(name, "add");
    assert_eq!(params, &vec!["a".to_string(), "b".to_string()]);
}

// ── 缺口 4：export trait / macro / kernel ───────────────────────────

#[test]
fn export_wraps_trait_macro_and_kernel_declarations() {
    let source = "export trait Named\ntask label(self): string\nend\nexport macro twice(x)\nx + x\nend\nexport kernel k(a: f32)\nend\n";
    let root = parse_lossless(source);

    let top = child_kinds(&root);
    assert_eq!(
        top,
        vec![
            SyntaxKind::ExportDecl,
            SyntaxKind::TraitDef,
            SyntaxKind::ExportDecl,
            SyntaxKind::MacroDef,
            SyntaxKind::ExportDecl,
            SyntaxKind::KernelDef,
        ],
        "export 包裹器与被导出声明必须是两个兄弟节点（与 export task 同一形状）: {top:?}"
    );

    let program = lower(source);
    assert_eq!(program.stmts.len(), 3, "三条 export 声明");
    let expected = [
        ("Named", "TraitDef"),
        ("twice", "MacroDef"),
        ("k", "KernelDef"),
    ];
    for (index, (name, kind)) in expected.iter().enumerate() {
        let HirStmtKind::Export { names, decl } = &stmt_of_kind(&program, index).kind else {
            panic!(
                "第 {index} 条语句必须是 Export: {:?}",
                stmt_of_kind(&program, index).kind
            );
        };
        assert_eq!(names, &vec![(*name).to_string()], "{kind} 的可导出名字");
        let actual = match &decl.kind {
            HirStmtKind::TraitDef { name, .. } => ("TraitDef", name.as_str()),
            HirStmtKind::MacroDef { name, .. } => ("MacroDef", name.as_str()),
            HirStmtKind::KernelDef { name, .. } => ("KernelDef", name.as_str()),
            other => panic!("第 {index} 条 export 的被导出声明种类不对: {other:?}"),
        };
        assert_eq!(actual, (*kind, *name), "被导出声明的种类与名字");
    }

    // 形参信息在 export 包裹后仍然完整。
    let HirStmtKind::Export { decl, .. } = &stmt_of_kind(&program, 1).kind else {
        panic!("第 1 条语句必须是 Export");
    };
    let HirStmtKind::MacroDef { params, .. } = &decl.kind else {
        panic!("export macro 内部必须是 MacroDef");
    };
    assert_eq!(params, &vec!["x".to_string()]);
}

#[test]
fn contextual_keywords_used_as_names_do_not_become_declarations() {
    let source = "kernel = 1\ntrait = 2\n";
    let root = parse_lossless(source);
    assert!(
        nodes_of_kind(&root, SyntaxKind::KernelDef).is_empty(),
        "kernel 作为变量名时不得按声明解析"
    );
    assert!(
        nodes_of_kind(&root, SyntaxKind::TraitDef).is_empty(),
        "trait 作为变量名时不得按声明解析"
    );
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::AssignStmt).len(),
        2,
        "两条赋值语句都必须保留"
    );
}

// ── 缺口 5：kernel shared 声明 ─────────────────────────────────────

#[test]
fn kernel_shared_declarations_are_structural_in_cst_and_hir() {
    let source = r#"kernel tiled(a: f32, out: buf<f32>)
shared tile: [f32; 256]
shared mask: [i32; 64]
let idx = global_id()
out[idx] = a
end
"#;
    let root = parse_lossless(source);

    let kernels = nodes_of_kind(&root, SyntaxKind::KernelDef);
    assert_eq!(kernels.len(), 1);
    let shared_decls = nodes_of_kind(&kernels[0], SyntaxKind::KernelSharedDecl);
    assert_eq!(shared_decls.len(), 2, "两条 shared 声明都必须落成结构节点");
    // 通用遍历辅助按显式栈先序返回，不保证兄弟顺序；按数组名定位声明。
    let find_shared = |name: &str| {
        shared_decls
            .iter()
            .find(|decl| {
                significant_tokens(decl)
                    .get(1)
                    .is_some_and(|word| word == name)
            })
            .unwrap_or_else(|| panic!("缺少 shared 声明 {name}"))
    };
    assert_eq!(
        significant_tokens(find_shared("tile")),
        vec!["shared", "tile", ":", "[", "f32", ";", "256", "]"],
        "shared 声明的关键字、数组名、冒号与 [dtype; len] 都必须保留"
    );
    assert_eq!(
        child_kinds(find_shared("tile")),
        vec![SyntaxKind::TypeRef],
        "dtype 与长度整体留在 TypeRef 子树里，由 HIR lowering 解析"
    );
    assert_eq!(
        significant_tokens(find_shared("mask")),
        vec!["shared", "mask", ":", "[", "i32", ";", "64", "]"]
    );

    let program = lower(source);
    let HirStmtKind::KernelDef {
        params,
        shared,
        body,
        ..
    } = &stmt_of_kind(&program, 0).kind
    else {
        panic!("kernel 声明在 HIR 里必须是 KernelDef");
    };
    assert_eq!(params.len(), 2, "形参表与 shared 表互不混入");
    assert_eq!(
        shared,
        &vec![
            KernelSharedArray {
                name: "tile".to_string(),
                elem_ty: KernelScalarType::F32,
                len: 256,
            },
            KernelSharedArray {
                name: "mask".to_string(),
                elem_ty: KernelScalarType::I32,
                len: 64,
            },
        ],
        "shared 数组的 name / elem_ty / len 必须原样进 HIR"
    );
    assert_eq!(body.len(), 2, "shared 声明不是语句，不得留在 kernel 体里");
    assert!(
        matches!(&body[0].kind, HirStmtKind::Let { name, .. } if name == "idx"),
        "shared 声明之后的普通语句仍必须按顺序归属 kernel 体"
    );
    assert!(
        matches!(&body[1].kind, HirStmtKind::IndexAssign { .. }),
        "kernel 体的 out[idx] = a 必须落成 IndexAssign"
    );
}

#[test]
fn kernel_shared_accepts_the_dtype_aliases_and_length_bounds() {
    let source = r#"kernel kinds()
shared a: [f64; 1]
shared b: [float; 65536]
shared c: [int; 2]
shared d: [i32; 3]
end
"#;
    let program = lower(source);
    let HirStmtKind::KernelDef { shared, .. } = &stmt_of_kind(&program, 0).kind else {
        panic!("kernel 声明在 HIR 里必须是 KernelDef");
    };
    let actual: Vec<(&str, KernelScalarType, u32)> = shared
        .iter()
        .map(|array| (array.name.as_str(), array.elem_ty, array.len))
        .collect();
    assert_eq!(
        actual,
        vec![
            ("a", KernelScalarType::F64, 1),
            ("b", KernelScalarType::F64, 65_536),
            ("c", KernelScalarType::I32, 2),
            ("d", KernelScalarType::I32, 3),
        ],
        "dtype 别名与长度边界必须与 旧前端 的 shared 语义一致"
    );
}

#[test]
fn unsupported_or_duplicate_shared_declarations_fail_translation() {
    let cases = [
        ("kernel bad()\nshared tile: [u8; 4]\nend\n", "shared 数组"),
        ("kernel bad()\nshared tile: [f32; 0]\nend\n", "shared 数组"),
        (
            "kernel bad()\nshared tile: [f32; 65537]\nend\n",
            "shared 数组",
        ),
        (
            "kernel bad()\nshared tile: [f32; 4]\nshared tile: [f32; 4]\nend\n",
            "重复",
        ),
        (
            "kernel bad(tile: f32)\nshared tile: [f32; 4]\nend\n",
            "重复",
        ),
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
            "{source:?} 无法归类时不能产出半成品 KernelDef"
        );
    }
}

// ── 缺口 6：IndexAssign（object[index] = value） ──────────────────
//
// **可达性口径（C2a 恢复旧语义）**：下标赋值只在 GPU kernel 体内可达 ——
// 普通程序里的容器是值语义/不可变的，xs[1] = 9 仍是语法错误（旧
// d320/d361 的既定语言契约，旧前端 的 in_kernel_body 守卫同口径）。
// 因此每组断言都有「kernel 体内允许 + 体外拒绝」两条。

#[test]
fn index_assign_is_structural_in_cst_and_hir() {
    // ① kernel 体内：CST 结构 + HIR 降低都必须完整。
    let source = "kernel fill(buf: buf<f32>)\n  buf[0] = 2\nend\n";
    let root = parse_lossless(source);

    let assigns = nodes_of_kind(&root, SyntaxKind::IndexAssign);
    assert_eq!(
        assigns.len(),
        1,
        "kernel 体内 buf[0] = 2 必须落成 IndexAssign"
    );
    assert_eq!(
        child_kinds(&assigns[0]),
        vec![SyntaxKind::Expr, SyntaxKind::Expr],
        "下标赋值是「左值表达式链 + 右值表达式」两个结构子树"
    );
    assert_eq!(
        significant_tokens(&assigns[0]),
        vec!["buf", "[", "0", "]", "=", "2"],
        "下标赋值的 token 必须全部留在节点内"
    );

    let program = lower(source);
    let HirStmtKind::KernelDef { body, .. } = &stmt_of_kind(&program, 0).kind else {
        panic!(
            "第一条语句应是 KernelDef: {:?}",
            stmt_of_kind(&program, 0).kind
        );
    };
    let HirStmtKind::IndexAssign {
        object,
        index,
        value,
    } = &body[0].kind
    else {
        panic!(
            "kernel 体内的 buf[0] = 2 在 HIR 里必须是 IndexAssign: {:?}",
            body[0].kind
        );
    };
    assert!(
        matches!(&object.kind, HirExprKind::Variable(name) if name == "buf"),
        "IndexAssign 的 object 是下标访问的接收者"
    );
    assert!(
        matches!(&index.kind, HirExprKind::Literal(Literal::Int(0, _))),
        "IndexAssign 的 index 是方括号里的表达式"
    );
    assert!(
        matches!(&value.kind, HirExprKind::Literal(Literal::Int(2, _))),
        "IndexAssign 的 value 是等号右侧的表达式"
    );

    // ② kernel 体外：同样的书写仍是语法错误（ErrorNode 存在、不产生 IndexAssign）。
    let outside = "let out = 1\nlet i = 0\nout[i] = 2\n";
    let root = parse_lossless(outside);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::IndexAssign).len(),
        0,
        "kernel 体外不得解析出 IndexAssign"
    );
    assert!(
        !nodes_of_kind(&root, SyntaxKind::ErrorNode).is_empty(),
        "kernel 体外的下标赋值必须落成 ErrorNode（交给语法错误上报）"
    );
}

#[test]
fn index_assign_keeps_the_full_left_hand_chain() {
    let source = "kernel fill(buf: buf<f32>)\n  let i = 0\n  let j = 1\n  buf[i][j] = 2\nend\n";
    let root = parse_lossless(source);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::IndexAssign).len(),
        1,
        "多层下标链仍然是同一个 IndexAssign"
    );

    let program = lower(source);
    let HirStmtKind::KernelDef { body, .. } = &stmt_of_kind(&program, 0).kind else {
        panic!("第一条语句应是 KernelDef");
    };
    let HirStmtKind::IndexAssign { object, index, .. } = &body[2].kind else {
        panic!("buf[i][j] = 2 在 HIR 里必须是 IndexAssign");
    };
    assert!(
        matches!(&index.kind, HirExprKind::Variable(name) if name == "j"),
        "链顶下标是最后一个方括号里的 j"
    );
    let HirExprKind::Index {
        object: inner_object,
        index: inner_index,
    } = &object.kind
    else {
        panic!("IndexAssign 的 object 必须是内层下标访问");
    };
    assert!(
        matches!(&inner_object.kind, HirExprKind::Variable(name) if name == "buf"),
        "内层索引的接收者是 buf"
    );
    assert!(
        matches!(&inner_index.kind, HirExprKind::Variable(name) if name == "i"),
        "内层索引是前一个方括号里的 i"
    );
}

#[test]
fn index_assign_does_not_capture_plain_assign_or_comparison() {
    // kernel 体内：普通赋值仍走 AssignStmt，比较不受影响。
    let source = "kernel fill(buf: buf<f32>)\n  let a = 0\n  let b = 0\n  a = 1\n  let c = a == b\n  buf[0] = 2\nend\n";
    let root = parse_lossless(source);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::AssignStmt).len(),
        1,
        "ident = expr 仍走普通赋值"
    );
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::IndexAssign).len(),
        1,
        "只有 object[index] = value 才是下标赋值"
    );

    let program = lower(source);
    let HirStmtKind::KernelDef { body, .. } = &stmt_of_kind(&program, 0).kind else {
        panic!("第一条语句应是 KernelDef");
    };
    assert!(
        matches!(&body[2].kind, HirStmtKind::Assign { target, .. } if target == "a"),
        "普通赋值必须落成 Assign"
    );
    assert!(
        matches!(&body[4].kind, HirStmtKind::IndexAssign { .. }),
        "下标赋值必须落成 IndexAssign"
    );

    // kernel 体外：普通赋值照常，a[0] = 2 必须被拒绝（不产生 IndexAssign）。
    let outside = "let a = 0\nlet b = 0\na = 1\nlet c = a == b\na[0] = 2\n";
    let root = parse_lossless(outside);
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::AssignStmt).len(),
        1,
        "普通赋值在 kernel 体外照常解析"
    );
    assert_eq!(
        nodes_of_kind(&root, SyntaxKind::IndexAssign).len(),
        0,
        "kernel 体外不得解析出 IndexAssign"
    );
}
