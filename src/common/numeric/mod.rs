//! Neutral exact numeric arithmetic and cross-tower representability contracts.
//!
//! `Int` arithmetic is checked `i64`; `Float` arithmetic follows IEEE 754.
//! Callers project [`NumericError`] into their own boundary error type.

pub mod float;
pub mod guard;
pub mod int;

use std::fmt;

use crate::common::BinaryOp;

/// Stable failures produced by pure numeric contracts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumericError {
    /// A checked integer operation exceeded the `i64` range.
    IntegerOverflow { op: BinaryOp, left: i64, right: i64 },
    /// Integer division had a zero divisor.
    DivisionByZero,
    /// Integer modulo had a zero divisor.
    ModuloByZero,
    /// Integer exponentiation was requested with a negative exponent.
    NegativeIntegerExponent(i64),
    /// An operator outside the integer arithmetic domain was requested.
    UnsupportedIntegerOperation(BinaryOp),
    /// An operator outside the floating-point arithmetic domain was requested.
    UnsupportedFloatOperation(BinaryOp),
    /// An integer cannot be represented exactly as an `f64`.
    IntNotFloatRepresentable(i64),
}

impl fmt::Display for NumericError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IntegerOverflow { op, left, right } => write!(
                formatter,
                "integer overflow in {op:?}: {left} {op:?} {right}（超出 i64 范围）。\n\
                 建议：需要超出该范围的任意精度整数运算时，请使用 `std/math/bigint` 标准库。"
            ),
            Self::DivisionByZero => formatter.write_str("division by zero"),
            Self::ModuloByZero => formatter.write_str("modulo by zero"),
            Self::NegativeIntegerExponent(exponent) => write!(
                formatter,
                "negative integer exponent `{exponent}` is invalid for int ** int; use a float base (e.g. `2.0 ** {exponent}`)"
            ),
            Self::UnsupportedIntegerOperation(op) => {
                write!(formatter, "unsupported integer operation: {op:?}")
            }
            Self::UnsupportedFloatOperation(op) => {
                write!(formatter, "unsupported float operation: {op:?}")
            }
            Self::IntNotFloatRepresentable(value) => write!(
                formatter,
                "int({value}) 超出 f64 的精确表示范围（f64 只能精确表示 2^53 以内的整数），\
                 与 float 混合运算会产生静默的数值损坏。\n\
                 建议：需要超出该范围的任意精度整数运算时，请使用 `std/math/bigint` 标准库。"
            ),
        }
    }
}

impl std::error::Error for NumericError {}
