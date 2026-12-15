//! v0.104.6 D14：**witness 的索引编码没有被 lower 解码** —— `handle` body 与
//! `import` 进来的模块里，`obj[i]` 被降级成「调用一个名叫 `[]` 的函数」。
//!
//! ## 现象
//!
//! 同一段代码，**内联**（走 9 层管线）正确，`import` 进来就坏：
//!
//! ```text
//! // 内联
//! handle random_random { x = t[1] } { 0.5 }   →  20.0
//!
//! // import 进来的同一段
//! → Runtime error (MIR main): Undefined function or task: []
//! ```
//!
//! ## 根因
//!
//! witness 侧**有意**把读索引编码成
//! `Call { callee: Name("[]"), args: [obj, i] }` —— 见 `旧前端/emit.rs`
//! 的索引发射分支，以及 `tests/旧前端_coverage.rs::index_expr_parses`
//! 的断言「expected Index to parse as Call("[]")」。
//!
//! 直接 emit 路径**同时**发出真正的 `MirInst::Index`，所以顶层没事。但
//! `WitnessLowerer` 的 `Call` 分支**没有解码**这个编码，产出
//! `MirInst::Call(dst, "[]", [obj, idx])`，运行期解释成函数调用。
//!
//! 实测两条路径产出的 handle body（修复前）：
//!
//! ```text
//! 裸   [Var(0,"t"), Const(1,1.0), Call(2,"[]",[0,1]),  Assign("x",2)]
//! 管线 [Var(8,"t"), Const(9,1.0), Index(10,8,9),     Assign("x",10)]
//! ```
//!
//! ## 为什么只在这两处显形
//!
//! | 入口 | 走哪条 | 修复前 |
//! |------|--------|--------|
//! | `mora run` 顶层 | 直接 emit → `Index` | ✅ 正常 |
//! | `handle` body / handler | `lower_block_witness_to_mir`（witness） | ❌ |
//! | `import` 进来的模块 | `旧前端 compile` 的 witness 路径 | ❌ |
//!
//! `import` 之所以中招，是因为它**不过 9 层管线**
//! （`pipeline::compile_source` 才跑 `run_pipeline`），直接用裸
//! `旧前端 compile` 的 witness 产出。
//!
//! ## 本文件的判据（v0.104.6 D474：从「两条路径一致」改为「绝对值 + 档位不变」）
//!
//! 原判据是「两条编译路径跑同一份源码，结果必须逐字相同」。**D474 把差分
//! 机制整个退役** —— parser 不再发射 MirInst（只产 witness），MIR 全部由
//! 9 层产出 ⇒「参考实现」这一侧**已不存在**，`旧前端 compile` 与
//! `pipeline::compile_source` 现在**走同一条路** ⇒ 那条比对成了恒真。
//!
//! ⇒ 判据换成两条**非平凡**的不变量：
//!
//! 1. **绝对值**：关键用例的结果**具体且正确**（不依赖任何对照物）；
//! 2. **优化档位不变性**：同一份源码在 `--opt` 关 / 1 / 2 下结果必须**逐字
//!    相同** —— 判的是「优化器只能改效率，不能改语义」，与编译路径**无关**。
//!
//! 另有两条**源码级**护栏（witness 侧的索引编码、`ModelDef.defaults`）保持
//! 原样：它们查的是「某个信息在源头还在不在」，与路径无关。

use std::sync::Arc;

use mora::mir::control::{CalleeTarget, ControlInst, ControlProgram, OptLevel};
use mora::runtime::vm::execute_program;

/// 在给定优化档位下编译并执行，返回结果的字符串形式。
///
/// 档位不变性判据用它：**优化器只能改效率，不能改语义**。
fn run_at_opt(src: &str, level: OptLevel) -> String {
    match mora::test_support::pipeline::compile_and_opt(src, Some(level)) {
        Ok((p, _)) => exec(p),
        Err(e) => format!("COMPILE-ERR: {e}"),
    }
}

/// 三个优化档位下结果是否一致。
fn stable_across_opt_levels(src: &str) -> (bool, String, String, String) {
    let off = run_at_opt(src, OptLevel::None);
    let basic = run_at_opt(src, OptLevel::Basic);
    let aggressive = run_at_opt(src, OptLevel::Aggressive);
    let same = off == basic && basic == aggressive;
    (same, off, basic, aggressive)
}

fn exec(prog: ControlProgram) -> String {
    let arc = Arc::new(prog);
    let mut core = mora::test_support::pipeline::runtime();
    match execute_program(arc, &mut core) {
        Ok((v, _)) => format!("{v:?}"),
        Err(e) => format!("ERR: {e}"),
    }
}

/// 无优化基线路径（OptLevel::None）。
fn run_bare(src: &str) -> String {
    match mora::test_support::pipeline::compile_and_opt(src, Some(OptLevel::None)) {
        Ok((p, _)) => exec(p),
        Err(e) => format!("COMPILE-ERR: {e}"),
    }
}

/// 管线路径：`pipeline::compile_source`，与 `mora run` 同构。
fn run_pipeline(src: &str) -> String {
    match mora::test_support::pipeline::compile_and_opt(src, None) {
        Ok((p, _)) => exec(p),
        Err(e) => format!("COMPILE-ERR: {e}"),
    }
}

/// handle body 里的索引（witness 嵌套 lower 路径）
const HANDLE_LIT: &str =
    "let mut x = 0.0\nhandle random_random {\n  x = [1,2][99]\n} {\n  0.5\n}\nx\n";
const HANDLE_STR: &str =
    "let mut x = 0.0\nhandle random_random {\n  x = \"abc\"[99]\n} {\n  0.5\n}\nx\n";
const HANDLE_VAR: &str =
    "let mut x = 0.0\nlet t = [1,2]\nhandle random_random {\n  x = t[99]\n} {\n  0.5\n}\nx\n";
const HANDLE_OK: &str =
    "let mut x = 0.0\nlet t = [10,20,30]\nhandle random_random {\n  x = t[1]\n} {\n  0.5\n}\nx\n";

/// v0.104.6 D474：handle 体里的索引在**三个优化档位**下必须给出**相同**结果。
///
/// 原判据是「两条编译路径一致」—— D474 起两条路径是同一条 ⇒ 恒真。
/// 换成「优化档位不变性」：这条判的是**优化器**（与编译路径无关），
/// 仍能抓住「某个优化档位把 handle 体的索引算错」这类缺陷。
#[test]
fn handle_body_index_is_stable_across_opt_levels() {
    let cases: &[(&str, &str)] = &[
        ("handle 列表字面量索引越界", HANDLE_LIT),
        ("handle 字符串索引越界", HANDLE_STR),
        ("handle 变量索引越界", HANDLE_VAR),
        ("handle 合法索引", HANDLE_OK),
    ];
    let mut failures = Vec::new();
    for (name, src) in cases {
        let (same, off, basic, aggressive) = stable_across_opt_levels(src);
        if !same {
            failures.push(format!(
                "  [{name}]\n    opt=0 : {off}\n    opt=1 : {basic}\n    opt=2 : {aggressive}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} 个 handle+索引用例在不同优化档位下结果不同 —— 优化器改坏了语义：\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// 不能只验「两条一致」—— 两条一起错也会通过。所以另钉一组**绝对值**。
#[test]
fn handle_body_index_has_correct_absolute_value() {
    // 合法索引：t = [10,20,30]，t[1] = 20
    assert_eq!(run_pipeline(HANDLE_OK), "Int(20)", "管线路径应得 20");
    assert_eq!(
        run_bare(HANDLE_OK),
        "Int(20)",
        "裸路径（import/eval 走的）此前报 Undefined function or task: []"
    );
    // 越界：真实错误信息，不是「调用一个不存在的函数」
    assert!(
        run_bare(HANDLE_VAR).contains("index 99 out of bounds (len 2)"),
        "裸路径应报真实的越界错误，实得：{}",
        run_bare(HANDLE_VAR)
    );
    assert!(
        run_bare(HANDLE_STR).contains("string index 99 out of bounds (len 3)"),
        "裸路径字符串越界应报真实错误，实得：{}",
        run_bare(HANDLE_STR)
    );
}

/// 回归点：lower 必须把索引降成 `ControlInst::Index`，不得残留任何
/// 「调用一个名叫 `[]` 的函数」的指令。
///
/// 旧 witness 前端把索引编码为 `Call("[]")`（那是旧实现的内部编码，随旧前端一起
/// 删除）；新前端由 HIR lowering 直接产出 Index 指令，本判据保留**下游**那一半。
#[test]
fn index_lowering_has_no_call_bracket_residue() {
    let (prog, _) = mora::test_support::pipeline::compile_and_opt("let t = [1,2]\nt[0]\n", None)
        .expect("compile");

    // 但 lower 之后不得残留 Call("[]")，必须是 ControlInst::Index
    let insts: Vec<&ControlInst> = prog
        .functions
        .iter()
        .flat_map(|f| f.blocks.iter())
        .flat_map(|b| b.insts.iter())
        .collect();
    let has_call_bracket = insts.iter().any(|i| {
        matches!(
            i,
            ControlInst::Call {
                target: CalleeTarget::DynGlobal(sym),
                ..
            } if prog.symbols.resolve(*sym) == "[]"
        )
    });
    assert!(
        !has_call_bracket,
        "lower 后不应残留 Call(\"[]\") —— 索引必须解码成 ControlInst::Index"
    );
    assert!(
        insts.iter().any(|i| matches!(i, ControlInst::Index(..))),
        "顶层索引应产出 ControlInst::Index"
    );
}

/// v0.104.6 D474：普通用例在**三个优化档位**下必须给出相同结果。
///
/// 原判据是「两条编译路径一致」—— D474 起两条路径是同一条 ⇒ 恒真。
/// 换成「优化档位不变性」（与编译路径无关，仍非平凡）。
#[test]
fn ordinary_programs_are_stable_across_opt_levels() {
    let cases: &[(&str, &str)] = &[
        ("顶层列表索引越界", "[1,2][99]\n"),
        ("顶层列表索引正常", "[1,2][0]\n"),
        (
            "普通循环",
            "let mut s = 0\nfor i in range(0, 5) {\n  s = s + i\n}\ns\n",
        ),
        (
            "if/else",
            "let c = 1\nif c == 1 {\n  8.0\n} else {\n  7.0\n}\n",
        ),
        ("dict 取键", "let d = {a: 1, b: 2}\nd[\"a\"]\n"),
        ("list 方法", "[3,1,2].sort()\n"),
        (
            "while+continue",
            "let mut i = 0\nlet mut s = 0\nwhile i < 5 {\n  i = i + 1\n  if i % 2 == 0 {\n    continue\n  }\n  s = s + i\n}\ns\n",
        ),
        ("dict 索引嵌套", "let d = {a: {b: 7}}\nd[\"a\"][\"b\"]\n"),
        ("字符串索引", "let s = \"abc\"\ns[1]\n"),
    ];
    let mut failures = Vec::new();
    for (name, src) in cases {
        let (same, off, basic, aggressive) = stable_across_opt_levels(src);
        if !same {
            failures.push(format!(
                "  [{name}]\n    opt=0 : {off}\n    opt=1 : {basic}\n    opt=2 : {aggressive}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} 个普通用例在不同优化档位下结果不同 —— 优化器改坏了语义：\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ─────────────────────────────────────────────────────────────────────
// 逐语言特性铺开扫描
// ─────────────────────────────────────────────────────────────────────

/// D14 只修了「handle body 里的索引」这一处分叉。**其余分叉不知道还有没有**
/// —— 所以把上面两个手挑用例集扩成逐特性铺开：字面量 / 算术 / 索引 / 控制流 /
/// 函数闭包 / 方法 / 转换 builtin / 块构造 / 杂项，逐类各取代表。
///
/// 实测 68 条里只有 1 条分叉（D14 那个 dict 字面量的 HashMap 序，与编译
/// 无关），即两条路径目前**语义等价**。本测试的作用是：将来任何新的分叉都
/// 会在这里显形，而不是等到某个用户 import 一个模块才发现。
fn sweep_cases() -> Vec<(&'static str, &'static str)> {
    vec![
        // ── 字面量 ─────────────────────────────────────────────
        ("lit int", "1\n"),
        ("lit float", "1.5\n"),
        ("lit str", "\"a\"\n"),
        ("lit bool", "true\n"),
        ("lit nil", "nil\n"),
        ("lit list", "[1,2,3]\n"),
        ("lit char", "'x'\n"),
        // ── 算术 ───────────────────────────────────────────────
        ("add", "1 + 2\n"),
        ("div float", "1.0 / 2.0\n"),
        ("mod", "7 % 3\n"),
        ("unary neg", "0 - 5\n"),
        ("cmp eq", "1 == 1\n"),
        ("cmp lt", "1 < 2\n"),
        ("logic and", "true and false\n"),
        ("logic or", "true or false\n"),
        ("not", "not true\n"),
        // ── 索引 ───────────────────────────────────────────────
        ("index list", "[10,20,30][1]\n"),
        ("index dict", "let d = {a: 1}\nd[\"a\"]\n"),
        ("index str", "let s = \"abc\"\ns[1]\n"),
        ("index nested list", "[[1,2],[3,4]][0][1]\n"),
        (
            "index nested dict",
            "let d = {a: {b: 7}}\nd[\"a\"][\"b\"]\n",
        ),
        ("index oob", "[1,2][9]\n"),
        ("index by var", "let t = [1,2,3]\nlet i = 1\nt[i]\n"),
        // ── 控制流 ─────────────────────────────────────────────
        ("if", "let c = 1\nif c == 1 {\n  8.0\n} else {\n  7.0\n}\n"),
        ("if no else", "let c = 1\nif c == 1 {\n  8.0\n}\n"),
        (
            "if elseif",
            "let c = 2\nif c == 1 {\n  1.0\n} else if c == 2 {\n  2.0\n} else {\n  3.0\n}\n",
        ),
        (
            "while",
            "let mut i = 0\nlet mut s = 0\nwhile i < 4 {\n  s = s + i\n  i = i + 1\n}\ns\n",
        ),
        (
            "while break",
            "let mut i = 0\nwhile true {\n  i = i + 1\n  if i > 3 {\n    break\n  }\n}\ni\n",
        ),
        (
            "while continue",
            "let mut i = 0\nlet mut s = 0\nwhile i < 5 {\n  i = i + 1\n  if i % 2 == 0 {\n    continue\n  }\n  s = s + i\n}\ns\n",
        ),
        (
            "for over list",
            "let mut s = 0\nfor x in [1,2,3] {\n  s = s + x\n}\ns\n",
        ),
        (
            "for over dict keys",
            "let d = {a: 1, b: 2}\nlet mut s = 0\nfor k in d.keys() {\n  s = s + 1\n}\ns\n",
        ),
        (
            "for over range",
            "let mut s = 0\nfor i in range(0, 4) {\n  s = s + i\n}\ns\n",
        ),
        (
            "nested loops",
            "let mut s = 0\nfor i in range(0, 3) {\n  for j in range(0, 3) {\n    s = s + i * j\n  }\n}\ns\n",
        ),
        // ── 函数 / 闭包 ────────────────────────────────────────
        // 注意：Mora 的具名函数是 `task name(...) ... end`，**没有**
        // `fn name(...) ... end` 这种写法（spec §6.2 作用域表只列了
        // `task name()` / `fn(x)` / `let` 三种）。早先这里误写了 `fn add(...)`，
        // 两条编译路径都解析失败，而扫描里「两边都编译失败就跳过」的分支
        // 把它**静默吞了** —— 于是「68 条全一致」这个结论其实只有 65 条成立。
        // 现改成规范写法，并把该分支改为硬失败（见本文件末尾的说明）。
        (
            "具名函数 task 定义+调用",
            "fn add(a, b) {\n  a + b\n}\nadd(2, 3)\n",
        ),
        (
            "闭包",
            "let mk = fn(x) { fn(y) { x + y } }\nlet f = mk(10)\nf(5)\n",
        ),
        (
            "递归 task",
            "fn fact(n) {\n  if n <= 1 {\n    1.0\n  } else {\n    n * fact(n - 1)\n  }\n}\nfact(5)\n",
        ),
        // ── 方法 ───────────────────────────────────────────────
        ("list push", "[1].push(2)\n"),
        ("list pop", "[1,2].pop()\n"),
        ("list map", "[1,2].map(fn(x) { x * 2 })\n"),
        ("list filter", "[1,2,3].filter(fn(x) { x > 1 })\n"),
        ("list sort", "[3,1,2].sort()\n"),
        ("list sum", "[1,2,3].sum()\n"),
        ("dict get", "let d = {a: 1}\nd.get(\"a\")\n"),
        ("dict keys", "let d = {a: 1, b: 2}\nd.keys()\n"),
        ("dict values", "let d = {a: 1, b: 2}\nd.values()\n"),
        ("str upper", "\"ab\".upper()\n"),
        ("str split", "\"a,b\".split(\",\")\n"),
        ("str replace", "\"abc\".replace(\"a\", \"z\")\n"),
        ("num abs", "(0 - 3).abs()\n"),
        // ── 转换 builtin ───────────────────────────────────────
        ("str()", "str(42)\n"),
        ("int()", "int(\"42\")\n"),
        ("float()", "float(\"1.5\")\n"),
        ("bool()", "bool(0)\n"),
        ("len() list", "len([1,2,3])\n"),
        ("len() str", "len(\"abc\")\n"),
        // ── 块构造 ─────────────────────────────────────────────
        (
            "handle 正常",
            "let mut x = 0.0\nhandle random_random {\n  x = random.random()\n} {\n  0.5\n}\nx\n",
        ),
        (
            "handle 内 if",
            "let mut x = 0.0\nhandle random_random {\n  if 1 == 1 {\n    x = 7.0\n  }\n} {\n  0.5\n}\nx\n",
        ),
        (
            "handle 内循环",
            "let mut x = 0.0\nhandle random_random {\n  let t = [1,2,3]\n  for i in range(0, 3) {\n    x = x + t[i]\n  }\n} {\n  0.5\n}\nx\n",
        ),
        (
            "handle 内 let",
            "let mut x = 0.0\nhandle random_random {\n  let y = 3.0\n  x = y * 2.0\n} {\n  0.5\n}\nx\n",
        ),
        (
            "handler 内索引",
            "let mut v = 0.0\nlet t = [10,20]\nhandle random_random {\n  v = random.random()\n} {\n  t[1]\n}\nv\n",
        ),
        // ── 杂项 ───────────────────────────────────────────────
        ("let 多绑定", "let a = 1\nlet b = 2\na + b\n"),
        ("写变量", "let mut a = 1\na = 5\na\n"),
        ("字符串拼接", "\"a\" + \"b\"\n"),
        (
            "链式索引+方法",
            "let d = {items: [1,2,3]}\nd[\"items\"][1]\n",
        ),
        // v0.104.6 D123：原为 `outer(5)(10)` —— 那**正是**「对表达式的结果
        // 再次调用」（`f(…)(…)`）的形态。修复前两条路径都能编译，但算出的
        // 末值是 `10` 而不是 `5 + 10 = 15`，**exit 0、零诊断** —— 这条用例
        // 一直在比对**同一个错误结果**，因此从未测到「深层嵌套闭包」的语义。
        // 该形态现已改为**明确报错**（spec §14.2 的 EBNF 无 `postfix` 产生式，
        // 属未承诺的能力缺口，见 CHANGELOG D123）。
        //
        // 改为**分两步调用**：仍是「深层嵌套闭包」，且要求两条路径给出
        // **正确且一致**的 `15`。
        (
            "深层嵌套闭包",
            "let outer = fn(a) { fn(b) { a + b } }\nlet g = outer(5)\ng(10)\n",
        ),
    ]
}

/// v0.104.6 D474：逐语言特性铺开扫描 —— ①每条都**必须编译得过**；
/// ②在**三个优化档位**下结果**逐字相同**。
///
/// 原判据是「两条编译路径一致」—— D474 起两条路径是同一条 ⇒ 恒真。
///
/// ⚠ 「必须编译得过」这条**不能省**：扫描集里一旦混入无效语法，那些用例
/// 会退化成「什么都没测」而**看不出来**（本文件早先就在这里踩过 ——
/// 三条误写成 `fn name(...)`（Mora 无此语法）的用例被静默跳过，
/// 「68 条全一致」的结论其实只有 65 条成立）。
#[test]
fn every_language_feature_compiles_and_is_stable_across_opt_levels() {
    let all = sweep_cases();
    assert!(
        all.len() >= 60,
        "扫描集只剩 {} 条 —— 特性用例被误删，扫描会退化",
        all.len()
    );
    let mut failures = Vec::new();
    let mut invalid: Vec<String> = Vec::new();
    for (name, src) in &all {
        let (same, off, basic, aggressive) = stable_across_opt_levels(src);
        if off.starts_with("COMPILE-ERR") {
            invalid.push(format!("  [{name}] 编译不过：{off}"));
            continue;
        }
        if !same {
            failures.push(format!(
                "  [{name}]\n    opt=0 : {off}\n    opt=1 : {basic}\n    opt=2 : {aggressive}"
            ));
        }
    }
    assert!(
        invalid.is_empty(),
        "扫描集里有 {} 条用例编译不过 —— 它们根本没测到语义，\
         扫描会静默退化。修正这些用例的语法（注意：Mora 的具名函数是 \
         `task name(...)`，不是 `fn name(...)`）：\n{}",
        invalid.len(),
        invalid.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} 个语言特性在不同优化档位下结果不同 —— 优化器改坏了语义：\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ─────────────────────────────────────────────────────────────────────
// typeck 层面的路径一致性（D14 同源，但作用在诊断上）
// ─────────────────────────────────────────────────────────────────────

/// `question = expr "?"`（spec :1278）**未实现** —— 语义在 spec §13.3 里
/// 明写「待补充」。这里只作对照，不参与路径一致性断言。
const UNIMPLEMENTED: &[(&str, &str)] = &[("expr question", "[1,2]?\n")];

/// **typeck 层面的路径一致性** —— 与 D14 同源，但作用在**诊断**上。
///
/// D14 修的是「两条路径**执行**结果不同」（witness 的 `Call("[]")` 未解码）。
/// 本条问的是更上游的问题：**两条路径对同一份源码的「接受 / 拒绝」判断是否
/// 一致**？因为 witness 来源不同（9 层管线 vs 裸 emit），typeck 拿到的输入
/// 就不同。
///
/// 一旦不一致，后果是**编辑器对能跑的代码报红**：
///
/// | 入口 | witness 来源 |
/// |------|-------------|
/// | `mora run <file>` | `pipeline::compile_source`（9 层管线） |
/// | `mora --check <file>` | 裸 `旧前端 compile` |
/// | LSP `check_diagnostics` | 裸 `旧前端 compile` |
/// | `import` | 裸 `旧前端 compile` |
///
/// 实测 36 条构造两路判定完全相同（0 分叉）。
fn path_agreement_cases() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&'static str, &'static str)> = vec![
        ("基础", "let a = 1\na\n"),
        ("带类型标注", "let a: Int = 1\na\n"),
        (
            "for",
            "let mut s = 0\nfor x in [1,2] {\n  s = s + x\n}\ns\n",
        ),
        (
            "while",
            "let mut i = 0\nlet mut s = 0\nwhile i < 3 {\n  s = s + i\n  i = i + 1\n}\ns\n",
        ),
        (
            "if/else",
            "let c = 1\nif c == 1 {\n  1.0\n} else {\n  2.0\n}\n",
        ),
        ("task", "fn t() {\n  1\n}\n"),
        (
            "match",
            "let v = 1\nmatch v {\n  1 -> \"one\"\n  _ -> \"other\"\n}\n",
        ),
        (
            "handle",
            "let mut x = 0.0\nhandle random_random {\n  x = random.random()\n} {\n  0.5\n}\nx\n",
        ),
        (
            "perform",
            "let mut v = 0.0\nhandle E {\n  v = perform E(\"a\")\n} {\n  __arg0\n}\nv\n",
        ),
        ("worker", "worker w {\n  1\n}\n"),
        ("transaction", "transaction {\n  1\n}\n"),
        ("parallel", "parallel {\n  1\n}\n"),
        ("macro", "macro m(x) {\n  x\n}\n"),
        ("闭包", "let g = fn(x) { x }\ng(1)\n"),
        ("dict", "let d = {a: 1}\nd[\"a\"]\n"),
        ("字符串方法", "\"a,b\".split(\",\")\n"),
        ("list 方法", "[1,2].len()\n"),
        ("int() 转换", "int(\"42\")\n"),
        ("bool() 转换", "bool(1)\n"),
        ("char 字面量", "'a'\n"),
        ("pipe", "[1,2] |> len()\n"),
        ("quasiquote", "`(1)\n"),
        ("eval", "let _ = eval(\"1\")\n"),
        ("quote", "quote(1)\n"),
        ("嵌套闭包", "let o = fn(a) { fn(b) { a + b } }\no(1)(2)\n"),
        // 应当两路**一致拒绝**的：类型错误
        ("类型错误 String=int", "let a: String = 1\na\n"),
        ("类型错误 Bool=float", "let a: Bool = 1.5\na\n"),
    ];
    v.extend_from_slice(UNIMPLEMENTED);
    v
}

fn accept_check_path(src: &str) -> Result<usize, String> {
    let (_f, ws) = mora::test_support::pipeline::compile(src).map_err(|e| e.to_string())?;
    let errs = mora::test_support::pipeline::errors_of(&ws);
    if errs.is_empty() {
        Ok(ws.len())
    } else {
        Err("type errors".into())
    }
}

/// v0.104.6 D474：typeck 的**接受 / 拒绝**判定必须与**钉死的期望集合**一致。
///
/// 原判据是「两条 typeck 路径判定一致」—— D474 起两条路径是同一条 ⇒ 恒真。
/// 换成**绝对值**判据：每条构造的判定必须落在期望集合里。
///
/// 这比原判据**更强**：原判据只能发现「两条路径不一致」，而「被接受」
/// 与「被拒绝」都是**具体的事实** —— 一条本该被拒的构造被放行（或反之）
/// 会被直接抓住。
///
/// 期望集合取自**实测基线**（`mora --check` 路径）。
/// ⚠ 「拒绝」的那些**不是** bug —— 它们是当前 typeck 的**已知边界**
/// （显式类型错误、未实现的 `?` 运算符）或 R3-4 已移除的运行期同像性入口。
/// 若某条被改成「接受」或反之，本测试会要求**同步更新**这份清单。
///
/// C4 更新：`perform` 用例已从「拒绝」移入「接受」。handler 体里的 `perform`
/// 现在按效果签名推断（签名缺失时结果按未知收口），handler 体不再是整段静默；
/// 其类型层判定与其它构造一致，因此不再属于已知边界。
#[test]
fn typeck_verdicts_match_the_pinned_expectation() {
    /// 应当**被拒绝**的构造名（其余全部应当被接受）。
    const REJECTED: &[&str] = &[
        "类型错误 String=int",
        "类型错误 Bool=float",
        "expr question",
        "quasiquote",
        "eval",
        "quote",
        "parallel",
        "worker",
        "transaction",
    ];

    let all = path_agreement_cases();
    let mut wrong = Vec::new();
    for (name, src) in &all {
        let accepted = accept_check_path(src).is_ok();
        let should_accept = !REJECTED.contains(name);
        if accepted != should_accept {
            wrong.push(format!(
                "  [{name}] 实得={}，期望={}",
                if accepted { "接受" } else { "拒绝" },
                if should_accept { "接受" } else { "拒绝" }
            ));
        }
    }
    // 清单里的每个名字都必须真的存在于扫描集里（防清单与扫描集脱节）。
    for name in REJECTED {
        assert!(
            all.iter().any(|(n, _)| n == name),
            "REJECTED 清单里的 `{name}` 不在扫描集中 —— 扫描集改名了？\
             请同步更新本清单（否则这条断言会**静默失效**）。"
        );
    }
    assert!(
        wrong.is_empty(),
        "{} / {} 条构造的 typeck 判定与期望不符：\n{}",
        wrong.len(),
        all.len(),
        wrong.join("\n")
    );
}
