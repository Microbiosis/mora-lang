//! Checked numeric cast plans and exact scalar conversion primitives.
//!
//! Type checking, constant folding, lowering validation, and the runtime all use
//! this module so the scalar matrix has one semantic owner.

use crate::common::DType;
use crate::common::results::{CastConclusion, CastKind};
use crate::common::types::{Type, TypeArena};

/// Stable failures produced by checked numeric conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastError {
    /// The finite value is in range but cannot be represented at the target precision.
    NotRepresentable,
    /// The finite value is outside the target dtype's domain.
    Overflow,
    /// The source value is NaN or infinite.
    NonFinite,
}

impl CastError {
    pub(crate) fn variant_name(self) -> &'static str {
        match self {
            Self::NotRepresentable => "NotRepresentable",
            Self::Overflow => "Overflow",
            Self::NonFinite => "NonFinite",
        }
    }
}

impl std::fmt::Display for CastError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.variant_name())
    }
}

/// Internal failure while resolving or validating a numeric cast plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CastPlanError(String);

impl CastPlanError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for CastPlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CastPlanError {}

/// A fully resolved conversion selected by the checker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastPlan {
    /// Explicit `as`; `checked` determines whether the static result is a Result.
    As {
        source: DType,
        target: DType,
        checked: bool,
    },
    /// Pure `to_int()` conversion; failures become runtime `MoraError`s.
    ToInt { source: DType },
    /// Pure `to_float()` conversion; failures become runtime `MoraError`s.
    ToFloat { source: DType },
    /// Explicit RNE quantization. `None` means the dtype is a runtime string.
    ToDType {
        source: DType,
        target: Option<DType>,
    },
}

fn numeric_dtype(ty: &Type) -> Option<DType> {
    ty.as_dtype()
        .filter(|dtype| dtype.is_int() || dtype.is_float())
}

/// Whether a receiver is a concrete numeric scalar or an all-numeric union such
/// as `number` (`int | float`). Unions intentionally have no single CastPlan
/// source dtype; their runtime value selects the concrete plan.
pub(crate) fn is_numeric_scalar_receiver(ty: &Type) -> bool {
    match ty {
        Type::Union(members) => {
            !members.is_empty() && members.iter().all(is_numeric_scalar_receiver)
        }
        _ => numeric_dtype(ty).is_some(),
    }
}

/// Resolve the approved scalar matrix into a static plan.
pub(crate) fn as_plan(source: &Type, target: &Type) -> Result<CastPlan, CastPlanError> {
    let source = numeric_dtype(source).ok_or_else(|| {
        CastPlanError::new(format!(
            "numeric 'as' requires a numeric source, got '{}'",
            source.name()
        ))
    })?;
    let target = numeric_dtype(target).ok_or_else(|| {
        CastPlanError::new(format!(
            "numeric 'as' requires a numeric target, got '{}'",
            target.name()
        ))
    })?;
    let checked = if source == target {
        false
    } else if target.is_float() {
        if target == DType::F64 {
            matches!(source, DType::I64 | DType::U64)
        } else {
            true
        }
    } else if target == DType::I64 && source.is_int() {
        source == DType::U64
    } else {
        true
    };
    Ok(CastPlan::As {
        source,
        target,
        checked,
    })
}

pub(crate) fn result_type(plan: CastPlan) -> Type {
    let target = Type::from_dtype(plan.target().expect("numeric plan has a target dtype"));
    if plan.is_checked() {
        Type::Result_(Box::new(target), Box::new(Type::CastError))
    } else {
        target
    }
}

/// Closed union of every numeric scalar type producible by runtime
/// `.to_dtype(name)` / `.to(name)` conversions.
pub(crate) fn numeric_scalar_union() -> Type {
    Type::Union(vec![
        Type::Int,
        Type::Float,
        Type::Scalar(DType::F32),
        Type::Scalar(DType::F16),
        Type::Scalar(DType::BF16),
        Type::Scalar(DType::FP8E4M3),
        Type::Scalar(DType::FP8E5M2),
        Type::Scalar(DType::I32),
        Type::Scalar(DType::I16),
        Type::Scalar(DType::I8),
        Type::Scalar(DType::I4),
        Type::Scalar(DType::U64),
        Type::Scalar(DType::U32),
        Type::Scalar(DType::U16),
        Type::Scalar(DType::U8),
    ])
}

pub(crate) fn dtype_method_result(target: Option<DType>) -> Type {
    target
        .map(Type::from_dtype)
        .unwrap_or_else(numeric_scalar_union)
}

/// Validate that a conclusion and its plan describe the same conversion.
pub(crate) fn validate_plan(arena: &TypeArena, cast: &CastConclusion) -> Result<(), CastPlanError> {
    let source = arena.resolve(cast.source);
    let target_ty = arena.resolve(cast.target);
    let Some(plan) = cast.plan else {
        return match cast.kind {
            CastKind::DynTrait | CastKind::ToDevice => Ok(()),
            CastKind::ToInt | CastKind::ToFloat | CastKind::ToDType
                if numeric_dtype(source).is_none() =>
            {
                Ok(())
            }
            _ => Err(CastPlanError::new("numeric cast is missing its CastPlan")),
        };
    };
    if numeric_dtype(source) != Some(plan.source()) {
        return Err(CastPlanError::new(
            "CastPlan source does not match the checked source type",
        ));
    }
    match cast.kind {
        CastKind::As => {
            let target =
                Type::from_dtype(plan.target().ok_or_else(|| {
                    CastPlanError::new("numeric 'as' CastPlan has no target dtype")
                })?);
            let expected = as_plan(source, &target)?;
            if expected != plan {
                return Err(CastPlanError::new(
                    "CastPlan does not match the checked 'as' source/target matrix",
                ));
            }
            if target_ty != &result_type(plan) {
                return Err(CastPlanError::new(
                    "numeric 'as' CastPlan result type does not match its conclusion",
                ));
            }
        }
        CastKind::ToInt => {
            if target_ty != &Type::Int
                || plan
                    != (CastPlan::ToInt {
                        source: plan.source(),
                    })
            {
                return Err(CastPlanError::new(
                    "to_int CastPlan does not match its pure int result",
                ));
            }
        }
        CastKind::ToFloat => {
            if target_ty != &Type::Float
                || plan
                    != (CastPlan::ToFloat {
                        source: plan.source(),
                    })
            {
                return Err(CastPlanError::new(
                    "to_float CastPlan does not match its pure float result",
                ));
            }
        }
        CastKind::ToDType => {
            let CastPlan::ToDType { target, .. } = plan else {
                return Err(CastPlanError::new(
                    "to_dtype CastPlan has the wrong variant",
                ));
            };
            if target_ty != &dtype_method_result(target) {
                return Err(CastPlanError::new(
                    "to_dtype CastPlan target does not match its checked result",
                ));
            }
        }
        CastKind::DynTrait | CastKind::ToDevice => {
            return Err(CastPlanError::new(
                "non-numeric cast must not carry a numeric plan",
            ));
        }
    }
    Ok(())
}

impl CastPlan {
    pub(crate) fn source(self) -> DType {
        match self {
            Self::As { source, .. }
            | Self::ToInt { source }
            | Self::ToFloat { source }
            | Self::ToDType { source, .. } => source,
        }
    }

    pub(crate) fn target(self) -> Option<DType> {
        match self {
            Self::As { target, .. } => Some(target),
            Self::ToInt { .. } => Some(DType::I64),
            Self::ToFloat { .. } => Some(DType::F64),
            Self::ToDType { target, .. } => target,
        }
    }

    pub(crate) fn is_checked(self) -> bool {
        matches!(self, Self::As { checked: true, .. })
    }
}

/// Exact runtime-independent numeric payload used by folding and execution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumericValue {
    Int(i64),
    UInt(u64),
    Float(f64),
}

/// Apply a resolved plan. Checked `As` plans return [`CastError`] values; pure
/// method plans use the same failures and the runtime maps them to `MoraError`.
pub(crate) fn apply_cast_plan(
    value: NumericValue,
    plan: CastPlan,
) -> Result<NumericValue, CastError> {
    match plan {
        CastPlan::As {
            source,
            target,
            checked,
        } => {
            if !checked && source == target {
                return Ok(value);
            }
            if !checked && source.is_float() && target == DType::F64 {
                return Ok(NumericValue::Float(match value {
                    NumericValue::Float(value) => value,
                    _ => {
                        return Err(CastError::NotRepresentable);
                    }
                }));
            }
            convert_exact(value, target)
        }
        CastPlan::ToInt { .. } => convert_float_or_int_to_int(value, DType::I64),
        CastPlan::ToFloat { .. } => convert_to_float(value, DType::F64),
        CastPlan::ToDType { target, .. } => {
            let target = target.ok_or(CastError::NotRepresentable)?;
            quantize(value, target)
        }
    }
}

fn convert_exact(value: NumericValue, target: DType) -> Result<NumericValue, CastError> {
    if target.is_int() {
        convert_float_or_int_to_int(value, target)
    } else if target.is_float() {
        convert_to_float(value, target)
    } else {
        Err(CastError::NotRepresentable)
    }
}

fn convert_float_or_int_to_int(
    value: NumericValue,
    target: DType,
) -> Result<NumericValue, CastError> {
    if !target.is_int() {
        return Err(CastError::NotRepresentable);
    }
    match value {
        NumericValue::Int(value) => int_to_int(value.into(), target),
        NumericValue::UInt(value) => int_to_int(i128::from(value), target),
        NumericValue::Float(value) => float_to_int(value, target),
    }
}

fn int_to_int(value: i128, target: DType) -> Result<NumericValue, CastError> {
    let in_range = match target {
        DType::I64 => i128::from(i64::MIN) <= value && value <= i128::from(i64::MAX),
        DType::U64 => 0 <= value && value <= i128::from(u64::MAX),
        _ => target
            .int_bounds()
            .is_some_and(|(lo, hi)| i128::from(lo) <= value && value <= i128::from(hi)),
    };
    if !in_range {
        return Err(CastError::Overflow);
    }
    Ok(match target {
        DType::I64 => NumericValue::Int(value as i64),
        DType::U64 => NumericValue::UInt(value as u64),
        _ => NumericValue::Int(value as i64),
    })
}

#[allow(clippy::manual_range_contains)] // Upper bounds are exclusive because f64 rounds i64::MAX/u64::MAX upward.
fn float_to_int(value: f64, target: DType) -> Result<NumericValue, CastError> {
    if !value.is_finite() {
        return Err(CastError::NonFinite);
    }
    let truncated = value.trunc();
    let in_range = match target {
        DType::I64 => {
            truncated >= -9_223_372_036_854_775_808.0 && truncated < 9_223_372_036_854_775_808.0
        }
        DType::U64 => truncated >= 0.0 && truncated < 18_446_744_073_709_551_616.0,
        _ => target
            .int_bounds()
            .is_some_and(|(lo, hi)| truncated >= lo as f64 && truncated <= hi as f64),
    };
    if !in_range {
        return Err(CastError::Overflow);
    }
    Ok(match target {
        DType::U64 => NumericValue::UInt(truncated as u64),
        _ => NumericValue::Int(truncated as i64),
    })
}

fn convert_to_float(value: NumericValue, target: DType) -> Result<NumericValue, CastError> {
    if !target.is_float() {
        return Err(CastError::NotRepresentable);
    }
    match value {
        NumericValue::Int(value) => int_to_float(i128::from(value), target),
        NumericValue::UInt(value) => int_to_float(i128::from(value), target),
        NumericValue::Float(value) => float_to_float(value, target),
    }
}

fn int_to_float(value: i128, target: DType) -> Result<NumericValue, CastError> {
    let magnitude = value.unsigned_abs() as u64;
    if magnitude == 0 {
        return Ok(NumericValue::Float(0.0));
    }
    let Some((precision, _min_exponent, max_exponent)) = float_format(target) else {
        return Err(CastError::NotRepresentable);
    };
    if magnitude as u128 > float_max(target) as u128 {
        return Err(CastError::Overflow);
    }
    let floor_exponent =
        i32::try_from(63 - magnitude.leading_zeros()).expect("u64 floor logarithm fits i32");
    if floor_exponent > max_exponent {
        return Err(CastError::Overflow);
    }
    let bit_length = 64 - magnitude.leading_zeros();
    let significant_bits = bit_length - magnitude.trailing_zeros();
    if significant_bits > precision {
        return Err(CastError::NotRepresentable);
    }
    Ok(NumericValue::Float(value as f64))
}

fn float_to_float(value: f64, target: DType) -> Result<NumericValue, CastError> {
    if !value.is_finite() {
        return Err(CastError::NonFinite);
    }
    if float_format(target).is_none() {
        return Err(CastError::NotRepresentable);
    }
    if value.abs() > float_max(target) {
        return Err(CastError::Overflow);
    }
    let quantized = target.quantize_f64(value);
    if !quantized.is_finite() {
        return Err(CastError::Overflow);
    }
    if quantized != value {
        return Err(CastError::NotRepresentable);
    }
    Ok(NumericValue::Float(quantized))
}

fn quantize(value: NumericValue, target: DType) -> Result<NumericValue, CastError> {
    if target.is_int() {
        let rounded = match value {
            NumericValue::Float(value) => {
                if !value.is_finite() {
                    return Err(CastError::NonFinite);
                }
                value.round_ties_even()
            }
            other => return convert_float_or_int_to_int(other, target),
        };
        return float_to_int(rounded, target);
    }
    if target.is_float() {
        let NumericValue::Float(value) = value else {
            return quantize_int_to_float(value, target);
        };
        if !value.is_finite() {
            return Err(CastError::NonFinite);
        }
        if float_format(target).is_none() {
            return Err(CastError::NotRepresentable);
        }
        if quantization_overflows(value, target) {
            return Err(CastError::Overflow);
        }
        let quantized = target.quantize_f64(value);
        if !quantized.is_finite() || quantized.abs() > float_max(target) {
            return Err(CastError::Overflow);
        }
        return Ok(NumericValue::Float(quantized));
    }
    Err(CastError::NotRepresentable)
}

fn quantize_int_to_float(value: NumericValue, target: DType) -> Result<NumericValue, CastError> {
    let (value, negative) = match value {
        NumericValue::Int(value) => (value.unsigned_abs(), value < 0),
        NumericValue::UInt(value) => (value, false),
        NumericValue::Float(_) => unreachable!("integer quantizer received a float"),
    };
    if value == 0 {
        return Ok(NumericValue::Float(0.0));
    }
    let Some((precision, _, _)) = float_format(target) else {
        return Err(CastError::NotRepresentable);
    };
    let bit_length = 64 - value.leading_zeros();
    let rounded = if bit_length <= precision {
        u128::from(value)
    } else {
        let shift = bit_length - precision;
        let mut quotient = value >> shift;
        let remainder = value & ((1u64 << shift) - 1);
        let halfway = 1u64 << (shift - 1);
        if remainder > halfway || (remainder == halfway && quotient & 1 == 1) {
            quotient += 1;
        }
        (u128::from(quotient)) << shift
    };
    let converted = rounded as f64;
    if !converted.is_finite() || converted.abs() > float_max(target) {
        return Err(CastError::Overflow);
    }
    Ok(NumericValue::Float(if negative {
        -converted
    } else {
        converted
    }))
}

/// Whether RNE quantization of a finite magnitude exceeds the target domain.
///
/// IEEE formats with infinity overflow at the midpoint because the maximum
/// finite significand is odd and ties select the even successor. E4M3FN has no
/// infinity; its midpoint ties back to the even maximum-finite significand,
/// so only magnitudes strictly above that midpoint overflow.
fn quantization_overflows(value: f64, dtype: DType) -> bool {
    let magnitude = value.abs();
    match dtype {
        DType::F64 => false,
        DType::F32 => magnitude >= f32::MAX as f64 + 2.0_f64.powi(103),
        DType::BF16 => magnitude >= f32::MAX as f64 + 2.0_f64.powi(119),
        DType::F16 => magnitude >= 65_520.0,
        DType::FP8E4M3 => magnitude > 464.0,
        DType::FP8E5M2 => magnitude >= 61_440.0,
        _ => false,
    }
}

fn float_max(dtype: DType) -> f64 {
    match dtype {
        DType::F64 => f64::MAX,
        DType::F32 | DType::BF16 => f32::MAX as f64,
        DType::F16 => 65_504.0,
        DType::FP8E4M3 => 448.0,
        DType::FP8E5M2 => 57_344.0,
        _ => 0.0,
    }
}

/// `(significand precision, minimum subnormal exponent, maximum floor exponent)`.
fn float_format(dtype: DType) -> Option<(u32, i32, i32)> {
    match dtype {
        DType::F64 => Some((53, -1074, 1023)),
        DType::F32 => Some((24, -149, 127)),
        DType::F16 => Some((11, -24, 15)),
        DType::BF16 => Some((8, -133, 127)),
        DType::FP8E4M3 => Some((4, -9, 8)),
        DType::FP8E5M2 => Some((3, -16, 15)),
        _ => None,
    }
}
