//! Contract tests for neutral exact numeric arithmetic and representability guards.

use std::cmp::Ordering;

use mora::common::BinaryOp;
use mora::common::numeric::{NumericError, float, guard, int};

const P53: i64 = 9_007_199_254_740_992;
const P53P1: i64 = 9_007_199_254_740_993;

#[test]
fn integer_arithmetic_and_comparison_stay_exact_beyond_2p53() {
    assert_eq!(int::arith(&BinaryOp::Add, P53P1, 0), Ok(P53P1));
    assert_eq!(int::arith(&BinaryOp::Sub, P53P1, 0), Ok(P53P1));
    assert_eq!(int::arith(&BinaryOp::Mul, P53P1, 1), Ok(P53P1));
    assert_eq!(int::cmp(P53P1, P53), Ordering::Greater);
    assert_eq!(int::cmp(P53, P53P1), Ordering::Less);
    assert!(int::fits_f64_exactly(P53));
    assert!(!int::fits_f64_exactly(P53P1));
}

#[test]
fn checked_integer_operations_report_overflow_without_wrapping() {
    let cases = [
        (
            int::arith(&BinaryOp::Add, i64::MAX, 1),
            NumericError::IntegerOverflow {
                op: BinaryOp::Add,
                left: i64::MAX,
                right: 1,
            },
        ),
        (
            int::arith(&BinaryOp::Sub, i64::MIN, 1),
            NumericError::IntegerOverflow {
                op: BinaryOp::Sub,
                left: i64::MIN,
                right: 1,
            },
        ),
        (
            int::arith(&BinaryOp::Mul, i64::MAX, 2),
            NumericError::IntegerOverflow {
                op: BinaryOp::Mul,
                left: i64::MAX,
                right: 2,
            },
        ),
        (
            int::div(i64::MIN, -1),
            NumericError::IntegerOverflow {
                op: BinaryOp::Div,
                left: i64::MIN,
                right: -1,
            },
        ),
        (
            int::rem(i64::MIN, -1),
            NumericError::IntegerOverflow {
                op: BinaryOp::Mod,
                left: i64::MIN,
                right: -1,
            },
        ),
        (
            int::pow(2, 63),
            NumericError::IntegerOverflow {
                op: BinaryOp::Pow,
                left: 2,
                right: 63,
            },
        ),
        (
            int::pow(1, i64::MAX),
            NumericError::IntegerOverflow {
                op: BinaryOp::Pow,
                left: 1,
                right: i64::MAX,
            },
        ),
    ];
    for (actual, expected) in cases {
        assert_eq!(actual, Err(expected));
    }
}

#[test]
fn integer_division_truncates_and_modulo_follows_the_dividend() {
    assert_eq!(int::div(7, 2), Ok(3));
    assert_eq!(int::div(-7, 2), Ok(-3));
    assert_eq!(int::div(7, -2), Ok(-3));
    assert_eq!(int::div(-7, -2), Ok(3));
    assert_eq!(int::rem(7, 3), Ok(1));
    assert_eq!(int::rem(-7, 3), Ok(-1));
    assert_eq!(int::rem(7, -3), Ok(1));
    assert_eq!(int::rem(-7, -3), Ok(-1));
}

#[test]
fn integer_zero_divisors_and_negative_exponents_are_distinct_errors() {
    assert_eq!(int::div(1, 0), Err(NumericError::DivisionByZero));
    assert_eq!(int::rem(1, 0), Err(NumericError::ModuloByZero));
    assert_eq!(
        int::pow(2, -1),
        Err(NumericError::NegativeIntegerExponent(-1))
    );
    assert_eq!(
        int::arith(&BinaryOp::Equal, 1, 1),
        Err(NumericError::UnsupportedIntegerOperation(BinaryOp::Equal))
    );
    assert_eq!(
        float::arith(&BinaryOp::Equal, 1.0, 1.0),
        Err(NumericError::UnsupportedFloatOperation(BinaryOp::Equal))
    );
}

#[test]
fn float_arithmetic_keeps_ieee754_zero_and_nan_behavior() {
    assert_eq!(float::arith(&BinaryOp::Div, 1.0, 0.0), Ok(f64::INFINITY));
    assert_eq!(
        float::arith(&BinaryOp::Div, -1.0, 0.0),
        Ok(f64::NEG_INFINITY)
    );
    assert!(float::arith(&BinaryOp::Div, 0.0, 0.0).unwrap().is_nan());
    assert_eq!(float::arith(&BinaryOp::Mod, 7.0, 3.0), Ok(1.0));
    assert_eq!(float::arith(&BinaryOp::Mod, -7.0, 3.0), Ok(-1.0));
    assert!(float::arith(&BinaryOp::Mod, 7.0, 0.0).unwrap().is_nan());
    assert_eq!(float::cmp(f64::NAN, 1.0), None);
    assert_eq!(float::cmp(1.0, f64::NAN), None);
    assert_eq!(float::cmp(1.0, 2.0), Some(Ordering::Less));
}

#[test]
fn cross_tower_guards_reject_lossy_and_non_finite_values() {
    assert!(guard::int_fits_float_exactly(P53));
    assert!(!guard::int_fits_float_exactly(P53P1));
    assert!(guard::float_fits_int_exactly(P53 as f64));
    assert!(guard::float_fits_int_exactly(-(P53 as f64)));
    assert!(!guard::float_fits_int_exactly(1.5));
    assert!(!guard::float_fits_int_exactly(1.0e20));
    assert!(!guard::float_fits_int_exactly(f64::INFINITY));
    assert!(!guard::float_fits_int_exactly(f64::NAN));
    assert_eq!(
        guard::err_int_vs_float(P53P1),
        NumericError::IntNotFloatRepresentable(P53P1)
    );
}

#[test]
fn neutral_numeric_errors_keep_stable_messages() {
    assert_eq!(
        int::arith(&BinaryOp::Add, i64::MAX, 1)
            .unwrap_err()
            .to_string(),
        "integer overflow in Add: 9223372036854775807 Add 1（超出 i64 范围）。\n\
         建议：需要超出该范围的任意精度整数运算时，请使用 `std/math/bigint` 标准库。"
    );
    assert_eq!(
        int::pow(2, -1).unwrap_err().to_string(),
        "negative integer exponent `-1` is invalid for int ** int; use a float base (e.g. `2.0 ** -1`)"
    );
    assert_eq!(
        guard::err_int_vs_float(P53P1).to_string(),
        "int(9007199254740993) 超出 f64 的精确表示范围（f64 只能精确表示 2^53 以内的整数），\
         与 float 混合运算会产生静默的数值损坏。\n\
         建议：需要超出该范围的任意精度整数运算时，请使用 `std/math/bigint` 标准库。"
    );
}
