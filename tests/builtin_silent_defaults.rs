//! v0.104.6 D50 / D51：内建里最后两处「参数静默兜底」。
//!
//! 这两条把 D47 / D48 建立的模式补齐了最后一格：**同一份代码里，参数校验
//! 覆盖了一半、漏的那一半静默产出错误答案**。
//!
//! ## D50：宏 arity —— 编译期展开拒绝少参/多参
//!
//! R3-3 将宏改为 owned-HIR 编译期展开；参数表在展开时校验，错误在运行前报告。
//!
//! ## D51：`memory.store` —— **同一函数内验证不对称**
//!
//! ```rust
//! let key = args.first().map(|v| v.to_string())
//!     .ok_or("memory.store: requires key")?;      // ← key：有校验
//! let value = args.get(1).cloned().unwrap_or(Value::Nil);  // ← value：静默兜底
//! ```
//!
//! ```mora
//! memory.store("k1")
//! memory.recall("k1")      → nil    exit 0、零提示
//! ```
//!
//! 用户以为存了，实际存进去的是空。且该 namespace 在 spec 里**零记载**、
//! typeck 也**零签名**，没有编译期 arity 兜底，只能在运行期拦。

use std::sync::Arc;

use mora::runtime::value::Value;
use mora::runtime::vm::execute_program;

fn run(src: &str) -> Result<Value, String> {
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
        .map(|(v, _)| v)
        .map_err(|e| e.to_string())
}

fn debug_of(src: &str) -> String {
    format!("{:?}", run(src).expect("应能跑完"))
}

const MACRO_M1: &str = "macro m1(a, b) {\n  a + b\n}\n";

// ===================================================================
// D50
// ===================================================================

#[test]
fn macroexpand_arity_mismatch_is_rejected() {
    let cases: &[(&str, &str)] = &[
        ("no args", "m1()"),
        ("too few", "m1(7)"),
        ("too many", "m1(7, 8, 9)"),
    ];
    for (name, call) in cases {
        let error = run(&format!("{MACRO_M1}{call}"))
            .err()
            .unwrap_or_else(|| panic!("[{name}] macro arity mismatch must fail"));
        assert!(
            error.contains("expects 2 arguments"),
            "[{name}] error must identify macro arity, got: {error}"
        );
    }
}

#[test]
fn macroexpand_with_correct_arity_still_works() {
    assert_eq!(debug_of(&format!("{MACRO_M1}m1(7, 8)")), "Int(15)");
    assert_eq!(debug_of(&format!("{MACRO_M1}m1(0, 0)")), "Int(0)");
}
