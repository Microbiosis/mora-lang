//! v0.104.6 D361 —— `index_value` 边界矩阵 + **索引赋值整条链路是死代码**（否定轮，无产品变更）
//!
//! ⚠ **历史快照**：下文引用的 `src/mir/handlers/`、`h_index` / `h_index_assign`、
//! `mir/vm.rs` 与 `MirInst::IndexAssign` 均属**已退役**的 9 层 IR（随 v0.110.0
//! 一并删除）。现存链路是 `WitnessKind::IndexAssign` → `ControlInst::IndexAssign`
//! （`src/mir/control/ir.rs`）→ `runtime::vm::value_ops::index_assign_value`；
//! 索引读取侧则是 `runtime::vm::value_ops::index_value` / `checked_index`。
//! 结论（赋值链路源码层不可达）至今成立。
//!
//! D360 扫完 `src/mir/handlers/` 的 panic 面后，本轮钉 `values.rs` 的
//! 索引面（`h_index` / `h_index_assign` → `mir/vm.rs` 的
//! `index_value` / `index_assign_value`）。
//!
//! ## 索引**读取**：13 用例全部符合设计
//!
//! | 形态 | 实测 | 判定 |
//! |---|---|---|
//! | `xs[0]` / `xs[1.0]` | 10 / 20 | ✅ |
//! | `xs[2.7]` | 30 | ✅ `checked_index` **截断**（非报错）|
//! | `xs[-1]` / `xs[-0.5]` | exit 1 *negative index* | ✅ |
//! | `xs[3]`（越界）| exit 1 *out of bounds* | ✅ |
//! | `s[0]` / `s[1.0]` | `a` / `b` | ✅ 按**字符**索引（非字节）|
//! | `s[3]` | exit 1 | ✅ 越界按**字符数**报 |
//! | `m["a"]` / `m["zzz"]` | 1 / **nil** | ✅ 缺失返回 nil 不报错（Python 风格）|
//! | `xs[true]` / `5[0]` | exit 1 *cannot index* | ✅ |
//!
//! ## 索引**赋值**：基础设施完整，**语法可达性仅限 GPU kernel 体**
//!
//! HIR `HirStmtKind::IndexAssign` → Control IR `ControlInst::IndexAssign` →
//! `index_assign_value` 全链路完整；常规 Mora 宿主代码里 `xs[0] = 9` 仍是
//! 语法错误（容器值语义不可变），只有 GPU `kernel ... end` 体内的全局显存
//! 缓冲写入 `out[idx] = v` 能产生它（CST 前瞻守卫 `in_kernel_body`）。
//!
//! 实测四种候选写法在**宿主代码**里全部不可达：
//!
//! ```text
//! xs[0] = 9      → exit 2  Failed to parse
//! xs.at(0) = 9   → exit 2  Failed to parse
//! m["a"] = 2     → exit 2  Failed to parse
//! ```
//!
//! ⚠ **P6-1 变更**：`xs.set(0, 9)` **不再是**「索引赋值的一种候选写法** ——
//! P6-1 为 `list` 实现了 `set(i, v)` **值语义方法**（原地复用快路径需要它）。
//! 它是**普通方法调用**，**不经过** `IndexAssign` 链路，且遵循值语义：
//! `let ys = xs.set(0, 9)` → `xs` 仍是 `[1, 2]`，`ys` 是 `[9, 2]`。
//! 由 `d361_list_set_is_a_value_semantics_method_not_index_assignment` 钉住。
//!
//! **判定为「功能未接通」，不是静默错值** ——
//! 没有「本该是 A 却是 B」，是「压根没法表达」⇒ 只报告，不擅动
//! （与 D346 `xform`、D360 `orchestrate loop` 同类）。
//!
//! ## 判据形态
//!
//! 索引读取用**脚本层**（能真正区分）；索引赋值用**源码层**
//! （脚本层只能证明「不可达」，无法区分「未接通」与「不支持」）。

use mora::test_support::TempDir;
use std::process::Command;

fn ev(body: &str) -> (i32, String) {
    let dir = TempDir::new("d361_");
    let p = dir.join("p.mora");
    std::fs::write(&p, body).expect("写探针");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("建 home");
    let exe = env!("CARGO_BIN_EXE_mora");
    let out = Command::new(exe)
        .arg(&p)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .output()
        .expect("跑 mora");
    let _ = std::fs::remove_dir_all(&dir);
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let path_str = p.to_string_lossy().into_owned();
    let kept: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with("Mora v")
                && !l.starts_with("AI:")
                && !l.starts_with("AI 原语")
                && !l.starts_with("显式 API")
                && !l.starts_with("Trait 系统")
                && !l.starts_with("并发与抽象")
                && !l.starts_with("类型与执行")
                && !l.starts_with("Built-in")
                && !l.starts_with("v0.15 CLI")
                && !l.starts_with('⚠')
                && !l.starts_with("[9layer]")
                && !is_bare_path_line(l, &path_str)
        })
        .map(str::to_string)
        .collect();
    (out.status.code().unwrap_or(-1), kept.join(" | "))
}

fn is_bare_path_line(line: &&str, path: &str) -> bool {
    **line == *path
}

/// **装置自检**（D356 教训：先证装置有效，再看它测出的数据）。
#[test]
fn d361_harness_collects_print_output() {
    let (code, got) = ev("print(1)\n");
    assert_eq!(code, 0, "探针应正常退出; 实得 exit={code} out=[{got}]");
    assert_eq!(got.trim(), "1", "采集器失效（本文件全部断言依赖它）");
}

/// **列表索引**：正常、浮点截断、越界、负数。
#[test]
fn d361_list_index_matrix() {
    let setup = "let xs = [10, 20, 30]\n";
    for (expr, expected) in [("xs[0]", "10"), ("xs[1.0]", "20"), ("xs[2]", "30")] {
        let (code, got) = ev(&format!("{setup}print({expr})\n"));
        assert_eq!(code, 0, "`{expr}` 应正常; 实得 exit={code} out={got}");
        assert_eq!(got.trim(), expected, "`{expr}` 的值不对; 实得: {got}");
    }
    // `checked_index` 对浮点**截断**（不报错）—— 这是既有设计
    assert_eq!(
        ev(&format!("{setup}print(xs[2.7])\n")).1.trim(),
        "30",
        "浮点索引应截断取整（D246 已钉 value_as_usize 的截断为设计）"
    );
    // 越界与负数必须报错
    for expr in ["xs[3]", "xs[-1]", "xs[-0.5]"] {
        let (code, got) = ev(&format!("{setup}print({expr})\n"));
        assert_eq!(code, 1, "`{expr}` 应报错; 实得 exit={code} out={got}");
    }
}

/// **字符串索引**：按**字符**而非字节；越界按字符数报。
#[test]
fn d361_string_index_is_char_based() {
    let (code, got) = ev("let s = \"abc\"\nprint(s[0])\n");
    assert_eq!(code, 0, "应正常; 实得 exit={code} out={got}");
    assert_eq!(got.trim(), "a", "s[0] 应是首字符");

    let (code, got) = ev("let s = \"abc\"\nprint(s[1.0])\n");
    assert_eq!(code, 0, "应正常; 实得 exit={code} out={got}");
    assert_eq!(got.trim(), "b", "浮点索引应被接受");

    // 多字节：`é` 占 1 个字符（2 字节 UTF-8）⇒ s[1] 必须是 `é`
    let (code, got) = ev("let s = \"héllo\"\nprint(s[1])\n");
    assert_eq!(
        code, 0,
        "多字节字符串索引应正常; 实得 exit={code} out={got}"
    );
    assert_eq!(
        got.trim(),
        "é",
        "`s[1]` 应是 `é`（按字符而非字节）; 实得: {got}"
    );

    // 越界按**字符数**报（5 个字符，不是 6 字节）
    let (code, got) = ev("let s = \"héllo\"\nprint(s[5])\n");
    assert_eq!(code, 1, "越界应报错; 实得 exit={code} out={got}");
    assert!(
        got.contains("(len 5)"),
        "越界信息应按**字符数** 5 报（与 len() 口径一致）; 实得: {got}"
    );
}

/// **dict 索引**：缺失返回 `nil` 而非报错（Python 风格，既有设计）。
#[test]
fn d361_dict_index_missing_returns_nil() {
    let (code, got) = ev("let m = {\"a\": 1}\nprint(m[\"a\"])\n");
    assert_eq!(code, 0, "应正常; 实得 exit={code} out={got}");
    assert_eq!(got.trim(), "1", "命中键应返回值");

    let (code, got) = ev("let m = {\"a\": 1}\nprint(m[\"zzz\"])\n");
    assert_eq!(
        code, 0,
        "缺失键返回 nil 不报错（既有设计）; 实得 exit={code} out={got}"
    );
    assert_eq!(got.trim(), "nil", "缺失键应返回 nil; 实得: {got}");
}

/// **类型不匹配的索引必须报错**，且错误信息**不含整个对象的 dump**。
///
/// 后者是 `vm.rs:194-200` 特意修过的（`{:?}` 的 `HashMap` 键序每进程随机，
/// 导致同一条错误信息在不同进程里不同）。本条钉住它。
#[test]
fn d361_type_mismatch_index_errors_without_full_dump() {
    for expr in ["xs[true]", "5[0]"] {
        let (code, got) = ev(&format!("let xs = [10, 20, 30]\nprint({expr})\n"));
        assert_eq!(code, 1, "`{expr}` 应报错; 实得 exit={code} out={got}");
        assert!(
            got.contains("cannot index"),
            "`{expr}` 的诊断应是 cannot index; 实得: {got}"
        );
        // 不能把整个列表 dump 出来（`{:?}` 路径）
        assert!(
            !got.contains("30"),
            "诊断不应 dump 整个对象内容（`{{:?}}` 键序不稳定）; 实得: {got}"
        );
    }
}

/// **索引赋值的三种候选写法全部不可达**。
///
/// 这是**否定轮的核心观测**：整条 `IndexAssign` 链路在 `src/mir/` 与
/// `src/typeck/` 有 54 处定义与传递，但 `src/旧前端/` **零构造**。
///
/// 判定为「功能未接通」而非「静默错值」—— 没有「本该是 A 却是 B」，
/// 是「压根没法表达」。⇒ 只报告，**不擅动**（与 D346 `xform` 同类）。
///
/// ⚠ P6-1 变更：原第四个候选 `xs.set(0, 9)` **被移出本判据**。P6-1 为 `list`
/// 实现了 `set(i, v)` 值语义方法（原地复用快路径需要它），它**从来不是**索引赋值 ——
/// 它是普通方法调用，不经过 `IndexAssign` 链路。真正表达「下标赋值」的三种写法
/// （`xs[0] = 9` / `xs.at(0) = 9` / `m["a"] = 2`）仍然不可达。
#[test]
fn d361_index_assignment_has_no_reachable_syntax() {
    for (tag, body) in [
        ("brackets", "let xs = [1, 2]\nxs[0] = 9\nprint(xs)\n"),
        ("at_call", "let xs = [1, 2]\nxs.at(0) = 9\nprint(xs)\n"),
        ("dict_brackets", "let m = {a: 1}\nm[\"a\"] = 2\nprint(m)\n"),
    ] {
        let (code, got) = ev(body);
        assert_ne!(
            code, 0,
            "`{tag}` 形态居然成功了 —— 若索引赋值已接通，本判据的「未接通」结论失效，需重新评估: out={got}"
        );
    }
}

/// **`list.set(i, v)` 是值语义方法，不是索引赋值。**
///
/// P6-1 实现了它（`list` 原地复用快路径需要），因此 `xs.set(0, 9)` 现在**可以**写出来 ——
/// 但它走的是普通方法调用，**不经过** `WitnessKind::IndexAssign` →
/// `ControlInst::IndexAssign` 链路；且遵循值语义：返回新列表，原列表不变。
#[test]
fn d361_list_set_is_a_value_semantics_method_not_index_assignment() {
    // `ev` 把过滤掉横幅后的多行输出用 " | " 拼接。
    let (code, got) = ev("let xs = [1, 2]\nlet ys = xs.set(0, 9)\nprint(xs)\nprint(ys)\n");
    assert_eq!(code, 0, "`list.set` 应可用; 实得 exit={code} out={got}");
    assert_eq!(
        got.trim(),
        "[1, 2] | [9, 2]",
        "原列表不应被就地改写，且 `set` 应返回新列表; 实得: {got}"
    );
}

/// **三层断言**：`IndexAssign` 是 HIR / Control IR 的完整基础设施，语法可达性
/// **仅限 GPU `kernel ... end` 体**（全局显存缓冲写入 `buf[idx] = expr`）。
///
/// v0.113.0 Stage C 起前端是 CST → HIR：旧 witness 断言已无对象，判据改写为
/// 1) HIR 变体与 lowering 存在；2) Control IR 传递它；3) 语法可达性只有 kernel 体
///    （宿主代码的 `xs[1] = 9` 仍由 CST 前瞻守卫拒绝，见 `d361_index_assignment_has_no_reachable_syntax`）。
#[test]
fn d361_index_assign_defined_in_hir_but_only_reachable_in_kernel_body() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/src");

    // 1) HIR / Control IR 的定义与传递链完整。
    let hir_node = std::fs::read_to_string(format!("{root}/hir/node.rs")).expect("读 hir/node.rs");
    assert!(
        hir_node.contains("IndexAssign {"),
        "HirStmtKind::IndexAssign 应定义在 hir/node.rs"
    );
    let hir_lower =
        std::fs::read_to_string(format!("{root}/hir/lower/stmt.rs")).expect("读 hir/lower/stmt.rs");
    assert!(
        hir_lower.contains("HirStmtKind::IndexAssign"),
        "HIR lowering 应产出 IndexAssign"
    );
    let control_ir = std::fs::read_to_string(format!("{root}/mir/control/ir/inst.rs"))
        .expect("读 control/ir/inst.rs");
    assert!(
        control_ir.contains("IndexAssign("),
        "Control IR 应在传递 IndexAssign"
    );

    // 2) kernel 体：CST 产出 IndexAssign 节点，HIR 落成 HirStmtKind::IndexAssign。
    let kernel_src =
        "kernel fill(out: buf<f32>, n: i32)\n  let idx = global_id()\n  out[idx] = 1.0\nend\n";
    let kernel_cst = mora::syntax::parse(kernel_src);
    assert_eq!(kernel_cst.to_text(), kernel_src, "CST 必须无损");
    assert_eq!(
        count_of_kind(&kernel_cst, mora::syntax::SyntaxKind::IndexAssign),
        1,
        "kernel 体内的 `out[idx] = 1.0` 必须落成 IndexAssign 节点"
    );
    let mut ids = mora::hir::NodeIdGen::new();
    let (kernel_hir, errors) = mora::hir::parse_hir(kernel_src, &mut ids);
    assert!(errors.is_empty(), "kernel 体翻译必须成功: {errors:?}");
    let mut kernel_index_assign = 0usize;
    for stmt in &kernel_hir.stmts {
        if let mora::hir::HirStmtKind::KernelDef { body, .. } = &stmt.kind {
            kernel_index_assign += body
                .iter()
                .filter(|stmt| matches!(stmt.kind, mora::hir::HirStmtKind::IndexAssign { .. }))
                .count();
        }
    }
    assert_eq!(
        kernel_index_assign, 1,
        "kernel 体的 IndexAssign 必须出现在 HIR 里"
    );

    // 3) 宿主代码：`xs[0] = 9` 仍是语法错误（CST ErrorNode），且不产生 IndexAssign。
    let host_src = "let xs = [1, 2]\nxs[0] = 9\n";
    let host_cst = mora::syntax::parse(host_src);
    assert_eq!(host_cst.to_text(), host_src, "CST 必须无损");
    assert_eq!(
        count_of_kind(&host_cst, mora::syntax::SyntaxKind::IndexAssign),
        0,
        "宿主代码不能产生 IndexAssign 节点"
    );
    assert!(
        count_of_kind(&host_cst, mora::syntax::SyntaxKind::ErrorNode) > 0,
        "宿主代码的下标赋值必须落成 ErrorNode（语法错误）"
    );
}

/// 指定种类的全部 CST 节点数（显式栈遍历，避免深树递归）。
fn count_of_kind(
    root: &std::sync::Arc<mora::syntax::red::SyntaxNode>,
    kind: mora::syntax::SyntaxKind,
) -> usize {
    let mut count = 0usize;
    let mut stack: Vec<std::sync::Arc<mora::syntax::red::SyntaxNode>> =
        vec![std::sync::Arc::clone(root)];
    while let Some(node) = stack.pop() {
        if node.kind() == kind {
            count += 1;
        }
        for child in node.children() {
            if let mora::syntax::red::SyntaxElement::Node(child) = child {
                stack.push(child);
            }
        }
    }
    count
}
