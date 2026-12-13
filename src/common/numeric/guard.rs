//! Cross-tower representability guards for exact `Int`/`Float` interaction.

use super::NumericError;
use super::float::EXACT_INT_LIMIT;
use super::int;

/// Whether an `f64` is finite, integral, and within the exact integer limit.
pub fn float_fits_int_exactly(f: f64) -> bool {
    f.is_finite() && f.fract() == 0.0 && f.abs() <= EXACT_INT_LIMIT
}

/// Whether an `i64` can participate in floating-point arithmetic without loss.
pub fn int_fits_float_exactly(i: i64) -> bool {
    int::fits_f64_exactly(i)
}

/// Construct the stable failure for a lossy `Int`/`Float` mixed operation.
pub fn err_int_vs_float(i: i64) -> NumericError {
    NumericError::IntNotFloatRepresentable(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_boundary_at_2p53() {
        assert!(float_fits_int_exactly(9_007_199_254_740_992.0));
        assert!(!float_fits_int_exactly(1.0e20));
        assert!(!float_fits_int_exactly(1.5));
        assert!(!float_fits_int_exactly(f64::INFINITY));
        assert!(!float_fits_int_exactly(f64::NAN));
    }

    #[test]
    fn int_boundary_at_2p53() {
        assert!(int_fits_float_exactly(9_007_199_254_740_992i64));
        assert!(!int_fits_float_exactly(9_007_199_254_740_993i64));
    }
}
