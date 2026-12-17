//! v0.104.6 D148：把 D145–D147 的饱和转换普查**真正收口**（`checkpoint` / `curry` / `reading_order_idx`）。
//!
//! ## 最重要的一处：`curry` 的**两个分支行为不同**
//!
//! `curry` 本来就有 `arity == 0` 的检查，但负数路径**只挡住了一半**：
//!
//! | 实参 | `as usize` 的语义 | 结果 | 是否被 `arity == 0` 挡住 |
//! |---|---|---|---|
//! | `Value::Float(-1.0)` | **饱和** → `0` | `arity = 0` | ✓ 报错 |
//! | `Value::Int(-1)` | **截断** → `usize::MAX` | `arity = 18446744073709551615` | ✗ **绕过** |
//!
//! 于是 `curry(f, -1)` 返回一个**永远凑不齐参数**的 Curry —— 调用多少次
//! 都不产生返回值，**exit 0、零诊断**，即静默挂死。
//!
//! 同一个 `as` 表达式在 `Float` 上饱和、在 `Int` 上截断 —— **只测一侧会漏**。

use mora::runtime::vm::execute_program;
use std::sync::Arc;

fn run(src: &str) -> Result<String, String> {
    let (prog, _w) =
        mora::test_support::pipeline::compile(src).map_err(|e| format!("COMPILE: {e}"))?;
    let mut core = mora::test_support::pipeline::runtime();
    let arc = Arc::new(prog);
    execute_program(arc, &mut core)
        .map(|(v, _)| format!("{v}"))
        .map_err(|e| e.to_string())
}

/// D148 主判据 ①：`curry` 的负数 arity（`Int` 与 `Float` **两侧**）都必须报错。
///
/// 两侧都要测 —— 只测 `Float` 会被既有的 `arity == 0` 检查「代为通过」，
/// 看不出 `Int` 那条截断路径的洞。
#[test]
fn d148_negative_curry_arity_is_rejected_on_both_sides() {
    for (name, n) in [("int", "-1"), ("float", "-1.0")] {
        let src = format!("let f = fn(a, b) {{ a + b }}\nlet c = curry(f, {n})\nprint(1)\n");
        let res = run(&src);
        assert!(
            res.is_err(),
            "[{name}] `curry(f, {n})` 在 M1-3 清退后必须报错; 实际: {res:?}"
        );
    }
}

/// 反向对照：原先合法的 curry/uncurry 调用形态也必须被清退（M1-3）。
#[test]
fn d148_curry_retirement_rejects_previously_valid_calls() {
    for src in [
        "let f = fn(a) { a + 1 }\nlet c = curry(f, 1)\nc(1)\n",
        "let f = fn(a) { a + 1 }\nlet c = curry(f, 1)\nlet g = uncurry(c)\ng(1)\n",
        "let f = fn(a) { a }\nlet c = curry(f, 0)\nprint(1)\n",
    ] {
        assert!(run(src).is_err(), "已清退 curry 调用必须报错: {src:?}");
    }
}

// checkpoint / document removed in v0.110.0.
