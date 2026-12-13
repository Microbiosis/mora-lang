//! Generic builder contract for the explicit-stack JSON parser.

use super::JsonError;

/// AST construction strategy used by the shared iterative JSON parser.
pub trait JsonBuilder {
    type Output;
    type ArrayAcc;
    type ObjectAcc;

    fn null() -> Self::Output;
    fn bool(value: bool) -> Self::Output;
    fn number(raw: &str, has_decimal_or_exp: bool) -> Result<Self::Output, JsonError>;
    fn string(value: String) -> Self::Output;

    fn begin_array() -> Self::ArrayAcc;
    fn push_array(array: &mut Self::ArrayAcc, value: Self::Output);
    fn finish_array(array: Self::ArrayAcc) -> Self::Output;

    fn begin_object() -> Self::ObjectAcc;
    fn insert_object(object: &mut Self::ObjectAcc, key: String, value: Self::Output);
    fn finish_object(object: Self::ObjectAcc) -> Self::Output;
}
