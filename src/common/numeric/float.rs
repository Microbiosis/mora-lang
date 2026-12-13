//! Pure IEEE 754 `f64` arithmetic and comparison.

use crate::common::BinaryOp;

use super::NumericError;

/// Evaluate the floating-point arithmetic domain using IEEE 754 semantics.
///
/// Division by zero produces infinity or NaN. Modulo by zero produces NaN.
pub fn arith(op: &BinaryOp, a: f64, b: f64) -> Result<f64, NumericError> {
    let result = match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div => a / b,
        BinaryOp::Mod => {
            if b == 0.0 {
                f64::NAN
            } else {
                a - (a / b).trunc() * b
            }
        }
        BinaryOp::Pow => a.powf(b),
        _ => return Err(NumericError::UnsupportedFloatOperation(*op)),
    };
    Ok(result)
}

/// Compare two `f64` values, returning `None` when either operand is NaN.
pub fn cmp(a: f64, b: f64) -> Option<std::cmp::Ordering> {
    a.partial_cmp(&b)
}

/// Largest integer that `f64` represents exactly: `2^53`.
pub const EXACT_INT_LIMIT: f64 = 9_007_199_254_740_992.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn div_by_zero_gives_infinity_or_nan() {
        assert_eq!(arith(&BinaryOp::Div, 1.0, 0.0).unwrap(), f64::INFINITY);
        assert_eq!(arith(&BinaryOp::Div, -1.0, 0.0).unwrap(), f64::NEG_INFINITY);
        assert!(arith(&BinaryOp::Div, 0.0, 0.0).unwrap().is_nan());
    }

    #[test]
    fn mod_sign_follows_dividend() {
        assert_eq!(arith(&BinaryOp::Mod, 7.0, 3.0).unwrap(), 1.0);
        assert_eq!(arith(&BinaryOp::Mod, -7.0, 3.0).unwrap(), -1.0);
    }

    #[test]
    fn nan_cmp_is_none() {
        assert!(cmp(f64::NAN, 1.0).is_none());
        assert!(cmp(1.0, f64::NAN).is_none());
    }
}
