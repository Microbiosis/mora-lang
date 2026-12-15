//! v0.104.6 D393 — value display/debug depth and lock-placeholder behavior.
//!
//! `atom` is no longer a compiler/runtime primitive: it is implemented by the
//! pure-Mora `std/sync` standard library as a struct holding closures. The
//! cycle-safe `<locked>` placeholder still belongs to `common::sync::Mutex`
//! itself, and display depth still truncates nested `Value::List` values.

use mora::common::sync::Mutex;
use mora::runtime::value::Value;
use mora::runtime::value::list::List;

/// A lock already held on the formatting thread prints `<locked>` instead of deadlocking.
#[test]
fn d393_self_referential_atom_terminates_with_locked_placeholder() {
    let m = Mutex::new(Value::Nil);
    let _guard = m.lock();
    let s = format!("{:?}", m);
    assert!(s.contains("<locked>"), "held mutex must show <locked>: {s}");
}

/// A nested value inside a held lock still formats safely with the `<locked>` placeholder.
#[test]
fn d393_cyclic_atom_through_list_terminates() {
    let m = Mutex::new(Value::List(List::from(vec![Value::Float(1.0)])));
    let _guard = m.lock();
    let s = format!("{:?}", m);
    assert!(s.contains("<locked>"), "held mutex must show <locked>: {s}");
}

/// Values display with Mora syntax, not Rust enum syntax.
#[test]
fn d393_atom_body_uses_debug_syntax_today() {
    let lst = Value::List(List::from(vec![Value::Float(1.0), Value::Float(2.0)]));
    let s = format!("{}", lst);
    assert_eq!(s, "[1.0, 2.0]");
    assert!(!s.contains("Float"), "got: {s}");
}

/// Non-atom values use the language `Display` form (no Rust enum names).
#[test]
fn d393_non_atom_values_use_display_not_debug() {
    let lst = Value::List(List::from(vec![Value::Float(1.0), Value::Float(2.0)]));
    let s = format!("{}", lst);
    assert_eq!(s, "[1.0, 2.0]", "裸列表应走 Display 形态");
    assert!(
        !s.contains("Float"),
        "Display 不应带 Rust 枚举名; 实得: {s}"
    );
}

/// **深度限制确实覆盖嵌套列表**。
#[test]
fn d393_depth_limit_applies_to_nested_lists() {
    let mut v = Value::Float(1.0);
    for _ in 0..25 {
        v = Value::List(List::from(vec![v]));
    }
    let s = format!("{}", v);
    assert!(
        s.contains('…'),
        "25 层嵌套应被深度限制截断（出现 `…`）; 实得: {s}"
    );
    assert!(
        s.len() < 200,
        "截断后长度应远小于未截断; 实得 {} 字节",
        s.len()
    );
}

/// Float display gives the exact f64 value for large integrals.
#[test]
#[allow(clippy::approx_constant)]
fn d393_float_display_gives_exact_value_for_large_integrals() {
    let s = format!("{}", Value::Float(1234567890123456789.0));
    assert_eq!(
        s, "1234567890123456768.0",
        "大整数 float 应显示其 f64 精确值"
    );
    assert_eq!(format!("{}", Value::Float(1000000.0)), "1000000.0");
    assert_eq!(format!("{}", Value::Float(3.14)), "3.14");
    assert_eq!(format!("{}", Value::Float(f64::NAN)), "nan");
    assert_eq!(format!("{}", Value::Float(f64::INFINITY)), "inf");
    assert_eq!(format!("{}", Value::Float(f64::NEG_INFINITY)), "-inf");
}
