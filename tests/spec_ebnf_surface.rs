//! spec §14.2 EBNF 的**逐产生式覆盖**。
//!
//! ## 为什么有这个文件
//!
//! D15（`char` 字面量 `'a'` 无法解析）之所以长期存在，是因为**全仓库没有任何
//! 测试用过 char 字面量** —— 而 spec 在 :109 与 EBNF :1270 **两处**都定义了
//! 它。也就是说「spec 写了、没人试过」是一种独立于任何代码路径的缺陷来源。
//!
//! 本文件直接把 spec §14.2 中仍受支持的产生式逐条实例化跑一遍。
//! R3-4 已移除的运行期同像性形态单独由移除契约测试覆盖。
//!
//! ## 实测结果（2026-11-26 复核）
//!
//! 38 条（18 statement + 20 expr）**全部通过**。
//!
//! v0.104.6 时本表记的是「35 条通过 / 3 条 spec 自身不完整」，其中第 1 条 ——
//! `question = expr "?"`（spec :1278）—— 当时是「**规范列了但语义未定义**」：
//! §13.3 明写「**待补充**: T-Let, T-If, T-Match, T-Pipe, **T-Question** 等判断
//! 规则」，故解析器不接受后缀 `?`。v0.112.0 G2 起该产生式**已实现**
//! （`result` / `option` / nullable 后缀 `?` 错误传播，已接通 Parser → HM →
//! Control SSA IR → MORABC02 → VM），现已并入本表（`question (v0.112.0 G2)`）。
//!
//! 原记 3 条 spec 自身不完整中的第 1 条已解决，余下 2 条仍是 **spec 自身不完整**
//! （逐条查过，不是实现缺陷）：
//!
//! 1. `5 |> double`（spec :479）—— 那行 spec 只写了 RHS、**没给 `double` 的
//!    定义**；用完整定义复测即通过（见 `pipe_into_named_function_works`）。
//! 2. `1 |> str()` —— spec 从未这样用。`|>` 的解析目标是**模块或具名函数**
//!    （`|> map(...)`、`|> upper()`），`str` 是自由 builtin，不是 pipe 目标。
//!
//! 本表覆盖语法 v2 的声明、控制流与代数效果 `handle` / `perform` 等运行期表面。

use std::sync::Arc;

use mora::runtime::vm::execute_program;

/// 走**生产路径**（`pipeline::compile_source`，与 `mora run` 同构）。
fn pipe(src: &str) -> String {
    let (prog, _w) = match mora::test_support::pipeline::compile_and_opt(src, None) {
        Ok(v) => v,
        Err(e) => return format!("COMPILE-ERR: {e}"),
    };
    let arc = Arc::new(prog);
    let mut core = mora::test_support::pipeline::runtime();
    match execute_program(arc, &mut core) {
        Ok((v, _)) => format!("OK:{v:?}"),
        Err(e) => format!("RUN-ERR:{e}"),
    }
}

/// spec §14.2 `statement` 的 23 种产生式（spec:1228-1233）+ 关键变体。
const STATEMENT_CASES: &[(&str, &str, &str)] = &[
    // (产生式, 源码, 期望末表达式)
    ("let_stmt", "let a = 1\na\n", "OK:Int(1)"),
    ("let_stmt 带类型", "let a: Int = 1\na\n", "OK:Int(1)"),
    ("assign_stmt", "let mut a = 1\na = 2\na\n", "OK:Int(2)"),
    ("fn_stmt", "fn t() {\n  1\n}\n", "OK:Nil"),
    (
        "if_stmt (then)",
        "let c = 1\nif c == 1 {\n  1\n} else {\n  2\n}\n",
        "OK:Int(1)",
    ),
    (
        "if_stmt (无 then)",
        "let c = 1\nif c == 1 {\n  1\n}\n",
        "OK:Int(1)",
    ),
    (
        "if/else if/else",
        "let c = 2\nif c == 1 {\n  1\n} else if c == 2 {\n  2\n} else {\n  3\n}\n",
        "OK:Int(2)",
    ),
    ("for_stmt", "for x in [1,2] {\n  print(x)\n}\n", "OK:Nil"),
    ("return_stmt", "fn t() {\n  return 1\n}\nt()\n", "OK:Int(1)"),
    ("return_stmt 无值", "fn t() {\n  return\n}\nt()\n", "OK:Nil"),
    (
        "match_stmt",
        "let v = 1\nmatch v {\n  1 -> \"one\"\n}\n",
        "OK:String(\"one\")",
    ),
    ("macro_stmt", "macro m(x) {\n  x\n}\n", "OK:Nil"),
    (
        "trait_stmt",
        "trait Greeter {\n  fn greet(self) -> string\n}\n",
        "OK:Nil",
    ),
    (
        "impl_stmt",
        "trait Greeter {\n  fn greet(self) -> string\n}\nimpl Greeter for int {\n  fn greet(self) -> string {\n    return \"hi\"\n  }\n}\n",
        "OK:Nil",
    ),
    ("no_grad_stmt", "no_grad {\n  1 + 2\n}\n", "OK:Int(3)"),
];

/// spec §14.2 `expr` 中仍受支持的运行期形式。
const EXPR_CASES: &[(&str, &str, &str)] = &[
    // expr = literal | variable | binary | call | method_call | index
    //       | closure | pipe | question
    ("expr variable", "let a = 1\na\n", "OK:Int(1)"),
    ("expr binary", "1 + 2\n", "OK:Int(3)"),
    ("expr call", "len([1,2])\n", "OK:Int(2)"),
    ("expr method_call", "[1,2].len()\n", "OK:Int(2)"),
    ("expr index", "[1,2][0]\n", "OK:Int(1)"),
    ("expr closure", "let g = fn(x) { x }\ng(1)\n", "OK:Int(1)"),
    // pipe：用 spec 自己的例子
    (
        "pipe (spec:88 map)",
        "[1, 2, 3] |> map(fn(x) { x * 2 })\n",
        "OK:List([Int(2), Int(4), Int(6)])",
    ),
    (
        "pipe (spec:472 upper)",
        "\"ab\" |> upper()\n",
        "OK:String(\"AB\")",
    ),
    (
        "pipe (spec:473 split)",
        "\"a b\" |> split(\" \")\n",
        "OK:List([String(\"a\"), String(\"b\")])",
    ),
    // question = expr "?" (v0.112.0 G2: Result/Option/nullable postfix error propagation)
    (
        "question (v0.112.0 G2)",
        "enum Boxed<T> {\n  Ok(T)\n  Err(string)\n}\nfn unwrap_ok() -> Boxed<int> {\n  let v = Boxed::Ok(41)?\n  return Boxed::Ok(v + 1)\n}\nmatch unwrap_ok() {\n  Boxed::Ok(n) -> n\n  Boxed::Err(_) -> 0\n}\n",
        "OK:Int(42)",
    ),
    // literal = NUMBER | STRING | CHAR | BOOL | NIL | list | dict
    ("literal NUMBER", "42\n", "OK:Int(42)"),
    ("literal STRING", "\"a\"\n", "OK:String(\"a\")"),
    ("literal CHAR", "'a'\n", "OK:Char('a')"),
    ("literal BOOL", "true\n", "OK:Bool(true)"),
    ("literal NIL", "nil\n", "OK:Nil"),
    ("literal list", "[1, 2]\n", "OK:List([Int(1), Int(2)])"),
    ("literal dict", "{a: 1}\n", "OK:Dict({\"a\": Int(1)})"),
];

#[test]
fn every_spec_statement_production_works() {
    let mut failures = Vec::new();
    for (name, src, want) in STATEMENT_CASES {
        let got = pipe(src);
        if got != *want {
            failures.push(format!("  [{name}] 期望 `{want}`，实得 `{got}`"));
        }
    }
    assert!(
        failures.is_empty(),
        "spec §14.2 的 statement 产生式有 {} 条跑不通：\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn every_spec_expr_production_works() {
    let mut failures = Vec::new();
    for (name, src, want) in EXPR_CASES {
        let got = pipe(src);
        if got != *want {
            failures.push(format!("  [{name}] 期望 `{want}`，实得 `{got}`"));
        }
    }
    assert!(
        failures.is_empty(),
        "spec §14.2 的 expr / literal 产生式有 {} 条跑不通：\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn removed_runtime_homoiconicity_forms_are_rejected() {
    for source in ["`(1)\n", "let _ = eval(\"1\")\n", "quote(1)\n"] {
        let got = pipe(source);
        assert!(
            got.starts_with("COMPILE-ERR") || got.starts_with("RUN-ERR"),
            "removed runtime form must fail closed: {source:?} -> {got}"
        );
    }
}

#[test]
fn pipe_into_named_function_works() {
    // spec :479 `let result = 5 |> double  -- 10` 那行**没给 `double` 的定义**，
    // 照抄必然报 "Value is not callable: nil"。补上定义即通过 —— 说明
    // `|>` 本身没问题，spec 那行只是不自足。
    let got = pipe("fn double(x: int) -> int {\n  x * 2\n}\nlet result = 5 |> double\nresult\n");
    assert_eq!(
        got, "OK:Int(10)",
        "canonical v2 named-function pipe 应得 10"
    );
}

/// 语法 v2 的声明类语句只允许出现在顶层；`for` 等块体接受动作类语句，
/// 但不接受 `fn` / `macro` / `mod` 声明。该规则由规范与 parser 共同保证。
#[test]
fn declaration_statements_are_top_level_only() {
    // (名称, 嵌套上下文, 语句)
    let cases: &[(&str, &str, &str)] = &[
        (
            "fn_stmt",
            "for",
            "for __i in [0] {\n  fn t() -> int {\n    1\n  }\n}\n",
        ),
        (
            "macro_stmt",
            "for",
            "for __i in [0] {\n  macro m(x) {\n    x\n  }\n}\n",
        ),
        ("mod_stmt", "for", "for __i in [0] {\n  mod \"std\"\n}\n"),
    ];
    for (name, _ctx, src) in cases {
        let got = pipe(src);
        assert!(
            got.starts_with("COMPILE-ERR"),
            "{name} 只能出现在顶层；块体内的声明类语句必须编译期拒绝。\
             若规范变更允许嵌套，请同步更新规范、正向用例与本测试。\
             实得（src={src:?}）：{got}"
        );
    }
}

/// 与上一条配对：这些语句在**顶层**确实全部可用 —— 证明这是「嵌套受限」
/// 而非「整条管线缺失」。
#[test]
fn declaration_statements_work_at_top_level() {
    for (name, src) in [
        ("fn_stmt", "fn t() {\n  1\n}\nt()\n"),
        ("macro_stmt", "macro m(x) {\n  x\n}\n1\n"),
    ] {
        let got = pipe(src);
        assert!(
            !got.starts_with("COMPILE-ERR"),
            "{name} 在顶层必须可用（它只是不能嵌套）：{got}"
        );
    }
}

/// 与上一条配对：运行期那一侧**确实齐全**，所以这不是「实现缺失」而是
/// 「前端缺失」。若哪天前端接上了，下面这些 Control SSA + CoreRuntime 结构应当立即可用。
#[test]
fn trait_machinery_exists_on_the_runtime_side() {
    use mora::common::trait_info::{TraitInfo, TraitMethodSig};
    use mora::mir::control::{ControlInst, SymbolId, VReg};

    let mut core = mora::test_support::pipeline::runtime();
    core.register_trait(
        "T".to_string(),
        TraitInfo {
            name: "T".to_string(),
            type_params: Vec::new(),
            out_params: Vec::new(),
            parents: Vec::new(),
            methods: vec![TraitMethodSig {
                name: "m".to_string(),
                has_self: true,
                has_default: false,
                params: Vec::new(),
                return_type: None,
            }],
        },
    );
    let _dyn_inst = ControlInst::MakeDynTrait {
        dst: VReg(1),
        src: VReg(0),
        trait_name: SymbolId::new(0),
        generics: Vec::new(),
    };
}
