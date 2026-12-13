//! Exact checked `i64` arithmetic, comparison, and `f64` representability.

use crate::common::BinaryOp;

use super::NumericError;

/// Construct the stable overflow failure for a checked integer operation.
///
/// `Div` and `Mod` check for a zero divisor before overflow.
pub fn overflow(op: &BinaryOp, a: i64, b: i64) -> NumericError {
    NumericError::IntegerOverflow {
        op: *op,
        left: a,
        right: b,
    }
}

/// Evaluate the integer arithmetic domain with checked `i64` operations.
pub fn arith(op: &BinaryOp, a: i64, b: i64) -> Result<i64, NumericError> {
    match op {
        BinaryOp::Add => a.checked_add(b).ok_or_else(|| overflow(op, a, b)),
        BinaryOp::Sub => a.checked_sub(b).ok_or_else(|| overflow(op, a, b)),
        BinaryOp::Mul => a.checked_mul(b).ok_or_else(|| overflow(op, a, b)),
        BinaryOp::Div => div(a, b),
        BinaryOp::Mod => rem(a, b),
        BinaryOp::Pow => pow(a, b),
        _ => Err(NumericError::UnsupportedIntegerOperation(*op)),
    }
}

/// Exact integer exponentiation for non-negative exponents.
pub fn pow(a: i64, b: i64) -> Result<i64, NumericError> {
    if b < 0 {
        return Err(NumericError::NegativeIntegerExponent(b));
    }
    let exp = u32::try_from(b).map_err(|_| overflow(&BinaryOp::Pow, a, b))?;
    a.checked_pow(exp)
        .ok_or_else(|| overflow(&BinaryOp::Pow, a, b))
}

/// Exact integer division, truncating toward zero.
pub fn div(a: i64, b: i64) -> Result<i64, NumericError> {
    if b == 0 {
        return Err(NumericError::DivisionByZero);
    }
    a.checked_div(b)
        .ok_or_else(|| overflow(&BinaryOp::Div, a, b))
}

/// Exact integer modulo, with the sign following the dividend.
pub fn rem(a: i64, b: i64) -> Result<i64, NumericError> {
    if b == 0 {
        return Err(NumericError::ModuloByZero);
    }
    a.checked_rem(b)
        .ok_or_else(|| overflow(&BinaryOp::Mod, a, b))
}

/// Compare integers exactly without passing through `f64`.
pub fn cmp(a: i64, b: i64) -> std::cmp::Ordering {
    a.cmp(&b)
}

/// Whether an `i64` round-trips through `f64` without changing its value.
pub fn fits_f64_exactly(i: i64) -> bool {
    (i as f64) as i64 == i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_is_exact_beyond_2p53() {
        let a = 9_007_199_254_740_993i64;
        assert_eq!(arith(&BinaryOp::Add, a, 0).unwrap(), a);
        assert_eq!(arith(&BinaryOp::Sub, a, 0).unwrap(), a);
        assert_eq!(arith(&BinaryOp::Mul, a, 1).unwrap(), a);
    }

    #[test]
    fn sub_and_add_agree_on_identity() {
        let a = 9_007_199_254_740_993i64;
        assert_eq!(
            arith(&BinaryOp::Sub, a, 0).unwrap(),
            arith(&BinaryOp::Add, a, 0).unwrap()
        );
    }

    #[test]
    fn overflow_is_error_not_wrap() {
        let err = arith(&BinaryOp::Add, i64::MAX, 1).unwrap_err();
        assert!(err.to_string().contains("overflow"), "{err}");
        assert!(!err.to_string().contains(&i64::MIN.to_string()));
    }

    #[test]
    fn div_truncates_toward_zero() {
        assert_eq!(div(7, 2).unwrap(), 3);
        assert_eq!(div(-7, 2).unwrap(), -3);
        assert_eq!(div(7, -2).unwrap(), -3);
        assert_eq!(div(-7, -2).unwrap(), 3);
    }

    #[test]
    fn div_and_rem_by_zero_are_errors() {
        assert_eq!(div(1, 0), Err(NumericError::DivisionByZero));
        assert_eq!(rem(1, 0), Err(NumericError::ModuloByZero));
    }

    #[test]
    fn min_div_minus_one_overflows_without_panic() {
        let err = div(i64::MIN, -1).unwrap_err();
        assert!(err.to_string().contains("overflow"), "{err}");
    }

    #[test]
    fn rem_sign_follows_dividend() {
        assert_eq!(rem(7, 3).unwrap(), 1);
        assert_eq!(rem(-7, 3).unwrap(), -1);
        assert_eq!(rem(7, -3).unwrap(), 1);
    }

    #[test]
    fn cmp_is_exact_beyond_2p53() {
        let a = 9_007_199_254_740_993i64;
        let b = 9_007_199_254_740_992i64;
        assert_eq!(cmp(a, b), std::cmp::Ordering::Greater);
        assert_eq!(cmp(b, a), std::cmp::Ordering::Less);
    }

    #[test]
    fn fits_f64_boundary() {
        assert!(fits_f64_exactly(9_007_199_254_740_992i64));
        assert!(!fits_f64_exactly(9_007_199_254_740_993i64));
        assert!(fits_f64_exactly(0));
        assert!(fits_f64_exactly(i64::MIN));
    }
}
