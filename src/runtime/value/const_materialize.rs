//! Runtime materialization adapter for neutral Control SSA constants.

use crate::mir::control::ControlConst;

use super::Value;

/// Materialize a neutral [`ControlConst`] into the runtime value representation.
pub fn control_const_to_value(constant: &ControlConst) -> Value {
    match constant {
        ControlConst::Nil => Value::Nil,
        ControlConst::Bool(value) => Value::Bool(*value),
        ControlConst::Int(value) => Value::Int(*value),
        ControlConst::Float(value) => Value::Float(*value),
        ControlConst::Scalar(value) => Value::Scalar(*value),
        ControlConst::String(value) => Value::String(value.clone()),
        ControlConst::Bytes(value) => Value::Bytes(super::bytes::Bytes::from_slice(value)),
        ControlConst::Char(value) => Value::Char(*value),
        ControlConst::BuiltinFn(id) => Value::Builtin(id.builtin_kind()),
        ControlConst::BuiltinModule(kind) => Value::Builtin(*kind),
        ControlConst::MissingArg => Value::MissingArg,
    }
}
