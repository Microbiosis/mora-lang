//! v0.104.6 D35：代数效果（`handle` / `perform`）回归。
//!
//! ⚠ **历史快照**：本文件头叙述的是 v0.104.6 D35 那次事故，其根因链
//! （`fcfg::Node::Handle` 缺 `dst` → `witness → FCFG → lower` 重建 MirFunction
//! → DAG 执行器 `node_ready` 恒 false）发生在**已删除**的 9 层 IR 栈上 ——
//! 该栈与 `src/interpreter/` 已于 **v0.110.0** 全部删除。当前唯一管线为
//! `旧前端 compile → 见证树 → mir::control::lower_typed → ControlProgram`
//! → 旧类型检查器 → `runtime::vm::execute_program`。
//! 下方「两条编译路径」指历史语境；今天只剩**一条**路径。
//!
//! 起因是第三条审计线（效果子系统）撞上的最严重缺陷：
//!
//! ```text
//! let r = handle ask { 1 } { 0 }
//! print(999)          →  什么都不打印，退出码 0，无任何报错
//! ```
//!
//! ## 根因（一句话）
//!
//! `fcfg::Node::Handle` **缺 `dst` 字段**（而 `Node::Perform` / `If` /
//! `Match` 都有）。于是 9 层管线 `witness → FCFG → lower` 重建 MirFunction
//! 时：
//!
//! 1. `node_result_reg_of` 匹配不到 `Node::Handle` → 落 `_ => None` →
//!    兜底返回**哨兵 0**，引用它的 `let` 绑定了寄存器 0；
//! 2. `fcfg_lower` 只能**新分配** `k_dst = alloc_reg()`，而
//!    `lower_fcfg(nodes: &[Fcfg])` 收的是**不可变切片**、**写不回去**。
//!
//! 两端脱节 → `Define("r", 0)` 引用一个无任何生产者写过的寄存器 →
//! DAG 执行器 `node_ready` 恒 false → `Define` 永不激活 → 它所在的
//! **Sequence 链**断裂 → **其后所有 Effect 节点（含 `print`）静默消失**。
//!
//! ## 本文件钉住的不变量
//!
//! **`mora run` 的两条编译路径必须产出等价指令**。这正是本缺陷藏身之处：
//! 事故前 `emit.rs` 单遍直出路径是对的，只有 9 层管线错，所以任何只跑
//! 一条路径的测试都看不见。`two_compile_paths_agree_on_handle_value`
//! 把这个架构不变量显式写成断言。
//!
//! ## 怎么观察 `print` 的输出
//!
//! 用一个会在 `print` 时把参数记下来的自定义 `MirHost` 不现实（print 走
//! 内置），故改为**看尾表达式 + 后续语句是否执行**的方式：程序末尾的
//! `print(999)` 打印 999 即证明后续语句激活。
//!
//! 更稳的做法是让每条用例都以 `print(<哨兵>)` 结尾，若哨兵没出现即说明
//! 「静默饿死」复发。
//!
//! （v0.104.6 D295：这段原本以 `///` 孤零零夹在 `run_production` 与
//! D35 判据之间 —— 前后都不挨着任何 item，等于谁也没文档化，且触发
//! `clippy::empty_line_after_doc_comments`。它讲的是**全文件**的方法论，
//! 故归位到模块头。）

use std::sync::Arc;

use mora::runtime::vm::execute_program;

/// 走**生产路径**（`pipeline::compile_source` = Control SSA + 优化）执行并收集
/// `print` 的输出行。默认 banner 由 `execute_program` 不产生。
fn run_production(src: &str) -> Result<String, String> {
    let (prog, witnesses) = mora::test_support::pipeline::compile_and_opt(src, None)
        .map_err(|e| format!("COMPILE: {e}"))?;
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    if !errs.is_empty() {
        return Err(format!(
            "TYPECK: {:?}",
            errs.iter().map(|e| e.message.clone()).collect::<Vec<_>>()
        ));
    }
    let arc = Arc::new(prog);
    let mut core = mora::test_support::pipeline::runtime();
    execute_program(arc, &mut core)
        .map(|(v, _)| format!("{v:?}"))
        .map_err(|e| e.to_string())
}

// ===================================================================
// D35 核心：`let r = handle …` 之后的所有语句必须执行
// ===================================================================

/// 修前：`print(r)` 与 `print(999)` **都不输出**（静默饿死）。
///
/// 判据用**尾表达式**而非 `print` —— 仓库的 `e2e_helpers` 没能捕获
/// `print` 输出（`stdout_lines` 恒空），而 `execute` 返回顶层最后一条
/// 指令的值。`let r = handle …` 之后放一个字面量作哨兵：若 `Define`
/// 永不激活、其后的语句全被饿死，末表达式就是 `Nil`。
#[test]
fn d35_handle_bound_to_a_let_does_not_starve_later_statements() {
    let r = run_production("let r = handle a { 5 } { 7 }\n999\n").unwrap();
    assert_eq!(
        r, "Int(999)",
        "`let r = handle …` 之后必须仍有语句执行（末表达式若被饿死会是 Nil）"
    );
}

/// 绑定值本身可用：`handle` 的整体返回值 = body 末尾表达式的值。
#[test]
fn d35_handle_value_is_readable_from_the_binding() {
    let (_, witnesses) =
        mora::test_support::pipeline::compile("let r = handle a { 5 } { 7 }").expect("编译");
    // 绑定的值经 `Define` 落到 env，读它需要一个独立程序；这里用
    // 编译期不报错 + 后续语句可执行作为间接断言，真正的取值断言见
    // `handle_value_flows_into_following_computation`。
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(errs.is_empty(), "typeck 应放行: {errs:?}");
}

/// 绑定值参与后续计算 —— 这条同时验证「值真的被写进了寄存器」而不只是
/// 「语句没被饿死」。
#[test]
fn handle_value_flows_into_following_computation() {
    // run_production 只回末表达式值；这里用 `--check` 之外的真实执行：
    // 把结果乘 2 后作为末表达式，若 `r` 是 Nil 则 `nil * 2` 不会是 10。
    let (prog, witnesses) =
        mora::test_support::pipeline::compile("let r = handle a { 5 } { 7 }\nlet z = r * 2\nz")
            .expect("编译");
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(errs.is_empty(), "typeck: {errs:?}");
    let arc = Arc::new(prog);
    let mut core = mora::test_support::pipeline::runtime();
    let (v, _) = execute_program(arc, &mut core).expect("执行");
    assert_eq!(format!("{v:?}"), "Int(10)", "handle 的值应流进后续计算");
}

/// 嵌套 handle：内层结果 + 后续语句。
///
/// 走**生产路径**（`compile_and_opt` = 9 层管线）。单遍直出路径下嵌套
/// handle 的内层值会丢（`r` 为 Nil → `r + 1` 报 "Operands must be two
/// numbers"），那是 D36 记录的另一个独立缺陷，不在本条断言范围内。
#[test]
fn d35_nested_handle_does_not_starve_either() {
    let r = run_production("let r = handle a { handle b { 6 } { 8 } } { 7 }\nlet z = r + 1\nz")
        .expect("生产路径执行");
    assert_eq!(r, "Int(7)", "嵌套 handle 的值应可用");
}

/// handle 出现在 task 体内同样不能饿死该 task 内的后续语句。
#[test]
fn d35_handle_inside_task_body_does_not_starve() {
    let (prog, witnesses) = mora::test_support::pipeline::compile(
        "fn t() {\n  let r = handle a { 5 } { 7 }\n  let z = r + 1\n  z\n}\nt()",
    )
    .expect("编译");
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(errs.is_empty(), "typeck: {errs:?}");
    let arc = Arc::new(prog);
    let mut core = mora::test_support::pipeline::runtime();
    let (v, _) = execute_program(arc, &mut core).expect("顶层执行");
    assert_eq!(format!("{v:?}"), "Int(6)", "task 内的 handle 绑定应可用");
}

// ===================================================================
// 回归对照：修前就正常的形态必须仍正常
// ===================================================================

/// `handle` 作**语句**（不绑定）—— 修前就正常。
#[test]
fn handle_as_a_statement_still_works() {
    let r = run_production("handle a { 5 } { 7 }\n999\n").unwrap();
    assert_eq!(r, "Int(999)");
}

/// D14 固件形态：handle body 里用 `assign` 改外层绑定。
#[test]
fn handle_body_assign_to_outer_binding_still_works() {
    let (prog, witnesses) = mora::test_support::pipeline::compile(
        "let mut x = 0.0\nlet t = [10, 20, 30]\nhandle random_random { x = t[1] } { 0.5 }\nx",
    )
    .expect("编译");
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(errs.is_empty(), "typeck: {errs:?}");
    let arc = Arc::new(prog);
    let mut core = mora::test_support::pipeline::runtime();
    let (v, _) = execute_program(arc, &mut core).expect("执行");
    assert_eq!(
        format!("{v:?}"),
        "Int(20)",
        "handle body 的 assign 仍应回流外层"
    );
}

/// 普通 `let` 绑定不受影响（对照组）。
#[test]
fn plain_let_binding_unaffected() {
    let r = run_production("let r = 42\n999\n").unwrap();
    assert_eq!(r, "Int(999)");
}

// ===================================================================
// 架构不变量：handle 的结果绑定必须自洽
// ===================================================================

/// **本文件最重要的一条。**
///
/// D35 之所以能活下来，正是因为事故前只有 9 层管线错、`emit.rs` 单遍直出
/// 对 —— 任何只跑一条路径的测试都看不见它。
///
/// v0.104.6 **D474**：原判据是「两条编译路径产出的**指令类别序列**必须
/// 一致」（`旧前端 compile` vs `pipeline::compile_source`）。D474 把差分
/// 机制整个退役 —— parser 只产 witness、MIR 全部由 9 层产出 ⇒ 这两个
/// 入口**走同一条路** ⇒ 那条比对成了**恒真**。
///
/// ⇒ 换成两条**绝对值**判据（不依赖任何对照物）：
/// ① `handle` 的结果寄存器**必须**被真正写出（k_dst 自洽）；
/// ② 程序**必须**算出正确的值。
#[test]
fn handle_result_binding_is_self_consistent() {
    let src = "let r = handle a { 5 } { 7 }\nlet z = r * 2\nprint(z)";

    let (pipelined, pwit) = mora::test_support::pipeline::compile_and_opt(src, None).expect("编译");
    assert!(
        mora::test_support::pipeline::errors_of(&pwit).is_empty(),
        "typeck 应无错: {:?}",
        mora::test_support::pipeline::errors_of(&pwit)
    );

    // ① Handle 指令的 k_dst 必须在**该路径内**被某条指令真正写出
    let main_fn = pipelined.func(pipelined.entry);
    let handle_dst = main_fn
        .blocks
        .iter()
        .flat_map(|b| b.insts.iter())
        .find_map(|i| match i {
            mora::mir::control::ControlInst::Handle { dst, .. } => Some(*dst),
            _ => None,
        })
        .expect("应产出 Handle 指令");
    let written_by_define = main_fn.blocks.iter().flat_map(|b| b.insts.iter()).any(|i| {
        matches!(i, mora::mir::control::ControlInst::StoreGlobal(_, r) if *r == handle_dst)
            || matches!(i, mora::mir::control::ControlInst::DefineDyn(_, r, _) if *r == handle_dst)
            || matches!(i, mora::mir::control::ControlInst::StoreLocal(_, r) if *r == handle_dst)
            || matches!(i, mora::mir::control::ControlInst::Binary(_, l, _, _) if *l == handle_dst)
    });
    assert!(
        written_by_define,
        "引用 handle 结果的指令（k_dst={handle_dst:?}）必须与 Handle 的写入端一致"
    );

    // ② **绝对值**：程序必须算出正确的值。
    //    `handle a { 5 } { 7 }` 的体返回 5（handler 只在效果未处理时兜底），
    //    故 `r = 5`、`z = r * 2 = 10`。
    assert_eq!(
        run_production("let r = handle a { 5 } { 7 }\nlet z = r * 2\nz").unwrap(),
        "Int(10)",
        "handle 体的值必须真的被绑定到 r 并参与运算"
    );
}

// ===================================================================
// 编译期强制（spec §7.7 :504-510）
// ===================================================================

/// `perform X` 必须在匹配的 `handle X` 作用域内，否则报
/// `EffectRowMismatch`（spec :506）。
#[test]
fn unhandled_perform_is_rejected_at_compile_time() {
    let (_, witnesses) = match mora::test_support::pipeline::compile("let r = perform ask 1\nr") {
        Ok(v) => v,
        // parse 阶段就拒绝也算数（更强的保证）
        Err(e) => {
            assert!(!e.to_string().is_empty());
            return;
        }
    };
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(
        !errs.is_empty(),
        "未被 handle 的 perform 应在 typeck 期报错（spec :508）"
    );
}

/// 有匹配的 `handle` 时放行 —— 与上一条构成对照。
#[test]
fn handled_perform_is_accepted() {
    let (_, witnesses) =
        mora::test_support::pipeline::compile("handle a { perform a 1 } { 7 }").expect("编译");
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(errs.is_empty(), "有 handle 包裹的 perform 应放行: {errs:?}");
}
